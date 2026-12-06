use tau_protocol::{Act, Effect, Look, Mark, Problem, Style, Tone};

use crate::complete::{self, Completion};

use crate::look;
use crate::page;

pub const SAVE_AFTER: u64 = 500;

#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Slide,
    Card(String),
    Answer,
}

#[derive(Debug, Default)]
pub struct Field {
    pub id: String,
    pub text: String,
    pub selected: (usize, usize),
    pub problems: Vec<Problem>,
    pub marked: Vec<Mark>,
    pub edits: u64,
    pub completion: Option<Completion>,
}

#[derive(Debug)]
pub struct Editing {
    pub folder: String,
    pub concept: String,
    pub part: Part,
    pub fields: Vec<Field>,
    pub version: u64,
    pub saved: u64,
}

impl Editing {
    pub fn new(folder: String, concept: String, part: Part, texts: Vec<(&str, String)>) -> Editing {
        let fields = texts.into_iter().map(|(id, text)| Field { id: id.into(), selected: (text.len(), text.len()), text, ..Field::default() }).collect();
        Editing { folder, concept, part, fields, version: 0, saved: 0 }
    }

    pub fn field(&mut self, id: &str) -> Option<&mut Field> {
        self.fields.iter_mut().find(|field| field.id == id)
    }

    pub fn text(&self, id: &str) -> String {
        self.fields.iter().find(|field| field.id == id).map(|field| field.text.clone()).unwrap_or_default()
    }

    pub fn opened(&mut self, at: Option<&str>, out: &mut Vec<Effect>) {
        for field in &self.fields {
            out.push(Effect::SetField { id: field.id.clone(), text: field.text.clone() });
        }
        for at in 0..self.fields.len() {
            self.check(at, out);
            self.mark(at, out);
        }
        if let Some(field) = self.fields.iter().find(|field| Some(field.id.as_str()) == at).or(self.fields.first()) {
            out.push(Effect::FocusField(field.id.clone()));
        }
    }

    pub fn edited(&mut self, id: &str, from: usize, to: usize, text: &str, out: &mut Vec<Effect>) -> bool {
        let Some(at) = self.fields.iter().position(|field| field.id == id) else { return false };
        let field = &mut self.fields[at];
        if !(from <= to && to <= field.text.len() && field.text.is_char_boundary(from) && field.text.is_char_boundary(to)) {
            return false;
        }
        field.text.replace_range(from..to, text);
        let cursor = from + text.len();
        field.selected = (cursor, cursor);
        field.edits += 1;
        field.completion = match text.is_empty() {
            true => None,
            false => complete::complete(&field.text, &typst_syntax::parse(&field.text), cursor),
        };
        self.version += 1;
        out.push(Effect::Wake { after: SAVE_AFTER, tag: format!("save:{}", self.version) });
        self.check(at, out);
        self.mark(at, out);
        true
    }

    pub fn selected(&mut self, id: &str, from: usize, to: usize, out: &mut Vec<Effect>) {
        let Some(at) = self.fields.iter().position(|field| field.id == id) else { return };
        let field = &mut self.fields[at];
        if field.selected != (from, to) {
            field.completion = None;
        }
        field.selected = (from, to);
        self.mark(at, out);
    }

    pub fn completion(&self, id: &str) -> Option<&Completion> {
        self.fields.iter().find(|field| field.id == id)?.completion.as_ref()
    }

    /// The completion offered in `id`, put in: whether there was one.
    pub fn accept(&mut self, id: &str, out: &mut Vec<Effect>) -> bool {
        let Some(completion) = self.field(id).and_then(|field| field.completion.take()) else { return false };
        let choice = completion.choice().clone();
        out.push(Effect::Edit { id: id.into(), from: completion.from, to: completion.to, text: choice.insert.clone() });
        self.edited(id, completion.from, completion.to, &choice.insert, out);
        let cursor = completion.from + choice.insert.len() - choice.back;
        out.push(Effect::Select { id: id.into(), from: cursor, to: cursor });
        if let Some(at) = self.fields.iter().position(|field| field.id == id) {
            let field = &mut self.fields[at];
            (field.selected, field.completion) = ((cursor, cursor), None);
            self.mark(at, out);
        }
        true
    }

    /// `text` typed at the cursor in `id`, as if by the user.
    pub fn insert(&mut self, id: &str, text: &str, out: &mut Vec<Effect>) {
        let Some((from, to)) = self.field(id).map(|field| (field.selected.0.min(field.selected.1), field.selected.0.max(field.selected.1))) else { return };
        out.push(Effect::Edit { id: id.into(), from, to, text: text.into() });
        self.edited(id, from, to, text, out);
        if let Some(field) = self.field(id) {
            field.completion = None;
        }
        let cursor = from + text.len();
        out.push(Effect::Select { id: id.into(), from: cursor, to: cursor });
    }

    /// Another of the completions offered in `id`, `by` on: whether there were any.
    pub fn cycle(&mut self, id: &str, by: isize, out: &mut Vec<Effect>) -> bool {
        let Some(at) = self.fields.iter().position(|field| field.id == id) else { return false };
        let Some(completion) = &mut self.fields[at].completion else { return false };
        let count = completion.choices.len() as isize;
        completion.chosen = (completion.chosen as isize + by).rem_euclid(count) as usize;
        self.mark(at, out);
        true
    }

    pub fn dismiss(&mut self, id: &str, out: &mut Vec<Effect>) -> bool {
        let Some(at) = self.fields.iter().position(|field| field.id == id) else { return false };
        if self.fields[at].completion.take().is_none() {
            return false;
        }
        self.mark(at, out);
        true
    }

    pub fn checked(&mut self, id: &str, tag: u64, problems: Vec<Problem>, out: &mut Vec<Effect>) {
        let Some(at) = self.fields.iter().position(|field| field.id == id && field.edits == tag) else { return };
        self.fields[at].problems = problems;
        self.mark(at, out);
    }

    pub fn errors(&self) -> usize {
        self.fields.iter().map(|field| field.problems.iter().filter(|problem| problem.error).count()).sum()
    }

    fn check(&self, at: usize, out: &mut Vec<Effect>) {
        let field = &self.fields[at];
        out.push(Effect::Check { id: field.id.clone(), tag: field.edits, source: field.text.clone() });
    }

    fn mark(&mut self, at: usize, out: &mut Vec<Effect>) {
        let field = &mut self.fields[at];
        let (from, to) = field.selected;
        let page = page::read("");
        let mut marks = look::marks(&field.text, &typst_syntax::parse(&field.text), from.min(to)..to.max(from), &page, &field.problems);
        if let Some(completion) = &field.completion {
            let ghost = Style { tone: Some(Tone::Dim), mono: true, ..Style::default() };
            marks.push(Mark { from: completion.to, to: completion.to, look: Look::Show { text: completion.rest().to_string(), style: ghost } });
        }
        if marks != field.marked {
            field.marked = marks.clone();
            out.push(Effect::Mark { id: field.id.clone(), marks });
        }
    }
}

pub fn editor(id: &str) -> tau_protocol::Editor {
    styled(id, keys())
}

pub fn answer_editor(id: &str) -> tau_protocol::Editor {
    let mut keys: Vec<(String, Act)> = keys().into_iter().filter(|(key, _)| key != "shift-tab" && key != "cmd-s").collect();
    keys.extend([("cmd-enter".to_string(), Act::Tell), ("cmd-.".to_string(), Act::Tell)]);
    styled(id, keys)
}

fn styled(id: &str, keys: Vec<(String, Act)>) -> tau_protocol::Editor {
    let page = page::read("");
    tau_protocol::Editor {
        id: id.into(),
        width: Some(page.text_width.round() as u16),
        page: Some(page.width.round() as u16),
        font: Some(page.font.clone()),
        size: Some(page.size.round() as u8),
        leading: Some((page.leading * 100.).round() as u16),
        keys,
        ..tau_protocol::Editor::default()
    }
}

fn keys() -> Vec<(String, Act)> {
    let keys = [
        ("escape", Act::Tell),
        ("cmd-s", Act::Tell),
        ("tab", Act::Tell),
        ("shift-tab", Act::Tell),
        ("ctrl-n", Act::Tell),
        ("ctrl-p", Act::Tell),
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
        ("alt-left", Act::WordLeft),
        ("alt-right", Act::WordRight),
        ("cmd-left", Act::LineStart),
        ("home", Act::LineStart),
        ("ctrl-a", Act::LineStart),
        ("end", Act::LineEnd),
        ("ctrl-e", Act::LineEnd),
        ("cmd-right", Act::LineEnd),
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
