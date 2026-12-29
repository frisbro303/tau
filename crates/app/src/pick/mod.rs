//! Selecting text in the typeset replies, as on a web page: drag across it (from one block
//! into the next, and from reply to reply), double-click a word, triple-click a line,
//! What's selected is copied as the mouse comes up (⌘C copies it too), and "Copied" shows
//! there for a moment. Selected with shift held, or with shift tapped once it is, it goes into the prompt instead, where the
//! cursor is: a quick way to quote the agent back to itself. A block is a picture, so this is drawn over it:
//! where its glyphs are ([`Glyph`]s, from the typesetter) says what's under the mouse and
//! what to highlight. A click on a link opens it, if it's a web page; one to `tau-press:<what>`
//! presses `what` in the plugin that drew it, and if it goes on with U+001F and Typst after
//! it, that's shown as the mouse rests on it.
//!
//! Blocks are known by numbers that grow down the conversation, so a selection is from
//! a place in one to a place in another, and takes in the ones between. Each says where
//! it is when it's painted, so a drag knows which block the mouse is over.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui::{
    App, Bounds, ClipboardItem, CursorStyle, DispatchPhase, Hsla, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ScrollEvent, Window, canvas, fill, point, prelude::*, px, size,
};

use crate::typeset::{Glyph, Link};

mod glyphs;
mod overlay;
#[cfg(test)]
mod tests;

use glyphs::{place, text_of};
pub use overlay::overlay;

/// A place in the conversation's text: a block, and a place between its glyphs (0 is before the first).
type Place = (u64, usize);

#[derive(Default)]
struct State {
    /// Every block's glyphs, by number: what's copied, even of blocks scrolled away.
    glyphs: BTreeMap<u64, Arc<Vec<Glyph>>>,
    /// Where each block was painted this frame.
    painted: BTreeMap<u64, Bounds<Pixels>>,
    /// The selection: from the anchor to the head.
    anchor: Option<Place>,
    head: Place,
    dragging: bool,
    /// Where the mouse went down: a click (not a drag) on a link opens it.
    down_at: Option<Point<Pixels>>,
    /// Shift was held: what's selected goes into the prompt, not onto the clipboard.
    into_prompt: bool,
    /// The link the mouse is on: its block and where it goes.
    on_link: Option<(u64, String)>,
}

impl State {
    /// The selection, in order, if there's any.
    fn range(&self) -> Option<(Place, Place)> {
        let anchor = self.anchor?;
        let (from, to) = if anchor <= self.head { (anchor, self.head) } else { (self.head, anchor) };
        (from != to).then_some((from, to))
    }

    /// The selected text, if there's any: blocks apart by a blank line.
    fn selected(&self) -> Option<String> {
        let ((a, _), (b, _)) = self.range()?;
        let parts: Vec<String> = self
            .glyphs
            .range(a..=b)
            .filter_map(|(&id, glyphs)| self.chosen(id, glyphs.len()).map(|(from, to)| text_of(&glyphs[from..to])))
            .filter(|t| !t.is_empty())
            .collect();
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    }

    /// What's selected of block `id`.
    fn chosen(&self, id: u64, len: usize) -> Option<(usize, usize)> {
        let ((a, i), (b, j)) = self.range()?;
        if id < a || id > b {
            return None;
        }
        let (from, to) = (if id == a { i } else { 0 }, if id == b { j.min(len) } else { len });
        (from < to).then_some((from, to))
    }

    /// The mouse came up at `at`, as block `id` hears it: whether it was a click there,
    /// whether the selection ends there, and whether that goes into the prompt. Every
    /// block hears it; only the one the selection ends in answers, and ends the drag.
    fn release(&mut self, id: u64, at: Point<Pixels>) -> (bool, bool, bool) {
        let ours = self.head.0 == id && self.anchor.is_some();
        let was = ours && std::mem::replace(&mut self.dragging, false);
        let still = self.down_at.is_some_and(|d| (d.x - at.x).abs() < px(3.) && (d.y - at.y).abs() < px(3.));
        (was && still && self.range().is_none(), ours && self.range().is_some(), self.into_prompt)
    }

    /// The place nearest `at` (in the window): in the block it's over, or the nearest painted.
    fn place_at(&self, at: Point<Pixels>) -> Option<Place> {
        let away = |b: &Bounds<Pixels>| {
            let dy = if at.y < b.top() {
                b.top() - at.y
            } else if at.y > b.bottom() {
                at.y - b.bottom()
            } else {
                px(0.)
            };
            f32::from(dy)
        };
        let (&id, bounds) = self.painted.iter().min_by(|a, b| away(a.1).total_cmp(&away(b.1)))?;
        let glyphs = self.glyphs.get(&id)?;
        // Above a block, its start; below, its end.
        let place = if at.y < bounds.top() {
            0
        } else if at.y > bounds.bottom() {
            glyphs.len()
        } else {
            place(glyphs, point(f32::from(at.x - bounds.origin.x), f32::from(at.y - bounds.origin.y)))
        };
        Some((id, place))
    }
}

#[derive(Default)]
struct Pick {
    state: State,
    /// What was done with a selection, and when: it's said there for a moment.
    notice: Option<(Instant, &'static str)>,
    /// What puts text into the prompt: the conversation's.
    into_prompt: Option<Rc<IntoPrompt>>,
    /// The modifiers held, and whether shift alone went down since a key was typed.
    shift: (gpui::Modifiers, bool),
}

impl gpui::Global for Pick {}

fn pick(cx: &mut App) -> &mut Pick {
    cx.default_global::<Pick>()
}

fn state(cx: &mut App) -> &mut State {
    &mut pick(cx).state
}

pub fn keyed(cx: &mut App) {
    pick(cx).shift.1 = false;
}

fn tap(was: gpui::Modifiers, tapping: bool, now: gpui::Modifiers) -> (bool, bool) {
    let shift = gpui::Modifiers { shift: true, ..gpui::Modifiers::none() };
    (now == shift && was == gpui::Modifiers::none(), tapping && was == shift && now == gpui::Modifiers::none())
}

pub fn modifiers(now: gpui::Modifiers, window: &mut gpui::Window, cx: &mut App) {
    let (was, tapping) = pick(cx).shift;
    let (starts, tapped) = tap(was, tapping, now);
    pick(cx).shift = (now, starts);
    if tapped && let Some(what) = put_selected(window, cx) {
        said(what, window, cx);
    }
}

fn put_selected(window: &mut gpui::Window, cx: &mut App) -> Option<&'static str> {
    let text = selected(cx)?;
    clear(cx);
    let put = pick(cx).into_prompt.clone()?;
    put(text, window, cx);
    Some("Added to prompt")
}

fn said(what: &'static str, window: &mut gpui::Window, cx: &mut App) {
    pick(cx).notice = Some((Instant::now(), what));
    window.refresh();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(NOTICE_FOR).await;
        cx.update(|cx| cx.refresh_windows());
    })
    .detach();
}

/// What puts text into the prompt.
type IntoPrompt = dyn Fn(String, &mut gpui::Window, &mut App);

/// How long the notice shows.
const NOTICE_FOR: std::time::Duration = std::time::Duration::from_millis(1400);

pub fn notice(cx: &App) -> Option<&'static str> {
    cx.try_global::<Pick>()?.notice.filter(|(when, ..)| when.elapsed() < NOTICE_FOR).map(|(_, what)| what)
}

/// What a selection made with shift held goes to.
pub fn on_into_prompt(put: impl Fn(String, &mut gpui::Window, &mut App) + 'static, cx: &mut App) {
    pick(cx).into_prompt = Some(Rc::new(put));
}

/// A new frame: where blocks were painted before is gone.
pub fn frame(cx: &mut App) {
    state(cx).painted.clear();
}

/// Nothing selected any more. Whether something was.
pub fn clear(cx: &mut App) -> bool {
    let s = state(cx);
    let had = s.range().is_some();
    s.anchor = None;
    s.dragging = false;
    had
}

/// Forget every block's glyphs: the conversation's started over.
pub fn forget(cx: &mut App) {
    *state(cx) = State::default();
}

/// The selected text, if there's any: blocks apart by a blank line.
pub fn selected(cx: &App) -> Option<String> {
    cx.try_global::<Pick>()?.state.selected()
}

/// The selected text onto the clipboard. Whether there was any.
pub fn copy(cx: &mut App) -> bool {
    match selected(cx) {
        Some(text) => {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            true
        }
        None => false,
    }
}

pub const PRESS: &str = "tau-press:";

/// What a `tau-press:` link does: presses what it says in the plugin whose block it's in.
pub type Press = std::rc::Rc<dyn Fn(String, &mut gpui::Window, &mut App)>;

/// What tells the plugin whose block it is what's asked of it: what a word is, say.
pub type Ask = crate::hover::Ask;
