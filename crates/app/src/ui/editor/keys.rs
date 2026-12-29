//! Its keys, and what each does.

use super::*;

/// What a key does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Act {
    Backspace,
    Delete,
    DeleteWord,
    DeleteToLineStart,
    Left,
    Right,
    Up,
    Down,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    TextStart,
    TextEnd,
    PageUp,
    PageDown,
    SelectLeft,
    SelectRight,
    SelectUp,
    SelectDown,
    SelectWordLeft,
    SelectWordRight,
    SelectLineStart,
    SelectLineEnd,
    SelectTextStart,
    SelectTextEnd,
    SelectAll,
    Deselect,
    /// A new line, as indented as the one it's on.
    Newline,
    Indent,
    Dedent,
    Comment,
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
}

/// Its keys, and what each does: no others do anything but type.
pub(super) const KEYS: &[(&str, Act)] = &[
    ("tab", Act::Indent),
    ("shift-tab", Act::Dedent),
    ("cmd-/", Act::Comment),
    ("escape", Act::Deselect),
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
    ("cmd-right", Act::LineEnd),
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

impl Editor {
    pub(super) fn act(&mut self, act: Act, cx: &mut Context<Self>) {
        let at = self.cursor();
        match act {
            Act::Backspace => match editing::backspace(&self.text, &self.selected).filter(|_| self.look.code) {
                Some(change) => self.apply(change, cx),
                None => self.delete_to(self.prev(at), cx),
            },
            Act::Delete => self.delete_to(self.next(at), cx),
            Act::DeleteWord => self.delete_to(crate::ui::word_start(&self.text, at), cx),
            Act::DeleteToLineStart => self.delete_to(self.line_start(at), cx),
            Act::Left => self.go(if self.selected.is_empty() { self.prev(at) } else { self.selected.start }, false, cx),
            Act::Right => self.go(if self.selected.is_empty() { self.next(at) } else { self.selected.end }, false, cx),
            Act::Up => self.go_vertically(-1., false, cx),
            Act::Down => self.go_vertically(1., false, cx),
            Act::PageUp => self.go_vertically(-self.page(), false, cx),
            Act::PageDown => self.go_vertically(self.page(), false, cx),
            Act::WordLeft => self.go(crate::ui::word_start(&self.text, at), false, cx),
            Act::WordRight => self.go(crate::ui::word_end(&self.text, at), false, cx),
            Act::LineStart => self.go(self.line_start(at), false, cx),
            Act::LineEnd => self.go(self.line_end(at), false, cx),
            Act::TextStart => self.go(0, false, cx),
            Act::TextEnd => self.go(self.text.len(), false, cx),
            Act::SelectLeft => self.go(self.prev(at), true, cx),
            Act::SelectRight => self.go(self.next(at), true, cx),
            Act::SelectUp => self.go_vertically(-1., true, cx),
            Act::SelectDown => self.go_vertically(1., true, cx),
            Act::SelectWordLeft => self.go(crate::ui::word_start(&self.text, at), true, cx),
            Act::SelectWordRight => self.go(crate::ui::word_end(&self.text, at), true, cx),
            Act::SelectLineStart => self.go(self.line_start(at), true, cx),
            Act::SelectLineEnd => self.go(self.line_end(at), true, cx),
            Act::SelectTextStart => self.go(0, true, cx),
            Act::SelectTextEnd => self.go(self.text.len(), true, cx),
            Act::SelectAll => {
                (self.selected, self.reversed) = (0..self.text.len(), false);
                self.told(cx);
            }
            Act::Deselect => self.select(at, at, cx),
            Act::Newline if self.look.code => self.apply(editing::newline(&self.text, &self.selected, &self.unit()), cx),
            Act::Newline => {
                let start = self.line_start(at);
                let indent: String = self.text[start..].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
                self.type_in(&format!("\n{indent}"), cx);
            }
            Act::Indent => match editing::indent(&self.text, &self.selected, &self.unit()) {
                Some(change) => self.apply(change, cx),
                None => self.type_in(&self.unit(), cx),
            },
            Act::Dedent => {
                if let Some(change) = editing::dedent(&self.text, &self.selected, &self.unit()) {
                    self.apply(change, cx);
                }
            }
            Act::Comment if self.look.code => {
                let prefix = editing::comment_prefix(self.look.language.as_deref().unwrap_or_default());
                self.apply(editing::comment(&self.text, &self.selected, prefix), cx);
            }
            Act::Comment => {}
            Act::Copy => self.copy(cx),
            Act::Cut => {
                self.copy(cx);
                self.delete_to(at, cx);
            }
            Act::Paste => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    let range = self.selected.clone();
                    self.replace(range, &text, false, cx);
                }
            }
            Act::Undo => self.travel(true, cx),
            Act::Redo => self.travel(false, cx),
        }
    }
}
