//! A text editor: many lines, wrapped at its width, scrolled, with undo, the input method,
//! and the mouse (a double click takes a word, a triple a line, dragging on by as much), and
//! the keys a Mac's text has ([`KEYS`]).
//!
//! What's changed is told as it happens ([`EditorEvent::Edited`]: a range of the text as it
//! was, and what's there now), and where the selection is; what its owner changes isn't told
//! back. Its owner says how the text looks ([`Mark`]s: styled, hidden, or shown as something
//! else). Each line is laid out as it's shown (unchanged
//! ones come from the text system's cache); only those in view are painted.

use std::ops::Range;

use std::rc::Rc;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, Font, FontStyle, FontWeight, GlobalElementId, Hsla, Keystroke, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad,
    Pixels, Point, ScrollHandle, SharedString, StrikethroughStyle, Subscription, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, WrappedLine, div,
    fill, point, prelude::*, px, relative, size,
};
use tau_protocol::{Color, Look, Mark, MarkStyle};

use crate::theme::{Theme, theme};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorEvent {
    /// `from..to` of the text as it was is now `text`.
    Edited {
        from: usize,
        to: usize,
        text: String,
    },
    Selected(Range<usize>),
    /// One of the keys its owner takes.
    Key(String),
    /// ⌘-click went to where something's defined, in another file: line from 0, UTF-16 units along.
    Open {
        path: String,
        line: usize,
        character: usize,
    },
}

/// What a key does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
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
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
}

/// Its keys, and what each does: no others do anything but type.
const KEYS: &[(&str, Act)] = &[
    ("tab", Act::Indent),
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

/// How much of the text is left on either side of the edge as it scrolls to the cursor.
const MARGIN_LINES: f32 = 2.;
/// Undo goes back this many changes at most.
const HISTORY: usize = 500;
/// Around the text, zoomed.
fn pad() -> Point<Pixels> {
    point(crate::zoom::px(20.), crate::zoom::px(16.))
}

/// What a drag takes, as the click that began it did.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Grain {
    Char,
    Word,
    Line,
}

/// The text and selection as they were before a change.
#[derive(Clone)]
struct Step {
    text: String,
    selected: Range<usize>,
}

/// Part of a line: `from..to` of the text, shown at `at..at + len` of the line as it's shown.
#[derive(Clone, Debug, PartialEq)]
struct Piece {
    from: usize,
    to: usize,
    at: usize,
    len: usize,
    kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Text,
    Hidden,
    Shown,
}

/// Typeset, in place of part of a line: drawn over the room kept for it at `at` of the line as
/// it's shown.
#[derive(Clone)]
struct Picture {
    at: usize,
    room: Pixels,
    page: crate::typeset::Page,
    centred: bool,
}

impl Picture {
    /// Drawn `by` times as large: to fit a column narrower than it.
    fn fitted(&self, by: f32) -> Picture {
        let mut page = self.page.clone();
        (page.width, page.height, page.baseline) = (page.width * by, page.height * by, page.baseline.map(|baseline| baseline * by));
        page.images = std::sync::Arc::new(page.images.iter().map(|(image, tall)| (image.clone(), tall * by)).collect());
        Picture { room: self.room * by, page, ..self.clone() }
    }
}

/// A line as it's to be shown: where it is in the text, what's shown, and how.
struct Plan {
    start: usize,
    end: usize,
    shown: SharedString,
    runs: Vec<TextRun>,
    size: Pixels,
    line_height: Pixels,
    plain: Pixels,
    pieces: Vec<Piece>,
    pictures: Vec<Picture>,
}

/// A line as it was laid out: its plan, its top, and its shape.
struct Shaped {
    start: usize,
    end: usize,
    top: Pixels,
    size: Pixels,
    line_height: Pixels,
    line: WrappedLine,
    pieces: Vec<Piece>,
    pictures: Vec<Picture>,
    hang: Pixels,
}

impl Shaped {
    fn height(&self) -> Pixels {
        self.line_height * (self.line.wrap_boundaries().len() + 1) as f32
    }

    /// Where what's shown at `at` is drawn: rows after the first moved in by `hang`.
    fn place(&self, at: usize) -> Option<Point<Pixels>> {
        let within = self.line.position_for_index(at, self.line_height)?;
        Some(if within.y >= self.line_height { point(within.x + self.hang, within.y) } else { within })
    }

    /// What's shown nearest `at`.
    fn index_for(&self, at: Point<Pixels>) -> usize {
        let at = if at.y >= self.line_height { point((at.x - self.hang).max(px(0.)), at.y) } else { point(at.x.max(px(0.)), at.y) };
        self.line.closest_index_for_position(at, self.line_height).unwrap_or_else(|at| at)
    }

    /// Where the baseline is, down from the top of a row.
    fn baseline(&self) -> Pixels {
        let layout = &self.line.unwrapped_layout;
        (self.line_height - layout.ascent - layout.descent) / 2. + layout.ascent
    }

    fn paint(&self, at: Point<Pixels>, background: bool, window: &mut Window, cx: &mut App) {
        let first = Bounds::new(point(px(-1e5), at.y), size(px(2e5), self.line_height));
        let rest = Bounds::new(point(px(-1e5), at.y + self.line_height), size(px(2e5), px(1e7)));
        let draw = |at: Point<Pixels>, mask: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            window.with_content_mask(Some(gpui::ContentMask { bounds: mask }), |window| {
                if background {
                    self.line.paint_background(at, self.line_height, TextAlign::Left, None, window, cx).ok();
                } else {
                    self.line.paint(at, self.line_height, TextAlign::Left, None, window, cx).ok();
                }
            });
        };
        if self.hang == px(0.) || self.line.wrap_boundaries().is_empty() {
            return draw(at, Bounds::new(point(px(-1e5), px(-1e7)), size(px(2e5), px(2e7))), window, cx);
        }
        draw(at, first, window, cx);
        draw(point(at.x + self.hang, at.y), rest, window, cx);
    }

    /// Where `at` (in the text) is shown, on this line.
    fn shown_at(&self, at: usize) -> usize {
        shown_at(&self.pieces, at)
    }
}

fn shown_at(pieces: &[Piece], at: usize) -> usize {
    for piece in pieces {
        match piece.kind {
            Kind::Text if piece.from <= at && at <= piece.to => return piece.at + (at - piece.from),
            Kind::Hidden | Kind::Shown if piece.from < at && at < piece.to => return piece.at,
            _ => {}
        }
    }
    pieces.last().map_or(0, |piece| piece.at + piece.len)
}

/// Where in the text what's shown at `at` is.
fn source_at(pieces: &[Piece], at: usize) -> usize {
    for piece in pieces {
        if piece.at <= at && at <= piece.at + piece.len {
            match piece.kind {
                Kind::Text => return piece.from + (at - piece.at),
                Kind::Shown if at - piece.at <= piece.len / 2 => return piece.from,
                Kind::Shown => return piece.to,
                Kind::Hidden => {}
            }
        }
    }
    pieces.last().map_or(0, |piece| piece.to)
}

/// As last laid out: its lines, and where the text's top left was in the window.
struct Laid {
    lines: Vec<Shaped>,
    origin: Point<Pixels>,
}

impl Laid {
    fn line_of(&self, at: usize) -> Option<&Shaped> {
        let ix = self.lines.partition_point(|line| line.start <= at).saturating_sub(1);
        self.lines.get(ix)
    }

    /// Where `at` is drawn, in the text's own coordinates, and how tall its line is.
    fn position(&self, at: usize) -> Option<(Point<Pixels>, Pixels)> {
        let line = self.line_of(at)?;
        let within = line.place(line.shown_at(at))?;
        Some((point(within.x, line.top + within.y), line.line_height))
    }

    /// Where the cursor's drawn at `at`, and how tall: as tall as the line's letters, in the
    /// middle of the line, where gpui sets them.
    fn caret(&self, at: usize) -> Option<(Point<Pixels>, Pixels)> {
        let line = self.line_of(at)?;
        let (top, line_height) = self.position(at)?;
        let layout = &line.line.unwrapped_layout;
        let glyphs = layout.ascent + layout.descent;
        let height = if glyphs > px(0.) { glyphs } else { line.size * 1.2 }.min(line_height);
        Some((point(top.x, top.y + (line_height - height) / 2.), height))
    }

    /// The place in the text nearest `at`, in the text's own coordinates.
    fn index_at(&self, at: Point<Pixels>) -> usize {
        let ix = self.lines.partition_point(|line| line.top <= at.y).saturating_sub(1);
        let Some(line) = self.lines.get(ix) else { return 0 };
        let y = (at.y - line.top).clamp(px(0.), line.height() - px(1.));
        let within = line.index_for(point(at.x, y));
        source_at(&line.pieces, within.min(line.line.len())).clamp(line.start, line.end)
    }

    fn bottom(&self) -> Pixels {
        self.lines.last().map_or(px(0.), |line| line.top + line.height())
    }
}

pub struct Editor {
    focus: FocusHandle,
    text: String,
    selected: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    /// Where up and down go from: the x the cursor had when they began.
    goal: Option<Pixels>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The last change was typing, at the cursor: more of it is the same step.
    typing: bool,
    dragging: Option<(Grain, Range<usize>)>,
    laid: Option<Laid>,
    scroll: ScrollHandle,
    /// The cursor's to be scrolled into view.
    reveal: bool,
    look: tau_protocol::Editor,
    /// How wide the text could be, as last laid out: what a page is fitted to.
    room: Pixels,
    keys: Vec<(Keystroke, Act)>,
    marks: Vec<Mark>,
    highlighter: crate::syntax::Highlighter,
    told: Range<usize>,
    served: Option<std::path::PathBuf>,
    sent: u64,
    sending: Option<gpui::Task<()>>,
    problems: Vec<super::code::Problem>,
    _intercepting: Subscription,
}

impl EventEmitter<EditorEvent> for Editor {}

impl Drop for Editor {
    fn drop(&mut self) {
        if let Some(path) = &self.served {
            tau_services::lsp::release(path);
        }
    }
}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Editor {
    pub fn new(look: tau_protocol::Editor, cx: &mut Context<Self>) -> Self {
        let this = cx.entity().downgrade();
        let intercepting = cx.intercept_keystrokes(move |event, window, cx| {
            let Some(this) = this.upgrade() else { return };
            this.update(cx, |editor, cx| {
                if !editor.focus.is_focused(window) {
                    return;
                }
                let pressed = &event.keystroke;
                if crate::screen::taken(pressed).is_some() {
                    return;
                }
                let os = cx.platform_info().os;
                let owners = editor.look.keys.iter().find(|keys| Keystroke::parse_with_os(keys, os).is_ok_and(|key| key.modifiers == pressed.modifiers && key.key.eq_ignore_ascii_case(&pressed.key)));
                if let Some(keys) = owners.cloned() {
                    cx.emit(EditorEvent::Key(keys));
                    cx.stop_propagation();
                    return;
                }
                let taken = editor.keys.iter().find(|(key, _)| key.modifiers == pressed.modifiers && key.key.eq_ignore_ascii_case(&pressed.key));
                if let Some(&(_, act)) = taken {
                    editor.act(act, cx);
                    cx.stop_propagation();
                }
            });
        });
        let mut editor = Self {
            focus: cx.focus_handle(),
            text: String::new(),
            selected: 0..0,
            reversed: false,
            marked: None,
            goal: None,
            undo: vec![],
            redo: vec![],
            typing: false,
            dragging: None,
            laid: None,
            scroll: ScrollHandle::new(),
            reveal: false,
            look: tau_protocol::Editor::default(),
            room: px(0.),
            keys: KEYS.iter().filter_map(|(name, act)| Some((Keystroke::parse(name).ok()?, *act))).collect(),
            marks: vec![],
            highlighter: crate::syntax::Highlighter::default(),
            told: 0..0,
            served: None,
            sent: 0,
            sending: None,
            problems: vec![],
            _intercepting: intercepting,
        };
        editor.set_look(look, cx);
        editor
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn set_look(&mut self, look: tau_protocol::Editor, cx: &mut Context<Self>) {
        if self.look != look {
            self.served = super::code::served(look.language.as_deref(), look.code);
            self.look = look;
            cx.notify();
        }
    }

    pub fn set_marks(&mut self, marks: Vec<Mark>, cx: &mut Context<Self>) {
        self.marks = marks;
        cx.notify();
    }

    /// The marks, kept where they were as `from..to` became `len` long.
    fn shift_marks(&mut self, from: usize, to: usize, len: usize) {
        let shift = |at: usize| {
            if at <= from {
                at
            } else if at >= to {
                at + len - (to - from)
            } else {
                from + len
            }
        };
        for mark in &mut self.marks {
            (mark.from, mark.to) = (shift(mark.from), shift(mark.to));
        }
    }

    /// All of it anew, the cursor at the start, nothing to undo.
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.text = text.into();
        (self.selected, self.reversed, self.marked, self.goal) = (0..0, false, None, None);
        (self.undo, self.redo, self.typing) = (vec![], vec![], false);
        cx.notify();
    }

    /// `from..to` replaced with `text`, by its owner: it can be undone, and isn't told back.
    pub fn edit(&mut self, from: usize, to: usize, text: &str, cx: &mut Context<Self>) {
        let (from, to) = (self.boundary(from.min(self.text.len())), self.boundary(to.min(self.text.len())));
        self.remember(false);
        let (from, to) = (from.min(to), to.max(from));
        self.text.replace_range(from..to, text);
        self.shift_marks(from, to, text.len());
        let shift = |at: usize| {
            if at <= from {
                at
            } else if at >= to {
                at + text.len() - (to - from)
            } else {
                from + text.len()
            }
        };
        self.selected = shift(self.selected.start)..shift(self.selected.end);
        cx.notify();
    }

    pub fn select(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let (from, to) = (self.boundary(from.min(self.text.len())), self.boundary(to.min(self.text.len())));
        (self.selected, self.reversed) = (from.min(to)..to.max(from), to < from);
        (self.goal, self.typing, self.reveal) = (None, false, true);
        self.told(cx);
    }

    fn act(&mut self, act: Act, cx: &mut Context<Self>) {
        let at = self.cursor();
        match act {
            Act::Backspace => self.delete_to(self.prev(at), cx),
            Act::Delete => self.delete_to(self.next(at), cx),
            Act::DeleteWord => self.delete_to(super::word_start(&self.text, at), cx),
            Act::DeleteToLineStart => self.delete_to(self.line_start(at), cx),
            Act::Left => self.go(if self.selected.is_empty() { self.prev(at) } else { self.selected.start }, false, cx),
            Act::Right => self.go(if self.selected.is_empty() { self.next(at) } else { self.selected.end }, false, cx),
            Act::Up => self.go_vertically(-1., false, cx),
            Act::Down => self.go_vertically(1., false, cx),
            Act::PageUp => self.go_vertically(-self.page(), false, cx),
            Act::PageDown => self.go_vertically(self.page(), false, cx),
            Act::WordLeft => self.go(super::word_start(&self.text, at), false, cx),
            Act::WordRight => self.go(super::word_end(&self.text, at), false, cx),
            Act::LineStart => self.go(self.line_start(at), false, cx),
            Act::LineEnd => self.go(self.line_end(at), false, cx),
            Act::TextStart => self.go(0, false, cx),
            Act::TextEnd => self.go(self.text.len(), false, cx),
            Act::SelectLeft => self.go(self.prev(at), true, cx),
            Act::SelectRight => self.go(self.next(at), true, cx),
            Act::SelectUp => self.go_vertically(-1., true, cx),
            Act::SelectDown => self.go_vertically(1., true, cx),
            Act::SelectWordLeft => self.go(super::word_start(&self.text, at), true, cx),
            Act::SelectWordRight => self.go(super::word_end(&self.text, at), true, cx),
            Act::SelectLineStart => self.go(self.line_start(at), true, cx),
            Act::SelectLineEnd => self.go(self.line_end(at), true, cx),
            Act::SelectTextStart => self.go(0, true, cx),
            Act::SelectTextEnd => self.go(self.text.len(), true, cx),
            Act::SelectAll => {
                (self.selected, self.reversed) = (0..self.text.len(), false);
                self.told(cx);
            }
            Act::Deselect => self.select(at, at, cx),
            Act::Newline => {
                let start = self.line_start(at);
                let indent: String = self.text[start..].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
                self.type_in(&format!("\n{indent}"), cx);
            }
            Act::Indent => self.type_in("  ", cx),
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

    fn boundary(&self, mut at: usize) -> usize {
        while !self.text.is_char_boundary(at) {
            at -= 1;
        }
        at
    }

    fn cursor(&self) -> usize {
        if self.reversed { self.selected.start } else { self.selected.end }
    }

    fn told(&mut self, cx: &mut Context<Self>) {
        if self.selected != self.told {
            self.told = self.selected.clone();
            cx.emit(EditorEvent::Selected(self.selected.clone()));
        }
        cx.notify();
    }

    fn move_to(&mut self, at: usize, cx: &mut Context<Self>) {
        (self.selected, self.reversed, self.typing, self.reveal) = (at..at, false, false, true);
        self.told(cx);
    }

    fn select_to(&mut self, at: usize, cx: &mut Context<Self>) {
        if self.reversed {
            self.selected.start = at;
        } else {
            self.selected.end = at;
        }
        if self.selected.end < self.selected.start {
            self.reversed = !self.reversed;
            self.selected = self.selected.end..self.selected.start;
        }
        (self.typing, self.reveal) = (false, true);
        self.told(cx);
    }

    fn remember(&mut self, typing: bool) {
        if !(typing && self.typing) {
            self.undo.push(Step { text: self.text.clone(), selected: self.selected.clone() });
            if self.undo.len() > HISTORY {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.typing = typing;
    }

    /// `range` replaced with `text`, as the user did it: told.
    fn replace(&mut self, range: Range<usize>, text: &str, typing: bool, cx: &mut Context<Self>) {
        self.remember(typing);
        self.text.replace_range(range.clone(), text);
        self.shift_marks(range.start, range.end, text.len());
        let at = range.start + text.len();
        (self.selected, self.reversed, self.marked, self.goal, self.reveal) = (at..at, false, None, None, true);
        cx.emit(EditorEvent::Edited { from: range.start, to: range.end, text: text.to_string() });
        crate::hover::clear();
        self.told(cx);
    }

    /// `text` typed at `at`, as the user would.
    #[cfg(test)]
    pub fn typed_at(&mut self, at: usize, text: &str, cx: &mut Context<Self>) {
        self.move_to(at, cx);
        self.type_in(text, cx);
    }

    /// `text`, typed where the cursor is.
    pub fn typed(&mut self, text: &str, cx: &mut Context<Self>) {
        self.type_in(text, cx);
    }

    fn type_in(&mut self, text: &str, cx: &mut Context<Self>) {
        let range = self.selected.clone();
        let typing = range.is_empty() && !text.contains('\n') && text.chars().count() == 1;
        self.replace(range, text, typing, cx);
    }

    /// Back to the text as it was (`undo`), or forward again: told as one change.
    fn travel(&mut self, back: bool, cx: &mut Context<Self>) {
        let Some(step) = (if back { self.undo.pop() } else { self.redo.pop() }) else { return };
        let here = Step { text: std::mem::replace(&mut self.text, step.text), selected: self.selected.clone() };
        if back {
            self.redo.push(here.clone())
        } else {
            self.undo.push(here.clone())
        }
        let (from, to, text) = difference(&here.text, &self.text);
        let text = text.to_string();
        self.shift_marks(from, to, text.len());
        (self.selected, self.reversed, self.typing, self.goal, self.reveal) = (step.selected, false, false, None, true);
        cx.emit(EditorEvent::Edited { from, to, text });
        self.told(cx);
    }

    fn delete_to(&mut self, to: usize, cx: &mut Context<Self>) {
        let at = self.cursor();
        let range = if self.selected.is_empty() { at.min(to)..at.max(to) } else { self.selected.clone() };
        if !range.is_empty() {
            self.replace(range, "", false, cx);
        }
    }

    fn prev(&self, at: usize) -> usize {
        self.text[..at].char_indices().next_back().map_or(0, |(i, _)| i)
    }

    fn next(&self, at: usize) -> usize {
        self.text[at..].chars().next().map_or(at, |c| at + c.len_utf8())
    }

    fn line_start(&self, at: usize) -> usize {
        self.text[..at].rfind('\n').map_or(0, |i| i + 1)
    }

    fn line_end(&self, at: usize) -> usize {
        self.text[at..].find('\n').map_or(self.text.len(), |i| at + i)
    }

    fn index_at(&self, at: Point<Pixels>) -> usize {
        self.laid.as_ref().map_or(0, |laid| laid.index_at(at).min(self.text.len()))
    }

    /// `rows` lines up (negative) or down from the cursor, at the x up and down began from.
    fn vertical(&mut self, rows: f32) -> usize {
        let at = self.cursor();
        let Some(laid) = &self.laid else { return at };
        let Some((here, height)) = laid.position(at) else { return at };
        let goal = *self.goal.get_or_insert(here.x);
        let y = if rows < 0. { here.y + height * (rows + 1.) - height / 2. } else { here.y + height * rows + height / 2. };
        if y < px(0.) {
            return 0;
        }
        if y >= laid.bottom() {
            return self.text.len();
        }
        self.index_at(point(goal, y))
    }

    fn page(&self) -> f32 {
        (self.scroll.bounds().size.height / self.line_height()).floor().max(1.) - 1.
    }

    /// How much it's scaled: zoomed, as everything is, and its page (if it has one) fitted to
    /// what it's given first, so the column grows with the text and its lines break where the
    /// page's do (until it's as wide as it can be).
    fn scale(&self) -> f32 {
        let fitted = match self.look.page {
            Some(page) if self.room > px(0.) => {
                let most = self.look.size.map_or(1., |size| (f32::from(tau_protocol::size::BODY) / f32::from(size)).max(1.));
                (self.room / px(f32::from(page))).clamp(0.6, most)
            }
            _ => 1.,
        };
        fitted * crate::zoom::get()
    }

    fn size(&self) -> Pixels {
        px(self.look.size.map_or(f32::from(tau_protocol::size::BODY), f32::from)) * self.scale()
    }

    fn line_height(&self) -> Pixels {
        self.size() * self.look.leading.map_or(1.6, |leading| f32::from(leading) / 100.)
    }

    fn go(&mut self, to: usize, select: bool, cx: &mut Context<Self>) {
        self.goal = None;
        if select { self.select_to(to, cx) } else { self.move_to(to, cx) }
    }

    fn go_vertically(&mut self, rows: f32, select: bool, cx: &mut Context<Self>) {
        let to = self.vertical(rows);
        let goal = self.goal;
        if select {
            self.select_to(to, cx)
        } else {
            self.move_to(to, cx)
        }
        self.goal = goal;
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.text[self.selected.clone()].to_string()));
        }
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let Some(origin) = self.laid.as_ref().map(|laid| laid.origin) else { return };
        let at = self.index_at(event.position - origin);
        self.goal = None;
        if event.modifiers.platform && self.served.is_some() {
            return self.definition(at, cx);
        }
        if event.modifiers.shift {
            self.dragging = Some((Grain::Char, at..at));
            return self.select_to(at, cx);
        }
        let grain = match event.click_count {
            1 => Grain::Char,
            2 => Grain::Word,
            _ => Grain::Line,
        };
        let picked = self.grain(grain, at);
        self.dragging = Some((grain, picked.clone()));
        (self.selected, self.reversed, self.typing) = (picked, false, false);
        self.told(cx);
    }

    /// What a click at `at` takes.
    fn grain(&self, grain: Grain, at: usize) -> Range<usize> {
        match grain {
            Grain::Char => at..at,
            Grain::Word => super::word_at(&self.text, at),
            Grain::Line => self.line_start(at)..self.next(self.line_end(at)),
        }
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.dragging.is_none() {
            return self.hover(event.position, window, cx);
        }
        let (Some((grain, first)), Some(origin)) = (self.dragging.clone(), self.laid.as_ref().map(|laid| laid.origin)) else { return };
        let here = self.grain(grain, self.index_at(event.position - origin));
        self.reversed = here.start < first.start;
        self.selected = first.start.min(here.start)..first.end.max(here.end);
        self.reveal = true;
        self.told(cx);
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.dragging = None;
    }

    fn hover_id(&self, cx: &Context<Self>) -> u64 {
        u64::MAX / 4 + cx.entity_id().as_u64()
    }

    /// What the word under the mouse is, as its server says.
    fn hover(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.hover_id(cx);
        let found = (|| {
            let path = self.served.as_ref()?;
            let laid = self.laid.as_ref()?;
            let at = laid.index_at(position - laid.origin);
            let word = super::word_at(&self.text, at);
            let ident = |c: char| c.is_alphanumeric() || c == '_';
            (!word.is_empty() && self.text[word.clone()].chars().all(ident)).then_some(())?;
            let (start, height) = laid.position(word.start)?;
            let (end, _) = laid.position(word.end)?;
            let right = if end.y == start.y { end.x } else { start.x + height };
            let hovered = Bounds::from_corners(laid.origin + start, laid.origin + point(right, start.y + height));
            hovered.contains(&position).then_some(())?;
            let (line, column, _) = super::code::place(&self.text, word.start);
            let target = crate::hover::Target { path: path.to_string_lossy().into_owned(), line: line + 1, column, word: self.text[word].to_string(), lang: None };
            Some((target, hovered))
        })();
        crate::hover::over(id, found, window, cx);
    }

    /// Where what's at `at` is defined: gone to here, or told, to open, if it's in another file.
    fn definition(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(path) = self.served.clone() else { return };
        let (line, _, character) = super::code::place(&self.text, at);
        let (send, answer) = futures::channel::oneshot::channel();
        std::thread::spawn(move || {
            let _ = send.send(tau_services::lsp::definition(&path, line, character));
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some((file, line, character)))) = answer.await else { return };
            this.update(cx, |editor, cx| {
                if editor.served.as_ref() == Some(&file) {
                    let at = super::code::offset(&editor.text, line, character);
                    editor.select(at, at, cx);
                } else {
                    cx.emit(EditorEvent::Open { path: file.to_string_lossy().into_owned(), line, character });
                }
            })
            .ok();
        })
        .detach();
    }

    /// Its text to its server, once typing pauses; what the server found, as it is now.
    fn keep_server(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.served.clone() else {
            self.problems.clear();
            return;
        };
        let hash = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            (&path, &self.text).hash(&mut hasher);
            hasher.finish()
        };
        if hash != self.sent {
            let first = self.sent == 0;
            self.sent = hash;
            let wait = if first { std::time::Duration::ZERO } else { std::time::Duration::from_millis(250) };
            let path = path.clone();
            self.sending = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                this.update(cx, |editor, _| super::code::send(&path, editor.text.clone())).ok();
            }));
        }
        self.problems = super::code::problems(&path, &self.text);
    }

    /// What's wrong where the cursor is, if the server says something is.
    fn problem_here(&self) -> Option<&super::code::Problem> {
        let at = self.cursor();
        self.problems.iter().filter(|problem| problem.range.start <= at && at <= problem.range.end).min_by_key(|problem| (!problem.error, problem.range.len()))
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

impl EntityInputHandler for Editor {
    fn text_for_range(&mut self, range: Range<usize>, actual: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let range = super::from_utf16(&self.text, range.start)..super::from_utf16(&self.text, range.end);
        actual.replace(super::to_utf16(&self.text, range.start)..super::to_utf16(&self.text, range.end));
        Some(self.text[range].to_string())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let range = super::to_utf16(&self.text, self.selected.start)..super::to_utf16(&self.text, self.selected.end);
        Some(UTF16Selection { range, reversed: self.reversed })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| super::to_utf16(&self.text, range.start)..super::to_utf16(&self.text, range.end))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        let range = range.map(|r| super::from_utf16(&self.text, r.start)..super::from_utf16(&self.text, r.end));
        match range.or(self.marked.clone()) {
            Some(range) => self.replace(range, text, false, cx),
            None => self.type_in(text, cx),
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        new_selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|r| super::from_utf16(&self.text, r.start)..super::from_utf16(&self.text, r.end))
            .or(self.marked.clone())
            .unwrap_or(self.selected.clone());
        self.replace(range.clone(), text, false, cx);
        self.marked = (!text.is_empty()).then(|| range.start..range.start + text.len());
        if let Some(r) = new_selected {
            self.selected = range.start + super::from_utf16(text, r.start)..range.start + super::from_utf16(text, r.end);
        }
    }

    fn bounds_for_range(&mut self, range: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let start = super::from_utf16(&self.text, range.start);
        let laid = self.laid.as_ref()?;
        let (at, height) = laid.position(start)?;
        Some(Bounds::new(laid.origin + at, size(px(2.), height)))
    }

    fn character_index_for_point(&mut self, at: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let origin = self.laid.as_ref()?.origin;
        Some(super::to_utf16(&self.text, self.index_at(at - origin)))
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.keep_server(cx);
        let id = self.hover_id(cx);
        let said = self.problem_here().map(|problem| (problem.error, problem.message.clone()));
        let theme = theme(cx);
        let plain = if self.look.code { theme.mono_font.clone() } else { theme.ui_font.clone() };
        let font = self.look.font.clone().map_or(plain, SharedString::from);
        div()
            .id("editor-frame")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .cursor(CursorStyle::IBeam)
            .font_family(font)
            .text_size(self.size())
            .line_height(self.line_height())
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_hover(move |hovered, window, cx| {
                if !hovered {
                    crate::hover::over(id, None, window, cx);
                }
            })
            .child(div().id("editor").size_full().overflow_y_scroll().track_scroll(&self.scroll).child(EditorElement { editor: cx.entity() }))
            .child(super::scrollbar::scrollbar(&self.scroll, theme.muted_foreground))
            .children(said.map(|(error, message)| {
                let shown: String = message.lines().take(6).collect::<Vec<_>>().join("\n");
                div()
                    .absolute()
                    .bottom(px(8.))
                    .right(px(16.))
                    .max_w(relative(0.7))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(if error { theme.danger } else { crate::nodes::color(Color::Warning, theme) })
                    .bg(theme.surface)
                    .shadow_md()
                    .font_family(theme.ui_font.clone())
                    .text_size(crate::zoom::px(13.))
                    .line_height(crate::zoom::px(18.))
                    .text_color(theme.foreground)
                    .child(shown)
            }))
    }
}

struct EditorElement {
    editor: Entity<Editor>,
}

struct Prepainted {
    lines: Vec<Shaped>,
    origin: Point<Pixels>,
    cursor: Option<PaintQuad>,
    selection: Vec<PaintQuad>,
    numbers: Vec<(Point<Pixels>, gpui::ShapedLine, Pixels)>,
    current: Option<PaintQuad>,
}

fn gutter(editor: &Editor, window: &Window) -> Pixels {
    if !editor.look.code {
        return px(0.);
    }
    let digits = (editor.text.matches('\n').count() + 1).to_string().len().max(2);
    let font = window.text_style().font();
    let advance = window.text_system().advance(window.text_system().resolve_font(&font), editor.size(), '0').map_or(editor.size() * 0.6, |advance| advance.width);
    advance * (digits + 2) as f32
}

/// What a line's text is shown in: the editor's own, as styled.
struct Base {
    font: Font,
    mono: SharedString,
    color: Hsla,
    size: Pixels,
    line_height: Pixels,
    scale: f32,
    /// How wide a no-break space is: what room for a picture is kept with.
    space: Pixels,
    /// Pixels to a pixel, on the screen.
    dpi: f32,
}

impl Base {
    fn run(&self, len: usize, style: &MarkStyle, theme: &Theme) -> TextRun {
        let tone = |color| crate::nodes::color(color, theme);
        let font = Font {
            family: if style.mono { self.mono.clone() } else { self.font.family.clone() },
            weight: if style.bold { FontWeight::BOLD } else { self.font.weight },
            style: if style.italic { FontStyle::Italic } else { self.font.style },
            ..self.font.clone()
        };
        let color = style.color.map_or(self.color, tone);
        TextRun {
            len,
            font,
            color,
            background_color: style.fill.map(|fill| tone(fill).opacity(0.3)),
            underline: style.underline.map(|under| UnderlineStyle { color: Some(tone(under)), thickness: px(1.5), wavy: style.wavy }),
            strikethrough: style.strike.then(|| StrikethroughStyle { thickness: px(1.5), color: Some(color) }),
        }
    }
}

/// `over` on top of `under`: what it says, where it says anything.
fn layered(under: &MarkStyle, over: &MarkStyle) -> MarkStyle {
    MarkStyle {
        bold: under.bold || over.bold,
        italic: under.italic || over.italic,
        size: under.size.max(over.size),
        color: over.color.or(under.color),
        mono: under.mono || over.mono,
        underline: over.underline.or(under.underline),
        wavy: under.wavy || over.wavy,
        fill: over.fill.or(under.fill),
        strike: under.strike || over.strike,
    }
}

/// Each line of `text`, as `marks` say it's shown: a line break that a mark shows as something
/// else doesn't end its line, so the lines it joins wrap as one.
fn plan(text: &str, marks: &[Mark], marked: Option<&Range<usize>>, base: &Base, theme: &Theme) -> Vec<Plan> {
    let ok = |at: usize| at <= text.len() && text.is_char_boundary(at);
    let mut joins: Vec<Range<usize>> =
        marks.iter().filter(|mark| matches!(mark.look, Look::Show { .. }) && mark.from < mark.to && ok(mark.from) && ok(mark.to)).map(|mark| mark.from..mark.to).collect();
    joins.sort_by_key(|range| range.start);
    let joined = |at: usize| {
        let ix = joins.partition_point(|range| range.start <= at);
        ix > 0 && at < joins[ix - 1].end
    };
    let mut starts = vec![0];
    starts.extend(text.match_indices('\n').filter(|(i, _)| !joined(*i)).map(|(i, _)| i + 1));
    let composing = marked.map(|range| Mark {
        from: range.start,
        to: range.end,
        look: Look::Style(MarkStyle { underline: Some(Color::Foreground), ..MarkStyle::default() }),
    });
    let mut on_line: Vec<Vec<&Mark>> = vec![vec![]; starts.len()];
    for mark in marks.iter().chain(composing.as_ref()).filter(|mark| mark.from <= mark.to && ok(mark.from) && ok(mark.to)) {
        let first = starts.partition_point(|&start| start <= mark.from).saturating_sub(1);
        let last = starts.partition_point(|&start| start < mark.to.max(mark.from + 1)).saturating_sub(1).max(first);
        for line in &mut on_line[first..=last] {
            line.push(mark);
        }
    }
    starts
        .iter()
        .enumerate()
        .map(|(ix, &start)| {
            let end = starts.get(ix + 1).map_or(text.len(), |next| next - 1);
            plan_line(text, start, end, &on_line[ix], base, theme)
        })
        .collect()
}

fn plan_line(text: &str, start: usize, end: usize, marks: &[&Mark], base: &Base, theme: &Theme) -> Plan {
    let mut special: Vec<&Mark> = marks.iter().copied().filter(|mark| !matches!(mark.look, Look::Style(_)) && start <= mark.from && mark.to <= end).collect();
    special.sort_by_key(|mark| (mark.from, mark.to));
    let styles: Vec<(usize, usize, &MarkStyle)> = marks
        .iter()
        .filter_map(|mark| match &mark.look {
            Look::Style(style) => Some((mark.from.max(start), mark.to.min(end), style)),
            _ => None,
        })
        .collect();
    let mut size = styles.iter().filter_map(|(.., style)| style.size).max();
    let (mut shown, mut runs, mut pieces, mut pictures, mut at) = (String::new(), vec![], vec![], vec![], start);
    let text_piece = |from: usize, to: usize, shown: &mut String, runs: &mut Vec<TextRun>, pieces: &mut Vec<Piece>| {
        pieces.push(Piece { from, to, at: shown.len(), len: to - from, kind: Kind::Text });
        let mut cuts: Vec<usize> = styles.iter().flat_map(|(a, b, _)| [*a, *b]).filter(|cut| from < *cut && *cut < to).collect();
        cuts.extend([from, to]);
        cuts.sort_unstable();
        cuts.dedup();
        for pair in cuts.windows(2) {
            let style =
                styles.iter().filter(|(a, b, _)| *a <= pair[0] && pair[1] <= *b && a < b).fold(MarkStyle::default(), |under, (.., over)| layered(&under, over));
            runs.push(base.run(pair[1] - pair[0], &style, theme));
        }
        shown.push_str(&text[from..to]);
    };
    for mark in special {
        if mark.from < at {
            continue;
        }
        text_piece(at, mark.from, &mut shown, &mut runs, &mut pieces);
        match &mark.look {
            Look::Show { text: instead, style } => {
                let instead = instead.replace('\n', " ");
                size = size.max(style.size);
                pieces.push(Piece { from: mark.from, to: mark.to, at: shown.len(), len: instead.len(), kind: Kind::Shown });
                runs.push(base.run(instead.len(), style, theme));
                shown.push_str(&instead);
            }
            Look::Typeset { source, root } => match crate::typeset::math(source, root.as_deref(), f32::from(base.size), base.color, base.dpi, theme) {
                Some(page) if base.space > px(0.) => {
                    let room = px(page.width);
                    let spaces = (room / base.space).ceil().max(1.) as usize;
                    let kept = "\u{a0}".repeat(spaces);
                    pieces.push(Piece { from: mark.from, to: mark.to, at: shown.len(), len: kept.len(), kind: Kind::Shown });
                    let display = text[mark.from..].strip_prefix('$').is_some_and(|inner| inner.starts_with(char::is_whitespace))
                        && source.strip_suffix('$').is_some_and(|inner| inner.ends_with(char::is_whitespace));
                    let alone = text[start..mark.from].trim().is_empty() && text[mark.to..end].trim().is_empty();
                    pictures.push(Picture { at: shown.len(), room: base.space * spaces as f32, page, centred: display && alone });
                    runs.push(base.run(kept.len(), &MarkStyle::default(), theme));
                    shown.push_str(&kept);
                }
                _ => text_piece(mark.from, mark.to, &mut shown, &mut runs, &mut pieces),
            },
            Look::Hide => pieces.push(Piece { from: mark.from, to: mark.to, at: shown.len(), len: 0, kind: Kind::Hidden }),
            Look::Style(_) => {}
        }
        at = mark.to;
    }
    text_piece(at, end, &mut shown, &mut runs, &mut pieces);
    let size = size.map_or(base.size, |size| px(f32::from(size)) * base.scale);
    let tallest = pictures.iter().map(|picture| px(picture.page.height)).fold(px(0.), Pixels::max);
    let plain = base.line_height * (size / base.size);
    let line_height = plain.max(tallest);
    Plan { start, end, shown: shown.into(), runs, line_height, plain, size, pieces, pictures }
}

/// Each line, shaped and wrapped at `width`, under the one before: what wraps hangs in, under
/// where its words begin (past its indent and its list marker), and math sits on its baseline.
fn shape(plans: &[Plan], width: Pixels, window: &Window) -> Vec<Shaped> {
    let mut top = px(0.);
    let wrapped = |plan: &Plan, width: Pixels| {
        let shaped = window.text_system().shape_text(plan.shown.clone(), plan.size, &plan.runs, Some(width.max(px(20.))), None);
        shaped.ok().and_then(|mut lines| (!lines.is_empty()).then(|| lines.remove(0))).unwrap_or_default()
    };
    plans
        .iter()
        .map(|plan| {
            let fit = plan.pictures.iter().filter(|picture| picture.room > width).map(|picture| width / picture.room).fold(1f32, f32::min);
            let pictures: Vec<Picture> = match fit < 1. {
                true => plan.pictures.iter().map(|picture| picture.fitted(fit)).collect(),
                false => plan.pictures.clone(),
            };
            let mut line = wrapped(plan, if fit < 1. { px(1e6) } else { width });
            let mut hang = px(0.);
            if !line.wrap_boundaries().is_empty() {
                hang = line.unwrapped_layout.x_for_index(words_begin(&plan.shown)).min(width / 2.);
                if hang > px(0.) {
                    line = wrapped(plan, width - hang);
                }
            }
            let (ascent, descent) = (line.unwrapped_layout.ascent, line.unwrapped_layout.descent);
            let mut line_height = match fit < 1. {
                true => pictures.iter().map(|picture| px(picture.page.height)).fold(plan.plain, Pixels::max),
                false => plan.line_height,
            };
            if pictures.iter().any(|picture| picture.page.baseline.is_some()) {
                let tallest = pictures.iter().filter(|picture| picture.page.baseline.is_none()).map(|picture| px(picture.page.height)).fold(plan.plain, Pixels::max);
                let above = pictures.iter().filter_map(|picture| picture.page.baseline).map(px).fold(px(0.), Pixels::max);
                let below = pictures.iter().filter_map(|picture| Some(px(picture.page.height - picture.page.baseline?))).fold(px(0.), Pixels::max);
                line_height = tallest.max(above * 2. - ascent + descent).max(below * 2. + ascent - descent);
            }
            let laid = Shaped {
                start: plan.start,
                end: plan.end,
                top,
                size: plan.size,
                line_height,
                line,
                pieces: plan.pieces.clone(),
                pictures,
                hang,
            };
            top += laid.height();
            laid
        })
        .collect()
}

/// Where a line's words begin, as shown: past its indent and a list marker.
fn words_begin(shown: &str) -> usize {
    let indent = shown.len() - shown.trim_start().len();
    let rest = &shown[indent..];
    let numbered = rest.find(|c: char| !c.is_ascii_digit()).filter(|&at| at > 0 && rest[at..].starts_with(['.', ')'])).map(|at| at + 1);
    let marker = ["•", "‣", "–", "-", "+", "*"].iter().find(|marker| rest.starts_with(**marker)).map(|marker| marker.len()).or(numbered);
    match marker {
        Some(len) if rest[len..].starts_with(char::is_whitespace) => {
            let after = &rest[len..];
            indent + len + (after.len() - after.trim_start().len())
        }
        _ => indent,
    }
}

/// How wide the text is in `width`, and how far in from its left.
fn column(look: Option<u16>, scale: f32, width: Pixels) -> (Pixels, Pixels) {
    let room = width - pad().x * 2.;
    let column = look.map_or(room, |wanted| (px(f32::from(wanted)) * scale).min(room));
    (column, pad().x + (room - column) / 2.)
}

impl Element for EditorElement {
    type RequestLayoutState = Rc<Vec<Plan>>;
    type PrepaintState = Prepainted;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Rc<Vec<Plan>>) {
        let syntax = self.editor.update(cx, |editor, _| editor.highlighter.marks(&editor.text, editor.look.language.as_deref()));
        let editor = self.editor.read(cx);
        let theme = theme(cx);
        let style = window.text_style();
        let scale = editor.scale();
        let inset = gutter(editor, window);
        let font = style.font();
        let space = window.text_system().advance(window.text_system().resolve_font(&font), editor.size(), '\u{a0}').map_or(px(0.), |advance| advance.width);
        let base = Base {
            font,
            mono: theme.mono_font.clone(),
            color: style.color,
            size: editor.size(),
            line_height: editor.line_height(),
            scale,
            space,
            dpi: window.scale_factor(),
        };
        let problems = editor.problems.iter().map(|problem| Mark {
            from: problem.range.start,
            to: problem.range.end,
            look: Look::Style(MarkStyle { underline: Some(if problem.error { Color::Danger } else { Color::Warning }), wavy: true, ..MarkStyle::default() }),
        });
        let marks: Vec<Mark> = syntax.iter().chain(&editor.marks).cloned().chain(problems).collect();
        let plans = Rc::new(plan(&editor.text, &marks, editor.marked.as_ref(), &base, theme));
        let (measured, look) = (plans.clone(), editor.look.width);
        let line_height = base.line_height;
        let mut layout_style = gpui::Style::default();
        layout_style.size.width = relative(1.).into();
        let layout = window.request_measured_layout(layout_style, move |known, available, window, _| {
            let width = known.width.or(match available.width {
                gpui::AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            let Some(width) = width else { return size(px(0.), line_height) };
            let column = column(look, scale, width).0 - inset;
            let height = shape(&measured, column, window).last().map_or(line_height, |line| line.top + line.height());
            size(width, height + pad().y * 2. + line_height * MARGIN_LINES)
        });
        (layout, plans)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        plans: &mut Rc<Vec<Plan>>,
        window: &mut Window,
        cx: &mut App,
    ) -> Prepainted {
        let editor = self.editor.read(cx);
        let theme = theme(cx);
        let inset = gutter(editor, window);
        let (width, left) = column(editor.look.width, editor.scale(), bounds.size.width);
        let (width, left) = (width - inset, left + inset);
        let room = bounds.size.width - pad().x * 2.;
        if editor.look.page.is_some() && editor.room != room {
            window.request_animation_frame();
        }
        let lines = shape(plans, width, window);
        let origin = bounds.origin + point(left, pad().y);
        let laid = Laid { lines, origin };
        let (cursor, selection) = if editor.selected.is_empty() {
            let cursor = laid.caret(editor.cursor()).map(|(at, height)| fill(Bounds::new(origin + at, size(px(2.), height)), theme.cursor_insert));
            (cursor, vec![])
        } else {
            let (from, to) = (editor.selected.start, editor.selected.end);
            let mut quads = vec![];
            for line in laid.lines.iter().filter(|line| line.start <= to && from <= line.end) {
                let place = |at: usize| line.place(line.shown_at(at.clamp(line.start, line.end))).unwrap_or_default();
                let (a, b) = (place(from), place(to));
                let rows = ((b.y - a.y) / line.line_height).round() as usize;
                for row in 0..=rows {
                    let y = line.top + a.y + line.line_height * row as f32;
                    let left = if row == 0 { a.x } else { line.hang };
                    let right = if row == rows && to <= line.end { b.x } else { width };
                    let corners = (origin + point(left, y), origin + point(right.max(left + px(4.)), y + line.line_height));
                    quads.push(fill(Bounds::from_corners(corners.0, corners.1), theme.selection));
                }
            }
            (None, quads)
        };
        if editor.reveal
            && let Some((at, height)) = laid.position(editor.cursor())
        {
            let scroll = &editor.scroll;
            let view = scroll.bounds();
            let cursor = at.y + pad().y;
            let top = -scroll.offset().y;
            let margin = editor.line_height() * MARGIN_LINES;
            let to = if cursor < top + margin {
                Some(cursor - margin)
            } else if cursor + height > top + view.size.height - margin {
                Some(cursor + height + margin - view.size.height)
            } else {
                None
            };
            if let Some(to) = to.filter(|_| view.size.height > px(0.)) {
                let mut offset = scroll.offset();
                offset.y = -to.max(px(0.)).min(scroll.max_offset().y.max(px(0.)));
                scroll.set_offset(offset);
                window.request_animation_frame();
            }
        }
        let (mut numbers, mut current) = (vec![], None);
        if editor.look.code {
            let at = editor.cursor();
            let font = window.text_style().font();
            let mut number = 1 + editor.text[..laid.lines.first().map_or(0, |line| line.start)].matches('\n').count();
            let mut last = laid.lines.first().map_or(0, |line| line.start);
            for line in &laid.lines {
                number += editor.text[last..line.start].matches('\n').count();
                last = line.start;
                let here = line.start <= at && at <= line.end;
                if here {
                    let top = origin.y + line.top;
                    current = Some(fill(Bounds::from_corners(point(bounds.left(), top), point(bounds.right(), top + line.height())), theme.active_line));
                }
                let label: SharedString = number.to_string().into();
                let color = if here { theme.accent } else { theme.dim };
                let run = TextRun { len: label.len(), font: font.clone(), color, background_color: None, underline: None, strikethrough: None };
                let shaped = window.text_system().shape_line(label, editor.size(), &[run], None);
                let x = origin.x - inset + (inset - editor.size()) - shaped.width;
                numbers.push((point(x, origin.y + line.top), shaped, line.line_height));
            }
        }
        Prepainted { lines: laid.lines, origin, cursor, selection, numbers, current }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Rc<Vec<Plan>>,
        prepainted: &mut Prepainted,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.editor.read(cx).focus.clone();
        let column_width = {
            let editor = self.editor.read(cx);
            column(editor.look.width, editor.scale(), bounds.size.width).0
        };
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.editor.clone()), cx);
        let shown = window.content_mask().bounds;
        let visible = |line: &Shaped| {
            let y = prepainted.origin.y + line.top;
            !(y + line.height() < shown.top() || y > shown.bottom())
        };
        if let Some(current) = prepainted.current.take() {
            window.paint_quad(current);
        }
        for (at, number, height) in prepainted.numbers.drain(..) {
            if !(at.y + height < shown.top() || at.y > shown.bottom()) {
                number.paint(at, height, gpui::TextAlign::Left, None, window, cx).ok();
            }
        }
        for line in prepainted.lines.iter().filter(|line| visible(line)) {
            let at = point(prepainted.origin.x, prepainted.origin.y + line.top);
            line.paint(at, true, window, cx);
        }
        for quad in prepainted.selection.drain(..) {
            window.paint_quad(quad);
        }
        for line in prepainted.lines.iter().filter(|line| visible(line)) {
            let at = point(prepainted.origin.x, prepainted.origin.y + line.top);
            line.paint(at, false, window, cx);
            for picture in &line.pictures {
                let Some(place) = line.place(picture.at) else { continue };
                let (width, height) = (px(picture.page.width), px(picture.page.height));
                let down = match picture.page.baseline {
                    Some(baseline) => line.baseline() - px(baseline),
                    None => (line.line_height - height) / 2.,
                };
                let mut corner = at + place + point((picture.room - width) / 2., down);
                if picture.centred {
                    corner.x = at.x + ((column_width - width) / 2.).max(px(0.));
                }
                for (image, tall) in picture.page.images.iter() {
                    let bounds = Bounds::new(corner, size(width, px(*tall)));
                    if let Some(image) = crate::typeset::image(image) {
                        window.paint_image(bounds, bounds, Default::default(), image, 0, false).ok();
                    }
                    corner.y += px(*tall);
                }
            }
        }
        if focus.is_focused(window)
            && let Some(cursor) = prepainted.cursor.take()
        {
            window.paint_quad(cursor);
        }
        let laid = Laid { lines: std::mem::take(&mut prepainted.lines), origin: prepainted.origin };
        let room = bounds.size.width - pad().x * 2.;
        self.editor.update(cx, |editor, _| (editor.laid, editor.reveal, editor.room) = (Some(laid), false, room));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_told_as_the_least_range() {
        assert_eq!(difference("hello world", "hello brave world"), (6, 6, "brave "));
        assert_eq!(difference("abc", "ac"), (1, 2, ""));
        assert_eq!(difference("same", "same"), (4, 4, ""));
        assert_eq!(difference("aéb", "aèb"), (1, 3, "è"));
        assert_eq!(difference("", "new"), (0, 0, "new"));
    }

    #[test]
    fn marks_hide_restyle_and_add_to_what_is_shown() {
        let theme = crate::theme::dark();
        let base = Base { font: gpui::font("Libertinus Serif"), mono: "Menlo".into(), color: theme.foreground, size: px(15.), line_height: px(24.), scale: 1., space: px(4.), dpi: 1. };
        let mark = |from, to, look| Mark { from, to, look };
        let big = Look::Style(MarkStyle { size: Some(30), bold: true, ..MarkStyle::default() });
        let ghost = Look::Show { text: " and more".into(), style: MarkStyle { color: Some(Color::Dim), ..MarkStyle::default() } };
        let text = "= Title\n*bold* word";
        let marks = [mark(0, 2, Look::Hide), mark(0, 7, big), mark(8, 9, Look::Hide), mark(13, 14, Look::Hide), mark(19, 19, ghost)];
        let plans = plan(text, &marks, None, &base, &theme);
        assert_eq!((plans[0].shown.as_ref(), plans[0].size, plans[0].line_height), ("Title", px(30.), px(48.)));
        assert_eq!(plans[1].shown.as_ref(), "bold word and more");
        assert_eq!(plans[1].runs.iter().map(|run| run.len).sum::<usize>(), plans[1].shown.len());
        let pieces = &plans[1].pieces;
        assert_eq!([8, 9, 13, 14, 19].map(|at| shown_at(pieces, at)), [0, 0, 4, 4, 9], "the cursor's before what's added at it");
        assert_eq!([0, 4, 9, 11, 18].map(|at| source_at(pieces, at)), [8, 13, 19, 19, 19]);
    }

    #[test]
    fn a_line_break_shown_as_a_space_joins_its_lines() {
        let theme = crate::theme::dark();
        let base = Base { font: gpui::font("Libertinus Serif"), mono: "Menlo".into(), color: theme.foreground, size: px(15.), line_height: px(24.), scale: 1., space: px(4.), dpi: 1. };
        let text = "one\n  two\nthree";
        let space = Look::Show { text: " ".into(), style: MarkStyle::default() };
        let plans = plan(text, &[Mark { from: 3, to: 6, look: space }], None, &base, &theme);
        assert_eq!(plans.len(), 2);
        assert_eq!((plans[0].shown.as_ref(), plans[0].start, plans[0].end), ("one two", 0, 9));
        assert_eq!((plans[1].shown.as_ref(), plans[1].start), ("three", 10));
        assert_eq!([3, 6, 7].map(|at| shown_at(&plans[0].pieces, at)), [3, 4, 5]);
    }

    #[gpui::test]
    fn typing_undoes_as_one_step_and_is_told(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
        let (editor, cx) = cx.add_window_view(|_, cx| Editor::new(tau_protocol::Editor::default(), cx));
        let told = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
        let heard = told.clone();
        cx.update(|_, cx| cx.subscribe(&editor, move |_, event: &EditorEvent, _| heard.borrow_mut().push(event.clone())).detach());
        editor.update(cx, |e, cx| {
            e.set_text("one\ntwo", cx);
            e.move_to(3, cx);
            for c in [" ", "a", "b"] {
                e.type_in(c, cx);
            }
            assert_eq!(e.text(), "one ab\ntwo");
            e.type_in("\n", cx);
            e.travel(true, cx);
            e.travel(true, cx);
            assert_eq!(e.text(), "one\ntwo");
            e.travel(false, cx);
            assert_eq!(e.text(), "one ab\ntwo");
            e.edit(0, 3, "1", cx);
            assert_eq!((e.text(), e.selected.clone()), ("1 ab\ntwo", 4..4), "the cursor stays with its text");
        });
        cx.run_until_parked();
        let told = told.borrow();
        assert!(told.contains(&EditorEvent::Edited { from: 3, to: 3, text: " ".into() }));
        assert!(told.contains(&EditorEvent::Edited { from: 3, to: 6, text: String::new() }), "the undone typing, as one change");
        assert!(!told.iter().any(|e| matches!(e, EditorEvent::Edited { text, .. } if text == "1")), "its owner's edits aren't told back");
    }
}
