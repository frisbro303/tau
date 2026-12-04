//! A text editor: many lines, wrapped at its width, scrolled. The keys are a Mac's (⌥ by
//! words, ⌘ to the ends of lines and of the text, ⇧ selecting), with undo, the input method,
//! and the mouse (a double click takes a word, a triple a line, dragging on by as much).
//!
//! What's changed is told as it happens ([`EditorEvent::Edited`]: a range of the text as it
//! was, and what's there now), and where the selection is; what its owner changes isn't told
//! back. Its owner says how the text looks ([`Mark`]s: styled, hidden, or shown as something
//! else) and which keystrokes it takes itself. Each line is laid out as it's shown (unchanged
//! ones come from the text system's cache); only those in view are painted.

use std::ops::Range;

use std::rc::Rc;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, Font, FontStyle, FontWeight, GlobalElementId, Hsla, KeyBinding, Keystroke, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PaintQuad, Pixels, Point, ScrollHandle, SharedString, StrikethroughStyle, Subscription, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window,
    WrappedLine, actions, div, fill, point, prelude::*, px, relative, size,
};
use tau_protocol::{Look, Mark, Style};

use crate::theme::{Theme, theme};

actions!(
    editor,
    [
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
        Newline,
        Indent,
        Copy,
        Cut,
        Paste,
        Undo,
        Redo,
        Save,
        Escape
    ]
);

pub fn bind_keys(cx: &mut App) {
    let ctx = Some("Editor");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, ctx),
        KeyBinding::new("delete", Delete, ctx),
        KeyBinding::new("alt-backspace", DeleteWord, ctx),
        KeyBinding::new("cmd-backspace", DeleteToLineStart, ctx),
        KeyBinding::new("left", Left, ctx),
        KeyBinding::new("right", Right, ctx),
        KeyBinding::new("up", Up, ctx),
        KeyBinding::new("down", Down, ctx),
        KeyBinding::new("ctrl-k", Up, ctx),
        KeyBinding::new("ctrl-j", Down, ctx),
        KeyBinding::new("ctrl-u", PageUp, ctx),
        KeyBinding::new("ctrl-d", PageDown, ctx),
        KeyBinding::new("alt-left", WordLeft, ctx),
        KeyBinding::new("alt-right", WordRight, ctx),
        KeyBinding::new("cmd-left", LineStart, ctx),
        KeyBinding::new("home", LineStart, ctx),
        KeyBinding::new("ctrl-a", LineStart, ctx),
        KeyBinding::new("cmd-right", LineEnd, ctx),
        KeyBinding::new("end", LineEnd, ctx),
        KeyBinding::new("ctrl-e", LineEnd, ctx),
        KeyBinding::new("cmd-up", TextStart, ctx),
        KeyBinding::new("cmd-down", TextEnd, ctx),
        KeyBinding::new("pageup", PageUp, ctx),
        KeyBinding::new("pagedown", PageDown, ctx),
        KeyBinding::new("shift-left", SelectLeft, ctx),
        KeyBinding::new("shift-right", SelectRight, ctx),
        KeyBinding::new("shift-up", SelectUp, ctx),
        KeyBinding::new("shift-down", SelectDown, ctx),
        KeyBinding::new("alt-shift-left", SelectWordLeft, ctx),
        KeyBinding::new("alt-shift-right", SelectWordRight, ctx),
        KeyBinding::new("cmd-shift-left", SelectLineStart, ctx),
        KeyBinding::new("shift-home", SelectLineStart, ctx),
        KeyBinding::new("cmd-shift-right", SelectLineEnd, ctx),
        KeyBinding::new("shift-end", SelectLineEnd, ctx),
        KeyBinding::new("cmd-shift-up", SelectTextStart, ctx),
        KeyBinding::new("cmd-shift-down", SelectTextEnd, ctx),
        KeyBinding::new("cmd-a", SelectAll, ctx),
        KeyBinding::new("enter", Newline, ctx),
        KeyBinding::new("tab", Indent, ctx),
        KeyBinding::new("cmd-c", Copy, ctx),
        KeyBinding::new("cmd-x", Cut, ctx),
        KeyBinding::new("cmd-v", Paste, ctx),
        KeyBinding::new("cmd-z", Undo, ctx),
        KeyBinding::new("cmd-shift-z", Redo, ctx),
        KeyBinding::new("cmd-s", Save, ctx),
        KeyBinding::new("escape", Escape, ctx),
    ]);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorEvent {
    /// `from..to` of the text as it was is now `text`.
    Edited { from: usize, to: usize, text: String },
    Selected(Range<usize>),
    /// One of the keystrokes its owner takes, as it named it.
    Keystroke(String),
    Save,
    Escape,
}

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

/// A line as it's to be shown: where it is in the text, what's shown, and how.
struct Plan {
    start: usize,
    end: usize,
    shown: SharedString,
    runs: Vec<TextRun>,
    size: Pixels,
    line_height: Pixels,
    pieces: Vec<Piece>,
}

/// A line as it was laid out: its plan, its top, and its shape.
struct Shaped {
    start: usize,
    end: usize,
    top: Pixels,
    line_height: Pixels,
    line: WrappedLine,
    pieces: Vec<Piece>,
}

impl Shaped {
    fn height(&self) -> Pixels {
        self.line_height * (self.line.wrap_boundaries().len() + 1) as f32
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
        let within = line.line.position_for_index(line.shown_at(at), line.line_height)?;
        Some((point(within.x, line.top + within.y), line.line_height))
    }

    /// The place in the text nearest `at`, in the text's own coordinates.
    fn index_at(&self, at: Point<Pixels>) -> usize {
        let ix = self.lines.partition_point(|line| line.top <= at.y).saturating_sub(1);
        let Some(line) = self.lines.get(ix) else { return 0 };
        let y = (at.y - line.top).clamp(px(0.), line.height() - px(1.));
        let within = line.line.closest_index_for_position(point(at.x.max(px(0.)), y), line.line_height).unwrap_or_else(|at| at);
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
    keys: Vec<(String, Keystroke)>,
    marks: Vec<Mark>,
    told: Range<usize>,
    _intercepting: Subscription,
}

impl EventEmitter<EditorEvent> for Editor {}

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
                let taken = editor.keys.iter().find(|(_, key)| key.modifiers == pressed.modifiers && key.key.eq_ignore_ascii_case(&pressed.key));
                if let Some((name, _)) = taken {
                    cx.emit(EditorEvent::Keystroke(name.clone()));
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
            keys: vec![],
            marks: vec![],
            told: 0..0,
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
            self.keys = look.keys.iter().filter_map(|name| Some((name.clone(), Keystroke::parse(name).ok()?))).collect();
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
        let shift = |at: usize| if at <= from { at } else if at >= to { at + len - (to - from) } else { from + len };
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
        let shift = |at: usize| if at <= from { at } else if at >= to { at + text.len() - (to - from) } else { from + text.len() };
        self.selected = shift(self.selected.start)..shift(self.selected.end);
        cx.notify();
    }

    /// The selection, set by its owner (`to` before `from`: the cursor's at `to`).
    pub fn select(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let (from, to) = (self.boundary(from.min(self.text.len())), self.boundary(to.min(self.text.len())));
        (self.selected, self.reversed) = (from.min(to)..to.max(from), to < from);
        (self.goal, self.typing, self.reveal) = (None, false, true);
        self.told(cx);
    }

    pub fn focus(&self, window: &mut Window) {
        window.focus(&self.focus);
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
        self.told(cx);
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
        if back { self.redo.push(here.clone()) } else { self.undo.push(here.clone()) }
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
            Some(page) if self.room > px(0.) => (self.room / px(f32::from(page))).clamp(0.6, 1.75),
            _ => 1.,
        };
        fitted * crate::zoom::get()
    }

    fn size(&self) -> Pixels {
        px(self.look.size.map_or(if self.look.mono { 13. } else { 15. }, f32::from)) * self.scale()
    }

    fn line_height(&self) -> Pixels {
        self.size() * self.look.leading.map_or(if self.look.mono { 1.55 } else { 1.6 }, |leading| f32::from(leading) / 100.)
    }

    fn go(&mut self, to: usize, select: bool, cx: &mut Context<Self>) {
        self.goal = None;
        if select { self.select_to(to, cx) } else { self.move_to(to, cx) }
    }

    fn go_vertically(&mut self, rows: f32, select: bool, cx: &mut Context<Self>) {
        let to = self.vertical(rows);
        let goal = self.goal;
        if select { self.select_to(to, cx) } else { self.move_to(to, cx) }
        self.goal = goal;
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.text[self.selected.clone()].to_string()));
        }
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus(window);
        let Some(origin) = self.laid.as_ref().map(|laid| laid.origin) else { return };
        let at = self.index_at(event.position - origin);
        self.goal = None;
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

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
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
        let theme = theme(cx);
        let font = self.look.font.clone().map_or_else(|| if self.look.mono { theme.mono_font.clone() } else { theme.ui_font.clone() }, SharedString::from);
        div()
            .key_context("Editor")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .cursor(CursorStyle::IBeam)
            .font_family(font)
            .text_size(self.size())
            .line_height(self.line_height())
            .on_action(cx.listener(|e, _: &Backspace, _, cx| e.delete_to(e.prev(e.cursor()), cx)))
            .on_action(cx.listener(|e, _: &Delete, _, cx| e.delete_to(e.next(e.cursor()), cx)))
            .on_action(cx.listener(|e, _: &DeleteWord, _, cx| e.delete_to(super::word_start(&e.text, e.cursor()), cx)))
            .on_action(cx.listener(|e, _: &DeleteToLineStart, _, cx| e.delete_to(e.line_start(e.cursor()), cx)))
            .on_action(cx.listener(|e, _: &Left, _, cx| {
                let to = if e.selected.is_empty() { e.prev(e.cursor()) } else { e.selected.start };
                e.go(to, false, cx)
            }))
            .on_action(cx.listener(|e, _: &Right, _, cx| {
                let to = if e.selected.is_empty() { e.next(e.cursor()) } else { e.selected.end };
                e.go(to, false, cx)
            }))
            .on_action(cx.listener(|e, _: &Up, _, cx| e.go_vertically(-1., false, cx)))
            .on_action(cx.listener(|e, _: &Down, _, cx| e.go_vertically(1., false, cx)))
            .on_action(cx.listener(|e, _: &PageUp, _, cx| e.go_vertically(-e.page(), false, cx)))
            .on_action(cx.listener(|e, _: &PageDown, _, cx| e.go_vertically(e.page(), false, cx)))
            .on_action(cx.listener(|e, _: &WordLeft, _, cx| e.go(super::word_start(&e.text, e.cursor()), false, cx)))
            .on_action(cx.listener(|e, _: &WordRight, _, cx| e.go(super::word_end(&e.text, e.cursor()), false, cx)))
            .on_action(cx.listener(|e, _: &LineStart, _, cx| e.go(e.line_start(e.cursor()), false, cx)))
            .on_action(cx.listener(|e, _: &LineEnd, _, cx| e.go(e.line_end(e.cursor()), false, cx)))
            .on_action(cx.listener(|e, _: &TextStart, _, cx| e.go(0, false, cx)))
            .on_action(cx.listener(|e, _: &TextEnd, _, cx| e.go(e.text.len(), false, cx)))
            .on_action(cx.listener(|e, _: &SelectLeft, _, cx| e.go(e.prev(e.cursor()), true, cx)))
            .on_action(cx.listener(|e, _: &SelectRight, _, cx| e.go(e.next(e.cursor()), true, cx)))
            .on_action(cx.listener(|e, _: &SelectUp, _, cx| e.go_vertically(-1., true, cx)))
            .on_action(cx.listener(|e, _: &SelectDown, _, cx| e.go_vertically(1., true, cx)))
            .on_action(cx.listener(|e, _: &SelectWordLeft, _, cx| e.go(super::word_start(&e.text, e.cursor()), true, cx)))
            .on_action(cx.listener(|e, _: &SelectWordRight, _, cx| e.go(super::word_end(&e.text, e.cursor()), true, cx)))
            .on_action(cx.listener(|e, _: &SelectLineStart, _, cx| e.go(e.line_start(e.cursor()), true, cx)))
            .on_action(cx.listener(|e, _: &SelectLineEnd, _, cx| e.go(e.line_end(e.cursor()), true, cx)))
            .on_action(cx.listener(|e, _: &SelectTextStart, _, cx| e.go(0, true, cx)))
            .on_action(cx.listener(|e, _: &SelectTextEnd, _, cx| e.go(e.text.len(), true, cx)))
            .on_action(cx.listener(|e, _: &SelectAll, _, cx| {
                (e.selected, e.reversed) = (0..e.text.len(), false);
                e.told(cx);
            }))
            .on_action(cx.listener(|e, _: &Newline, _, cx| {
                let start = e.line_start(e.cursor());
                let indent: String = e.text[start..].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
                e.type_in(&format!("\n{indent}"), cx);
            }))
            .on_action(cx.listener(|e, _: &Indent, _, cx| e.type_in("  ", cx)))
            .on_action(cx.listener(|e, _: &Copy, _, cx| e.copy(cx)))
            .on_action(cx.listener(|e, _: &Cut, _, cx| {
                e.copy(cx);
                e.delete_to(e.cursor(), cx);
            }))
            .on_action(cx.listener(|e, _: &Paste, _, cx| {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    let range = e.selected.clone();
                    e.replace(range, &text, false, cx);
                }
            }))
            .on_action(cx.listener(|e, _: &Undo, _, cx| e.travel(true, cx)))
            .on_action(cx.listener(|e, _: &Redo, _, cx| e.travel(false, cx)))
            .on_action(cx.listener(|_, _: &Save, _, cx| cx.emit(EditorEvent::Save)))
            .on_action(cx.listener(|e, _: &Escape, _, cx| {
                if e.selected.is_empty() {
                    cx.emit(EditorEvent::Escape);
                } else {
                    let at = e.cursor();
                    e.select(at, at, cx);
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .child(
                div()
                    .id("editor")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(EditorElement { editor: cx.entity() }),
            )
            .child(super::scrollbar::scrollbar(&self.scroll, theme.muted_foreground))
    }
}

struct EditorElement {
    editor: Entity<Editor>,
}

impl IntoElement for EditorElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

struct Prepainted {
    lines: Vec<Shaped>,
    origin: Point<Pixels>,
    cursor: Option<PaintQuad>,
    selection: Vec<PaintQuad>,
}

/// What a line's text is shown in: the editor's own, as styled.
struct Base {
    font: Font,
    mono: SharedString,
    color: Hsla,
    size: Pixels,
    line_height: Pixels,
    scale: f32,
}

impl Base {
    fn run(&self, len: usize, style: &Style, theme: &Theme) -> TextRun {
        let tone = |tone| crate::nodes::color(tone, theme);
        let font = Font {
            family: if style.mono { self.mono.clone() } else { self.font.family.clone() },
            weight: if style.bold { FontWeight::BOLD } else { self.font.weight },
            style: if style.italic { FontStyle::Italic } else { self.font.style },
            ..self.font.clone()
        };
        let color = style.tone.map_or(self.color, tone);
        TextRun {
            len,
            font,
            color,
            background_color: style.fill.map(|fill| tone(fill).opacity(0.3)),
            underline: style.underline.map(|under| UnderlineStyle { color: Some(tone(under)), thickness: px(1.5), wavy: style.wavy }),
            strikethrough: style.strike.then_some(StrikethroughStyle { thickness: px(1.), color: Some(color) }),
        }
    }
}

/// `over` on top of `under`: what it says, where it says anything.
fn layered(under: &Style, over: &Style) -> Style {
    Style {
        bold: under.bold || over.bold,
        italic: under.italic || over.italic,
        size: under.size.max(over.size),
        tone: over.tone.or(under.tone),
        mono: under.mono || over.mono,
        underline: over.underline.or(under.underline),
        wavy: under.wavy || over.wavy,
        strike: under.strike || over.strike,
        fill: over.fill.or(under.fill),
    }
}

/// Each line of `text`, as `marks` say it's shown.
fn plan(text: &str, marks: &[Mark], marked: Option<&Range<usize>>, base: &Base, theme: &Theme) -> Vec<Plan> {
    let mut starts = vec![0];
    starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
    let ok = |at: usize| at <= text.len() && text.is_char_boundary(at);
    let composing = marked.map(|range| Mark {
        from: range.start,
        to: range.end,
        look: Look::Style(Style { underline: Some(tau_protocol::Tone::Foreground), ..Style::default() }),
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
    let styles: Vec<(usize, usize, &Style)> = marks
        .iter()
        .filter_map(|mark| match &mark.look {
            Look::Style(style) => Some((mark.from.max(start), mark.to.min(end), style)),
            _ => None,
        })
        .collect();
    let mut size = styles.iter().filter_map(|(.., style)| style.size).max();
    let (mut shown, mut runs, mut pieces, mut at) = (String::new(), vec![], vec![], start);
    let text_piece = |from: usize, to: usize, shown: &mut String, runs: &mut Vec<TextRun>, pieces: &mut Vec<Piece>| {
        pieces.push(Piece { from, to, at: shown.len(), len: to - from, kind: Kind::Text });
        let mut cuts: Vec<usize> = styles.iter().flat_map(|(a, b, _)| [*a, *b]).filter(|cut| from < *cut && *cut < to).collect();
        cuts.extend([from, to]);
        cuts.sort_unstable();
        cuts.dedup();
        for pair in cuts.windows(2) {
            let style = styles.iter().filter(|(a, b, _)| *a <= pair[0] && pair[1] <= *b && a < b).fold(Style::default(), |under, (.., over)| layered(&under, over));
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
            _ => pieces.push(Piece { from: mark.from, to: mark.to, at: shown.len(), len: 0, kind: Kind::Hidden }),
        }
        at = mark.to;
    }
    text_piece(at, end, &mut shown, &mut runs, &mut pieces);
    let size = size.map_or(base.size, |size| px(f32::from(size)) * base.scale);
    Plan { start, end, shown: shown.into(), runs, line_height: base.line_height * (size / base.size), size, pieces }
}

/// Each line, shaped and wrapped at `width`, under the one before.
fn shape(plans: &[Plan], width: Pixels, window: &Window) -> Vec<Shaped> {
    let mut top = px(0.);
    plans
        .iter()
        .map(|plan| {
            let shaped = window.text_system().shape_text(plan.shown.clone(), plan.size, &plan.runs, Some(width.max(px(20.))), None);
            let line = shaped.ok().and_then(|mut lines| (!lines.is_empty()).then(|| lines.remove(0))).unwrap_or_default();
            let laid = Shaped { start: plan.start, end: plan.end, top, line_height: plan.line_height, line, pieces: plan.pieces.clone() };
            top += laid.height();
            laid
        })
        .collect()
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

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, Rc<Vec<Plan>>) {
        let editor = self.editor.read(cx);
        let theme = theme(cx);
        let style = window.text_style();
        let scale = editor.scale();
        let base = Base { font: style.font(), mono: theme.mono_font.clone(), color: style.color, size: editor.size(), line_height: editor.line_height(), scale };
        let plans = Rc::new(plan(&editor.text, &editor.marks, editor.marked.as_ref(), &base, theme));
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
            let (column, _) = column(look, scale, width);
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
        let (width, left) = column(editor.look.width, editor.scale(), bounds.size.width);
        let room = bounds.size.width - pad().x * 2.;
        if editor.look.page.is_some() && editor.room != room {
            window.request_animation_frame();
        }
        let lines = shape(plans, width, window);
        let origin = bounds.origin + point(left, pad().y);
        let laid = Laid { lines, origin };
        let (cursor, selection) = if editor.selected.is_empty() {
            let cursor = laid.position(editor.cursor()).map(|(at, height)| fill(Bounds::new(origin + at, size(px(2.), height)), theme.cursor_insert));
            (cursor, vec![])
        } else {
            let (from, to) = (editor.selected.start, editor.selected.end);
            let mut quads = vec![];
            for line in laid.lines.iter().filter(|line| line.start <= to && from <= line.end) {
                let place = |at: usize| line.line.position_for_index(line.shown_at(at.clamp(line.start, line.end)), line.line_height).unwrap_or_default();
                let (a, b) = (place(from), place(to));
                let rows = ((b.y - a.y) / line.line_height).round() as usize;
                for row in 0..=rows {
                    let y = line.top + a.y + line.line_height * row as f32;
                    let left = if row == 0 { a.x } else { px(0.) };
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
                offset.y = -to.max(px(0.)).min(scroll.max_offset().height.max(px(0.)));
                scroll.set_offset(offset);
                window.request_animation_frame();
            }
        }
        Prepainted { lines: laid.lines, origin, cursor, selection }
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
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.editor.clone()), cx);
        let shown = window.content_mask().bounds;
        let visible = |line: &Shaped| {
            let y = prepainted.origin.y + line.top;
            !(y + line.height() < shown.top() || y > shown.bottom())
        };
        for line in prepainted.lines.iter().filter(|line| visible(line)) {
            let at = point(prepainted.origin.x, prepainted.origin.y + line.top);
            line.line.paint_background(at, line.line_height, TextAlign::Left, None, window, cx).ok();
        }
        for quad in prepainted.selection.drain(..) {
            window.paint_quad(quad);
        }
        for line in prepainted.lines.iter().filter(|line| visible(line)) {
            let at = point(prepainted.origin.x, prepainted.origin.y + line.top);
            line.line.paint(at, line.line_height, TextAlign::Left, None, window, cx).ok();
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
        let base = Base { font: gpui::font("Libertinus Serif"), mono: "Menlo".into(), color: theme.foreground, size: px(15.), line_height: px(24.), scale: 1. };
        let mark = |from, to, look| Mark { from, to, look };
        let big = Look::Style(Style { size: Some(30), bold: true, ..Style::default() });
        let ghost = Look::Show { text: " and more".into(), style: Style { tone: Some(tau_protocol::Tone::Dim), ..Style::default() } };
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
