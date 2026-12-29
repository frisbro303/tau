//! How the reader shows itself: its pages, one under another, with what's marked on them, the
//! notes beside them, and the thread open, under its passage.

use tau_protocol::{Canvas, Color, Length, Node, Overflow, Paint, Position, Shape, Sides, Stroke, ViewBox, div, size, text};

use crate::text::Page;
use crate::{
    ACCENT, ASK, BLUE, CARD_HEIGHT, CARDED, ENTRY, FLASHCARD, HIGHLIGHT, KEYS, MARKER, NOTE, PAGE, PAN, PROPOSED, Proposed, Reader, Said, block, deck,
    overlaps, thread,
};

impl Reader {
    pub(crate) fn peek(&self, page: usize, quote: &str) -> Option<String> {
        let key = (page, quote.to_string());
        if let Some(known) = self.peeks.borrow().get(&key) {
            return known.clone();
        }
        let path = self.path.as_deref()?;
        let shown = find(&self.pages, page.saturating_sub(1), quote).map(|(on, range)| {
            let at = &self.pages[on];
            let marks: Vec<(f32, f32, f32, f32)> = at.boxes(range).iter().map(|b| (b.x, b.y, b.width, b.height)).collect();
            thread::peek(path, on + 1, at.width, at.height, &marks)
        });
        self.peeks.borrow_mut().insert(key, shown.clone());
        shown
    }
}

pub(crate) fn find(pages: &[Page], wanted: usize, quote: &str) -> Option<(usize, std::ops::Range<usize>)> {
    let mut order: Vec<usize> = (0..pages.len()).collect();
    order.sort_by_key(|ix| ix.abs_diff(wanted));
    order.into_iter().find_map(|ix| pages[ix].find(quote).map(|range| (ix, range)))
}

fn side(body: &str) -> Node {
    Node::Typst {
        source: format!(
            "#set page(margin: 0pt)\n#set text(top-edge: \"ascender\", bottom-edge: \"descender\")\n#align(center, box(align(left)[\n{}\n]))",
            body.trim()
        ),
        whole: true,
    }
}

fn paint(rgb: u32, alpha: u8) -> Paint {
    Paint::Rgba(rgb | alpha as u32)
}

pub(crate) fn at(top: Option<f32>, bottom: Option<f32>, left: f32, width: f32) -> tau_protocol::Style {
    tau_protocol::Style {
        position: Some(Position::Absolute),
        inset: Sides { top: top.map(Length::Percent), left: Some(Length::Percent(left)), right: None, bottom: bottom.map(Length::Percent) },
        width: Some(Length::Percent(width)),
        ..tau_protocol::Style::default()
    }
}

impl Reader {
    pub(crate) fn layout(&self) -> Node {
        let empty = match (&self.failed, self.loading) {
            (Some(failed), _) if self.pages.is_empty() => text(failed.clone()).color(Color::Danger).into(),
            (_, true) => text("Reading the PDF…").color(Color::Dim).into(),
            _ => text("It has no pages.").color(Color::Dim).into(),
        };
        let blocks = Node::Blocks { empty: Some(Box::new(empty)) };
        let pages = div().grow().on_keys(KEYS).on_pan(PAN).child(blocks);
        let mut layout = div().grow().row();
        if self.outlining && !self.outline.is_empty() {
            layout = layout.child(self.contents());
        }
        layout.child(pages).into()
    }

    fn current(&self) -> Option<usize> {
        let (block_at, at) = self.place?;
        self.outline.iter().rposition(|entry| (block(entry.page), entry.at) <= (block_at, at + 0.02))
    }

    fn contents(&self) -> Node {
        let current = self.current();
        let entries = self.outline.iter().enumerate().map(|(i, entry)| {
            let here = current == Some(i);
            let title = text(entry.title.clone()).size(size::SMALL).color(if here { Color::Foreground } else { Color::Muted });
            let title = if here || entry.depth == 0 { title.bold() } else { title };
            div()
                .row()
                .gap(8)
                .pad(8, 3)
                .round(4)
                .press(format!("{ENTRY}{i}"))
                .hover(Color::Background)
                .fill(here.then_some(Color::Background))
                .style(|s| s.margin.left = Some(Length::of(12. * entry.depth.min(4) as f32)))
                .child(div().grow().child(title))
        });
        let list = div().gap(1).pad(6, 8).children(entries).style(|s| {
            (s.grow, s.min_height, s.overflow_y) = (Some(1.), Some(Length::Rem(0.)), Some(Overflow::Scroll));
        });
        div()
            .fill(Color::Surface)
            .style(|s| {
                (s.width, s.shrink) = (Some(Length::of(260.)), Some(0.));
                s.border =
                    Some(tau_protocol::Border { width: Sides { right: Some(Length::Px(1.)), ..Sides::default() }, color: Color::Border.into(), dashed: false });
            })
            .child(div().row().pad(14, 10).child(text("Contents").size(size::SMALL).bold().color(Color::Muted)))
            .child(list)
            .into()
    }

    pub(crate) fn page(&self, ix: usize) -> Node {
        let page = &self.pages[ix];
        let path = self.path.as_deref().unwrap_or_default();
        let marks = Canvas {
            style: tau_protocol::Style { height: Some(Length::Percent(100.)), ..at(Some(0.), None, 0., 100.) },
            view: Some(ViewBox { x: 0., y: 0., width: page.width, height: page.height }),
            shapes: self.marks(ix),
            ..Canvas::default()
        }
        .on_drag(format!("{PAGE}{ix}"))
        .on_secondary(format!("{PAGE}{ix}"));
        let sheet = div()
            .style(|s| {
                s.width = Some(Length::Percent(100. * self.zoom));
                s.margin.left = Some(Length::Percent(if self.zoom < 1. { 50. * (1. - self.zoom) } else { -self.pan }));
                s.aspect = Some(page.width / page.height.max(1.));
                s.background = Some(tau_protocol::Background::Paint(Paint::Rgba(0xffffffff)));
                s.position = Some(Position::Relative);
                s.shrink = Some(0.);
            })
            .shadow()
            .child(Node::Pdf { path: path.to_string(), page: ix as u32 + 1 })
            .child(marks)
            .children(self.hint(ix))
            .children(self.notes(ix))
            .children(self.card(ix));
        sheet.into()
    }

    pub(crate) fn marks(&self, ix: usize) -> Vec<Shape> {
        let page = &self.pages[ix];
        let mut shapes = vec![];
        let mut mark = |range: (usize, usize), rgb: u32, fill: u8, line: u8| {
            for b in page.boxes(range.0..range.1) {
                shapes.push(Shape::Rect {
                    x: b.x - 1.5,
                    y: b.y - 1.,
                    width: b.width + 3.,
                    height: b.height + 2.,
                    radius: 1.5,
                    fill: Some(paint(rgb, fill)),
                    stroke: (line > 0).then(|| Stroke { paint: paint(rgb, line), width: 0.6, dashed: false }),
                });
            }
        };
        for (_, glyphs) in self.highlights.iter().filter(|(page, _)| *page == ix) {
            mark(*glyphs, MARKER, 0x80, 0);
        }
        for (_, glyphs) in self.carded.iter().filter(|(page, _)| *page == ix) {
            mark(*glyphs, CARDED, 0x30, 0);
        }
        for (k, thread) in self.threads.iter().enumerate().filter(|(_, thread)| thread.page == ix) {
            if self.open == Some(k) {
                mark(thread.glyphs, ACCENT, 0x2c, 0);
            } else {
                mark(thread.glyphs, NOTE, 0x26, 0);
            }
        }
        for making in self.making.iter().filter(|making| making.page == ix) {
            mark(making.glyphs, BLUE, 0x20, 0x90);
        }
        if let Some((_, from, to)) = self.pointed.filter(|(page, ..)| *page == ix) {
            mark((from, to), ACCENT, 0x40, 0xff);
        }
        if let Some((_, from, to)) = self.selected().filter(|(page, ..)| *page == ix) {
            mark((from, to), BLUE, 0x38, 0);
        }
        shapes
    }

    fn hint(&self, ix: usize) -> Option<Node> {
        let (_, from, to) = self.selection.filter(|(page, ..)| *page == ix)?;
        let page = &self.pages[ix];
        let b = page.boxes(from..to).last().cloned()?;
        let style = at(Some((b.y + b.height) / page.height.max(1.) * 100. + 0.3), None, b.x / page.width.max(1.) * 100., 40.);
        let chip = |key: &str, label: &str, press: &str| {
            div()
                .row()
                .gap(5)
                .pad(6, 2)
                .round(4)
                .press(press)
                .hover(Color::Background)
                .style(|s| {
                    (s.align, s.justify) = (Some(tau_protocol::Align::Center), Some(tau_protocol::Justify::Center));
                    s.width = Some(Length::of(96.));
                })
                .child(text(key).size(size::SMALL).bold().mono().color(Color::Accent))
                .child(text(label).size(size::SMALL).color(Color::Muted))
        };
        let bar = div()
            .row()
            .gap(2)
            .pad(3, 2)
            .round(6)
            .fill(Color::Surface)
            .border(Color::Border)
            .shadow()
            .style(|s| s.align = Some(tau_protocol::Align::Center))
            .child(chip("1", "Ask", ASK))
            .child(chip("2", "Highlight", HIGHLIGHT))
            .child(chip("3", "Flashcard", FLASHCARD));
        Some(
            div()
                .id(format!("hint:{ix}:{from}:{to}"))
                .row()
                .child(bar)
                .style(|s| {
                    (s.position, s.inset, s.width) = (style.position, style.inset, style.width);
                    s.raised = Some(true);
                })
                .into(),
        )
    }

    pub(crate) fn notes(&self, ix: usize) -> Vec<Node> {
        let page = &self.pages[ix];
        let below = |glyphs: (usize, usize), said: Node| -> Option<Node> {
            let b = page.boxes(glyphs.0..glyphs.1).last().cloned()?;
            let style = at(Some((b.y + b.height) / page.height.max(1.) * 100. + 0.3), None, b.x / page.width.max(1.) * 100., 50.);
            let chip = div().pad(8, 3).round(6).fill(Color::Surface).border(Color::Border).shadow().child(said);
            Some(
                div()
                    .row()
                    .child(chip)
                    .style(|s| {
                        (s.position, s.inset, s.width) = (style.position, style.inset, style.width);
                        s.raised = Some(true);
                    })
                    .into(),
            )
        };
        let dots = &"..."[..self.dots as usize % 3 + 1];
        let mut notes: Vec<Node> = self
            .making
            .iter()
            .filter(|making| making.page == ix)
            .filter_map(|making| {
                let writing = div()
                    .row()
                    .child(text("Writing a flashcard").size(size::SMALL).color(Color::Muted))
                    .child(div().style(|s| s.width = Some(Length::of(14.))).child(text(dots).size(size::SMALL).color(Color::Muted)));
                below(making.glyphs, writing.into())
            })
            .collect();
        if let Some(note) = self.made.as_ref().filter(|note| note.page == ix) {
            let said = match &note.said {
                Said::Adding { .. } => text("Adding…").size(size::SMALL).color(Color::Muted),
                Said::Added(1) => text("Flashcard added").size(size::SMALL).color(Color::Success),
                Said::Added(n) => text(format!("{n} flashcards added")).size(size::SMALL).color(Color::Success),
                Said::Failed(why) => text(why.clone()).size(size::SMALL).color(Color::Danger),
            };
            notes.extend(below(note.glyphs, said.into()));
        }
        for (k, card) in self.proposed.iter().enumerate().filter(|(_, card)| card.page == ix) {
            notes.push(self.proposal(k, card));
        }
        if let Some((_, glyphs)) = self.seeing.filter(|(on, _)| *on == ix) {
            notes.push(self.seen(ix, glyphs));
        }
        notes
    }

    fn beneath(&self, ix: usize, glyphs: (usize, usize)) -> tau_protocol::Style {
        let page = &self.pages[ix];
        let boxes = page.boxes(glyphs.0..glyphs.1);
        let (h, w) = (page.height.max(1.), page.width.max(1.));
        let bottom = boxes.iter().map(|b| (b.y + b.height) / h * 100.).fold(0., f32::max);
        let z = self.zoom.max(1.);
        let shown = (self.pan / z, (self.pan + 100.) / z);
        let (from, to) = boxes.iter().fold((f32::MAX, 0f32), |(from, to), b| (from.min(b.x), to.max(b.x + b.width)));
        let column = ((to - from) / w * 100. + 4.).clamp(38., 90.);
        let wide = column.min(shown.1 - shown.0 - 6. / z);
        let left = (from / w * 100. - 2.).clamp(shown.0 + 3. / z, (shown.1 - wide - 3. / z).max(shown.0));
        at(Some(bottom + 1.), None, left, wide)
    }

    pub(crate) fn seen(&self, ix: usize, glyphs: (usize, usize)) -> Node {
        let style = self.beneath(ix, glyphs);
        let path = self.path.as_deref().unwrap_or_default();
        let cards: Vec<&deck::Made> =
            self.deck.iter().filter(|made| made.path == path && made.page == ix + 1 && made.glyphs.is_some_and(|had| overlaps(had, glyphs))).collect();
        let list = div().gap(10).style(|s| {
            (s.shrink, s.min_height, s.overflow_y) = (Some(1.), Some(Length::Rem(0.)), Some(Overflow::Scroll));
        });
        let list = match cards.is_empty() {
            true => list.child(text("Its card isn't in the deck any more.").size(size::SMALL).color(Color::Dim)),
            false => list.children(cards.iter().enumerate().map(|(i, made)| {
                let card = div().gap(10).child(side(&made.front)).child(div().rule(Color::Border)).child(side(&made.back));
                match i {
                    0 => card,
                    _ => card.rule(Color::Border).pad(0, 10),
                }
            })),
        };
        let title = if cards.len() > 1 { format!("{} flashcards", cards.len()) } else { "Flashcard".into() };
        let head = div()
            .row()
            .child(text(title).size(size::SMALL).bold().color(Color::Muted))
            .child(div().grow())
            .child(text("Esc").size(size::SMALL).bold().mono().color(Color::Dim));
        div()
            .gap(10)
            .pad(14, 10)
            .round(6)
            .fill(Color::Surface)
            .border(Color::Border)
            .shadow()
            .child(head)
            .child(list)
            .id(format!("seeing:{ix}:{}:{}", glyphs.0, glyphs.1))
            .style(|s| {
                (s.position, s.inset, s.width) = (style.position, style.inset, style.width);
                s.max_height = Some(Length::Rem(28.));
                s.raised = Some(true);
            })
            .into()
    }

    fn proposal(&self, k: usize, proposed: &Proposed) -> Node {
        let style = self.beneath(proposed.page, proposed.glyphs);
        let last = k + 1 == self.proposed.len();
        let many = proposed.cards.len() > 1;
        let choice = |key: Option<&str>, label: &str, press: String, color: Color| {
            div()
                .row()
                .gap(5)
                .pad(8, 3)
                .round(4)
                .press(press)
                .hover(Color::Background)
                .style(|s| s.align = Some(tau_protocol::Align::Center))
                .children(key.map(|key| text(key).size(size::SMALL).bold().mono().color(Color::Dim)))
                .child(text(label).size(size::SMALL).bold().color(color))
        };
        let keyed = |key| last.then_some(key);
        let cards = proposed.cards.iter().enumerate().map(|(i, (front, back))| {
            let known = self.known(front);
            let add = match known {
                true => div().pad(8, 3).child(text("In the deck already").size(size::SMALL).color(Color::Dim)),
                false => choice(None, "Add", format!("{PROPOSED}add:{k}:{i}"), Color::Accent),
            };
            let own = div()
                .row()
                .gap(4)
                .style(|s| s.justify = Some(tau_protocol::Justify::End))
                .child(choice(None, "Discard", format!("{PROPOSED}discard:{k}:{i}"), Color::Muted))
                .child(add);
            let card = div().gap(10).child(side(front)).child(div().rule(Color::Border)).child(side(back));
            let card = match known && !many {
                true => card.child(text("In the deck already: adding skips it").size(size::SMALL).color(Color::Dim)),
                false => card,
            };
            match many {
                true => div().gap(6).pad(12, 10).round(6).border(Color::Border).fill(Color::Background).child(card).child(own),
                false => card,
            }
        });
        let all = if many { " all" } else { "" };
        let choices = div()
            .row()
            .gap(4)
            .style(|s| s.justify = Some(tau_protocol::Justify::End))
            .child(div().grow())
            .child(choice(keyed("Esc"), &format!("Discard{all}"), format!("{PROPOSED}discard:{k}"), Color::Muted))
            .child(choice(keyed("↵"), &format!("Add{all}"), format!("{PROPOSED}add:{k}"), Color::Accent));
        let list = div().gap(10).children(cards).style(|s| {
            (s.shrink, s.min_height, s.overflow_y) = (Some(1.), Some(Length::Rem(0.)), Some(Overflow::Scroll));
        });
        div()
            .gap(10)
            .pad(14, 10)
            .round(6)
            .fill(Color::Surface)
            .border(Color::Border)
            .shadow()
            .child(list)
            .child(choices)
            .id(format!("proposed:{}:{}:{}", proposed.page, proposed.glyphs.0, proposed.glyphs.1))
            .style(|s| {
                (s.position, s.inset, s.width) = (style.position, style.inset, style.width);
                s.max_height = Some(Length::Rem(28.));
                s.raised = Some(true);
            })
            .into()
    }

    pub(crate) fn card(&self, ix: usize) -> Option<Node> {
        let thread = self.open.and_then(|k| self.threads.get(k)).filter(|thread| thread.page == ix)?;
        let style = self.beneath(ix, thread.glyphs);
        let working = self.working.contains(&thread.agent);
        let last = thread.turns.len().saturating_sub(1);
        let mut turns: Vec<Node> = vec![];
        for (i, turn) in thread.turns.iter().enumerate() {
            let working = working && i == last;
            let (shown, cards) = thread::carded_in(&turn.answer);
            let mut answer: Vec<Node> = vec![];
            if !shown.is_empty() {
                answer.push(Node::Typst { source: thread::linked(&shown, |page, quote| self.peek(page, quote)), whole: false });
            }
            if turn.answer.contains("```card") {
                let made = match (cards.len(), working) {
                    (0, true) => text("Writing a flashcard…").size(size::SMALL).color(Color::Muted),
                    (0, false) => text("No flashcard came of it").size(size::SMALL).color(Color::Dim),
                    (1, _) => text("Wrote a flashcard").size(size::SMALL).color(Color::Dim),
                    (n, _) => text(format!("Wrote {n} flashcards")).size(size::SMALL).color(Color::Dim),
                };
                answer.push(made.into());
            }
            turns.push(tau_sdk::typst::turn(&turn.asked, answer, working).into());
        }
        let placeholder = if thread.turns.is_empty() { "Ask about this…" } else { "Ask more…" };
        let field = div().child(Node::Field { id: ASK.into(), placeholder: placeholder.into() });
        let said = match &self.failed {
            Some(failed) => Some(text(failed.clone()).size(size::SMALL).color(Color::Danger)),
            None if self.wait => Some(text("Wait for the answer, then ask again (what you wrote is kept)").size(size::SMALL).color(Color::Warning)),
            None => None,
        };
        let said_so_far = div().id(format!("thread:{}:{}", thread.agent, self.opened)).gap(10).children(turns).style(|s| {
            (s.grow, s.shrink, s.min_height, s.overflow_y) = (Some(1.), Some(1.), Some(Length::Rem(0.)), Some(Overflow::Latest));
        });
        let asked = !thread.turns.is_empty();
        let card = div()
            .id(format!("card:{}:{}", thread.agent, self.opened))
            .gap(4)
            .pad(12, 6)
            .round(6)
            .fill(Color::Surface)
            .border(Color::Border)
            .shadow()
            .children((!thread.turns.is_empty()).then_some(said_so_far))
            .child(field)
            .children(said);
        Some(
            card.style(|s| {
                (s.position, s.inset, s.width) = (style.position, style.inset, style.width);
                s.max_height = Some(Length::Rem(CARD_HEIGHT));
                if asked {
                    s.height = Some(Length::Rem(CARD_HEIGHT));
                }
                s.raised = Some(true);
            })
            .into(),
        )
    }
}
