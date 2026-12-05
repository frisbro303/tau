//! Its blocks: drawn as many as are in view, scrolled.

use super::*;

impl Surface {
    /// Its blocks, scrolled: as many as are in view, typeset; the others as tall as they were.
    pub(super) fn draw_blocks(&mut self, empty: Option<&Node>, share: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = theme(cx).clone();
        if let Some(ratio) = self.transcript.fit(self.blocks.len(), crate::zoom::get()) {
            let mut offset = self.scroll.offset();
            offset.y *= ratio;
            self.scroll.set_offset(offset);
        }
        let (from, view) = (-self.scroll.offset().y, self.scroll.bounds().size.height);
        let mut pending = false;
        let mut untypeset = vec![];
        let width = f32::from(window.viewport_size().width) * share - 2. * 16. * crate::zoom::get();
        let items = (0..self.blocks.len())
            .map(|ix| {
                let busy = self.blocks[ix].growing;
                let skipped = (!busy && !self.pinned).then(|| self.transcript.skipped(ix, from, view)).flatten();
                let (content, settled) = match skipped {
                    Some(height) => (div().h(height).into_any_element(), true),
                    None => {
                        crate::typeset::take_pending();
                        crate::typeset::take_failed();
                        let block = &self.blocks[ix];
                        let content = draw(self, &block.node, &mut Place::new(block.slot, busy), width, &theme, window, cx);
                        let waiting = crate::typeset::take_pending();
                        let id = self.blocks[ix].id;
                        for (text, why) in crate::typeset::take_failed() {
                            if self.untypeset.insert((id, text.clone(), why.clone())) {
                                untypeset.push(Event::Untypeset { block: id, text, why });
                            }
                        }
                        pending |= waiting;
                        (content, !waiting && !busy)
                    }
                };
                crate::transcript::Item { content, skipped: skipped.is_some(), settled, growing: busy }
            })
            .collect();
        if !untypeset.is_empty() {
            cx.defer_in(window, move |this, window, cx| untypeset.into_iter().for_each(|event| this.tell(event, window, cx)));
        }
        let ending = std::mem::take(&mut self.ending);
        self.transcript.hold((!self.pinned && !ending).then_some(from));
        if self.pinned {
            self.scroll.scroll_to_bottom();
            self.pinned = pending;
        }
        let empty = empty.filter(|_| self.blocks.is_empty()).map(|empty| {
            let empty = draw(self, empty, &mut Place::new(self.slot, false), width, &theme, window, cx);
            div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().child(empty)
        });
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
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                // Padded inside: padding on the scrolled box itself would make it overflow by as much.
                div()
                    .id("blocks")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .on_scroll_wheel(cx.listener(|this, _, _, _| this.pinned = false))
                    .child(self.transcript.column(items, &self.scroll)),
            )
            .child(crate::ui::scrollbar::scrollbar(&self.scroll, theme.muted_foreground))
            .children(empty)
            .children(copied)
            .into_any_element()
    }
}

/// Each surface `node` places, with what goes beside it; and where its blocks are, what's
/// shown while there are none.
pub(super) fn placed<'a>(node: &'a Node, share: f32, sessions: &mut Vec<(u64, Vec<Node>)>, blocks: &mut Option<(Option<&'a Node>, f32)>) {
    match node {
        Node::Session { key, beside } => sessions.push((*key, beside.clone())),
        Node::Blocks { empty } => *blocks = Some((empty.as_deref(), share)),
        Node::Row { children, .. } | Node::Column(children) => children.iter().for_each(|child| placed(child, share, sessions, blocks)),
        Node::Split(children) => children.iter().for_each(|child| placed(child, share / children.len() as f32, sessions, blocks)),
        Node::Frame(frame) => frame.children.iter().for_each(|child| placed(child, share, sessions, blocks)),
        Node::Over { under, over } => {
            placed(under, share, sessions, blocks);
            placed(over, share, sessions, blocks);
        }
        _ => {}
    }
}

pub(super) fn source_in(node: &mut Node) -> Option<&mut String> {
    match node {
        Node::Typst(source) => Some(source),
        Node::Row { children, .. } => children.iter_mut().find_map(source_in),
        Node::Frame(frame) => frame.children.iter_mut().find_map(source_in),
        _ => None,
    }
}
