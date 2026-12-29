mod deck;
mod text;
mod thread;

use serde_json::{Value, json};
use tau_protocol::size;
use tau_protocol::{
    Agent, AgentId, BlockId, Canvas, Cmd, Color, Command, Flags, Heard, Key, Length, Manifest, Message, Msg, Node, Overflow, Paint, Pointer, Position, Scroll,
    Setup, Shape, Shown, Sides, Stroke, To, View, ViewBox, div, text,
};
use tau_sdk::App;
use tau_sdk::tasks::{self, Task, files, uses};

use text::{Entry, Page};
use thread::{Thread, Turn};

const KEYS: &str = "reader";
const PAN: &str = "pan";
const ASK: &str = "ask";
const PAGE: &str = "page:";
const THREAD: &str = "thread:";
const AT: &str = "at:";
const HIGHLIGHT: &str = "highlight";
const FLASHCARD: &str = "flashcard";
const ADD_CARD: &str = "cards.add";
const PROPOSED: &str = "proposed:";
const MADE: &str = "made";
const MADE_FOR: u64 = 2500;
const MARKER: u32 = 0xfde04700;
const CARD_HEIGHT: f32 = 16.;
const DOTS: &str = "dots";
const DOTS_EVERY: u64 = 400;
const ZOOM: (f32, f32) = (0.4, 4.);
const ZOOM_STEP: f32 = 1.25;
const ACCENT: u32 = 0xc2410c00;
const NOTE: u32 = 0xca8a0400;
const BLUE: u32 = 0x2563eb00;
const CARDED: u32 = 0x16a34a00;
const ENTRY: &str = "entry:";
const OUTLINE: &str = "outline";

struct Making {
    agent: AgentId,
    page: usize,
    glyphs: (usize, usize),
    reply: String,
}

enum Removed {
    Thread(usize, Thread),
    Highlight(usize, (usize, (usize, usize))),
}

/// Where it's to open: a passage, by its glyphs if they're known, or else by its words.
struct At {
    page: usize,
    quote: String,
    glyphs: Option<(usize, usize)>,
}

fn at_of(props: &Value) -> Option<At> {
    let at = &props["at"];
    let quote = at["quote"].as_str().unwrap_or_default().to_string();
    let glyphs = serde_json::from_value(at["glyphs"].clone()).ok();
    (!quote.is_empty() || glyphs.is_some()).then(|| At { page: at["page"].as_u64().unwrap_or(1) as usize, quote, glyphs })
}

struct Proposed {
    page: usize,
    glyphs: (usize, usize),
    cards: Vec<(String, String)>,
}

#[derive(PartialEq)]
enum Said {
    Adding { left: usize, added: usize },
    Added(usize),
    Failed(String),
}

struct Note {
    page: usize,
    glyphs: (usize, usize),
    said: Said,
}

#[derive(Default)]
pub struct Reader {
    path: Option<String>,
    pages: Vec<Page>,
    outline: Vec<Entry>,
    outlining: bool,
    loading: bool,
    failed: Option<String>,
    dragging: Option<(usize, usize, usize)>,
    selection: Option<(usize, usize, usize)>,
    threads: Vec<Thread>,
    open: Option<usize>,
    working: Vec<AgentId>,
    pointed: Option<(usize, usize, usize)>,
    wait: bool,
    opened: u32,
    zoom: f32,
    pan: f32,
    place: Option<(BlockId, f32)>,
    dots: u8,
    ticking: bool,
    agents: AgentId,
    highlights: Vec<(usize, (usize, usize))>,
    carded: Vec<(usize, (usize, usize))>,
    removed: Vec<Removed>,
    making: Vec<Making>,
    proposed: Vec<Proposed>,
    made: Option<Note>,
    at: Option<At>,
    deck: Vec<deck::Made>,
    notes_read: bool,
    seeing: Option<(usize, (usize, usize))>,
    peeks: std::cell::RefCell<std::collections::HashMap<(usize, String), Option<String>>>,
    /// The PDF and what it made of it before, being read; and the deck.
    loading_tasks: Vec<Task>,
    reading_deck: Option<Task>,
}

impl App for Reader {
    fn manifest() -> Manifest {
        let open = Command {
            name: "open".into(),
            description: "Open a PDF in tau's reader, a session of its own beside this one that the user goes to with ⌥Tab. There they \
                          start threads at passages and ask about them; the answers link to the text, and the threads stay as notes."
                .into(),
            input: json!({
                "type": "object",
                "properties": { "path": { "type": "string", "description": "The PDF's full path." } },
                "required": ["path"],
            }),
            asks: false,
            ..Command::default()
        };
        let uses = ["agent.*", "files.read", "files.write", ADD_CARD].map(String::from).to_vec();
        Manifest { provides: vec![open], uses, ..tau_sdk::manifest("reader") }
    }

    fn init(flags: Flags) -> (Self, Vec<Cmd>) {
        let saved: Value = flags.saved.and_then(|saved| serde_json::from_str(&saved).ok()).unwrap_or_default();
        let mut reader = Reader {
            threads: serde_json::from_value(saved["threads"].clone()).unwrap_or_default(),
            place: serde_json::from_value(saved["place"].clone()).ok(),
            agents: saved["agents"].as_u64().unwrap_or(0) as AgentId,
            highlights: serde_json::from_value(saved["highlights"].clone()).unwrap_or_default(),
            carded: serde_json::from_value(saved["carded"].clone()).unwrap_or_default(),
            outlining: saved["outline"].as_bool().unwrap_or(false),
            zoom: saved["zoom"].as_f64().map_or(1., |zoom| zoom as f32).clamp(ZOOM.0, ZOOM.1),
            at: at_of(&flags.props),
            ..Reader::default()
        };
        let mut out = vec![];
        match saved["path"].as_str().or(flags.props["path"].as_str()) {
            Some(path) => reader.open(path.to_string(), &mut out),
            None => out.push(Cmd::Send { to: To::Owner, body: Message::Close }),
        }
        (reader, out)
    }

    fn update(&mut self, msg: Msg, now: u64) -> Vec<Cmd> {
        let out = self.handle(msg, now);
        self.keep(&out);
        out
    }

    fn agents(&self) -> Vec<Agent> {
        let rules = vec![thread::FLASHCARDS.to_string()];
        let setup = Setup { instructions: thread::INSTRUCTIONS.into(), tools: Some(vec![]), skills: rules.clone(), ..Setup::default() };
        let card = Setup { instructions: thread::CARD.into(), tools: Some(vec![]), skills: rules, ..Setup::default() };
        self.threads
            .iter()
            .map(|thread| Agent { id: thread.agent, setup: setup.clone() })
            .chain(self.making.iter().map(|making| Agent { id: making.agent, setup: card.clone() }))
            .collect()
    }

    fn view(&self) -> View {
        let title = self.path.as_deref().map_or("Reader", |path| path.rsplit('/').next().unwrap_or(path)).to_string();
        let growing = self.open.and_then(|k| self.threads.get(k)).filter(|thread| self.working.contains(&thread.agent)).map(|thread| thread.page);
        let blocks = (0..self.pages.len()).map(|ix| Shown { id: block(ix), growing: growing == Some(ix), node: Some(self.page(ix)) }).collect();
        View { title, listed: self.path.is_some(), ui: Some(self.layout()), blocks, ..View::default() }
    }

    fn save(&self) -> Option<String> {
        self.path.as_ref().map(|_| self.kept().to_string())
    }
}

/// Where what's been made of a PDF is kept, whichever session reads it: its threads, highlights
/// and flashcard marks, and where it was read.
fn notes_file(path: &str) -> String {
    let name: String = path.chars().map(|c| if c.is_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).collect();
    format!("~/.tau/reader/{}.json", name.trim_start_matches('_'))
}

fn called(call: u64, input: &Value) -> Vec<Cmd> {
    match input["path"].as_str() {
        Some(path) if path.starts_with('/') || path.starts_with("~/") => vec![
            Cmd::Start { plugin: "reader".into(), props: json!({ "path": path, "show": true }) },
            tau_sdk::reply(call, Ok(format!("{path} is open in the reader, beside this session."))),
        ],
        Some(_) => vec![tau_sdk::reply(call, Err("give the PDF's full path".into()))],
        None => vec![tau_sdk::reply(call, Err("missing `path`".into()))],
    }
}

fn scrolled(key: &Key) -> Option<Scroll> {
    Some(match key {
        Key::FastUp => Scroll::PageUp,
        Key::FastDown | Key::Char(' ') => Scroll::PageDown,
        Key::Shortcut(keys) => match keys.as_str() {
            "ctrl-u" => Scroll::PageUp,
            "ctrl-d" => Scroll::PageDown,
            "ctrl-k" => Scroll::Up,
            "ctrl-j" => Scroll::Down,
            _ => return None,
        },
        _ => return None,
    })
}

fn block(page: usize) -> BlockId {
    page as BlockId + 1
}

fn ordered(a: usize, b: usize) -> (usize, usize) {
    (a.min(b), a.max(b) + 1)
}

fn overlaps(a: (usize, usize), b: (usize, usize)) -> bool {
    a.0 < b.1 && b.0 < a.1
}

/// What a task comes to, done with the reader: what it made written down, if it's saved.
fn then<T: Send + 'static>(done: impl FnOnce(&mut Reader, T, &mut Vec<Cmd>) + Send + 'static) -> impl FnOnce(&mut Reader, T) -> Vec<Cmd> + Send + 'static {
    move |reader: &mut Reader, said: T| {
        let mut out = vec![];
        done(reader, said, &mut out);
        reader.keep(&out);
        out
    }
}

impl Reader {
    fn handle(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        let mut out = vec![];
        match msg {
            Msg::Used { call, command, input, .. } if command == "open" => return called(call, &input),
            Msg::Pointer { what: Pointer::Pan { dx }, .. } => self.pan_by(-dx * 100.),
            Msg::Pointer { tag, what: Pointer::Secondary, .. } if tag.starts_with(THREAD) => {
                if let Some(k) = tag.strip_prefix(THREAD).and_then(|k| k.parse().ok()).filter(|k| *k < self.threads.len()) {
                    self.delete(k, &mut out);
                }
            }
            Msg::Woke(tag) if tag == DOTS => self.ticked(&mut out),
            Msg::Props(props) => {
                if let Some(at) = at_of(&props) {
                    match self.pages.is_empty() {
                        true => self.at = Some(at),
                        false => self.go_to_passage(at, &mut out),
                    }
                }
            }
            Msg::Woke(tag) if tag == MADE => self.made = self.made.take().filter(|note| matches!(note.said, Said::Adding { .. })),
            Msg::Scrolled { block, at } => {
                self.place = Some((block, at));
                out.push(Cmd::Save);
            }
            Msg::Pointer { tag, what, x, y } => {
                if let Some(page) = tag.strip_prefix(PAGE).and_then(|page| page.parse().ok()) {
                    self.pointer(page, what, x, y, &mut out);
                }
            }
            Msg::Pressed(press) => self.pressed(&press, &mut out),
            Msg::Key { field: Some(field), key } if field == KEYS => self.key(key, &mut out),
            Msg::Key { field: Some(field), key: Key::Escape } if field == ASK => {
                out.push(Cmd::FocusField(KEYS.into()));
                self.close();
            }
            Msg::Entered { field, text, .. } if field == ASK => self.send(text, &mut out),
            Msg::Agent(agent, heard) => self.heard(agent, heard, &mut out),
            _ => {}
        }
        out
    }

    fn card_added(&mut self, said: Result<(), String>, out: &mut Vec<Cmd>) {
        if let Some(Note { page, glyphs, said: Said::Adding { left, added } }) = self.made.take() {
            if said.is_ok() && !self.carded.contains(&(page, glyphs)) {
                self.carded.push((page, glyphs));
                out.push(Cmd::Save);
            }
            if said.is_ok() {
                self.read_deck();
            }
            let said = match said {
                Err(why) => Said::Failed(format!("Couldn't add it: {why}")),
                Ok(_) if left > 1 => Said::Adding { left: left - 1, added: added + 1 },
                Ok(_) => Said::Added(added + 1),
            };
            self.note(page, glyphs, said, out);
        }
    }

    fn open(&mut self, path: String, out: &mut Vec<Cmd>) {
        (self.path, self.loading, self.failed) = (Some(path.clone()), true, None);
        let notes = notes_file(&path);
        let noted = then(|reader: &mut Reader, text, out: &mut Vec<Cmd>| reader.noted(text, out));
        let loaded = then(|reader: &mut Reader, bytes, out: &mut Vec<Cmd>| reader.loaded(bytes, out));
        let bytes = async move {
            uses("files.read", json!({ "path": path, "bytes": true })).await.and_then(|said| said.as_str().map(str::to_string).ok_or("not text".into()))
        };
        self.loading_tasks = vec![tasks::spawn(async move { files::read(&notes).await }, noted), tasks::spawn(bytes, loaded)];
        out.extend([Cmd::FocusField(KEYS.into()), Cmd::Save]);
    }

    /// The deck read: what's in it known, so what's made isn't made again.
    fn read_deck(&mut self) {
        let read = |reader: &mut Reader, text: Result<String, String>, _: &mut Vec<Cmd>| reader.deck = text.map(|text| deck::cards(&text)).unwrap_or_default();
        self.reading_deck = Some(tasks::spawn(files::read(deck::FILE), then(read)));
    }

    /// What it made of its PDF written down, once it's read what it had, if `out` saves.
    fn keep(&self, out: &[Cmd]) {
        if let Some(path) = self.path.as_deref().filter(|_| self.notes_read && out.contains(&Cmd::Save)) {
            let (notes, kept) = (notes_file(path), self.kept().to_string());
            tasks::spawn(async move { files::write(&notes, &kept).await }, |_: &mut Reader, _| vec![]).detach();
        }
    }

    fn kept(&self) -> Value {
        let threads: Vec<&Thread> = self.threads.iter().filter(|thread| !thread.turns.is_empty()).collect();
        json!({ "path": self.path, "threads": threads, "place": self.place, "agents": self.agents, "highlights": self.highlights, "carded": self.carded, "zoom": self.zoom, "outline": self.outlining })
    }

    /// What's kept of the PDF, read: it's what this session shows from now on. Not there yet, what
    /// this session had is written there.
    fn noted(&mut self, text: Result<String, String>, out: &mut Vec<Cmd>) {
        self.notes_read = true;
        let Some(saved) = text.ok().and_then(|text| serde_json::from_str::<Value>(&text).ok()) else {
            return out.push(Cmd::Save);
        };
        self.threads = serde_json::from_value(saved["threads"].clone()).unwrap_or_default();
        self.highlights = serde_json::from_value(saved["highlights"].clone()).unwrap_or_default();
        self.carded = serde_json::from_value(saved["carded"].clone()).unwrap_or_default();
        let most = self.threads.iter().map(|thread| thread.agent).max().unwrap_or(0);
        self.agents = (saved["agents"].as_u64().unwrap_or(0) as AgentId).max(most);
        self.outlining = saved["outline"].as_bool().unwrap_or(self.outlining);
        self.zoom = saved["zoom"].as_f64().map_or(self.zoom, |zoom| zoom as f32).clamp(ZOOM.0, ZOOM.1);
        (self.open, self.removed) = (None, vec![]);
        if let Ok(place) = serde_json::from_value::<(BlockId, f32)>(saved["place"].clone()) {
            self.place = Some(place);
            if !self.pages.is_empty() && self.at.is_none() {
                out.push(Cmd::Reveal { block: place.0, at: place.1 });
            }
        }
    }

    fn loaded(&mut self, base64: Result<String, String>, out: &mut Vec<Cmd>) {
        use base64::Engine as _;
        self.loading = false;
        self.peeks.borrow_mut().clear();
        let bytes = base64.and_then(|data| base64::engine::general_purpose::STANDARD.decode(data).map_err(|e| e.to_string()));
        match bytes.and_then(text::pages) {
            Ok(doc) => {
                (self.pages, self.outline) = (doc.pages, doc.outline);
                self.read_deck();
                if let Some(at) = self.at.take() {
                    return self.go_to_passage(at, out);
                }
                match self.place.filter(|(block, _)| (*block as usize) <= self.pages.len()) {
                    Some((block, at)) => out.push(Cmd::Reveal { block, at }),
                    None => out.push(Cmd::Scroll(Scroll::Top)),
                }
            }
            Err(why) => self.failed = Some(format!("Couldn't open it: {why}")),
        }
    }

    fn pointer(&mut self, page: usize, what: Pointer, x: f32, y: f32, out: &mut Vec<Cmd>) {
        let Some(glyph) = self.pages.get(page).and_then(|p| p.nearest(x, y)) else { return };
        match what {
            Pointer::Down => {
                (self.dragging, self.selection, self.pointed) = (Some((page, glyph, glyph)), None, None);
                out.push(Cmd::FocusField(KEYS.into()));
            }
            Pointer::Move => {
                if let Some((on, from, _)) = self.dragging
                    && on == page
                {
                    self.dragging = Some((on, from, glyph));
                }
            }
            Pointer::Up => match self.dragging.take() {
                Some((on, from, to)) if from != to => {
                    let (from, to) = ordered(from, to);
                    self.selection = Some((on, from, to));
                }
                Some((on, at, _)) => match self.hit(on, at) {
                    Some(k) => {
                        self.seeing = None;
                        self.show(k);
                        out.push(Cmd::FocusField(ASK.into()));
                    }
                    None => {
                        self.close();
                        self.seeing = self.carded.iter().find(|(page, glyphs)| *page == on && overlaps(*glyphs, (at, at + 1))).copied();
                        if self.seeing.is_some() {
                            self.read_deck();
                        }
                    }
                },
                None => {}
            },
            Pointer::Secondary => {
                if let Some(k) = self.hit(page, glyph) {
                    self.delete(k, out);
                } else if let Some(k) = self.highlights.iter().position(|(on, glyphs)| *on == page && overlaps(*glyphs, (glyph, glyph + 1))) {
                    self.removed.push(Removed::Highlight(k, self.highlights.remove(k)));
                    out.push(Cmd::Save);
                }
            }
            _ => {}
        }
    }

    fn pressed(&mut self, press: &str, out: &mut Vec<Cmd>) {
        if let Some((what, at)) = press.strip_prefix(PROPOSED).and_then(|rest| rest.split_once(':')) {
            let (k, one) = at.split_once(':').map_or((at, None), |(k, i)| (k, i.parse().ok()));
            return self.accept(k.parse().unwrap_or(usize::MAX), one, what == "add", out);
        }
        match press {
            HIGHLIGHT => return self.highlight(out),
            FLASHCARD => return self.flashcard(out),
            ASK => return self.start(out),
            OUTLINE => return self.toggle_outline(out),
            _ => {}
        }
        if let Some(entry) = press.strip_prefix(ENTRY).and_then(|i| i.parse::<usize>().ok()).and_then(|i| self.outline.get(i)) {
            out.extend([Cmd::Reveal { block: block(entry.page), at: entry.at }, Cmd::FocusField(KEYS.into())]);
            return;
        }
        if let Some(k) = press.strip_prefix(THREAD).and_then(|k| k.parse().ok()) {
            if self.open == Some(k) {
                self.close();
                out.push(Cmd::FocusField(KEYS.into()));
            } else {
                self.show(k);
                self.reveal_thread(out);
                out.push(Cmd::FocusField(ASK.into()));
            }
        } else if let Some((page, quote)) = press.strip_prefix(AT).and_then(|rest| rest.split_once(':')) {
            self.go_to(page.parse().unwrap_or(1), quote, out);
        }
    }

    fn selected(&self) -> Option<(usize, usize, usize)> {
        match self.dragging {
            Some((page, from, to)) if from != to => {
                let (from, to) = ordered(from, to);
                Some((page, from, to))
            }
            _ => self.selection,
        }
    }

    fn key(&mut self, key: Key, out: &mut Vec<Cmd>) {
        self.wait = false;
        match key {
            Key::Enter if self.selection.is_none() && !self.proposed.is_empty() => self.accept(self.proposed.len() - 1, None, true, out),
            Key::Escape if self.selection.is_none() && !self.proposed.is_empty() => self.accept(self.proposed.len() - 1, None, false, out),
            Key::Enter | Key::Char('1') if self.selection.is_some() => self.start(out),
            Key::Char('2') if self.selection.is_some() => self.highlight(out),
            Key::Char('3') if self.selection.is_some() => self.flashcard(out),
            Key::Shortcut(keys) if keys == "cmd-z" => self.undo(out),
            Key::Char('+') | Key::Char('=') => self.zoom_to(self.zoom * ZOOM_STEP, out),
            Key::Char('-') => self.zoom_to(self.zoom / ZOOM_STEP, out),
            Key::Char('0') => self.zoom_to(1., out),
            Key::Escape if self.selection.is_some() => self.selection = None,
            Key::Escape if self.pointed.is_some() => self.pointed = None,
            Key::Escape if self.seeing.is_some() => self.seeing = None,
            Key::Char('o') if self.selection.is_none() => self.toggle_outline(out),
            Key::Escape if self.open.is_none() && self.outlining => self.toggle_outline(out),
            Key::Escape => self.close(),
            key => {
                if let Some(scroll) = scrolled(&key) {
                    out.push(Cmd::Scroll(scroll));
                }
            }
        }
    }

    fn toggle_outline(&mut self, out: &mut Vec<Cmd>) {
        self.outlining = !self.outlining && !self.outline.is_empty();
        out.extend([Cmd::Save, Cmd::FocusField(KEYS.into())]);
    }

    fn highlight(&mut self, out: &mut Vec<Cmd>) {
        if let Some((page, from, to)) = self.selection.take() {
            self.highlights.push((page, (from, to)));
            out.push(Cmd::Save);
        }
        out.push(Cmd::FocusField(KEYS.into()));
    }

    fn new_agent(&mut self) -> AgentId {
        let used = self.threads.iter().map(|thread| thread.agent).chain(self.making.iter().map(|making| making.agent));
        self.agents = used.max().unwrap_or(0).max(self.agents) + 1;
        self.agents
    }

    fn flashcard(&mut self, out: &mut Vec<Cmd>) {
        out.push(Cmd::FocusField(KEYS.into()));
        let Some((page, from, to)) = self.selection.take() else { return };
        let agent = self.new_agent();
        let name = self.path.as_deref().unwrap_or("the PDF");
        let words = self.pages[page].words(from..to);
        let prompt = format!("{}\n\n{}", thread::whole(&self.pages, name), thread::carded(page + 1, &words));
        self.making.push(Making { agent, page, glyphs: (from, to), reply: String::new() });
        self.working.push(agent);
        self.tick(out);
        out.push(tau_sdk::to_agent(agent, "run", json!({ "prompt": prompt })));
        out.push(Cmd::Save);
    }

    fn made(&mut self, making: Making, out: &mut Vec<Cmd>) {
        let cards = thread::cards(&making.reply);
        self.read_deck();
        match cards.is_empty() {
            false => self.proposed.push(Proposed { page: making.page, glyphs: making.glyphs, cards }),
            true => self.note(making.page, making.glyphs, Said::Failed("The model didn't write a card".into()), out),
        }
    }

    fn note(&mut self, page: usize, glyphs: (usize, usize), said: Said, out: &mut Vec<Cmd>) {
        if !matches!(said, Said::Adding { .. }) {
            out.push(Cmd::Wake { after: MADE_FOR, tag: MADE.into() });
        }
        self.made = Some(Note { page, glyphs, said });
    }

    fn accept(&mut self, k: usize, one: Option<usize>, add: bool, out: &mut Vec<Cmd>) {
        out.push(Cmd::FocusField(KEYS.into()));
        let Some(proposed) = self.proposed.get_mut(k) else { return };
        let taken: Vec<(String, String)> = match one {
            Some(i) if i < proposed.cards.len() => vec![proposed.cards.remove(i)],
            Some(_) => return,
            None => std::mem::take(&mut proposed.cards),
        };
        let (page, glyphs) = (proposed.page, proposed.glyphs);
        if proposed.cards.is_empty() {
            self.proposed.remove(k);
        }
        let all = taken.len();
        let taken: Vec<(String, String)> = taken.into_iter().filter(|(front, _)| !self.known(front)).collect();
        if add && all > 0 && taken.is_empty() {
            return self.note(page, glyphs, Said::Failed(if all > 1 { "They're in the deck already" } else { "It's in the deck already" }.into()), out);
        }
        if !add || taken.is_empty() {
            return;
        }
        let path = self.path.clone().unwrap_or_default();
        let on = &self.pages[page];
        let range = glyphs.0..glyphs.1;
        let marks: Vec<(f32, f32, f32, f32)> = on.boxes(range.clone()).iter().map(|b| (b.x, b.y, b.width, b.height)).collect();
        let source = json!({
            "path": path,
            "page": page + 1,
            "glyphs": [glyphs.0, glyphs.1],
            "quote": on.words(range),
            "peek": thread::peek(&path, page + 1, on.width, on.height, &marks),
        });
        let (left, added) = match &self.made {
            Some(Note { said: Said::Adding { left, added }, .. }) => (*left, *added),
            _ => (0, 0),
        };
        for (front, back) in &taken {
            let added = then(|reader: &mut Reader, said: Result<Value, String>, out: &mut Vec<Cmd>| reader.card_added(said.map(|_| ()), out));
            tasks::spawn(uses(ADD_CARD, json!({ "front": front, "back": back, "source": source })), added).detach();
        }
        self.note(page, glyphs, Said::Adding { left: left + taken.len(), added }, out);
    }

    fn known(&self, front: &str) -> bool {
        self.deck.iter().any(|made| deck::alike(&made.front, front))
    }

    fn start(&mut self, out: &mut Vec<Cmd>) {
        let Some((page, from, to)) = self.selection.take() else { return };
        match self.threads.iter().position(|thread| thread.page == page && thread.glyphs == (from, to)) {
            Some(k) => self.show(k),
            None => {
                self.drop_empty();
                let agent = self.new_agent();
                self.threads.push(Thread { agent, page, glyphs: (from, to), ..Thread::default() });
                self.open = Some(self.threads.len() - 1);
                self.opened += 1;
            }
        }
        out.push(Cmd::FocusField(ASK.into()));
    }

    fn hit(&self, page: usize, glyph: usize) -> Option<usize> {
        self.threads.iter().position(|thread| thread.page == page && overlaps(thread.glyphs, (glyph, glyph + 1)))
    }

    fn show(&mut self, k: usize) {
        if self.open != Some(k) {
            let keep = self.threads.get(k).map(|thread| thread.agent);
            self.drop_empty();
            self.open = keep.and_then(|agent| self.threads.iter().position(|thread| thread.agent == agent));
            self.opened += 1;
        }
    }

    fn close(&mut self) {
        self.drop_empty();
        self.open = None;
    }

    fn drop_empty(&mut self) {
        let Some(k) = self.open else { return };
        if self.threads[k].turns.is_empty() && !self.working.contains(&self.threads[k].agent) {
            self.threads.remove(k);
            self.open = None;
        }
    }

    fn delete(&mut self, k: usize, out: &mut Vec<Cmd>) {
        let agent = self.threads[k].agent;
        if self.working.contains(&agent) {
            out.push(tau_sdk::to_agent(agent, "cancel", json!({})));
            self.working.retain(|a| *a != agent);
        }
        let thread = self.threads.remove(k);
        if !thread.turns.is_empty() {
            self.removed.push(Removed::Thread(k, thread));
        }
        self.open = match self.open {
            Some(open) if open == k => None,
            Some(open) if open > k => Some(open - 1),
            open => open,
        };
        out.push(Cmd::Save);
    }

    fn undo(&mut self, out: &mut Vec<Cmd>) {
        let Some(removed) = self.removed.pop() else { return };
        match removed {
            Removed::Thread(k, thread) => {
                self.drop_empty();
                let k = k.min(self.threads.len());
                let (page, glyphs) = (thread.page, thread.glyphs);
                self.threads.insert(k, Thread { forgotten: true, ..thread });
                self.open = match self.open {
                    Some(open) if open >= k => Some(open + 1),
                    open => open,
                };
                let on = &self.pages[page.min(self.pages.len().saturating_sub(1))];
                let y = on.boxes(glyphs.0..glyphs.1).first().map_or(0., |b| b.y);
                out.push(Cmd::Reveal { block: block(page), at: y / on.height.max(1.) });
            }
            Removed::Highlight(k, mark) => self.highlights.insert(k.min(self.highlights.len()), mark),
        }
        out.push(Cmd::Save);
    }

    fn zoom_to(&mut self, zoom: f32, out: &mut Vec<Cmd>) {
        let zoom = if (zoom - 1.).abs() < 0.05 { 1. } else { zoom.clamp(ZOOM.0, ZOOM.1) };
        let middle = (self.pan + 50.) / (100. * self.zoom.max(1.));
        self.zoom = zoom;
        self.pan_by(middle * 100. * zoom.max(1.) - 50. - self.pan);
        out.push(Cmd::Save);
    }

    fn pan_by(&mut self, by: f32) {
        self.pan = (self.pan + by).clamp(0., (100. * (self.zoom - 1.)).max(0.));
    }

    fn go_to(&mut self, page: usize, quote: &str, out: &mut Vec<Cmd>) {
        let Some((on, range)) = find(&self.pages, page.saturating_sub(1), quote) else {
            self.failed = Some(format!("Couldn't find “{quote}” near page {page}."));
            return;
        };
        self.failed = None;
        self.pointed = Some((on, range.start, range.end));
        let at = &self.pages[on];
        let y = at.boxes(range).first().map_or(0., |b| b.y);
        out.push(Cmd::Reveal { block: block(on), at: y / at.height.max(1.) });
        out.push(Cmd::FocusField(KEYS.into()));
    }

    fn go_to_passage(&mut self, at: At, out: &mut Vec<Cmd>) {
        let on = at.page.saturating_sub(1);
        match (at.glyphs, self.pages.get(on)) {
            (Some((from, to)), Some(page)) if from < to && to <= page.glyphs.len() => {
                self.pointed = Some((on, from, to));
                let y = page.boxes(from..to).first().map_or(0., |b| b.y);
                out.push(Cmd::Reveal { block: block(on), at: y / page.height.max(1.) });
                out.push(Cmd::FocusField(KEYS.into()));
            }
            _ => self.go_to(at.page, &at.quote, out),
        }
    }

    fn reveal_thread(&self, out: &mut Vec<Cmd>) {
        let Some(thread) = self.open.and_then(|k| self.threads.get(k)) else { return };
        let on = &self.pages[thread.page];
        let y = on.boxes(thread.glyphs.0..thread.glyphs.1).first().map_or(0., |b| b.y);
        out.push(Cmd::Reveal { block: block(thread.page), at: y / on.height.max(1.) });
    }

    fn send(&mut self, text: String, out: &mut Vec<Cmd>) {
        let text = text.trim().to_string();
        let Some(k) = self.open else { return };
        if text.is_empty() {
            return;
        }
        let agent = self.threads[k].agent;
        if self.working.contains(&agent) {
            self.wait = true;
            return;
        }
        self.wait = false;
        out.push(Cmd::SetField { id: ASK.into(), text: String::new() });
        let thread = &self.threads[k];
        let prompt = if thread.turns.is_empty() || thread.forgotten {
            let name = self.path.as_deref().unwrap_or("the PDF");
            let words = self.pages[thread.page].words(thread.glyphs.0..thread.glyphs.1);
            let asked = thread::asked(thread.page + 1, &words, &thread::said(&thread.turns), &text);
            format!("{}\n\n{asked}", thread::whole(&self.pages, name))
        } else {
            text.clone()
        };
        self.threads[k].turns.push(Turn { asked: text, answer: String::new() });
        self.threads[k].forgotten = false;
        self.working.push(agent);
        self.tick(out);
        self.failed = None;
        out.push(tau_sdk::to_agent(agent, "run", json!({ "prompt": prompt })));
    }

    fn tick(&mut self, out: &mut Vec<Cmd>) {
        if !self.ticking {
            self.ticking = true;
            out.push(Cmd::Wake { after: DOTS_EVERY, tag: DOTS.into() });
        }
    }

    fn ticked(&mut self, out: &mut Vec<Cmd>) {
        self.ticking = false;
        self.dots = (self.dots + 1) % 3;
        if !self.working.is_empty() {
            self.tick(out);
        }
    }

    fn heard(&mut self, agent: AgentId, heard: Heard, out: &mut Vec<Cmd>) {
        if let Some(k) = self.making.iter().position(|making| making.agent == agent) {
            match heard {
                Heard::Text(more) => self.making[k].reply.push_str(&more),
                Heard::Error(why) => self.failed = Some(why),
                Heard::Done { .. } => {
                    self.working.retain(|a| *a != agent);
                    let making = self.making.remove(k);
                    self.made(making, out);
                }
                _ => {}
            }
            return;
        }
        let thread = self.threads.iter_mut().find(|thread| thread.agent == agent);
        match heard {
            Heard::Text(more) => {
                if let Some(turn) = thread.and_then(|thread| thread.turns.last_mut()) {
                    turn.answer.push_str(&more);
                }
            }
            Heard::Error(why) => self.failed = Some(why),
            Heard::Done { .. } => {
                self.working.retain(|a| *a != agent);
                out.push(Cmd::Save);
                self.thread_carded(agent, out);
            }
            _ => {}
        }
    }

    /// The flashcards a thread's answer wrote, proposed at its passage, the thread put away
    /// so they're seen.
    fn thread_carded(&mut self, agent: AgentId, out: &mut Vec<Cmd>) {
        let Some(k) = self.threads.iter().position(|thread| thread.agent == agent) else { return };
        let thread = &self.threads[k];
        let Some(turn) = thread.turns.last() else { return };
        let (_, cards) = thread::carded_in(&turn.answer);
        if cards.is_empty() {
            return;
        }
        self.proposed.push(Proposed { page: thread.page, glyphs: thread.glyphs, cards });
        self.read_deck();
        if self.open == Some(k) {
            self.close();
            out.push(Cmd::FocusField(KEYS.into()));
        }
    }
}

impl Reader {
    fn peek(&self, page: usize, quote: &str) -> Option<String> {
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

fn find(pages: &[Page], wanted: usize, quote: &str) -> Option<(usize, std::ops::Range<usize>)> {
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

fn at(top: Option<f32>, bottom: Option<f32>, left: f32, width: f32) -> tau_protocol::Style {
    tau_protocol::Style {
        position: Some(Position::Absolute),
        inset: Sides { top: top.map(Length::Percent), left: Some(Length::Percent(left)), right: None, bottom: bottom.map(Length::Percent) },
        width: Some(Length::Percent(width)),
        ..tau_protocol::Style::default()
    }
}

impl Reader {
    fn layout(&self) -> Node {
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

    fn page(&self, ix: usize) -> Node {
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

    fn marks(&self, ix: usize) -> Vec<Shape> {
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

    fn notes(&self, ix: usize) -> Vec<Node> {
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

    fn seen(&self, ix: usize, glyphs: (usize, usize)) -> Node {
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

    fn card(&self, ix: usize) -> Option<Node> {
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

tau_sdk::app!(Reader);
