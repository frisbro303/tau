//! What's drawn over a block's picture: the selection, and what makes it.

use super::glyphs::*;
use super::*;

/// What's drawn over block `id`'s picture: the selection, and what makes it.
pub fn overlay(id: u64, glyphs: Arc<Vec<Glyph>>, links: Arc<Vec<Link>>, color: Hsla, press: Option<Press>, ask: Option<Ask>) -> impl IntoElement {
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
            block.hover_code(ask, window);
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
            if !crate::hover::anchor(&link.url) {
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
    fn hover_code(&self, ask: Option<Ask>, window: &mut Window) {
        if !self.links.iter().any(|link| crate::hover::anchor(&link.url) || crate::hover::peek(&link.url).is_some()) {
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
            crate::hover::over(block.id, on, ask.clone(), window, cx);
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
    links.iter().zip(on_links).find(|(link, hitbox)| !crate::hover::anchor(&link.url) && hitbox.is_hovered(window)).map(|(link, _)| link.url.clone())
}

fn rect(bounds: Bounds<Pixels>, x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    Bounds::new(bounds.origin + point(px(x), px(y)), size(px(w), px(h)))
}

/// Links tau opens: web pages, nothing else.
fn openable(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    (u.starts_with("https://") || u.starts_with("http://")) && !u.chars().any(|c| c.is_control() || c.is_whitespace())
}
