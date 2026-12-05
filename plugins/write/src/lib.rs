//! Write: an editor for a Typst document, as Sezai's: a session of its own, of the file the
//! chat's agent opens in it (tau lets it read and write that file only). What's typed is saved as it's typed; what
//! changes the file meanwhile (the agent, say) comes into the editor, merged with what's typed.
//! The text's styled as it'll be typeset (`look`), in a column like the page (`page`), and what
//! Typst finds wrong is underlined.
//!
//! The AI works inline, as in Sezai (`ai`). Tab always means yes and Esc no:
//! - Pause, and a faded continuation appears at the cursor: Tab takes it, ⌘→ one word of it,
//!   Esc dismisses it; typing what it says uses it up. ⌘↵ (or `+++` at the end of a line)
//!   keeps writing for a paragraph or two.
//! - ⌘K asks for a change to the selection (or text at the cursor): the rewrite shows as a
//!   diff in place; Tab keeps it, Esc throws it away, and another instruction refines it.
//! - While you pause, changed paragraphs are checked: grammar fixes underlined red, style
//!   suggestions yellow. With the cursor in one, the change shows: Tab applies, Esc dismisses.
//! - ⌘R reviews the document (or the selection): notes on passages, highlighted; with the
//!   cursor in one, it's in the bar. ⌘' and ⌘⇧' go to the next and the last of all these.

mod ai;
pub mod figures;
#[cfg(target_arch = "wasm32")]
mod guest;
pub mod look;
pub mod page;

use std::collections::{HashSet, VecDeque};
use std::ops::Range;

use ai::{Answer, Part};
use tau_protocol::{Act, Effect, Event, Fill, Frame, Key, Look, MAIN, Mark, Node, Plugin, Problem, Round, Style, Target, Text, Tone};
use typst_syntax::SyntaxNode;

/// The editor's field, and the ⌘K prompt's.
const TEXT: &str = "text";
const INSTRUCTION: &str = "instruction";
/// How long after the last change it's saved, and how often the file's looked at.
const SAVE_AFTER: u64 = 500;
/// Between a figure and the text around it.
const FIGURE_GAP: u16 = 16;
const LOOK_EVERY: u64 = 1000;
/// How long a pause is before a continuation's asked for, and before paragraphs are checked.
const PAUSE: u64 = 650;
const IDLE: u64 = 3000;
/// How much is checked at once, and how many suggestions a paragraph has at most (of which style).
const BATCH: usize = 2400;
const MOST: usize = 2;
const MOST_STYLE: usize = 1;

/// A continuation, shown faded at `at`: `taken` is what of it's been typed or taken already.
struct Ghost {
    at: usize,
    text: String,
    taken: String,
    loading: bool,
    partial: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Prompt,
    Writing,
    Review,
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
}

struct Suggestion {
    from: usize,
    to: usize,
    replacement: String,
    reason: String,
    grammar: bool,
}

struct Note {
    from: usize,
    to: usize,
    comment: String,
    suggestion: Option<String>,
}

#[derive(Default)]
pub struct Write {
    path: Option<String>,
    text: String,
    /// The text as the file has it, as far as is known; and what's being written.
    on_disk: Option<String>,
    writing: Option<String>,
    /// Being read for the first time: what's in it is what's shown.
    loading: bool,
    looking: bool,
    selected: (usize, usize),
    /// Counts the text's changes: what's saved and checked is known by it.
    version: u64,
    parsed: Option<(u64, SyntaxNode)>,
    problems: Vec<Problem>,
    page: Option<page::Page>,
    marked: Vec<Mark>,
    failed: Option<String>,
    laid: Option<Node>,
    agents: ai::Agents,
    ghost: Option<Ghost>,
    /// Where typing last left the cursor: a continuation's asked for there, after a pause.
    typed_at: Option<usize>,
    editing: Option<Editing>,
    suggestions: Vec<Suggestion>,
    /// Paragraphs being checked, as they were; those checked already; spots the user changed
    /// a suggestion in themselves (not suggested again); and what they dismissed.
    checking: Vec<(Range<usize>, String)>,
    more_to_check: bool,
    checked: HashSet<String>,
    touched: Vec<Range<usize>>,
    dismissed: HashSet<String>,
    notes: Vec<Note>,
    reviewing: Option<Option<Range<usize>>>,
    /// What the AI's doing, or what went wrong.
    said: Option<String>,
    /// The wgw figures under its `#widget` calls, and those whose sessions are starting.
    figures: Vec<Figure>,
    starting: VecDeque<u64>,
    next_figure: u64,
    /// The version of the text they're of.
    figured: Option<u64>,
    /// The document's project, for paths from its root; until it's known, the folders it could
    /// be, nearest first, with whether each is one, once that's known.
    root: Option<String>,
    roots: Vec<(String, Option<bool>)>,
}

/// A figure, under a call to `#widget`, in a session of its own once that's started.
struct Figure {
    id: u64,
    call: figures::Call,
    key: Option<u64>,
}

impl Plugin for Write {
    fn name(&self) -> &str {
        "write"
    }

    /// Which file: what's in it is saved as it's written.
    fn save(&self) -> Option<String> {
        self.path.as_ref().map(|path| serde_json::json!({ "path": path }).to_string())
    }

    fn handle(&mut self, event: Event, _now: u64) -> Vec<Effect> {
        let mut out = vec![];
        match event {
            Event::Opened { saved } => {
                ai::Agents::create(&mut out);
                let saved: serde_json::Value = saved.and_then(|saved| serde_json::from_str(&saved).ok()).unwrap_or_default();
                if let Some(path) = saved["path"].as_str() {
                    self.open(path.to_string(), &mut out);
                }
            }
            Event::Given(path) => self.open(path, &mut out),
            Event::Edited { field, from, to, text } if field == TEXT => self.typed(from, to, &text, &mut out),
            Event::Selected { field, from, to } if field == TEXT => {
                self.selected = (from, to);
                if self.ghost.as_ref().is_some_and(|ghost| from != to || from != ghost.at) {
                    self.drop_ghost(&mut out);
                }
            }
            Event::Keystroke { keystroke, .. } => self.keystroke(&keystroke, &mut out),
            Event::Entered { field, text, .. } if field == INSTRUCTION => self.instructed(text, &mut out),
            Event::Key { field: Some(field), key: Key::Escape } if field == INSTRUCTION => self.reject(&mut out),
            Event::Key { field: Some(field), key: Key::Tab } if field == INSTRUCTION => self.accept(&mut out),
            Event::Pressed(what) if what == "close" => out.push(Effect::Close),
            Event::Woke(tag) => self.woke(&tag, &mut out),
            Event::Read { path, text } if Some(&path) == self.path.as_ref() => self.read(text, &mut out),
            Event::Wrote { path, done } if Some(&path) == self.path.as_ref() => match done {
                Ok(()) => (self.on_disk, self.failed) = (self.writing.take(), None),
                Err(why) => (self.writing, self.failed) = (None, Some(format!("Couldn't save: {why}"))),
            },
            Event::Checked { tag, problems } if tag == self.version => self.problems = problems,
            Event::Agent(agent, heard) if agent != MAIN => {
                if let Some(answer) = self.agents.heard(agent, heard, &mut out) {
                    self.answered(answer, &mut out);
                }
            }
            Event::Started(key) => self.figure_started(key, &mut out),
            Event::Files { path, files } => self.looked_for_root(&path, files.as_deref().is_ok_and(figures::marks_a_project)),
            Event::Closing => {
                if self.edited() {
                    self.write(&mut out);
                }
                for agent in ai::ALL {
                    self.agents.stop(agent, &mut out);
                }
            }
            _ => {}
        }
        self.figure(&mut out);
        self.mark(&mut out);
        let layout = self.layout();
        if self.laid.as_ref() != Some(&layout) {
            self.laid = Some(layout.clone());
            out.insert(0, Effect::Layout(layout));
        }
        out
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

impl Write {
    /// `path`, given to it: what was open is saved first.
    fn open(&mut self, path: String, out: &mut Vec<Effect>) {
        if self.path.as_ref() == Some(&path) {
            return;
        }
        if self.edited() {
            self.write(out);
        }
        for agent in ai::ALL {
            self.agents.stop(agent, out);
        }
        (self.ghost, self.editing, self.reviewing, self.said) = (None, None, None, None);
        (self.suggestions, self.notes, self.checking, self.touched) = (vec![], vec![], vec![], vec![]);
        self.checked.clear();
        let name = path.rsplit('/').next().unwrap_or(&path).to_string();
        (self.path, self.on_disk, self.writing, self.loading, self.failed) = (Some(path.clone()), None, None, true, None);
        out.extend([Effect::Describe(name), Effect::Read(path.clone()), Effect::Save]);
        self.root = None;
        self.roots = figures::candidates(&path).into_iter().map(|folder| (folder, None)).collect();
        out.extend(self.roots.iter().map(|(folder, _)| Effect::List(folder.clone())));
        self.figured = None;
        if !std::mem::replace(&mut self.looking, true) {
            out.push(Effect::Wake { after: LOOK_EVERY, tag: "look".into() });
        }
    }

    /// The file as it is: the first time, what's shown; after, what's changed in it since is
    /// brought in.
    fn read(&mut self, text: Result<String, String>, out: &mut Vec<Effect>) {
        let first = std::mem::take(&mut self.loading);
        if !first {
            out.push(Effect::Wake { after: LOOK_EVERY, tag: "look".into() });
        }
        match text {
            Ok(text) if first => {
                (self.text, self.on_disk) = (text.clone(), Some(text.clone()));
                out.push(Effect::SetField { id: TEXT.into(), text });
                self.changed(out);
                out.push(Effect::Wake { after: 1200, tag: format!("suggest:{}", self.version) });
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
                self.change(from, to, &text, out);
            }
            Ok(_) => {}
            // It isn't there yet: it's made.
            Err(why) if first && why.contains("os error 2") => {
                self.text.clear();
                out.push(Effect::SetField { id: TEXT.into(), text: String::new() });
                self.write(out);
                self.changed(out);
            }
            Err(why) if first => self.failed = Some(format!("Couldn't open it: {why}")),
            Err(_) => {}
        }
    }

    /// The user changed `from..to` to `text`.
    fn typed(&mut self, from: usize, to: usize, text: &str, out: &mut Vec<Effect>) {
        if !(from <= to && to <= self.text.len() && self.text.is_char_boundary(from) && self.text.is_char_boundary(to)) {
            return;
        }
        let typing = from == to && !text.is_empty() && !text.contains('\n') && text.chars().count() <= 3;
        let used = self.ghost.as_ref().is_some_and(|ghost| typing && from == ghost.at && ghost.text.starts_with(text));
        for spot in self.suggestions.iter().filter(|s| from <= s.to && to >= s.from) {
            self.touched.push(spot.from..spot.to);
        }
        self.applied(from, to, text);
        if used && let Some(ghost) = &mut self.ghost {
            ghost.at += text.len();
            ghost.text.drain(..text.len());
            ghost.taken.push_str(text);
        } else if self.ghost.is_some() {
            self.drop_ghost(out);
        }
        self.said = self.reviewing.is_some().then(|| self.said.clone()).flatten();
        self.changed(out);
        let cursor = from + text.len();
        if typing && self.ghost.is_none() {
            if self.text[..cursor].ends_with("+++") {
                self.change(cursor - 3, cursor, "", out);
                out.push(Effect::Select { id: TEXT.into(), from: cursor - 3, to: cursor - 3 });
                self.selected = (cursor - 3, cursor - 3);
                self.continuation(true, out);
            } else {
                self.typed_at = Some(cursor);
                out.push(Effect::Wake { after: PAUSE, tag: format!("ghost:{}", self.version) });
            }
        }
    }

    /// `from..to` changed to `text` by this plugin: the editor's told, and it's as if typed.
    fn change(&mut self, from: usize, to: usize, text: &str, out: &mut Vec<Effect>) {
        out.push(Effect::Edit { id: TEXT.into(), from, to, text: text.into() });
        self.applied(from, to, text);
        self.changed(out);
    }

    /// The text changed: what's placed in it moves with it.
    fn applied(&mut self, from: usize, to: usize, text: &str) {
        self.text.replace_range(from..to, text);
        let len = text.len();
        let shift = |range: &mut Range<usize>| *range = moved(range.start, from, to, len)..moved(range.end, from, to, len);
        let touches = |a: usize, b: usize| from <= b && to >= a;
        self.suggestions.retain(|s| !touches(s.from, s.to));
        for s in &mut self.suggestions {
            (s.from, s.to) = (moved(s.from, from, to, len), moved(s.to, from, to, len));
        }
        for note in &mut self.notes {
            (note.from, note.to) = (moved(note.from, from, to, len), moved(note.to, from, to, len));
        }
        self.notes.retain(|note| note.from < note.to);
        if let Some(editing) = &mut self.editing {
            (editing.from, editing.to) = (moved(editing.from, from, to, len), moved(editing.to, from, to, len));
        }
        for (range, _) in &mut self.checking {
            shift(range);
        }
        for range in &mut self.touched {
            shift(range);
        }
        if let Some(Some(range)) = &mut self.reviewing {
            shift(range);
        }
        let (a, b) = self.selected;
        self.selected = (moved(a, from, to, len), moved(b, from, to, len));
    }

    /// The text's changed: it's saved soon, checked, and its paragraphs looked at again later.
    fn changed(&mut self, out: &mut Vec<Effect>) {
        self.version += 1;
        if self.edited() {
            out.push(Effect::Wake { after: SAVE_AFTER, tag: format!("save:{}", self.version) });
        }
        out.push(Effect::Check { tag: self.version, source: self.text.clone() });
        out.push(Effect::Wake { after: IDLE, tag: format!("suggest:{}", self.version) });
    }

    fn woke(&mut self, tag: &str, out: &mut Vec<Effect>) {
        let (what, version) = tag.split_once(':').unwrap_or((tag, ""));
        let now = version.parse() == Ok(self.version);
        match what {
            "save" if now && self.edited() => self.write(out),
            "ghost" if now && self.selected.0 == self.selected.1 && self.typed_at == Some(self.selected.0) && self.continues_here() => {
                self.continuation(false, out)
            }
            "suggest" if now && !self.agents.running(ai::SUGGEST) => self.check_paragraphs(out),
            "look" => match &self.path {
                Some(path) if self.writing.is_none() => out.push(Effect::Read(path.clone())),
                _ => out.push(Effect::Wake { after: LOOK_EVERY, tag: "look".into() }),
            },
            _ => {}
        }
    }

    fn keystroke(&mut self, keystroke: &str, out: &mut Vec<Effect>) {
        match keystroke {
            "cmd-s" => self.write(out),
            "tab" => self.accept(out),
            "escape" => self.reject(out),
            "cmd-right" => self.take_word(out),
            "cmd-k" => self.open_edit(out),
            "cmd-enter" if self.selected.0 == self.selected.1 => self.continuation(true, out),
            "cmd-r" => self.review(out),
            "cmd-'" => self.jump(true, out),
            "cmd-shift-'" => self.jump(false, out),
            _ => {}
        }
    }

    /* ---------------- continuations ---------------- */

    /// Whether to write on from the cursor: at the end of a line of prose that ends its paragraph.
    fn continues_here(&self) -> bool {
        let at = self.selected.0;
        let start = self.text[..at].rfind('\n').map_or(0, |i| i + 1);
        let end = self.text[at..].find('\n').map_or(self.text.len(), |i| at + i);
        let (before, after) = (&self.text[start..at], &self.text[at..end]);
        if before.trim().is_empty() || !after.chars().all(|c| c.is_whitespace() || ")]}>\"'”’»*_`$".contains(c)) {
            return false;
        }
        let next = self.text[end..].strip_prefix('\n').map(|rest| rest.lines().next().unwrap_or("").trim());
        let goes_on =
            next.is_some_and(|next| !next.is_empty() && !next.starts_with(['-', '*', '+', '>', '=', '#']) && !next.starts_with(|c: char| c.is_ascii_digit()));
        !goes_on
    }

    fn continuation(&mut self, long: bool, out: &mut Vec<Effect>) {
        let at = self.selected.0;
        let before = &self.text[..at];
        let partial: String =
            before.chars().rev().take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '\'' | '’' | '-')).collect::<Vec<_>>().into_iter().rev().collect();
        let prompt = ai::complete(before, &self.text[at..], long, &partial);
        self.ghost = Some(Ghost { at, text: String::new(), taken: String::new(), loading: true, partial });
        self.agents.ask(ai::COMPLETE, prompt, out);
    }

    fn continued(&mut self, said: &str, done: bool, out: &mut Vec<Effect>) {
        let Some(ghost) = &mut self.ghost else { return };
        if ai::narrating(said) {
            return self.drop_ghost(out);
        }
        let mut text = ai::cleaned(said, done);
        if !ghost.partial.is_empty() {
            let head = text.trim_start();
            if head.len() < ghost.partial.len() {
                if done || !ghost.partial.to_lowercase().starts_with(&head.to_lowercase()) {
                    self.drop_ghost(out);
                }
                return;
            }
            match head.strip_prefix(ghost.partial.as_str()) {
                Some(rest) => text = rest.to_string(),
                None => return self.drop_ghost(out),
            }
        }
        match text.strip_prefix(ghost.taken.as_str()) {
            Some(rest) => ghost.text = rest.to_string(),
            None => return self.drop_ghost(out),
        }
        if done {
            ghost.loading = false;
            if ghost.text.trim().is_empty() {
                self.ghost = None;
            }
        }
    }

    fn drop_ghost(&mut self, out: &mut Vec<Effect>) {
        if self.ghost.take().is_some_and(|ghost| ghost.loading) {
            self.agents.stop(ai::COMPLETE, out);
        }
    }

    /// One word of the continuation, taken: the rest stays.
    fn take_word(&mut self, out: &mut Vec<Effect>) {
        let Some(ghost) = &self.ghost else { return };
        let spaces = ghost.text.len() - ghost.text.trim_start().len();
        let word = spaces + ghost.text[spaces..].find(char::is_whitespace).unwrap_or(ghost.text.len() - spaces);
        let (at, word) = (ghost.at, ghost.text[..word].to_string());
        self.applied(at, at, &word);
        if let Some(ghost) = &mut self.ghost {
            ghost.at = at + word.len();
            ghost.text.drain(..word.len());
            ghost.taken.push_str(&word);
        }
        out.push(Effect::Edit { id: TEXT.into(), from: at, to: at, text: word.clone() });
        out.push(Effect::Select { id: TEXT.into(), from: at + word.len(), to: at + word.len() });
        self.changed(out);
        if self.ghost.as_ref().is_some_and(|ghost| ghost.text.is_empty() && !ghost.loading) {
            self.ghost = None;
        }
    }

    /* ---------------- ⌘K ---------------- */

    fn open_edit(&mut self, out: &mut Vec<Effect>) {
        if self.editing.is_none() {
            let (from, to) = (self.selected.0.min(self.selected.1), self.selected.0.max(self.selected.1));
            self.drop_ghost(out);
            let original = self.text[from..to].to_string();
            self.editing = Some(Editing { from, to, original, instruction: String::new(), proposal: String::new(), phase: Phase::Prompt, earlier: vec![] });
        }
        out.push(Effect::FocusField(INSTRUCTION.into()));
    }

    fn instructed(&mut self, instruction: String, out: &mut Vec<Effect>) {
        let Some(editing) = &mut self.editing else { return };
        let instruction = instruction.trim().to_string();
        if editing.phase == Phase::Review && (instruction.is_empty() || instruction == editing.instruction) {
            return self.accept(out);
        }
        if instruction.is_empty() {
            return;
        }
        if editing.phase == Phase::Review && !editing.proposal.is_empty() {
            editing.earlier.push((editing.instruction.clone(), editing.proposal.clone()));
        }
        let latest = editing.earlier.last().map_or(editing.original.clone(), |(_, result)| result.clone());
        (editing.instruction, editing.phase) = (instruction.clone(), Phase::Writing);
        editing.proposal.clear();
        let prompt = ai::edit(&self.text[..editing.from], &latest, &self.text[editing.to..], &instruction, &editing.earlier, &editing.original);
        out.push(Effect::SetField { id: INSTRUCTION.into(), text: String::new() });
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
            editing.phase = if editing.proposal.is_empty() { Phase::Prompt } else { Phase::Review };
            if editing.proposal.is_empty() {
                self.said = Some("Nothing came back.".into());
            }
        }
    }

    /// Tab: what's proposed or suggested under the cursor, taken.
    fn accept(&mut self, out: &mut Vec<Effect>) {
        if let Some(editing) = self.editing.take_if(|editing| editing.phase == Phase::Review) {
            let end = editing.from + editing.proposal.len();
            self.change(editing.from, editing.to, &editing.proposal, out);
            out.extend([Effect::Select { id: TEXT.into(), from: end, to: end }, Effect::FocusField(TEXT.into())]);
        } else if let Some(ix) = self.active_suggestion() {
            let suggestion = self.suggestions.remove(ix);
            let end = suggestion.from + suggestion.replacement.len();
            self.change(suggestion.from, suggestion.to, &suggestion.replacement, out);
            out.push(Effect::Select { id: TEXT.into(), from: end, to: end });
        } else if let Some(ix) = self.active_note().filter(|ix| self.notes[*ix].suggestion.is_some()) {
            let note = self.notes.remove(ix);
            let suggestion = note.suggestion.unwrap_or_default();
            self.change(note.from, note.to, &suggestion, out);
        } else if let Some(ghost) = self.ghost.take_if(|ghost| !ghost.text.is_empty()) {
            if ghost.loading {
                self.agents.stop(ai::COMPLETE, out);
            }
            let end = ghost.at + ghost.text.len();
            self.change(ghost.at, ghost.at, &ghost.text, out);
            out.push(Effect::Select { id: TEXT.into(), from: end, to: end });
        }
    }

    /// Esc: what's proposed or suggested under the cursor, thrown away.
    fn reject(&mut self, out: &mut Vec<Effect>) {
        if let Some(editing) = self.editing.take() {
            self.agents.stop(ai::EDIT, out);
            out.extend([Effect::FocusField(TEXT.into()), Effect::Select { id: TEXT.into(), from: editing.from, to: editing.to }]);
        } else if let Some(ix) = self.active_suggestion() {
            let suggestion = self.suggestions.remove(ix);
            self.dismissed.insert(self.text[suggestion.from..suggestion.to].to_string());
        } else if let Some(ix) = self.active_note() {
            self.notes.remove(ix);
        } else {
            self.drop_ghost(out);
        }
    }

    /* ---------------- suggested edits ---------------- */

    fn check_paragraphs(&mut self, out: &mut Vec<Effect>) {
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

    fn suggested(&mut self, said: &str, out: &mut Vec<Effect>) {
        let items = ai::items(said);
        let grammar_words = [
            "spell",
            "typo",
            "grammar",
            "agree",
            "punctuat",
            "tense",
            "article",
            "plural",
            "singular",
            "capitali",
            "missing word",
            "doubled",
            "duplicate",
            "apostrophe",
            "hyphen",
            "comma splice",
            "run-on",
        ];
        let mut ranked: Vec<(String, String, String, bool)> = items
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
            out.push(Effect::Wake { after: 600, tag: format!("suggest:{}", self.version) });
        }
    }

    fn active_suggestion(&self) -> Option<usize> {
        let (from, to) = self.selected;
        (from == to).then(|| self.suggestions.iter().position(|s| s.from <= from && from <= s.to)).flatten()
    }

    /* ---------------- review ---------------- */

    fn review(&mut self, out: &mut Vec<Effect>) {
        if self.text.trim().len() < 20 {
            self.said = Some("Write a little more first.".into());
            return;
        }
        let (from, to) = (self.selected.0.min(self.selected.1), self.selected.0.max(self.selected.1));
        let passage = (from < to).then_some(from..to);
        let prompt = ai::review(&self.text, passage.clone().map(|range| &self.text[range]));
        (self.reviewing, self.said) = (Some(passage), Some("Reading…".into()));
        self.agents.ask(ai::REVIEW, prompt, out);
    }

    fn reviewed(&mut self, said: &str) {
        let within = self.reviewing.take().flatten().unwrap_or(0..self.text.len());
        let mut notes = vec![];
        for item in ai::items(said) {
            let (Some(quote), Some(comment)) = (item["quote"].as_str(), item["comment"].as_str()) else { continue };
            let scope = &self.text[within.clone()];
            let Some(at) = scope.find(quote).filter(|_| !quote.is_empty() && scope.matches(quote).count() == 1) else { continue };
            let from = within.start + at;
            let suggestion = item["suggestion"].as_str().map(str::to_string);
            notes.push(Note { from, to: from + quote.len(), comment: comment.to_string(), suggestion });
        }
        notes.sort_by_key(|note| note.from);
        self.said = Some(match notes.len() {
            0 => "No notes.".into(),
            1 => "1 note: ⌘' goes to it".into(),
            n => format!("{n} notes: ⌘' goes to the next"),
        });
        self.notes = notes;
    }

    fn active_note(&self) -> Option<usize> {
        let (from, to) = self.selected;
        (from == to).then(|| self.notes.iter().position(|note| note.from <= from && from <= note.to)).flatten()
    }

    /// ⌘' (`forward`) and ⌘⇧': the next or last suggestion, note, problem or ⟨placeholder⟩.
    fn jump(&mut self, forward: bool, out: &mut Vec<Effect>) {
        let mut all: Vec<usize> =
            self.suggestions.iter().map(|s| s.from).chain(self.notes.iter().map(|n| n.from)).chain(self.problems.iter().map(|p| p.from)).collect();
        all.extend(self.text.match_indices('⟨').map(|(at, _)| at));
        all.sort_unstable();
        all.dedup();
        let at = self.selected.0;
        let to = if forward { all.iter().find(|&&m| m > at).or(all.first()) } else { all.iter().rev().find(|&&m| m < at).or(all.last()) };
        if let Some(&to) = to {
            out.push(Effect::Select { id: TEXT.into(), from: to, to });
        }
    }

    fn answered(&mut self, answer: Answer, out: &mut Vec<Effect>) {
        match answer {
            Answer::Said(ai::COMPLETE, said) => self.continued(&said, false, out),
            Answer::Done(ai::COMPLETE, said) => self.continued(&said, true, out),
            Answer::Said(ai::EDIT, said) => self.rewritten(&said, false),
            Answer::Done(ai::EDIT, said) => self.rewritten(&said, true),
            Answer::Done(ai::SUGGEST, said) => self.suggested(&said, out),
            Answer::Done(ai::REVIEW, said) => self.reviewed(&said),
            Answer::Failed(agent, why) => {
                match agent {
                    ai::COMPLETE => self.ghost = None,
                    ai::EDIT => {
                        if let Some(editing) = &mut self.editing {
                            editing.phase = Phase::Prompt;
                        }
                    }
                    ai::SUGGEST => self.checking.clear(),
                    _ => self.reviewing = None,
                }
                self.said = Some(format!("The AI failed: {why}"));
            }
            _ => {}
        }
    }

    /* ---------------- saving ---------------- */

    fn write(&mut self, out: &mut Vec<Effect>) {
        if let Some(path) = &self.path {
            self.writing = Some(self.text.clone());
            out.push(Effect::Write { path: path.clone(), text: self.text.clone() });
        }
    }

    fn edited(&self) -> bool {
        self.path.is_some() && !self.loading && self.on_disk.as_deref() != Some(self.text.as_str())
    }

    /* ---------------- how it looks ---------------- */

    fn tree(&mut self) -> &SyntaxNode {
        if self.parsed.as_ref().is_none_or(|(version, _)| *version != self.version) {
            self.parsed = Some((self.version, typst_syntax::parse(&self.text)));
            self.page = Some(page::read(&self.text));
        }
        &self.parsed.as_ref().expect("just parsed").1
    }

    fn mark(&mut self, out: &mut Vec<Effect>) {
        let (from, to) = self.selected;
        let selected = from.min(to)..to.max(from);
        let tree = self.tree().clone();
        let page = self.page.clone().unwrap_or_else(|| page::read(""));
        let mut marks = look::marks(&self.text, &tree, selected, &page, &self.problems);
        self.ai_marks(&mut marks);
        marks.extend(self.figures.iter().filter_map(|figure| {
            let key = figure.key?;
            let node = Box::new(Node::Session { key, beside: vec![] });
            Some(Mark { from: figure.call.to, to: figure.call.to, look: Look::Below { node, height: figure.call.height + FIGURE_GAP } })
        }));
        if marks != self.marked {
            self.marked = marks.clone();
            out.push(Effect::Mark { id: TEXT.into(), marks });
        }
    }

    /// A figure for each call to `#widget`, as the text is now: those that were kept, a session
    /// started for each new one, and those that are gone closed.
    fn figure(&mut self, out: &mut Vec<Effect>) {
        if self.figured == Some(self.version) {
            return;
        }
        self.figured = Some(self.version);
        let Some(document) = self.path.clone() else { return };
        let calls: Vec<figures::Call> = figures::calls(self.tree())
            .into_iter()
            .filter_map(|call| Some(figures::Call { src: figures::resolved(&call.src, &document, self.root.as_deref())?, ..call }))
            .collect();
        let mut had = std::mem::take(&mut self.figures);
        for call in calls {
            match had.iter().position(|figure| figure.call.src == call.src) {
                Some(ix) => {
                    let mut figure = had.remove(ix);
                    if let Some(key) = figure.key.filter(|_| figure.call.view != call.view) {
                        out.push(Effect::Say { to: key, text: call.view.to_string() });
                    }
                    figure.call = call;
                    self.figures.push(figure);
                }
                None => {
                    let id = self.next_figure;
                    self.next_figure += 1;
                    out.push(Effect::Start(Target::New("wgw".into())));
                    self.starting.push_back(id);
                    self.figures.push(Figure { id, call, key: None });
                }
            }
        }
        out.extend(had.into_iter().filter_map(|gone| gone.key).map(Effect::CloseSession));
    }

    /// Whether `folder` is a project's: the project's the nearest that is, once all nearer are
    /// known not to be (or the document's folder, if none is).
    fn looked_for_root(&mut self, folder: &str, project: bool) {
        let Some(ix) = self.roots.iter().position(|(candidate, _)| candidate == folder) else { return };
        self.roots[ix].1 = Some(project);
        let found = match self.roots.iter().position(|(_, project)| *project != Some(false)) {
            Some(ix) if self.roots[ix].1 == Some(true) => Some(self.roots[ix].0.clone()),
            Some(_) => return,
            None => self.roots.first().map(|(folder, _)| folder.clone()),
        };
        (self.root, self.roots, self.figured) = (found, vec![], None);
    }

    /// A figure's session has started: it's given the figure's file, and told how to show it.
    fn figure_started(&mut self, key: u64, out: &mut Vec<Effect>) {
        let Some(id) = self.starting.pop_front() else { return };
        match self.figures.iter_mut().find(|figure| figure.id == id) {
            Some(figure) => {
                figure.key = Some(key);
                out.extend([Effect::Give { to: key, path: figure.call.src.clone() }, Effect::Say { to: key, text: figure.call.view.to_string() }]);
            }
            None => out.push(Effect::CloseSession(key)),
        }
    }

    fn ai_marks(&self, marks: &mut Vec<Mark>) {
        let style = |from: usize, to: usize, style: Style| Mark { from, to, look: Look::Style(style) };
        let added = |at: usize, text: &str, tone| Mark {
            from: at,
            to: at,
            look: Look::Show { text: text.into(), style: Style { tone: Some(tone), ..Style::default() } },
        };
        let (active_suggestion, active_note) = (self.active_suggestion(), self.active_note());
        for (ix, note) in self.notes.iter().enumerate() {
            marks.push(style(note.from, note.to, Style { fill: Some(Tone::Accent), ..Style::default() }));
            if Some(ix) == active_note
                && active_suggestion.is_none()
                && let Some(suggestion) = &note.suggestion
            {
                marks.extend(diff(note.from, &self.text[note.from..note.to], suggestion, false));
            }
        }
        for (ix, s) in self.suggestions.iter().enumerate() {
            if Some(ix) == active_suggestion {
                marks.extend(diff(s.from, &self.text[s.from..s.to], &s.replacement, false));
            } else {
                let (tone, wavy) = if s.grammar { (Tone::Danger, false) } else { (Tone::Warning, true) };
                marks.push(style(s.from, s.to, Style { underline: Some(tone), wavy, ..Style::default() }));
            }
        }
        if let Some(editing) = &self.editing
            && editing.phase != Phase::Prompt
        {
            marks.extend(diff(editing.from, &editing.original, &editing.proposal, editing.phase == Phase::Writing));
        }
        if let Some(ghost) = &self.ghost {
            let shown = if ghost.text.is_empty() { "…" } else { ghost.text.as_str() };
            marks.push(added(ghost.at, shown, Tone::Dim));
        }
    }

    /// What the AI's doing, or what's under the cursor and what the keys do with it.
    fn card(&self) -> Option<(String, Tone)> {
        if let Some(editing) = &self.editing {
            return Some(match editing.phase {
                Phase::Prompt if editing.original.is_empty() => ("⌘K writes at the cursor: say what, ↵ · Esc closes".into(), Tone::Muted),
                Phase::Prompt => ("⌘K changes the selection: say how, ↵ · Esc closes".into(), Tone::Muted),
                Phase::Writing => ("Writing…".into(), Tone::Accent),
                Phase::Review => ("Tab keeps it · Esc throws it away · or say what else".into(), Tone::Muted),
            });
        }
        if let Some(ix) = self.active_suggestion() {
            let s = &self.suggestions[ix];
            let kind = if s.grammar { "Grammar fix" } else { "Style" };
            return Some((format!("{kind}: {} · Tab applies · Esc dismisses", s.reason), if s.grammar { Tone::Danger } else { Tone::Warning }));
        }
        if let Some(ix) = self.active_note() {
            let note = &self.notes[ix];
            let keys = if note.suggestion.is_some() { "Tab applies · Esc dismisses" } else { "Esc dismisses" };
            return Some((format!("{} · {keys}", note.comment), Tone::Accent));
        }
        if let Some(ghost) = self.ghost.as_ref().filter(|ghost| !ghost.text.is_empty()) {
            let more = if ghost.loading { " (writing)" } else { "" };
            return Some((format!("Tab takes it{more} · ⌘→ a word · Esc dismisses"), Tone::Dim));
        }
        let at = self.selected.0;
        if let Some(problem) = self.problems.iter().find(|p| p.from <= at && at <= p.to.max(p.from + 1)) {
            return Some((problem.message.clone(), if problem.error { Tone::Danger } else { Tone::Warning }));
        }
        self.said.clone().map(|said| (said, Tone::Muted))
    }

    /// The editor's keys: a Mac's (⌥ by words, ⌘ to the ends of lines and of the text, ⇧
    /// selecting), a few of Emacs's and Vim's, and its own, told to it. Tab and Esc are its own
    /// only while they've something to do.
    fn keys(&self) -> Vec<(String, Act)> {
        let something = self.active_suggestion().is_some() || self.active_note().is_some() || self.ghost.is_some();
        let ghost = self.ghost.as_ref().is_some_and(|ghost| !ghost.text.is_empty());
        let keys = vec![
            ("cmd-k", Act::Tell),
            ("cmd-enter", Act::Tell),
            ("cmd-r", Act::Tell),
            ("cmd-'", Act::Tell),
            ("cmd-shift-'", Act::Tell),
            ("cmd-s", Act::Tell),
            ("tab", if something { Act::Tell } else { Act::Indent }),
            ("escape", if something { Act::Tell } else { Act::Deselect }),
            ("cmd-right", if ghost { Act::Tell } else { Act::LineEnd }),
            ("backspace", Act::Backspace),
            ("delete", Act::Delete),
            ("alt-backspace", Act::DeleteWord),
            ("cmd-backspace", Act::DeleteToLineStart),
            ("left", Act::Left),
            ("right", Act::Right),
            ("up", Act::Up),
            ("down", Act::Down),
            ("ctrl-k", Act::Up),
            ("ctrl-j", Act::Down),
            ("ctrl-u", Act::PageUp),
            ("ctrl-d", Act::PageDown),
            ("alt-left", Act::WordLeft),
            ("alt-right", Act::WordRight),
            ("cmd-left", Act::LineStart),
            ("home", Act::LineStart),
            ("ctrl-a", Act::LineStart),
            ("end", Act::LineEnd),
            ("ctrl-e", Act::LineEnd),
            ("cmd-up", Act::TextStart),
            ("cmd-down", Act::TextEnd),
            ("pageup", Act::PageUp),
            ("pagedown", Act::PageDown),
            ("shift-left", Act::SelectLeft),
            ("shift-right", Act::SelectRight),
            ("shift-up", Act::SelectUp),
            ("shift-down", Act::SelectDown),
            ("alt-shift-left", Act::SelectWordLeft),
            ("alt-shift-right", Act::SelectWordRight),
            ("cmd-shift-left", Act::SelectLineStart),
            ("shift-home", Act::SelectLineStart),
            ("cmd-shift-right", Act::SelectLineEnd),
            ("shift-end", Act::SelectLineEnd),
            ("cmd-shift-up", Act::SelectTextStart),
            ("cmd-shift-down", Act::SelectTextEnd),
            ("cmd-a", Act::SelectAll),
            ("enter", Act::Newline),
            ("cmd-c", Act::Copy),
            ("cmd-x", Act::Cut),
            ("cmd-v", Act::Paste),
            ("cmd-z", Act::Undo),
            ("cmd-shift-z", Act::Redo),
        ];
        keys.into_iter().map(|(key, act)| (key.to_string(), act)).collect()
    }

    #[cfg(test)]
    fn takes(&self, key: &str) -> bool {
        self.keys().iter().any(|(bound, act)| bound == key && *act == Act::Tell)
    }

    fn layout(&mut self) -> Node {
        let small = |text: String, tone| Node::Text(Text { text, tone: Some(tone), small: true, ..Text::default() });
        let page = self.page.clone().unwrap_or_else(|| page::read(""));
        let editor = Node::Editor(tau_protocol::Editor {
            id: TEXT.into(),
            width: Some(page.text_width.round() as u16),
            page: Some(page.width.round() as u16),
            font: Some(page.font.clone()),
            size: Some(page.size.round() as u8),
            leading: Some((page.leading * 100.).round() as u16),
            keys: self.keys(),
            ..tau_protocol::Editor::default()
        });
        let name = self.path.as_deref().map_or("Nothing open", |path| path.rsplit('/').next().unwrap_or(path)).to_string();
        let mut bar = vec![small(name, Tone::Muted)];
        match &self.failed {
            Some(failed) => bar.push(small(failed.clone(), Tone::Danger)),
            None if self.edited() => bar.push(small("Saving…".into(), Tone::Dim)),
            None => {}
        }
        let card = self.card().map(|(text, tone)| Node::Text(Text { text, tone: Some(tone), small: true, grow: true, ..Text::default() }));
        bar.push(card.unwrap_or(Node::Text(Text { grow: true, ..Text::default() })));
        let words = look::words(self.tree());
        bar.push(small(format!("{words} {}", if words == 1 { "word" } else { "words" }), Tone::Dim));
        let errors = self.problems.iter().filter(|problem| problem.error).count();
        if errors > 0 {
            bar.push(small(format!("{errors} {}", if errors == 1 { "error" } else { "errors" }), Tone::Danger));
        }
        bar.extend([Node::Button { label: "×".into(), press: "close".into() }, Node::Beside]);
        let bar = Node::Frame(Frame {
            children: vec![Node::Row { children: bar, gap: 12, center: true }],
            fill: Some(Fill::Surface),
            pad: (16, 4),
            ..Frame::default()
        });
        let writing = Node::Column(vec![editor, bar]);
        match &self.editing {
            Some(editing) => {
                let placeholder = match editing.phase {
                    Phase::Review => "Say what else, or ↵ to keep it…",
                    _ if editing.original.is_empty() => "What to write here…",
                    _ => "How to change it…",
                };
                let spark = Node::Text(Text { text: "✦".into(), tone: Some(Tone::Accent), ..Text::default() });
                let field = Node::Field { id: INSTRUCTION.into(), placeholder: placeholder.into() };
                let prompt = Node::Frame(Frame {
                    children: vec![Node::Row { children: vec![spark, field], gap: 8, center: true }],
                    pad: (12, 8),
                    round: Round::Medium,
                    ..Frame::default()
                });
                Node::Over { under: Box::new(writing), over: Box::new(prompt) }
            }
            None => writing,
        }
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
                    Style { strike: true, tone: Some(Tone::Danger), ..Style::default() }
                } else {
                    Style { tone: Some(Tone::Dim), ..Style::default() }
                };
                marks.push(Mark { from: at, to: at + text.len(), look: Look::Style(style) });
                at += text.len();
            }
            Part::New(text) => {
                let style = Style { tone: Some(Tone::Success), underline: Some(Tone::Success), ..Style::default() };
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

#[cfg(test)]
mod tests {
    use super::*;
    use tau_protocol::{Command, Heard};

    fn given(write: &mut Write, path: &str, text: &str) -> Vec<Effect> {
        let mut out = write.handle(Event::Opened { saved: None }, 0);
        out.extend(write.handle(Event::Given(path.into()), 0));
        out.extend(write.handle(Event::Read { path: path.into(), text: Ok(text.into()) }, 0));
        out
    }

    fn typed(write: &mut Write, from: usize, to: usize, text: &str) -> Vec<Effect> {
        let mut out = write.handle(Event::Edited { field: TEXT.into(), from, to, text: text.into() }, 0);
        let at = from + text.len();
        out.extend(write.handle(Event::Selected { field: TEXT.into(), from: at, to: at }, 0));
        out
    }

    fn hear(write: &mut Write, agent: tau_protocol::AgentId, heard: Heard) -> Vec<Effect> {
        write.handle(Event::Agent(agent, heard), 0)
    }

    fn asked(effects: &[Effect], agent: tau_protocol::AgentId) -> Option<String> {
        effects.iter().find_map(|e| if let Effect::Agent(a, Command::Run(prompt)) = e { (*a == agent).then(|| prompt.clone()) } else { None })
    }

    fn shown(write: &Write) -> Vec<String> {
        write.marked.iter().filter_map(|m| if let Look::Show { text, .. } = &m.look { Some(text.clone()) } else { None }).collect()
    }

    fn key(write: &mut Write, keystroke: &str) -> Vec<Effect> {
        write.handle(Event::Keystroke { field: TEXT.into(), keystroke: keystroke.into() }, 0)
    }

    #[test]
    fn a_figure_from_the_projects_root_waits_for_the_root_to_be_found() {
        let mut write = Write::default();
        let opened = given(&mut write, "/Users/me/blog/posts/a/main.typ", "#widget(\"/shared/x.wgw\")\n");
        assert!(opened.contains(&Effect::List("/Users/me/blog/posts".into())));
        assert!(!opened.iter().any(|e| matches!(e, Effect::Start(_))), "not till the root's known");
        let none = Ok(vec!["main.typ".to_string()]);
        write.handle(Event::Files { path: "/Users/me/blog/posts/a".into(), files: none.clone() }, 0);
        write.handle(Event::Files { path: "/Users/me/blog/posts".into(), files: none }, 0);
        let found = write.handle(Event::Files { path: "/Users/me/blog".into(), files: Ok(vec![".git/".into(), "site.typ".into()]) }, 0);
        assert!(found.contains(&Effect::Start(Target::New("wgw".into()))));
        assert!(write.handle(Event::Started(3), 0).contains(&Effect::Give { to: 3, path: "/Users/me/blog/shared/x.wgw".into() }));
    }

    #[test]
    fn a_figure_is_shown_under_each_widget_call_in_a_session_of_its_own() {
        let mut write = Write::default();
        let text = "Hi\n#widget(path(\"fig/a.wgw\"), view: (10, 20))\nafter\n";
        let opened = given(&mut write, "/d/post.typ", text);
        assert_eq!(opened.iter().filter(|e| **e == Effect::Start(Target::New("wgw".into()))).count(), 1);
        let started = write.handle(Event::Started(7), 0);
        assert!(started.contains(&Effect::Give { to: 7, path: "/d/fig/a.wgw".into() }));
        assert!(started.iter().any(|e| matches!(e, Effect::Say { to: 7, text } if text.contains("[10.0,20.0]"))));
        let below = |write: &Write| {
            write.marked.iter().filter(|m| matches!(&m.look, Look::Below { node, .. } if **node == Node::Session { key: 7, beside: vec![] })).count()
        };
        assert_eq!(below(&write), 1);
        let at = text.find("20").unwrap();
        let retold = typed(&mut write, at, at + 2, "45");
        assert!(retold.iter().any(|e| matches!(e, Effect::Say { to: 7, text } if text.contains("45.0"))), "its view's told again");
        let start = text.find("#widget").unwrap();
        let end = write.text.find("\nafter").unwrap();
        let gone = typed(&mut write, start, end, "");
        assert!(gone.contains(&Effect::CloseSession(7)));
        assert_eq!(below(&write), 0);
    }

    #[test]
    fn what_is_given_is_shown_styled_and_saved_as_it_is_typed() {
        let mut write = Write::default();
        let opened = given(&mut write, "/d/a.typ", "= Hi\n");
        assert!(opened.iter().filter(|e| matches!(e, Effect::Agent(_, Command::Create(_)))).count() == 4, "an agent for each kind of request");
        assert!(opened.contains(&Effect::SetField { id: TEXT.into(), text: "= Hi\n".into() }));
        assert!(opened.iter().any(|e| matches!(e, Effect::Mark { .. })));
        let after = typed(&mut write, 5, 5, "x");
        assert!(after.contains(&Effect::Wake { after: SAVE_AFTER, tag: format!("save:{}", write.version) }));
        assert!(write.handle(Event::Woke("save:1".into()), 0).iter().all(|e| !matches!(e, Effect::Write { .. })), "an older change's wait");
        let saved = write.handle(Event::Woke(format!("save:{}", write.version)), 0);
        assert!(saved.contains(&Effect::Write { path: "/d/a.typ".into(), text: "= Hi\nx".into() }));
        write.handle(Event::Wrote { path: "/d/a.typ".into(), done: Ok(()) }, 0);
        assert!(!write.edited());
    }

    #[test]
    fn what_changes_on_disk_comes_in() {
        let mut write = Write::default();
        given(&mut write, "/d/a.typ", "one\ntwo\n");
        typed(&mut write, 0, 0, "1 ");
        let read = write.handle(Event::Read { path: "/d/a.typ".into(), text: Ok("one\ntwo\nthree\n".into()) }, 0);
        assert!(read.contains(&Effect::Edit { id: TEXT.into(), from: 10, to: 10, text: "three\n".into() }));
        assert_eq!(write.text, "1 one\ntwo\nthree\n");
        assert!(write.edited(), "what was typed is still to be saved");
    }

    #[test]
    fn it_opens_what_it_had_again() {
        let mut write = Write::default();
        given(&mut write, "/d/a.typ", "x");
        let saved = write.save();
        let mut again = Write::default();
        assert!(again.handle(Event::Opened { saved }, 0).contains(&Effect::Read("/d/a.typ".into())));
    }

    #[test]
    fn a_file_that_is_not_there_is_made() {
        let mut write = Write::default();
        write.handle(Event::Given("/d/new.typ".into()), 0);
        let read = write.handle(Event::Read { path: "/d/new.typ".into(), text: Err("No such file or directory (os error 2)".into()) }, 0);
        assert!(read.contains(&Effect::Write { path: "/d/new.typ".into(), text: String::new() }));
    }

    #[test]
    fn a_pause_brings_a_continuation_that_tab_takes() {
        let mut write = Write::default();
        given(&mut write, "/d/a.typ", "");
        typed(&mut write, 0, 0, "The cat sa");
        typed(&mut write, 10, 10, "t");
        let asked_for = write.handle(Event::Woke(format!("ghost:{}", write.version)), 0);
        let prompt = asked(&asked_for, ai::COMPLETE).expect("asked");
        assert!(prompt.contains("The cat sat<CURSOR>") && prompt.contains("typed \"sat\""));
        hear(&mut write, ai::COMPLETE, Heard::Text("sat on".into()));
        assert_eq!(shown(&write), [" on"], "the half-typed word isn't written again");
        assert!(write.takes("tab"));
        hear(&mut write, ai::COMPLETE, Heard::Text(" the mat.".into()));
        typed(&mut write, 11, 11, " ");
        assert_eq!(shown(&write), ["on the mat."], "typing what it says uses it up");
        let took = key(&mut write, "cmd-right");
        assert!(took.contains(&Effect::Edit { id: TEXT.into(), from: 12, to: 12, text: "on".into() }));
        hear(&mut write, ai::COMPLETE, Heard::Done { left: vec![] });
        let taken = key(&mut write, "tab");
        assert!(taken.contains(&Effect::Edit { id: TEXT.into(), from: 14, to: 14, text: " the mat.".into() }));
        assert!(taken.contains(&Effect::Select { id: TEXT.into(), from: 23, to: 23 }));
        assert_eq!(write.text, "The cat sat on the mat.");
        assert!(write.ghost.is_none() && !write.takes("tab"), "Tab's the editor's again");
    }

    #[test]
    fn command_k_rewrites_the_selection_as_a_diff() {
        let mut write = Write::default();
        given(&mut write, "/d/a.typ", "It was very good indeed.");
        write.handle(Event::Selected { field: TEXT.into(), from: 7, to: 16 }, 0);
        let opened = key(&mut write, "cmd-k");
        assert!(matches!(opened[0], Effect::Layout(Node::Over { .. })) && opened.contains(&Effect::FocusField(INSTRUCTION.into())));
        let asked_for = write.handle(Event::Entered { field: INSTRUCTION.into(), text: "stronger".into(), when: tau_protocol::When::Next }, 0);
        assert!(asked(&asked_for, ai::EDIT).unwrap().contains("<SELECTION>very good</SELECTION>"));
        hear(&mut write, ai::EDIT, Heard::Text("excellent".into()));
        hear(&mut write, ai::EDIT, Heard::Done { left: vec![] });
        assert_eq!(shown(&write), ["excellent"]);
        assert!(write.marked.iter().any(|m| matches!(&m.look, Look::Style(Style { strike: true, .. })) && (m.from, m.to) == (7, 16)));
        let kept = write.handle(Event::Key { field: Some(INSTRUCTION.into()), key: Key::Tab }, 0);
        assert!(kept.contains(&Effect::Edit { id: TEXT.into(), from: 7, to: 16, text: "excellent".into() }));
        assert_eq!(write.text, "It was excellent indeed.");
    }

    #[test]
    fn paragraphs_are_checked_and_suggestions_applied_or_dismissed() {
        let mut write = Write::default();
        given(&mut write, "/d/a.typ", "Their is a cat.\n\nIt are here.");
        let checking = write.handle(Event::Woke(format!("suggest:{}", write.version)), 0);
        assert!(asked(&checking, ai::SUGGEST).unwrap().contains("<paragraphs_to_check>\nTheir is a cat.\n\nIt are here."));
        let found = r#"[{"quote": "Their", "replacement": "There", "reason": "wrong word", "kind": "grammar"}, {"quote": "It are", "replacement": "It is", "reason": "agreement", "kind": "grammar"}]"#;
        hear(&mut write, ai::SUGGEST, Heard::Text(found.into()));
        hear(&mut write, ai::SUGGEST, Heard::Done { left: vec![] });
        assert_eq!(write.suggestions.len(), 2);
        write.handle(Event::Selected { field: TEXT.into(), from: 2, to: 2 }, 0);
        assert_eq!(shown(&write), ["There"], "the change, where the cursor is");
        let applied = key(&mut write, "tab");
        assert!(applied.contains(&Effect::Edit { id: TEXT.into(), from: 0, to: 5, text: "There".into() }));
        write.handle(Event::Selected { field: TEXT.into(), from: 18, to: 18 }, 0);
        key(&mut write, "escape");
        assert!(write.suggestions.is_empty() && write.dismissed.contains("It are"));
    }

    #[test]
    fn a_review_leaves_notes_on_passages() {
        let mut write = Write::default();
        given(&mut write, "/d/a.typ", "This essay is about many things, basically.");
        assert!(asked(&key(&mut write, "cmd-r"), ai::REVIEW).is_some());
        let notes = r#"[{"quote": "basically", "comment": "Filler.", "suggestion": ""}, {"quote": "not there", "comment": "x"}]"#;
        hear(&mut write, ai::REVIEW, Heard::Text(notes.into()));
        hear(&mut write, ai::REVIEW, Heard::Done { left: vec![] });
        assert_eq!(write.notes.len(), 1);
        assert!(key(&mut write, "cmd-'").contains(&Effect::Select { id: TEXT.into(), from: 33, to: 33 }));
        write.handle(Event::Selected { field: TEXT.into(), from: 33, to: 33 }, 0);
        assert!(write.card().unwrap().0.starts_with("Filler."));
    }

    #[test]
    fn changes_in_different_places_are_both_kept() {
        assert_eq!(merged("a b c", "A b c", "a b C").as_deref(), Some("A b C"));
        assert_eq!(merged("a b c", "a b c!", "a b c").as_deref(), Some("a b c!"));
        assert_eq!(merged("a b c", "a X c", "a Y c"), None);
    }
}
