//! An instance's blocks: drawn as many as are in view, scrolled.

use super::*;

/// How many frames a field just focused is waited for, to scroll it into view.
pub(super) const SHOWING_FRAMES: u8 = 6;

impl Tau {
    /// Its blocks, scrolled: as many as are in view, typeset; the others as tall as they were.
    pub(super) fn draw_blocks(&mut self, at: Id, empty: Option<&Node>, width: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = theme(cx).clone();
        let scroll = self.ready_blocks(at, cx);
        self.show_field(at, window, cx);
        let revealing = self.revealing(at);
        if revealing.is_some() {
            window.refresh();
        }
        let (from, view) = (-scroll.offset().y, scroll.bounds().size.height);
        let width = width - 2. * 16. * crate::zoom::get();
        let mut pending = false;
        let this = &*self;
        let screen = &this.screens[&at];
        let blocks = this.tree.get(at).map(|instance| instance.blocks()).unwrap_or_default();
        let room = if view > px(0.) { view } else { window.viewport_size().height } * 2.;
        let guess = |node: &Node| px(estimate(node, width));
        let tail = tail(blocks, &screen.transcript, room, guess);
        let items = blocks
            .iter()
            .enumerate()
            .map(|(ix, block)| {
                let busy = block.growing;
                let unseen = (ix < tail && screen.transcript.laid(ix).is_none()).then(|| guess(&block.node));
                let kept = busy || revealing == Some(ix);
                let exact = || sized(&block.node, width).map(px);
                let skipped = (!kept).then(|| screen.transcript.skipped(ix, from, view).map(|was| exact().unwrap_or(was)).or(unseen)).flatten();
                let content = match skipped {
                    Some(height) => div().h(height).into_any_element(),
                    None => {
                        crate::typeset::take_pending();
                        let content = draw(this, &block.node, &mut Place::new(at, screen.slots[&block.id], busy), width, &theme, window, cx);
                        pending |= crate::typeset::take_pending();
                        content
                    }
                };
                crate::transcript::Item { content, skipped: skipped.is_some(), growing: busy }
            })
            .collect();
        let growing = blocks.iter().any(|block| block.growing);
        let empty = empty.filter(|_| blocks.is_empty()).map(|empty| {
            let empty = draw(this, empty, &mut Place::new(at, screen.slot, false), width, &theme, window, cx);
            div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().child(empty)
        });
        let screen = self.screen(at, cx);
        let ending = std::mem::take(&mut screen.ending);
        match screen.pinned || ending {
            true => screen.transcript.end(),
            false => screen.transcript.hold(Some(from)),
        }
        if screen.pinned {
            scroll.scroll_to_bottom();
            screen.pinned = pending;
        }
        let copied = crate::pick::notice(cx).map(|what| copied(what, &theme));
        let below = scroll.max_offset().y - from;
        let down = (view > px(0.) && below > view / 2.).then(|| down(at, growing, &theme, cx));
        let column = screen.transcript.column(items, &scroll);
        scrolled(at, column, &scroll, &theme, cx).children(empty).children(down).children(copied).into_any_element()
    }

    fn ready_blocks(&mut self, at: Id, cx: &mut Context<Self>) -> ScrollHandle {
        let count = self.tree.get(at).map_or(0, |instance| instance.blocks().len());
        self.screen(at, cx);
        let screen = self.screens.get_mut(&at).expect("made");
        for id in self.tree.get(at).into_iter().flat_map(|instance| instance.blocks()).map(|block| block.id) {
            screen.slots.entry(id).or_insert_with(crate::nodes::next_slot);
        }
        if let Some(ratio) = screen.transcript.fit(count, crate::zoom::get()) {
            let mut offset = screen.scroll.offset();
            offset.y *= ratio;
            screen.scroll.set_offset(offset);
        }
        Self::reveal(screen, blocks_of(&self.tree, at));
        screen.scroll.clone()
    }

    /// The field just given the keys, scrolled into view whole, once it's been drawn where it
    /// is now (a frame on): the least scroll that shows it, with room below for what's under it.
    fn show_field(&mut self, at: Id, window: &mut Window, cx: &mut Context<Self>) {
        let Some(screen) = self.screens.get_mut(&at) else { return };
        let Some((id, left)) = screen.showing.take() else { return };
        let in_blocks = blocks_of(&self.tree, at).iter().any(|block| {
            let mut found = vec![];
            super::fields::fields_in(&block.node, &mut found);
            found.iter().any(|(field, _)| *field == id)
        });
        let screen = self.screens.get_mut(&at).expect("had");
        if !in_blocks && screen.fields.contains_key(&id) {
            return;
        }
        let drawn = match screen.fields.get(&id).map(|field| &field.view) {
            Some(super::fields::View::Line(view)) => view.read(cx).drawn(),
            _ => None,
        };
        let (Some(drawn), true) = (drawn, left < SHOWING_FRAMES - 1) else {
            if left > 0 {
                screen.showing = Some((id, left - 1));
                window.refresh();
            }
            return;
        };
        let view = screen.scroll.bounds();
        if view.size.height <= px(0.) || drawn.size.height <= px(0.) {
            return;
        }
        let room = px(28.) * crate::zoom::get();
        let below = drawn.bottom() + room - view.bottom();
        let above = view.top() - drawn.top();
        let by = if below > px(0.) {
            -below
        } else if above > px(0.) {
            above
        } else {
            return;
        };
        let mut offset = screen.scroll.offset();
        offset.y = (offset.y + by).max(-screen.scroll.max_offset().y).min(px(0.));
        screen.scroll.set_offset(offset);
        screen.pinned = false;
        screen.transcript.release();
    }

    fn revealing(&self, at: Id) -> Option<usize> {
        let (block, _) = self.screens.get(&at)?.reveal?;
        blocks_of(&self.tree, at).iter().position(|shown| shown.id == block)
    }

    fn reveal(screen: &mut Screen, blocks: &[tau_host::tree::Block]) {
        let Some((block, at)) = screen.reveal else { return };
        let Some(ix) = blocks.iter().position(|shown| shown.id == block) else {
            screen.reveal = None;
            return;
        };
        let (Some(top), Some(height)) = (screen.transcript.top(ix), screen.transcript.laid(ix)) else { return };
        let view = screen.scroll.bounds().size.height;
        let point = top + height * at.clamp(0., 1.);
        let from = -screen.scroll.offset().y;
        screen.reveal = None;
        if point > from + view * 0.15 && point < from + view * 0.85 {
            return;
        }
        let to = (point - view / 3.).max(px(0.)).min(screen.scroll.max_offset().y.max(px(0.)));
        screen.scroll.set_offset(gpui::point(px(0.), -to));
        screen.transcript.release();
    }
}

fn blocks_of(tree: &Tree, at: Id) -> &[tau_host::tree::Block] {
    tree.get(at).map(|instance| instance.blocks()).unwrap_or_default()
}

fn tail(blocks: &[tau_host::tree::Block], laid: &crate::transcript::Layout, room: gpui::Pixels, guess: impl Fn(&Node) -> gpui::Pixels) -> usize {
    let mut below = px(0.);
    blocks
        .iter()
        .enumerate()
        .rev()
        .find(|(ix, block)| {
            below += laid.laid(*ix).unwrap_or_else(|| guess(&block.node));
            below > room
        })
        .map_or(0, |(ix, _)| ix)
}

fn scrolled(at: Id, column: impl IntoElement, scroll: &ScrollHandle, theme: &crate::theme::Theme, cx: &mut Context<Tau>) -> gpui::Div {
    // Scrolling both ways, though it's never wider than it is: a sideways scroll isn't taken
    // for one down, and one across and down at once moves it down as it goes.
    let mut list = div().id(("blocks", at)).size_full().overflow_scroll();
    list.interactivity().base_style.allow_concurrent_scroll = Some(true);
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .child(
            // Padded inside: padding on the scrolled box itself would make it overflow by as much.
            list.track_scroll(scroll)
                .on_scroll(cx.listener(move |this, _, window, cx| {
                    if let Some(screen) = this.screens.get_mut(&at) {
                        screen.pinned = false;
                    }
                    this.scrolling(at, window, cx);
                }))
                .child(column),
        )
        .child(crate::ui::scrollbar::scrollbar(scroll, theme.muted_foreground))
}

/// The instances `node` places; and where its blocks are, what's shown while there are none.
pub(super) fn placed<'a>(node: &'a Node, children: &mut Vec<String>, blocks: &mut Option<Option<&'a Node>>) {
    match node {
        Node::Child { id } => children.push(id.clone()),
        Node::Blocks { empty } => *blocks = Some(empty.as_deref()),
        Node::Div(div) => div.children.iter().for_each(|child| placed(child, children, blocks)),
        _ => {}
    }
}

/// How tall a block not yet drawn might be, from how much text is in it.
fn sized(node: &Node, width: f32) -> Option<f32> {
    let Node::Div(div) = node else { return None };
    let style = &div.style;
    let width = style.width.and_then(|length| crate::style::pixels(length, width)).unwrap_or(width);
    match (style.height, style.aspect) {
        (Some(tau_protocol::Length::Rem(height)), _) => Some(height * crate::style::reference()),
        (_, Some(aspect)) if aspect > 0. => Some(width / aspect),
        _ if style.row() => div.children.iter().filter_map(|child| sized(child, width)).reduce(f32::max),
        _ => None,
    }
}

fn estimate(node: &Node, width: f32) -> f32 {
    let zoom = crate::zoom::get();
    if let Some(height) = sized(node, width) {
        return height;
    }
    let per_line = (width / (7.5 * zoom)).max(10.);
    let mut lines = 0.;
    let mut count = |text: &str| {
        for line in text.lines() {
            lines += (line.chars().count() as f32 / per_line).ceil().max(1.);
        }
    };
    fn walk(node: &Node, count: &mut dyn FnMut(&str)) {
        match node {
            Node::Text(text) => count(&text.text),
            Node::Typst { source, .. } => count(source),
            Node::Div(div) => div.children.iter().for_each(|child| walk(child, count)),
            _ => count(""),
        }
    }
    walk(node, &mut count);
    lines * 21. * zoom + 12. * zoom
}

fn copied(what: &'static str, theme: &Theme) -> gpui::Div {
    div()
        .absolute()
        .bottom(px(10.))
        .right(px(18.))
        .px_2()
        .py(px(2.))
        .rounded_md()
        .bg(theme.foreground)
        .text_size(crate::zoom::px(f32::from(tau_protocol::size::SMALL)))
        .text_color(theme.background)
        .child(what)
}

fn down(at: Id, growing: bool, theme: &Theme, cx: &mut Context<Tau>) -> gpui::Div {
    let (fill, ink) = if growing { (theme.accent, theme.background) } else { (theme.surface, theme.muted_foreground) };
    div().absolute().bottom(px(12.)).left_0().right_0().flex().justify_center().child(
        div()
            .id(("down", at))
            .size(crate::zoom::px(30.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(fill)
            .border_1()
            .border_color(theme.border)
            .shadow_md()
            .cursor_pointer()
            .text_color(ink)
            .text_size(crate::zoom::px(f32::from(tau_protocol::size::BODY)))
            .child("↓")
            .on_click(cx.listener(move |this, _, window, _| {
                if let Some(screen) = this.screens.get_mut(&at) {
                    screen.scroll.scroll_to_bottom();
                    screen.ending = true;
                }
                window.refresh();
            })),
    )
}

const REST: Duration = Duration::from_millis(400);

impl Tau {
    /// Its blocks are being scrolled: once they've come to rest, its plugin's told where.
    fn scrolling(&mut self, at: Id, window: &mut Window, cx: &mut Context<Self>) {
        let Some(screen) = self.screens.get_mut(&at) else { return };
        screen.moved = Some(Instant::now());
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(REST).await;
            this.update_in(cx, |this, window, cx| this.rested(at, window, cx)).ok();
        })
        .detach();
    }

    fn rested(&mut self, at: Id, window: &mut Window, cx: &mut Context<Self>) {
        let Some(screen) = self.screens.get_mut(&at) else { return };
        if screen.moved.is_none_or(|moved| moved.elapsed() < REST - Duration::from_millis(20)) {
            return;
        }
        screen.moved = None;
        let view = screen.scroll.bounds().size.height;
        let Some((ix, share)) = screen.transcript.at(-screen.scroll.offset().y + view / 3.) else { return };
        let Some(block) = self.tree.get(at).and_then(|instance| instance.blocks().get(ix).map(|block| block.id)) else { return };
        let screen = self.screens.get_mut(&at).expect("it's there");
        if screen.rested.is_some_and(|(was, share_was)| was == block && (share_was - share).abs() < 0.005) {
            return;
        }
        screen.rested = Some((block, share));
        self.tell(at, Msg::Scrolled { block, at: share }, window, cx);
    }
}
