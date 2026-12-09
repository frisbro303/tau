//! The editor, for a Typst document, as in the Sezai app. An agent opens a file in it with
//! its tool (`editor_open`), which opens a session of it beside the agent's. What's typed is saved
//! as it's typed; what changes the file meanwhile (the agent, say) comes into the editor, merged
//! with what's typed. The text's styled as it'll be typeset (`look`), in a column like the page
//! (`page`), and what Typst finds wrong is underlined.
//!
//! The AI suggests and rewrites (`ai`), on the user's models; it never writes on by itself. Tab
//! always means yes and Esc no:
//! - While you pause, changed paragraphs are checked: grammar fixes underlined red, style
//!   suggestions yellow. With the cursor in one, the change shows: Tab applies, Esc dismisses.
//! - ⌘K asks for a change to the selection (or text at the cursor): ↵ sends it and closes the
//!   box; the rewrite shows as a diff in place. Tab keeps it, Esc throws it away, and ⌘K again
//!   says what else.
//! - ⌘' and ⌘⇧' go to the next and the last of all these.

mod ai;
pub mod complete;
pub mod look;
mod opening;
pub mod page;
mod writing;

use std::collections::HashSet;
use std::ops::Range;

use ai::{Answer, Part};
use serde_json::{Value, json};
use tau_protocol::size;
use tau_protocol::{Cmd, Color, Entry, Flags, Grant, Key, Look, Manifest, Mark, Message, Msg, Node, Problem, Skill, Style, To, Tool, View, div, text};
use tau_sdk::App;
use typst_syntax::SyntaxNode;

/// The editor's field, and the ⌘K box's.
const TEXT: &str = "text";
const INSTRUCTION: &str = "instruction";
/// How long after the last change it's saved, and how often the file's looked at.
const SAVE_AFTER: u64 = 500;
const LOOK_EVERY: u64 = 1000;
/// How long a pause is before paragraphs are checked.
const IDLE: u64 = 3000;
/// How much is checked at once, and how many suggestions a paragraph has at most (of which style).
const BATCH: usize = 2400;
const MOST: usize = 2;
const MOST_STYLE: usize = 1;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Prompt,
    Writing,
    Proposed,
}

/// A ⌘K edit of `from..to` (which was `original`): the instructions before this one and what
/// they made, and what's proposed now.
struct Editing {
    from: usize,
    to: usize,
    original: String,
    instruction: String,
    proposal: String,
    phase: Phase,
    earlier: Vec<(String, String)>,
    /// Its box is open, asking what to do: ⌘K opens it, ↵ sends what's said and closes it.
    asking: bool,
}

struct Suggestion {
    from: usize,
    to: usize,
    replacement: String,
    reason: String,
    grammar: bool,
}

#[derive(Default)]
pub struct Editor {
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
    /// It's been given the user's models.
    ai: bool,
    agents: ai::Agents,
    editing: Option<Editing>,
    suggestions: Vec<Suggestion>,
    /// Paragraphs being checked, as they were; those checked already; spots the user changed
    /// a suggestion in themselves (not suggested again); and what they dismissed.
    checking: Vec<(Range<usize>, String)>,
    more_to_check: bool,
    checked: HashSet<String>,
    touched: Vec<Range<usize>>,
    dismissed: HashSet<String>,
    /// What the AI's doing, or what went wrong.
    said: Option<String>,
    completion: Option<complete::Completion>,
    /// A look at the file on disk is under way: the next is set once it's read.
    looking: bool,
    /// Where the cursor was left by typing, till it's moved.
    typed_to: Option<usize>,
    /// The last completion asked of Typst, and where.
    asked: (u64, usize),
    opening: Option<opening::Opening>,
}

impl App for Editor {
    fn manifest() -> Manifest {
        let open = Tool {
            name: "open".into(),
            description: "Open a file in tau's editor, a session of its own beside this one that the user goes to with ⌥Tab: a Typst \
                          document, say. What they type is saved to the file as they go, so read it again before you change it. Your own \
                          edits to it show up in the editor."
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
        let mut editor = Editor { ai: flags.grants.contains(&Grant::Models), ..Editor::default() };
        let saved: Value = flags.saved.and_then(|saved| serde_json::from_str(&saved).ok()).unwrap_or_default();
        let mut out = vec![];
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
            Msg::Selected { field, from, to } if field == TEXT => self.select(from, to, &mut out),
            Msg::Completed { tag, from, choices } => self.completed(tag, from, choices),
            Msg::FilesChanged => {
                if let Some(path) = &self.path
                    && self.writing.is_none()
                    && !self.loading
                {
                    out.push(Cmd::Read(path.clone()));
                }
            }
            Msg::Key { field: Some(field), key: Key::Shortcut(keys) } if field == TEXT => self.keystroke(&keys, &mut out),
            Msg::Entered { field, text, .. } if field == INSTRUCTION => self.instructed(text, &mut out),
            Msg::Key { field: Some(field), key: Key::Escape } if field == INSTRUCTION => self.reject(&mut out),
            Msg::Key { field: Some(field), key: Key::Tab } if field == INSTRUCTION => self.accept(&mut out),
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
            Msg::Agent(agent, heard) => {
                if let Some(answer) = self.agents.heard(agent, heard, &mut out) {
                    self.answered(answer, &mut out);
                }
            }
            Msg::Read { path, text } if Some(&path) == self.path.as_ref() => self.read(text, &mut out),
            Msg::Wrote { path, done } if Some(&path) == self.path.as_ref() => match done {
                Ok(()) => (self.on_disk, self.failed) = (self.writing.take(), None),
                Err(why) => (self.writing, self.failed) = (None, Some(format!("Couldn't save: {why}"))),
            },
            Msg::Checked { tag, problems } if tag == self.version => self.problems = problems,
            Msg::Woke(tag) => self.woke(&tag, &mut out),
            Msg::Closing => {
                if self.edited() {
                    self.write(&mut out);
                }
                for agent in ai::ALL {
                    self.agents.stop(agent, &mut out);
                }
            }
            _ => {}
        }
        self.mark(&mut out);
        out
    }

    fn view(&self) -> View {
        let title = self.path.as_deref().map_or("Editor", |path| path.rsplit('/').next().unwrap_or(path)).to_string();
        let agents = if self.ai { ai::Agents::declared() } else { vec![] };
        View { title, listed: self.path.is_some(), ui: Some(self.layout()), agents, ..View::default() }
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
            Cmd::Start { plugin: "editor".into(), props: json!({ "path": path }) },
            Cmd::Answer(Ok(format!("{path} is open in the editor, beside this session."))),
        ],
        Some(_) => vec![Cmd::Answer(Err("give the file's full path".into()))],
        None => vec![Cmd::Answer(Err("missing `path`".into()))],
    }
}

/// Where `at` is once `from..to` is `len` long.
/// A Typst completion's snippet as it's put in: its placeholders (`${}`, `${name}`) left
/// as what they hold, and how many characters from its end the first leaves the cursor.
fn snippet(apply: &str) -> (String, usize) {
    let mut insert = String::new();
    let mut cursor = None;
    let mut rest = apply;
    while let Some(start) = rest.find("${") {
        insert.push_str(&rest[..start]);
        cursor.get_or_insert(insert.len());
        let after = &rest[start + 2..];
        let end = after.find('}').unwrap_or(after.len());
        insert.push_str(&after[..end]);
        rest = after.get(end + 1..).unwrap_or("");
    }
    insert.push_str(rest);
    let back = cursor.map_or(0, |at| insert[at..].chars().count());
    (insert, back)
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

    /// The file as it is: the first time, what's shown; after, what's changed in it since is
    /// brought in.
    fn read(&mut self, text: Result<String, String>, out: &mut Vec<Cmd>) {
        let first = std::mem::take(&mut self.loading);
        if first || std::mem::take(&mut self.looking) {
            out.push(Cmd::Wake { after: LOOK_EVERY, tag: "look".into() });
        }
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
        if !(from <= to && self.text.is_char_boundary(from) && self.text.is_char_boundary(to)) {
            return;
        }
        for spot in self.suggestions.iter().filter(|s| from <= s.to && to >= s.from) {
            self.touched.push(spot.from..spot.to);
        }
        self.applied(from, to, text);
        self.typed_to = Some(from + text.len());
        self.said = None;
        self.changed(out);
    }

    /// `from..to` changed to `text` by the editor: the field's told, and it's as if typed.
    fn change(&mut self, from: usize, to: usize, text: &str, out: &mut Vec<Cmd>) {
        out.push(Cmd::Edit { id: TEXT.into(), from, to, text: text.into() });
        self.applied(from, to, text);
        self.changed(out);
    }

    /// The text changed: what's placed in it moves with it.
    fn applied(&mut self, from: usize, to: usize, text: &str) {
        self.text.replace_range(from..to, text);
        let len = text.len();
        let shift = |range: &mut Range<usize>| *range = moved(range.start, from, to, len)..moved(range.end, from, to, len);
        self.suggestions.retain(|s| !(from <= s.to && to >= s.from));
        for s in &mut self.suggestions {
            (s.from, s.to) = (moved(s.from, from, to, len), moved(s.to, from, to, len));
        }
        if let Some(editing) = &mut self.editing {
            (editing.from, editing.to) = (moved(editing.from, from, to, len), moved(editing.to, from, to, len));
        }
        for (range, _) in &mut self.checking {
            shift(range);
        }
        for range in &mut self.touched {
            shift(range);
        }
        let (a, b) = self.selected;
        self.selected = (moved(a, from, to, len), moved(b, from, to, len));
        self.completion = None;
    }

    fn select(&mut self, from: usize, to: usize, out: &mut Vec<Cmd>) {
        self.selected = (from.min(self.text.len()), to.min(self.text.len()));
        let busy = self.editing.is_some() || self.active_suggestion().is_some();
        let typing = from == to && self.typed_to.take() == Some(from) && !busy;
        self.completion = None;
        if typing {
            let tree = self.tree().clone();
            self.completion = complete::complete(&self.text, &tree, from);
        }
        if typing {
            self.asked = (self.asked.0 + 1, from);
            out.push(Cmd::Complete { tag: self.asked.0, source: self.text.clone(), at: from, root: self.folder() });
        }
    }

    /// What Typst offers where the cursor was asked about: what starts with what's typed, in
    /// place of the editor's own, if it offers any.
    fn completed(&mut self, tag: u64, from: usize, offered: Vec<tau_protocol::Completion>) {
        let at = self.asked.1;
        if tag != self.asked.0 || self.selected != (at, at) || from > at || !self.text.is_char_boundary(from) || !self.text.is_char_boundary(at) {
            return;
        }
        let typed = &self.text[from..at];
        let mut choices: Vec<complete::Choice> = vec![];
        for offer in offered {
            let (insert, back) = snippet(&offer.apply);
            if !insert.starts_with(typed) || insert == typed || choices.iter().any(|choice| choice.insert == insert) {
                continue;
            }
            let detail = offer.detail.split(". ").next().unwrap_or_default().trim_end_matches('.').to_string();
            let glyph = if detail.is_empty() { offer.kind } else { detail };
            choices.push(complete::Choice { name: offer.label, glyph, insert, back });
        }
        if !choices.is_empty() {
            choices.truncate(8);
            self.completion = Some(complete::Completion { from, to: at, choices, chosen: 0 });
        }
    }

    fn complete(&mut self, out: &mut Vec<Cmd>) {
        let Some(completion) = self.completion.take() else { return };
        let choice = completion.choice().clone();
        let end = completion.from + choice.insert.len() - choice.insert.chars().rev().take(choice.back).map(char::len_utf8).sum::<usize>();
        self.change(completion.from, completion.to, &choice.insert, out);
        self.selected = (end, end);
        out.push(Cmd::Select { id: TEXT.into(), from: end, to: end });
    }

    /// The text's changed: it's saved soon, checked, and its paragraphs looked at again later.
    fn changed(&mut self, out: &mut Vec<Cmd>) {
        self.version += 1;
        if self.edited() {
            out.push(Cmd::Wake { after: SAVE_AFTER, tag: format!("save:{}", self.version) });
        }
        out.push(Cmd::Check { tag: self.version, source: self.text.clone(), root: self.folder() });
        if self.ai {
            out.push(Cmd::Wake { after: IDLE, tag: format!("suggest:{}", self.version) });
        }
    }

    fn woke(&mut self, tag: &str, out: &mut Vec<Cmd>) {
        let (what, version) = tag.split_once(':').unwrap_or((tag, ""));
        let now = version.parse() == Ok(self.version);
        match what {
            "save" if now && self.edited() => self.write(out),
            "suggest" if now && !self.agents.running(ai::SUGGEST) => self.check_paragraphs(out),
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

    fn keystroke(&mut self, keys: &str, out: &mut Vec<Cmd>) {
        match keys {
            "cmd-s" => self.write(out),
            "tab" if self.completion.is_some() => self.complete(out),
            "escape" if self.completion.is_some() => self.completion = None,
            "tab" => self.accept(out),
            "escape" => self.reject(out),
            "cmd-k" if self.ai => self.open_edit(out),
            "cmd-'" => self.jump(true, out),
            "cmd-shift-'" => self.jump(false, out),
            _ => {}
        }
    }

    /// The keys it takes from the editor: Tab and Esc only while they've something to do.
    fn keys(&self) -> Vec<String> {
        let mut keys = vec!["cmd-s", "cmd-'", "cmd-shift-'"];
        if self.ai {
            keys.push("cmd-k");
        }
        if self.editing.is_some() || self.active_suggestion().is_some() || self.completion.is_some() {
            keys.extend(["tab", "escape"]);
        }
        keys.into_iter().map(str::to_string).collect()
    }

    /// ⌘K: its box, for a new rewrite, or to say what else of the one shown.
    fn open_edit(&mut self, out: &mut Vec<Cmd>) {
        match &mut self.editing {
            Some(editing) => editing.asking = true,
            None => {
                let (from, to) = (self.selected.0.min(self.selected.1), self.selected.0.max(self.selected.1));
                let original = self.text[from..to].to_string();
                let (instruction, proposal) = (String::new(), String::new());
                self.editing = Some(Editing { from, to, original, instruction, proposal, phase: Phase::Prompt, earlier: vec![], asking: true });
            }
        }
        out.push(Cmd::FocusField(INSTRUCTION.into()));
    }

    fn instructed(&mut self, instruction: String, out: &mut Vec<Cmd>) {
        let Some(editing) = &mut self.editing else { return };
        let instruction = instruction.trim().to_string();
        if editing.phase == Phase::Proposed && (instruction.is_empty() || instruction == editing.instruction) {
            return self.accept(out);
        }
        if instruction.is_empty() && editing.phase == Phase::Prompt {
            return self.reject(out);
        }
        editing.asking = false;
        out.push(Cmd::FocusField(TEXT.into()));
        if instruction.is_empty() {
            return;
        }
        if editing.phase == Phase::Proposed && !editing.proposal.is_empty() {
            editing.earlier.push((editing.instruction.clone(), editing.proposal.clone()));
        }
        let latest = editing.earlier.last().map_or(editing.original.clone(), |(_, result)| result.clone());
        (editing.instruction, editing.phase) = (instruction.clone(), Phase::Writing);
        editing.proposal.clear();
        let prompt = ai::edit(&self.text[..editing.from], &latest, &self.text[editing.to..], &instruction, &editing.earlier, &editing.original);
        out.push(Cmd::SetField { id: INSTRUCTION.into(), text: String::new() });
        self.agents.ask(ai::EDIT, prompt, out);
    }

    fn rewritten(&mut self, said: &str, done: bool) {
        let Some(editing) = &mut self.editing else { return };
        let mut proposal = ai::cleaned(said, done);
        if done && !editing.original.ends_with('\n') {
            proposal = proposal.trim_end_matches('\n').to_string();
        }
        editing.proposal = proposal;
        if done {
            editing.phase = if editing.proposal.is_empty() { Phase::Prompt } else { Phase::Proposed };
            if editing.proposal.is_empty() {
                self.said = Some("Nothing came back.".into());
            }
        }
    }

    /// Tab: what's proposed or suggested under the cursor, taken.
    fn accept(&mut self, out: &mut Vec<Cmd>) {
        if let Some(editing) = self.editing.take_if(|editing| editing.phase == Phase::Proposed) {
            let end = editing.from + editing.proposal.len();
            self.change(editing.from, editing.to, &editing.proposal, out);
            out.extend([Cmd::Select { id: TEXT.into(), from: end, to: end }, Cmd::FocusField(TEXT.into())]);
        } else if let Some(ix) = self.active_suggestion() {
            let suggestion = self.suggestions.remove(ix);
            let end = suggestion.from + suggestion.replacement.len();
            self.change(suggestion.from, suggestion.to, &suggestion.replacement, out);
            out.push(Cmd::Select { id: TEXT.into(), from: end, to: end });
        }
    }

    /// Esc: what's proposed or suggested under the cursor, thrown away.
    fn reject(&mut self, out: &mut Vec<Cmd>) {
        if let Some(editing) = self.editing.take() {
            self.agents.stop(ai::EDIT, out);
            out.extend([Cmd::FocusField(TEXT.into()), Cmd::Select { id: TEXT.into(), from: editing.from, to: editing.to }]);
        } else if let Some(ix) = self.active_suggestion() {
            let suggestion = self.suggestions.remove(ix);
            self.dismissed.insert(self.text[suggestion.from..suggestion.to].to_string());
        }
    }

    fn check_paragraphs(&mut self, out: &mut Vec<Cmd>) {
        let cursor = self.selected.0;
        let mut candidates: Vec<Range<usize>> = ai::prose(&self.text).into_iter().filter(|block| !self.checked.contains(&self.text[block.clone()])).collect();
        candidates.sort_by_key(|block| block.start.abs_diff(cursor));
        let (mut batch, mut size) = (vec![], 0);
        for block in &candidates {
            if !batch.is_empty() && size + block.len() > BATCH {
                break;
            }
            size += block.len();
            batch.push((block.clone(), self.text[block.clone()].to_string()));
        }
        if batch.is_empty() {
            return;
        }
        self.more_to_check = candidates.len() > batch.len();
        let paragraphs: Vec<&str> = batch.iter().map(|(_, text)| text.as_str()).collect();
        let prompt = ai::suggest(&self.text, &paragraphs);
        self.checking = batch;
        self.agents.ask(ai::SUGGEST, prompt, out);
    }

    fn suggested(&mut self, said: &str, out: &mut Vec<Cmd>) {
        let grammar_words = [
            "spell", "typo", "grammar", "agree", "punctuat", "tense", "article", "plural", "singular", "capitali", "missing word", "doubled", "duplicate",
            "apostrophe", "hyphen", "comma splice", "run-on",
        ];
        let mut ranked: Vec<(String, String, String, bool)> = ai::items(said)
            .iter()
            .filter_map(|item| {
                let (quote, replacement) = (item["quote"].as_str()?, item["replacement"].as_str()?);
                let reason: String = item["reason"].as_str().unwrap_or_default().chars().take(60).collect();
                let grammar = match item["kind"].as_str() {
                    Some("grammar") => true,
                    Some("style") => false,
                    _ => grammar_words.iter().any(|word| reason.to_lowercase().contains(word)),
                };
                Some((quote.to_string(), replacement.to_string(), reason, grammar))
            })
            .collect();
        ranked.sort_by_key(|(.., grammar)| !grammar);
        for (range, was) in std::mem::take(&mut self.checking) {
            if self.text.get(range.clone()) != Some(was.as_str()) {
                continue;
            }
            self.checked.insert(was.clone());
            let here = |s: &Suggestion| s.from < range.end && range.start < s.to;
            let (mut total, mut style) =
                (self.suggestions.iter().filter(|s| here(s)).count(), self.suggestions.iter().filter(|s| here(s) && !s.grammar).count());
            for (quote, replacement, reason, grammar) in &ranked {
                if total >= MOST || (!grammar && style >= MOST_STYLE) || quote.is_empty() || quote == replacement || self.dismissed.contains(quote) {
                    continue;
                }
                let Some(at) = was.find(quote.as_str()) else { continue };
                if was[at + 1..].contains(quote.as_str()) {
                    continue;
                }
                let (from, to) = (range.start + at, range.start + at + quote.len());
                let overlaps = self.suggestions.iter().any(|s| s.from < to && from < s.to);
                if overlaps || self.touched.iter().any(|spot| spot.start <= to && from <= spot.end) {
                    continue;
                }
                self.suggestions.push(Suggestion { from, to, replacement: replacement.clone(), reason: reason.clone(), grammar: *grammar });
                total += 1;
                style += usize::from(!grammar);
            }
        }
        if self.more_to_check {
            out.push(Cmd::Wake { after: 600, tag: format!("suggest:{}", self.version) });
        }
    }

    fn active_suggestion(&self) -> Option<usize> {
        let (from, to) = self.selected;
        (from == to).then(|| self.suggestions.iter().position(|s| s.from <= from && from <= s.to)).flatten()
    }

    /// ⌘' (`forward`) and ⌘⇧': the next or last suggestion, problem or ⟨placeholder⟩.
    fn jump(&mut self, forward: bool, out: &mut Vec<Cmd>) {
        let mut all: Vec<usize> =
            self.suggestions.iter().map(|s| s.from).chain(self.problems.iter().map(|p| p.from)).collect();
        all.extend(self.text.match_indices('⟨').map(|(at, _)| at));
        all.sort_unstable();
        all.dedup();
        let at = self.selected.0;
        let to = if forward { all.iter().find(|&&m| m > at).or(all.first()) } else { all.iter().rev().find(|&&m| m < at).or(all.last()) };
        if let Some(&to) = to {
            out.push(Cmd::Select { id: TEXT.into(), from: to, to });
        }
    }

    fn answered(&mut self, answer: Answer, out: &mut Vec<Cmd>) {
        match answer {
            Answer::Said(ai::EDIT, said) => self.rewritten(&said, false),
            Answer::Done(ai::EDIT, said) => self.rewritten(&said, true),
            Answer::Done(ai::SUGGEST, said) => self.suggested(&said, out),
            Answer::Failed(agent, why) => {
                match agent {
                    ai::EDIT => {
                        if let Some(editing) = &mut self.editing {
                            editing.phase = Phase::Prompt;
                        }
                    }
                    ai::SUGGEST => self.checking.clear(),
                    _ => {}
                }
                self.said = Some(format!("The AI failed: {why}"));
            }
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

    fn folder(&self) -> Option<String> {
        self.path.as_deref().and_then(|path| path.rsplit_once('/')).map(|(dir, _)| if dir.is_empty() { "/" } else { dir }.to_string())
    }

    /// How the text looks, told when it's changed.
    fn mark(&mut self, out: &mut Vec<Cmd>) {
        let (from, to) = self.selected;
        let tree = self.tree().clone();
        let mut marks = look::marks(&self.text, &tree, from.min(to)..to.max(from), &page::read(&self.text), &self.problems, self.folder().as_deref());
        self.ai_marks(&mut marks);
        if let Some(completion) = &self.completion {
            let style = Style { color: Some(Color::Dim), ..Style::default() };
            marks.push(Mark { from: completion.to, to: completion.to, look: Look::Show { text: completion.rest().to_string(), style } });
        }
        if marks != self.marked {
            self.marked = marks.clone();
            out.push(Cmd::Mark { id: TEXT.into(), marks });
        }
    }

    fn ai_marks(&self, marks: &mut Vec<Mark>) {
        let style = |from: usize, to: usize, style: Style| Mark { from, to, look: Look::Style(style) };
        let active_suggestion = self.active_suggestion();
        for (ix, s) in self.suggestions.iter().enumerate() {
            if Some(ix) == active_suggestion {
                marks.extend(diff(s.from, &self.text[s.from..s.to], &s.replacement, false));
            } else {
                let (color, wavy) = if s.grammar { (Color::Danger, false) } else { (Color::Warning, true) };
                marks.push(style(s.from, s.to, Style { underline: Some(color), wavy, ..Style::default() }));
            }
        }
        if let Some(editing) = &self.editing
            && editing.phase != Phase::Prompt
        {
            marks.extend(diff(editing.from, &editing.original, &editing.proposal, editing.phase == Phase::Writing));
        }
    }

    /// What the AI's doing, or what's under the cursor and what the keys do with it.
    fn card(&self) -> Option<(String, Color)> {
        if let Some(editing) = &self.editing {
            return Some(match editing.phase {
                Phase::Prompt if editing.original.is_empty() => ("⌘K writes at the cursor: say what, ↵ · Esc closes".into(), Color::Muted),
                Phase::Prompt => ("⌘K changes the selection: say how, ↵ · Esc closes".into(), Color::Muted),
                Phase::Writing => ("Writing… · Esc stops".into(), Color::Accent),
                Phase::Proposed if editing.asking => ("Say what else, ↵ · Esc throws it away".into(), Color::Muted),
                Phase::Proposed => ("Tab keeps it · Esc throws it away · ⌘K says what else".into(), Color::Muted),
            });
        }
        if let Some(ix) = self.active_suggestion() {
            let s = &self.suggestions[ix];
            let kind = if s.grammar { "Grammar fix" } else { "Style" };
            return Some((format!("{kind}: {} · Tab applies · Esc dismisses", s.reason), if s.grammar { Color::Danger } else { Color::Warning }));
        }
        if let Some(completion) = &self.completion {
            let choice = completion.choice();
            let others: Vec<&str> = completion.choices.iter().skip(1).take(4).map(|choice| choice.name.as_str()).collect();
            let also = if others.is_empty() { String::new() } else { format!(" · also {}", others.join(", ")) };
            return Some((format!("Tab: {} {}{also} · Esc", choice.name, choice.glyph), Color::Muted));
        }
        let at = self.selected.0;
        if let Some(problem) = self.problems.iter().find(|p| p.from <= at && at <= p.to.max(p.from + 1)) {
            return Some((problem.message.clone(), if problem.error { Color::Danger } else { Color::Warning }));
        }
        self.said.clone().map(|said| (said, Color::Muted))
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
            keys: self.keys(),
        });
        let name = self.path.as_deref().map_or("Nothing open", |path| path.rsplit('/').next().unwrap_or(path));
        let state = match (&self.failed, self.card()) {
            (Some(failed), _) => text(failed.clone()).color(Color::Danger),
            (None, Some((card, color))) => text(card).color(color),
            (None, None) if self.edited() => text("Saving…").color(Color::Dim),
            (None, None) => text(""),
        };
        let words = self.parsed.as_ref().map_or(0, |(_, tree)| look::words(tree));
        let errors = self.problems.iter().filter(|problem| problem.error).count();
        let mut bar = div()
            .row()
            .gap(12)
            .center()
            .pad(16, 4)
            .size(size::SMALL)
            .fill(Color::Surface)
            .child(text(name).color(Color::Muted))
            .child(state.grow())
            .child(text(format!("{words} {}", if words == 1 { "word" } else { "words" })).color(Color::Dim));
        if errors > 0 {
            bar = bar.child(text(format!("{errors} {}", if errors == 1 { "error" } else { "errors" })).color(Color::Danger));
        }
        let writing = div().grow().child(editor).child(bar);
        if let Some(opening) = &self.opening {
            return writing.child(opening.view()).into();
        }
        let Some(editing) = self.editing.as_ref().filter(|editing| editing.asking) else { return writing.into() };
        let placeholder = match editing.phase {
            Phase::Proposed => "Say what else, or ↵ to keep it…",
            _ if editing.original.is_empty() => "What to write here…",
            _ => "How to change it…",
        };
        let field = Node::Field { id: INSTRUCTION.into(), placeholder: placeholder.into() };
        let prompt = div().row().gap(8).center().pad(12, 8).width(560).fill(Color::Surface).border(Color::Border).round(6).shadow().float(40);
        writing.child(prompt.child(text("✦").color(Color::Accent)).child(field)).into()
    }
}

/// `was` (at `from`) becoming `now`, shown in place: what goes struck out, what comes added.
/// While it's being written, what it hasn't reached yet is only dimmed.
fn diff(from: usize, was: &str, now: &str, writing: bool) -> Vec<Mark> {
    let parts = ai::word_diff(was, now);
    let reached = if writing { parts.iter().rposition(|part| matches!(part, Part::Same(_))).map_or(0, |ix| ix + 1) } else { parts.len() };
    let mut marks = vec![];
    let mut at = from;
    for (ix, part) in parts.iter().enumerate() {
        match part {
            Part::Same(text) => at += text.len(),
            Part::Gone(text) => {
                let style = if ix < reached {
                    Style { strike: true, color: Some(Color::Danger), ..Style::default() }
                } else {
                    Style { color: Some(Color::Dim), ..Style::default() }
                };
                marks.push(Mark { from: at, to: at + text.len(), look: Look::Style(style) });
                at += text.len();
            }
            Part::New(text) => {
                let style = Style { color: Some(Color::Success), underline: Some(Color::Success), ..Style::default() };
                marks.push(Mark { from: at, to: at, look: Look::Show { text: text.clone(), style } });
            }
        }
    }
    marks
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

tau_sdk::app!(Editor);

#[cfg(test)]
mod tests {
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
    fn what_is_given_is_shown_styled_and_saved_as_it_is_typed() {
        let (mut editor, opened) = given("/d/a.typ", "= Hi\n");
        assert!(opened.contains(&Cmd::Read("/d/a.typ".into())) && opened.contains(&Cmd::SetField { id: TEXT.into(), text: "= Hi\n".into() }));
        assert!(opened.iter().any(|cmd| matches!(cmd, Cmd::Mark { .. })));
        let after = typed(&mut editor, 5, 5, "x");
        assert!(after.contains(&Cmd::Wake { after: SAVE_AFTER, tag: format!("save:{}", editor.version) }));
        assert!(editor.update(Msg::Woke("save:1".into()), 0).iter().all(|cmd| !matches!(cmd, Cmd::Write { .. })), "an older change's wait");
        let saved = editor.update(Msg::Woke(format!("save:{}", editor.version)), 0);
        assert!(saved.contains(&Cmd::Write { path: "/d/a.typ".into(), text: "= Hi\nx".into() }));
        editor.update(Msg::Wrote { path: "/d/a.typ".into(), done: Ok(()) }, 0);
        assert!(!editor.edited());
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

    fn thinking(path: &str, text: &str) -> Editor {
        let (mut editor, _) = Editor::init(Flags { props: json!({ "path": path }), grants: vec![Grant::Models], ..Flags::default() });
        editor.update(Msg::Read { path: path.into(), text: Ok(text.into()) }, 0);
        editor
    }

    fn hear(editor: &mut Editor, agent: tau_protocol::AgentId, said: &str) {
        editor.update(Msg::Agent(agent, tau_protocol::Heard::Text(said.into())), 0);
        editor.update(Msg::Agent(agent, tau_protocol::Heard::Done { left: vec![] }), 0);
    }

    fn asked(cmds: &[Cmd], agent: tau_protocol::AgentId) -> Option<String> {
        cmds.iter().find_map(|c| if let Cmd::Agent(a, tau_protocol::Command::Run(prompt)) = c { (*a == agent).then(|| prompt.clone()) } else { None })
    }

    fn shown(editor: &Editor) -> Vec<String> {
        editor.marked.iter().filter_map(|m| if let Look::Show { text, .. } = &m.look { Some(text.clone()) } else { None }).collect()
    }

    #[test]
    fn what_is_typed_is_completed_with_tab_and_esc_drops_it() {
        let (mut editor, _) = given("/tmp/a.typ", "Wings\n");
        let out = typed(&mut editor, 6, 6, "#ima");
        assert!(out.iter().any(|cmd| matches!(cmd, Cmd::Complete { at: 10, .. })), "Typst's asked too");
        assert!(takes(&editor, "tab") && takes(&editor, "escape"));
        assert!(out.iter().any(|cmd| matches!(cmd, Cmd::Mark { marks, .. } if marks.iter().any(|m| matches!(&m.look, Look::Show { text, .. } if text == "ge()")))), "the rest shown after the cursor");
        let done = key(&mut editor, "tab");
        assert_eq!(editor.text, "Wings\n#image()");
        assert!(done.contains(&Cmd::Select { id: TEXT.into(), from: 13, to: 13 }), "the cursor between the brackets");
        typed(&mut editor, 13, 13, " $x = alp");
        key(&mut editor, "escape");
        assert!(editor.completion.is_none() && !takes(&editor, "tab"), "Esc drops it, and Tab is the editor's again");
    }

    #[test]
    fn what_typst_offers_takes_the_place_of_the_editors_own() {
        let (mut editor, _) = given("/tmp/a.typ", "#let slide(title, body) = body\n");
        let out = typed(&mut editor, 31, 31, "#sl");
        let tag = out.iter().find_map(|cmd| if let Cmd::Complete { tag, .. } = cmd { Some(*tag) } else { None }).unwrap();
        let offer = |label: &str, apply: &str| tau_protocol::Completion { label: label.into(), apply: apply.into(), detail: "Its own. More.".into(), kind: "func".into() };
        editor.update(Msg::Completed { tag, from: 32, choices: vec![offer("image", "image(${})"), offer("slide", "slide(${title}, ${body})")] }, 0);
        let completion = editor.completion.clone().unwrap();
        assert_eq!(completion.choices.len(), 1, "only what starts with what's typed");
        assert_eq!((completion.rest(), completion.choice().glyph.as_str()), ("ide(title, body)", "Its own"));
        key(&mut editor, "tab");
        assert!(editor.text.ends_with("#slide(title, body)"));
        assert_eq!(editor.selected, (38, 38), "the cursor at the first placeholder");
        let out = typed(&mut editor, 50, 50, " #ima");
        let stale = out.iter().find_map(|cmd| if let Cmd::Complete { tag, .. } = cmd { Some(*tag) } else { None }).unwrap() - 1;
        let before = editor.completion.clone();
        editor.update(Msg::Completed { tag: stale, from: 52, choices: vec![offer("image", "image(${})")] }, 0);
        assert_eq!(editor.completion, before, "an answer to an older question is dropped");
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
    fn a_snippets_placeholders_are_left_as_what_they_hold() {
        assert_eq!(snippet("image(${})"), ("image()".into(), 1));
        assert_eq!(snippet("grid(columns: ${}, ${})"), ("grid(columns: , )".into(), 3));
        assert_eq!(snippet("alpha"), ("alpha".into(), 0));
    }

    fn key(editor: &mut Editor, keys: &str) -> Vec<Cmd> {
        editor.update(Msg::Key { field: Some(TEXT.into()), key: Key::Shortcut(keys.into()) }, 0)
    }

    fn select(editor: &mut Editor, from: usize, to: usize) {
        editor.update(Msg::Selected { field: TEXT.into(), from, to }, 0);
    }

    fn takes(editor: &Editor, keys: &str) -> bool {
        editor.keys().iter().any(|had| had == keys)
    }

    fn asking(editor: &Editor) -> bool {
        format!("{:?}", editor.view().ui).contains(INSTRUCTION)
    }

    #[test]
    fn the_ai_is_only_there_with_the_models() {
        let (editor, _) = given("/d/a.typ", "x");
        assert!(editor.view().agents.is_empty() && !takes(&editor, "cmd-k"));
        let editor = thinking("/d/a.typ", "x");
        assert_eq!(editor.view().agents.len(), ai::ALL.len());
        assert!(takes(&editor, "cmd-k") && !takes(&editor, "tab"), "Tab's the editor's while there's nothing to take");
    }

    #[test]
    fn command_k_rewrites_the_selection_as_a_diff() {
        let mut editor = thinking("/d/a.typ", "It was very good indeed.");
        select(&mut editor, 7, 16);
        let opened = key(&mut editor, "cmd-k");
        assert!(asking(&editor) && opened.contains(&Cmd::FocusField(INSTRUCTION.into())));
        let asked_for = editor.update(Msg::Entered { field: INSTRUCTION.into(), text: "stronger".into(), when: tau_protocol::When::Next }, 0);
        assert!(asked(&asked_for, ai::EDIT).unwrap().contains("<SELECTION>very good</SELECTION>"));
        assert!(!asking(&editor), "↵ closes the box");
        assert!(asked_for.contains(&Cmd::FocusField(TEXT.into())));
        hear(&mut editor, ai::EDIT, "excellent");
        assert_eq!(shown(&editor), ["excellent"]);
        assert!(editor.marked.iter().any(|m| matches!(&m.look, Look::Style(Style { strike: true, .. })) && (m.from, m.to) == (7, 16)));
        assert!(takes(&editor, "tab") && takes(&editor, "escape"), "the editor's Tab and Esc keep it or throw it away");
        key(&mut editor, "cmd-k");
        assert!(asking(&editor), "⌘K says what else");
        let kept = editor.update(Msg::Entered { field: INSTRUCTION.into(), text: String::new(), when: tau_protocol::When::Next }, 0);
        assert!(kept.contains(&Cmd::Edit { id: TEXT.into(), from: 7, to: 16, text: "excellent".into() }));
        assert_eq!(editor.text, "It was excellent indeed.");
    }

    #[test]
    fn paragraphs_are_checked_and_suggestions_applied_or_dismissed() {
        let mut editor = thinking("/d/a.typ", "Their is a cat.\n\nIt are here.");
        let checking = editor.update(Msg::Woke(format!("suggest:{}", editor.version)), 0);
        assert!(asked(&checking, ai::SUGGEST).unwrap().contains("<paragraphs_to_check>\nTheir is a cat.\n\nIt are here."));
        let found = r#"[{"quote": "Their", "replacement": "There", "reason": "wrong word", "kind": "grammar"}, {"quote": "It are", "replacement": "It is", "reason": "agreement", "kind": "grammar"}]"#;
        hear(&mut editor, ai::SUGGEST, found);
        assert_eq!(editor.suggestions.len(), 2);
        select(&mut editor, 2, 2);
        assert_eq!(shown(&editor), ["There"], "the change, where the cursor is");
        let applied = key(&mut editor, "tab");
        assert!(applied.contains(&Cmd::Edit { id: TEXT.into(), from: 0, to: 5, text: "There".into() }));
        select(&mut editor, 18, 18);
        key(&mut editor, "escape");
        assert!(editor.suggestions.is_empty() && editor.dismissed.contains("It are"));
    }

    #[test]
    fn changes_in_different_places_are_both_kept() {
        assert_eq!(merged("a b c", "A b c", "a b C").as_deref(), Some("A b C"));
        assert_eq!(merged("a b c", "a b c!", "a b c").as_deref(), Some("a b c!"));
        assert_eq!(merged("a b c", "a X c", "a Y c"), None);
    }
}
