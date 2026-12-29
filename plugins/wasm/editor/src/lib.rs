mod buffer;
mod find;
mod ghost;
mod writing;

use serde_json::{Value, json};
use tau_protocol::size;
use tau_protocol::{Cmd, Color, Command, Entry, Flags, Key, Length, Manifest, Mark, Message, Msg, Node, Overflow, Part, Skill, To, View, When, div, text};
use tau_sdk::{App, Calls, files};

use buffer::Buffer;
#[cfg(test)]
use buffer::{SAVE_AFTER, merged};

const KEYS: [&str; 8] = ["cmd-s", "cmd-f", "cmd-alt-f", "cmd-l", "cmd-shift-]", "cmd-shift-[", "cmd-shift-w", "cmd-shift-v"];

/// The files open, each a buffer: one shown, the others kept as they are, a tab each.
#[derive(Default)]
pub struct Editor {
    buffers: Vec<Buffer>,
    current: usize,
    made: u64,
    seek: Option<find::Seek>,
    marked: Vec<Mark>,
    /// A Typst file's shown typeset beside it, as it's written.
    previewing: bool,
    /// The files read and written, by the path each is of; and what's likely typed next, asked for.
    disk: Calls<Disk>,
    ghost: ghost::Ghost,
}

#[derive(Clone, Debug)]
enum Disk {
    Read(String),
    Wrote(String),
    /// What's likely typed next, the `asked`th time, at the cursor's place then.
    Ghost(u64, usize),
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
        let uses = vec!["files.read".into(), "files.write".into(), "ghost.complete".into()];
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
        editor.number(&mut out);
        (editor, out)
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        let mut out = vec![];
        match msg {
            Msg::Used { call, command, input, .. } if command == "open" => return called(call, &input),
            Msg::Edited { field, from, to, text } => {
                if let Some(buffer) = self.by_field(&field) {
                    let to = to.min(buffer.text.len());
                    buffer.typed(from, to, &text, &mut out);
                    let key = buffer.key;
                    if self.ghost.typed(from, to, &text) {
                        out.push(Cmd::Wake { after: ghost::PAUSE, tag: format!("ghost:{key}:{}", self.ghost.asked) });
                    }
                }
            }
            Msg::Selected { field, from, to } => {
                if let Some(buffer) = self.by_field(&field) {
                    buffer.selected = (from.min(buffer.text.len()), to.min(buffer.text.len()));
                    let selected = buffer.selected;
                    if self.ghost.shown.as_ref().is_some_and(|(at, _)| selected != (*at, *at)) {
                        self.ghost.let_go();
                    }
                }
            }
            Msg::Props(props) => {
                if let Some(path) = props["path"].as_str() {
                    self.open(path.to_string(), place_in(&props), &mut out);
                }
            }
            Msg::FilesChanged => {
                for buffer in self.buffers.iter().filter(|buffer| buffer.writing.is_none() && !buffer.loading) {
                    out.push(files::read(&buffer.path));
                }
            }
            Msg::Key { field: Some(field), key: Key::Shortcut(keys) } if self.is_buffer(&field) => match keys.as_str() {
                "cmd-s" => self.buffer_mut().write(&mut out),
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
            Msg::Woke(tag) => self.woke(&tag, &mut out),
            Msg::Closing => {
                for buffer in self.buffers.iter_mut().filter(|buffer| buffer.edited()) {
                    buffer.write(&mut out);
                }
            }
            Msg::Reply { call, part: Part::Done(said) } => match self.disk.done(call) {
                Some(Disk::Read(path)) => self.read(&path, files::text(said), &mut out),
                Some(Disk::Ghost(asked, at)) => self.ghost_said(asked, at, said),
                Some(Disk::Wrote(path)) => {
                    if let Some(buffer) = self.buffers.iter_mut().find(|buffer| buffer.path == path) {
                        buffer.wrote(said.map(|_| ()));
                    }
                }
                None => {}
            },
            _ => {}
        }
        self.mark(&mut out);
        self.number(&mut out);
        out
    }

    fn view(&self) -> View {
        let title = self.buffers.get(self.current).map_or("Editor", Buffer::name).to_string();
        View { title, listed: !self.buffers.is_empty(), ui: Some(self.layout()), ..View::default() }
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
    fn read(&mut self, path: &str, text: Result<String, String>, out: &mut Vec<Cmd>) {
        let current = self.buffers.get(self.current).map(|buffer| buffer.key);
        if let Some(buffer) = self.buffers.iter_mut().find(|buffer| buffer.path == path) {
            let focused = Some(buffer.key) == current;
            buffer.read(text, focused, out);
        }
    }

    fn number(&mut self, out: &mut [Cmd]) {
        self.disk.number(out, |command, input| match command {
            "files.read" => Some(Disk::Read(files::path(input))),
            "files.write" => Some(Disk::Wrote(files::path(input))),
            _ => None,
        });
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

    fn ix_of(&self, key: &str) -> Option<usize> {
        let key: u64 = key.parse().ok()?;
        self.buffers.iter().position(|buffer| buffer.key == key)
    }

    fn add(&mut self, path: String, at: Option<(usize, usize)>, out: &mut Vec<Cmd>) -> usize {
        self.made += 1;
        self.buffers.push(Buffer::new(self.made, path, at, out));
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
                        buffer.go_to_place(true, out);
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
            if !self.marked.is_empty() && self.current < self.buffers.len() {
                out.push(Cmd::Mark { id: self.buffer().field(), marks: vec![] });
            }
            self.marked.clear();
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
        let mut gone = self.buffers.remove(ix);
        if gone.edited() {
            gone.write(out);
        }
        if self.buffers.is_empty() {
            return out.push(Cmd::Send { to: To::Owner, body: Message::Close });
        }
        if ix == self.current {
            self.seek = None;
            self.marked.clear();
        }
        let current = if ix < self.current || self.current >= self.buffers.len() { self.current.saturating_sub(1) } else { self.current };
        self.current = usize::MAX;
        self.show(current.min(self.buffers.len() - 1), out);
    }

    fn woke(&mut self, tag: &str, out: &mut Vec<Cmd>) {
        let mut parts = tag.split(':');
        let (what, key, version) = (parts.next().unwrap_or_default(), parts.next().and_then(|key| key.parse::<u64>().ok()), parts.next());
        if what == "ghost" {
            return self.ask_ghost(key, version.and_then(|v| v.parse().ok()), out);
        }
        let Some(buffer) = key.and_then(|key| self.buffers.iter_mut().find(|buffer| buffer.key == key)) else { return };
        match what {
            "save" if version.and_then(|v| v.parse().ok()) == Some(buffer.version) && buffer.edited() => buffer.write(out),
            "look" => buffer.look(out),
            _ => {}
        }
    }

    fn found(&self) -> Vec<std::ops::Range<usize>> {
        match (&self.seek, self.buffers.get(self.current)) {
            (Some(seek), Some(buffer)) if seek.kind == find::Kind::Find => find::found(&buffer.text, &seek.typed),
            _ => vec![],
        }
    }

    fn seek(&mut self, kind: find::Kind, out: &mut Vec<Cmd>) {
        let buffer = self.buffer();
        let (from, to) = (buffer.selected.0.min(buffer.selected.1), buffer.selected.0.max(buffer.selected.1));
        let picked = buffer.text.get(from..to).filter(|picked| !picked.is_empty() && !picked.contains('\n')).map(str::to_string);
        let typed = match (kind, picked, &self.seek) {
            (find::Kind::Find, Some(picked), _) => picked,
            (_, _, Some(seek)) if seek.kind == kind => seek.typed.clone(),
            _ => String::new(),
        };
        let seek = find::Seek { kind, typed: typed.clone(), current: None, replacing: None };
        out.extend([Cmd::SetField { id: seek.field().into(), text: typed }, Cmd::FocusField(seek.field().into())]);
        self.seek = Some(seek);
        if kind == find::Kind::Find {
            let found = self.found();
            if let Some(seek) = &mut self.seek {
                seek.current = found.iter().position(|hit| hit.start == from).or_else(|| find::first_from(&found, from));
            }
        }
    }

    fn sought(&mut self, typed: String, out: &mut Vec<Cmd>) {
        let Some(seek) = &mut self.seek else { return };
        if seek.typed == typed {
            return;
        }
        seek.typed = typed;
        if seek.kind != find::Kind::Find {
            return;
        }
        let found = self.found();
        let selected = self.buffer().selected;
        let current = find::first_from(&found, selected.0.min(selected.1));
        self.go_to(current, &found, out);
    }

    fn next(&mut self, forward: bool, out: &mut Vec<Cmd>) {
        let found = self.found();
        let current = find::step(&found, self.seek.as_ref().and_then(|seek| seek.current), forward);
        self.go_to(current, &found, out);
    }

    fn go_to(&mut self, current: Option<usize>, found: &[std::ops::Range<usize>], out: &mut Vec<Cmd>) {
        if let Some(seek) = &mut self.seek {
            seek.current = current;
        }
        if let Some(hit) = current.and_then(|ix| found.get(ix)) {
            let buffer = self.buffer_mut();
            buffer.selected = (hit.start, hit.end);
            out.push(Cmd::Select { id: buffer.field(), from: hit.start, to: hit.end });
        }
    }

    /// The match found now replaced, and on to the next.
    fn replace_one(&mut self, out: &mut Vec<Cmd>) {
        let found = self.found();
        let Some(with) = self.seek.as_ref().and_then(|seek| seek.replacing.clone()) else { return };
        let Some(hit) = self.seek.as_ref().and_then(|seek| seek.current).and_then(|ix| found.get(ix)).cloned() else { return };
        let buffer = self.buffer_mut();
        out.push(Cmd::Edit { id: buffer.field(), from: hit.start, to: hit.end, text: with.clone() });
        buffer.typed(hit.start, hit.end, &with, out);
        let found = self.found();
        let next = find::first_from(&found, hit.start + with.len());
        self.go_to(next, &found, out);
    }

    /// Every match replaced, as one change.
    fn replace_all(&mut self, out: &mut Vec<Cmd>) {
        let found = self.found();
        let Some(with) = self.seek.as_ref().and_then(|seek| seek.replacing.clone()) else { return };
        let (Some(first), Some(last)) = (found.first().cloned(), found.last().cloned()) else { return };
        let buffer = self.buffer_mut();
        let mut text = String::new();
        let mut from = first.start;
        for hit in &found {
            text.push_str(&buffer.text[from..hit.start]);
            text.push_str(&with);
            from = hit.end;
        }
        out.push(Cmd::Edit { id: buffer.field(), from: first.start, to: last.end, text: text.clone() });
        buffer.typed(first.start, last.end, &text, out);
        if let Some(seek) = &mut self.seek {
            seek.current = None;
        }
    }

    fn close_seek(&mut self, out: &mut Vec<Cmd>) {
        self.seek = None;
        if let Some(buffer) = self.buffers.get(self.current) {
            out.push(Cmd::FocusField(buffer.field()));
        }
    }

    /// Typing paused, the `asked`th time, in buffer `key`: what's likely typed next is asked for,
    /// if it's still the one shown, nothing's selected, and there's room for more on the line.
    fn ask_ghost(&mut self, key: Option<u64>, asked: Option<u64>, out: &mut Vec<Cmd>) {
        let Some(buffer) = self.buffers.get(self.current).filter(|buffer| Some(buffer.key) == key) else { return };
        let (at, to) = buffer.selected;
        if asked != Some(self.ghost.asked) || self.ghost.off || at != to || !ghost::room_after(&buffer.text, at) {
            return;
        }
        let input = json!({ "path": buffer.path, "text": buffer.text, "at": at });
        out.push(self.disk.using("ghost.complete", input, Disk::Ghost(self.ghost.asked, at)));
    }

    /// What's likely typed next, said: shown, if nothing's happened since it was asked for.
    fn ghost_said(&mut self, asked: u64, at: usize, said: Result<Value, String>) {
        let still = asked == self.ghost.asked && self.buffers.get(self.current).is_some_and(|buffer| buffer.selected == (at, at));
        match said {
            Ok(Value::String(text)) if still && !text.trim().is_empty() => self.ghost.shown = Some((at, text)),
            Err(why) if why.contains("no model") || why.contains("may not use") || why.contains("there's no command") => self.ghost.off = true,
            _ => {}
        }
    }

    /// What's shown grey, taken: typed in, the cursor after it.
    fn take_ghost(&mut self, out: &mut Vec<Cmd>) {
        let Some((at, text)) = self.ghost.shown.clone() else { return };
        self.ghost.let_go();
        let buffer = self.buffer_mut();
        if buffer.selected != (at, at) || at > buffer.text.len() {
            return;
        }
        out.push(Cmd::Edit { id: buffer.field(), from: at, to: at, text: text.clone() });
        buffer.typed(at, at, &text, out);
        let after = at + text.len();
        buffer.selected = (after, after);
        out.push(Cmd::Select { id: buffer.field(), from: after, to: after });
    }

    fn mark(&mut self, out: &mut Vec<Cmd>) {
        let Some(buffer) = self.buffers.get(self.current) else { return };
        let mut marks = find::marks(&self.found(), self.seek.as_ref().and_then(|seek| seek.current));
        marks.extend(self.ghost.mark());
        if marks != self.marked {
            self.marked = marks.clone();
            out.push(Cmd::Mark { id: buffer.field(), marks });
        }
    }

    fn tabs(&self) -> Option<Node> {
        if self.buffers.len() < 2 {
            return None;
        }
        let tab = |ix: usize, buffer: &Buffer| {
            let shown = ix == self.current;
            let name = buffer.name().to_string();
            div()
                .row()
                .gap(8)
                .center()
                .pad(12, 5)
                .fill(if shown { Color::Background } else { Color::Surface })
                .press(format!("buffer:{}", buffer.key))
                .hover(Color::Background)
                .child(text(name).color(if shown { Color::Foreground } else { Color::Muted }))
                .child(div().child(text("×").color(Color::Dim)).press(format!("close:{}", buffer.key)).pad(4, 0).round(3).hover(Color::User))
        };
        Some(div().row().size(size::SMALL).fill(Color::Surface).children(self.buffers.iter().enumerate().map(|(ix, buffer)| tab(ix, buffer))).into())
    }

    fn layout(&self) -> Node {
        let Some(buffer) = self.buffers.get(self.current) else {
            return div().grow().center().child(text("Nothing open").color(Color::Dim)).into();
        };
        let editor = Node::Editor(tau_protocol::Editor {
            id: buffer.field(),
            size: Some(size::BODY),
            keys: KEYS.iter().chain(self.ghost.shown.as_ref().map_or(&[][..], |_| &[ghost::TAKE, ghost::LET_GO][..])).map(|keys| keys.to_string()).collect(),
            language: Some(buffer.path.clone()),
            code: true,
            ..tau_protocol::Editor::default()
        });
        let state = match &buffer.failed {
            Some(failed) => text(failed.clone()).color(Color::Danger),
            None => text(""),
        };
        let (line, column) = buffer.place();
        let bar = div()
            .row()
            .gap(12)
            .center()
            .pad(16, 4)
            .size(size::SMALL)
            .fill(Color::Surface)
            .child(text(buffer.path.clone()).color(Color::Muted))
            .child(state.grow())
            .child(text(format!("{line}:{column}")).color(Color::Dim));
        let typst = buffer.path.ends_with(".typ");
        let written = match self.previewing && typst {
            true => {
                let half = |s: &mut tau_protocol::Style| (s.min_width, s.min_height) = (Some(Length::Rem(0.)), Some(Length::Rem(0.)));
                let root = buffer.path.rsplit_once('/').map(|(folder, _)| if folder.is_empty() { "/".to_string() } else { folder.to_string() });
                let shown = Node::Preview { field: buffer.field(), root };
                let pane = div().id(format!("preview:{}", buffer.key)).grow().pad(24, 24).fill(Color::Surface).child(shown).style(|s| {
                    half(s);
                    s.overflow_y = Some(Overflow::Scroll);
                });
                div().row().grow().child(div().grow().child(editor).style(half)).child(pane).style(|s| s.min_height = Some(Length::Rem(0.)))
            }
            false => div().grow().child(editor).style(|s| s.min_height = Some(Length::Rem(0.))),
        };
        let writing = div().grow().children(self.tabs()).child(written).child(bar);
        match &self.seek {
            Some(seek) => writing.child(seek.view(&self.found())).into(),
            None => writing.into(),
        }
    }
}

tau_sdk::app!(Editor);

#[cfg(test)]
mod tests {
    const TEXT: &str = "text:1";

    #[test]
    fn a_place_it_is_given_is_where_the_cursor_goes_once_the_text_is_read() {
        let (mut editor, out) = Editor::init(Flags { props: json!({ "path": "/d/a.rs", "at": { "line": 1, "character": 2 } }), ..Flags::default() });
        let read = read_as(&mut editor, &out, "/d/a.rs", Ok("aé\nbéc\n"));
        assert!(read.contains(&Cmd::Select { id: TEXT.into(), from: 7, to: 7 }), "{read:?}");
        let moved = editor.update(Msg::Props(json!({ "path": "/d/a.rs", "at": { "line": 0, "character": 1 } })), 0);
        assert!(moved.contains(&Cmd::Select { id: TEXT.into(), from: 1, to: 1 }), "{moved:?}");
    }

    use super::*;

    #[test]
    fn an_editor_without_a_file_closes() {
        let (_, out) = Editor::init(Flags::default());
        assert!(out.contains(&Cmd::Send { to: To::Owner, body: Message::Close }));
    }

    fn given(path: &str, text: &str) -> (Editor, Vec<Cmd>) {
        let (mut editor, mut out) = Editor::init(Flags { props: json!({ "path": path }), ..Flags::default() });
        let read = read_as(&mut editor, &out, path, Ok(text));
        out.extend(read);
        (editor, out)
    }

    fn used<'a>(out: &'a [Cmd], command: &str, path: &str) -> Option<(u64, &'a Value)> {
        out.iter().find_map(|cmd| match cmd {
            Cmd::Use { call, command: used, input } if used == command && input["path"] == path => Some((*call, input)),
            _ => None,
        })
    }

    fn reads(out: &[Cmd], path: &str) -> bool {
        used(out, "files.read", path).is_some()
    }

    fn writes(out: &[Cmd], path: &str, text: &str) -> bool {
        used(out, "files.write", path).is_some_and(|(_, input)| input["content"] == text)
    }

    fn read_as(editor: &mut Editor, out: &[Cmd], path: &str, text: Result<&str, &str>) -> Vec<Cmd> {
        let (call, _) = used(out, "files.read", path).expect("a read");
        editor.update(Msg::Reply { call, part: Part::Done(text.map(|text| json!(text)).map_err(String::from)) }, 0)
    }

    fn typed(editor: &mut Editor, from: usize, to: usize, text: &str) -> Vec<Cmd> {
        let mut out = editor.update(Msg::Edited { field: TEXT.into(), from, to, text: text.into() }, 0);
        let at = from + text.len();
        out.extend(editor.update(Msg::Selected { field: TEXT.into(), from: at, to: at }, 0));
        out
    }

    #[test]
    fn a_call_opens_a_session_beside_the_models() {
        let opened = Editor::default().update(Msg::Used { call: 4, command: "open".into(), input: json!({ "path": "/d/a.typ" }), caller: 1 }, 0);
        assert_eq!(opened[0], Cmd::Start { plugin: "editor".into(), props: json!({ "path": "/d/a.typ" }) });
        assert!(matches!(&opened[1], Cmd::Reply { call: 4, part: Part::Done(Ok(_)) }));
        assert!(matches!(&called(5, &json!({ "path": "a.typ" }))[..], [Cmd::Reply { call: 5, part: Part::Done(Err(_)) }]));
    }

    #[test]
    fn what_is_typed_is_saved_and_the_editor_colours_it_as_its_language() {
        let (mut editor, opened) = given("/d/main.rs", "fn main() {}\n");
        assert!(opened.contains(&Cmd::SetField { id: TEXT.into(), text: "fn main() {}\n".into() }));
        assert!(format!("{:?}", editor.view().ui).contains("language: Some(\"/d/main.rs\")"));
        let after = typed(&mut editor, 13, 13, "x");
        assert!(after.contains(&Cmd::Wake { after: SAVE_AFTER, tag: format!("save:1:{}", editor.buffer().version) }));
        assert!(editor.update(Msg::Woke("save:1:1".into()), 0).iter().all(|cmd| !matches!(cmd, Cmd::Use { .. })), "an older change's wait");
        let saved = editor.update(Msg::Woke(format!("save:1:{}", editor.buffer().version)), 0);
        assert!(writes(&saved, "/d/main.rs", "fn main() {}\nx"));
        let (call, _) = used(&saved, "files.write", "/d/main.rs").unwrap();
        editor.update(Msg::Reply { call, part: Part::Done(Ok(json!("Wrote it"))) }, 0);
        assert!(!editor.buffer().edited());
        assert_eq!(editor.buffer().place(), (2, 2));
    }

    #[test]
    fn command_f_finds_and_steps_through_and_command_l_goes_to_a_line() {
        let (mut editor, _) = given("/d/a.rs", "let a = 1;\nlet b = a;\nA\n");
        let key = |editor: &mut Editor, keys: &str| editor.update(Msg::Key { field: Some(TEXT.into()), key: Key::Shortcut(keys.into()) }, 0);
        let opened = key(&mut editor, "cmd-f");
        assert!(opened.contains(&Cmd::FocusField(find::FIND.into())));
        let typed = editor.update(Msg::Typed { field: find::FIND.into(), text: "a".into() }, 0);
        assert!(typed.contains(&Cmd::Select { id: TEXT.into(), from: 4, to: 5 }));
        assert!(typed.iter().any(|cmd| matches!(cmd, Cmd::Mark { marks, .. } if marks.len() == 3)), "{typed:?}");
        let next = editor.update(Msg::Entered { field: find::FIND.into(), text: "a".into(), when: When::Next }, 0);
        assert!(next.contains(&Cmd::Select { id: TEXT.into(), from: 19, to: 20 }));
        let back = editor.update(Msg::Key { field: Some(find::FIND.into()), key: Key::Up }, 0);
        assert!(back.contains(&Cmd::Select { id: TEXT.into(), from: 4, to: 5 }));
        let closed = editor.update(Msg::Key { field: Some(find::FIND.into()), key: Key::Escape }, 0);
        assert!(closed.contains(&Cmd::FocusField(TEXT.into())) && closed.iter().any(|cmd| matches!(cmd, Cmd::Mark { marks, .. } if marks.is_empty())));
        key(&mut editor, "cmd-l");
        let gone = editor.update(Msg::Entered { field: find::LINE.into(), text: "2:5".into(), when: When::Next }, 0);
        assert!(gone.contains(&Cmd::Select { id: TEXT.into(), from: 15, to: 15 }));
    }

    #[test]
    fn what_changes_on_disk_comes_in() {
        let (mut editor, _) = given("/d/a.typ", "one\ntwo\n");
        typed(&mut editor, 0, 0, "1 ");
        let looked = editor.update(Msg::Woke("look:1".into()), 0);
        let read = read_as(&mut editor, &looked, "/d/a.typ", Ok("one\ntwo\nthree\n"));
        assert!(read.contains(&Cmd::Edit { id: TEXT.into(), from: 10, to: 10, text: "three\n".into() }));
        assert_eq!(editor.buffer().text, "1 one\ntwo\nthree\n");
        assert!(editor.buffer().edited(), "what was typed is still to be saved");
    }

    #[test]
    fn it_opens_what_it_had_again_and_makes_what_is_not_there() {
        let (editor, _) = given("/d/a.typ", "x");
        let (_, again) = Editor::init(Flags { saved: editor.save(), ..Flags::default() });
        assert!(reads(&again, "/d/a.typ"));
        let (mut new, out) = Editor::init(Flags { props: json!({ "path": "/d/new.typ" }), ..Flags::default() });
        let read = read_as(&mut new, &out, "/d/new.typ", Err("No such file or directory (os error 2)"));
        assert!(writes(&read, "/d/new.typ", ""));
    }

    #[test]
    fn a_file_an_agent_may_have_changed_is_read_at_once_without_a_second_look_set() {
        let (mut editor, _) = given("/tmp/a.typ", "Wings");
        let out = editor.update(Msg::FilesChanged, 0);
        assert_eq!(out.iter().filter(|cmd| matches!(cmd, Cmd::Use { input, .. } if input["path"] == "/tmp/a.typ")).count(), 1);
        let read = read_as(&mut editor, &out, "/tmp/a.typ", Ok("Wings, changed"));
        assert_eq!(editor.buffer().text, "Wings, changed");
        assert!(!read.iter().any(|cmd| matches!(cmd, Cmd::Wake { tag, .. } if tag == "look:1")), "the look it already has goes on");
        let looked = editor.update(Msg::Woke("look:1".into()), 0);
        let read = read_as(&mut editor, &looked, "/tmp/a.typ", Ok("Wings, changed"));
        assert!(read.iter().any(|cmd| matches!(cmd, Cmd::Wake { tag, .. } if tag == "look:1")), "and the next set");
    }

    #[test]
    fn changes_in_different_places_are_both_kept() {
        assert_eq!(merged("a b c", "A b c", "a b C").as_deref(), Some("A b C"));
        assert_eq!(merged("a b c", "a b c!", "a b c").as_deref(), Some("a b c!"));
        assert_eq!(merged("a b c", "a X c", "a Y c"), None);
    }

    #[test]
    fn files_opened_join_the_editor_as_buffers_each_kept_as_it_is() {
        let (mut editor, _) = given("/d/a.rs", "a\n");
        let opened = editor.update(Msg::Props(json!({ "path": "/d/b.rs", "at": { "line": 0, "character": 0 } })), 0);
        assert!(reads(&opened, "/d/b.rs") && opened.contains(&Cmd::FocusField("text:2".into())));
        read_as(&mut editor, &opened, "/d/b.rs", Ok("b\n"));
        assert_eq!((editor.buffers.len(), editor.buffer().path.as_str()), (2, "/d/b.rs"));
        editor.update(Msg::Edited { field: "text:1".into(), from: 0, to: 0, text: "x".into() }, 0);
        assert_eq!(editor.buffers[0].text, "xa\n", "what's typed goes to its own buffer");
        let back = editor.update(Msg::Props(json!({ "path": "/d/a.rs" })), 0);
        assert!(back.contains(&Cmd::FocusField("text:1".into())) && !reads(&back, "/d/a.rs"), "not opened twice");
        let stepped = editor.update(Msg::Key { field: Some("text:1".into()), key: Key::Shortcut("cmd-shift-]".into()) }, 0);
        assert!(stepped.contains(&Cmd::FocusField("text:2".into())));
        let (again, out) = Editor::init(Flags { saved: editor.save(), ..Flags::default() });
        assert!(reads(&out, "/d/a.rs") && reads(&out, "/d/b.rs"));
        assert_eq!(again.current, 1);
        let closed = editor.update(Msg::Pressed("close:2".into()), 0);
        assert!(closed.contains(&Cmd::FocusField("text:1".into())));
        let last = editor.update(Msg::Pressed("close:1".into()), 0);
        assert!(writes(&last, "/d/a.rs", "xa\n"), "saved as it closes");
        assert!(last.contains(&Cmd::Send { to: To::Owner, body: Message::Close }));
    }

    #[test]
    fn a_call_with_a_line_puts_the_cursor_there() {
        let opened = called(1, &json!({ "path": "/d/a.rs", "line": 3, "column": 5 }));
        assert_eq!(opened[0], Cmd::Start { plugin: "editor".into(), props: json!({ "path": "/d/a.rs", "at": { "line": 2, "character": 4 } }) });
    }

    #[test]
    fn command_option_f_replaces_one_at_a_time_or_all() {
        let (mut editor, _) = given("/d/a.rs", "let a = a + a;\n");
        editor.update(Msg::Key { field: Some(TEXT.into()), key: Key::Shortcut("cmd-alt-f".into()) }, 0);
        editor.update(Msg::Typed { field: find::FIND.into(), text: "a".into() }, 0);
        editor.update(Msg::Typed { field: find::REPLACE.into(), text: "b".into() }, 0);
        let one = editor.update(Msg::Entered { field: find::REPLACE.into(), text: "b".into(), when: When::Next }, 0);
        assert!(one.contains(&Cmd::Edit { id: TEXT.into(), from: 4, to: 5, text: "b".into() }), "{one:?}");
        assert_eq!(editor.buffer().text, "let b = a + a;\n");
        editor.update(Msg::Entered { field: find::REPLACE.into(), text: "bb".into(), when: When::Now }, 0);
        assert_eq!(editor.buffer().text, "let b = bb + bb;\n");
    }

    #[test]
    fn a_typst_file_is_shown_typeset_beside_it_when_asked() {
        let (mut editor, _) = given("/d/notes/a.typ", "= Hi\n");
        let shown = |editor: &Editor| serde_json::to_string(&editor.view()).unwrap();
        assert!(!shown(&editor).contains("Preview"));
        editor.update(Msg::Key { field: Some(TEXT.into()), key: Key::Shortcut("cmd-shift-v".into()) }, 0);
        assert!(shown(&editor).contains(r#""Preview":{"field":"text:1","root":"/d/notes"}"#), "{}", shown(&editor));
        let (again, _) = Editor::init(Flags { saved: editor.save(), ..Flags::default() });
        assert!(again.previewing, "kept");
        let (mut code, _) = given("/d/a.rs", "fn main() {}\n");
        code.previewing = true;
        assert!(!shown(&code).contains("Preview"), "only Typst");
    }
}
