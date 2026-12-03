//! Selecting text in a typeset reply, as on a web page: drag across it, double-click a
//! word, triple-click a line, shift-click to extend; ⌘C copies it. A reply is a picture,
//! so this is drawn over it: where its glyphs are ([`Glyph`]s, from the typesetter) says
//! what's under the mouse and what to highlight. A click on a link opens it, if it's a
//! web page. One reply's text is selected at a time.

use std::cell::RefCell;
use std::sync::Arc;

use gpui::{
    App, Bounds, ClipboardItem, CursorStyle, DispatchPhase, Hsla, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    canvas, fill, point, prelude::*, px, size,
};

use crate::typeset::{Glyph, Link};

#[derive(Default)]
struct State {
    /// The reply selected in, its glyphs, and the selection: from the anchor to the head,
    /// as places between glyphs (0 is before the first).
    slot: Option<u64>,
    glyphs: Arc<Vec<Glyph>>,
    anchor: usize,
    head: usize,
    dragging: bool,
    /// Where the mouse went down: a click (not a drag) on a link opens it.
    down_at: Option<Point<Pixels>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// Nothing selected any more. Whether something was.
pub fn clear() -> bool {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let had = s.slot.is_some() && s.anchor != s.head;
        s.slot = None;
        s.dragging = false;
        had
    })
}

/// The selected text, if there's any.
pub fn selected() -> Option<String> {
    STATE.with(|s| {
        let s = s.borrow();
        s.slot?;
        let (from, to) = (s.anchor.min(s.head), s.anchor.max(s.head));
        let text = text_of(&s.glyphs[from..to.min(s.glyphs.len())]);
        (!text.is_empty()).then_some(text)
    })
}

/// The selected text onto the clipboard. Whether there was any.
pub fn copy(cx: &mut App) -> bool {
    match selected() {
        Some(text) => {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            true
        }
        None => false,
    }
}

/// `glyphs`' text: a line break between lines, a space where there's a gap.
fn text_of(glyphs: &[Glyph]) -> String {
    let mut out = String::new();
    let mut before: Option<&Glyph> = None;
    for g in glyphs {
        if let Some(b) = before {
            if g.line != b.line {
                out.push('\n');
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
    let is_word = |g: &Glyph| g.line == line && g.text.chars().all(|c| c.is_alphanumeric() || c == '_') && !g.text.is_empty();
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

/// What's drawn over reply `slot`'s picture: the selection, and what makes it.
pub fn overlay(slot: u64, glyphs: Arc<Vec<Glyph>>, links: Arc<Vec<Link>>, color: Hsla) -> impl IntoElement {
    let boxes = links.clone();
    canvas(
        move |bounds, window, _| {
            let links = boxes;
            let text = window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal);
            let on_links: Vec<_> = links.iter().map(|l| window.insert_hitbox(rect(bounds, l.x, l.y, l.w, l.h), gpui::HitboxBehavior::Normal)).collect();
            (text, on_links)
        },
        move |bounds, (text, on_links), window, _| {
            window.set_cursor_style(CursorStyle::IBeam, &text);
            for hitbox in &on_links {
                window.set_cursor_style(CursorStyle::PointingHand, hitbox);
            }
            // The selection, a band a line.
            let chosen = STATE.with(|s| {
                let s = s.borrow();
                (s.slot == Some(slot) && s.anchor != s.head).then(|| (s.anchor.min(s.head), s.anchor.max(s.head)))
            });
            if let Some((from, to)) = chosen {
                let selected = &glyphs[from..to.min(glyphs.len())];
                let mut at = 0;
                while at < selected.len() {
                    let row = selected[at].line;
                    let run: Vec<&Glyph> = selected[at..].iter().take_while(|g| g.line == row).collect();
                    at += run.len();
                    let (left, right) = (run[0].x, run.iter().map(|g| g.x + g.w).fold(f32::MIN, f32::max));
                    let (top, bottom) = (run.iter().map(|g| g.y).fold(f32::MAX, f32::min), run.iter().map(|g| g.y + g.h).fold(f32::MIN, f32::max));
                    window.paint_quad(fill(rect(bounds, left, top, right - left, bottom - top), color));
                }
            }
            let local = move |p: Point<Pixels>| point(f32::from(p.x - bounds.origin.x), f32::from(p.y - bounds.origin.y));
            {
                let (glyphs, text) = (glyphs.clone(), text.clone());
                window.on_mouse_event(move |e: &MouseDownEvent, phase, window, _| {
                    if phase != DispatchPhase::Bubble || e.button != MouseButton::Left || !text.is_hovered(window) {
                        return;
                    }
                    let at = place(&glyphs, local(e.position));
                    STATE.with(|s| {
                        let mut s = s.borrow_mut();
                        let extending = e.modifiers.shift && s.slot == Some(slot);
                        if s.slot != Some(slot) {
                            (s.slot, s.glyphs) = (Some(slot), glyphs.clone());
                        }
                        let (from, to) = match e.click_count {
                            1 => (at, at),
                            2 => word(&glyphs, at),
                            _ => line(&glyphs, at),
                        };
                        if !extending {
                            s.anchor = from;
                        }
                        s.head = to;
                        s.dragging = e.click_count == 1;
                        s.down_at = Some(e.position);
                    });
                    window.refresh();
                });
            }
            {
                let glyphs = glyphs.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, _| {
                    if phase != DispatchPhase::Bubble || e.pressed_button != Some(MouseButton::Left) {
                        return;
                    }
                    let moved = STATE.with(|s| {
                        let mut s = s.borrow_mut();
                        if !(s.dragging && s.slot == Some(slot)) {
                            return false;
                        }
                        let head = place(&glyphs, local(e.position));
                        std::mem::replace(&mut s.head, head) != head
                    });
                    if moved {
                        window.refresh();
                    }
                });
            }
            window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || e.button != MouseButton::Left {
                    return;
                }
                let clicked = STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    let ours = s.slot == Some(slot) && s.dragging;
                    s.dragging = false;
                    ours && s.anchor == s.head && s.down_at.is_some_and(|d| (d.x - e.position.x).abs() < px(3.) && (d.y - e.position.y).abs() < px(3.))
                });
                if !clicked {
                    return;
                }
                let at = local(e.position);
                let link = links
                    .iter()
                    .zip(&on_links)
                    .find(|(l, hitbox)| hitbox.is_hovered(window) || (at.x >= l.x && at.x <= l.x + l.w && at.y >= l.y && at.y <= l.y + l.h));
                if let Some((link, _)) = link
                    && openable(&link.url)
                {
                    cx.open_url(&link.url);
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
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
    fn places_words_and_text() {
        let glyphs: Vec<Glyph> = vec![g(0., 1, "a"), g(8., 1, "b"), g(16., 1, " "), g(24., 1, "c"), g(0., 2, "d"), g(8., 2, "e"), g(40., 2, "f")];
        assert_eq!(place(&glyphs, point(9., 25.)), 1, "nearer the start of b than its end");
        assert_eq!(place(&glyphs, point(100., 22.)), 4, "past the end of the first line");
        assert_eq!(word(&glyphs, 1), (0, 2));
        assert_eq!(line(&glyphs, 5), (4, 7));
        assert_eq!(text_of(&glyphs), "ab c\nde f", "a line break between lines, a space at a gap");
    }
}
