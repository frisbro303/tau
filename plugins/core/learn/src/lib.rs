pub mod allow;
pub mod code;
pub mod guide;
pub mod plan;

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use plan::{Idea, Plan, Verdict};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tau_protocol::size;
use tau_protocol::{Action, Agent, AgentId, Cmd, Color, Command, Flags, Grant, Heard, Key, Manifest, Model, Msg, Node, Presence, Scroll, Setup, Shown, Tool, View, When, div, text};
use tau_sdk::{App, block};

pub const GUIDE: AgentId = 1;
pub const SAY: &str = "say";
const FAMILY: &str = "opus";
const TOOLS: [&str; 2] = ["read", "bash"];
const OUTLINE: u16 = 240;
const TRAIL: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Question,
    Answer,
    Ask,
    Shown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    pub at: usize,
    pub kind: Kind,
    pub text: String,
    #[serde(default)]
    pub expected: String,
    #[serde(default)]
    pub reply: String,
    #[serde(default)]
    pub verdict: Option<Verdict>,
    #[serde(default)]
    pub done: bool,
}

impl Turn {
    fn new(at: usize, kind: Kind, text: &str) -> Turn {
        let done = matches!(kind, Kind::Question | Kind::Shown);
        Turn { at, kind, text: text.trim().to_string(), expected: String::new(), reply: String::new(), verdict: None, done }
    }

    fn question(at: usize, text: &str, expected: &str) -> Turn {
        Turn { expected: expected.trim().to_string(), ..Turn::new(at, Kind::Question, text) }
    }

    fn right(&self) -> bool {
        self.kind == Kind::Answer && self.verdict == Some(Verdict::Right)
    }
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
    plan: Option<Plan>,
    #[serde(default)]
    at: usize,
    #[serde(default)]
    turns: Vec<Turn>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Doing {
    Planning,
    Marking(usize),
    Answering(usize),
    Mixing,
}

#[derive(Default)]
pub struct Learn {
    able: bool,
    root: Option<String>,
    what: String,
    focus: String,
    plan: Option<Plan>,
    at: usize,
    turns: Vec<Turn>,
    files: BTreeMap<String, Result<String, String>>,
    reading: BTreeSet<String>,
    ready: bool,
    doing: Option<Doing>,
    since: u64,
    wants_plan: bool,
    wants_mix: bool,
    waiting: VecDeque<usize>,
    said: String,
    trail: Vec<String>,
    failed: Option<String>,
    now: u64,
}

impl App for Learn {
    fn manifest() -> Manifest {
        let tool = Tool {
            name: "learn".into(),
            description: "Open tau's Learn session, which teaches the user a codebase or a part of one: a teacher reads the code, then \
                          teaches it one small idea at a time, showing the code, and after each idea asks the user a question and marks \
                          the answer, explaining again until they've understood it. Use it whenever the user asks to learn, understand or \
                          be taught how some code works, or to be quizzed on it."
                .into(),
            input: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "The project's folder, absolute or from ~" },
                    "what": { "type": "string", "description": "What to learn, as the user put it: \"this codebase\", \"how src/parser.rs works\", \"the adaptive subdivision in multiscale.jl\"" },
                    "focus": { "type": "string", "description": "What the user cares about most, if they said: the data layout, the algorithm, the architecture, …" }
                },
                "required": ["path", "what"]
            }),
        };
        Manifest { tools: vec![tool], ..tau_sdk::manifest("learn") }
    }

    fn init(flags: Flags) -> (Self, Vec<Cmd>) {
        let kept: Kept = flags.saved.and_then(|saved| serde_json::from_str(&saved).ok()).unwrap_or_default();
        let mut learn = Learn {
            able: able(&flags.grants),
            root: kept.root,
            what: kept.what,
            focus: kept.focus,
            plan: kept.plan,
            at: kept.at,
            turns: kept.turns,
            ..Learn::default()
        };
        learn.waiting = learn.turns.iter().enumerate().filter(|(_, turn)| !turn.done).map(|(ix, _)| ix).collect();
        learn.wants_plan = learn.plan.is_none() && !learn.what.trim().is_empty();
        learn.given(&flags.props);
        let mut out = vec![];
        learn.go(&mut out);
        (learn, out)
    }

    fn update(&mut self, msg: Msg, now: u64) -> Vec<Cmd> {
        self.now = now;
        let mut out = vec![];
        match msg {
            Msg::Call { tool, input } if tool == "learn" => return called(&input),
            Msg::Props(props) => self.given(&props),
            Msg::Grants(grants) => self.able = able(&grants),
            Msg::Agent(GUIDE, heard) => self.heard(heard, &mut out),
            Msg::Read { path, text } => {
                self.reading.remove(&path);
                self.files.insert(path, text);
            }
            Msg::Entered { field, text, when } if field == SAY => self.entered(&text, when, &mut out),
            Msg::Key { key, field } => self.key(key, field.is_some(), &mut out),
            Msg::Pressed(what) | Msg::Owner(tau_protocol::Message::Do(what)) => self.pressed(&what, &mut out),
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
        let (ui, blocks) = match &self.plan {
            Some(plan) => (self.learning(plan), self.blocks(plan)),
            None if self.what.trim().is_empty() => (self.asking(), vec![]),
            None => (div().grow().child(Node::Blocks { empty: Some(Box::new(self.reading())) }).into(), vec![]),
        };
        View { title: self.title(), listed: !self.what.trim().is_empty(), ui: Some(ui), blocks, presence: Some(self.presence()), agents, ..View::default() }
    }

    fn save(&self) -> Option<String> {
        let kept = Kept { root: self.root.clone(), what: self.what.clone(), focus: self.focus.clone(), plan: self.plan.clone(), at: self.at, turns: self.turns.clone() };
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
        return vec![Cmd::Answer(Err("give the project's `path` and `what` to learn".into()))];
    }
    let props = json!({ "path": path, "what": what, "focus": input["focus"].as_str().unwrap_or_default() });
    let said = format!(
        "Opened a lesson on {what} in a Learn session: its teacher reads the code, then teaches it one idea at a time, with a question after each."
    );
    vec![Cmd::Start { plugin: "learn".into(), props }, Cmd::Answer(Ok(said))]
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

fn button(label: &str, press: &str) -> tau_protocol::Div {
    div().pad(12, 5).round(5).border(Color::Border).hover(Color::Surface).press(press).child(text(label))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Standing {
    Open,
    FirstTry,
    Retried,
    Shown,
}

impl Learn {
    fn count(&self) -> usize {
        self.plan.as_ref().map_or(0, |plan| plan.ideas.len())
    }

    fn end(&self) -> usize {
        self.count() + 1
    }

    fn idea(&self, at: usize) -> Option<&Idea> {
        self.plan.as_ref().and_then(|plan| plan.ideas.get(at.checked_sub(1)?))
    }

    fn path(&self, file: &str) -> String {
        match &self.root {
            _ if file.starts_with('/') || file.starts_with("~/") => file.to_string(),
            Some(root) if !root.trim().is_empty() => format!("{}/{}", root.trim().trim_end_matches('/'), file.trim_start_matches("./")),
            _ => file.to_string(),
        }
    }

    fn title(&self) -> String {
        match &self.plan {
            Some(plan) if !plan.title.trim().is_empty() => format!("Learn: {}", short(&plan.title, 48)),
            _ if !self.what.trim().is_empty() => format!("Learn: {}", short(&self.what, 48)),
            _ => "Learn".into(),
        }
    }

    fn here(&self, at: usize) -> impl Iterator<Item = (usize, &Turn)> {
        self.turns.iter().enumerate().filter(move |(_, turn)| turn.at == at)
    }

    pub fn open_question(&self, at: usize) -> Option<usize> {
        let mut open = None;
        for (ix, turn) in self.here(at) {
            match turn.kind {
                Kind::Question => open = Some(ix),
                Kind::Shown => open = None,
                Kind::Answer if turn.right() => open = None,
                _ => {}
            }
        }
        open
    }

    fn marking(&self, at: usize) -> bool {
        self.here(at).any(|(_, turn)| turn.kind == Kind::Answer && !turn.done)
    }

    pub fn standing(&self, at: usize) -> Standing {
        if self.idea(at).is_some_and(|idea| idea.question.trim().is_empty()) {
            return Standing::FirstTry;
        }
        let answers: Vec<&Turn> = self.here(at).map(|(_, turn)| turn).filter(|turn| turn.kind == Kind::Answer && turn.done).collect();
        if self.here(at).any(|(_, turn)| turn.kind == Kind::Shown) {
            Standing::Shown
        } else if answers.first().is_some_and(|turn| turn.right()) {
            Standing::FirstTry
        } else if answers.iter().any(|turn| turn.right()) {
            Standing::Retried
        } else {
            Standing::Open
        }
    }

    pub fn furthest(&self) -> usize {
        (1..=self.count()).find(|&at| self.standing(at) == Standing::Open).unwrap_or(self.end())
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
        self.plan = None;
        self.at = 0;
        self.turns.clear();
        self.waiting.clear();
        self.files.clear();
        self.failed = None;
        self.wants_mix = false;
        self.wants_plan = true;
    }

    fn go(&mut self, out: &mut Vec<Cmd>) {
        let wanted: Vec<String> = self.plan.iter().flat_map(|plan| &plan.ideas).filter(|idea| !idea.file.trim().is_empty()).map(|idea| self.path(&idea.file)).collect();
        for path in wanted {
            if !self.files.contains_key(&path) && self.reading.insert(path.clone()) {
                out.push(Cmd::Read(path));
            }
        }
        if !self.able || !self.ready || self.doing.is_some() {
            return;
        }
        self.said.clear();
        if self.wants_plan {
            self.wants_plan = false;
            (self.doing, self.since) = (Some(Doing::Planning), self.now);
            self.trail.clear();
            self.failed = None;
            let prompt = guide::plan(self.root.as_deref(), &self.what, &self.focus);
            out.extend([Cmd::Agent(GUIDE, Command::Clear), Cmd::Agent(GUIDE, Command::Run(prompt))]);
        } else if let Some(ix) = self.waiting.pop_front() {
            let Some(turn) = self.turns.get(ix) else { return };
            let (at, count, idea) = (turn.at, self.count(), self.idea(turn.at));
            let (doing, prompt) = match turn.kind {
                Kind::Answer => {
                    let asked = self.turns[..ix].iter().rev().find(|before| before.at == at && before.kind == Kind::Question);
                    let (question, expected) = asked.map_or(("", ""), |asked| (asked.text.as_str(), asked.expected.as_str()));
                    (Doing::Marking(ix), guide::mark(at, count, idea, question, expected, &turn.text))
                }
                _ => (Doing::Answering(ix), guide::ask(at, count, idea, &turn.text)),
            };
            (self.doing, self.since) = (Some(doing), self.now);
            out.push(Cmd::Agent(GUIDE, Command::Run(prompt)));
        } else if self.wants_mix {
            self.wants_mix = false;
            (self.doing, self.since) = (Some(Doing::Mixing), self.now);
            let shaky: Vec<String> = (1..=self.count())
                .filter(|&at| matches!(self.standing(at), Standing::Retried | Standing::Shown))
                .filter_map(|at| self.idea(at).map(|idea| format!("{at}. {}", idea.title)))
                .collect();
            out.push(Cmd::Agent(GUIDE, Command::Run(guide::mix(&shaky))));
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
                Some(Doing::Answering(ix)) => {
                    if let Some(turn) = self.turns.get_mut(ix) {
                        turn.reply.push_str(&said);
                    }
                }
                Some(_) => self.said.push_str(&said),
                None => {}
            },
            Heard::ToolCall { summary, .. } if self.doing == Some(Doing::Planning) => {
                self.trail.push(summary);
                if self.trail.len() > TRAIL {
                    self.trail.remove(0);
                }
            }
            Heard::Error(why) => self.failed = Some(why),
            Heard::Done { .. } => {
                if let Some(doing) = self.doing.take() {
                    self.finished(doing, out);
                }
            }
            _ => {}
        }
    }

    fn finished(&mut self, doing: Doing, out: &mut Vec<Cmd>) {
        match doing {
            Doing::Planning => match plan::plan(&self.said) {
                Some(plan) => {
                    self.plan = Some(plan);
                    self.at = 0;
                    self.turns.clear();
                    self.failed = None;
                }
                None if self.failed.is_some() => {}
                None => self.failed = Some("The teacher answered without a lesson plan.".into()),
            },
            Doing::Marking(ix) => {
                let said = std::mem::take(&mut self.said);
                let failed = self.failed.take();
                let Some(turn) = self.turns.get_mut(ix) else { return };
                turn.done = true;
                let at = turn.at;
                match plan::marked(&said) {
                    Some(marked) => {
                        turn.verdict = Some(marked.verdict);
                        turn.reply = marked.feedback;
                        if marked.verdict != Verdict::Right && !marked.question.trim().is_empty() {
                            self.turns.push(Turn::question(at, &marked.question, &marked.answer));
                        }
                    }
                    None if !said.trim().is_empty() => turn.reply = said,
                    None => turn.reply = failed.unwrap_or_else(|| "The teacher said nothing. Answer again.".into()),
                }
            }
            Doing::Answering(ix) => {
                let failed = self.failed.take();
                if let Some(turn) = self.turns.get_mut(ix) {
                    turn.done = true;
                    if turn.reply.trim().is_empty() {
                        turn.reply = failed.unwrap_or_else(|| "The teacher said nothing.".into());
                    }
                }
            }
            Doing::Mixing => match plan::posed(&self.said) {
                Some(posed) => {
                    let end = self.end();
                    self.turns.push(Turn::question(end, &posed.question, &posed.answer));
                    self.failed = None;
                }
                None if self.failed.is_some() => {}
                None => self.failed = Some("The teacher didn't ask a question.".into()),
            },
        }
        out.extend([Cmd::Save, Cmd::Scroll(Scroll::End)]);
    }

    fn entered(&mut self, text: &str, when: When, out: &mut Vec<Cmd>) {
        let text = text.trim();
        if text.is_empty() {
            if when == When::Next {
                self.move_by(1, out);
            }
            return;
        }
        if self.plan.is_none() {
            return;
        }
        let (asks, text) = match text.strip_prefix('?') {
            Some(rest) if !rest.trim().is_empty() => (true, rest.trim()),
            _ => (when == When::Now, text),
        };
        let answers = !asks && self.open_question(self.at).is_some() && !self.marking(self.at);
        let kind = if answers { Kind::Answer } else { Kind::Ask };
        self.turns.push(Turn::new(self.at, kind, text));
        self.waiting.push_back(self.turns.len() - 1);
        out.extend([Cmd::SetField { id: SAY.into(), text: String::new() }, Cmd::Save, Cmd::Scroll(Scroll::End)]);
    }

    fn key(&mut self, key: Key, in_field: bool, out: &mut Vec<Cmd>) {
        if self.plan.is_none() {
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
        if self.plan.is_none() || to > self.furthest() || to == self.at {
            return;
        }
        self.at = to;
        self.pose_here();
        out.extend([Cmd::Scroll(Scroll::Top), Cmd::Save]);
    }

    fn pose_here(&mut self) {
        let Some(idea) = self.idea(self.at) else { return };
        if idea.question.trim().is_empty() || self.here(self.at).any(|(_, turn)| turn.kind == Kind::Question) {
            return;
        }
        let turn = Turn::question(self.at, &idea.question, &idea.answer);
        self.turns.push(turn);
    }

    fn pressed(&mut self, what: &str, out: &mut Vec<Cmd>) {
        if let Some(to) = what.strip_prefix("go:").and_then(|to| to.parse().ok()) {
            return self.go_to(to, out);
        }
        match what {
            "next" => self.move_by(1, out),
            "back" => self.move_by(-1, out),
            "overview" => self.go_to(0, out),
            "end" => self.go_to(self.end(), out),
            "show" => {
                if let Some(ix) = self.open_question(self.at).filter(|_| !self.marking(self.at)) {
                    let expected = self.turns[ix].expected.clone();
                    self.turns.push(Turn::new(self.at, Kind::Shown, &expected));
                    out.extend([Cmd::Save, Cmd::Scroll(Scroll::End)]);
                }
            }
            "mix" if self.at == self.end() && self.open_question(self.at).is_none() && self.doing != Some(Doing::Mixing) => {
                self.wants_mix = true;
            }
            "again" if self.able && !self.what.trim().is_empty() && self.doing.is_none() => {
                self.restart();
                out.push(Cmd::Save);
            }
            "stop" if self.doing.is_some() => out.push(Cmd::Agent(GUIDE, Command::Cancel)),
            _ => {}
        }
    }

    fn asking(&self) -> Node {
        let page = div()
            .width(560)
            .gap(10)
            .pad(0, 40)
            .child(text("Learn code").bold().size(size::TITLE))
            .child(text("Ask a chat to teach you some code (\"teach me how ~/proj/src/parser.rs works\"): it opens a lesson here.").color(Color::Muted));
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
                page = page.child(div().row().gap(6).color(Color::Accent).child(text("The teacher is reading the code")).child(Node::Clock { since: self.since }));
                for summary in &self.trail {
                    page = page.child(div().mono().size(size::SMALL).color(Color::Dim).child(text(short(summary, 90))));
                }
            }
            (None, Some(failed)) => page = page.child(text(failed.clone()).color(Color::Danger)).child(button("Try again", "again")),
            (None, None) if !self.able => page = page.child(text("The lesson needs your models, tau's tools and your files.").color(Color::Danger)),
            (None, None) => page = page.child(text("Waiting for the teacher…").color(Color::Muted)),
        }
        page.into()
    }

    fn learning(&self, plan: &Plan) -> Node {
        let main = div().grow().child(Node::Blocks { empty: None }).child(self.footer());
        div().grow().row().child(self.outline(plan)).child(main).into()
    }

    fn mark(&self, at: usize) -> (&'static str, Color) {
        match self.standing(at) {
            Standing::FirstTry => ("✓", Color::Success),
            Standing::Retried => ("✓", Color::Warning),
            Standing::Shown => ("○", Color::Warning),
            Standing::Open => ("", Color::Dim),
        }
    }

    fn outline(&self, plan: &Plan) -> Node {
        let furthest = self.furthest();
        let mut column = div().width(OUTLINE).fill(Color::Surface).pad(10, 14).gap(2).size(size::SMALL);
        column = column.child(div().pad(8, 0).child(text(short(&plan.title, 60)).bold())).child(div().pad(8, 6).child(text(short(&self.what, 80)).size(size::SMALL).color(Color::Dim)));
        let entry = |at: usize, number: String, title: String, mark: (&'static str, Color)| {
            let here = at == self.at;
            let open = at <= furthest;
            let shade = match () {
                _ if here => Color::Foreground,
                _ if open => Color::Muted,
                _ => Color::Dim,
            };
            let mut row = div()
                .row()
                .gap(8)
                .pad(8, 4)
                .round(4)
                .fill(here.then_some(Color::User))
                .child(text(number).width(18).color(if here { Color::Accent } else { Color::Dim }))
                .child(text(title).grow().color(shade))
                .child(text(mark.0).color(mark.1));
            if open {
                row = row.hover(Color::Background).press(format!("go:{at}"));
            }
            row
        };
        column = column.child(entry(0, "·".into(), "Overview".into(), ("", Color::Dim)));
        for (name, range) in plan::parts(&plan.ideas) {
            let inside = range.contains(&self.at.wrapping_sub(1));
            if !name.is_empty() {
                let understood = range.clone().filter(|ix| self.standing(ix + 1) != Standing::Open).count();
                let mut head = div()
                    .row()
                    .gap(8)
                    .pad(8, 4)
                    .round(4)
                    .child(text(name).bold().grow().color(if inside { Color::Foreground } else { Color::Muted }))
                    .child(text(format!("{understood}/{}", range.len())).color(Color::Dim));
                if range.start < furthest {
                    head = head.hover(Color::Background).press(format!("go:{}", range.start + 1));
                }
                column = column.child(head);
                if !inside {
                    continue;
                }
            }
            for ix in range {
                column = column.child(entry(ix + 1, (ix + 1).to_string(), plan.ideas[ix].title.clone(), self.mark(ix + 1)));
            }
        }
        column.child(entry(self.end(), "✓".into(), "Mixed questions".into(), ("", Color::Dim))).into()
    }

    fn footer(&self) -> Node {
        let open = self.open_question(self.at).is_some();
        let marking = self.marking(self.at);
        let placeholder = match () {
            _ if self.at == 0 => "↵ starts · ⌘↵ asks the teacher",
            _ if marking => "The teacher is marking · ⌘↵ asks something meanwhile",
            _ if open => "Your answer · ↵ hands it in · ⌘↵ or a leading ? asks the teacher instead",
            _ if self.at == self.end() => "Ask the teacher anything · ↵ asks",
            _ => "↵ alone goes on · ask the teacher anything",
        };
        let mut hints = div().row().gap(14).size(size::SMALL).color(Color::Dim);
        match self.doing {
            Some(Doing::Marking(_)) => hints = hints.child(div().row().gap(4).color(Color::Accent).child(text("The teacher is marking")).child(Node::Clock { since: self.since })),
            Some(Doing::Answering(_)) => hints = hints.child(div().row().gap(4).color(Color::Accent).child(text("The teacher is answering")).child(Node::Clock { since: self.since })),
            Some(Doing::Mixing) => hints = hints.child(div().row().gap(4).color(Color::Accent).child(text("The teacher is thinking of a question")).child(Node::Clock { since: self.since })),
            _ => {
                hints = hints.child(text(match self.at {
                    0 => "The overview".to_string(),
                    at if at == self.end() => "Mixed questions".to_string(),
                    at => format!("Idea {at} of {}", self.count()),
                }))
            }
        }
        let next = if open && self.at > 0 { "answer to go on" } else { "⇥ next" };
        hints = hints.child(div().grow()).child(text(format!("{next} · ⇧⇥ back · ⌃J ⌃K scroll")));
        div()
            .fill(Color::Surface)
            .pad(16, 10)
            .gap(6)
            .rule(if self.doing.is_some() { Color::Accent } else { Color::Border })
            .child(hints)
            .child(Node::Field { id: SAY.into(), placeholder: placeholder.into() })
            .into()
    }

    fn blocks(&self, plan: &Plan) -> Vec<Shown> {
        let base = self.at as u64 * 10_000;
        let mut blocks = vec![];
        match self.idea(self.at) {
            Some(idea) => {
                blocks.push(block(base, self.head(idea), false));
                if !idea.teach.trim().is_empty() {
                    blocks.push(block(base + 1, Node::Typst { source: idea.teach.clone(), whole: false }, false));
                }
                blocks.push(block(base + 2, self.code(idea), false));
                if !idea.example.trim().is_empty() {
                    let example = div()
                        .border(Color::Border)
                        .round(6)
                        .pad(12, 8)
                        .gap(4)
                        .child(text("For example").bold().size(size::SMALL).color(Color::Muted))
                        .child(Node::Typst { source: idea.example.clone(), whole: false });
                    blocks.push(block(base + 3, example.into(), false));
                }
            }
            None if self.at == 0 => {
                let parts = plan::parts(&plan.ideas).len();
                let head = div()
                    .gap(4)
                    .pad(0, 6)
                    .child(text(plan.title.clone()).bold().size(size::TITLE))
                    .child(text(format!("{} · {} in {}", self.what.trim(), plural(plan.ideas.len(), "idea"), plural(parts, "part"))).color(Color::Muted));
                blocks.push(block(base, head.into(), false));
                blocks.push(block(base + 1, Node::Typst { source: plan.overview.clone(), whole: false }, false));
                let how = "Each idea comes with a question. Answer it in your own words: the teacher marks it, and explains again until you've got it. You can ask the teacher anything on the way.";
                blocks.push(block(base + 2, text(how).color(Color::Muted).into(), false));
                blocks.push(block(base + 3, div().row().gap(8).child(button("Start  ↵", "next")).into(), false));
            }
            None => blocks.extend(self.summary(base)),
        }
        for (ix, turn) in self.here(self.at) {
            let busy = matches!(self.doing, Some(Doing::Marking(at)) | Some(Doing::Answering(at)) if at == ix);
            blocks.push(block(base + 100 + ix as u64, self.turn(ix, turn), busy));
        }
        if self.at > 0 && self.at < self.end() && self.standing(self.at) != Standing::Open {
            blocks.push(block(base + 9_000, div().row().gap(8).child(button("Next idea  ↵", "next")).into(), false));
        }
        blocks
    }

    fn head(&self, idea: &Idea) -> Node {
        let line = div()
            .row()
            .gap(10)
            .child(text(format!("{} / {}", self.at, self.count())).color(Color::Dim).size(size::BODY))
            .child(text(idea.title.clone()).bold().size(size::HEADING).grow());
        let mut head = div().gap(4).pad(0, 6).child(line);
        let under: Vec<String> = [idea.part.trim().to_string(), idea.place()].into_iter().filter(|part| !part.is_empty()).collect();
        if !under.is_empty() {
            head = head.child(div().mono().size(size::SMALL).color(Color::Muted).child(text(under.join(" · "))));
        }
        head.into()
    }

    fn code(&self, idea: &Idea) -> Node {
        if idea.file.trim().is_empty() {
            return div().into();
        }
        let frame = div().border(Color::Border).round(6).pad(12, 10);
        let path = self.path(&idea.file);
        let shown: Node = match self.files.get(&path) {
            None => text("Reading the file…").color(Color::Dim).into(),
            Some(Err(why)) => text(format!("Couldn't read {}: {why}", idea.file)).color(Color::Danger).into(),
            Some(Ok(file)) => {
                let (first, lines, cut) = plan::excerpt(file, idea.from, idea.to);
                let typeset = Node::Typst { source: code::numbered(&lines, first, &idea.focus, idea.lang(), Some(&path)), whole: true };
                if cut {
                    return frame.gap(6).child(typeset).child(text("⋯ cut here: ask the teacher for the rest").size(size::SMALL).color(Color::Dim)).into();
                }
                typeset
            }
        };
        frame.child(shown).into()
    }

    fn turn(&self, ix: usize, turn: &Turn) -> Node {
        let waiting = |what: &str| -> Node {
            let busy = matches!(self.doing, Some(Doing::Marking(at)) | Some(Doing::Answering(at)) if at == ix);
            if busy {
                div().row().gap(6).size(size::SMALL).color(Color::Muted).child(text(format!("The teacher is {what}"))).child(Node::Clock { since: self.since }).into()
            } else {
                text("Waiting for the teacher").size(size::SMALL).color(Color::Dim).into()
            }
        };
        match turn.kind {
            Kind::Question => {
                let mut card = div()
                    .gap(6)
                    .pad(12, 10)
                    .round(6)
                    .border(Color::Accent)
                    .child(text("Question").bold().size(size::SMALL).color(Color::Accent))
                    .child(Node::Typst { source: turn.text.clone(), whole: false });
                if self.open_question(turn.at) == Some(ix) && !self.marking(turn.at) {
                    card = card.child(div().row().gap(8).child(div().grow()).child(button("Show the answer", "show").size(size::SMALL).color(Color::Muted)));
                }
                card.into()
            }
            Kind::Answer => {
                let (label, color) = match turn.verdict {
                    Some(Verdict::Right) => ("Right", Color::Success),
                    Some(Verdict::Partly) => ("Partly", Color::Warning),
                    Some(Verdict::Wrong) => ("Not yet", Color::Danger),
                    None => ("", Color::Dim),
                };
                let said = div().row().gap(10).child(text("✎").color(Color::Accent)).child(text(turn.text.clone()).grow()).child(text(label).bold().color(color));
                let mut thread = div().gap(6).pad(12, 10).round(6).fill(Color::User).child(said);
                thread = match (turn.done, turn.reply.trim().is_empty()) {
                    (false, _) => thread.child(waiting("marking")),
                    (true, true) => thread,
                    (true, false) => thread.child(Node::Typst { source: turn.reply.clone(), whole: false }),
                };
                thread.into()
            }
            Kind::Ask => {
                let asked = div().row().gap(10).child(text("?").bold().color(Color::Accent)).child(text(turn.text.clone()).bold().grow());
                let thread = div().gap(6).pad(12, 10).round(6).fill(Color::Surface).child(asked);
                match turn.reply.trim().is_empty() {
                    true => thread.child(waiting("answering")).into(),
                    false => thread.child(Node::Typst { source: turn.reply.clone(), whole: false }).into(),
                }
            }
            Kind::Shown => div()
                .gap(6)
                .pad(12, 10)
                .round(6)
                .border(Color::Warning)
                .child(text("The answer").bold().size(size::SMALL).color(Color::Warning))
                .child(Node::Typst { source: turn.text.clone(), whole: false })
                .into(),
        }
    }

    fn summary(&self, base: u64) -> Vec<Shown> {
        let all = self.count();
        let tally = |wanted: Standing| (1..=all).filter(|&at| self.standing(at) == wanted).count();
        let line = format!(
            "{} of {} understood at once · {} after another try · {} with the answer shown",
            tally(Standing::FirstTry),
            plural(all, "idea"),
            tally(Standing::Retried),
            tally(Standing::Shown)
        );
        let head = div().gap(4).pad(0, 6).child(text("Mixed questions").bold().size(size::TITLE)).child(text(line).color(Color::Muted));
        let mut blocks = vec![block(base, head.into(), false)];
        let shaky: Vec<usize> = (1..=all).filter(|&at| matches!(self.standing(at), Standing::Retried | Standing::Shown)).collect();
        if !shaky.is_empty() {
            let mut list = div().gap(2).pad(0, 4).child(text("Worth another look").bold().size(size::SMALL).color(Color::Muted));
            for at in shaky {
                let (mark, color) = self.mark(at);
                let title = self.idea(at).map(|idea| idea.title.clone()).unwrap_or_default();
                list = list.child(
                    div().row().gap(8).pad(8, 4).round(4).hover(Color::Surface).press(format!("go:{at}")).child(text(mark).color(color)).child(text(format!("{at}. {title}")).grow()),
                );
            }
            blocks.push(block(base + 1, list.into(), false));
        }
        let mut buttons = div().row().gap(8).pad(0, 8);
        if self.open_question(self.at).is_none() && self.doing != Some(Doing::Mixing) {
            buttons = buttons.child(button("A question mixing ideas", "mix"));
        }
        blocks.push(block(base + 2, buttons.child(button("Learn it again", "again")).into(), false));
        blocks
    }

    fn presence(&self) -> Presence {
        let action = |id: &str, name: &str| Action { id: id.into(), name: name.into(), about: String::new() };
        let mut actions = vec![];
        if self.plan.is_some() {
            actions.extend([action("next", "Next idea"), action("back", "Previous idea"), action("overview", "The overview"), action("show", "Show the answer")]);
            if self.furthest() == self.end() {
                actions.extend([action("end", "Mixed questions"), action("mix", "A question mixing ideas")]);
            }
        }
        if self.doing.is_some() {
            actions.push(action("stop", "Stop the teacher"));
        } else if !self.what.trim().is_empty() {
            actions.push(action("again", "Learn it again"));
        }
        let understood = (1..=self.count()).filter(|&at| self.standing(at) != Standing::Open).count();
        let status = match (self.doing, &self.plan) {
            (Some(Doing::Planning), _) => Some(text("the teacher is reading").color(Color::Accent)),
            (Some(Doing::Marking(_)), _) => Some(text("the teacher is marking").color(Color::Accent)),
            (Some(_), _) => Some(text("the teacher is answering").color(Color::Accent)),
            (None, Some(_)) => Some(text(format!("{understood} of {} understood", plural(self.count(), "idea"))).color(Color::Muted)),
            (None, None) => None,
        };
        let notice = self.failed.as_ref().map(|failed| short(failed, 80));
        Presence { actions, status: status.map(Into::into), notice }
    }
}

tau_sdk::app!(Learn);

#[cfg(test)]
mod tests;
