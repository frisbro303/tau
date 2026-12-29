//! How Cards looks: the card under review, its answer and the ratings, the menu, and an
//! empty deck.

use super::*;

fn typst(body: &str) -> Node {
    let source = format!(
        "#set page(margin: 0pt)\n#set text(size: 1.15em, top-edge: \"ascender\", bottom-edge: \"descender\")\n#align(center, box(align(left)[\n{}\n]))",
        body.trim()
    );
    Node::Typst { source, whole: true }
}

pub(super) fn mended(peek: &str) -> String {
    let Some((head, body)) = peek.split_once('\n') else { return peek.to_string() };
    let Some((before, rest)) = head.split_once(", margin: (top: ") else { return peek.to_string() };
    let Some((top, after)) = rest.split_once(", rest: 0pt)") else { return peek.to_string() };
    let Some((image, lit)) = body.split_once('\n') else { return peek.to_string() };
    let image = image.strip_prefix('#').unwrap_or(image);
    format!("{before}, margin: 0pt{after}\n#place(top + left, dy: {top}, box(width: 100%, height: 4000pt)[\n#place(top + left, {image})\n{lit}])")
}

fn source_link(source: &Source) -> Node {
    let name = source.path.rsplit('/').next().unwrap_or(&source.path);
    let whole = format!(
        "#set page(width: 360pt, height: auto, margin: 0pt, fill: white)\n#image(\"{}\", page: {}, width: 100%)",
        escaped(&source.path),
        source.page.max(1)
    );
    let peek = source.peek.as_deref().map(mended);
    let peek = format!("{}{}", PEEK.escape_unicode(), escaped(peek.as_deref().unwrap_or(&whole)));
    let shown = format!("{}, p. {}", name, source.page).replace('\\', "\\\\").replace('[', "\\[").replace(']', "\\]").replace('#', "\\#");
    let source = format!(
        "#set page(margin: 0pt)\n#set text(size: 0.85em, fill: tau-theme.muted, top-edge: \"ascender\", bottom-edge: \"descender\")\n#set align(center)\nFrom #link(\"tau-press:source{peek}\")[_{shown}_]"
    );
    Node::Typst { source, whole: true }
}

fn button(label: &str, key: &str, color: Color, press: &str) -> tau_protocol::Div {
    div()
        .gap(2)
        .pad(14, 8)
        .round(8)
        .press(press)
        .hover(Color::Surface)
        .style(|s| {
            (s.grow, s.max_width, s.justify) = (Some(1.), Some(Length::Rem(9.)), Some(Justify::Center));
            s.align = Some(tau_protocol::Align::Center);
        })
        .child(text(label).bold().color(color))
        .child(text(key).size(size::SMALL).color(Color::Dim))
}

fn item(label: &str, color: Color, press: &str) -> Node {
    div().pad(10, 6).round(6).press(press).hover(Color::Surface).child(text(label).color(color)).into()
}

impl Cards {
    pub(super) fn layout(&self) -> Node {
        let body = div().grow().center().style(|s| {
            (s.position, s.width, s.min_height) = (Some(Position::Relative), Some(Length::Percent(100.)), Some(Length::Rem(0.)));
        });
        let ready = self.read && self.clock.is_some();
        let body = match (self.page, self.wall().filter(|_| ready)) {
            (Page::Stats, Some(now)) => body.child(pages::stats(&self.deck(), now, self.offset(), &self.settings, self.history_days, self.forecast_days)),
            (Page::Settings, _) => body.child(pages::settings(self.learning())),
            _ => self.review(body),
        };
        div().grow().on_keys(KEYS).child(pages::bar(self.page)).child(body).into()
    }

    fn review(&self, shell: tau_protocol::Div) -> tau_protocol::Div {
        let card = match (&self.card(), self.read && self.clock.is_some()) {
            (_, false) => return shell.child(div().pad(0, 48).child(text("Loading…").color(Color::Muted))),
            (None, true) => return shell.child(self.empty()),
            (Some(card), true) => card.clone(),
        };
        let mut area = div().gap(16).center().style(|s| {
            (s.width, s.max_width) = (Some(Length::Percent(100.)), Some(Length::of(600.)));
            s.margin.top = Some(Length::Rem(2.));
        });
        area = area.child(div().pad(0, 24).style(|s| s.width = Some(Length::Percent(100.))).child(typst(&card.front)));
        if self.revealed {
            area = area
                .child(div().rule(Color::Border).style(|s| s.width = Some(Length::Percent(100.))))
                .child(div().pad(0, 24).style(|s| s.width = Some(Length::Percent(100.))).child(typst(&card.back)))
                .children(card.source.as_ref().map(|source| div().style(|s| s.width = Some(Length::Percent(100.))).child(source_link(source))));
        }
        if let Some(asking) = self.asking.as_ref().filter(|asking| asking.shown && asking.card == card.id) {
            area = area.child(div().pad(0, 8).style(|s| s.width = Some(Length::Percent(100.))).child(ask::widget(asking, self.ask_failed.as_deref())));
        }
        let scroll = div().grow().pad(20, 0).center().child(area).style(|s| {
            (s.width, s.overflow_y, s.min_height) = (Some(Length::Percent(100.)), Some(Overflow::Scroll), Some(Length::Rem(0.)));
        });
        let actions = if self.revealed {
            div()
                .row()
                .gap(10)
                .style(|s| (s.width, s.justify) = (Some(Length::Percent(100.)), Some(Justify::Center)))
                .child(button("Again", "1", Color::Danger, "rate:1"))
                .child(button("Hard", "2", Color::Warning, "rate:2"))
                .child(button("Good", "3", Color::Success, "rate:3"))
                .child(button("Easy", "4", Color::Link, "rate:4"))
        } else {
            div().row().style(|s| (s.width, s.justify) = (Some(Length::Percent(100.)), Some(Justify::Center))).child(
                button("Show answer", "Space", Color::Accent, "reveal").style(|s| (s.grow, s.max_width, s.min_width) = (None, None, Some(Length::Rem(16.)))),
            )
        };
        let bottom = div().pad(20, 20).style(|s| (s.width, s.max_width) = (Some(Length::Percent(100.)), Some(Length::of(600.)))).center().child(actions);
        shell.child(scroll).child(bottom).child(self.menu())
    }

    fn menu(&self) -> Node {
        let dots = div().pad(8, 2).round(6).press("menu").hover(Color::Surface).child(text("⋯").size(size::HEADING).color(Color::Muted));
        let mut menu = div().style(|s| {
            s.position = Some(Position::Absolute);
            s.inset = Sides { top: Some(Length::of(8.)), right: Some(Length::of(20.)), ..Sides::default() };
            s.align = Some(tau_protocol::Align::End);
            s.raised = Some(true);
        });
        menu = menu.child(dots);
        if self.menu {
            let popover = div()
                .pad(4, 4)
                .round(8)
                .fill(Color::Background)
                .border(Color::Border)
                .shadow()
                .style(|s| s.width = Some(Length::of(180.)))
                .child(item("Ask about it (A)", Color::Foreground, "ask"))
                .child(item("Reset as new", Color::Foreground, "reset"))
                .child(item(&format!("Defer (+{} days)", self.settings.defer_days), Color::Foreground, "defer"))
                .child(item("Delete", Color::Danger, "delete"));
            menu = menu.child(popover);
        }
        menu.into()
    }

    fn empty(&self) -> Node {
        let deck = self.deck();
        let now = self.wall().unwrap_or_default();
        let new_left = deck.cards.iter().any(|card| card.state.due <= now && !deck.introduced(card));
        let (said, more) = match (deck.cards.is_empty(), new_left) {
            (true, _) => ("No cards yet.", "Select a passage in the reader and press 3: the model writes a card from it."),
            (false, true) => ("No cards due.", "That's today's new cards: the rest come tomorrow."),
            (false, false) => ("No cards due.", "Great work, you're all caught up."),
        };
        let failed = self.failed.as_ref().map(|failed| text(failed.clone()).size(size::SMALL).color(Color::Danger));
        div()
            .grow()
            .gap(8)
            .center()
            .style(|s| s.justify = Some(Justify::Center))
            .child(text(said).color(Color::Muted))
            .child(text(more).size(size::SMALL).color(Color::Dim))
            .children(failed)
            .into()
    }
}

tau_sdk::app!(Cards);
