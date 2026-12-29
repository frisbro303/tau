mod ask;
mod deck;
mod fsrs;
mod pages;
mod skill;
mod stats;
mod train;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tau_protocol::{
    Agent, AgentId, Cmd, Color, Command, Entry, Flags, Heard, Justify, Key, Length, Manifest, Msg, Node, Overflow, Part, Position, Setup, Sides, Skill, View,
    div, size, text,
};
use tau_sdk::typst::escaped;
use tau_sdk::{App, Calls, files};

use deck::{Card, Deck, Op, Source};
use fsrs::{Rating, Weights};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use train::Training;

pub const DECK: &str = deck_log::FILE;
const KEYS: &str = "cards";
const POLL: &str = "poll";
const POLL_EVERY: u64 = 3000;
const PEEK: char = '\u{1f}';

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    retention: u32,
    new_per_day: usize,
    defer_days: i64,
    #[serde(default = "yes")]
    pub learn: bool,
}

fn yes() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Settings { retention: 90, new_per_day: 20, defer_days: 2, learn: true }
    }
}

/// Weights learnt from the reviews: how many there were, and the log loss per review before and after.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Learnt {
    pub weights: Weights,
    pub reviews: usize,
    pub before: f64,
    pub after: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Page {
    #[default]
    Review,
    Stats,
    Settings,
}

#[derive(Default)]
pub struct Cards {
    /// Its session's been saved: tau keeps it among those switched to once there's a deck.
    kept: bool,
    settings: Settings,
    page: Page,
    history_days: i64,
    forecast_days: i64,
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
    learnt: Option<Learnt>,
    /// Its weights learnt from the reviews, and how far that's come: dropped, it stops.
    training: Option<(tau_sdk::tasks::Task, Arc<AtomicU32>)>,
    asking: Option<ask::Asking>,
    agents: AgentId,
    ask_failed: Option<String>,
    calls: Calls<Use>,
}

/// What a command it uses is for.
#[derive(Clone, Debug)]
enum Use {
    Deck,
    Saved,
}

impl App for Cards {
    fn manifest() -> Manifest {
        let review = Entry {
            id: "review".into(),
            name: "Review cards".into(),
            about: "the flashcards due today".into(),
            keys: Some("cmd-r".into()),
            one: true,
            passing: true,
            ..Entry::default()
        };
        let add = Command {
            name: "add".into(),
            description: format!(
                "Propose a flashcard for the user's deck, reviewed in tau's Cards (spaced repetition): it's shown to them, and added \
                 if they accept it. Write it as the `{}` skill says (read it first). Give its `source` if it comes from a PDF.",
                skill::NAME
            ),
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
            ..Command::default()
        };
        let rules = Skill { name: skill::NAME.into(), description: skill::DESCRIPTION.into(), text: skill::RULES.into() };
        let uses = ["agent.*", "files.read", "files.write"].map(String::from).to_vec();
        Manifest { entries: vec![review], provides: vec![add], uses, skills: vec![rules], ..tau_sdk::manifest("cards") }
    }

    fn init(flags: Flags) -> (Self, Vec<Cmd>) {
        let saved = flags.saved.as_ref().and_then(|saved| serde_json::from_str::<Value>(saved).ok()).unwrap_or_default();
        let settings = serde_json::from_value(saved["settings"].clone()).ok();
        let learnt = serde_json::from_value(saved["learnt"].clone()).ok();
        let kept = flags.saved.is_some();
        let mut cards = Cards { settings: settings.unwrap_or_default(), learnt, kept, history_days: 30, forecast_days: 30, ..Cards::default() };
        if flags.resident {
            return (cards, vec![]);
        }
        let mut out = vec![Cmd::Clock, files::read(DECK), Cmd::FocusField(KEYS.into())];
        cards.number(&mut out);
        (cards, out)
    }

    fn update(&mut self, msg: Msg, now: u64) -> Vec<Cmd> {
        let mut out = self.handle(msg, now);
        self.number(&mut out);
        out
    }

    fn view(&self) -> View {
        let due = self.wall().map_or(0, |now| self.deck().due(now, self.offset(), self.settings.new_per_day));
        let title = if due > 0 { format!("Cards · {due} due") } else { "Cards".into() };
        View { title, listed: false, ui: Some(self.layout()), ..View::default() }
    }

    fn agents(&self) -> Vec<Agent> {
        let setup = Setup { instructions: ask::INSTRUCTIONS.into(), tools: Some(vec![]), ..Setup::default() };
        self.asking.iter().map(|asking| Agent { id: asking.agent, setup: setup.clone() }).collect()
    }

    fn save(&self) -> Option<String> {
        Some(json!({ "settings": self.settings, "learnt": self.learnt }).to_string())
    }
}

/// The card `input` proposes, added to the deck, unless one like it's there already: read first.
async fn add(input: Value, now: u64) -> Result<Value, String> {
    let (Some(front), Some(back)) = (input["front"].as_str(), input["back"].as_str()) else { return Err("give both `front` and `back`".into()) };
    let ops = tau_sdk::tasks::files::read(DECK).await.map(|text| deck::parse(&text)).unwrap_or_default();
    let deck = Deck::replay(&ops, &Weights::default(), 0.9, 0);
    if let Some(card) = deck.cards.iter().find(|card| deck::alike(&card.front, front)) {
        return Err(format!("a card like it is in the deck already, not added: “{}”", card.front.trim()));
    }
    let source = serde_json::from_value::<Source>(input["source"].clone()).ok().filter(|source| source.path.starts_with('/') || source.path.starts_with("~/"));
    let id = format!("{}-{now}-{}", source.as_ref().map_or("tool", |source| source.path.as_str()), front.len() + back.len());
    let op = Op::Add { id, front: front.into(), back: back.into(), source, t: 0 };
    let line = serde_json::to_string(&op).unwrap_or_default();
    tau_sdk::tasks::files::append(DECK, &format!("{line}\n")).await?;
    Ok(json!("Added to the deck."))
}

/// Weights learnt from `histories`, from the defaults, a slice at a time: how far it's come
/// kept in `step`.
async fn train(histories: Vec<train::History>, step: Arc<AtomicU32>) -> Learnt {
    let mut training = Training::new(histories, &Weights::default());
    while !training.done() {
        training.advance(training.slice());
        step.store(training.step, Ordering::Relaxed);
        tau_sdk::tasks::yield_now().await;
    }
    let from = Weights::default();
    let before = train::log_loss(&from, &training.histories);
    let weights = training.learnt(&from).unwrap_or(from);
    let after = train::log_loss(&weights, &training.histories);
    Learnt { weights, reviews: training.reviews, before, after }
}

impl Cards {
    fn handle(&mut self, msg: Msg, now: u64) -> Vec<Cmd> {
        self.now = now;
        let mut out = vec![];
        match msg {
            Msg::Used { call, command, input, .. } if command == "add" => tau_sdk::tasks::answer(call, add(input, now)),
            Msg::Reply { call, part: Part::Done(said) } => match self.calls.done(call) {
                Some(Use::Deck) => self.deck_read(files::text(said), &mut out),
                Some(Use::Saved) => {
                    if let Err(why) = said {
                        self.failed = Some(format!("Couldn't save: {why}"));
                    }
                }
                None => {}
            },
            Msg::Clock { utc, offset } => {
                self.clock = Some((utc * 1000, i64::from(offset) * 60_000, now));
                self.pick();
                self.learn();
            }
            Msg::Woke(tag) if tag == POLL => {
                self.polling = false;
                out.push(files::read(DECK));
            }
            Msg::Typed { field, text } => self.typed(&field, &text, &mut out),
            Msg::Key { field: Some(field), key: Key::Escape } if field.starts_with(pages::SETTING) => self.go(Page::Review, &mut out),
            Msg::Key { field: Some(field), key } if field == KEYS => self.key(key, &mut out),
            Msg::Key { field: Some(field), key: Key::Escape } if field == ask::ASK => {
                if let Some(asking) = &mut self.asking {
                    asking.shown = false;
                }
                out.push(Cmd::FocusField(KEYS.into()));
            }
            Msg::Entered { field, text, .. } if field == ask::ASK => self.ask(text, &mut out),
            Msg::Agent(agent, heard) => self.heard(agent, heard, &mut out),
            Msg::Pressed(press) => self.pressed(&press, &mut out),
            _ => {}
        }
        out
    }

    fn deck_read(&mut self, text: Result<String, String>, out: &mut Vec<Cmd>) {
        self.read = true;
        self.ops = text.map(|text| deck::parse(&text)).unwrap_or_default();
        self.pending.retain(|op| !self.ops.contains(op));
        if !self.kept && !self.ops.is_empty() {
            self.kept = true;
            out.push(Cmd::Save);
        }
        self.pick();
        self.poll(out);
        self.learn();
    }

    fn number(&mut self, out: &mut [Cmd]) {
        self.calls.number(out, |command, _| match command {
            "files.read" => Some(Use::Deck),
            "files.write" => Some(Use::Saved),
            _ => None,
        });
    }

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
        Deck::replay(self.ops.iter().chain(&self.pending), &self.weights(), f64::from(self.settings.retention) / 100., self.offset())
    }

    fn weights(&self) -> Weights {
        self.learnt.filter(|_| self.settings.learn).map_or_default(|learnt| learnt.weights)
    }

    fn learn(&mut self) {
        if !self.settings.learn || self.training.is_some() || !self.read || self.clock.is_none() {
            return;
        }
        let ops: Vec<Op> = self.ops.iter().chain(&self.pending).cloned().collect();
        let histories = train::histories(&ops, self.offset());
        let reviews = train::scored(&histories);
        let fitted = self.learnt.map_or(0, |learnt| learnt.reviews);
        if reviews >= train::LEAST && (fitted == 0 || reviews >= fitted + train::AGAIN_AFTER) {
            let step = Arc::new(AtomicU32::new(0));
            let learnt = tau_sdk::tasks::spawn(train(histories, step.clone()), |cards: &mut Cards, learnt| {
                (cards.training, cards.learnt) = (None, Some(learnt));
                vec![Cmd::Save]
            });
            self.training = Some((learnt, step));
        }
    }

    fn learning(&self) -> pages::Learning {
        match (&self.training, self.learnt) {
            _ if !self.settings.learn => pages::Learning::Off,
            (Some((_, step)), _) => pages::Learning::Now(step.load(Ordering::Relaxed)),
            (None, Some(learnt)) => pages::Learning::Learnt(learnt),
            (None, None) => {
                let ops: Vec<Op> = self.ops.iter().chain(&self.pending).cloned().collect();
                pages::Learning::Waiting(train::scored(&train::histories(&ops, self.offset())))
            }
        }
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
        self.current = deck.next(now, self.offset(), self.settings.new_per_day).map(|card| card.id.clone());
        (self.revealed, self.menu) = (false, false);
    }

    fn next(&mut self, out: &mut Vec<Cmd>) {
        self.current = None;
        (self.asking, self.ask_failed) = (None, None);
        out.push(Cmd::FocusField(KEYS.into()));
        self.pick();
        self.poll(out);
    }

    fn apply(&mut self, op: Op, out: &mut Vec<Cmd>) {
        let line = serde_json::to_string(&op).unwrap_or_default();
        self.pending.push(op);
        out.push(files::append(DECK, &format!("{line}\n")));
        self.next(out);
    }

    fn rate(&mut self, rating: Rating, out: &mut Vec<Cmd>) {
        let (Some(id), Some(t)) = (self.current.clone(), self.wall()) else { return };
        self.apply(Op::Review { id, rating: rating as u8, t }, out);
        self.learn();
    }

    /// The thread about the card being reviewed, shown, its field focused.
    fn open_ask(&mut self, out: &mut Vec<Cmd>) {
        let Some(id) = self.current.clone() else { return };
        match &mut self.asking {
            Some(asking) if asking.card == id => asking.shown = true,
            _ => {
                self.agents += 1;
                self.asking = Some(ask::Asking::new(id, self.agents));
            }
        }
        out.push(Cmd::FocusField(ask::ASK.into()));
    }

    fn ask(&mut self, question: String, out: &mut Vec<Cmd>) {
        let question = question.trim().to_string();
        let (Some(card), revealed) = (self.card(), self.revealed) else { return };
        let Some(asking) = self.asking.as_mut().filter(|asking| !asking.working && !question.is_empty()) else { return };
        let prompt = asking.prompt(&card, revealed, &question);
        asking.turns.push((question, String::new()));
        asking.working = true;
        self.ask_failed = None;
        out.push(Cmd::SetField { id: ask::ASK.into(), text: String::new() });
        out.push(tau_sdk::to_agent(asking.agent, "run", json!({ "prompt": prompt })));
    }

    fn heard(&mut self, agent: AgentId, heard: Heard, _: &mut Vec<Cmd>) {
        let Some(asking) = self.asking.as_mut().filter(|asking| asking.agent == agent) else { return };
        match heard {
            Heard::Text(more) => {
                if let Some((_, answer)) = asking.turns.last_mut() {
                    answer.push_str(&more);
                }
            }
            Heard::Error(why) => self.ask_failed = Some(why),
            Heard::Done { .. } => asking.working = false,
            _ => {}
        }
    }

    fn go(&mut self, page: Page, out: &mut Vec<Cmd>) {
        self.page = if self.page == page { Page::Review } else { page };
        self.menu = false;
        out.push(Cmd::FocusField(KEYS.into()));
        if self.page == Page::Settings {
            out.extend(pages::fields(&self.settings));
        }
    }

    fn typed(&mut self, field: &str, text: &str, out: &mut Vec<Cmd>) {
        let Some(setting) = field.strip_prefix(pages::SETTING) else { return };
        let Ok(n) = text.trim().parse::<i64>() else { return };
        let was = self.settings;
        match setting {
            "retention" if (50..=99).contains(&n) => self.settings.retention = n as u32,
            "new" if (0..=500).contains(&n) => self.settings.new_per_day = n as usize,
            "defer" if (1..=60).contains(&n) => self.settings.defer_days = n,
            _ => return,
        }
        if was != self.settings {
            out.push(Cmd::Save);
        }
    }

    fn key(&mut self, key: Key, out: &mut Vec<Cmd>) {
        match key {
            Key::Char('s') => return self.go(Page::Stats, out),
            Key::Char(',') => return self.go(Page::Settings, out),
            Key::Escape if self.page != Page::Review => return self.go(Page::Review, out),
            _ => {}
        }
        if self.current.is_none() || self.page != Page::Review {
            return;
        }
        match key {
            Key::Escape => self.menu = false,
            Key::Char('a') => self.open_ask(out),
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
        match press {
            "page:stats" => return self.go(Page::Stats, out),
            "page:settings" => return self.go(Page::Settings, out),
            "history" => return self.history_days = pages::longer(self.history_days),
            "forecast" => return self.forecast_days = pages::longer(self.forecast_days),
            "learn" => {
                self.settings.learn = !self.settings.learn;
                self.training = None;
                out.push(Cmd::Save);
                return self.learn();
            }
            _ => {}
        }
        let (Some(id), Some(t)) = (self.current.clone(), self.wall()) else { return };
        match press {
            "reveal" => self.revealed = true,
            "ask" => {
                self.menu = false;
                self.open_ask(out);
            }
            "menu" => self.menu = !self.menu,
            "reset" => self.apply(Op::Reset { id, t }, out),
            "defer" => self.apply(Op::Defer { id, days: self.settings.defer_days, t }, out),
            "delete" => self.apply(Op::Delete { id }, out),
            "source" => {
                if let Some(source) = self.card().and_then(|card| card.source) {
                    let at = json!({ "page": source.page, "quote": source.quote, "glyphs": source.glyphs });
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
    let source = format!(
        "#set page(margin: 0pt)\n#set text(size: 1.15em, top-edge: \"ascender\", bottom-edge: \"descender\")\n#align(center, box(align(left)[\n{}\n]))",
        body.trim()
    );
    Node::Typst { source, whole: true }
}

fn mended(peek: &str) -> String {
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
    fn layout(&self) -> Node {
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

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tau_protocol::{Cmd, Flags, Msg, Part};
    use tau_sdk::App;

    #[test]
    fn it_gives_the_rules_cards_are_written_by_as_a_skill_its_tool_points_to() {
        let manifest = super::Cards::manifest();
        assert!(manifest.skills.iter().any(|skill| skill.name == "flashcards" && skill.text.contains("One card, one thing to recall")));
        assert!(manifest.provides[0].description.contains("`flashcards` skill"));
    }

    #[test]
    fn a_card_proposed_is_added_after_the_deck_is_read_unless_it_is_there() {
        use tau_protocol::Plugin as _;
        let mut cards = tau_sdk::Runtime::<super::Cards>::default();
        cards.init(Flags { resident: true, ..Flags::default() }, 0);
        let mut propose = |front: &str, back: &str, deck: &str, now| {
            let used = Msg::Used { call: 7, command: "add".into(), input: json!({ "front": front, "back": back }), caller: 1 };
            let read = cards.update(used, now).cmds;
            let [Cmd::Use { call, command, .. }] = &read[..] else { panic!("{read:?}") };
            assert_eq!(command, "files.read");
            let added = cards.update(Msg::Reply { call: *call, part: Part::Done(Ok(json!(deck))) }, now).cmds;
            match &added[..] {
                [Cmd::Use { call, command, input }] if command == "files.write" && input["append"] == true => {
                    let line = input["content"].as_str().unwrap().to_string();
                    let done = cards.update(Msg::Reply { call: *call, part: Part::Done(Ok(json!("Wrote it"))) }, now).cmds;
                    assert!(matches!(&done[..], [Cmd::Reply { call: 7, part: Part::Done(Ok(_)) }]), "{done:?}");
                    Ok(line)
                }
                [Cmd::Reply { call: 7, part: Part::Done(Err(why)) }] => Err(why.clone()),
                other => panic!("{other:?}"),
            }
        };
        let line = propose("What is 2+2?", "4", "", 5).unwrap();
        assert!(propose("What is 2+2?", "four", &line, 6).unwrap_err().contains("in the deck already"));
    }

    #[test]
    fn a_peek_cropped_by_a_negative_margin_is_mended_to_a_clip() {
        let old = "#set page(width: 560pt, height: 132.4pt, margin: (top: -426.5pt, rest: 0pt), fill: white)\n#image(\"/a.pdf\", page: 4, width: 100%)\n#place(top + left, dx: 1pt, dy: 2pt, rect())\n";
        let new = "#set page(width: 560pt, height: 132.4pt, margin: 0pt, fill: white)\n#place(top + left, dy: -426.5pt, box(width: 100%, height: 4000pt)[\n#place(top + left, image(\"/a.pdf\", page: 4, width: 100%))\n#place(top + left, dx: 1pt, dy: 2pt, rect())\n])";
        assert_eq!(super::mended(old), new);
        assert_eq!(super::mended(new), new);
    }
}
