mod find;
mod opening;
mod writing;

use serde_json::{Value, json};
use tau_protocol::size;
use tau_protocol::{Cmd, Color, Entry, Flags, Key, Manifest, Mark, Message, Msg, Node, Skill, To, Tool, View, When, div, text};
use tau_sdk::App;

const TEXT: &str = "text";
const SAVE_AFTER: u64 = 500;
const LOOK_EVERY: u64 = 1000;

#[derive(Default)]
pub struct Editor {
    path: Option<String>,
    text: String,
    on_disk: Option<String>,
    writing: Option<String>,
    loading: bool,
    selected: (usize, usize),
    version: u64,
    failed: Option<String>,
    looking: bool,
    opening: Option<opening::Opening>,
    seek: Option<find::Seek>,
    marked: Vec<Mark>,
    at: Option<(usize, usize)>,
}

impl App for Editor {
    fn manifest() -> Manifest {
        let open = Tool {
            name: "open".into(),
            description: "Open a file in tau's editor, a session of its own beside this one that the user goes to with ⌥Tab: a Typst \
                          document or code, say. What they type is saved to the file as they go, so read it again before you change it. \
                          Your own edits to it show up in the editor."
                .into(),
            input: json!({
                "type": "object",
                "properties": { "path": { "type": "string", "description": "The file's full path. It's made if it isn't there." } },
                "required": ["path"],
            }),
        };
        let command = Entry { id: "open".into(), name: "Open a file".into(), about: "in the editor".into(), keys: Some("cmd-o".into()), ..Entry::default() };
        let writing = Skill { name: writing::NAME.into(), description: writing::DESCRIPTION.into(), text: writing::GUIDE.into() };
        Manifest { commands: vec![command], tools: vec![open], skills: vec![writing], ..tau_sdk::manifest("editor") }
    }

    fn init(flags: Flags) -> (Self, Vec<Cmd>) {
        let mut editor = Editor::default();
        let saved: Value = flags.saved.and_then(|saved| serde_json::from_str(&saved).ok()).unwrap_or_default();
        let mut out = vec![];
        editor.at = place_in(&flags.props);
        if let Some(path) = saved["path"].as_str().or(flags.props["path"].as_str()) {
            editor.open(path.to_string(), &mut out);
        } else {
            editor.opening = Some(opening::Opening::start(None, &mut out));
        }
        (editor, out)
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        let mut out = vec![];
        match msg {
            Msg::Call { tool, input } if tool == "open" => return called(&input),
            Msg::Edited { field, from, to, text } if field == TEXT => self.typed(from, to.min(self.text.len()), &text, &mut out),
            Msg::Selected { field, from, to } if field == TEXT => self.selected = (from.min(self.text.len()), to.min(self.text.len())),
            Msg::Props(props) => {
                self.at = place_in(&props);
                if !self.loading {
                    self.go_to_place(&mut out);
                }
            }
            Msg::FilesChanged => {
                if let Some(path) = &self.path
                    && self.writing.is_none()
                    && !self.loading
                {
                    out.push(Cmd::Read(path.clone()));
                }
            }
            Msg::Key { field: Some(field), key: Key::Shortcut(keys) } if field == TEXT => match keys.as_str() {
                "cmd-s" => self.write(&mut out),
                "cmd-f" => self.seek(find::Kind::Find, &mut out),
                "cmd-l" => self.seek(find::Kind::Line, &mut out),
                _ => {}
            },
            Msg::Typed { field, text } if field == find::FIND || field == find::LINE => self.sought(text, &mut out),
            Msg::Entered { field, text, when } if field == find::FIND => {
                self.sought(text, &mut out);
                self.next(when != When::Now, &mut out);
            }
            Msg::Entered { field, text, .. } if field == find::LINE => {
                if let Some(at) = find::place(&self.text, &text) {
                    out.push(Cmd::Select { id: TEXT.into(), from: at, to: at });
                    self.selected = (at, at);
                }
                self.close_seek(&mut out);
            }
            Msg::Key { field: Some(field), key } if field == find::FIND || field == find::LINE => match key {
                Key::Escape => self.close_seek(&mut out),
                Key::Down => self.next(true, &mut out),
                Key::Up => self.next(false, &mut out),
                _ => {}
            },
            Msg::Typed { field, text } if field == opening::FIELD => {
                if let Some(opening) = &mut self.opening {
                    opening.typed(text, &mut out);
                }
            }
            Msg::Listed { path, files } => {
                if let Some(opening) = &mut self.opening {
                    opening.listed(path, files);
                }
            }
            Msg::Entered { field, text, .. } if field == opening::FIELD => {
                if let Some(path) = self.opening.as_mut().and_then(|opening| opening.entered(text, &mut out)) {
                    self.opening = None;
                    self.open(path, &mut out);
                    out.push(Cmd::FocusField(TEXT.into()));
                }
            }
            Msg::Key { field: Some(field), key } if field == opening::FIELD => match (key, &mut self.opening) {
                (Key::Up, Some(opening)) => opening.step(-1),
                (Key::Down, Some(opening)) => opening.step(1),
                (Key::Tab, Some(opening)) => opening.complete(&mut out),
                (Key::Escape, _) => {
                    self.opening = None;
                    if self.path.is_none() {
                        out.push(Cmd::Send { to: To::Owner, body: Message::Close });
                    }
                }
                _ => {}
            },
            Msg::Read { path, text } if Some(&path) == self.path.as_ref() => self.read(text, &mut out),
            Msg::Wrote { path, done } if Some(&path) == self.path.as_ref() => match done {
                Ok(()) => (self.on_disk, self.failed) = (self.writing.take(), None),
                Err(why) => (self.writing, self.failed) = (None, Some(format!("Couldn't save: {why}"))),
            },
            Msg::Woke(tag) => self.woke(&tag, &mut out),
            Msg::Closing if self.edited() => self.write(&mut out),
            _ => {}
        }
        self.mark(&mut out);
        out
    }

    fn view(&self) -> View {
        let title = self.path.as_deref().map_or("Editor", |path| path.rsplit('/').next().unwrap_or(path)).to_string();
        View { title, listed: self.path.is_some(), ui: Some(self.layout()), ..View::default() }
    }

    fn save(&self) -> Option<String> {
        self.path.as_ref().map(|path| json!({ "path": path }).to_string())
    }
}

fn place_in(props: &Value) -> Option<(usize, usize)> {
    let at = &props["at"];
    Some((at["line"].as_u64()? as usize, at["character"].as_u64().unwrap_or(0) as usize))
}

fn called(input: &Value) -> Vec<Cmd> {
    match input["path"].as_str() {
        Some(path) if path.starts_with('/') => vec![
            Cmd::Start { plugin: "editor".into(), props: json!({ "path": path }) },
            Cmd::Answer(Ok(format!("{path} is open in the editor, beside this session."))),
        ],
        Some(_) => vec![Cmd::Answer(Err("give the file's full path".into()))],
        None => vec![Cmd::Answer(Err("missing `path`".into()))],
    }
}

fn moved(at: usize, from: usize, to: usize, len: usize) -> usize {
    if at <= from {
        at
    } else if at >= to {
        at + len - (to - from)
    } else {
        from + len
    }
}

impl Editor {
    fn open(&mut self, path: String, out: &mut Vec<Cmd>) {
        (self.path, self.on_disk, self.writing, self.loading, self.failed) = (Some(path.clone()), None, None, true, None);
        out.extend([Cmd::Read(path), Cmd::Save]);
    }

    fn read(&mut self, text: Result<String, String>, out: &mut Vec<Cmd>) {
        let first = std::mem::take(&mut self.loading);
        if first || std::mem::take(&mut self.looking) {
            out.push(Cmd::Wake { after: LOOK_EVERY, tag: "look".into() });
        }
        match text {
            Ok(text) if first => {
                (self.text, self.on_disk) = (text.clone(), Some(text.clone()));
                out.push(Cmd::SetField { id: TEXT.into(), text });
                self.go_to_place(out);
                self.changed(out);
            }
            Ok(theirs) if self.on_disk.as_ref() != Some(&theirs) && self.writing.is_none() => {
                let base = self.on_disk.clone().unwrap_or_default();
                let now = merged(&base, &self.text, &theirs).unwrap_or_else(|| {
                    self.failed = Some("It changed on disk where you were writing: it's as it is there now".into());
                    theirs.clone()
                });
                let (from, to, text) = difference(&self.text, &now);
                let text = text.to_string();
                self.on_disk = Some(theirs);
                out.push(Cmd::Edit { id: TEXT.into(), from, to, text: text.clone() });
                self.applied(from, to, &text);
                self.changed(out);
            }
            Ok(_) => {}
            Err(why) if first && why.contains("os error 2") => {
                self.text.clear();
                out.push(Cmd::SetField { id: TEXT.into(), text: String::new() });
                self.write(out);
                self.changed(out);
            }
            Err(why) if first => self.failed = Some(format!("Couldn't open it: {why}")),
            Err(_) => {}
        }
    }

    fn typed(&mut self, from: usize, to: usize, text: &str, out: &mut Vec<Cmd>) {
        if !(from <= to && self.text.is_char_boundary(from) && self.text.is_char_boundary(to)) {
            return;
        }
        self.applied(from, to, text);
        self.changed(out);
    }

    fn applied(&mut self, from: usize, to: usize, text: &str) {
        self.text.replace_range(from..to, text);
        let (a, b) = self.selected;
        self.selected = (moved(a, from, to, text.len()), moved(b, from, to, text.len()));
    }

    fn changed(&mut self, out: &mut Vec<Cmd>) {
        self.version += 1;
        if self.edited() {
            out.push(Cmd::Wake { after: SAVE_AFTER, tag: format!("save:{}", self.version) });
        }
    }

    fn woke(&mut self, tag: &str, out: &mut Vec<Cmd>) {
        let (what, version) = tag.split_once(':').unwrap_or((tag, ""));
        let now = version.parse() == Ok(self.version);
        match what {
            "save" if now && self.edited() => self.write(out),
            "look" => match &self.path {
                Some(path) if self.writing.is_none() => {
                    self.looking = true;
                    out.push(Cmd::Read(path.clone()));
                }
                _ => out.push(Cmd::Wake { after: LOOK_EVERY, tag: "look".into() }),
            },
            _ => {}
        }
    }

    fn write(&mut self, out: &mut Vec<Cmd>) {
        if let Some(path) = &self.path {
            self.writing = Some(self.text.clone());
            out.push(Cmd::Write { path: path.clone(), text: self.text.clone() });
        }
    }

    fn edited(&self) -> bool {
        self.path.is_some() && !self.loading && self.on_disk.as_deref() != Some(self.text.as_str())
    }

    fn found(&self) -> Vec<std::ops::Range<usize>> {
        match &self.seek {
            Some(seek) if seek.kind == find::Kind::Find => find::found(&self.text, &seek.typed),
            _ => vec![],
        }
    }

    fn seek(&mut self, kind: find::Kind, out: &mut Vec<Cmd>) {
        let (from, to) = (self.selected.0.min(self.selected.1), self.selected.0.max(self.selected.1));
        let picked = self.text.get(from..to).filter(|picked| !picked.is_empty() && !picked.contains('\n')).map(str::to_string);
        let typed = match (kind, picked, &self.seek) {
            (find::Kind::Find, Some(picked), _) => picked,
            (_, _, Some(seek)) if seek.kind == kind => seek.typed.clone(),
            _ => String::new(),
        };
        let seek = find::Seek { kind, typed: typed.clone(), current: None };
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
        let from = self.selected.0.min(self.selected.1);
        let current = find::first_from(&found, from);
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
            self.selected = (hit.start, hit.end);
            out.push(Cmd::Select { id: TEXT.into(), from: hit.start, to: hit.end });
        }
    }

    fn go_to_place(&mut self, out: &mut Vec<Cmd>) {
        let Some((line, character)) = self.at.take() else { return };
        let start = self.text.split_inclusive('\n').take(line).map(str::len).sum::<usize>().min(self.text.len());
        let row = self.text[start..].split('\n').next().unwrap_or_default();
        let mut units = 0;
        let within = row.char_indices().find(|(_, c)| {
            units += c.len_utf16();
            units > character
        });
        let at = start + within.map_or(row.len(), |(ix, _)| ix);
        self.selected = (at, at);
        out.push(Cmd::Select { id: TEXT.into(), from: at, to: at });
        out.push(Cmd::FocusField(TEXT.into()));
    }

    fn close_seek(&mut self, out: &mut Vec<Cmd>) {
        self.seek = None;
        out.push(Cmd::FocusField(TEXT.into()));
    }

    fn mark(&mut self, out: &mut Vec<Cmd>) {
        let marks = find::marks(&self.found(), self.seek.as_ref().and_then(|seek| seek.current));
        if marks != self.marked {
            self.marked = marks.clone();
            out.push(Cmd::Mark { id: TEXT.into(), marks });
        }
    }

    fn place(&self) -> (usize, usize) {
        let at = self.selected.1.min(self.text.len());
        let before = &self.text[..self.text.floor_char_boundary(at)];
        let line = before.matches('\n').count() + 1;
        let column = before.rsplit('\n').next().unwrap_or_default().chars().count() + 1;
        (line, column)
    }

    fn layout(&self) -> Node {
        let editor = Node::Editor(tau_protocol::Editor {
            id: TEXT.into(),
            size: Some(size::BODY),
            keys: ["cmd-s", "cmd-f", "cmd-l"].map(String::from).to_vec(),
            language: self.path.clone(),
            code: true,
            ..tau_protocol::Editor::default()
        });
        let name = self.path.as_deref().unwrap_or("Nothing open");
        let state = match &self.failed {
            Some(failed) => text(failed.clone()).color(Color::Danger),
            None if self.edited() => text("Saving…").color(Color::Dim),
            None => text(""),
        };
        let (line, column) = self.place();
        let bar = div()
            .row()
            .gap(12)
            .center()
            .pad(16, 4)
            .size(size::SMALL)
            .fill(Color::Surface)
            .child(text(name).color(Color::Muted))
            .child(state.grow())
            .child(text(format!("{line}:{column}")).color(Color::Dim));
        let writing = div().grow().child(editor).child(bar);
        match (&self.opening, &self.seek) {
            (Some(opening), _) => writing.child(opening.view()).into(),
            (None, Some(seek)) => writing.child(seek.view(&self.found())).into(),
            (None, None) => writing.into(),
        }
    }
}

fn difference<'a>(was: &str, now: &'a str) -> (usize, usize, &'a str) {
    let mut start = was.bytes().zip(now.bytes()).take_while(|(a, b)| a == b).count();
    while !was.is_char_boundary(start) || !now.is_char_boundary(start) {
        start -= 1;
    }
    let most = was.len().min(now.len()) - start;
    let mut end = was.bytes().rev().zip(now.bytes().rev()).take(most).take_while(|(a, b)| a == b).count();
    while !was.is_char_boundary(was.len() - end) || !now.is_char_boundary(now.len() - end) {
        end -= 1;
    }
    (start, was.len() - end, &now[start..now.len() - end])
}

fn merged(base: &str, ours: &str, theirs: &str) -> Option<String> {
    if ours == base {
        return Some(theirs.to_string());
    }
    let (a, b, mine) = difference(base, ours);
    let (c, d, their) = difference(base, theirs);
    if b <= c && !(a == b && b == c && !mine.is_empty() && !their.is_empty()) {
        Some(format!("{}{mine}{}{their}{}", &base[..a], &base[b..c], &base[d..]))
    } else if d <= a {
        Some(format!("{}{their}{}{mine}{}", &base[..c], &base[d..a], &base[b..]))
    } else {
        None
    }
}

tau_sdk::app!(Editor);

#[cfg(test)]
mod tests {
    #[test]
    fn a_place_it_is_given_is_where_the_cursor_goes_once_the_text_is_read() {
        let (mut editor, _) = Editor::init(Flags { props: json!({ "path": "/d/a.rs", "at": { "line": 1, "character": 2 } }), ..Flags::default() });
        let read = editor.update(Msg::Read { path: "/d/a.rs".into(), text: Ok("aé\nbéc\n".into()) }, 0);
        assert!(read.contains(&Cmd::Select { id: TEXT.into(), from: 7, to: 7 }), "{read:?}");
        let moved = editor.update(Msg::Props(json!({ "path": "/d/a.rs", "at": { "line": 0, "character": 1 } })), 0);
        assert!(moved.contains(&Cmd::Select { id: TEXT.into(), from: 1, to: 1 }), "{moved:?}");
    }

    use super::*;

    #[test]
    fn a_file_is_opened_from_its_path() {
        let (mut editor, out) = Editor::init(Flags { props: json!({ "command": "open" }), ..Flags::default() });
        assert!(out.contains(&Cmd::List("~/".into())) && out.contains(&Cmd::FocusField(opening::FIELD.into())));
        let file = |name: &str, folder: bool| tau_protocol::File { name: name.into(), folder, modified: 0 };
        editor.update(Msg::Listed { path: "~/".into(), files: Ok(vec![file(".hidden", true), file("Notes", true), file("notes.typ", false)]) }, 0);
        let listed = editor.update(Msg::Typed { field: opening::FIELD.into(), text: "~/no".into() }, 0);
        assert!(!listed.iter().any(|cmd| matches!(cmd, Cmd::List(_))), "the folder's known");
        let filled = editor.update(Msg::Key { field: Some(opening::FIELD.into()), key: Key::Tab }, 0);
        assert!(filled.contains(&Cmd::SetField { id: opening::FIELD.into(), text: "~/Notes/".into() }) && filled.contains(&Cmd::List("~/Notes/".into())));
        editor.update(Msg::Typed { field: opening::FIELD.into(), text: "~/no".into() }, 0);
        editor.update(Msg::Key { field: Some(opening::FIELD.into()), key: Key::Down }, 0);
        let opened = editor.update(Msg::Entered { field: opening::FIELD.into(), text: "~/no".into(), when: tau_protocol::When::Now }, 0);
        assert!(opened.contains(&Cmd::Read("~/notes.typ".into())) && editor.opening.is_none());
        let (mut fresh, _) = Editor::init(Flags::default());
        let made = fresh.update(Msg::Entered { field: opening::FIELD.into(), text: "/tmp/new.typ".into(), when: tau_protocol::When::Now }, 0);
        assert!(made.contains(&Cmd::Read("/tmp/new.typ".into())), "a file that isn't there is made");
        let (mut left, _) = Editor::init(Flags::default());
        let closed = left.update(Msg::Key { field: Some(opening::FIELD.into()), key: Key::Escape }, 0);
        assert!(closed.contains(&Cmd::Send { to: To::Owner, body: Message::Close }));
    }

    fn given(path: &str, text: &str) -> (Editor, Vec<Cmd>) {
        let (mut editor, mut out) = Editor::init(Flags { props: json!({ "path": path }), ..Flags::default() });
        out.extend(editor.update(Msg::Read { path: path.into(), text: Ok(text.into()) }, 0));
        (editor, out)
    }

    fn typed(editor: &mut Editor, from: usize, to: usize, text: &str) -> Vec<Cmd> {
        let mut out = editor.update(Msg::Edited { field: TEXT.into(), from, to, text: text.into() }, 0);
        let at = from + text.len();
        out.extend(editor.update(Msg::Selected { field: TEXT.into(), from: at, to: at }, 0));
        out
    }

    #[test]
    fn a_call_opens_a_session_beside_the_models() {
        let opened = Editor::default().update(Msg::Call { tool: "open".into(), input: json!({ "path": "/d/a.typ" }) }, 0);
        assert_eq!(opened[0], Cmd::Start { plugin: "editor".into(), props: json!({ "path": "/d/a.typ" }) });
        assert!(matches!(&opened[1], Cmd::Answer(Ok(_))));
        assert!(matches!(&called(&json!({ "path": "a.typ" }))[..], [Cmd::Answer(Err(_))]));
    }

    #[test]
    fn what_is_typed_is_saved_and_the_editor_colours_it_as_its_language() {
        let (mut editor, opened) = given("/d/main.rs", "fn main() {}\n");
        assert!(opened.contains(&Cmd::SetField { id: TEXT.into(), text: "fn main() {}\n".into() }));
        assert!(format!("{:?}", editor.view().ui).contains("language: Some(\"/d/main.rs\")"));
        let after = typed(&mut editor, 13, 13, "x");
        assert!(after.contains(&Cmd::Wake { after: SAVE_AFTER, tag: format!("save:{}", editor.version) }));
        assert!(editor.update(Msg::Woke("save:1".into()), 0).iter().all(|cmd| !matches!(cmd, Cmd::Write { .. })), "an older change's wait");
        let saved = editor.update(Msg::Woke(format!("save:{}", editor.version)), 0);
        assert!(saved.contains(&Cmd::Write { path: "/d/main.rs".into(), text: "fn main() {}\nx".into() }));
        editor.update(Msg::Wrote { path: "/d/main.rs".into(), done: Ok(()) }, 0);
        assert!(!editor.edited());
        assert_eq!(editor.place(), (2, 2));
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
        let read = editor.update(Msg::Read { path: "/d/a.typ".into(), text: Ok("one\ntwo\nthree\n".into()) }, 0);
        assert!(read.contains(&Cmd::Edit { id: TEXT.into(), from: 10, to: 10, text: "three\n".into() }));
        assert_eq!(editor.text, "1 one\ntwo\nthree\n");
        assert!(editor.edited(), "what was typed is still to be saved");
    }

    #[test]
    fn it_opens_what_it_had_again_and_makes_what_is_not_there() {
        let (editor, _) = given("/d/a.typ", "x");
        let (_, again) = Editor::init(Flags { saved: editor.save(), ..Flags::default() });
        assert!(again.contains(&Cmd::Read("/d/a.typ".into())));
        let (mut new, _) = Editor::init(Flags { props: json!({ "path": "/d/new.typ" }), ..Flags::default() });
        let read = new.update(Msg::Read { path: "/d/new.typ".into(), text: Err("No such file or directory (os error 2)".into()) }, 0);
        assert!(read.contains(&Cmd::Write { path: "/d/new.typ".into(), text: String::new() }));
    }

    #[test]
    fn a_file_an_agent_may_have_changed_is_read_at_once_without_a_second_look_set() {
        let (mut editor, _) = given("/tmp/a.typ", "Wings");
        let out = editor.update(Msg::FilesChanged, 0);
        assert_eq!(out.iter().filter(|cmd| matches!(cmd, Cmd::Read(path) if path == "/tmp/a.typ")).count(), 1);
        let read = editor.update(Msg::Read { path: "/tmp/a.typ".into(), text: Ok("Wings, changed".into()) }, 0);
        assert_eq!(editor.text, "Wings, changed");
        assert!(!read.iter().any(|cmd| matches!(cmd, Cmd::Wake { tag, .. } if tag == "look")), "the look it already has goes on");
        let looked = editor.update(Msg::Woke("look".into()), 0);
        assert!(looked.contains(&Cmd::Read("/tmp/a.typ".into())));
        let read = editor.update(Msg::Read { path: "/tmp/a.typ".into(), text: Ok("Wings, changed".into()) }, 0);
        assert!(read.iter().any(|cmd| matches!(cmd, Cmd::Wake { tag, .. } if tag == "look")), "and the next set");
    }

    #[test]
    fn changes_in_different_places_are_both_kept() {
        assert_eq!(merged("a b c", "A b c", "a b C").as_deref(), Some("A b C"));
        assert_eq!(merged("a b c", "a b c!", "a b c").as_deref(), Some("a b c!"));
        assert_eq!(merged("a b c", "a X c", "a Y c"), None);
    }
}
