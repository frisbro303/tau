//! Sezai: an editor for a Typst document, as in the Sezai app. An agent opens a file in it with
//! its tool (`sezai_open`), which opens a session of it beside the agent's. What's typed is saved
//! as it's typed; what changes the file meanwhile (the agent, say) comes into the editor, merged
//! with what's typed. The text's styled as it'll be typeset (`look`), in a column like the page
//! (`page`), and what Typst finds wrong is underlined.

pub mod look;
pub mod page;

use serde_json::{Value, json};
use tau_protocol::{Cmd, Color, Flags, Manifest, Mark, Msg, Node, Problem, Tool, View, div, text};
use tau_sdk::App;
use typst_syntax::SyntaxNode;

/// The editor's field.
const TEXT: &str = "text";
/// How long after the last change it's saved, and how often the file's looked at.
const SAVE_AFTER: u64 = 500;
const LOOK_EVERY: u64 = 1000;

#[derive(Default)]
pub struct Sezai {
    path: Option<String>,
    text: String,
    /// The text as the file has it, as far as is known; and what's being written.
    on_disk: Option<String>,
    writing: Option<String>,
    /// Being read for the first time: what's in it is what's shown.
    loading: bool,
    selected: (usize, usize),
    /// Counts the text's changes: what's saved and checked is known by it.
    version: u64,
    parsed: Option<(u64, SyntaxNode)>,
    problems: Vec<Problem>,
    marked: Vec<Mark>,
    failed: Option<String>,
}

impl App for Sezai {
    fn manifest() -> Manifest {
        let open = Tool {
            name: "open".into(),
            description: "Open a file in Sezai, an editor of its own beside this session that the user goes to with ⌥Tab: a Typst \
                          document, say. What they type is saved to the file as they go, so read it again before you change it. Your own \
                          edits to it show up in the editor."
                .into(),
            input: json!({
                "type": "object",
                "properties": { "path": { "type": "string", "description": "The file's full path. It's made if it isn't there." } },
                "required": ["path"],
            }),
        };
        Manifest { tools: vec![open], ..tau_sdk::manifest("sezai") }
    }

    fn init(flags: Flags) -> (Self, Vec<Cmd>) {
        let mut sezai = Sezai::default();
        let saved: Value = flags.saved.and_then(|saved| serde_json::from_str(&saved).ok()).unwrap_or_default();
        let mut out = vec![];
        if let Some(path) = saved["path"].as_str().or(flags.props["path"].as_str()) {
            sezai.open(path.to_string(), &mut out);
        }
        (sezai, out)
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        let mut out = vec![];
        match msg {
            Msg::Call { tool, input } if tool == "open" => return called(&input),
            Msg::Edited { field, from, to, text } if field == TEXT => self.typed(from, to.min(self.text.len()), &text, &mut out),
            Msg::Selected { field, from, to } if field == TEXT => self.selected = (from, to),
            Msg::Read { path, text } if Some(&path) == self.path.as_ref() => self.read(text, &mut out),
            Msg::Wrote { path, done } if Some(&path) == self.path.as_ref() => match done {
                Ok(()) => (self.on_disk, self.failed) = (self.writing.take(), None),
                Err(why) => (self.writing, self.failed) = (None, Some(format!("Couldn't save: {why}"))),
            },
            Msg::Checked { tag, problems } if tag == self.version => self.problems = problems,
            Msg::Woke(tag) => self.woke(&tag, &mut out),
            Msg::Closing if self.edited() => self.write(&mut out),
            _ => {}
        }
        self.mark(&mut out);
        out
    }

    fn view(&self) -> View {
        let title = self.path.as_deref().map_or("Sezai", |path| path.rsplit('/').next().unwrap_or(path)).to_string();
        View { title, listed: self.path.is_some(), ui: Some(self.layout()), ..View::default() }
    }

    /// Which file: what's in it is saved as it's written.
    fn save(&self) -> Option<String> {
        self.path.as_ref().map(|path| json!({ "path": path }).to_string())
    }
}

/// The model asked for a file to be opened: a session of it, beside the model's.
fn called(input: &Value) -> Vec<Cmd> {
    match input["path"].as_str() {
        Some(path) if path.starts_with('/') => vec![
            Cmd::Start { plugin: "sezai".into(), props: json!({ "path": path }) },
            Cmd::Answer(Ok(format!("{path} is open in Sezai, beside this session."))),
        ],
        Some(_) => vec![Cmd::Answer(Err("give the file's full path".into()))],
        None => vec![Cmd::Answer(Err("missing `path`".into()))],
    }
}

/// Where `at` is once `from..to` is `len` long.
fn moved(at: usize, from: usize, to: usize, len: usize) -> usize {
    if at <= from {
        at
    } else if at >= to {
        at + len - (to - from)
    } else {
        from + len
    }
}

impl Sezai {
    fn open(&mut self, path: String, out: &mut Vec<Cmd>) {
        (self.path, self.on_disk, self.writing, self.loading, self.failed) = (Some(path.clone()), None, None, true, None);
        out.extend([Cmd::Read(path), Cmd::Save]);
    }

    /// The file as it is: the first time, what's shown; after, what's changed in it since is
    /// brought in.
    fn read(&mut self, text: Result<String, String>, out: &mut Vec<Cmd>) {
        let first = std::mem::take(&mut self.loading);
        out.push(Cmd::Wake { after: LOOK_EVERY, tag: "look".into() });
        match text {
            Ok(text) if first => {
                (self.text, self.on_disk) = (text.clone(), Some(text.clone()));
                out.push(Cmd::SetField { id: TEXT.into(), text });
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
            // It isn't there yet: it's made.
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

    /// The user changed `from..to` to `text`.
    fn typed(&mut self, from: usize, to: usize, text: &str, out: &mut Vec<Cmd>) {
        if from <= to && self.text.is_char_boundary(from) && self.text.is_char_boundary(to) {
            self.applied(from, to, text);
            self.changed(out);
        }
    }

    fn applied(&mut self, from: usize, to: usize, text: &str) {
        self.text.replace_range(from..to, text);
        let (a, b) = self.selected;
        self.selected = (moved(a, from, to, text.len()), moved(b, from, to, text.len()));
    }

    /// The text's changed: it's saved soon, and checked.
    fn changed(&mut self, out: &mut Vec<Cmd>) {
        self.version += 1;
        if self.edited() {
            out.push(Cmd::Wake { after: SAVE_AFTER, tag: format!("save:{}", self.version) });
        }
        out.push(Cmd::Check { tag: self.version, source: self.text.clone() });
    }

    fn woke(&mut self, tag: &str, out: &mut Vec<Cmd>) {
        match tag.split_once(':') {
            Some(("save", version)) if version.parse() == Ok(self.version) && self.edited() => self.write(out),
            None if tag == "look" => match &self.path {
                Some(path) if self.writing.is_none() => out.push(Cmd::Read(path.clone())),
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

    fn tree(&mut self) -> &SyntaxNode {
        if self.parsed.as_ref().is_none_or(|(version, _)| *version != self.version) {
            self.parsed = Some((self.version, typst_syntax::parse(&self.text)));
        }
        &self.parsed.as_ref().expect("just parsed").1
    }

    /// How the text looks, told when it's changed.
    fn mark(&mut self, out: &mut Vec<Cmd>) {
        let (from, to) = self.selected;
        let tree = self.tree().clone();
        let marks = look::marks(&self.text, &tree, from.min(to)..to.max(from), &page::read(&self.text), &self.problems);
        if marks != self.marked {
            self.marked = marks.clone();
            out.push(Cmd::Mark { id: TEXT.into(), marks });
        }
    }

    fn layout(&self) -> Node {
        let page = page::read(&self.text);
        let editor = Node::Editor(tau_protocol::Editor {
            id: TEXT.into(),
            width: Some(page.text_width.round() as u16),
            page: Some(page.width.round() as u16),
            font: Some(page.font.clone()),
            size: Some(page.size.round() as u8),
            leading: Some((page.leading * 100.).round() as u16),
        });
        let name = self.path.as_deref().map_or("Nothing open", |path| path.rsplit('/').next().unwrap_or(path));
        let state = match &self.failed {
            Some(failed) => text(failed.clone()).color(Color::Danger),
            None if self.edited() => text("Saving…").color(Color::Dim),
            None => text(""),
        };
        let words = self.parsed.as_ref().map_or(0, |(_, tree)| look::words(tree));
        let errors = self.problems.iter().filter(|problem| problem.error).count();
        let mut bar = div()
            .row()
            .gap(12)
            .center()
            .pad(16, 4)
            .size(13)
            .fill(Color::Surface)
            .child(text(name).color(Color::Muted))
            .child(state.grow())
            .child(text(format!("{words} {}", if words == 1 { "word" } else { "words" })).color(Color::Dim));
        if errors > 0 {
            bar = bar.child(text(format!("{errors} {}", if errors == 1 { "error" } else { "errors" })).color(Color::Danger));
        }
        div().grow().child(editor).child(bar).into()
    }
}

/// What changed from `was` to `now`: the range of `was` that's different, and what's there now.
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

/// `base` changed both as `ours` and as `theirs`: both changes, if they're in different places.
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

tau_sdk::app!(Sezai);

#[cfg(test)]
mod tests {
    use super::*;

    fn given(path: &str, text: &str) -> (Sezai, Vec<Cmd>) {
        let (mut sezai, mut out) = Sezai::init(Flags { props: json!({ "path": path }), ..Flags::default() });
        out.extend(sezai.update(Msg::Read { path: path.into(), text: Ok(text.into()) }, 0));
        (sezai, out)
    }

    fn typed(sezai: &mut Sezai, from: usize, to: usize, text: &str) -> Vec<Cmd> {
        let mut out = sezai.update(Msg::Edited { field: TEXT.into(), from, to, text: text.into() }, 0);
        let at = from + text.len();
        out.extend(sezai.update(Msg::Selected { field: TEXT.into(), from: at, to: at }, 0));
        out
    }

    #[test]
    fn a_call_opens_a_session_beside_the_models() {
        let opened = Sezai::default().update(Msg::Call { tool: "open".into(), input: json!({ "path": "/d/a.typ" }) }, 0);
        assert_eq!(opened[0], Cmd::Start { plugin: "sezai".into(), props: json!({ "path": "/d/a.typ" }) });
        assert!(matches!(&opened[1], Cmd::Answer(Ok(_))));
        assert!(matches!(&called(&json!({ "path": "a.typ" }))[..], [Cmd::Answer(Err(_))]));
    }

    #[test]
    fn what_is_given_is_shown_styled_and_saved_as_it_is_typed() {
        let (mut sezai, opened) = given("/d/a.typ", "= Hi\n");
        assert!(opened.contains(&Cmd::Read("/d/a.typ".into())) && opened.contains(&Cmd::SetField { id: TEXT.into(), text: "= Hi\n".into() }));
        assert!(opened.iter().any(|cmd| matches!(cmd, Cmd::Mark { .. })));
        let after = typed(&mut sezai, 5, 5, "x");
        assert!(after.contains(&Cmd::Wake { after: SAVE_AFTER, tag: format!("save:{}", sezai.version) }));
        assert!(sezai.update(Msg::Woke("save:1".into()), 0).iter().all(|cmd| !matches!(cmd, Cmd::Write { .. })), "an older change's wait");
        let saved = sezai.update(Msg::Woke(format!("save:{}", sezai.version)), 0);
        assert!(saved.contains(&Cmd::Write { path: "/d/a.typ".into(), text: "= Hi\nx".into() }));
        sezai.update(Msg::Wrote { path: "/d/a.typ".into(), done: Ok(()) }, 0);
        assert!(!sezai.edited());
    }

    #[test]
    fn what_changes_on_disk_comes_in() {
        let (mut sezai, _) = given("/d/a.typ", "one\ntwo\n");
        typed(&mut sezai, 0, 0, "1 ");
        let read = sezai.update(Msg::Read { path: "/d/a.typ".into(), text: Ok("one\ntwo\nthree\n".into()) }, 0);
        assert!(read.contains(&Cmd::Edit { id: TEXT.into(), from: 10, to: 10, text: "three\n".into() }));
        assert_eq!(sezai.text, "1 one\ntwo\nthree\n");
        assert!(sezai.edited(), "what was typed is still to be saved");
    }

    #[test]
    fn it_opens_what_it_had_again_and_makes_what_is_not_there() {
        let (sezai, _) = given("/d/a.typ", "x");
        let (_, again) = Sezai::init(Flags { saved: sezai.save(), ..Flags::default() });
        assert!(again.contains(&Cmd::Read("/d/a.typ".into())));
        let (mut new, _) = Sezai::init(Flags { props: json!({ "path": "/d/new.typ" }), ..Flags::default() });
        let read = new.update(Msg::Read { path: "/d/new.typ".into(), text: Err("No such file or directory (os error 2)".into()) }, 0);
        assert!(read.contains(&Cmd::Write { path: "/d/new.typ".into(), text: String::new() }));
    }

    #[test]
    fn changes_in_different_places_are_both_kept() {
        assert_eq!(merged("a b c", "A b c", "a b C").as_deref(), Some("A b C"));
        assert_eq!(merged("a b c", "a b c!", "a b c").as_deref(), Some("a b c!"));
        assert_eq!(merged("a b c", "a X c", "a Y c"), None);
    }
}
