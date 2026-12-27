mod deck;
mod fsrs;

use serde_json::{Value, json};
use tau_protocol::{Cmd, Color, Entry, Flags, Justify, Key, Length, Manifest, Msg, Node, Overflow, Position, Sides, Tool, View, div, size, text};
use tau_sdk::App;

use deck::{Card, Deck, Op, Source};
use fsrs::Rating;

pub const DECK: &str = "~/.tau/cards.jsonl";
const KEYS: &str = "cards";
const POLL: &str = "poll";
const POLL_EVERY: u64 = 3000;
const RETENTION: f64 = 0.9;
const NEW_PER_DAY: usize = 20;
const DEFER_DAYS: i64 = 2;
const PEEK: char = '\u{1f}';

#[derive(Default)]
pub struct Cards {
    ops: Vec<Op>,
    pending: Vec<Op>,
    read: bool,
    clock: Option<(i64, i64, u64)>,
    now: u64,
    current: Option<String>,
    revealed: bool,
    menu: bool,
    polling: bool,
    failed: Option<String>,
}

impl App for Cards {
    fn manifest() -> Manifest {
        let review = Entry { id: "review".into(), name: "Review cards".into(), about: "the flashcards due today".into(), one: true, ..Entry::default() };
        let add = Tool {
            name: "add".into(),
            description: "Propose a flashcard for the user's deck, reviewed in tau's Cards (spaced repetition): it's shown to them, \
                          and added if they accept it. Front and back are Typst markup: a question that tests one idea, and its short \
                          answer. Give its `source` if it comes from a PDF."
                .into(),
            input: json!({
                "type": "object",
                "properties": {
                    "front": { "type": "string", "description": "The question, in Typst." },
                    "back": { "type": "string", "description": "The answer, in Typst." },
                    "source": {
                        "type": "object",
                        "description": "Where it's from: the PDF's full path, the page (from 1), and a few words copied exactly from that page.",
                        "properties": { "path": { "type": "string" }, "page": { "type": "integer" }, "quote": { "type": "string" } },
                        "required": ["path", "page"],
                    },
                },
                "required": ["front", "back"],
            }),
            asks: true,
        };
        Manifest { commands: vec![review], tools: vec![add], ..tau_sdk::manifest("cards") }
    }

    fn init(_: Flags) -> (Self, Vec<Cmd>) {
        (Cards::default(), vec![Cmd::Clock, Cmd::Read(DECK.into()), Cmd::FocusField(KEYS.into())])
    }

    fn update(&mut self, msg: Msg, now: u64) -> Vec<Cmd> {
        self.now = now;
        let mut out = vec![];
        match msg {
            Msg::Call { tool, input } if tool == "add" => return added(&input, now),
            Msg::Clock { utc, offset } => {
                self.clock = Some((utc * 1000, i64::from(offset) * 60_000, now));
                self.pick();
            }
            Msg::Read { path, text } if path == DECK => {
                self.read = true;
                self.ops = text.map(|text| deck::parse(&text)).unwrap_or_default();
                self.pending.retain(|op| !self.ops.contains(op));
                self.pick();
                self.poll(&mut out);
            }
            Msg::Wrote { path, done: Err(why) } if path == DECK => self.failed = Some(format!("Couldn't save: {why}")),
            Msg::Woke(tag) if tag == POLL => {
                self.polling = false;
                out.push(Cmd::Read(DECK.into()));
            }
            Msg::Key { key, .. } => self.key(key, &mut out),
            Msg::Pressed(press) => self.pressed(&press, &mut out),
            _ => {}
        }
        out
    }

    fn view(&self) -> View {
        let due = self.wall().map_or(0, |now| self.deck().due(now, self.offset(), NEW_PER_DAY));
        let title = if due > 0 { format!("Cards · {due} due") } else { "Cards".into() };
        View { title, listed: true, ui: Some(self.layout()), ..View::default() }
    }

    fn save(&self) -> Option<String> {
        Some("{}".into())
    }
}

fn added(input: &Value, now: u64) -> Vec<Cmd> {
    let (Some(front), Some(back)) = (input["front"].as_str(), input["back"].as_str()) else {
        return vec![Cmd::Answer(Err("give both `front` and `back`".into()))];
    };
    let source = serde_json::from_value::<Source>(input["source"].clone()).ok().filter(|source| source.path.starts_with('/') || source.path.starts_with("~/"));
    let id = format!("{}-{now}-{}", source.as_ref().map_or("tool", |source| source.path.as_str()), front.len() + back.len());
    let op = Op::Add { id, front: front.into(), back: back.into(), source, t: 0 };
    let line = serde_json::to_string(&op).unwrap_or_default();
    vec![Cmd::Append { path: DECK.into(), text: format!("{line}\n") }, Cmd::Answer(Ok("Added to the deck.".into()))]
}

impl Cards {
    fn poll(&mut self, out: &mut Vec<Cmd>) {
        if self.current.is_none() && !self.polling {
            self.polling = true;
            out.push(Cmd::Wake { after: POLL_EVERY, tag: POLL.into() });
        }
    }

    fn wall(&self) -> Option<i64> {
        self.clock.map(|(utc, _, at)| utc + (self.now.saturating_sub(at)) as i64)
    }

    fn offset(&self) -> i64 {
        self.clock.map_or(0, |(_, offset, _)| offset)
    }

    fn deck(&self) -> Deck {
        Deck::replay(self.ops.iter().chain(&self.pending), RETENTION, self.offset())
    }

    fn card(&self) -> Option<Card> {
        let id = self.current.as_ref()?;
        self.deck().get(id).cloned()
    }

    fn pick(&mut self) {
        let Some(now) = self.wall() else { return };
        if !self.read {
            return;
        }
        let deck = self.deck();
        if self.current.as_ref().is_some_and(|id| deck.get(id).is_some()) {
            return;
        }
        self.current = deck.next(now, self.offset(), NEW_PER_DAY).map(|card| card.id.clone());
        (self.revealed, self.menu) = (false, false);
    }

    fn next(&mut self, out: &mut Vec<Cmd>) {
        self.current = None;
        self.pick();
        self.poll(out);
    }

    fn apply(&mut self, op: Op, out: &mut Vec<Cmd>) {
        let line = serde_json::to_string(&op).unwrap_or_default();
        self.pending.push(op);
        out.push(Cmd::Append { path: DECK.into(), text: format!("{line}\n") });
        self.next(out);
    }

    fn rate(&mut self, rating: Rating, out: &mut Vec<Cmd>) {
        let (Some(id), Some(t)) = (self.current.clone(), self.wall()) else { return };
        self.apply(Op::Review { id, rating: rating as u8, t }, out);
    }

    fn key(&mut self, key: Key, out: &mut Vec<Cmd>) {
        if self.current.is_none() {
            return;
        }
        match key {
            Key::Escape => self.menu = false,
            Key::Char(' ') if self.revealed => self.rate(Rating::Good, out),
            Key::Char(' ') | Key::Enter => self.revealed = true,
            Key::Char(c) if self.revealed => {
                if let Some(rating) = c.to_digit(10).and_then(|n| Rating::from(n as u8)) {
                    self.rate(rating, out);
                }
            }
            _ => {}
        }
    }

    fn pressed(&mut self, press: &str, out: &mut Vec<Cmd>) {
        out.push(Cmd::FocusField(KEYS.into()));
        let (Some(id), Some(t)) = (self.current.clone(), self.wall()) else { return };
        match press {
            "reveal" => self.revealed = true,
            "menu" => self.menu = !self.menu,
            "reset" => self.apply(Op::Reset { id, t }, out),
            "defer" => self.apply(Op::Defer { id, days: DEFER_DAYS, t }, out),
            "delete" => self.apply(Op::Delete { id }, out),
            "source" => {
                if let Some(source) = self.card().and_then(|card| card.source) {
                    let at = json!({ "page": source.page, "quote": source.quote });
                    out.push(Cmd::Start { plugin: "reader".into(), props: json!({ "path": source.path, "show": true, "at": at }) });
                }
            }
            rate => {
                if let Some(rating) = rate.strip_prefix("rate:").and_then(|n| n.parse().ok()).and_then(Rating::from) {
                    self.rate(rating, out);
                }
            }
        }
    }
}

fn typst(body: &str) -> Node {
    let source =
        format!("#set page(margin: 0pt)\n#set text(size: 1.15em, top-edge: \"ascender\", bottom-edge: \"descender\")\n#set align(center)\n{}", body.trim());
    Node::Typst { source, whole: true }
}

fn escaped(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n")
}

fn source_link(source: &Source) -> Node {
    let name = source.path.rsplit('/').next().unwrap_or(&source.path);
    let whole = format!(
        "#set page(width: 360pt, height: auto, margin: 0pt, fill: white)\n#image(\"{}\", page: {}, width: 100%)",
        escaped(&source.path),
        source.page.max(1)
    );
    let peek = format!("{}{}", PEEK.escape_unicode(), escaped(source.peek.as_deref().unwrap_or(&whole)));
    let shown = format!("{}, p. {}", name, source.page).replace('\\', "\\\\").replace('[', "\\[").replace(']', "\\]").replace('#', "\\#");
    let source = format!(
        "#set page(margin: 0pt)\n#set text(size: 0.85em, fill: tau-theme.muted)\n#set align(center)\nFrom #link(\"tau-press:source{peek}\")[_{shown}_]"
    );
    Node::Typst { source, whole: true }
}

fn button(label: &str, key: &str, color: Color, press: &str) -> Node {
    div()
        .row()
        .gap(6)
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
        .into()
}

fn item(label: &str, color: Color, press: &str) -> Node {
    div().pad(10, 6).round(6).press(press).hover(Color::Surface).child(text(label).color(color)).into()
}

impl Cards {
    fn layout(&self) -> Node {
        let shell = div().grow().center().style(|s| s.position = Some(Position::Relative)).on_keys(KEYS);
        let card = match (&self.card(), self.read && self.clock.is_some()) {
            (_, false) => return shell.child(div().pad(0, 48).child(text("Loading…").color(Color::Muted))).into(),
            (None, true) => return shell.child(self.empty()).into(),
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
            div().row().child(button("Show answer", "Space", Color::Accent, "reveal")).style(|s| s.min_width = Some(Length::Rem(16.)))
        };
        let bottom = div().pad(20, 20).style(|s| (s.width, s.max_width) = (Some(Length::Percent(100.)), Some(Length::of(600.)))).center().child(actions);
        shell.child(scroll).child(bottom).child(self.menu()).into()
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
                .child(item("Push to learning", Color::Foreground, "reset"))
                .child(item(&format!("Defer (+{DEFER_DAYS} days)"), Color::Foreground, "defer"))
                .child(item("Delete", Color::Danger, "delete"));
            menu = menu.child(popover);
        }
        menu.into()
    }

    fn empty(&self) -> Node {
        let none = self.deck().cards.is_empty();
        let (said, more) = if none {
            ("No cards yet.", "Select a passage in the reader and press 3: the model writes a card from it.")
        } else {
            ("No cards due.", "Great work, you're all caught up.")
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
