//! A text field, for prompts: the `:` line, asking the model, and naming files.
//! It takes the font of where it's placed, wraps at its width (growing a line at a
//! time, or scrolling to the cursor where its height is fixed), and tells its owner
//! about Enter, Esc, ↑/↓ and Tab through [`TextFieldEvent`]s. Shift-Enter starts a
//! new line; ↑/↓ move between its lines, and past the first or last go to its owner.
//!
//! What's pasted long (more than a few lines, or a lot of text) shows as a marker,
//! `[pasted 33 lines]`, so the field stays small; [`TextField::expanded`] is the text
//! with each marker back to what was pasted.

use std::ops::Range;

use gpui::{
    App, AvailableSpace, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, GlobalElementId, KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point,
    SharedString, Style, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, WrappedLine, actions, div, fill, point, prelude::*, px, relative, size,
};

use crate::theme::theme;

mod dictate;

actions!(
    text_field,
    [
        Backspace,
        Delete,
        DeleteWord,
        DeleteToStart,
        Left,
        Right,
        WordLeft,
        WordRight,
        SelectLeft,
        SelectRight,
        SelectWordLeft,
        SelectWordRight,
        SelectHome,
        SelectEnd,
        SelectAll,
        Home,
        End,
        Paste,
        Cut,
        Copy,
        Submit,
        SubmitNow,
        SubmitLater,
        Cancel,
        Newline,
        SelectUp,
        SelectDown,
        Up,
        Down,
        FastUp,
        FastDown,
        Complete,
        CompleteBack,
        Listen,
        ListenVerbatim,
        Undo
    ]
);

pub fn bind_keys(cx: &mut App) {
    let ctx = Some("TextField");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, ctx),
        KeyBinding::new("delete", Delete, ctx),
        KeyBinding::new("alt-backspace", DeleteWord, ctx),
        KeyBinding::new("cmd-backspace", DeleteToStart, ctx),
        KeyBinding::new("left", Left, ctx),
        KeyBinding::new("right", Right, ctx),
        KeyBinding::new("alt-left", WordLeft, ctx),
        KeyBinding::new("alt-right", WordRight, ctx),
        KeyBinding::new("shift-left", SelectLeft, ctx),
        KeyBinding::new("shift-right", SelectRight, ctx),
        KeyBinding::new("alt-shift-left", SelectWordLeft, ctx),
        KeyBinding::new("alt-shift-right", SelectWordRight, ctx),
        KeyBinding::new("cmd-shift-left", SelectHome, ctx),
        KeyBinding::new("cmd-shift-right", SelectEnd, ctx),
        KeyBinding::new("shift-home", SelectHome, ctx),
        KeyBinding::new("shift-end", SelectEnd, ctx),
        KeyBinding::new("cmd-a", SelectAll, ctx),
        KeyBinding::new("cmd-v", Paste, ctx),
        KeyBinding::new("cmd-c", Copy, ctx),
        KeyBinding::new("cmd-x", Cut, ctx),
        KeyBinding::new("home", Home, ctx),
        KeyBinding::new("cmd-left", Home, ctx),
        KeyBinding::new("end", End, ctx),
        KeyBinding::new("cmd-right", End, ctx),
        KeyBinding::new("ctrl-e", End, ctx),
        KeyBinding::new("enter", Submit, ctx),
        KeyBinding::new("cmd-enter", SubmitNow, ctx),
        KeyBinding::new("alt-enter", SubmitLater, ctx),
        KeyBinding::new("shift-enter", Newline, ctx),
        KeyBinding::new("shift-up", SelectUp, ctx),
        KeyBinding::new("shift-down", SelectDown, ctx),
        KeyBinding::new("escape", Cancel, ctx),
        KeyBinding::new("up", Up, ctx),
        KeyBinding::new("down", Down, ctx),
        KeyBinding::new("ctrl-k", Up, ctx),
        KeyBinding::new("ctrl-j", Down, ctx),
        KeyBinding::new("ctrl-u", FastUp, ctx),
        KeyBinding::new("ctrl-d", FastDown, ctx),
        KeyBinding::new("tab", Complete, ctx),
        KeyBinding::new("shift-tab", CompleteBack, ctx),
        KeyBinding::new("cmd-z", Undo, ctx),
    ]);
    let (listen, verbatim) = dictate::keys();
    let dictation: Vec<KeyBinding> =
        [crate::screen::binding(&listen, Listen, ctx, cx), crate::screen::binding(&verbatim, ListenVerbatim, ctx, cx)].into_iter().flatten().collect();
    cx.bind_keys(dictation);
    // On a Mac Ctrl+A goes to the start, as in Emacs. Elsewhere it's select all (`cmd-a` above),
    // and a later binding of it here would win over that.
    if cfg!(target_os = "macos") {
        cx.bind_keys([KeyBinding::new("ctrl-a", Home, ctx)]);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextFieldEvent {
    Submit,
    /// Cmd-Enter.
    SubmitNow,
    /// Option-Enter.
    SubmitLater,
    Cancel,
    Up,
    Down,
    FastUp,
    FastDown,
    Complete,
    CompleteBack,
    Changed,
}

pub struct TextField {
    focus: FocusHandle,
    text: String,
    placeholder: SharedString,
    selected: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    /// As last drawn: the text's lines, and where their top left was.
    last_layout: Option<(Lines, Point<Pixels>)>,
    selecting: bool,
    word_picked: Option<Range<usize>>,
    /// What long pastes are shown as, and what they were.
    pastes: Vec<(String, String)>,
    dictation: dictate::Dictation,
}

/// Pasted text this long shows as a marker.
const LONG_LINES: usize = 3;
const LONG_CHARS: usize = 240;

/// How long `text` is, if it's long enough to show as a marker: `33 lines`, `1240 chars`.
fn long(text: &str) -> Option<String> {
    let (lines, chars) = (text.trim_end().lines().count(), text.chars().count());
    if lines <= LONG_LINES && chars <= LONG_CHARS {
        return None;
    }
    Some(if lines > 1 { format!("{lines} lines") } else { format!("{chars} chars") })
}

/// `text` with each marker back to what was pasted.
fn expand(text: &str, pastes: &[(String, String)]) -> String {
    pastes.iter().fold(text.to_string(), |text, (marker, pasted)| text.replacen(marker, pasted, 1))
}

impl EventEmitter<TextFieldEvent> for TextField {}

impl Focusable for TextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextField {
    pub fn new(text: impl Into<String>, placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        let text = text.into();
        let end = text.len();
        Self {
            focus: cx.focus_handle(),
            text,
            placeholder: placeholder.into(),
            selected: end..end,
            reversed: false,
            marked: None,
            last_layout: None,
            selecting: false,
            word_picked: None,
            pastes: vec![],
            dictation: Default::default(),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The text, with what long pastes are shown as back to what they were: what's sent.
    pub fn expanded(&self) -> String {
        expand(&self.text, &self.pastes)
    }

    /// `text` as it's put in: as it is, or if it's long, a marker for it.
    fn shown(&mut self, text: &str) -> String {
        let Some(size) = long(text) else { return text.replace("\r\n", "\n") };
        // Two of the same size: told apart.
        let same = self.pastes.iter().filter(|(marker, _)| marker.starts_with(&format!("[pasted {size}"))).count();
        let marker = if same == 0 { format!("[pasted {size}]") } else { format!("[pasted {size} #{}]", same + 1) };
        self.pastes.push((marker.clone(), text.to_string()));
        marker
    }

    /// Replace the text, with the cursor at the end.
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.text = text.into();
        if self.text.is_empty() {
            self.pastes.clear();
            self.forget_dictation();
        }
        self.selected = self.text.len()..self.text.len();
        self.marked = None;
        cx.notify();
    }

    /// Put `text` in where the cursor is (over what's selected), apart from what's beside it.
    pub fn insert(&mut self, text: &str, cx: &mut Context<Self>) {
        let range = self.selected.clone();
        let before = self.text[..range.start].chars().next_back().is_some_and(|c| !c.is_whitespace());
        let after = self.text[range.end..].chars().next().is_some_and(|c| !c.is_whitespace());
        let shown = self.shown(text.trim());
        let text = format!("{}{}{}", if before { " " } else { "" }, shown, if after { " " } else { "" });
        self.replace(range, &text, cx);
    }

    /// `text` where the cursor is, as if typed.
    pub fn type_in(&mut self, text: &str, cx: &mut Context<Self>) {
        self.replace(self.selected.clone(), text, cx);
    }

    pub fn set_placeholder(&mut self, placeholder: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.placeholder = placeholder.into();
        cx.notify();
    }

    fn cursor(&self) -> usize {
        if self.reversed { self.selected.start } else { self.selected.end }
    }

    fn move_to(&mut self, at: usize, cx: &mut Context<Self>) {
        self.selected = at..at;
        self.reversed = false;
        cx.notify();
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
        cx.notify();
    }

    fn prev(&self, at: usize) -> usize {
        self.text[..at].char_indices().next_back().map_or(0, |(i, _)| i)
    }

    fn next(&self, at: usize) -> usize {
        self.text[at..].chars().next().map_or(at, |c| at + c.len_utf8())
    }

    fn word_start(&self, at: usize) -> usize {
        super::word_start(&self.text, at)
    }

    fn word_end(&self, at: usize) -> usize {
        super::word_end(&self.text, at)
    }

    fn replace(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        self.text.replace_range(range.clone(), text);
        let at = range.start + text.len();
        self.selected = at..at;
        self.reversed = false;
        self.marked = None;
        cx.emit(TextFieldEvent::Changed);
        cx.notify();
    }

    fn delete_to(&mut self, to: usize, cx: &mut Context<Self>) {
        let at = self.cursor();
        let range = if !self.selected.is_empty() { self.selected.clone() } else { at.min(to)..at.max(to) };
        self.replace(range, "", cx);
    }

    fn go(&mut self, to: usize, back: bool, cx: &mut Context<Self>) {
        let to = match self.selected.clone() {
            sel if sel.is_empty() => to,
            sel if back => sel.start,
            sel => sel.end,
        };
        self.move_to(to, cx);
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let range = self.selected.clone();
            let shown = self.shown(&text);
            self.replace(range, &shown, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.text[self.selected.clone()].to_string()));
        } else {
            // Nothing selected here: what's selected in a reply.
            crate::pick::copy(cx);
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        self.copy(&Copy, window, cx);
        if !self.selected.is_empty() {
            let range = self.selected.clone();
            self.replace(range, "", cx);
        }
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.selecting = true;
        let at = self.index_for_mouse(event.position);
        self.word_picked = None;
        match event.click_count {
            _ if event.modifiers.shift => self.select_to(at, cx),
            1 => self.move_to(at, cx),
            2 => {
                let word = super::word_at(&self.text, at);
                (self.selected, self.reversed) = (word.clone(), false);
                self.word_picked = Some(word);
                cx.notify();
            }
            _ => {
                self.selecting = false;
                (self.selected, self.reversed) = (0..self.text.len(), false);
                cx.notify();
            }
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            let at = self.index_for_mouse(event.position);
            match &self.word_picked {
                Some(first) => {
                    let word = super::word_at(&self.text, at);
                    self.reversed = word.start < first.start;
                    self.selected = first.start.min(word.start)..first.end.max(word.end);
                    cx.notify();
                }
                None => self.select_to(at, cx),
            }
        }
    }

    fn index_for_mouse(&self, position: Point<Pixels>) -> usize {
        let Some((lines, origin)) = self.last_layout.as_ref().filter(|_| !self.text.is_empty()) else { return 0 };
        lines.closest(position - *origin).min(self.text.len())
    }

    /// Where byte `at` is drawn, as of the last time: the top of its line.
    fn position_of(&self, at: usize) -> Option<Point<Pixels>> {
        let (lines, origin) = self.last_layout.as_ref()?;
        Some(*origin + lines.position(at)?)
    }

    /// The cursor a row up or down, if there's a row there; else the owner's told.
    fn row(&mut self, down: bool, select: bool, cx: &mut Context<Self>) {
        let at = self.cursor();
        let moved = self.last_layout.as_ref().filter(|_| !self.text.is_empty()).and_then(|(lines, _)| {
            let here = lines.position(at)?;
            let y = if down { here.y + lines.line_height * 1.5 } else { here.y - lines.line_height * 0.5 };
            (y >= px(0.) && y < lines.height()).then(|| lines.closest(point(here.x, y)).min(self.text.len()))
        });
        match (moved, select) {
            (Some(to), true) => self.select_to(to, cx),
            (Some(to), false) => self.move_to(to, cx),
            (None, true) => self.select_to(if down { self.text.len() } else { 0 }, cx),
            (None, false) => cx.emit(if down { TextFieldEvent::Down } else { TextFieldEvent::Up }),
        }
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        super::from_utf16(&self.text, offset)
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        super::to_utf16(&self.text, offset)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }
}

impl EntityInputHandler for TextField {
    fn text_for_range(&mut self, range: Range<usize>, actual: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let range = self.range_from_utf16(&range);
        actual.replace(self.range_to_utf16(&range));
        Some(self.text[range].to_string())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.range_to_utf16(&self.selected), reversed: self.reversed })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        let range = range.as_ref().map(|r| self.range_from_utf16(r)).or(self.marked.clone()).unwrap_or(self.selected.clone());
        self.replace(range, text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        new_selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.as_ref().map(|r| self.range_from_utf16(r)).or(self.marked.clone()).unwrap_or(self.selected.clone());
        self.text.replace_range(range.clone(), text);
        self.marked = (!text.is_empty()).then(|| range.start..range.start + text.len());
        // The selection is in the composed `text`, in UTF-16 units.
        let in_text = |units: usize| {
            let mut counted = 0;
            for (i, c) in text.char_indices() {
                if counted >= units {
                    return i;
                }
                counted += c.len_utf16();
            }
            text.len()
        };
        self.selected = new_selected
            .map(|r| range.start + in_text(r.start)..range.start + in_text(r.end))
            .unwrap_or_else(|| range.start + text.len()..range.start + text.len());
        cx.emit(TextFieldEvent::Changed);
        cx.notify();
    }

    fn bounds_for_range(&mut self, range: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range);
        let line_height = self.last_layout.as_ref()?.0.line_height;
        let (from, to) = (self.position_of(range.start)?, self.position_of(range.end)?);
        Some(Bounds::from_corners(from, point(if to.y > from.y { from.x } else { to.x }, from.y + line_height)))
    }

    fn character_index_for_point(&mut self, point: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let (lines, origin) = self.last_layout.as_ref()?;
        let index = lines.index(point - *origin)?;
        Some(self.offset_to_utf16(index))
    }
}

impl Render for TextField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .key_context("TextField")
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(|f, _: &Backspace, _, cx| f.delete_to(f.prev(f.cursor()), cx)))
            .on_action(cx.listener(|f, _: &Delete, _, cx| f.delete_to(f.next(f.cursor()), cx)))
            .on_action(cx.listener(|f, _: &DeleteWord, _, cx| f.delete_to(f.word_start(f.cursor()), cx)))
            .on_action(cx.listener(|f, _: &DeleteToStart, _, cx| f.delete_to(0, cx)))
            .on_action(cx.listener(|f, _: &Left, _, cx| f.go(f.prev(f.cursor()), true, cx)))
            .on_action(cx.listener(|f, _: &Right, _, cx| f.go(f.next(f.cursor()), false, cx)))
            .on_action(cx.listener(|f, _: &WordLeft, _, cx| f.move_to(f.word_start(f.cursor()), cx)))
            .on_action(cx.listener(|f, _: &WordRight, _, cx| f.move_to(f.word_end(f.cursor()), cx)))
            .on_action(cx.listener(|f, _: &Home, _, cx| f.move_to(0, cx)))
            .on_action(cx.listener(|f, _: &End, _, cx| f.move_to(f.text.len(), cx)))
            .on_action(cx.listener(|f, _: &SelectLeft, _, cx| f.select_to(f.prev(f.cursor()), cx)))
            .on_action(cx.listener(|f, _: &SelectRight, _, cx| f.select_to(f.next(f.cursor()), cx)))
            .on_action(cx.listener(|f, _: &SelectWordLeft, _, cx| f.select_to(f.word_start(f.cursor()), cx)))
            .on_action(cx.listener(|f, _: &SelectWordRight, _, cx| f.select_to(f.word_end(f.cursor()), cx)))
            .on_action(cx.listener(|f, _: &SelectHome, _, cx| f.select_to(0, cx)))
            .on_action(cx.listener(|f, _: &SelectEnd, _, cx| f.select_to(f.text.len(), cx)))
            .on_action(cx.listener(|f, _: &SelectAll, _, cx| {
                (f.selected, f.reversed) = (0..f.text.len(), false);
                cx.notify();
            }))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(|_, _: &Submit, _, cx| cx.emit(TextFieldEvent::Submit)))
            .on_action(cx.listener(|_, _: &SubmitNow, _, cx| cx.emit(TextFieldEvent::SubmitNow)))
            .on_action(cx.listener(|_, _: &SubmitLater, _, cx| cx.emit(TextFieldEvent::SubmitLater)))
            .on_action(cx.listener(|f, _: &Cancel, _, cx| {
                if !f.cancel_listening(cx) {
                    cx.emit(TextFieldEvent::Cancel)
                }
            }))
            .on_action(cx.listener(|f, _: &Listen, _, cx| f.listen_pressed(false, cx)))
            .on_action(cx.listener(|f, _: &ListenVerbatim, _, cx| f.listen_pressed(true, cx)))
            .on_action(cx.listener(|f, _: &Undo, _, cx| f.undo_dictation(cx)))
            .on_key_up(cx.listener(|f, event, _, cx| f.listen_key_up(event, cx)))
            .on_modifiers_changed(cx.listener(|f, event, _, cx| f.listen_modifiers(event, cx)))
            .on_action(cx.listener(|f, _: &Newline, _, cx| f.type_in("\n", cx)))
            .on_action(cx.listener(|f, _: &Up, _, cx| f.row(false, false, cx)))
            .on_action(cx.listener(|f, _: &SelectUp, _, cx| f.row(false, true, cx)))
            .on_action(cx.listener(|f, _: &SelectDown, _, cx| f.row(true, true, cx)))
            .on_action(cx.listener(|f, _: &Down, _, cx| f.row(true, false, cx)))
            .on_action(cx.listener(|_, _: &FastUp, _, cx| cx.emit(TextFieldEvent::FastUp)))
            .on_action(cx.listener(|_, _: &FastDown, _, cx| cx.emit(TextFieldEvent::FastDown)))
            .on_action(cx.listener(|_, _: &Complete, _, cx| cx.emit(TextFieldEvent::Complete)))
            .on_action(cx.listener(|_, _: &CompleteBack, _, cx| cx.emit(TextFieldEvent::CompleteBack)))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .w_full()
            .child(TextFieldElement { field: cx.entity() })
            .children(self.dictation.status.clone().map(|status| {
                let level = self.dictation.level().map(|l| "●".repeat(1 + ((l * 60.0).sqrt() * 2.0).min(4.0) as usize));
                let shown = match level {
                    Some(level) => format!("{level} {status}"),
                    None => status,
                };
                div().text_color(theme(cx).muted_foreground).child(shown)
            }))
    }
}

struct TextFieldElement {
    field: Entity<TextField>,
}

/// The text's lines (one per paragraph, each wrapped), each with where it starts in the text
/// and how far down it's drawn.
#[derive(Clone)]
struct Lines {
    lines: Vec<(usize, std::rc::Rc<WrappedLine>, Pixels)>,
    line_height: Pixels,
}

impl Lines {
    fn new(shaped: impl IntoIterator<Item = WrappedLine>, line_height: Pixels) -> Self {
        let (mut start, mut y, mut lines) = (0, px(0.), vec![]);
        for line in shaped {
            let (len, rows) = (line.len(), line.wrap_boundaries().len() + 1);
            lines.push((start, std::rc::Rc::new(line), y));
            start += len + 1;
            y += line_height * rows as f32;
        }
        Self { lines, line_height }
    }

    fn rows(&self) -> usize {
        self.lines.iter().map(|(_, line, _)| line.wrap_boundaries().len() + 1).sum::<usize>().max(1)
    }

    fn height(&self) -> Pixels {
        self.line_height * self.rows() as f32
    }

    fn ascent_descent(&self) -> Pixels {
        self.lines.first().map_or(px(0.), |(_, line, _)| line.unwrapped_layout.ascent + line.unwrapped_layout.descent)
    }

    /// The line `at` is in.
    fn holding(&self, at: usize) -> Option<&(usize, std::rc::Rc<WrappedLine>, Pixels)> {
        self.lines.iter().rev().find(|(start, _, _)| *start <= at)
    }

    /// The line drawn at height `y`, the first or last past them.
    fn at_height(&self, y: Pixels) -> Option<&(usize, std::rc::Rc<WrappedLine>, Pixels)> {
        self.lines.iter().rev().find(|(_, _, top)| *top <= y).or(self.lines.first())
    }

    fn position(&self, at: usize) -> Option<Point<Pixels>> {
        let (start, line, y) = self.holding(at)?;
        Some(line.position_for_index(at - start, self.line_height)? + point(px(0.), *y))
    }

    fn closest(&self, local: Point<Pixels>) -> usize {
        let local = point(local.x.max(px(0.)), local.y.clamp(px(0.), self.height() - px(1.)));
        let Some((start, line, y)) = self.at_height(local.y) else { return 0 };
        let rows = line.wrap_boundaries().len() + 1;
        let inside = point(local.x, (local.y - *y).min(self.line_height * rows as f32 - px(1.)));
        start + line.closest_index_for_position(inside, self.line_height).unwrap_or_else(|at| at)
    }

    fn index(&self, local: Point<Pixels>) -> Option<usize> {
        let (start, line, y) = self.at_height(local.y)?;
        Some(start + line.index_for_position(local - point(px(0.), *y), self.line_height).ok()?)
    }
}

struct Prepainted {
    lines: Lines,
    /// Where the first line is drawn: up from the top, to keep the cursor in a short field.
    origin: Point<Pixels>,
    cursor: Option<PaintQuad>,
    selection: Vec<PaintQuad>,
}

/// What the field shows, in what runs: its text or the placeholder, with what's being
/// composed underlined.
fn shown(field: &TextField, window: &Window, cx: &App) -> (SharedString, Vec<TextRun>, Pixels) {
    let style = window.text_style();
    let (shown, color) = if field.text.is_empty() { (field.placeholder.clone(), theme(cx).muted_foreground) } else { (field.text.clone().into(), style.color) };
    let run = TextRun { len: shown.len(), font: style.font(), color, background_color: None, underline: None, strikethrough: None };
    let heard = field.dictation.heard();
    let (marked, marked_color) = match (field.marked.clone(), heard) {
        (Some(marked), _) => (Some(marked), color),
        (None, Some(heard)) if heard.end <= field.text.len() => (Some(heard), theme(cx).muted_foreground),
        _ => (None, color),
    };
    let runs = match marked.as_ref().filter(|_| !field.text.is_empty()) {
        Some(marked) => [
            TextRun { len: marked.start, ..run.clone() },
            TextRun {
                len: marked.len(),
                color: marked_color,
                underline: Some(UnderlineStyle { color: Some(marked_color), thickness: px(1.), wavy: false }),
                ..run.clone()
            },
            TextRun { len: shown.len() - marked.end, ..run },
        ]
        .into_iter()
        .filter(|r| r.len > 0)
        .collect(),
        None => vec![run],
    };
    (shown, runs, style.font_size.to_pixels(window.rem_size()))
}

fn shape(shown: SharedString, runs: &[TextRun], font_size: Pixels, width: Pixels, line_height: Pixels, window: &Window) -> Lines {
    Lines::new(window.text_system().shape_text(shown, font_size, runs, Some(width), None).ok().into_iter().flatten(), line_height)
}

impl Element for TextFieldElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepainted;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let (shown, runs, font_size) = shown(self.field.read(cx), window, cx);
        let line_height = window.line_height();
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let layout = window.request_measured_layout(style, move |known, available, window, _| {
            let width = known.width.or(match available.width {
                AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            let rows = width.map_or(1, |width| shape(shown.clone(), &runs, font_size, width, line_height, window).rows());
            let height = line_height * rows as f32;
            // Where its height is fixed, it scrolls instead.
            let room = match available.height {
                AvailableSpace::Definite(room) => room.max(line_height),
                _ => height,
            };
            size(width.unwrap_or_default(), height.min(room))
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Prepainted {
        let field = self.field.read(cx);
        let theme = theme(cx);
        let line_height = window.line_height();
        let (shown, runs, font_size) = shown(field, window, cx);
        let lines = shape(shown, &runs, font_size, bounds.size.width, line_height, window);
        let at = |index: usize| lines.position(index).unwrap_or_default();
        let cursor = if field.text.is_empty() { point(px(0.), px(0.)) } else { at(field.cursor()) };
        let scroll = (cursor.y + line_height - bounds.size.height).max(px(0.));
        let origin = bounds.origin - point(px(0.), scroll);
        let (cursor, selection) = if field.selected.is_empty() {
            let glyphs = lines.ascent_descent();
            let height = if glyphs > px(0.) { glyphs } else { font_size * 1.2 }.min(line_height);
            let caret = point(cursor.x, cursor.y + (line_height - height) / 2.);
            (Some(fill(Bounds::new(origin + caret, size(px(2.), height)), theme.cursor_insert)), vec![])
        } else {
            let (from, to) = (at(field.selected.start), at(field.selected.end));
            let rows = ((to.y - from.y) / line_height).round() as usize;
            let quads = (0..=rows).map(|row| {
                let y = from.y + line_height * row as f32;
                let left = if row == 0 { from.x } else { px(0.) };
                let right = if row == rows { to.x } else { bounds.size.width };
                fill(Bounds::from_corners(origin + point(left, y), origin + point(right, y + line_height)), theme.selection)
            });
            (None, quads.collect())
        };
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
        let focus = self.field.read(cx).focus.clone();
        let line_height = window.line_height();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.field.clone()), cx);
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            for quad in prepainted.selection.drain(..) {
                window.paint_quad(quad);
            }
            for (_, line, y) in &prepainted.lines.lines {
                line.paint(prepainted.origin + point(px(0.), *y), line_height, TextAlign::Left, None, window, cx).ok();
            }
            if focus.is_focused(window)
                && let Some(cursor) = prepainted.cursor.take()
            {
                window.paint_quad(cursor);
            }
        });
        let layout = (prepainted.lines.clone(), prepainted.origin);
        self.field.update(cx, |field, _| field.last_layout = Some(layout));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_double_click_takes_the_word_or_run_there() {
        let text = "fix my_file.rs  né";
        let at = |at| &text[super::super::word_at(text, at)];
        assert_eq!((at(0), at(3), at(5)), ("fix", "fix", "my_file"));
        assert_eq!((at(11), at(12), at(15)), ("my_file", "rs", "  "));
        assert_eq!((at(text.len()), super::super::word_at("", 0)), ("né", 0..0));
    }

    #[test]
    fn long_pastes_show_as_markers_and_are_sent_whole() {
        assert_eq!(long("one\ntwo\nthree"), None, "a few lines go in as they are");
        let code = (1..=33).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
        assert_eq!(long(&code).as_deref(), Some("33 lines"));
        assert_eq!(long(&"x".repeat(1240)).as_deref(), Some("1240 chars"));
        let pastes = vec![("[pasted 33 lines]".to_string(), code.clone())];
        assert_eq!(expand("look at [pasted 33 lines] please", &pastes), format!("look at {code} please"));
    }
}
