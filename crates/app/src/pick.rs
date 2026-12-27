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

/// `glyphs`' text: a line break between lines (but where a line was wrapped, at a space,
/// just that space), and a space where there's a gap.
fn text_of(glyphs: &[Glyph]) -> String {
    let mut out = String::new();
    let mut before: Option<&Glyph> = None;
    for g in glyphs {
        if let Some(b) = before {
            if g.line != b.line {
                if !out.ends_with(' ') {
                    out.push('\n');
                }
            } else if g.x - (b.x + b.w) > g.h * 0.2 && !out.ends_with(' ') && !g.text.starts_with(' ') {
                out.push(' ');
            }
        }
        out.push_str(&g.text);
        before = Some(g);
    }
    out
}

/// The place between glyphs nearest `at` (in the page's pixels): on the line it's on, or the nearest.
fn place(glyphs: &[Glyph], at: Point<f32>) -> usize {
    let Some(line) = glyphs.iter().min_by(|a, b| distance_y(a, at.y).total_cmp(&distance_y(b, at.y))).map(|g| g.line) else {
        return 0;
    };
    let on_line = glyphs.iter().enumerate().filter(|(_, g)| g.line == line);
    let mut last = 0;
    for (i, g) in on_line {
        if at.x < g.x + g.w / 2. {
            return i;
        }
        last = i + 1;
    }
    last
}

fn distance_y(g: &Glyph, y: f32) -> f32 {
    if y < g.y {
        g.y - y
    } else if y > g.y + g.h {
        y - (g.y + g.h)
    } else {
        0.
    }
}

/// The word around place `i`: glyphs that aren't spaces, or punctuation, on its line.
fn word(glyphs: &[Glyph], i: usize) -> (usize, usize) {
    let i = i.min(glyphs.len().saturating_sub(1));
    let Some(line) = glyphs.get(i).map(|g| g.line) else { return (0, 0) };
    let is_word = |g: &Glyph| g.line == line && g.text.chars().all(crate::ui::is_word) && !g.text.is_empty();
    if !is_word(&glyphs[i]) {
        return (i, i + 1);
    }
    let start = (0..i).rev().take_while(|&j| is_word(&glyphs[j])).last().unwrap_or(i);
    let end = (i..glyphs.len()).take_while(|&j| is_word(&glyphs[j])).last().map_or(i, |j| j + 1);
    (start, end)
}

/// The line around place `i`.
fn line(glyphs: &[Glyph], i: usize) -> (usize, usize) {
    let Some(line) = glyphs.get(i.min(glyphs.len().saturating_sub(1))).map(|g| g.line) else { return (0, 0) };
    let start = glyphs.iter().position(|g| g.line == line).unwrap_or(0);
    let end = glyphs.iter().rposition(|g| g.line == line).map_or(start, |j| j + 1);
    (start, end)
}

/// The word in code at `at` (in the page's pixels), if it's in a line linked to its file:
/// the word, its line and file, about where in the line it starts, and its box.
fn code_word(glyphs: &[Glyph], links: &[Link], at: Point<f32>) -> Option<(crate::hover::Target, (f32, f32, f32, f32))> {
    let inside = |x: f32, y: f32, w: f32, h: f32| at.x >= x && at.x <= x + w && at.y >= y && at.y <= y + h;
    let (link, anchor) = links.iter().filter(|l| inside(l.x, l.y, l.w, l.h)).find_map(|l| Some((l, crate::hover::anchor(&l.url)?)))?;
    let i = glyphs.iter().position(|g| inside(g.x, g.y, g.w, g.h))?;
    let (from, to) = word(glyphs, i);
    let word = text_of(&glyphs[from..to]);
    if word.is_empty() || !word.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    let first = &glyphs[from];
    let start = links.iter().filter(|l| l.url == link.url).map(|l| l.x).fold(link.x, f32::min);
    let column = if first.w > 0. { ((first.x - start) / first.w).round().max(0.) as usize } else { 0 };
    let right = glyphs[to - 1].x + glyphs[to - 1].w;
    let target = match anchor {
        crate::hover::Anchor::Line(line, path) => crate::hover::Target { path: path.to_string(), line, column, word, lang: None, peek: None },
        crate::hover::Anchor::Word(lang) => crate::hover::Target { path: String::new(), line: 0, column: 0, word, lang: Some(lang.to_string()), peek: None },
    };
    Some((target, (first.x, first.y, right - first.x, first.h)))
}

/// The link at `at` that says what to show as the mouse rests on it, and its box.
fn peek_link(links: &[Link], at: Point<f32>) -> Option<(crate::hover::Target, (f32, f32, f32, f32))> {
    let link = links.iter().find(|l| at.x >= l.x && at.x <= l.x + l.w && at.y >= l.y && at.y <= l.y + l.h)?;
    let source = crate::hover::peek(&link.url)?;
    let target = crate::hover::Target { path: String::new(), line: 0, column: 0, word: String::new(), lang: None, peek: Some(source.to_string()) };
    Some((target, (link.x, link.y, link.w, link.h)))
}

pub const PRESS: &str = "tau-press:";

/// What a `tau-press:` link does: presses what it says in the plugin whose block it's in.
pub type Press = std::rc::Rc<dyn Fn(String, &mut gpui::Window, &mut App)>;

/// What's drawn over block `id`'s picture: the selection, and what makes it.
pub fn overlay(id: u64, glyphs: Arc<Vec<Glyph>>, links: Arc<Vec<Link>>, color: Hsla, press: Option<Press>) -> impl IntoElement {
    let boxes = links.clone();
    canvas(
        move |bounds, window, _| {
            let text = window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal);
            let on_links: Vec<_> = boxes.iter().map(|l| window.insert_hitbox(rect(bounds, l.x, l.y, l.w, l.h), gpui::HitboxBehavior::Normal)).collect();
            (text, Arc::new(on_links))
        },
        move |bounds, (text, on_links), window, cx| {
            let block = Overlay { id, glyphs, links, on_links, text, bounds };
            block.cursors(window);
            block.underline(color, window);
            block.selection(color, window, cx);
            block.on_link(window);
            block.select(window);
            block.hover_code(window);
            if let Some(press) = press {
                block.press(press, window);
            }
            block.drag(window);
            block.release(window);
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Block `id`'s overlay as it's painted: its glyphs and links, and where they are.
#[derive(Clone)]
struct Overlay {
    id: u64,
    glyphs: Arc<Vec<Glyph>>,
    links: Arc<Vec<Link>>,
    on_links: Arc<Vec<gpui::Hitbox>>,
    text: gpui::Hitbox,
    bounds: Bounds<Pixels>,
}

impl Overlay {
    fn local(&self, p: Point<Pixels>) -> Point<f32> {
        point(f32::from(p.x - self.bounds.origin.x), f32::from(p.y - self.bounds.origin.y))
    }

    /// An I-beam over the text, a hand over a link that's pressed.
    fn cursors(&self, window: &mut Window) {
        window.set_cursor_style(CursorStyle::IBeam, &self.text);
        for (link, hitbox) in self.links.iter().zip(self.on_links.iter()) {
            if crate::hover::anchor(&link.url).is_none() {
                window.set_cursor_style(CursorStyle::PointingHand, hitbox);
            }
        }
    }

    /// The link the mouse is on, underlined: every piece of it.
    fn underline(&self, color: Hsla, window: &mut Window) {
        let Some(url) = link_under(&self.links, &self.on_links, window) else { return };
        let ink = Hsla { a: 1., ..color };
        for link in self.links.iter().filter(|link| link.url == url) {
            window.paint_quad(fill(rect(self.bounds, link.x, link.y + link.h - 1.5, link.w, 1.), ink));
        }
    }

    /// Where it is, for a drag to find; and what's selected of it, a band a line.
    fn selection(&self, color: Hsla, window: &mut Window, cx: &mut App) {
        let s = state(cx);
        s.painted.insert(self.id, self.bounds);
        s.glyphs.insert(self.id, self.glyphs.clone());
        let Some((from, to)) = s.chosen(self.id, self.glyphs.len()) else { return };
        let selected = &self.glyphs[from..to];
        let mut at = 0;
        while at < selected.len() {
            let row = selected[at].line;
            let run: Vec<&Glyph> = selected[at..].iter().take_while(|g| g.line == row).collect();
            at += run.len();
            let (left, right) = (run[0].x, run.iter().map(|g| g.x + g.w).fold(f32::MIN, f32::max));
            let (top, bottom) = (run.iter().map(|g| g.y).fold(f32::MAX, f32::min), run.iter().map(|g| g.y + g.h).fold(f32::MIN, f32::max));
            window.paint_quad(fill(rect(self.bounds, left, top, right - left, bottom - top), color));
        }
    }

    /// The mouse moved onto a link or off one: it's drawn again, underlined or not.
    fn on_link(&self, window: &mut Window) {
        let block = self.clone();
        window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let now = link_under(&block.links, &block.on_links, window).map(|url| (block.id, url));
            let s = state(cx);
            let mine = s.on_link.as_ref().is_some_and(|(at, _)| *at == block.id);
            if (now.is_some() || mine) && s.on_link != now {
                s.on_link = now;
                window.refresh();
            }
        });
    }

    /// A press on the text starts a selection: a place, a word, or a line.
    fn select(&self, window: &mut Window) {
        let block = self.clone();
        window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || e.button != MouseButton::Left || !block.text.is_hovered(window) {
                return;
            }
            let at = place(&block.glyphs, block.local(e.position));
            let (from, to) = match e.click_count {
                1 => (at, at),
                2 => word(&block.glyphs, at),
                _ => line(&block.glyphs, at),
            };
            keyed(cx);
            let s = state(cx);
            s.anchor = Some((block.id, from));
            s.head = (block.id, to);
            s.into_prompt = e.modifiers.shift;
            s.dragging = e.click_count == 1;
            s.down_at = Some(e.position);
            window.refresh();
        });
    }

    /// The mouse resting on a word in code asks what it is.
    fn hover_code(&self, window: &mut Window) {
        if !self.links.iter().any(|link| crate::hover::anchor(&link.url).is_some() || crate::hover::peek(&link.url).is_some()) {
            return;
        }
        let block = self.clone();
        window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || e.pressed_button.is_some() {
                return;
            }
            let at = block.local(e.position);
            let on = block.text.is_hovered(window).then(|| code_word(&block.glyphs, &block.links, at).or_else(|| peek_link(&block.links, at))).flatten();
            let on = on.map(|(target, (x, y, w, h))| (target, rect(block.bounds, x, y, w, h)));
            crate::hover::over(block.id, on, window, cx);
        });
        window.on_mouse_event(move |_: &ScrollEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && crate::hover::clear(cx) {
                window.refresh();
            }
        });
    }

    /// A press on a `tau-press:` link presses what it says.
    fn press(&self, press: Press, window: &mut Window) {
        if !self.links.iter().any(|link| link.url.starts_with(PRESS)) {
            return;
        }
        let block = self.clone();
        window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || e.button != MouseButton::Left || e.modifiers.shift {
                return;
            }
            let hit = block.links.iter().zip(block.on_links.iter()).find(|(link, hitbox)| link.url.starts_with(PRESS) && hitbox.is_hovered(window));
            if let Some((link, _)) = hit {
                cx.stop_propagation();
                let what = &link.url[PRESS.len()..];
                press(what.split(crate::hover::PEEK).next().unwrap_or(what).to_string(), window, cx);
            }
        });
    }

    /// Every block hears a drag; the first to does it, for all.
    fn drag(&self, window: &mut Window) {
        window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || e.pressed_button != Some(MouseButton::Left) {
                return;
            }
            let s = state(cx);
            if !s.dragging {
                return;
            }
            let Some(head) = s.place_at(e.position) else { return };
            if std::mem::replace(&mut s.head, head) != head {
                window.refresh();
            }
        });
    }

    /// What's selected is copied as the mouse comes up (or with shift, put into the prompt),
    /// and that's said, for a moment. A click on a web link opens it.
    fn release(&self, window: &mut Window) {
        let block = self.clone();
        window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || e.button != MouseButton::Left {
                return;
            }
            let (clicked, chose, into_prompt) = state(cx).release(block.id, e.position);
            let done = match (chose, into_prompt) {
                (false, _) => None,
                (true, false) => copy(cx).then_some("Copied"),
                (true, true) => put_selected(window, cx),
            };
            if let Some(what) = done {
                said(what, window, cx);
            }
            if clicked
                && let Some(url) = link_under(&block.links, &block.on_links, window)
                && openable(&url)
            {
                cx.open_url(&url);
            }
        });
    }
}

/// Where the link the mouse is on goes, if it's one that's pressed (not code's, which is hovered).
fn link_under(links: &[Link], on_links: &[gpui::Hitbox], window: &Window) -> Option<String> {
    links.iter().zip(on_links).find(|(link, hitbox)| crate::hover::anchor(&link.url).is_none() && hitbox.is_hovered(window)).map(|(link, _)| link.url.clone())
}

fn rect(bounds: Bounds<Pixels>, x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    Bounds::new(bounds.origin + point(px(x), px(y)), size(px(w), px(h)))
}

/// Links tau opens: web pages, nothing else.
fn openable(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    (u.starts_with("https://") || u.starts_with("http://")) && !u.chars().any(|c| c.is_control() || c.is_whitespace())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(x: f32, line: u32, text: &str) -> Glyph {
        Glyph { x, y: line as f32 * 20., w: 8., h: 16., text: text.into(), line }
    }

    #[test]
    fn a_word_in_linked_code_is_found_with_its_line_and_column() {
        let glyphs: Vec<Glyph> = "    let foo = 1;".chars().enumerate().map(|(i, c)| g(10. + i as f32 * 8., 1, &c.to_string())).collect();
        let link = Link { x: 10., y: 20., w: 200., h: 20., url: "tau-code:42:/p/a.rs".into() };
        let (target, (x, _, w, _)) = code_word(&glyphs, std::slice::from_ref(&link), point(10. + 9.5 * 8., 25.)).unwrap();
        assert_eq!((target.line, target.path.as_str(), target.column, target.word.as_str()), (42, "/p/a.rs", 8, "foo"));
        assert_eq!((x, w), (10. + 8. * 8., 24.));
        assert!(code_word(&glyphs, std::slice::from_ref(&link), point(10. + 12.5 * 8., 25.)).is_none(), "not on a word");
        assert!(code_word(&glyphs, &[Link { url: "https://x".into(), ..link.clone() }], point(10. + 9.5 * 8., 25.)).is_none());
        let (target, _) = code_word(&glyphs, &[Link { url: "tau-word:rust".into(), ..link }], point(10. + 9.5 * 8., 25.)).unwrap();
        assert_eq!((target.word.as_str(), target.lang.as_deref()), ("foo", Some("rust")));
    }

    #[test]
    fn places_words_and_text() {
        let glyphs: Vec<Glyph> = vec![g(0., 1, "a"), g(8., 1, "b"), g(16., 1, " "), g(24., 1, "c"), g(0., 2, "d"), g(8., 2, "e"), g(40., 2, "f")];
        assert_eq!(place(&glyphs, point(9., 25.)), 1, "nearer the start of b than its end");
        assert_eq!(place(&glyphs, point(100., 22.)), 4, "past the end of the first line");
        assert_eq!(word(&glyphs, 1), (0, 2));
        assert_eq!(line(&glyphs, 5), (4, 7));
        assert_eq!(text_of(&glyphs), "ab c\nde f", "a line break between lines, a space at a gap");
    }

    #[test]
    fn a_click_is_its_own_blocks_whichever_hears_it_first() {
        let at = point(px(5.), px(5.));
        let mut s = State { anchor: Some((10, 1)), head: (10, 1), dragging: true, down_at: Some(at), ..State::default() };
        assert_eq!(s.release(20, at), (false, false, false), "a later block hears it first");
        assert_eq!(s.release(10, at), (true, false, false), "and it's still a click where it was made");
    }

    #[test]
    fn a_selection_runs_from_block_to_block() {
        let block = |text: &str| Arc::new(text.chars().enumerate().map(|(i, c)| g(i as f32 * 8., 1, &c.to_string())).collect::<Vec<_>>());
        let mut s = State::default();
        for (id, text) in [(10, "first"), (11, "second"), (20, "third")] {
            s.glyphs.insert(id, block(text));
        }
        s.anchor = Some((10, 2));
        s.head = (20, 3);
        assert_eq!(s.chosen(11, 6), Some((0, 6)), "a block between is all selected");
        assert_eq!(s.selected().as_deref(), Some("rst\n\nsecond\n\nthi"));
        s.head = (10, 0);
        assert_eq!(s.selected().as_deref(), Some("fi"), "backwards, the same");
    }
}

#[cfg(test)]
mod shift_tests {
    use super::*;

    #[test]
    fn shift_pressed_and_let_go_alone_is_a_tap() {
        let none = gpui::Modifiers::none();
        let shift = gpui::Modifiers { shift: true, ..none };
        let both = gpui::Modifiers { shift: true, platform: true, ..none };
        let (starts, _) = tap(none, false, shift);
        assert!(starts);
        assert_eq!(tap(shift, starts, none), (false, true));
        assert_eq!(tap(shift, false, none), (false, false), "a key was typed while it was held");
        let (starts, _) = tap(gpui::Modifiers { platform: true, ..none }, false, both);
        assert!(!starts);
        assert_eq!(tap(both, false, shift), (false, false), "⌘ let go first");
        assert_eq!(tap(shift, false, none), (false, false));
    }
}
