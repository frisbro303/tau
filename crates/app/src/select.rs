//! Selecting text in the thread, as on a web page: drag across it (from one paragraph into the next), double-click a
//! word, triple-click a paragraph; ⌘C copies it. Each piece of text that can be selected is a [`Selectable`]: when
//! it's painted it says where it is, so a drag knows what lies between where it started and where it is now.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;

use gpui::{
    AnyElement, App, Bounds, ClipboardItem, CursorStyle, DispatchPhase, Element, ElementId, GlobalElementId, HighlightStyle, Hitbox, HitboxBehavior, Hsla,
    InspectorElementId, IntoElement, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, SharedString, StyledText, TextLayout, Window,
    WindowId,
};

/// What goes between a piece and the one before it, when they're copied together.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sep {
    /// Nothing: the next word of the same paragraph.
    Word,
    /// A line break: the next line of code.
    Line,
    /// A blank line: the next paragraph.
    Para,
}

struct Item {
    id: SharedString,
    text: SharedString,
    bounds: Bounds<Pixels>,
    sep: Sep,
}

#[derive(Default)]
struct State {
    /// What's on screen, by window: what was painted last.
    painted: HashMap<WindowId, Vec<Item>>,
    /// Where the selection started, and where it is now: a piece, and a byte in it.
    anchor: Option<(SharedString, usize)>,
    dragging: bool,
    /// What's selected of each piece.
    chosen: HashMap<SharedString, Range<usize>>,
    copy: String,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// A new frame of `window`'s: what was painted before is gone.
pub fn frame(window: &Window) {
    let id = window.window_handle().window_id();
    STATE.with(|s| s.borrow_mut().painted.remove(&id));
}

/// Nothing selected any more. Whether something was.
pub fn clear() -> bool {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let had = !s.chosen.is_empty();
        s.chosen.clear();
        s.copy.clear();
        s.anchor = None;
        s.dragging = false;
        had
    })
}

/// The selected text, if there's any.
pub fn selected() -> Option<String> {
    STATE.with(|s| Some(s.borrow().copy.clone()).filter(|c| !c.is_empty()))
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

/// `text`, with what's selected of it shown so, over its own `styles`.
pub fn styled(id: &SharedString, text: SharedString, styles: Vec<(Range<usize>, HighlightStyle)>, color: Hsla) -> StyledText {
    let chosen = STATE.with(|s| s.borrow().chosen.get(id).cloned()).filter(|r| !r.is_empty() && r.end <= text.len());
    let styles = match chosen {
        Some(range) => overlay(styles, range, color),
        None => styles,
    };
    StyledText::new(text).with_highlights(styles)
}

/// `styles` (in order, not overlapping), with `range`'s background `color`.
fn overlay(styles: Vec<(Range<usize>, HighlightStyle)>, range: Range<usize>, color: Hsla) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut cuts: Vec<usize> = styles.iter().flat_map(|(r, _)| [r.start, r.end]).chain([range.start, range.end]).collect();
    cuts.sort_unstable();
    cuts.dedup();
    let mut out: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    for w in cuts.windows(2) {
        let piece = w[0]..w[1];
        let mut style = styles.iter().find(|(r, _)| r.start <= piece.start && piece.end <= r.end).map(|(_, s)| *s);
        if range.start <= piece.start && piece.end <= range.end {
            style.get_or_insert_default().background_color = Some(color);
        }
        if let Some(style) = style {
            out.push((piece, style));
        }
    }
    out
}

/// A piece of text that can be selected: `child` draws `text`, laid out in `layout` (its [`StyledText`]'s).
pub struct Selectable {
    id: SharedString,
    text: SharedString,
    layout: TextLayout,
    sep: Sep,
    child: AnyElement,
}

impl Selectable {
    pub fn new(id: SharedString, layout: TextLayout, text: SharedString, sep: Sep, child: impl IntoElement) -> Self {
        Self { id, text, layout, sep, child: child.into_any_element() }
    }
}

impl IntoElement for Selectable {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for Selectable {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        self.child.prepaint(window, cx);
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        window.set_cursor_style(CursorStyle::IBeam, hitbox);
        let window_id = window.window_handle().window_id();
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            let painted = s.painted.entry(window_id).or_default();
            // Painted again (in a frame joel's view wasn't drawn anew): where it is now.
            painted.retain(|i| i.id != self.id);
            painted.push(Item { id: self.id.clone(), text: self.text.clone(), bounds, sep: self.sep })
        });
        let (id, text, layout) = (self.id.clone(), self.text.clone(), self.layout.clone());
        let at = move |position| layout.index_for_position(position).unwrap_or_else(|i| i).min(text.len());
        let down = {
            let (hitbox, id, text, at) = (hitbox.clone(), id.clone(), self.text.clone(), at.clone());
            move |e: &MouseDownEvent, phase: DispatchPhase, window: &mut Window, _: &mut App| {
                if phase != DispatchPhase::Bubble || e.button != MouseButton::Left || !hitbox.is_hovered(window) {
                    return;
                }
                let i = at(e.position);
                let range = match e.click_count {
                    1 => i..i,
                    2 => word(&text, i),
                    _ => 0..text.len(),
                };
                STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    // ⇧-click: from where it started to here.
                    if !(e.modifiers.shift && s.anchor.is_some()) {
                        s.anchor = Some((id.clone(), range.start));
                    }
                    s.dragging = e.click_count == 1;
                    s.choose(window_id, (id.clone(), range.end));
                });
                window.refresh();
            }
        };
        window.on_mouse_event(down);
        let moved = {
            let hitbox = hitbox.clone();
            move |e: &MouseMoveEvent, phase: DispatchPhase, window: &mut Window, _: &mut App| {
                if phase != DispatchPhase::Bubble || e.pressed_button != Some(MouseButton::Left) || !hitbox.is_hovered(window) {
                    return;
                }
                let dragging = STATE.with(|s| s.borrow().dragging);
                if dragging {
                    STATE.with(|s| s.borrow_mut().choose(window_id, (id.clone(), at(e.position))));
                    window.refresh();
                }
            }
        };
        window.on_mouse_event(moved);
        window.on_mouse_event(|_: &MouseUpEvent, _, _, _| STATE.with(|s| s.borrow_mut().dragging = false));
    }
}

impl State {
    /// From the anchor to `head`: what's selected of each piece on screen between them, and its text.
    fn choose(&mut self, window: WindowId, head: (SharedString, usize)) {
        let Some(anchor) = self.anchor.clone() else { return };
        let Some(items) = self.painted.get(&window) else { return };
        // In reading order: by line, then from the left.
        let mut order: Vec<&Item> = items.iter().collect();
        let key = |i: &Item| (f32::from(i.bounds.top()).round(), f32::from(i.bounds.left()));
        order.sort_by(|a, b| key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal));
        let place = |(id, at): &(SharedString, usize)| order.iter().position(|i| i.id == *id).map(|p| (p, *at));
        let (Some(a), Some(h)) = (place(&anchor), place(&head)) else { return };
        let (from, to) = if a <= h { (a, h) } else { (h, a) };
        self.chosen.clear();
        self.copy.clear();
        for (p, item) in order.iter().enumerate().take(to.0 + 1).skip(from.0) {
            let start = if p == from.0 { from.1 } else { 0 };
            let end = if p == to.0 { to.1 } else { item.text.len() };
            let (start, end) = (floor(&item.text, start.min(end)), floor(&item.text, end));
            if p > from.0 {
                self.copy.push_str(match item.sep {
                    Sep::Word => "",
                    Sep::Line => "\n",
                    Sep::Para => "\n\n",
                });
            }
            self.copy.push_str(&item.text[start..end]);
            self.chosen.insert(item.id.clone(), start..end);
        }
    }
}

/// The nearest char boundary at or before `i`.
fn floor(text: &str, mut i: usize) -> usize {
    i = i.min(text.len());
    while !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// The word around byte `i`: letters, digits and underscores; or the run of other characters there.
pub fn word(text: &str, i: usize) -> Range<usize> {
    let i = floor(text, i);
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let kind = text[i..].chars().next().or_else(|| text[..i].chars().next_back()).map(is_word).unwrap_or(false);
    let start = text[..i].char_indices().rev().take_while(|&(_, c)| is_word(c) == kind && !c.is_whitespace()).last().map_or(i, |(j, _)| j);
    let end = text[i..].char_indices().take_while(|&(_, c)| is_word(c) == kind && !c.is_whitespace()).last().map_or(i, |(j, c)| i + j + c.len_utf8());
    start..end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words() {
        let t = "fit the surface_fit, then";
        assert_eq!(&t[word(t, 9)], "surface_fit");
        assert_eq!(&t[word(t, 0)], "fit");
        assert_eq!(&t[word(t, 19)], ",");
        assert_eq!(&t[word(t, t.len())], "then");
    }

    #[test]
    fn selection_over_styles() {
        let bold = HighlightStyle { font_weight: Some(gpui::FontWeight::BOLD), ..Default::default() };
        let out = overlay(vec![(2..6, bold)], 4..8, gpui::black());
        let ranges: Vec<_> = out.iter().map(|(r, s)| (r.clone(), s.font_weight.is_some(), s.background_color.is_some())).collect();
        assert_eq!(ranges, vec![(2..4, true, false), (4..6, true, true), (6..8, false, true)]);
    }
}
