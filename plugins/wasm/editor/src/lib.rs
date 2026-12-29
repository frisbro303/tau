mod buffer;
mod complete;
mod find;
mod ghost;
mod writing;

use serde_json::{Value, json};
use tau_protocol::size;
use tau_protocol::{Cmd, Color, Command, Entry, Flags, Key, Length, Manifest, Mark, Message, Msg, Node, Overflow, Peek, Skill, To, View, When, div, text};
use tau_sdk::App;
use tau_sdk::tasks::{self, Task, sleep, uses};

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
    marked: Vec<Mark>,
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
        self.mark(&mut out);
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

/// What a task comes to, done with the editor: its marks told again, if that changed them.
fn then<T: Send + 'static>(done: impl FnOnce(&mut Editor, T, &mut Vec<Cmd>) + Send + 'static) -> impl FnOnce(&mut Editor, T) -> Vec<Cmd> + Send + 'static {
    move |editor: &mut Editor, said: T| {
        let mut out = vec![];
        done(editor, said, &mut out);
        editor.mark(&mut out);
        out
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

    /// The marks of the buffer shown, as they are now: told it, if they changed.
    fn shown_marks(&self) -> Vec<Mark> {
        let Some(buffer) = self.buffers.get(self.current) else { return vec![] };
        let mut marks: Vec<Mark> = buffer.marks().collect();
        marks.extend(find::marks(&self.found(), self.seek.as_ref().and_then(|seek| seek.current)));
        marks.extend(self.ghost.mark());
        marks.extend(self.completing.as_ref().filter(|c| c.key == buffer.key).map(Completing::mark));
        marks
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
        self.buffers.remove(ix).close();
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
        buffer.typed(hit.start, hit.end, &with);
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
        buffer.typed(first.start, last.end, &text);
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

    /// What's likely typed next in buffer `key`, asked for once typing pauses.
    fn ask_ghost(&mut self, key: u64) {
        self.ghost.asking = Some(tasks::spawn(sleep(ghost::PAUSE), move |editor: &mut Editor, ()| {
            editor.ghost_now(key);
            vec![]
        }));
    }

    /// Typing paused in buffer `key`: what's likely typed next asked for, if it's still the one
    /// shown, nothing's selected, and there's room for more on the line.
    fn ghost_now(&mut self, key: u64) {
        let Some(buffer) = self.buffers.get(self.current).filter(|buffer| buffer.key == key) else { return };
        let (at, to) = buffer.selected;
        if self.ghost.off || at != to || !ghost::room_after(&buffer.text, at) {
            return;
        }
        let input = json!({ "path": buffer.path, "text": buffer.text, "at": at });
        let said = then(move |editor: &mut Editor, said, _: &mut Vec<Cmd>| editor.ghost_said(key, at, said));
        self.ghost.asking = Some(tasks::spawn(uses("ghost.complete", input), said));
    }

    fn ghost_said(&mut self, key: u64, at: usize, said: Result<Value, String>) {
        self.ghost.asking = None;
        let still = self.buffers.get(self.current).is_some_and(|buffer| buffer.key == key && buffer.selected == (at, at));
        match said {
            Ok(Value::String(text)) if still && !text.trim().is_empty() => self.ghost.shown = Some((at, text)),
            Err(why) if why.contains("no model") || why.contains("may not use") || why.contains("there's no command") => self.ghost.off = true,
            _ => {}
        }
    }

    /// After `from..to` of buffer `key` became `text`: what could be typed narrowed, or asked
    /// for once typing pauses, or let go.
    fn complete_after(&mut self, key: u64, from: usize, to: usize, text: &str) {
        let Some(buffer) = self.buffers.get(self.current).filter(|buffer| buffer.key == key && buffer.served == Some(true)) else {
            return self.close_completion();
        };
        let mut chars = text.chars();
        let one = (from == to && chars.next().is_some() && chars.next().is_none())
            || (text.is_empty() && to > from && buffer.text[..from].chars().count() + 1 == buffer.text[..to.min(buffer.text.len())].chars().count());
        let at = if text.is_empty() { from } else { from + text.len() };
        if !one || at > buffer.text.len() {
            return self.close_completion();
        }
        let start = complete::word_start(&buffer.text, at);
        if let Some(completing) = &mut self.completing
            && completing.key == key
            && completing.start == start
            && completing.narrow(&buffer.text[start..at])
        {
            return;
        }
        self.completing = None;
        if !complete::worth_asking(&buffer.text, at) {
            return self.close_completion();
        }
        let input = json!({ "path": buffer.path, "text": buffer.text, "at": at });
        let work = async move {
            sleep(complete::PAUSE).await;
            uses("lsp.complete", input).await
        };
        self.asking =
            Some(tasks::spawn(work, then(move |editor: &mut Editor, said: Result<Value, String>, _: &mut Vec<Cmd>| editor.choices(key, start, said))));
    }

    /// What could be typed at the word starting at `start` in buffer `key`, said: shown, narrowed
    /// to what's typed of it, if the cursor's still in it.
    fn choices(&mut self, key: u64, start: usize, said: Result<Value, String>) {
        self.asking = None;
        let Some(buffer) = self.buffers.get(self.current).filter(|buffer| buffer.key == key) else { return };
        let (here, to) = buffer.selected;
        if here != to || here < start || complete::word_start(&buffer.text, here) != start {
            return;
        }
        let mut completing = Completing::new(key, start, complete::items(&said.unwrap_or_default()));
        if completing.narrow(&buffer.text[start..here]) {
            self.completing = Some(completing);
        }
    }

    fn close_completion(&mut self) {
        self.completing = None;
        self.asking = None;
    }

    /// What's picked, put in for the word typed so far.
    fn take_completion(&mut self, out: &mut Vec<Cmd>) {
        let Some(completing) = self.completing.take() else { return };
        self.asking = None;
        let Some(chosen) = completing.chosen().cloned() else { return };
        let Some(buffer) = self.buffers.get_mut(self.current).filter(|buffer| buffer.key == completing.key) else { return };
        let at = buffer.selected.1.min(buffer.text.len());
        let from =
            chosen.from.filter(|from| *from <= at && buffer.text.is_char_boundary(*from) && !buffer.text[*from..at].contains('\n')).unwrap_or(completing.start);
        out.push(Cmd::Edit { id: buffer.field(), from, to: at, text: chosen.insert.clone() });
        buffer.typed(from, at, &chosen.insert);
        let after = from + chosen.insert.len();
        buffer.selected = (after, after);
        out.push(Cmd::Select { id: buffer.field(), from: after, to: after });
    }

    /// Where what's at the cursor is made: gone to, in its buffer.
    fn find_definition(&mut self) {
        let buffer = self.buffer();
        if buffer.served != Some(true) {
            return;
        }
        let input = json!({ "path": buffer.path, "text": buffer.text, "at": buffer.selected.1 });
        let found = |editor: &mut Editor, said: Result<Value, String>, out: &mut Vec<Cmd>| {
            let found = said.ok().filter(Value::is_object).unwrap_or_default();
            if let Some(path) = found["path"].as_str() {
                let at = (found["line"].as_u64().unwrap_or(0) as usize, found["character"].as_u64().unwrap_or(0) as usize);
                editor.open(path.to_string(), Some(at), out);
            }
        };
        self.finding = Some(tasks::spawn(uses("lsp.definition", input), then(found)));
    }

    /// What the word at `at` in editor `field` is, as its server says.
    fn peek(&mut self, asked: u64, field: &str, at: usize, word: String) {
        let Some(buffer) = self.buffers.iter().find(|buffer| buffer.field() == field && buffer.served == Some(true)) else { return };
        let (line, column) = buffer::place(&buffer.text, at);
        let input = json!({ "path": buffer.path, "line": line + 1, "column": column, "word": word });
        let said =
            move |_: &mut Editor, said: Result<Value, String>| vec![Cmd::Peek { asked, typst: said.ok().and_then(|said| said.as_str().map(str::to_string)) }];
        tasks::spawn(uses("lsp.hover", input), said).detach();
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
        buffer.typed(at, at, &text);
        let after = at + text.len();
        buffer.selected = (after, after);
        out.push(Cmd::Select { id: buffer.field(), from: after, to: after });
    }

    fn mark(&mut self, out: &mut Vec<Cmd>) {
        let Some(buffer) = self.buffers.get(self.current) else { return };
        let marks = self.shown_marks();
        if marks != self.marked {
            self.marked = marks.clone();
            out.push(Cmd::Mark { id: buffer.field(), marks });
        }
    }

    /// The keys taken for what's shown at the cursor: what could be typed, or what's likely next.
    fn taking(&self) -> &'static [&'static str] {
        match (&self.completing, &self.ghost.shown) {
            (Some(_), _) => &complete::KEYS,
            (None, Some(_)) => &[ghost::TAKE, ghost::LET_GO],
            (None, None) => &[],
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
            keys: KEYS.iter().chain(self.taking()).map(|keys| keys.to_string()).collect(),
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
    use super::*;
    use tau_protocol::{Look, Part, Plugin};
    use tau_sdk::Runtime;

    const TEXT: &str = "text:1";

    /// The editor, run as tau runs it: its tasks going on as what they wait for comes.
    struct Run(Runtime<Editor>);

    impl Run {
        fn start(flags: Flags) -> (Run, Vec<Cmd>) {
            let mut run = Run(Runtime::default());
            let out = run.0.init(flags, 0).cmds;
            (run, out)
        }

        fn tell(&mut self, msg: Msg) -> Vec<Cmd> {
            self.0.update(msg, 0).cmds
        }

        fn editor(&self) -> &Editor {
            self.0.app().expect("started")
        }

        fn buffer(&self) -> &Buffer {
            self.editor().buffer()
        }

        fn answer(&mut self, out: &[Cmd], command: &str, said: Result<Value, &str>) -> Vec<Cmd> {
            let (call, _) = used(out, command).unwrap_or_else(|| panic!("no {command} in {out:?}"));
            self.tell(Msg::Reply { call, part: Part::Done(said.map_err(String::from)) })
        }

        /// What waits `after` milliseconds, woken.
        fn wake(&mut self, out: &[Cmd], after: u64) -> Vec<Cmd> {
            let tag = woken(out, after).unwrap_or_else(|| panic!("no wait of {after} in {out:?}"));
            self.tell(Msg::Woke(tag))
        }

        fn typed(&mut self, from: usize, to: usize, text: &str) -> Vec<Cmd> {
            let mut out = self.tell(Msg::Edited { field: TEXT.into(), from, to, text: text.into() });
            let at = from + text.len();
            out.extend(self.tell(Msg::Selected { field: TEXT.into(), from: at, to: at }));
            out
        }

        fn key(&mut self, keys: &str) -> Vec<Cmd> {
            self.tell(Msg::Key { field: Some(TEXT.into()), key: Key::Shortcut(keys.into()) })
        }
    }

    fn woken(out: &[Cmd], after: u64) -> Option<String> {
        out.iter().find_map(|cmd| match cmd {
            Cmd::Wake { after: waits, tag } if *waits == after => Some(tag.clone()),
            _ => None,
        })
    }

    fn used<'a>(out: &'a [Cmd], command: &str) -> Option<(u64, &'a Value)> {
        out.iter().find_map(|cmd| match cmd {
            Cmd::Use { call, command: used, input } if used == command => Some((*call, input)),
            _ => None,
        })
    }

    fn reads(out: &[Cmd], path: &str) -> bool {
        out.iter().any(|cmd| matches!(cmd, Cmd::Use { command, input, .. } if command == "files.read" && input["path"] == path))
    }

    fn writes(out: &[Cmd], path: &str, text: &str) -> bool {
        used(out, "files.write").is_some_and(|(_, input)| input["path"] == path && input["content"] == text)
    }

    fn read_as(run: &mut Run, out: &[Cmd], text: Result<&str, &str>) -> Vec<Cmd> {
        run.answer(out, "files.read", text.map(|text| json!(text)))
    }

    /// An editor with `path` open, read as `text`; what its language server's sent, left waiting.
    fn given(path: &str, text: &str) -> (Run, Vec<Cmd>) {
        let (mut run, mut out) = Run::start(Flags { props: json!({ "path": path }), ..Flags::default() });
        let read = read_as(&mut run, &out, Ok(text));
        out.extend(read);
        (run, out)
    }

    /// An editor with `path` open, read as `text`, which its language server has.
    fn served(path: &str, text: &str) -> (Run, Vec<Cmd>) {
        let (mut run, out) = given(path, text);
        let sending = run.wake(&out, 0);
        assert_eq!(used(&sending, "lsp.edit").map(|(_, input)| input["text"].clone()), Some(json!(text)));
        let watching = run.answer(&sending, "lsp.edit", Ok(Value::Null));
        (run, watching)
    }

    fn marks(out: &[Cmd]) -> Option<&Vec<Mark>> {
        out.iter().rev().find_map(|cmd| match cmd {
            Cmd::Mark { marks, .. } => Some(marks),
            _ => None,
        })
    }

    #[test]
    fn a_place_it_is_given_is_where_the_cursor_goes_once_the_text_is_read() {
        let (mut run, out) = Run::start(Flags { props: json!({ "path": "/d/a.rs", "at": { "line": 1, "character": 2 } }), ..Flags::default() });
        let read = read_as(&mut run, &out, Ok("aé\nbéc\n"));
        assert!(read.contains(&Cmd::Select { id: TEXT.into(), from: 7, to: 7 }) && read.contains(&Cmd::FocusField(TEXT.into())), "{read:?}");
        let moved = run.tell(Msg::Props(json!({ "path": "/d/a.rs", "at": { "line": 0, "character": 1 } })));
        assert!(moved.contains(&Cmd::Select { id: TEXT.into(), from: 1, to: 1 }), "{moved:?}");
    }

    #[test]
    fn an_editor_without_a_file_closes() {
        let (_, out) = Run::start(Flags::default());
        assert!(out.contains(&Cmd::Send { to: To::Owner, body: Message::Close }));
    }

    #[test]
    fn a_call_opens_a_session_beside_the_models() {
        let opened = Editor::default().update(Msg::Used { call: 4, command: "open".into(), input: json!({ "path": "/d/a.typ" }), caller: 1 }, 0);
        assert_eq!(opened[0], Cmd::Start { plugin: "editor".into(), props: json!({ "path": "/d/a.typ" }) });
        assert!(matches!(&opened[1], Cmd::Reply { call: 4, part: Part::Done(Ok(_)) }));
        assert!(matches!(&called(5, &json!({ "path": "a.typ" }))[..], [Cmd::Reply { call: 5, part: Part::Done(Err(_)) }]));
    }

    #[test]
    fn what_is_typed_is_saved_once_typing_pauses_and_the_editor_colours_it_as_its_language() {
        let (mut run, opened) = given("/d/main.rs", "fn main() {}\n");
        assert!(opened.contains(&Cmd::SetField { id: TEXT.into(), text: "fn main() {}\n".into() }));
        assert!(format!("{:?}", run.editor().view().ui).contains("language: Some(\"/d/main.rs\")"));
        let first = run.typed(13, 13, "x");
        let second = run.typed(14, 14, "y");
        assert!(run.wake(&first, SAVE_AFTER).iter().all(|cmd| !matches!(cmd, Cmd::Use { .. })), "an older change's wait");
        let saved = run.wake(&second, SAVE_AFTER);
        assert!(writes(&saved, "/d/main.rs", "fn main() {}\nxy"));
        run.answer(&saved, "files.write", Ok(json!("Wrote it")));
        assert!(!run.buffer().edited());
        assert_eq!(run.buffer().place(), (2, 3));
    }

    #[test]
    fn command_f_finds_and_steps_through_and_command_l_goes_to_a_line() {
        let (mut run, _) = given("/d/a.rs", "let a = 1;\nlet b = a;\nA\n");
        let opened = run.key("cmd-f");
        assert!(opened.contains(&Cmd::FocusField(find::FIND.into())));
        let typed = run.tell(Msg::Typed { field: find::FIND.into(), text: "a".into() });
        assert!(typed.contains(&Cmd::Select { id: TEXT.into(), from: 4, to: 5 }));
        assert!(typed.iter().any(|cmd| matches!(cmd, Cmd::Mark { marks, .. } if marks.len() == 3)), "{typed:?}");
        let next = run.tell(Msg::Entered { field: find::FIND.into(), text: "a".into(), when: When::Next });
        assert!(next.contains(&Cmd::Select { id: TEXT.into(), from: 19, to: 20 }));
        let back = run.tell(Msg::Key { field: Some(find::FIND.into()), key: Key::Up });
        assert!(back.contains(&Cmd::Select { id: TEXT.into(), from: 4, to: 5 }));
        let closed = run.tell(Msg::Key { field: Some(find::FIND.into()), key: Key::Escape });
        assert!(closed.contains(&Cmd::FocusField(TEXT.into())) && closed.iter().any(|cmd| matches!(cmd, Cmd::Mark { marks, .. } if marks.is_empty())));
        run.key("cmd-l");
        let gone = run.tell(Msg::Entered { field: find::LINE.into(), text: "2:5".into(), when: When::Next });
        assert!(gone.contains(&Cmd::Select { id: TEXT.into(), from: 15, to: 15 }));
    }

    #[test]
    fn what_changes_on_disk_comes_in() {
        let (mut run, opened) = given("/d/a.typ", "one\ntwo\n");
        run.typed(0, 0, "1 ");
        let looked = run.wake(&opened, buffer::LOOK_EVERY);
        assert!(woken(&looked, buffer::LOOK_EVERY).is_some(), "and looked at again");
        let read = read_as(&mut run, &looked, Ok("one\ntwo\nthree\n"));
        assert!(read.contains(&Cmd::Edit { id: TEXT.into(), from: 10, to: 10, text: "three\n".into() }));
        assert_eq!(run.buffer().text, "1 one\ntwo\nthree\n");
        assert!(run.buffer().edited(), "what was typed is still to be saved");
    }

    #[test]
    fn it_opens_what_it_had_again_and_makes_what_is_not_there() {
        let (run, _) = given("/d/a.typ", "x");
        let (_, again) = Run::start(Flags { saved: run.editor().save(), ..Flags::default() });
        assert!(reads(&again, "/d/a.typ"));
        let (mut new, out) = Run::start(Flags { props: json!({ "path": "/d/new.typ" }), ..Flags::default() });
        let read = read_as(&mut new, &out, Err("No such file or directory (os error 2)"));
        assert!(writes(&read, "/d/new.typ", ""));
    }

    #[test]
    fn a_file_an_agent_may_have_changed_is_read_at_once() {
        let (mut run, _) = given("/tmp/a.typ", "Wings");
        let out = run.tell(Msg::FilesChanged);
        assert_eq!(out.iter().filter(|cmd| matches!(cmd, Cmd::Use { input, .. } if input["path"] == "/tmp/a.typ")).count(), 1);
        read_as(&mut run, &out, Ok("Wings, changed"));
        assert_eq!(run.buffer().text, "Wings, changed");
    }

    #[test]
    fn changes_in_different_places_are_both_kept() {
        assert_eq!(merged("a b c", "A b c", "a b C").as_deref(), Some("A b C"));
        assert_eq!(merged("a b c", "a b c!", "a b c").as_deref(), Some("a b c!"));
        assert_eq!(merged("a b c", "a X c", "a Y c"), None);
    }

    #[test]
    fn files_opened_join_the_editor_as_buffers_each_kept_as_it_is() {
        let (mut run, _) = given("/d/a.rs", "a\n");
        let opened = run.tell(Msg::Props(json!({ "path": "/d/b.rs", "at": { "line": 0, "character": 0 } })));
        assert!(reads(&opened, "/d/b.rs") && opened.contains(&Cmd::FocusField("text:2".into())));
        read_as(&mut run, &opened, Ok("b\n"));
        assert_eq!((run.editor().buffers.len(), run.buffer().path.as_str()), (2, "/d/b.rs"));
        run.tell(Msg::Edited { field: "text:1".into(), from: 0, to: 0, text: "x".into() });
        assert_eq!(run.editor().buffers[0].text, "xa\n", "what's typed goes to its own buffer");
        let back = run.tell(Msg::Props(json!({ "path": "/d/a.rs" })));
        assert!(back.contains(&Cmd::FocusField("text:1".into())) && !reads(&back, "/d/a.rs"), "not opened twice");
        let stepped = run.tell(Msg::Key { field: Some("text:1".into()), key: Key::Shortcut("cmd-shift-]".into()) });
        assert!(stepped.contains(&Cmd::FocusField("text:2".into())));
        let (again, out) = Run::start(Flags { saved: run.editor().save(), ..Flags::default() });
        assert!(reads(&out, "/d/a.rs") && reads(&out, "/d/b.rs"));
        assert_eq!(again.editor().current, 1);
        let closed = run.tell(Msg::Pressed("close:2".into()));
        assert!(closed.contains(&Cmd::FocusField("text:1".into())));
        let last = run.tell(Msg::Pressed("close:1".into()));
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
        let (mut run, _) = given("/d/a.rs", "let a = a + a;\n");
        run.key("cmd-alt-f");
        run.tell(Msg::Typed { field: find::FIND.into(), text: "a".into() });
        run.tell(Msg::Typed { field: find::REPLACE.into(), text: "b".into() });
        let one = run.tell(Msg::Entered { field: find::REPLACE.into(), text: "b".into(), when: When::Next });
        assert!(one.contains(&Cmd::Edit { id: TEXT.into(), from: 4, to: 5, text: "b".into() }), "{one:?}");
        assert_eq!(run.buffer().text, "let b = a + a;\n");
        run.tell(Msg::Entered { field: find::REPLACE.into(), text: "bb".into(), when: When::Now });
        assert_eq!(run.buffer().text, "let b = bb + bb;\n");
    }

    #[test]
    fn a_typst_file_is_shown_typeset_beside_it_when_asked() {
        let (mut run, _) = given("/d/notes/a.typ", "= Hi\n");
        let shown = |run: &Run| serde_json::to_string(&run.editor().view()).unwrap();
        assert!(!shown(&run).contains("Preview"));
        run.key("cmd-shift-v");
        assert!(shown(&run).contains(r#""Preview":{"field":"text:1","root":"/d/notes"}"#), "{}", shown(&run));
        let (again, _) = Run::start(Flags { saved: run.editor().save(), ..Flags::default() });
        assert!(again.editor().previewing, "kept");
        let (mut code, _) = given("/d/a.rs", "fn main() {}\n");
        code.0.update(Msg::Key { field: Some(TEXT.into()), key: Key::Shortcut("cmd-shift-v".into()) }, 0);
        assert!(!shown(&code).contains("Preview"), "only Typst");
    }

    #[test]
    fn what_its_server_finds_wrong_is_marked_and_said_and_watched_for() {
        let (mut run, watching) = served("/d/a.rs", "let x = ;\n");
        assert_eq!(used(&watching, "lsp.problems").map(|(_, input)| input["after"].clone()), Some(json!(0)));
        let found = json!({ "changed": 1, "problems": [{ "from": 8, "to": 9, "error": true, "message": "expected an expression" }] });
        let heard = run.answer(&watching, "lsp.problems", Ok(found));
        let note = marks(&heard).and_then(|marks| marks.iter().find(|mark| matches!(mark.look, Look::Note { .. }))).expect("a note");
        assert_eq!((note.from, note.to), (8, 9));
        assert!(matches!(&note.look, Look::Note { text, style } if text == "expected an expression" && style.wavy));
        assert_eq!(used(&heard, "lsp.problems").map(|(_, input)| input["after"].clone()), Some(json!(1)), "and watched for again");
        let typed = run.typed(0, 0, "  ");
        assert_eq!(run.buffer().problems[0].from, 10, "it moves with what's typed");
        let sent = run.wake(&typed, buffer::SEND_AFTER);
        assert_eq!(used(&sent, "lsp.edit").map(|(_, input)| input["text"].clone()), Some(json!("  let x = ;\n")));
    }

    #[test]
    fn a_file_without_a_server_is_not_sent_again() {
        let (mut run, out) = given("/d/notes.txt", "hi");
        let sending = run.wake(&out, 0);
        let refused = run.answer(&sending, "lsp.edit", Err("no language server for this kind of file"));
        assert!(used(&refused, "lsp.problems").is_none());
        let typed = run.typed(2, 2, "!");
        assert!(woken(&typed, buffer::SEND_AFTER).is_none() && woken(&typed, complete::PAUSE).is_none());
    }

    #[test]
    fn what_could_be_typed_is_asked_for_narrowed_moved_through_and_taken() {
        let (mut run, _) = served("/d/a.rs", "self.\n");
        let typed = run.typed(5, 5, "p");
        let asked = run.wake(&typed, complete::PAUSE);
        assert_eq!(used(&asked, "lsp.complete").map(|(_, input)| input["at"].clone()), Some(json!(6)));
        let items = json!([
            { "label": "push", "insert": "push", "detail": "fn(&mut self)", "filter": "push" },
            { "label": "pop", "insert": "pop", "detail": "fn(&mut self)", "filter": "pop" },
            { "label": "len", "insert": "len", "detail": "", "filter": "len" },
        ]);
        let shown = run.answer(&asked, "lsp.complete", Ok(items));
        let choices = |out: &[Cmd]| {
            marks(out).and_then(|marks| {
                marks.iter().find_map(|mark| match &mark.look {
                    Look::Choices { choices, picked } => Some((mark.from, choices.iter().map(|c| c.label.clone()).collect::<Vec<_>>(), *picked)),
                    _ => None,
                })
            })
        };
        assert_eq!(choices(&shown), Some((5, vec!["push".to_string(), "pop".to_string()], 0)));
        assert!(format!("{:?}", run.editor().view().ui).contains("\"down\""), "its keys are taken");
        let moved = run.key("down");
        assert_eq!(choices(&moved).map(|(_, _, picked)| picked), Some(1));
        let taken = run.key("tab");
        assert!(taken.contains(&Cmd::Edit { id: TEXT.into(), from: 5, to: 6, text: "pop".into() }), "{taken:?}");
        assert_eq!(run.buffer().text, "self.pop\n");
        assert!(marks(&taken).is_some_and(|marks| marks.iter().all(|mark| !matches!(mark.look, Look::Choices { .. }))));
    }

    #[test]
    fn a_command_click_goes_to_where_it_is_made_and_a_word_rested_on_is_asked_about() {
        let (mut run, _) = served("/d/a.rs", "use b::f;\nf();\n");
        run.tell(Msg::Selected { field: TEXT.into(), from: 10, to: 10 });
        let asked = run.key("cmd-click");
        assert_eq!(used(&asked, "lsp.definition").map(|(_, input)| input["at"].clone()), Some(json!(10)));
        let opened = run.answer(&asked, "lsp.definition", Ok(json!({ "path": "/d/b.rs", "line": 2, "character": 3 })));
        assert!(reads(&opened, "/d/b.rs") && opened.contains(&Cmd::FocusField("text:2".into())));
        let peeked = run.tell(Msg::Peek { asked: 7, on: Peek::Field { id: TEXT.into(), at: 10, word: "f".into() } });
        assert_eq!(used(&peeked, "lsp.hover").map(|(_, input)| (input["line"].clone(), input["column"].clone())), Some((json!(2), json!(0))));
        let said = run.answer(&peeked, "lsp.hover", Ok(json!("#raw(\"fn f()\")")));
        assert!(said.contains(&Cmd::Peek { asked: 7, typst: Some("#raw(\"fn f()\")".into()) }));
    }

    #[test]
    fn what_is_likely_typed_next_is_asked_for_once_typing_pauses_and_shown() {
        let (mut run, _) = given("/d/a.rs", "fn main() {\n    \n}\n");
        let typed = run.typed(16, 16, "l");
        let asked = run.wake(&typed, ghost::PAUSE);
        assert_eq!(used(&asked, "ghost.complete").map(|(_, input)| input["at"].clone()), Some(json!(17)));
        let shown = run.answer(&asked, "ghost.complete", Ok(json!("et x = 1;")));
        assert!(marks(&shown).is_some_and(|marks| marks.iter().any(|mark| mark.look == Look::Ghost { text: "et x = 1;".into() })));
        let taken = run.key("tab");
        assert!(taken.contains(&Cmd::Edit { id: TEXT.into(), from: 17, to: 17, text: "et x = 1;".into() }));
    }
}
