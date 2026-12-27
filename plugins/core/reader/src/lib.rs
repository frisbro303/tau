mod text;
mod thread;

use serde_json::{Value, json};
use tau_protocol::size;
use tau_protocol::{
    Agent, AgentId, BlockId, Canvas, Cmd, Color, Command, Flags, Heard, Key, Length, Manifest, Message, Msg, Node, Overflow, Paint, Pointer, Position, Scroll, Setup,
    Shape, Shown, Sides, Stroke, To, Tool, View, ViewBox, div, text,
};
use tau_sdk::App;

use text::{Line, Page};
use thread::{Thread, Turn};

const KEYS: &str = "reader";
const ASK: &str = "ask";
const PAGE: &str = "page:";
const THREAD: &str = "thread:";
const AT: &str = "at:";
const CARD_SHARE: f32 = 80.;
const CARD_HEIGHT: f32 = 16.;
const NOTE_STEP: f32 = 2.6;
const ZOOM: (f32, f32) = (0.4, 4.);
const ZOOM_STEP: f32 = 1.25;
const PAN_STEP: f32 = 20.;
const ACCENT: u32 = 0xc2410c00;
const NOTE: u32 = 0xca8a0400;
const BLUE: u32 = 0x2563eb00;

#[derive(Default)]
pub struct Reader {
    path: Option<String>,
    pages: Vec<Page>,
    lines: Vec<Line>,
    cursor: usize,
    visual: Option<usize>,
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
    peeks: std::cell::RefCell<std::collections::HashMap<(usize, String), Option<String>>>,
}

impl App for Reader {
    fn manifest() -> Manifest {
        let open = Tool {
            name: "open".into(),
            description: "Open a PDF in tau's reader, a session of its own beside this one that the user goes to with ⌥Tab. There they \
                          start threads at passages and ask about them; the answers link to the text, and the threads stay as notes."
                .into(),
            input: json!({
                "type": "object",
                "properties": { "path": { "type": "string", "description": "The PDF's full path." } },
                "required": ["path"],
            }),
        };
        Manifest { tools: vec![open], ..tau_sdk::manifest("reader") }
    }

    fn init(flags: Flags) -> (Self, Vec<Cmd>) {
        let saved: Value = flags.saved.and_then(|saved| serde_json::from_str(&saved).ok()).unwrap_or_default();
        let mut reader = Reader {
            threads: serde_json::from_value(saved["threads"].clone()).unwrap_or_default(),
            cursor: saved["cursor"].as_u64().unwrap_or(0) as usize,
            zoom: saved["zoom"].as_f64().map_or(1., |zoom| zoom as f32).clamp(ZOOM.0, ZOOM.1),
            ..Reader::default()
        };
        let mut out = vec![];
        match saved["path"].as_str().or(flags.props["path"].as_str()) {
            Some(path) => reader.open(path.to_string(), &mut out),
            None => out.push(Cmd::Send { to: To::Owner, body: Message::Close }),
        }
        (reader, out)
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        let mut out = vec![];
        match msg {
            Msg::Call { tool, input } if tool == "open" => return called(&input),
            Msg::Bytes { path, base64 } if Some(&path) == self.path.as_ref() => self.loaded(base64, &mut out),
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

    fn view(&self) -> View {
        let title = self.path.as_deref().map_or("Reader", |path| path.rsplit('/').next().unwrap_or(path)).to_string();
        let growing = self.open.and_then(|k| self.threads.get(k)).filter(|thread| self.working.contains(&thread.agent)).map(|thread| thread.page);
        let blocks = (0..self.pages.len()).map(|ix| Shown { id: block(ix), growing: growing == Some(ix), node: Some(self.page(ix)) }).collect();
        let setup = Setup { instructions: thread::INSTRUCTIONS.into(), tools: Some(vec![]), approve: false };
        let agents = self.threads.iter().map(|thread| Agent { id: thread.agent, setup: setup.clone() }).collect();
        View { title, listed: self.path.is_some(), ui: Some(self.layout()), blocks, agents, ..View::default() }
    }

    fn save(&self) -> Option<String> {
        let threads: Vec<&Thread> = self.threads.iter().filter(|thread| !thread.turns.is_empty()).collect();
        self.path.as_ref().map(|path| json!({ "path": path, "threads": threads, "cursor": self.cursor, "zoom": self.zoom }).to_string())
    }
}

fn called(input: &Value) -> Vec<Cmd> {
    match input["path"].as_str() {
        Some(path) if path.starts_with('/') || path.starts_with("~/") => vec![
            Cmd::Start { plugin: "reader".into(), props: json!({ "path": path, "show": true }) },
            Cmd::Answer(Ok(format!("{path} is open in the reader, beside this session."))),
        ],
        Some(_) => vec![Cmd::Answer(Err("give the PDF's full path".into()))],
        None => vec![Cmd::Answer(Err("missing `path`".into()))],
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
    fn open(&mut self, path: String, out: &mut Vec<Cmd>) {
        (self.path, self.loading, self.failed) = (Some(path.clone()), true, None);
        out.extend([Cmd::ReadBytes(path), Cmd::FocusField(KEYS.into()), Cmd::Save]);
    }

    fn loaded(&mut self, base64: Result<String, String>, out: &mut Vec<Cmd>) {
        use base64::Engine as _;
        self.loading = false;
        self.peeks.borrow_mut().clear();
        let bytes = base64.and_then(|data| base64::engine::general_purpose::STANDARD.decode(data).map_err(|e| e.to_string()));
        match bytes.and_then(text::pages) {
            Ok(pages) => {
                self.lines = text::lines(&pages);
                self.pages = pages;
                self.cursor = self.cursor.min(self.lines.len().saturating_sub(1));
                match self.cursor {
                    0 => out.push(Cmd::Scroll(Scroll::Top)),
                    at => self.go(at, out),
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
                Some((on, at, _)) => {
                    if let Some(line) = self.lines.iter().position(|line| line.page == on && line.glyphs.contains(&at)) {
                        (self.cursor, self.visual) = (line, None);
                        out.push(Cmd::Save);
                    }
                    let hit = self.threads.iter().position(|thread| thread.page == on && overlaps(thread.glyphs, (at, at + 1)));
                    match hit {
                        Some(k) => self.show(k),
                        None => self.close(),
                    }
                }
                None => {}
            },
            _ => {}
        }
    }

    fn pressed(&mut self, press: &str, out: &mut Vec<Cmd>) {
        if let Some(k) = press.strip_prefix(THREAD).and_then(|k| k.parse().ok()) {
            if self.open == Some(k) {
                self.close();
            } else {
                self.show(k);
                self.reveal_thread(out);
            }
            out.push(Cmd::FocusField(KEYS.into()));
        } else if let Some((page, quote)) = press.strip_prefix(AT).and_then(|rest| rest.split_once(':')) {
            self.go_to(page.parse().unwrap_or(1), quote, out);
        }
    }

    fn selected(&self) -> Option<(usize, usize, usize)> {
        if self.visual.is_some() {
            return self.chosen();
        }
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
            Key::Enter => self.start(out),
            Key::Char('j') | Key::Down => self.go(self.cursor + 1, out),
            Key::Char('k') | Key::Up => self.go(self.cursor.saturating_sub(1), out),
            Key::Char('J') => self.go(self.paragraph(true), out),
            Key::Char('K') => self.go(self.paragraph(false), out),
            Key::Char('+') | Key::Char('=') => self.zoom_to(self.zoom * ZOOM_STEP, out),
            Key::Char('-') => self.zoom_to(self.zoom / ZOOM_STEP, out),
            Key::Char('0') => self.zoom_to(1., out),
            Key::Char('h') => self.pan_by(-PAN_STEP),
            Key::Char('l') => self.pan_by(PAN_STEP),
            Key::Char('v') => {
                self.visual = if self.visual.is_some() { None } else { Some(self.cursor) };
                self.selection = None;
            }
            Key::Char('x') => self.delete(out),
            Key::Tab => self.step(true, out),
            Key::BackTab => self.step(false, out),
            Key::Escape if self.selection.is_some() || self.visual.is_some() => (self.selection, self.visual) = (None, None),
            Key::Escape if self.pointed.is_some() => self.pointed = None,
            Key::Escape => self.close(),
            key => {
                if let Some(scroll) = scrolled(&key) {
                    out.push(Cmd::Scroll(scroll));
                }
            }
        }
    }

    fn start(&mut self, out: &mut Vec<Cmd>) {
        let picked = self.selection.take().or_else(|| self.visual.and_then(|_| self.chosen()));
        self.visual = None;
        let found = match picked {
            Some((page, from, to)) => self.threads.iter().position(|thread| thread.page == page && thread.glyphs == (from, to)),
            None => self.lines.get(self.cursor).and_then(|line| {
                let here = (line.glyphs.start, line.glyphs.end);
                self.open
                    .filter(|k| self.threads[*k].page == line.page && overlaps(self.threads[*k].glyphs, here))
                    .or_else(|| self.threads.iter().position(|thread| thread.page == line.page && overlaps(thread.glyphs, here)))
            }),
        };
        let chose = picked.or_else(|| self.chosen());
        match (found, chose) {
            (Some(k), _) => self.show(k),
            (None, Some((page, from, to))) => {
                self.drop_empty();
                let agent = self.threads.iter().map(|thread| thread.agent).max().unwrap_or(0) + 1;
                self.threads.push(Thread { agent, page, glyphs: (from, to), turns: vec![] });
                self.open = Some(self.threads.len() - 1);
                self.opened += 1;
            }
            (None, None) => return,
        }
        out.push(Cmd::FocusField(ASK.into()));
        self.reveal_thread(out);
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

    fn on_cursor(&self) -> Option<usize> {
        let line = self.lines.get(self.cursor)?;
        let here = (line.glyphs.start, line.glyphs.end);
        self.threads.iter().position(|thread| thread.page == line.page && overlaps(thread.glyphs, here))
    }

    fn delete(&mut self, out: &mut Vec<Cmd>) {
        let Some(k) = self.open.or_else(|| self.on_cursor()) else { return };
        let agent = self.threads[k].agent;
        if self.working.contains(&agent) {
            out.push(Cmd::Agent(agent, Command::Cancel));
            self.working.retain(|a| *a != agent);
        }
        self.threads.remove(k);
        self.open = None;
        out.push(Cmd::Save);
    }

    fn step(&mut self, forward: bool, out: &mut Vec<Cmd>) {
        let here = self.lines.get(self.cursor).map_or((0, 0), |line| (line.page, line.glyphs.start));
        let mut order: Vec<usize> = (0..self.threads.len()).collect();
        order.sort_by_key(|k| (self.threads[*k].page, self.threads[*k].glyphs.0));
        let at = |k: &usize| (self.threads[*k].page, self.threads[*k].glyphs.0);
        let next = match (forward, self.open) {
            (true, Some(open)) => order.iter().skip_while(|k| **k != open).nth(1),
            (false, Some(open)) => order.iter().rev().skip_while(|k| **k != open).nth(1),
            (true, None) => order.iter().find(|k| at(k) > here),
            (false, None) => order.iter().rev().find(|k| at(k) < here),
        };
        let Some(&k) = next else { return };
        let agent = self.threads[k].agent;
        self.show(k);
        let Some(k) = self.threads.iter().position(|thread| thread.agent == agent) else { return };
        let thread = &self.threads[k];
        if let Some(line) = self.lines.iter().position(|line| line.page == thread.page && line.glyphs.contains(&thread.glyphs.0)) {
            self.cursor = line;
            out.push(Cmd::Save);
        }
        self.reveal_thread(out);
    }

    fn go(&mut self, to: usize, out: &mut Vec<Cmd>) {
        let Some(line) = self.lines.get(to) else { return };
        if self.lines.get(self.cursor).is_some_and(|was| was.page != line.page) {
            out.push(Cmd::Save);
        }
        self.cursor = to;
        let on = line.page;
        let page = &self.pages[on];
        let (w, h) = (page.width.max(1.), page.height.max(1.));
        let first = page.boxes(line.glyphs.clone()).first().map(|b| (b.x / w, (b.x + b.width) / w, (b.y + b.height / 2.) / h));
        if let Some((from, to, _)) = first {
            self.follow(from, to);
        }
        out.push(Cmd::Reveal { block: block(on), at: first.map_or(0., |(_, _, y)| y) });
    }

    fn zoom_to(&mut self, zoom: f32, out: &mut Vec<Cmd>) {
        let zoom = if (zoom - 1.).abs() < 0.05 { 1. } else { zoom.clamp(ZOOM.0, ZOOM.1) };
        let middle = (self.pan + 50.) / (100. * self.zoom.max(1.));
        self.zoom = zoom;
        self.pan_by(middle * 100. * zoom.max(1.) - 50. - self.pan);
        if let Some(line) = self.lines.get(self.cursor)
            && let Some(b) = self.pages[line.page].boxes(line.glyphs.clone()).first()
        {
            let w = self.pages[line.page].width.max(1.);
            let (from, to) = (b.x / w, (b.x + b.width) / w);
            self.follow(from, to);
        }
        out.push(Cmd::Save);
    }

    fn pan_by(&mut self, by: f32) {
        self.pan = (self.pan + by).clamp(0., (100. * (self.zoom - 1.)).max(0.));
    }

    fn follow(&mut self, from: f32, to: f32) {
        let (from, to) = (from * 100. * self.zoom, to * 100. * self.zoom);
        if from < self.pan || to - from > 96. {
            self.pan_by(from - 2. - self.pan);
        } else if to > self.pan + 100. {
            self.pan_by(to + 2. - 100. - self.pan);
        }
    }

    fn go_to(&mut self, page: usize, quote: &str, out: &mut Vec<Cmd>) {
        let Some((on, range)) = find(&self.pages, page.saturating_sub(1), quote) else {
            self.failed = Some(format!("Couldn't find “{quote}” near page {page}."));
            return;
        };
        self.failed = None;
        self.pointed = Some((on, range.start, range.end));
        if let Some(line) = self.lines.iter().position(|line| line.page == on && line.glyphs.contains(&range.start)) {
            self.cursor = line;
            out.push(Cmd::Save);
        }
        let at = &self.pages[on];
        let y = at.boxes(range).first().map_or(0., |b| b.y);
        out.push(Cmd::Reveal { block: block(on), at: y / at.height.max(1.) });
        out.push(Cmd::FocusField(KEYS.into()));
    }

    fn reveal_thread(&self, out: &mut Vec<Cmd>) {
        let Some(thread) = self.open.and_then(|k| self.threads.get(k)) else { return };
        let on = &self.pages[thread.page];
        let y = on.boxes(thread.glyphs.0..thread.glyphs.1).first().map_or(0., |b| b.y);
        out.push(Cmd::Reveal { block: block(thread.page), at: y / on.height.max(1.) });
    }

    fn paragraph(&self, down: bool) -> usize {
        let Some(here) = self.lines.get(self.cursor) else { return 0 };
        let start = |ix: usize| self.lines.iter().position(|line| line.paragraph == self.lines[ix].paragraph).unwrap_or(ix);
        if down {
            self.lines.iter().skip(self.cursor).position(|line| line.paragraph != here.paragraph).map_or(self.cursor, |k| self.cursor + k)
        } else {
            let first = start(self.cursor);
            if first < self.cursor { first } else { first.checked_sub(1).map_or(0, start) }
        }
    }

    fn chosen(&self) -> Option<(usize, usize, usize)> {
        let here = self.lines.get(self.cursor)?;
        let lines: Vec<&Line> = match self.visual {
            Some(anchor) => {
                let (a, b) = (anchor.min(self.cursor), anchor.max(self.cursor));
                self.lines[a..=b.min(self.lines.len() - 1)].iter().filter(|line| line.page == here.page).collect()
            }
            None => self.lines.iter().filter(|line| line.page == here.page && line.paragraph == here.paragraph).collect(),
        };
        Some((here.page, lines.first()?.glyphs.start, lines.last()?.glyphs.end))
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
        let prompt = if thread.turns.is_empty() {
            let name = self.path.as_deref().unwrap_or("the PDF");
            let words = self.pages[thread.page].words(thread.glyphs.0..thread.glyphs.1);
            format!("{}\n\n{}", thread::whole(&self.pages, name), thread::asked(thread.page + 1, &words, &text))
        } else {
            text.clone()
        };
        self.threads[k].turns.push(Turn { asked: text, answer: String::new() });
        self.working.push(agent);
        self.failed = None;
        out.push(Cmd::Agent(agent, Command::Run(prompt)));
    }

    fn heard(&mut self, agent: AgentId, heard: Heard, out: &mut Vec<Cmd>) {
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
            }
            _ => {}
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

fn paint(rgb: u32, alpha: u8) -> Paint {
    Paint::Rgba(rgb | alpha as u32)
}

fn quoted(path: &str) -> String {
    format!("\"{}\"", path.replace('\\', "\\\\").replace('"', "\\\""))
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
        let pages = div().grow().on_keys(KEYS).child(blocks);
        div().grow().child(pages).into()
    }

    fn page(&self, ix: usize) -> Node {
        let page = &self.pages[ix];
        let path = self.path.as_deref().unwrap_or_default();
        let source = format!("#set page(margin: 0pt)\n#block(fill: white, image({}, page: {}, width: 100%))", quoted(path), ix + 1);
        let marks = Canvas {
            style: tau_protocol::Style { height: Some(Length::Percent(100.)), ..at(Some(0.), None, 0., 100.) },
            view: Some(ViewBox { x: 0., y: 0., width: page.width, height: page.height }),
            shapes: self.marks(ix),
            ..Canvas::default()
        }
        .on_drag(format!("{PAGE}{ix}"));
        let sheet = div()
            .style(|s| {
                s.width = Some(Length::Percent(100. * self.zoom));
                s.margin.left = Some(Length::Percent(if self.zoom < 1. { 50. * (1. - self.zoom) } else { -self.pan }));
                s.aspect = Some(page.width / page.height.max(1.));
                s.position = Some(Position::Relative);
                s.shrink = Some(0.);
            })
            .shadow()
            .child(Node::Typst { source, whole: true })
            .child(marks)
            .children(self.notes(ix))
            .children(self.hint(ix))
            .children(self.card(ix));
        sheet.into()
    }

    fn marks(&self, ix: usize) -> Vec<Shape> {
        let page = &self.pages[ix];
        let mut shapes = vec![];
        if let Some(line) = self.lines.get(self.cursor).filter(|line| line.page == ix)
            && let Some(b) = page.boxes(line.glyphs.clone()).first()
        {
            shapes.push(Shape::Rect { x: b.x - 9., y: b.y - 1., width: 2.5, height: b.height + 2., radius: 1., fill: Some(paint(ACCENT, 0xff)), stroke: None });
            shapes.push(Shape::Rect {
                x: b.x - 2.,
                y: b.y - 1.,
                width: b.width + 4.,
                height: b.height + 2.,
                radius: 1.5,
                fill: Some(paint(ACCENT, 0x14)),
                stroke: None,
            });
        }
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
        for (k, thread) in self.threads.iter().enumerate().filter(|(_, thread)| thread.page == ix) {
            if self.open == Some(k) {
                mark(thread.glyphs, ACCENT, 0x2c, 0);
            } else {
                mark(thread.glyphs, NOTE, 0x26, 0);
            }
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
        self.on_cursor().filter(|k| self.open != Some(*k) && self.threads[*k].page == ix)?;
        let line = self.lines.get(self.cursor)?;
        let page = &self.pages[ix];
        let b = page.boxes(line.glyphs.clone()).first().cloned()?;
        let style = at(Some((b.y + b.height) / page.height.max(1.) * 100. + 0.2), None, b.x / page.width.max(1.) * 100., 30.);
        let label = text("↵ open · x delete").size(size::SMALL).color(Color::Dim);
        let pill = div().pad(6, 1).round(4).fill(Color::Surface).border(Color::Border).child(label);
        Some(div().row().child(pill).style(|s| (s.position, s.inset, s.width) = (style.position, style.inset, style.width)).into())
    }

    fn card(&self, ix: usize) -> Option<Node> {
        let thread = self.open.and_then(|k| self.threads.get(k)).filter(|thread| thread.page == ix)?;
        let page = &self.pages[ix];
        let boxes = page.boxes(thread.glyphs.0..thread.glyphs.1);
        let (h, w) = (page.height.max(1.), page.width.max(1.));
        let top = boxes.first().map_or(0., |b| b.y / h * 100.);
        let bottom = boxes.iter().map(|b| (b.y + b.height) / h * 100.).fold(top, f32::max);
        let z = self.zoom.max(1.);
        let (wide, shown) = (CARD_SHARE / z, (self.pan / z, (self.pan + 100.) / z));
        let left = boxes.first().map_or(0., |b| b.x / w * 100. - 2.).clamp(shown.0 + 3. / z, (shown.1 - wide - 3. / z).max(shown.0));
        let style = if top > 55. { at(None, Some(100. - top + 1.), left, wide) } else { at(Some(bottom + 1.), None, left, wide) };
        let working = self.working.contains(&thread.agent);
        let last = thread.turns.len().saturating_sub(1);
        let mut turns: Vec<Node> = vec![];
        for (i, turn) in thread.turns.iter().enumerate() {
            if i < last {
                turns.push(text(turn.asked.clone()).size(size::SMALL).color(Color::Dim).style(|s| s.lines = Some(1)).into());
                continue;
            }
            turns.push(text(turn.asked.clone()).size(size::SMALL).bold().color(Color::Muted).into());
            if turn.answer.trim().is_empty() {
                turns.push(text(if working { "…" } else { "No answer." }).size(size::SMALL).color(Color::Dim).into());
            } else {
                turns.push(Node::Typst { source: thread::linked(&turn.answer, |page, quote| self.peek(page, quote)), whole: false });
            }
        }
        let placeholder = if thread.turns.is_empty() { "Ask about this…" } else { "Ask more…" };
        let field = div().size(size::SMALL).child(Node::Field { id: ASK.into(), placeholder: placeholder.into() });
        let said = match &self.failed {
            Some(failed) => Some(text(failed.clone()).size(size::SMALL).color(Color::Danger)),
            None if self.wait => Some(text("Wait for the answer, then ask again (what you wrote is kept)").size(size::SMALL).color(Color::Warning)),
            None => None,
        };
        let said_so_far = div().id(format!("thread:{}:{}", thread.agent, self.opened)).gap(4).children(turns).style(|s| {
            (s.shrink, s.min_height, s.overflow_y) = (Some(1.), Some(Length::Rem(0.)), Some(Overflow::Bottom));
        });
        let card = div()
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
            })
            .into(),
        )
    }

    fn notes(&self, ix: usize) -> Vec<Node> {
        let page = &self.pages[ix];
        let mut placed: Vec<(f32, usize)> = self
            .threads
            .iter()
            .enumerate()
            .filter(|(_, thread)| thread.page == ix)
            .map(|(k, thread)| (page.boxes(thread.glyphs.0..thread.glyphs.1).first().map_or(0., |b| b.y / page.height.max(1.) * 100.), k))
            .collect();
        placed.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut floor = 0f32;
        placed
            .into_iter()
            .map(|(top, k)| {
                let top = top.max(floor);
                floor = top + NOTE_STEP;
                let open = self.open == Some(k);
                let dot = div().round(4).fill(if open { Color::Accent } else { Color::Dim }).style(|s| {
                    (s.width, s.height) = (Some(Length::of(7.)), Some(Length::of(7.)));
                    s.opacity = (!open).then_some(0.6);
                });
                div()
                    .center()
                    .press(format!("{THREAD}{k}"))
                    .child(dot)
                    .style(|s| {
                        s.position = Some(Position::Absolute);
                        s.inset = Sides { top: Some(Length::Percent(top)), right: Some(Length::Percent(0.6)), left: None, bottom: None };
                        (s.width, s.height) = (Some(Length::of(16.)), Some(Length::of(16.)));
                    })
                    .into()
            })
            .collect()
    }
}

tau_sdk::app!(Reader);
