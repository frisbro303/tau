mod story;
mod text;

use serde_json::{Value, json};
use tau_protocol::size;
use tau_protocol::{
    Agent, BlockId, Canvas, Cmd, Color, Command, Flags, Heard, Key, Length, MAIN, Manifest, Message, Msg, Node, Paint, Pointer, Position, Scroll, Setup, Shape,
    Shown, Sides, Stroke, To, Tool, View, ViewBox, div, text,
};
use tau_sdk::App;

use story::{Stop, Story};
use text::{Line, Page};

const KEYS: &str = "reader";
const ASK: &str = "ask";
const PAGE: &str = "page:";
const STORY: &str = "story:";
const PAGE_SHARE: f32 = 68.;
const ACCENT: u32 = 0xc2410c00;
const GREY: u32 = 0x80808000;

#[derive(Default)]
pub struct Reader {
    path: Option<String>,
    pages: Vec<Page>,
    lines: Vec<Line>,
    cursor: usize,
    visual: Option<usize>,
    typed: String,
    loading: bool,
    failed: Option<String>,
    dragging: Option<(usize, usize, usize)>,
    selection: Option<(usize, usize, usize)>,
    asking: bool,
    saying: bool,
    stories: Vec<Story>,
    current: Option<usize>,
    working: bool,
    told: bool,
    escaped: bool,
    waiting: Option<String>,
    following: Option<usize>,
}

impl App for Reader {
    fn manifest() -> Manifest {
        let open = Tool {
            name: "open".into(),
            description: "Open a PDF in tau's reader, a session of its own beside this one that the user goes to with ⌥Tab. There they select \
                          a passage and ask about it, and the answer is a story of stops through the document."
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
            stories: serde_json::from_value(saved["stories"].clone()).unwrap_or_default(),
            told: saved["told"].as_bool().unwrap_or(false),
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
                    self.pointed(page, what, x, y, &mut out);
                }
            }
            Msg::Pressed(press) => {
                if let Some(ix) = press.strip_prefix(STORY).and_then(|ix| ix.parse().ok()) {
                    self.replay(ix, &mut out);
                }
            }
            Msg::Key { field: Some(field), key } if field == KEYS => self.key(key, &mut out),
            Msg::Key { field: Some(field), key: Key::Escape } if field == ASK => {
                (self.asking, self.saying) = (false, false);
                out.push(Cmd::FocusField(KEYS.into()));
            }
            Msg::Typed { field, text } if field == ASK => {
                if !text.trim().is_empty() && !self.asking && !self.saying {
                    self.typing_starts();
                }
                self.typed = text;
            }
            Msg::Entered { field, text, .. } if field == ASK => {
                out.push(Cmd::SetField { id: ASK.into(), text: String::new() });
                if self.saying_now() {
                    self.say(text, &mut out);
                } else {
                    self.ask(text, &mut out);
                }
            }
            Msg::Agent(MAIN, heard) => self.heard(heard, &mut out),
            _ => {}
        }
        out
    }

    fn view(&self) -> View {
        let title = self.path.as_deref().map_or("Reader", |path| path.rsplit('/').next().unwrap_or(path)).to_string();
        let blocks = (0..self.pages.len()).map(|ix| Shown { id: block(ix), growing: false, node: Some(self.page(ix)) }).collect();
        let agent = Agent { id: MAIN, setup: Setup { instructions: story::INSTRUCTIONS.into(), tools: Some(vec![]), approve: false } };
        View { title, listed: self.path.is_some(), ui: Some(self.layout()), blocks, agents: vec![agent], ..View::default() }
    }

    fn save(&self) -> Option<String> {
        self.path.as_ref().map(|path| json!({ "path": path, "stories": self.stories, "told": self.told }).to_string())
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

impl Reader {
    fn open(&mut self, path: String, out: &mut Vec<Cmd>) {
        (self.path, self.loading, self.failed) = (Some(path.clone()), true, None);
        out.extend([Cmd::ReadBytes(path), Cmd::FocusField(KEYS.into()), Cmd::Save]);
    }

    fn loaded(&mut self, base64: Result<String, String>, out: &mut Vec<Cmd>) {
        use base64::Engine as _;
        self.loading = false;
        let bytes = base64.and_then(|data| base64::engine::general_purpose::STANDARD.decode(data).map_err(|e| e.to_string()));
        match bytes.and_then(text::pages) {
            Ok(pages) => {
                self.lines = text::lines(&pages);
                self.pages = pages;
            }
            Err(why) => self.failed = Some(format!("Couldn't open it: {why}")),
        }
        if let Some(story) = self.current.and_then(|ix| self.stories.get(ix)) {
            let page = story.stops.get(story.at).map_or(story.page, |stop| stop.page.saturating_sub(1));
            out.push(Cmd::Reveal { block: block(page), at: 0. });
        }
    }

    fn pointed(&mut self, page: usize, what: Pointer, x: f32, y: f32, out: &mut Vec<Cmd>) {
        let Some(glyph) = self.pages.get(page).and_then(|p| p.nearest(x, y)) else { return };
        match what {
            Pointer::Down => {
                (self.dragging, self.selection, self.asking) = (Some((page, glyph, glyph)), None, false);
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
                    }
                }
                None => {}
            },
            _ => {}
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
        let escaped = std::mem::take(&mut self.escaped);
        match key {
            Key::Enter => {
                self.typing_starts();
                out.push(Cmd::FocusField(ASK.into()));
            }
            Key::Char('j') | Key::Down => self.go(self.cursor + 1, out),
            Key::Char('k') | Key::Up => self.go(self.cursor.saturating_sub(1), out),
            Key::Char('J') => self.go(self.paragraph(true), out),
            Key::Char('K') => self.go(self.paragraph(false), out),
            Key::Char('v') => {
                self.visual = if self.visual.is_some() { None } else { Some(self.cursor) };
                self.selection = None;
            }
            Key::Tab => self.step(1, out),
            Key::BackTab => self.step(-1, out),
            Key::Escape if self.selection.is_some() || self.visual.is_some() => (self.selection, self.visual) = (None, None),
            Key::Escape if self.current.is_some() && escaped => self.end(out),
            Key::Escape if self.current.is_some() => self.escaped = true,
            key => {
                if let Some(scroll) = scrolled(&key) {
                    out.push(Cmd::Scroll(scroll));
                }
            }
        }
    }

    fn saying_now(&self) -> bool {
        self.saying || (self.current.is_some() && !self.asking && self.selection.is_none() && self.visual.is_none())
    }

    fn typing_starts(&mut self) {
        if self.saying_now() {
            self.saying = true;
        } else {
            self.selection = self.selection.or_else(|| self.chosen());
            (self.visual, self.asking) = (None, self.selection.is_some());
        }
    }

    fn go(&mut self, to: usize, out: &mut Vec<Cmd>) {
        let Some(line) = self.lines.get(to) else { return };
        self.cursor = to;
        let page = &self.pages[line.page];
        let y = page.boxes(line.glyphs.clone()).first().map_or(0., |b| b.y + b.height / 2.);
        out.push(Cmd::Reveal { block: block(line.page), at: y / page.height.max(1.) });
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

    fn ask(&mut self, question: String, out: &mut Vec<Cmd>) {
        let question = question.trim().to_string();
        let Some((page, from, to)) = self.selection.take().or_else(|| self.chosen()) else { return };
        self.asking = false;
        self.typed.clear();
        out.push(Cmd::FocusField(KEYS.into()));
        if question.is_empty() {
            return;
        }
        let selected = self.pages[page].words(from..to);
        let mut prompt = story::asked(page + 1, &selected, &question);
        if !self.told {
            let name = self.path.as_deref().unwrap_or("the PDF");
            prompt = format!("{}\n\n{prompt}", story::whole(&self.pages, name));
            self.told = true;
        }
        self.stories.push(Story { page, glyphs: (from, to), question, ..Story::default() });
        self.current = Some(self.stories.len() - 1);
        self.following = Some(0);
        self.run(prompt, out);
    }

    fn say(&mut self, text: String, out: &mut Vec<Cmd>) {
        self.saying = false;
        self.typed.clear();
        out.push(Cmd::FocusField(KEYS.into()));
        let text = text.trim().to_string();
        let Some(story) = self.current.and_then(|ix| self.stories.get_mut(ix)) else { return };
        if text.is_empty() {
            return;
        }
        let prompt = story::said(story, &text);
        story.stops.truncate(story.at + 1);
        story.said.push(text);
        (story.from, story.heard) = (story.stops.len(), String::new());
        self.following = Some(story.at + 1);
        self.run(prompt, out);
    }

    fn run(&mut self, prompt: String, out: &mut Vec<Cmd>) {
        self.failed = None;
        if self.working {
            self.waiting = Some(prompt);
            out.push(Cmd::Agent(MAIN, Command::Cancel));
        } else {
            self.working = true;
            out.push(Cmd::Agent(MAIN, Command::Run(prompt)));
        }
    }

    fn heard(&mut self, heard: Heard, out: &mut Vec<Cmd>) {
        match heard {
            Heard::Text(more) if self.waiting.is_none() => self.more(&more, out),
            Heard::Error(why) => self.failed = Some(why),
            Heard::Done { .. } => {
                self.working = false;
                if let Some(prompt) = self.waiting.take() {
                    self.working = true;
                    out.push(Cmd::Agent(MAIN, Command::Run(prompt)));
                } else {
                    out.push(Cmd::Save);
                }
            }
            _ => {}
        }
    }

    fn more(&mut self, more: &str, out: &mut Vec<Cmd>) {
        let Some(ix) = self.current else { return };
        let pages = &self.pages;
        let story = &mut self.stories[ix];
        story.heard.push_str(more);
        let mut stops = story::stops(&story.heard);
        for stop in &mut stops {
            place(stop, pages);
        }
        story.stops.truncate(story.from);
        story.stops.extend(stops);
        if let Some(wanted) = self.following.filter(|wanted| *wanted < story.stops.len()) {
            story.at = wanted;
            self.following = None;
            self.reveal(out);
        }
    }

    fn step(&mut self, by: isize, out: &mut Vec<Cmd>) {
        let Some(story) = self.current.and_then(|ix| self.stories.get_mut(ix)) else { return };
        let to = story.at as isize + by;
        if to < 0 {
            return;
        }
        if to as usize >= story.stops.len() {
            if self.working && by > 0 {
                self.following = Some(to as usize);
            }
            return;
        }
        story.at = to as usize;
        self.reveal(out);
    }

    fn reveal(&self, out: &mut Vec<Cmd>) {
        let Some(story) = self.current.and_then(|ix| self.stories.get(ix)) else { return };
        let Some(stop) = story.stops.get(story.at) else { return };
        let page = stop.page.saturating_sub(1).min(self.pages.len().saturating_sub(1));
        let Some(on) = self.pages.get(page) else { return };
        let y = stop.glyphs.and_then(|(from, to)| on.boxes(from..to).first().map(|b| b.y)).unwrap_or(0.);
        out.push(Cmd::Reveal { block: block(page), at: y / on.height.max(1.) });
    }

    fn replay(&mut self, ix: usize, out: &mut Vec<Cmd>) {
        if ix >= self.stories.len() {
            return;
        }
        self.stories[ix].at = 0;
        (self.current, self.escaped, self.selection) = (Some(ix), false, None);
        self.reveal(out);
        out.push(Cmd::FocusField(KEYS.into()));
    }

    fn end(&mut self, out: &mut Vec<Cmd>) {
        (self.current, self.saying, self.following) = (None, false, None);
        if self.working {
            out.push(Cmd::Agent(MAIN, Command::Cancel));
        }
        out.push(Cmd::Save);
    }
}

fn place(stop: &mut Stop, pages: &[Page]) {
    let wanted = stop.page.saturating_sub(1);
    let found = pages.get(wanted).and_then(|page| page.find(&stop.quote).map(|range| (wanted, range))).or_else(|| {
        let mut order: Vec<usize> = (0..pages.len()).collect();
        order.sort_by_key(|ix| ix.abs_diff(wanted));
        order.into_iter().find_map(|ix| pages[ix].find(&stop.quote).map(|range| (ix, range)))
    });
    if let Some((page, range)) = found {
        stop.page = page + 1;
        stop.glyphs = Some((range.start, range.end));
    }
}

fn paint(rgb: u32, alpha: u8) -> Paint {
    Paint::Rgba(rgb | alpha as u32)
}

fn quoted(path: &str) -> String {
    format!("\"{}\"", path.replace('\\', "\\\\").replace('"', "\\\""))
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
        div().grow().child(pages).children(self.bar()).into()
    }

    fn bar(&self) -> Option<Node> {
        let story = self.current.and_then(|ix| self.stories.get(ix));
        let said = match (&self.failed, story) {
            (Some(failed), _) if !self.pages.is_empty() => text(failed.clone()).color(Color::Danger),
            _ if self.escaped => text("Esc again to end this story").color(Color::Warning),
            (_, Some(story)) => {
                let more = if self.working { " · more coming" } else { "" };
                text(format!(
                    "Stop {} of {}{more} · Tab next · ⇧Tab back · ↵ say something · Esc Esc end",
                    (story.at + 1).min(story.stops.len()),
                    story.stops.len()
                ))
                .color(Color::Dim)
            }
            (_, None) if self.selection.is_some() || self.visual.is_some() => text("↵ ask about the selection · Esc clears it").color(Color::Dim),
            (_, None) if self.pages.is_empty() => return None,
            (_, None) => text("j k lines · J K paragraphs · v select · ↵ ask about this paragraph, or drag to select").color(Color::Dim),
        };
        let placeholder = if self.saying_now() {
            "Say something to the story… (↵ sends, Esc back to the page)"
        } else {
            "Ask about the selection, or the paragraph at the cursor… (↵ asks, Esc back to the page)"
        };
        let field = Node::Field { id: ASK.into(), placeholder: placeholder.into() };
        let hint = div().row().size(size::SMALL).child(said.grow());
        Some(div().pad(16, 8).gap(6).fill(Color::Surface).rule(Color::Border).child(hint).child(field).into())
    }

    fn page(&self, ix: usize) -> Node {
        let page = &self.pages[ix];
        let path = self.path.as_deref().unwrap_or_default();
        let source = format!("#set page(margin: 0pt)\n#block(fill: white, image({}, page: {}, width: 100%))", quoted(path), ix + 1);
        let marks = Canvas {
            style: overlay(),
            view: Some(ViewBox { x: 0., y: 0., width: page.width, height: page.height }),
            shapes: self.marks(ix),
            ..Canvas::default()
        }
        .on_drag(format!("{PAGE}{ix}"));
        let sheet = div()
            .style(|s| {
                s.width = Some(Length::Percent(PAGE_SHARE));
                s.aspect = Some(page.width / page.height.max(1.));
                s.position = Some(Position::Relative);
                s.shrink = Some(0.);
            })
            .shadow()
            .child(Node::Typst { source, whole: true })
            .child(marks);
        let margin = div().grow().style(|s| s.position = Some(Position::Relative)).children(self.notes(ix));
        div().row().gap(16).child(sheet).child(margin).into()
    }

    fn typing(&self, hint: &str) -> Node {
        match self.typed.trim() {
            "" => text(hint.to_string()).color(Color::Dim).into(),
            typed => text(typed.to_string()).into(),
        }
    }

    fn marks(&self, ix: usize) -> Vec<Shape> {
        let page = &self.pages[ix];
        let mut shapes = vec![];
        if let Some(line) = self.lines.get(self.cursor).filter(|line| line.page == ix && !self.pages.is_empty())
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
        match self.current.and_then(|s| self.stories.get(s)) {
            Some(story) => {
                if story.page == ix {
                    mark(story.glyphs, ACCENT, 0x24, 0);
                }
                for (at, stop) in story.stops.iter().enumerate() {
                    if let Some(glyphs) = stop.glyphs.filter(|_| stop.page == ix + 1) {
                        match at.cmp(&story.at) {
                            std::cmp::Ordering::Equal => mark(glyphs, ACCENT, 0x40, 0xff),
                            std::cmp::Ordering::Greater => mark(glyphs, GREY, 0x30, 0x90),
                            std::cmp::Ordering::Less => {}
                        }
                    }
                }
            }
            None => {
                for story in self.stories.iter().filter(|story| story.page == ix) {
                    mark(story.glyphs, GREY, 0x22, 0);
                }
            }
        }
        if let Some((_, from, to)) = self.selected().filter(|(page, ..)| *page == ix) {
            mark((from, to), 0x2563eb00, 0x38, 0);
        }
        shapes
    }

    fn notes(&self, ix: usize) -> Vec<Node> {
        let page = &self.pages[ix];
        let top = |glyphs: (usize, usize)| page.boxes(glyphs.0..glyphs.1).first().map_or(0., |b| b.y / page.height.max(1.) * 100.);
        let mut stacks: Vec<(f32, Vec<Node>)> = vec![];
        if let Some((_, from, to)) = self.selection.filter(|(page, ..)| *page == ix && self.asking) {
            stacks.push((top((from, to)), vec![card(Color::Accent, "YOU ASK", self.typing("Type your question below"), 1.)]));
        }
        match self.current.and_then(|s| self.stories.get(s)) {
            Some(story) => {
                let mut cards = vec![];
                let mut at = None;
                if story.page == ix {
                    at = Some(top(story.glyphs));
                    cards.push(card(Color::Accent, "YOU ASKED", text(story.question.clone()).into(), 1.));
                }
                if let Some(stop) = story.stops.get(story.at).filter(|stop| stop.page == ix + 1) {
                    at = at.or_else(|| stop.glyphs.map(top));
                    let label = format!("{} / {} · {}", story.at + 1, story.stops.len(), place_name(stop, ix + 1));
                    cards.push(card(Color::Border, &label, typst(&stop.note), 1.));
                    for (k, next) in story.stops.iter().enumerate().skip(story.at + 1) {
                        let label = format!("{} / {} · {}", k + 1, story.stops.len(), place_name(next, ix + 1));
                        cards.push(card(Color::Border, &label, text("").into(), 0.55));
                    }
                    if self.working {
                        cards.push(text("…").color(Color::Dim).into());
                    }
                    if self.saying {
                        cards.push(card(Color::Accent, "YOU SAY", self.typing("Type below"), 1.));
                    }
                } else if story.page == ix && story.stops.is_empty() && self.working {
                    cards.push(text("Thinking…").color(Color::Dim).into());
                }
                if !cards.is_empty() {
                    stacks.push((at.unwrap_or(0.), cards));
                }
            }
            None => {
                for (k, story) in self.stories.iter().enumerate().filter(|(_, story)| story.page == ix) {
                    let chip = div()
                        .pad(8, 4)
                        .round(4)
                        .fill(Color::Surface)
                        .border(Color::Border)
                        .size(size::SMALL)
                        .press(format!("{STORY}{k}"))
                        .hover(Color::Background)
                        .child(text(format!("? {}", story.question)).color(Color::Muted).style(|s| s.lines = Some(2)));
                    stacks.push((top(story.glyphs), vec![chip.into()]));
                }
            }
        }
        let mut placed: Vec<Node> = vec![];
        let mut last = -100.;
        for (y, cards) in stacks {
            let y = y.clamp(0., 60.).max(last);
            last = y + 4.;
            placed.push(
                div()
                    .gap(8)
                    .style(|s| {
                        s.position = Some(Position::Absolute);
                        s.inset = Sides { top: Some(Length::Percent(y)), left: Some(Length::Rem(0.)), right: Some(Length::Rem(0.)), bottom: None };
                    })
                    .children(cards)
                    .into(),
            );
        }
        placed
    }
}

fn place_name(stop: &Stop, here: usize) -> String {
    let page = if stop.page == here { "here".to_string() } else { format!("p. {}", stop.page) };
    match &stop.title {
        Some(title) => format!("{title}, {page}").to_uppercase(),
        None => page.to_uppercase(),
    }
}

fn typst(source: &str) -> Node {
    Node::Typst { source: source.to_string(), whole: true }
}

fn card(edge: Color, label: &str, body: Node, opacity: f32) -> Node {
    let label = text(label.to_string()).size(size::SMALL).bold().color(if edge == Color::Accent { Color::Accent } else { Color::Dim });
    div().gap(4).pad(10, 8).round(6).fill(Color::Surface).border(edge).style(|s| s.opacity = (opacity < 1.).then_some(opacity)).child(label).child(body).into()
}

fn overlay() -> tau_protocol::Style {
    tau_protocol::Style {
        position: Some(Position::Absolute),
        inset: Sides { top: Some(Length::Rem(0.)), left: Some(Length::Rem(0.)), right: None, bottom: None },
        width: Some(Length::Percent(100.)),
        height: Some(Length::Percent(100.)),
        ..tau_protocol::Style::default()
    }
}

tau_sdk::app!(Reader);
