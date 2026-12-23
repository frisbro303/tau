pub mod allow;
pub mod code;
pub mod guide;
pub mod tour;

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tau_protocol::size;
use tau_protocol::{Action, Agent, AgentId, Cmd, Color, Command, Flags, Grant, Heard, Key, Manifest, Message, Model, Msg, Node, Presence, Scroll, Setup, Shown, Tool, View, When, div, text};
use tau_sdk::{App, block};
use tour::{Step, Tour};

pub const GUIDE: AgentId = 1;
pub const SAY: &str = "say";
const FAMILY: &str = "opus";
const TOOLS: [&str; 2] = ["read", "bash"];
const OUTLINE: u16 = 240;
const TRAIL: usize = 5;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub at: usize,
    pub asked: bool,
    pub text: String,
    #[serde(default)]
    pub answer: String,
    #[serde(default)]
    pub answered: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct Kept {
    #[serde(default)]
    root: Option<String>,
    #[serde(default)]
    what: String,
    #[serde(default)]
    focus: String,
    #[serde(default)]
    tour: Option<Tour>,
    #[serde(default)]
    at: usize,
    #[serde(default)]
    seen: Vec<usize>,
    #[serde(default)]
    notes: Vec<Note>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Doing {
    Touring,
    Answering(usize),
}

#[derive(Default)]
pub struct Review {
    able: bool,
    root: Option<String>,
    what: String,
    focus: String,
    tour: Option<Tour>,
    at: usize,
    seen: BTreeSet<usize>,
    notes: Vec<Note>,
    files: BTreeMap<String, Result<String, String>>,
    reading: BTreeSet<String>,
    ready: bool,
    doing: Option<Doing>,
    since: u64,
    wants_tour: bool,
    questions: VecDeque<usize>,
    said: String,
    trail: Vec<String>,
    failed: Option<String>,
    now: u64,
}

impl App for Review {
    fn manifest() -> Manifest {
        let tool = Tool {
            name: "review".into(),
            description: "Open a guided code review in tau's Review session: a guide reads the code, then takes the user through it a step at a \
                          time in an order that makes sense, showing the code with notes and what to look for; at each step the user comments \
                          and asks the guide questions, and can hand the comments back to a chat. Use it whenever the user asks to review \
                          code, a diff, uncommitted changes, a branch, a commit or a pull request, instead of reviewing it in the chat \
                          yourself; also offer it after you've made a large change. To be taught how code works, use `learn` instead."
                .into(),
            input: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "The project's folder, absolute or from ~" },
                    "what": { "type": "string", "description": "What to review, as the user put it: \"the uncommitted changes\", \"the branch feature/x against main\", \"commit abc123\", \"how src/parser.rs works\"" },
                    "focus": { "type": "string", "description": "What the user cares about most, if they said: correctness, the API, performance, …" }
                },
                "required": ["path", "what"]
            }),
        };
        Manifest { tools: vec![tool], ..tau_sdk::manifest("review") }
    }

    fn init(flags: Flags) -> (Self, Vec<Cmd>) {
        let kept: Kept = flags.saved.and_then(|saved| serde_json::from_str(&saved).ok()).unwrap_or_default();
        let mut review = Review {
            able: able(&flags.grants),
            root: kept.root,
            what: kept.what,
            focus: kept.focus,
            tour: kept.tour,
            at: kept.at,
            seen: kept.seen.into_iter().collect(),
            notes: kept.notes,
            ..Review::default()
        };
        review.questions = review.notes.iter().enumerate().filter(|(_, note)| note.asked && !note.answered).map(|(ix, _)| ix).collect();
        review.wants_tour = review.tour.is_none() && !review.what.trim().is_empty();
        review.given(&flags.props);
        let mut out = vec![];
        review.go(&mut out);
        (review, out)
    }

    fn update(&mut self, msg: Msg, now: u64) -> Vec<Cmd> {
        self.now = now;
        let mut out = vec![];
        match msg {
            Msg::Call { tool, input } if tool == "review" => return called(&input),
            Msg::Props(props) => self.given(&props),
            Msg::Grants(grants) => self.able = able(&grants),
            Msg::Agent(GUIDE, heard) => self.heard(heard, &mut out),
            Msg::Read { path, text } => {
                self.reading.remove(&path);
                self.files.insert(path, text);
            }
            Msg::Entered { field, text, when } if field == SAY => self.said(&text, when, &mut out),
            Msg::Key { key, field } => self.key(key, field.is_some(), &mut out),
            Msg::Pressed(what) | Msg::Owner(Message::Do(what)) => self.pressed(&what, &mut out),
            _ => {}
        }
        self.go(&mut out);
        out
    }

    fn view(&self) -> View {
        let agents = if self.able {
            vec![Agent { id: GUIDE, setup: Setup { instructions: guide::INSTRUCTIONS.into(), tools: Some(TOOLS.map(String::from).to_vec()), approve: true } }]
        } else {
            vec![]
        };
        let (ui, blocks) = match &self.tour {
            Some(tour) => (self.touring(tour), self.blocks(tour)),
            None if self.what.trim().is_empty() => (self.asking(), vec![]),
            None => (div().grow().child(Node::Blocks { empty: Some(Box::new(self.reading())) }).into(), vec![]),
        };
        View { title: self.title(), listed: !self.what.trim().is_empty(), ui: Some(ui), blocks, presence: Some(self.presence()), agents, ..View::default() }
    }

    fn save(&self) -> Option<String> {
        let kept = Kept {
            root: self.root.clone(),
            what: self.what.clone(),
            focus: self.focus.clone(),
            tour: self.tour.clone(),
            at: self.at,
            seen: self.seen.iter().copied().collect(),
            notes: self.notes.clone(),
        };
        serde_json::to_string(&kept).ok()
    }
}

fn able(grants: &[Grant]) -> bool {
    [Grant::Models, Grant::Tools, Grant::Files].iter().all(|grant| grants.contains(grant))
}

fn called(input: &Value) -> Vec<Cmd> {
    let what = input["what"].as_str().map(str::trim).unwrap_or_default();
    let path = input["path"].as_str().map(str::trim).unwrap_or_default();
    if what.is_empty() || path.is_empty() {
        return vec![Cmd::Answer(Err("give the project's `path` and `what` to review".into()))];
    }
    let props = json!({ "path": path, "what": what, "focus": input["focus"].as_str().unwrap_or_default() });
    let said = format!("Opened a review of {what} in a Review session: its guide reads the code, then takes the user through it, and they comment and ask there.");
    vec![Cmd::Start { plugin: "review".into(), props }, Cmd::Answer(Ok(said))]
}

fn model_of(models: &[Model], current: &str) -> Option<String> {
    let provider = current.split('/').next().unwrap_or_default();
    let of = |m: &&Model| m.id.contains(FAMILY) || m.name.to_lowercase().contains(FAMILY);
    let model = models.iter().filter(of).find(|m| m.provider == provider).or_else(|| models.iter().find(of))?;
    Some(model.full()).filter(|full| full != current)
}

fn plural(count: usize, one: &str) -> String {
    format!("{count} {one}{}", if count == 1 { "" } else { "s" })
}

fn short(text: &str, most: usize) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    match line.char_indices().nth(most) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line.to_string(),
    }
}

impl Review {
    fn count(&self) -> usize {
        self.tour.as_ref().map_or(0, |tour| tour.steps.len())
    }

    fn end(&self) -> usize {
        self.count() + 1
    }

    fn step(&self, at: usize) -> Option<&Step> {
        self.tour.as_ref().and_then(|tour| tour.steps.get(at.checked_sub(1)?))
    }

    fn path(&self, file: &str) -> String {
        match &self.root {
            _ if file.starts_with('/') || file.starts_with("~/") => file.to_string(),
            Some(root) if !root.trim().is_empty() => format!("{}/{}", root.trim().trim_end_matches('/'), file.trim_start_matches("./")),
            _ => file.to_string(),
        }
    }

    fn title(&self) -> String {
        match &self.tour {
            Some(tour) if !tour.title.trim().is_empty() => format!("Review: {}", short(&tour.title, 48)),
            _ if !self.what.trim().is_empty() => format!("Review: {}", short(&self.what, 48)),
            _ => "Review".into(),
        }
    }

    fn given(&mut self, props: &Value) {
        let what = props["what"].as_str().map(str::trim).unwrap_or_default();
        if what.is_empty() {
            return;
        }
        self.root = props["path"].as_str().map(str::trim).filter(|path| !path.is_empty()).map(str::to_string);
        self.what = what.to_string();
        self.focus = props["focus"].as_str().unwrap_or_default().trim().to_string();
        self.restart();
    }

    fn restart(&mut self) {
        self.tour = None;
        (self.at, self.seen) = (0, BTreeSet::new());
        self.notes.clear();
        self.questions.clear();
        self.files.clear();
        self.failed = None;
        self.wants_tour = true;
    }

    fn go(&mut self, out: &mut Vec<Cmd>) {
        let wanted: Vec<String> = self
            .tour
            .iter()
            .flat_map(|tour| &tour.steps)
            .filter(|step| step.diffed().is_none() && !step.file.trim().is_empty())
            .map(|step| self.path(&step.file))
            .collect();
        for path in wanted {
            if !self.files.contains_key(&path) && self.reading.insert(path.clone()) {
                out.push(Cmd::Read(path));
            }
        }
        if !self.able || !self.ready || self.doing.is_some() {
            return;
        }
        if self.wants_tour {
            self.wants_tour = false;
            (self.doing, self.since) = (Some(Doing::Touring), self.now);
            self.said.clear();
            self.trail.clear();
            self.failed = None;
            let prompt = guide::tour(self.root.as_deref(), &self.what, &self.focus);
            out.extend([Cmd::Agent(GUIDE, Command::Clear), Cmd::Agent(GUIDE, Command::Run(prompt))]);
        } else if let Some(ix) = self.questions.pop_front() {
            let Some(note) = self.notes.get(ix) else { return };
            let prompt = guide::question(note.at, self.count(), self.step(note.at), &note.text);
            (self.doing, self.since) = (Some(Doing::Answering(ix)), self.now);
            out.push(Cmd::Agent(GUIDE, Command::Run(prompt)));
        }
    }

    fn heard(&mut self, heard: Heard, out: &mut Vec<Cmd>) {
        match heard {
            Heard::Models { models, current } => match model_of(&models, &current) {
                Some(model) if !self.ready => out.push(Cmd::Agent(GUIDE, Command::SetModel(model))),
                _ => self.ready = true,
            },
            Heard::ModelSet(_) => self.ready = true,
            Heard::Asks { call, name, input } => out.push(Cmd::Agent(
                GUIDE,
                match allow::allowed(&name, &input) {
                    Ok(()) => Command::Allow { call },
                    Err(why) => Command::Refuse { call, why },
                },
            )),
            Heard::Text(said) => match self.doing {
                Some(Doing::Touring) => self.said.push_str(&said),
                Some(Doing::Answering(ix)) => {
                    if let Some(note) = self.notes.get_mut(ix) {
                        note.answer.push_str(&said);
                    }
                }
                None => {}
            },
            Heard::ToolCall { summary, .. } if self.doing == Some(Doing::Touring) => {
                self.trail.push(summary);
                if self.trail.len() > TRAIL {
                    self.trail.remove(0);
                }
            }
            Heard::Error(why) => self.failed = Some(why),
            Heard::Done { .. } => match self.doing.take() {
                Some(Doing::Touring) => {
                    match tour::answer(&self.said) {
                        Some(tour) => {
                            self.tour = Some(tour);
                            (self.at, self.seen) = (0, BTreeSet::from([0]));
                            self.failed = None;
                        }
                        None if self.failed.is_some() => {}
                        None => self.failed = Some("The guide answered without a tour.".into()),
                    }
                    out.push(Cmd::Save);
                }
                Some(Doing::Answering(ix)) => {
                    if let Some(note) = self.notes.get_mut(ix) {
                        note.answered = true;
                        if note.answer.trim().is_empty() {
                            note.answer = self.failed.take().unwrap_or_else(|| "The guide said nothing.".into());
                        }
                    }
                    out.push(Cmd::Save);
                }
                None => {}
            },
            _ => {}
        }
    }

    fn said(&mut self, text: &str, when: When, out: &mut Vec<Cmd>) {
        let text = text.trim();
        if text.is_empty() {
            if when == When::Next {
                self.move_by(1, out);
            }
            return;
        }
        if self.tour.is_none() {
            return;
        }
        let (asked, text) = match text.strip_prefix('?') {
            Some(rest) if !rest.trim().is_empty() => (true, rest.trim()),
            _ => (when == When::Now || text.ends_with('?'), text),
        };
        self.notes.push(Note { at: self.at, asked, text: text.to_string(), ..Note::default() });
        if asked {
            self.questions.push_back(self.notes.len() - 1);
        }
        out.extend([Cmd::SetField { id: SAY.into(), text: String::new() }, Cmd::Save, Cmd::Scroll(Scroll::End)]);
    }

    fn key(&mut self, key: Key, in_field: bool, out: &mut Vec<Cmd>) {
        if self.tour.is_none() {
            return;
        }
        match key {
            Key::Tab => self.move_by(1, out),
            Key::BackTab => self.move_by(-1, out),
            Key::Right | Key::Char('l') | Key::Char('n') if !in_field => self.move_by(1, out),
            Key::Left | Key::Char('h') | Key::Char('p') if !in_field => self.move_by(-1, out),
            Key::Up | Key::Char('k') => out.push(Cmd::Scroll(Scroll::Up)),
            Key::Down | Key::Char('j') => out.push(Cmd::Scroll(Scroll::Down)),
            Key::FastUp => out.push(Cmd::Scroll(Scroll::PageUp)),
            Key::FastDown => out.push(Cmd::Scroll(Scroll::PageDown)),
            Key::Enter if !in_field => self.move_by(1, out),
            Key::Escape if !in_field => out.push(Cmd::FocusField(SAY.into())),
            _ => {}
        }
    }

    fn move_by(&mut self, by: isize, out: &mut Vec<Cmd>) {
        let to = self.at.saturating_add_signed(by).min(self.end());
        self.go_to(to, out);
    }

    fn go_to(&mut self, to: usize, out: &mut Vec<Cmd>) {
        if self.tour.is_none() || to > self.end() || to == self.at {
            return;
        }
        self.at = to;
        self.seen.insert(to);
        out.extend([Cmd::Scroll(Scroll::Top), Cmd::Save]);
    }

    fn pressed(&mut self, what: &str, out: &mut Vec<Cmd>) {
        if let Some(to) = what.strip_prefix("go:").and_then(|to| to.parse().ok()) {
            return self.go_to(to, out);
        }
        if let Some(ix) = what.strip_prefix("drop:").and_then(|ix| ix.parse::<usize>().ok()) {
            return self.drop_note(ix, out);
        }
        if let Some(ix) = what.strip_prefix("ask:").and_then(|ix| ix.parse::<usize>().ok()) {
            if let Some(note) = self.notes.get_mut(ix).filter(|note| !note.asked) {
                note.asked = true;
                self.questions.push_back(ix);
                out.push(Cmd::Save);
            }
            return;
        }
        match what {
            "next" => self.move_by(1, out),
            "back" => self.move_by(-1, out),
            "overview" => self.go_to(0, out),
            "end" => self.go_to(self.end(), out),
            "copy" => out.push(Cmd::Copy(self.markdown())),
            "chat" => {
                let title = self.tour.as_ref().map_or(self.what.clone(), |tour| tour.title.clone());
                let context = format!(
                    "The user reviewed code in tau's Review session and left these comments. When they ask, address them in the code.\n\n{}",
                    self.markdown()
                );
                out.push(Cmd::Start { plugin: "chat".into(), props: json!({ "title": format!("Review: {}", short(&title, 40)), "context": context }) });
            }
            "again" if self.able && !self.what.trim().is_empty() && self.doing.is_none() => {
                self.restart();
                out.push(Cmd::Save);
            }
            "stop" if self.doing.is_some() => out.push(Cmd::Agent(GUIDE, Command::Cancel)),
            _ => {}
        }
    }

    fn drop_note(&mut self, ix: usize, out: &mut Vec<Cmd>) {
        if self.notes.get(ix).is_none_or(|note| note.asked && !note.answered) {
            return;
        }
        self.notes.remove(ix);
        for queued in self.questions.iter_mut() {
            if *queued > ix {
                *queued -= 1;
            }
        }
        if let Some(Doing::Answering(answering)) = &mut self.doing
            && *answering > ix
        {
            *answering -= 1;
        }
        out.push(Cmd::Save);
    }

    fn comments(&self) -> usize {
        self.notes.iter().filter(|note| !note.asked).count()
    }

    pub fn markdown(&self) -> String {
        let title = self.tour.as_ref().map_or(self.what.clone(), |tour| tour.title.clone());
        let mut out = format!("# Review: {title}\n\n{}", self.what.trim());
        if let Some(root) = &self.root {
            out.push_str(&format!(" ({root})"));
        }
        out.push('\n');
        for at in 0..=self.end() {
            let said: Vec<&Note> = self.notes.iter().filter(|note| note.at == at && !note.asked).collect();
            if said.is_empty() {
                continue;
            }
            let heading = match self.step(at) {
                Some(step) if step.place().is_empty() => format!("{at}. {}", step.title),
                Some(step) => format!("{at}. {} ({})", step.title, step.place()),
                None if at == 0 => "On the whole".into(),
                None => "Overall".into(),
            };
            out.push_str(&format!("\n## {heading}\n\n"));
            for note in said {
                out.push_str(&format!("- {}\n", note.text.replace('\n', "\n  ")));
            }
        }
        if self.comments() == 0 {
            out.push_str("\nNo comments.\n");
        }
        out
    }

    fn asking(&self) -> Node {
        let page = div()
            .width(560)
            .gap(10)
            .pad(0, 40)
            .child(text("Review code").bold().size(size::TITLE))
            .child(text("Ask for a review in a chat (\"walk me through my uncommitted changes in ~/proj\"): it opens one here.").color(Color::Muted));
        div().grow().center().child(page).into()
    }

    fn reading(&self) -> Node {
        let mut page = div().width(560).gap(10).pad(0, 20);
        page = page.child(text(self.title()).bold().size(size::HEADING));
        if let Some(root) = &self.root {
            page = page.child(div().mono().size(size::SMALL).color(Color::Dim).child(text(root.clone())));
        }
        match (&self.doing, &self.failed) {
            (Some(_), _) => {
                page = page.child(div().row().gap(6).color(Color::Accent).child(text("The guide is reading the code")).child(Node::Clock { since: self.since }));
                for summary in &self.trail {
                    page = page.child(div().mono().size(size::SMALL).color(Color::Dim).child(text(short(summary, 90))));
                }
            }
            (None, Some(failed)) => {
                page = page.child(text(failed.clone()).color(Color::Danger)).child(button("Try again", "again"));
            }
            (None, None) if !self.able => page = page.child(text("The review needs your models, tau's tools and your files.").color(Color::Danger)),
            (None, None) => page = page.child(text("Waiting for the guide…").color(Color::Muted)),
        }
        page.into()
    }

    fn touring(&self, tour: &Tour) -> Node {
        let main = div().grow().child(Node::Blocks { empty: None }).child(self.footer());
        div().grow().row().child(self.outline(tour)).child(main).into()
    }

    fn outline(&self, tour: &Tour) -> Node {
        let mut column = div().width(OUTLINE).fill(Color::Surface).pad(10, 14).gap(2).size(size::SMALL);
        column = column.child(div().pad(8, 0).child(text(short(&tour.title, 60)).bold())).child(div().pad(8, 6).child(text(short(&self.what, 80)).size(size::SMALL).color(Color::Dim)));
        let entry = |at: usize, number: String, title: String| {
            let here = at == self.at;
            let comments = self.notes.iter().filter(|note| note.at == at && !note.asked).count();
            let questions = self.notes.iter().filter(|note| note.at == at && note.asked).count();
            let marks: Vec<String> = [(comments, "✎"), (questions, "?")].into_iter().filter(|(count, _)| *count > 0).map(|(count, mark)| format!("{mark}{count}")).collect();
            let shade = if here {
                Color::Foreground
            } else if self.seen.contains(&at) {
                Color::Muted
            } else {
                Color::Dim
            };
            div()
                .row()
                .gap(8)
                .pad(8, 4)
                .round(4)
                .fill(here.then_some(Color::User))
                .hover(Color::Background)
                .press(format!("go:{at}"))
                .child(text(number).width(18).color(if here { Color::Accent } else { Color::Dim }))
                .child(text(title).grow().color(shade))
                .child(text(marks.join(" ")).color(Color::Accent))
        };
        column = column.child(entry(0, "·".into(), "Overview".into()));
        for (name, range) in tour::parts(&tour.steps) {
            let here = range.contains(&self.at.wrapping_sub(1));
            if !name.is_empty() {
                let span = format!("{}–{}", range.start + 1, range.end);
                column = column.child(
                    div()
                        .row()
                        .gap(8)
                        .pad(8, 4)
                        .round(4)
                        .hover(Color::Background)
                        .press(format!("go:{}", range.start + 1))
                        .child(text(name).bold().grow().color(if here { Color::Foreground } else { Color::Muted }))
                        .child(text(span).color(Color::Dim)),
                );
                if !here {
                    continue;
                }
            }
            for ix in range {
                column = column.child(entry(ix + 1, (ix + 1).to_string(), tour.steps[ix].title.clone()));
            }
        }
        column.child(entry(self.end(), "✓".into(), "Your review".into())).into()
    }

    fn footer(&self) -> Node {
        let placeholder = if self.at == self.end() {
            "A comment on the whole · end with ? or press ⌘↵ to ask the guide"
        } else {
            "Comment on this · end with ? or press ⌘↵ to ask the guide · ↵ alone goes on"
        };
        let mut hints = div().row().gap(14).size(size::SMALL).color(Color::Dim);
        match self.doing {
            Some(Doing::Answering(_)) => {
                hints = hints.child(div().row().gap(4).color(Color::Accent).child(text("The guide is answering")).child(Node::Clock { since: self.since }));
                if !self.questions.is_empty() {
                    hints = hints.child(text(format!("{} waiting", plural(self.questions.len(), "question"))));
                }
            }
            _ => hints = hints.child(text(match self.at {
                0 => "The overview".to_string(),
                at if at == self.end() => "Your review".to_string(),
                at => format!("Step {at} of {}", self.count()),
            })),
        }
        hints = hints.child(div().grow()).child(text("⇥ next · ⇧⇥ back · ⌃J ⌃K scroll"));
        div()
            .fill(Color::Surface)
            .pad(16, 10)
            .gap(6)
            .rule(if self.doing.is_some() { Color::Accent } else { Color::Border })
            .child(hints)
            .child(Node::Field { id: SAY.into(), placeholder: placeholder.into() })
            .into()
    }

    fn blocks(&self, tour: &Tour) -> Vec<Shown> {
        let base = self.at as u64 * 10_000;
        let mut blocks = vec![];
        match self.step(self.at) {
            Some(step) => {
                blocks.push(block(base, self.head(step), false));
                if !step.note.trim().is_empty() {
                    blocks.push(block(base + 1, Node::Typst { source: step.note.clone(), whole: false }, false));
                }
                blocks.push(block(base + 2, self.code(step), false));
                if !step.check.is_empty() {
                    let check = div()
                        .border(Color::Border)
                        .round(6)
                        .pad(12, 8)
                        .gap(4)
                        .child(text("Look for").bold().size(size::SMALL).color(Color::Warning))
                        .child(Node::Typst { source: code::listed(&step.check), whole: false });
                    blocks.push(block(base + 3, check.into(), false));
                }
            }
            None if self.at == 0 => {
                let head = div()
                    .gap(4)
                    .pad(0, 6)
                    .child(text(tour.title.clone()).bold().size(size::TITLE))
                    .child(text(format!("{} · {}", self.what.trim(), plural(tour.steps.len(), "step"))).color(Color::Muted));
                blocks.push(block(base, head.into(), false));
                blocks.push(block(base + 1, Node::Typst { source: tour.overview.clone(), whole: false }, false));
                blocks.push(block(base + 2, div().row().gap(8).child(button("Start the tour  ↵", "next")).into(), false));
            }
            None => blocks.extend(self.summary(base)),
        }
        for (ix, note) in self.notes.iter().enumerate().filter(|(_, note)| note.at == self.at) {
            let answering = self.doing == Some(Doing::Answering(ix));
            blocks.push(block(base + 100 + ix as u64, self.note(ix, note, answering), answering));
        }
        blocks
    }

    fn head(&self, step: &Step) -> Node {
        let line = div().row().gap(10).child(text(format!("{} / {}", self.at, self.count())).color(Color::Dim).size(size::BODY)).child(text(step.title.clone()).bold().size(size::HEADING).grow());
        let mut head = div().gap(4).pad(0, 6).child(line);
        if !step.place().is_empty() {
            head = head.child(div().mono().size(size::SMALL).color(Color::Muted).child(text(step.place())));
        }
        head.into()
    }

    fn code(&self, step: &Step) -> Node {
        let frame = div().border(Color::Border).round(6).pad(12, 10);
        if let Some(diff) = step.diffed() {
            let one_file = diff.lines().filter(|line| line.starts_with("+++ ")).count() <= 1 && !step.file.trim().is_empty();
            let path = one_file.then(|| self.path(&step.file));
            return frame.child(Node::Typst { source: code::diff(diff, step.lang(), path.as_deref()), whole: true }).into();
        }
        if step.file.trim().is_empty() {
            return div().into();
        }
        let shown: Node = match self.files.get(&self.path(&step.file)) {
            None => text("Reading the file…").color(Color::Dim).into(),
            Some(Err(why)) => text(format!("Couldn't read {}: {why}", step.file)).color(Color::Danger).into(),
            Some(Ok(file)) => {
                let (first, lines, cut) = tour::excerpt(file, step.from, step.to);
                let typeset = Node::Typst { source: code::numbered(&lines, first, &step.focus, step.lang(), Some(&self.path(&step.file))), whole: true };
                if cut {
                    return frame.gap(6).child(typeset).child(text("⋯ cut here: ask the guide for the rest").size(size::SMALL).color(Color::Dim)).into();
                }
                typeset
            }
        };
        frame.child(shown).into()
    }

    fn note(&self, ix: usize, note: &Note, answering: bool) -> Node {
        let drop = || div().pad(6, 0).round(3).color(Color::Dim).hover(Color::Surface).press(format!("drop:{ix}")).child(text("×"));
        if !note.asked {
            return div()
                .row()
                .gap(10)
                .pad(12, 8)
                .round(6)
                .border(Color::Border)
                .child(text("✎").color(Color::Accent))
                .child(text(note.text.clone()).grow())
                .child(div().pad(6, 0).round(3).size(size::SMALL).color(Color::Accent).hover(Color::Surface).press(format!("ask:{ix}")).child(text("ask")))
                .child(drop())
                .into();
        }
        let mut question = div().row().gap(10).child(text("?").bold().color(Color::Accent)).child(text(note.text.clone()).bold().grow());
        if note.answered {
            question = question.child(drop());
        }
        let mut thread = div().gap(6).pad(12, 10).round(6).fill(Color::User).child(question);
        thread = match (note.answer.trim().is_empty(), answering) {
            (true, true) => thread.child(div().row().gap(6).size(size::SMALL).color(Color::Muted).child(text("The guide is looking")).child(Node::Clock { since: self.since })),
            (true, false) if !note.answered => thread.child(text("Waiting for the guide").size(size::SMALL).color(Color::Dim)),
            _ => thread.child(Node::Typst { source: note.answer.clone(), whole: false }),
        };
        thread.into()
    }

    fn summary(&self, base: u64) -> Vec<Shown> {
        let comments = self.comments();
        let seen = self.seen.iter().filter(|at| (1..self.end()).contains(*at)).count();
        let head = div()
            .gap(4)
            .pad(0, 6)
            .child(text("Your review").bold().size(size::TITLE))
            .child(text(format!("{} · {} of {} steps seen", plural(comments, "comment"), seen, self.count())).color(Color::Muted));
        let mut blocks = vec![block(base, head.into(), false)];
        for at in 0..self.end() {
            let said: Vec<&Note> = self.notes.iter().filter(|note| note.at == at && !note.asked).collect();
            if said.is_empty() {
                continue;
            }
            let title = self.step(at).map_or("On the whole".to_string(), |step| format!("{at}. {}", step.title));
            let mut part = div().gap(4).pad(10, 8).round(6).hover(Color::Surface).press(format!("go:{at}")).child(text(title).bold());
            if let Some(place) = self.step(at).map(Step::place).filter(|place| !place.is_empty()) {
                part = part.child(div().mono().size(size::SMALL).color(Color::Dim).child(text(place)));
            }
            for note in said {
                part = part.child(div().row().gap(8).child(text("✎").color(Color::Accent)).child(text(note.text.clone()).grow()));
            }
            blocks.push(block(base + 10 + at as u64, part.into(), false));
        }
        if comments == 0 {
            blocks.push(block(base + 5, text("No comments yet.").color(Color::Dim).into(), false));
        }
        let buttons = div().row().gap(8).pad(0, 8).child(button("Copy as Markdown", "copy")).child(button("Hand to a chat", "chat")).child(button("Tour again", "again"));
        blocks.push(block(base + 9_000, buttons.into(), false));
        blocks
    }

    fn presence(&self) -> Presence {
        let action = |id: &str, name: &str| Action { id: id.into(), name: name.into(), about: String::new() };
        let mut actions = vec![];
        if self.tour.is_some() {
            actions.extend([
                action("next", "Next step"),
                action("back", "Previous step"),
                action("overview", "The overview"),
                action("end", "Your review"),
                action("copy", "Copy the review as Markdown"),
                action("chat", "Hand the review to a chat"),
            ]);
        }
        if self.doing.is_some() {
            actions.push(action("stop", "Stop the guide"));
        } else if !self.what.trim().is_empty() {
            actions.push(action("again", "Tour again"));
        }
        let status = match (self.doing, &self.tour) {
            (Some(Doing::Touring), _) => Some(text("the guide is reading").color(Color::Accent)),
            (Some(Doing::Answering(_)), _) => Some(text("the guide is answering").color(Color::Accent)),
            (None, Some(_)) if self.at > 0 && self.at <= self.count() => Some(text(format!("step {}/{} · {}", self.at, self.count(), plural(self.comments(), "comment"))).color(Color::Muted)),
            (None, Some(_)) => Some(text(plural(self.comments(), "comment")).color(Color::Muted)),
            (None, None) => None,
        };
        let notice = self.failed.as_ref().map(|failed| short(failed, 80));
        Presence { actions, status: status.map(Into::into), notice }
    }
}

fn button(label: &str, press: &str) -> tau_protocol::Div {
    div().pad(12, 5).round(5).border(Color::Border).hover(Color::Surface).press(press).child(text(label))
}

tau_sdk::app!(Review);

#[cfg(test)]
mod tests;
