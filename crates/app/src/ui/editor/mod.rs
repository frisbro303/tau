//! A text editor: many lines, wrapped at its width, scrolled, with undo, the input method,
//! and the mouse (a double click takes a word, a triple a line, dragging on by as much), and
//! the keys a Mac's text has ([`KEYS`]).
//!
//! What's changed is told as it happens ([`EditorEvent::Edited`]: a range of the text as it
//! was, and what's there now), and where the selection is; what its owner changes isn't told
//! back. Its owner says how the text looks ([`Mark`]s: styled, hidden, or shown as something
//! else). Each line is laid out as it's shown (unchanged
//! ones come from the text system's cache); only those in view are painted.

mod choices;
mod editing;
mod element;
mod ghost;
mod input;
mod keys;
mod layout;
mod mouse;
#[cfg(test)]
mod tests;

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, EventEmitter, FocusHandle, Focusable, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, ScrollHandle, SharedString, Subscription, Window, div, point, prelude::*, px, relative,
};

use tau_protocol::{Color, Mark};

use crate::theme::theme;

use element::EditorElement;
use keys::{Act, KEYS};
use layout::*;

#[derive(Debug, Clone, PartialEq)]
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
    /// What's asked of its owner: what a word is, say.
    Asked(tau_protocol::Msg),
}

/// A click with ⌘ held, as a key its owner takes.
const CLICK: &str = "cmd-click";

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
    /// What's likely typed next, at a place, shown grey there.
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
                if crate::screen::taken(pressed).is_some() {
                    return;
                }
                let os = cx.platform_info().os;
                let owners = editor.look.keys.iter().find(|keys| {
                    Keystroke::parse_with_os(keys, os).is_ok_and(|key| key.modifiers == pressed.modifiers && key.key.eq_ignore_ascii_case(&pressed.key))
                });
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
        crate::hover::clear(cx);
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

    fn unit(&self) -> String {
        editing::unit(&self.text, self.look.code)
    }

    /// A change of code's keys, made as the user would: one step to undo, the selection after.
    fn apply(&mut self, change: editing::Change, cx: &mut Context<Self>) {
        if change.range.is_empty() && change.text.is_empty() {
            return self.move_to(change.selected.start, cx);
        }
        self.replace(change.range, &change.text, false, cx);
        (self.selected, self.reversed) = (change.selected, false);
        self.told(cx);
    }

    fn type_in(&mut self, text: &str, cx: &mut Context<Self>) {
        let mut chars = text.chars();
        if let (Some(c), None, true, None) = (chars.next(), chars.next(), self.look.code, &self.marked)
            && let Some(change) = editing::typed(&self.text, &self.selected, c, self.look.language.as_deref().unwrap_or_default())
        {
            return self.apply(change, cx);
        }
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

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let id = self.hover_id(cx);
        let said = self.note_here().map(|(text, style)| (style.underline.unwrap_or(Color::Border), text.to_string()));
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
                    crate::hover::over(id, None, None, window, cx);
                }
            })
            .child(div().id("editor").size_full().overflow_y_scroll().track_scroll(&self.scroll).child(EditorElement { editor: cx.entity() }))
            .child(crate::ui::scrollbar::scrollbar(&self.scroll, theme.muted_foreground))
            .children(self.choices(cx))
            .children(said.map(|(color, message)| {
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
                    .border_color(crate::nodes::color(color, theme))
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
