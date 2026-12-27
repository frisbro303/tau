use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Display, Element, ElementId, FlexDirection, GlobalElementId, InspectorElementId, LayoutId, Pixels, ScrollHandle, Style, Window,
    point, px, relative, rems,
};

#[derive(Clone, Copy, Default)]
struct Slot {
    top: Pixels,
    height: Pixels,
    width: Pixels,
    growing: bool,
    laid: bool,
}

#[derive(Clone, Copy)]
struct Anchor {
    ix: usize,
    top: Pixels,
    from: Pixels,
}

#[derive(Default)]
struct Inner {
    zoom: f32,
    slots: Vec<Slot>,
    anchor: Option<Anchor>,
    end: bool,
}

#[derive(Default)]
pub struct Layout(Rc<RefCell<Inner>>);

impl Layout {
    pub fn reset(&self) {
        *self.0.borrow_mut() = Inner::default();
    }

    pub fn fit(&self, count: usize, zoom: f32) -> Option<f32> {
        let mut inner = self.0.borrow_mut();
        inner.slots.resize(count, Slot::default());
        let was = std::mem::replace(&mut inner.zoom, zoom);
        if was == 0. || was == zoom {
            return None;
        }
        let ratio = zoom / was;
        for slot in &mut inner.slots {
            (slot.top, slot.height) = (slot.top * ratio, slot.height * ratio);
        }
        Some(ratio)
    }

    pub fn hold(&self, from: Option<Pixels>) {
        let mut inner = self.0.borrow_mut();
        inner.anchor = from.and_then(|from| {
            let ix = inner.slots.iter().position(|slot| slot.top + slot.height > from)?;
            Some(Anchor { ix, top: inner.slots[ix].top, from })
        });
    }

    pub fn end(&self) {
        self.0.borrow_mut().end = true;
    }

    pub fn release(&self) {
        self.0.borrow_mut().anchor = None;
    }

    /// How tall it's to be kept, not drawn: laid out before and out of view.
    pub fn skipped(&self, ix: usize, from: Pixels, view: Pixels) -> Option<Pixels> {
        let inner = self.0.borrow();
        let slot = inner.slots.get(ix).filter(|slot| slot.laid)?;
        let end = inner.slots.last()?;
        let end = end.top + end.height;
        let near = |top: Pixels, bottom: Pixels| slot.top + slot.height >= top && slot.top <= bottom;
        let shown = view <= px(0.) || near(from - view, from + view * 2.) || near(end - view * 2., end);
        (!slot.growing && !shown).then_some(slot.height)
    }

    /// How tall it was laid out, if it has been.
    pub fn laid(&self, ix: usize) -> Option<Pixels> {
        self.0.borrow().slots.get(ix).filter(|slot| slot.laid).map(|slot| slot.height)
    }

    /// What's at `y` down the column: which one, and how far into it, as a share of its height.
    pub fn at(&self, y: Pixels) -> Option<(usize, f32)> {
        let inner = self.0.borrow();
        let ix = inner.slots.iter().position(|slot| slot.laid && slot.top + slot.height > y)?;
        let slot = inner.slots[ix];
        Some((ix, ((y - slot.top) / slot.height.max(px(1.))).clamp(0., 1.)))
    }

    pub fn top(&self, ix: usize) -> Option<Pixels> {
        self.0.borrow().slots.get(ix).filter(|slot| slot.laid).map(|slot| slot.top)
    }

    pub fn column(&self, items: Vec<Item>, scroll: &ScrollHandle) -> Column {
        Column { layout: self.0.clone(), scroll: scroll.clone(), items }
    }
}

pub struct Item {
    pub content: AnyElement,
    pub skipped: bool,
    pub growing: bool,
}

pub struct Column {
    layout: Rc<RefCell<Inner>>,
    scroll: ScrollHandle,
    items: Vec<Item>,
}

impl Element for Column {
    type RequestLayoutState = Vec<LayoutId>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, Vec<LayoutId>) {
        let children: Vec<LayoutId> = self.items.iter_mut().map(|item| item.content.request_layout(window, cx)).collect();
        let mut style = Style { display: Display::Flex, flex_direction: FlexDirection::Column, ..Style::default() };
        style.size.width = relative(1.).into();
        let padding = rems(1.).into();
        (style.padding.top, style.padding.bottom, style.padding.left, style.padding.right) = (padding, padding, padding, padding);
        style.gap.height = rems(0.75).into();
        (window.request_layout(style, children.iter().copied(), cx), children)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        children: &mut Vec<LayoutId>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let places: Vec<Bounds<Pixels>> = children.iter().map(|child| window.layout_bounds(*child)).collect();
        let slots: Vec<Slot> = places
            .iter()
            .zip(&self.items)
            .map(|(place, item)| Slot {
                top: place.top() - bounds.top(),
                height: place.size.height,
                width: place.size.width,
                growing: item.growing,
                laid: true,
            })
            .collect();
        let mut correction = px(0.);
        {
            let mut inner = self.layout.borrow_mut();
            if let Some(anchor) = inner.anchor.take() {
                // Laid out at another width, what's in the middle of the view stays there, as
                // far into what it's in as it was; else what's at the top stays.
                let view = self.scroll.bounds().size.height;
                let mid = anchor.from + view / 2.;
                let widened = inner.slots.iter().enumerate().find(|(_, was)| was.top + was.height > mid).and_then(|(ix, was)| {
                    let now = slots.get(ix)?;
                    let resized = !now.growing && was.height > px(0.) && (now.width - was.width).abs() > px(0.5);
                    resized.then(|| now.top + (mid - was.top) * (now.height / was.height) - view / 2.)
                });
                let target = widened.or_else(|| slots.get(anchor.ix).map(|slot| slot.top + anchor.from - anchor.top));
                if let Some(target) = target.filter(|target| (*target - anchor.from).abs() > px(0.01)) {
                    let mut offset = self.scroll.offset();
                    let most = (bounds.size.height - view).max(px(0.));
                    let to = (-target).max(-most).min(px(0.));
                    correction = to - offset.y;
                    offset.y = to;
                    self.scroll.set_offset(offset);
                }
            }
            if std::mem::take(&mut inner.end) {
                let mut offset = self.scroll.offset();
                let to = -(bounds.size.height - self.scroll.bounds().size.height).max(px(0.));
                correction = to - offset.y;
                offset.y = to;
                self.scroll.set_offset(offset);
            }
            inner.slots = slots;
        }
        let view = self.scroll.bounds();
        let blank = places
            .iter()
            .zip(&self.items)
            .any(|(place, item)| item.skipped && place.bottom() + correction >= view.top() && place.top() + correction <= view.bottom());
        if blank {
            window.request_animation_frame();
        }
        window.with_element_offset(point(px(0.), correction), |window| {
            for item in &mut self.items {
                item.content.prepaint(window, cx);
            }
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Vec<LayoutId>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        for item in &mut self.items {
            item.content.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Context, Render, TestAppContext, div, prelude::*};

    use super::*;

    struct Page {
        layout: Layout,
        scroll: ScrollHandle,
        heights: [f32; 4],
        end: bool,
        wide: f32,
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.layout.fit(self.heights.len(), 1.);
            match self.end {
                true => self.layout.end(),
                false => self.layout.hold(Some(-self.scroll.offset().y)),
            }
            let items = self
                .heights
                .iter()
                .map(|height| Item { content: div().flex_none().w(px(self.wide)).h(px(*height)).into_any_element(), skipped: false, growing: false })
                .collect();
            let column = self.layout.column(items, &self.scroll);
            div().w(px(200.)).h(px(100.)).child(div().id("scroll").size_full().overflow_y_scroll().track_scroll(&self.scroll).child(column))
        }
    }

    #[gpui::test]
    fn what_grows_or_shrinks_above_is_corrected_in_the_same_frame(cx: &mut TestAppContext) {
        let scroll = ScrollHandle::new();
        let (page, cx) =
            cx.add_window_view(|_, _| Page { layout: Layout::default(), scroll: scroll.clone(), heights: [300., 100., 100., 100.], end: false, wide: 150. });
        let mut draw = |heights: [f32; 4]| {
            page.update(cx, |page, cx| {
                page.heights = heights;
                cx.notify();
            });
            cx.run_until_parked();
            scroll.offset().y
        };
        draw([300., 100., 100., 100.]);
        scroll.set_offset(point(px(0.), px(-340.)));
        assert_eq!(draw([300., 100., 100., 100.]), px(-340.));
        assert_eq!(draw([200., 100., 100., 100.]), px(-240.));
        assert_eq!(draw([260., 100., 100., 100.]), px(-300.));
        assert_eq!(draw([260., 900., 100., 100.]), px(-300.), "the one at the top growing below the top doesn't move it");
        assert_eq!(draw([260., 60., 100., 100.]), px(-300.), "nor shrinking");
        assert_eq!(draw([260., 100., 100., 100.]), px(-300.));

        let bottom = scroll.max_offset().y;
        scroll.set_offset(point(px(0.), -bottom));
        assert_eq!(draw([260., 100., 100., 100.]), -bottom);
        assert_eq!(draw([160., 100., 100., 100.]), -(bottom - px(100.)));
    }

    #[gpui::test]
    fn at_the_end_it_stays_at_the_end_of_what_grew_in_the_same_frame(cx: &mut TestAppContext) {
        let scroll = ScrollHandle::new();
        let (page, cx) =
            cx.add_window_view(|_, _| Page { layout: Layout::default(), scroll: scroll.clone(), heights: [300., 100., 100., 100.], end: true, wide: 150. });
        let mut draw = |heights: [f32; 4]| {
            page.update(cx, |page, cx| {
                page.heights = heights;
                cx.notify();
            });
            cx.run_until_parked();
            scroll.offset().y
        };
        draw([300., 100., 100., 100.]);
        let bottom = scroll.max_offset().y;
        assert_eq!(draw([300., 100., 100., 100.]), -bottom);
        assert_eq!(draw([300., 100., 100., 340.]), -(bottom + px(240.)), "the last one's growth is shown, and the room under it");
    }
}

#[cfg(test)]
mod widened {
    use gpui::{Context, Render, TestAppContext, div, prelude::*};

    use super::*;

    struct Pages {
        layout: Layout,
        scroll: ScrollHandle,
        wide: f32,
    }

    impl Render for Pages {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.layout.fit(4, 1.);
            self.layout.hold(Some(-self.scroll.offset().y));
            let items = (0..4)
                .map(|_| Item { content: div().flex_none().w(px(self.wide)).h(px(self.wide * 2.)).into_any_element(), skipped: false, growing: false })
                .collect();
            let column = self.layout.column(items, &self.scroll);
            div().w(px(400.)).h(px(100.)).child(div().id("scroll").size_full().overflow_y_scroll().track_scroll(&self.scroll).child(column))
        }
    }

    #[gpui::test]
    fn one_laid_out_wider_keeps_the_share_of_it_scrolled_past(cx: &mut TestAppContext) {
        let scroll = ScrollHandle::new();
        let (pages, cx) = cx.add_window_view(|_, _| Pages { layout: Layout::default(), scroll: scroll.clone(), wide: 100. });
        let mut draw = |wide: f32| {
            pages.update(cx, |pages, cx| {
                pages.wide = wide;
                cx.notify();
            });
            cx.run_until_parked();
            scroll.offset().y
        };
        draw(100.);
        scroll.set_offset(point(px(0.), px(-(16. + 200. + 12. + 50.))));
        assert_eq!(draw(100.), px(-278.));
        assert_eq!(draw(200.), px(-(16. + 400. + 12. + 200. - 50.)), "the middle of the view half into the second, still");
    }
}
