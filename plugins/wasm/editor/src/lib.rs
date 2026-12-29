//! The editor: the files open in it, a buffer each, saved as they're typed and kept in step with
//! the disk and their language servers.
//!
//! - [`buffer`]: a file open, as typed, and how it stands with the disk and its server
//! - [`seeking`]: finding, replacing, and going to a line
//! - [`assist`]: what's likely next, what could be typed, where something's made, what a word is
//! - [`view`]: how it looks

mod assist;
mod buffer;
mod complete;
mod find;
mod ghost;
mod seeking;
#[cfg(test)]
mod tests;
mod view;
mod writing;

use serde_json::{Value, json};
use tau_protocol::Failure;
use tau_protocol::calls::{ghost as ghostly, lsp};
use tau_protocol::size;
use tau_protocol::{Cmd, Color, Command, Entry, Flags, Key, Length, Manifest, Mark, Message, Msg, Node, Overflow, Peek, Skill, To, View, When, div, text};
use tau_sdk::App;
use tau_sdk::tasks::{self, Task, call, sleep, then};

use buffer::Buffer;
#[cfg(test)]
use buffer::{SAVE_AFTER, merged};
use complete::Completing;

const KEYS: [&str; 9] = ["cmd-s", "cmd-f", "cmd-alt-f", "cmd-l", "cmd-shift-]", "cmd-shift-[", "cmd-shift-w", "cmd-shift-v", "cmd-click"];

/// The files open, each a buffer: one shown, the others kept as they are, a tab each.
#[derive(Default)]
pub struct Editor {
    buffers: Vec<Buffer>,
    current: usize,
    made: u64,
    seek: Option<find::Seek>,
    /// A Typst file's shown typeset beside it, as it's written.
    previewing: bool,
    ghost: ghost::Ghost,
    /// What could be typed, shown; and asked for.
    completing: Option<Completing>,
    asking: Option<Task>,
    /// Where what was ⌘-clicked is made, asked for.
    finding: Option<Task>,
}

impl App for Editor {
    fn manifest() -> Manifest {
        let open = Command {
            name: "open".into(),
            description: "Open a file in tau's editor, a session of its own beside this one that the user goes to with ⌥Tab: a Typst \
                          document or code, say. Files opened join the editor's others, a tab each. Give `line` (from 1) to put the cursor \
                          there: where you left the user something to write, say. What they type is saved to the file as they go, so read \
                          it again before you change it. Your own edits to it show up in the editor."
                .into(),
            input: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "The file's full path. It's made if it isn't there." },
                    "line": { "type": "integer", "description": "The line to put the cursor on, from 1." },
                    "column": { "type": "integer", "description": "The column on that line, from 1." },
                },
                "required": ["path"],
            }),
            asks: false,
            ..Command::default()
        };
        let entry = Entry { id: "editor".into(), name: "Editor".into(), about: "the files open in it".into(), one: true, ..Entry::default() };
        let writing = Skill { name: writing::NAME.into(), description: writing::DESCRIPTION.into(), text: writing::GUIDE.into() };
        let uses = vec!["files.read".into(), "files.write".into(), "ghost.complete".into(), "lsp.*".into()];
        Manifest { entries: vec![entry], provides: vec![open], uses, skills: vec![writing], ..tau_sdk::manifest("editor") }
    }

    fn init(flags: Flags) -> (Self, Vec<Cmd>) {
        let mut editor = Editor::default();
        let saved: Value = flags.saved.and_then(|saved| serde_json::from_str(&saved).ok()).unwrap_or_default();
        let mut out = vec![];
        let mut paths: Vec<String> = saved["buffers"].as_array().into_iter().flatten().filter_map(|path| path.as_str().map(String::from)).collect();
        paths.extend(saved["path"].as_str().map(String::from));
        for path in paths {
            editor.add(path, None, &mut out);
        }
        editor.previewing = saved["preview"].as_bool().unwrap_or(false);
        editor.current = saved["current"].as_u64().map_or(0, |ix| ix as usize).min(editor.buffers.len().saturating_sub(1));
        if let Some(path) = flags.props["path"].as_str() {
            editor.open(path.to_string(), place_in(&flags.props), &mut out);
        }
        match editor.buffers.is_empty() {
            true => out.push(Cmd::Send { to: To::Owner, body: Message::Close }),
            false => out.push(Cmd::FocusField(editor.buffers[editor.current].field())),
        }
        (editor, out)
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        let mut out = vec![];
        match msg {
            Msg::Used { call, command, input, .. } if command == "open" => return called(call, &input),
            Msg::Edited { field, from, to, text } => {
                if let Some(buffer) = self.by_field(&field) {
                    let to = to.min(buffer.text.len());
                    buffer.typed(from, to, &text);
                    let key = buffer.key;
                    if self.ghost.typed(from, to, &text) {
                        self.ask_ghost(key);
                    }
                    self.complete_after(key, from, to, &text);
                }
            }
            Msg::Selected { field, from, to } => {
                if let Some(buffer) = self.by_field(&field) {
                    buffer.selected = (from.min(buffer.text.len()), to.min(buffer.text.len()));
                    let (selected, key) = (buffer.selected, buffer.key);
                    if self.ghost.shown.as_ref().is_some_and(|(at, _)| selected != (*at, *at)) {
                        self.ghost.let_go();
                    }
                    if self.completing.as_ref().is_some_and(|c| c.key != key || selected.0 != selected.1 || selected.1 < c.start) {
                        self.close_completion();
                    }
                }
            }
            Msg::Peek { asked, on: Peek::Field { id, at, word } } => self.peek(asked, &id, at, word),
            Msg::Props(props) => {
                if let Some(path) = props["path"].as_str() {
                    self.open(path.to_string(), place_in(&props), &mut out);
                }
            }
            Msg::FilesChanged => {
                for buffer in self.buffers.iter_mut().filter(|buffer| buffer.writing.is_none() && !buffer.loading) {
                    buffer.read();
                }
            }
            Msg::Key { field: Some(field), key: Key::Shortcut(keys) }
                if self.is_buffer(&field) && self.completing.is_some() && complete::KEYS.contains(&keys.as_str()) =>
            {
                match keys.as_str() {
                    "up" | "ctrl-p" => self.completing.as_mut().map(|c| c.step(-1)).unwrap_or_default(),
                    "down" | "ctrl-n" => self.completing.as_mut().map(|c| c.step(1)).unwrap_or_default(),
                    "tab" | "enter" => self.take_completion(&mut out),
                    _ => self.close_completion(),
                }
            }
            Msg::Key { field: Some(field), key: Key::Shortcut(keys) } if self.is_buffer(&field) => match keys.as_str() {
                "cmd-s" => self.buffer_mut().write(),
                "cmd-click" => self.find_definition(),
                "cmd-f" => self.seek(find::Kind::Find, &mut out),
                "cmd-alt-f" => {
                    let with = self.seek.as_ref().and_then(|seek| seek.replacing.clone()).unwrap_or_default();
                    self.seek(find::Kind::Find, &mut out);
                    if let Some(seek) = &mut self.seek {
                        seek.replacing = Some(with.clone());
                    }
                    out.push(Cmd::SetField { id: find::REPLACE.into(), text: with });
                }
                "cmd-l" => self.seek(find::Kind::Line, &mut out),
                "cmd-shift-]" => self.step(1, &mut out),
                "cmd-shift-[" => self.step(-1, &mut out),
                "cmd-shift-w" => self.close(self.current, &mut out),
                "cmd-shift-v" => {
                    self.previewing = !self.previewing;
                    out.push(Cmd::Save);
                }
                ghost::TAKE => self.take_ghost(&mut out),
                ghost::LET_GO => self.ghost.let_go(),
                _ => {}
            },
            Msg::Pressed(press) => {
                if let Some(ix) = press.strip_prefix("buffer:").and_then(|key| self.ix_of(key)) {
                    self.show(ix, &mut out);
                } else if let Some(ix) = press.strip_prefix("close:").and_then(|key| self.ix_of(key)) {
                    self.close(ix, &mut out);
                }
            }
            Msg::Typed { field, text } if field == find::REPLACE => {
                if let Some(seek) = &mut self.seek {
                    seek.replacing = Some(text);
                }
            }
            Msg::Entered { field, text, when } if field == find::REPLACE => {
                if let Some(seek) = &mut self.seek {
                    seek.replacing = Some(text);
                }
                match when {
                    When::Now => self.replace_all(&mut out),
                    _ => self.replace_one(&mut out),
                }
            }
            Msg::Typed { field, text } if field == find::FIND || field == find::LINE => self.sought(text, &mut out),
            Msg::Entered { field, text, when } if field == find::FIND => {
                self.sought(text, &mut out);
                self.next(when != When::Now, &mut out);
            }
            Msg::Entered { field, text, .. } if field == find::LINE => {
                let buffer = self.buffer_mut();
                if let Some(at) = find::place(&buffer.text, &text) {
                    out.push(Cmd::Select { id: buffer.field(), from: at, to: at });
                    buffer.selected = (at, at);
                }
                self.close_seek(&mut out);
            }
            Msg::Key { field: Some(field), key } if field == find::FIND || field == find::LINE || field == find::REPLACE => match key {
                Key::Escape => self.close_seek(&mut out),
                Key::Down => self.next(true, &mut out),
                Key::Up => self.next(false, &mut out),
                _ => {}
            },
            Msg::Closing => {
                for buffer in self.buffers.iter_mut().filter(|buffer| buffer.edited()) {
                    buffer.write();
                }
            }
            _ => {}
        }
        out
    }

    fn view(&self) -> View {
        let title = self.buffers.get(self.current).map_or("Editor", Buffer::name).to_string();
        View { title, listed: !self.buffers.is_empty(), ui: Some(self.layout()), ..View::default() }
    }

    fn marks(&self) -> Vec<(String, Vec<Mark>)> {
        self.buffers.get(self.current).map(|buffer| (buffer.field(), self.shown_marks())).into_iter().collect()
    }

    fn save(&self) -> Option<String> {
        (!self.buffers.is_empty()).then(|| {
            let paths: Vec<&str> = self.buffers.iter().map(|buffer| buffer.path.as_str()).collect();
            json!({ "buffers": paths, "current": self.current, "preview": self.previewing }).to_string()
        })
    }
}

fn place_in(props: &Value) -> Option<(usize, usize)> {
    let at = &props["at"];
    Some((at["line"].as_u64()? as usize, at["character"].as_u64().unwrap_or(0) as usize))
}

fn called(call: u64, input: &Value) -> Vec<Cmd> {
    match input["path"].as_str() {
        Some(path) if path.starts_with('/') => {
            let mut props = json!({ "path": path });
            if let Some(line) = input["line"].as_u64() {
                let column = input["column"].as_u64().unwrap_or(1);
                props["at"] = json!({ "line": line.saturating_sub(1), "character": column.saturating_sub(1) });
            }
            let at = input["line"].as_u64().map_or(String::new(), |line| format!(", at line {line}"));
            vec![Cmd::Start { plugin: "editor".into(), props }, tau_sdk::reply(call, Ok(format!("{path} is open in the editor{at}, beside this session.")))]
        }
        Some(_) => vec![tau_sdk::reply(call, Err("give the file's full path".into()))],
        None => vec![tau_sdk::reply(call, Err("missing `path`".into()))],
    }
}

impl Editor {
    /// What's on disk of buffer `key`, read: the cursor put where it was asked to be, and there
    /// if it's shown.
    fn came(&mut self, key: u64, text: Result<String, String>, out: &mut Vec<Cmd>) {
        let current = self.buffers.get(self.current).is_some_and(|buffer| buffer.key == key);
        if let Some(buffer) = self.by_key(key)
            && buffer.came(text, out)
            && current
        {
            out.push(Cmd::FocusField(buffer.field()));
        }
    }

    fn buffer(&self) -> &Buffer {
        &self.buffers[self.current]
    }

    fn buffer_mut(&mut self) -> &mut Buffer {
        &mut self.buffers[self.current]
    }

    fn is_buffer(&self, field: &str) -> bool {
        self.buffers.iter().any(|buffer| buffer.field() == field)
    }

    fn by_field(&mut self, field: &str) -> Option<&mut Buffer> {
        self.buffers.iter_mut().find(|buffer| buffer.field() == field)
    }

    fn by_key(&mut self, key: u64) -> Option<&mut Buffer> {
        self.buffers.iter_mut().find(|buffer| buffer.key == key)
    }

    fn ix_of(&self, key: &str) -> Option<usize> {
        let key: u64 = key.parse().ok()?;
        self.buffers.iter().position(|buffer| buffer.key == key)
    }

    fn add(&mut self, path: String, at: Option<(usize, usize)>, out: &mut Vec<Cmd>) -> usize {
        self.made += 1;
        self.buffers.push(Buffer::new(self.made, path, at));
        out.push(Cmd::Save);
        self.buffers.len() - 1
    }

    /// The file shown: its buffer if it has one, else a new one; at `at`, if given.
    fn open(&mut self, path: String, at: Option<(usize, usize)>, out: &mut Vec<Cmd>) {
        let ix = match self.buffers.iter().position(|buffer| buffer.path == path) {
            Some(ix) => {
                let buffer = &mut self.buffers[ix];
                if at.is_some() {
                    buffer.at = at;
                    if !buffer.loading {
                        buffer.go_to_place(out);
                    }
                }
                ix
            }
            None => self.add(path, at, out),
        };
        self.show(ix, out);
    }

    fn show(&mut self, ix: usize, out: &mut Vec<Cmd>) {
        if ix >= self.buffers.len() {
            return;
        }
        if ix != self.current {
            self.seek = None;
            self.ghost.let_go();
            self.close_completion();
            self.current = ix;
            out.push(Cmd::Save);
        }
        out.push(Cmd::FocusField(self.buffer().field()));
    }

    fn step(&mut self, by: isize, out: &mut Vec<Cmd>) {
        let count = self.buffers.len() as isize;
        if count > 1 {
            self.show((self.current as isize + by).rem_euclid(count) as usize, out);
        }
    }

    fn close(&mut self, ix: usize, out: &mut Vec<Cmd>) {
        if ix >= self.buffers.len() {
            return;
        }
        self.buffers.remove(ix).close();
        if self.buffers.is_empty() {
            return out.push(Cmd::Send { to: To::Owner, body: Message::Close });
        }
        if ix == self.current {
            self.seek = None;
        }
        let current = if ix < self.current || self.current >= self.buffers.len() { self.current.saturating_sub(1) } else { self.current };
        self.current = usize::MAX;
        self.show(current.min(self.buffers.len() - 1), out);
    }
}

tau_sdk::app!(Editor);
