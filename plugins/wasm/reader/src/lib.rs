//! The reader: a PDF, its pages one under another, read with a model. A passage is asked
//! about in a thread beside it, highlighted, or made into flashcards; what's made of a PDF is
//! kept beside it, for whichever session reads it.
//!
//! - [`text`]: the PDF's pages, their words and where they are
//! - [`asking`], [`thread`]: threads, and what's in their answers
//! - [`cards`]: flashcards, proposed and added
//! - [`view`]: how it looks

mod asking;
mod cards;
mod deck;
mod text;
mod thread;
mod view;

use serde_json::{Value, json};
use tau_protocol::size;
use tau_protocol::{
    Agent, AgentId, BlockId, Canvas, Cmd, Color, Command, Flags, Heard, Key, Length, Manifest, Message, Msg, Node, Overflow, Paint, Pointer, Position, Scroll,
    Setup, Shape, Shown, Sides, Stroke, To, View, ViewBox, div, text,
};
use tau_sdk::App;
use tau_sdk::tasks::{self, Task, files, then, uses};

use text::{Entry, Page};
use thread::{Thread, Turn};
use view::*;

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
    /// What words in the code its answers show are, as said.
    code_peeks: tau_sdk::peeks::Peeks,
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
        let uses = ["agent.*", "files.read", "files.write", ADD_CARD, "lsp.peek"].map(String::from).to_vec();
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
        self.handle(msg, now)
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

    /// What it's made of its PDF, kept where any session of it finds it, once it's read what it had.
    fn save_files(&self) -> Vec<(String, String)> {
        self.path.as_deref().filter(|_| self.notes_read).map(|path| (notes_file(path), self.kept().to_string())).into_iter().collect()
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
            Msg::Peek { asked, on: tau_protocol::Peek::Link { url, word, column } } => {
                out.extend(self.code_peeks.peek(asked, url, word, column, vec![], |reader: &mut Reader| &mut reader.code_peeks));
            }
            _ => {}
        }
        out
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

    fn kept(&self) -> Value {
        let threads: Vec<&Thread> = self.threads.iter().filter(|thread| !thread.turns.is_empty()).collect();
        json!({ "path": self.path, "threads": threads, "place": self.place, "agents": self.agents, "highlights": self.highlights, "carded": self.carded, "zoom": self.zoom, "outline": self.outlining })
    }

    /// What's kept of the PDF, read: it's what this session shows from now on. Not there yet, what
    /// this session had is written there.
    fn noted(&mut self, text: Result<String, tau_protocol::Error>, out: &mut Vec<Cmd>) {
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

    fn loaded(&mut self, base64: Result<String, tau_protocol::Error>, out: &mut Vec<Cmd>) {
        use base64::Engine as _;
        self.loading = false;
        self.peeks.borrow_mut().clear();
        let bytes = base64.and_then(|data| base64::engine::general_purpose::STANDARD.decode(data).map_err(|e| tau_protocol::Error::from(e.to_string())));
        match bytes.and_then(|bytes| text::pages(bytes).map_err(tau_protocol::Error::from)) {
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
}

tau_sdk::app!(Reader);
