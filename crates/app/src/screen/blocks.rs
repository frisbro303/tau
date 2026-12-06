//! An instance's blocks: drawn as many as are in view, scrolled.

use super::*;

impl Tau {
    /// Its blocks, scrolled: as many as are in view, typeset; the others as tall as they were.
    pub(super) fn draw_blocks(&mut self, at: Id, empty: Option<&Node>, width: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = theme(cx).clone();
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
        let scroll = screen.scroll.clone();
        let (from, view) = (-scroll.offset().y, scroll.bounds().size.height);
        let width = width - 2. * 16. * crate::zoom::get();
        let mut pending = false;
        let mut untypeset = vec![];
        let this = &*self;
        let screen = &this.screens[&at];
        let blocks = this.tree.get(at).map(|instance| instance.blocks()).unwrap_or_default();
        let items = blocks
            .iter()
            .enumerate()
            .map(|(ix, block)| {
                let busy = block.growing;
                let skipped = (!busy && !screen.pinned).then(|| screen.transcript.skipped(ix, from, view)).flatten();
                let (content, settled) = match skipped {
                    Some(height) => (div().h(height).into_any_element(), true),
                    None => {
                        crate::typeset::take_pending();
                        crate::typeset::take_failed();
                        let content = draw(this, &block.node, &mut Place::new(at, screen.slots[&block.id], busy), width, &theme, window, cx);
                        let waiting = crate::typeset::take_pending();
                        for (text, why) in crate::typeset::take_failed() {
                            if !screen.untypeset.contains(&(block.id, text.clone(), why.clone())) {
                                untypeset.push((block.id, text, why));
                            }
                        }
                        pending |= waiting;
                        (content, !waiting && !busy)
                    }
                };
                crate::transcript::Item { content, skipped: skipped.is_some(), settled, growing: busy }
            })
            .collect();
        let empty = empty.filter(|_| blocks.is_empty()).map(|empty| {
            let empty = draw(this, empty, &mut Place::new(at, screen.slot, false), width, &theme, window, cx);
            div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().child(empty)
        });
        let screen = self.screen(at, cx);
        let told: Vec<Msg> = untypeset
            .into_iter()
            .filter(|failed| screen.untypeset.insert(failed.clone()))
            .map(|(block, text, why)| Msg::Untypeset { block, text, why })
            .collect();
        if !told.is_empty() {
            cx.defer_in(window, move |this, window, cx| {
                for msg in told {
                    this.send(at, msg, cx);
                }
                this.flush(window, cx);
            });
        }
        let ending = std::mem::take(&mut screen.ending);
        screen.transcript.hold((!screen.pinned && !ending).then_some(from));
        if screen.pinned {
            scroll.scroll_to_bottom();
            screen.pinned = pending;
        }
        let copied = crate::pick::notice().map(|what| {
            div()
                .absolute()
                .bottom(px(10.))
                .right(px(18.))
                .px_2()
                .py(px(2.))
                .rounded_md()
                .bg(theme.foreground)
                .text_xs()
                .text_color(theme.background)
                .child(what)
        });
        let column = screen.transcript.column(items, &scroll);
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                // Padded inside: padding on the scrolled box itself would make it overflow by as much.
                div()
                    .id(("blocks", at))
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .on_scroll_wheel(cx.listener(move |this, _, _, _| {
                        if let Some(screen) = this.screens.get_mut(&at) {
                            screen.pinned = false;
                        }
                    }))
                    .child(column),
            )
            .child(crate::ui::scrollbar::scrollbar(&scroll, theme.muted_foreground))
            .children(empty)
            .children(copied)
            .into_any_element()
    }
}

/// Each instance `node` places, with what goes beside it; and where its blocks are, what's
/// shown while there are none, and how much of the width they have.
pub(super) fn placed<'a>(node: &'a Node, share: f32, children: &mut Vec<(String, Vec<Node>)>, blocks: &mut Option<(Option<&'a Node>, f32)>) {
    match node {
        Node::Child { id, beside } => children.push((id.clone(), beside.clone())),
        Node::Blocks { empty } => *blocks = Some((empty.as_deref(), share)),
        Node::Row { children: all, .. } | Node::Column(all) => all.iter().for_each(|child| placed(child, share, children, blocks)),
        Node::Split(all) => all.iter().for_each(|child| placed(child, share / all.len() as f32, children, blocks)),
        Node::Frame(frame) => frame.children.iter().for_each(|child| placed(child, share, children, blocks)),
        Node::Over { under, over } => {
            placed(under, share, children, blocks);
            placed(over, share, children, blocks);
        }
        _ => {}
    }
}
