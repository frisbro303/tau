//! A text editor: many lines, wrapped at its width, scrolled. The keys are a Mac's (⌥ by
//! words, ⌘ to the ends of lines and of the text, ⇧ selecting), with undo, the input method,
//! and the mouse (a double click takes a word, a triple a line, dragging on by as much).
//!
//! What's changed is told as it happens ([`EditorEvent::Edited`]: a range of the text as it
//! was, and what's there now), and where the selection is; what its owner changes isn't told
//! back. Every line is laid out (unchanged ones come from the text system's cache); only those
//! in view are painted.

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, GlobalElementId, KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, ScrollHandle,
    SharedString, Style, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, WrappedLine, actions, div, fill, point, prelude::*, px, relative, size,
};

use crate::theme::theme;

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
    Save,
    Escape,
}

/// How much of the text is left on either side of the edge as it scrolls to the cursor.
const MARGIN_LINES: f32 = 2.;
/// Undo goes back this many changes at most.
const HISTORY: usize = 500;
const PAD: Point<Pixels> = Point { x: px(20.), y: px(16.) };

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

/// As last laid out: each line's start in the text, its top, and its shape; where the text's
/// top left was in the window, and how tall a line is.
struct Laid {
    lines: Vec<(usize, Pixels, WrappedLine)>,
    origin: Point<Pixels>,
    line_height: Pixels,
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
    mono: bool,
    told: Range<usize>,
}

impl EventEmitter<EditorEvent> for Editor {}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Editor {
    pub fn new(mono: bool, cx: &mut Context<Self>) -> Self {
        Self {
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
            mono,
            told: 0..0,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn set_mono(&mut self, mono: bool, cx: &mut Context<Self>) {
        if self.mono != mono {
            self.mono = mono;
            cx.notify();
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
        self.text.replace_range(from.min(to)..to.max(from), text);
        let shift = |at: usize| if at <= from { at } else if at >= to { at + text.len() - (to - from) } else { from + text.len() };
        self.selected = shift(self.selected.start)..shift(self.selected.end);
        cx.notify();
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
        (self.selected, self.reversed, self.typing, self.goal, self.reveal) = (step.selected, false, false, None, true);
        cx.emit(EditorEvent::Edited { from, to, text: text.to_string() });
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

    /// Where the cursor is drawn, in the text's own coordinates, as last laid out.
    fn position(&self, at: usize) -> Option<Point<Pixels>> {
        let laid = self.laid.as_ref()?;
        let ix = laid.lines.partition_point(|(start, ..)| *start <= at).saturating_sub(1);
        let (start, top, line) = laid.lines.get(ix)?;
        let within = line.position_for_index(at - start, laid.line_height)?;
        Some(point(within.x, *top + within.y))
    }

    /// The place nearest `at`, in the text's own coordinates.
    fn index_at(&self, at: Point<Pixels>) -> usize {
        let Some(laid) = &self.laid else { return 0 };
        let ix = laid.lines.partition_point(|(_, top, _)| *top <= at.y).saturating_sub(1);
        let Some((start, top, line)) = laid.lines.get(ix) else { return 0 };
        let rows = (line.wrap_boundaries().len() + 1) as f32;
        let y = (at.y - *top).clamp(px(0.), laid.line_height * rows - px(1.));
        let within = line.closest_index_for_position(point(at.x.max(px(0.)), y), laid.line_height).unwrap_or_else(|at| at);
        (start + within.min(line.len())).min(self.text.len())
    }

    /// `rows` lines up (negative) or down from the cursor, at the x up and down began from.
    fn vertical(&mut self, rows: f32) -> usize {
        let at = self.cursor();
        let (Some(here), Some(height)) = (self.position(at), self.laid.as_ref().map(|laid| laid.line_height)) else { return at };
        let goal = *self.goal.get_or_insert(here.x);
        let y = here.y + height * rows + height / 2.;
        if y < px(0.) {
            return 0;
        }
        let last = self.laid.as_ref().and_then(|laid| laid.lines.last()).map(|(_, top, line)| *top + height * (line.wrap_boundaries().len() + 1) as f32);
        if last.is_some_and(|last| y >= last) {
            return self.text.len();
        }
        self.index_at(point(goal, y))
    }

    fn page(&self) -> f32 {
        let height = self.laid.as_ref().map_or(px(20.), |laid| laid.line_height);
        (self.scroll.bounds().size.height / height).floor().max(1.) - 1.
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
        let at = laid.origin + self.position(start)?;
        Some(Bounds::new(at, size(px(2.), laid.line_height)))
    }

    fn character_index_for_point(&mut self, at: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let origin = self.laid.as_ref()?.origin;
        Some(super::to_utf16(&self.text, self.index_at(at - origin)))
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme(cx);
        let font = if self.mono { theme.mono_font.clone() } else { theme.ui_font.clone() };
        div()
            .key_context("Editor")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .cursor(CursorStyle::IBeam)
            .font_family(font)
            .text_size(px(if self.mono { 13. } else { 15. }))
            .line_height(px(if self.mono { 20. } else { 24. }))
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
            .on_action(cx.listener(|_, _: &Escape, _, cx| cx.emit(EditorEvent::Escape)))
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
    lines: Vec<(usize, Pixels, WrappedLine)>,
    origin: Point<Pixels>,
    cursor: Option<PaintQuad>,
    selection: Vec<PaintQuad>,
}

/// The text, in runs: what's being composed underlined.
fn runs(editor: &Editor, window: &Window) -> (SharedString, Vec<TextRun>, Pixels) {
    let style = window.text_style();
    let text: SharedString = editor.text.clone().into();
    let run = TextRun { len: text.len(), font: style.font(), color: style.color, background_color: None, underline: None, strikethrough: None };
    let runs = match &editor.marked {
        Some(marked) => [
            TextRun { len: marked.start, ..run.clone() },
            TextRun { len: marked.len(), underline: Some(UnderlineStyle { color: Some(style.color), thickness: px(1.), wavy: false }), ..run.clone() },
            TextRun { len: text.len() - marked.end, ..run },
        ]
        .into_iter()
        .filter(|r| r.len > 0)
        .collect(),
        None => vec![run],
    };
    (text, runs, style.font_size.to_pixels(window.rem_size()))
}

/// Each line, shaped and wrapped at `width`: where it starts in the text, and its top.
fn shape(text: SharedString, runs: &[TextRun], font_size: Pixels, width: Pixels, line_height: Pixels, window: &Window) -> Vec<(usize, Pixels, WrappedLine)> {
    let lines = window.text_system().shape_text(text, font_size, runs, Some(width.max(px(20.))), None).unwrap_or_default();
    let (mut start, mut top) = (0, px(0.));
    lines
        .into_iter()
        .map(|line| {
            let laid = (start, top, line);
            start += laid.2.len() + 1;
            top += line_height * (laid.2.wrap_boundaries().len() + 1) as f32;
            laid
        })
        .collect()
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepainted;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let (text, runs, font_size) = runs(self.editor.read(cx), window);
        let line_height = window.line_height();
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let layout = window.request_measured_layout(style, move |known, available, window, _| {
            let width = known.width.or(match available.width {
                gpui::AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            let Some(width) = width else { return size(px(0.), line_height) };
            let lines = shape(text.clone(), &runs, font_size, width - PAD.x * 2., line_height, window);
            let height = lines.last().map_or(line_height, |(_, top, line)| *top + line_height * (line.wrap_boundaries().len() + 1) as f32);
            size(width, height + PAD.y * 2. + line_height * MARGIN_LINES)
        });
        (layout, ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> Prepainted {
        let editor = self.editor.read(cx);
        let theme = theme(cx);
        let line_height = window.line_height();
        let (text, runs, font_size) = runs(editor, window);
        let lines = shape(text, &runs, font_size, bounds.size.width - PAD.x * 2., line_height, window);
        let origin = bounds.origin + PAD;
        let at = |index: usize| {
            let ix = lines.partition_point(|(start, ..)| *start <= index).saturating_sub(1);
            let (start, top, line) = &lines[ix];
            let within = line.position_for_index(index - start, line_height).unwrap_or_default();
            point(within.x, *top + within.y)
        };
        let width = bounds.size.width - PAD.x * 2.;
        let (cursor, selection) = if editor.selected.is_empty() {
            (Some(fill(Bounds::new(origin + at(editor.cursor()), size(px(2.), line_height)), theme.cursor_insert)), vec![])
        } else {
            let (from, to) = (at(editor.selected.start), at(editor.selected.end));
            let rows = ((to.y - from.y) / line_height).round() as usize;
            let quads = (0..=rows).map(|row| {
                let y = from.y + line_height * row as f32;
                let left = if row == 0 { from.x } else { px(0.) };
                let right = if row == rows { to.x } else { width };
                fill(Bounds::from_corners(origin + point(left, y), origin + point(right.max(left + px(4.)), y + line_height)), theme.selection)
            });
            (None, quads.collect())
        };
        if editor.reveal {
            let scroll = &editor.scroll;
            let view = scroll.bounds();
            let cursor = at(editor.cursor()).y + PAD.y;
            let top = -scroll.offset().y;
            let margin = line_height * MARGIN_LINES;
            let to = if cursor < top + margin {
                Some(cursor - margin)
            } else if cursor + line_height > top + view.size.height - margin {
                Some(cursor + line_height + margin - view.size.height)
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
        Prepainted { lines, origin, cursor, selection }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepainted: &mut Prepainted,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.editor.read(cx).focus.clone();
        let line_height = window.line_height();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.editor.clone()), cx);
        let shown = window.content_mask().bounds;
        for quad in prepainted.selection.drain(..) {
            window.paint_quad(quad);
        }
        for (_, top, line) in &prepainted.lines {
            let y = prepainted.origin.y + *top;
            let height = line_height * (line.wrap_boundaries().len() + 1) as f32;
            if y + height < shown.top() || y > shown.bottom() {
                continue;
            }
            line.paint(point(prepainted.origin.x, y), line_height, TextAlign::Left, None, window, cx).ok();
        }
        if focus.is_focused(window)
            && let Some(cursor) = prepainted.cursor.take()
        {
            window.paint_quad(cursor);
        }
        let laid = Laid { lines: std::mem::take(&mut prepainted.lines), origin: prepainted.origin, line_height };
        self.editor.update(cx, |editor, _| (editor.laid, editor.reveal) = (Some(laid), false));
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

    #[gpui::test]
    fn typing_undoes_as_one_step_and_is_told(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
        let (editor, cx) = cx.add_window_view(|_, cx| Editor::new(false, cx));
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
