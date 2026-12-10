//! Chat: a conversation with an agent, all of it: what it shows, what the keys do, and
//! what's saved.
//!
//! While the model works, what's typed waits, in a queue:
//! - Enter steers: the message is handed over at the model's next step (with the result
//!   of the tool it called); what's not been when the turn ends is the next turn.
//! - ⌥Enter follows up: the message waits for the turn to end, and is a turn of its
//!   own; follow-ups go one after another, in order.
//! - ⌘Enter (or "send now" on a waiting message) interrupts the turn to send at once;
//!   "×" takes a message out of the queue.
//! - Esc stops the turn, and gives back everything waiting, into the prompt.
//!
//! A background job finishing is told to the model as a steer is; if it's idle, that
//! starts a turn.
//!
//! Its agent is its own: a model, set up as tau, with tau's tools, once the chat may use the
//! models and tau's tools.

mod commands;
mod items;
mod source;

use std::cell::RefCell;
use std::collections::VecDeque;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tau_protocol::size;
use tau_protocol::{
    Agent, Cmd, Command, Color, Div, Entry, Flags, Grant, Heard, Key, MAIN, Manifest, Message, Model, Msg, Node, Presence, Scroll, Setup, Shown,
    View, When, div, text,
};
use tau_sdk::App;

use items::{Item, Tool};

const IDLE_PLACEHOLDER: &str = "Ask tau… (Enter to send, ⌘⇧P for commands)";
const WORKING_PLACEHOLDER: &str = "Steer tau… (Enter: at its next step · ⌥Enter: after this turn · ⌘Enter: now · Esc: stop)";

/// The prompt's field.
const PROMPT: &str = "prompt";

pub const TYPST: &str = include_str!("typst.md");

pub fn instructions() -> String {
    format!(
        "You are tau, a coding agent working on the user's machine, through tools: read, write, edit, and bash.\n\
         - Look before you change: read files, use bash for ls, rg, find, git.\n\
         - Use edit for targeted changes, write for new files or full rewrites.\n\
         - Be concise; show file paths clearly.\n\
         - Keep the session described with `describe`, a few words on what it's about: once that's clear, \
         and again when it changes. Don't mention doing so.\n\n\
         {TYPST}\n"
    )
}

/// What happens to what's still queued when the turn ends.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AfterTurn {
    /// It's sent: the turn ended, or was interrupted to send now.
    Send,
    /// It goes back in the prompt: the user stopped the turn.
    GiveBack,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Chat {
    #[serde(serialize_with = "items::save_all", deserialize_with = "items::load_all", default)]
    items: Vec<Item>,
    #[serde(default)]
    usage: Option<(u64, u64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip)]
    titled: bool,
    #[serde(skip)]
    working: bool,
    /// Whether each item's changed since it was last shown; those past its end are new.
    #[serde(skip)]
    stale: RefCell<Vec<bool>>,
    #[serde(skip)]
    stopping: Option<AfterTurn>,
    #[serde(skip)]
    queued: Vec<String>,
    #[serde(skip)]
    followups: VecDeque<String>,
    #[serde(skip)]
    model: String,
    #[serde(skip)]
    models: Vec<Model>,
    #[serde(skip)]
    now: u64,
    #[serde(skip)]
    turn_started: u64,
    #[serde(skip)]
    jobs: usize,
    #[serde(skip)]
    typed: String,
    #[serde(skip)]
    granted: Vec<Grant>,
    /// What its opener told it, for the model with the first thing the user says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    context: Option<String>,
    /// The model its opener wants it on (a family, "opus"), till the models are known.
    #[serde(skip)]
    wanted: Option<String>,
}

impl App for Chat {
    fn manifest() -> Manifest {
        let new = Entry { id: "new".into(), name: "New chat".into(), about: "a new session".into(), ..Entry::default() };
        Manifest { commands: vec![new], ..tau_sdk::manifest("chat") }
    }

    fn init(flags: Flags) -> (Chat, Vec<Cmd>) {
        let mut chat: Chat = flags.saved.and_then(|saved| serde_json::from_str(&saved).ok()).unwrap_or_default();
        chat.titled = chat.title.is_some() || !chat.items.is_empty();
        chat.granted = flags.grants;
        chat.props(&flags.props);
        (chat, vec![])
    }

    fn update(&mut self, msg: Msg, now: u64) -> Vec<Cmd> {
        self.now = now;
        let mut out = vec![];
        self.handle(msg, &mut out);
        out
    }

    fn view(&self) -> View {
        let has = |grant: &Grant| self.granted.contains(grant);
        let agents = (has(&Grant::Models) && has(&Grant::Tools)).then(|| Agent { id: MAIN, setup: Setup { instructions: instructions(), ..Setup::default() } });
        View {
            title: self.title.clone().unwrap_or_default(),
            listed: true,
            ui: Some(self.layout()),
            blocks: self.blocks(),
            presence: Some(Presence { actions: commands::actions(&self.models, &self.model), status: Some(self.status()), ..Presence::default() }),
            agents: agents.into_iter().collect(),
            ..View::default()
        }
    }

    fn save(&self) -> Option<String> {
        let kept = self.items.iter().any(|item| matches!(item, Item::User(_) | Item::Reply(_)));
        kept.then(|| serde_json::to_string(self).ok()).flatten()
    }
}

impl Chat {
    fn handle(&mut self, msg: Msg, out: &mut Vec<Cmd>) {
        match msg {
            Msg::Entered { text, when, .. } => self.entered(text, when, out),
            Msg::Typed { text, .. } => self.typed = text,
            Msg::Key { key, .. } => self.key(key, out),
            Msg::Pressed(what) => self.pressed(&what, out),
            Msg::Plugins(report) => self.say(report, out),
            Msg::Agent(MAIN, heard) => self.heard(heard, out),
            Msg::Owner(Message::Text(said)) => self.say(said, out),
            Msg::Owner(Message::Do(what)) => {
                if let Some((name, arg)) = commands::parse(&what) {
                    self.run_command(name, arg, out);
                }
            }
            Msg::Props(props) => self.props(&props),
            Msg::Grants(grants) => self.granted = grants,
            Msg::Failed(why) => self.push(Item::Error(why)),
            Msg::Closing => {
                self.followups.clear();
                self.interrupt(AfterTurn::GiveBack, out);
            }
            _ => {}
        }
    }

    /// What its opener gives it: a title, and what the model's to know (a tutor's chat, say).
    fn props(&mut self, props: &Value) {
        if let Some(title) = props["title"].as_str() {
            self.titled = true;
            self.title = Some(title.chars().take(60).collect());
        }
        if let Some(context) = props["context"].as_str().filter(|context| !context.trim().is_empty()) {
            self.context = Some(context.to_string());
        }
        if let Some(model) = props["model"].as_str().filter(|model| !model.trim().is_empty()) {
            self.wanted = Some(model.to_lowercase());
        }
    }

    fn agent(&mut self, command: Command, out: &mut Vec<Cmd>) {
        out.push(Cmd::Agent(MAIN, command));
    }

    fn heard(&mut self, heard: Heard, out: &mut Vec<Cmd>) {
        match heard {
            Heard::Created { model } => self.model = model,
            Heard::Models { models, current } => {
                if let Some(wanted) = self.wanted.take()
                    && let Some(model) = of_family(&models, &current, &wanted)
                {
                    self.agent(Command::SetModel(model), out);
                }
                (self.models, self.model) = (models, current);
            }
            Heard::Withdrawn(text) => self.queued.retain(|q| *q != text),
            Heard::ModelSet(Ok(model)) if self.items.is_empty() => self.model = model,
            Heard::ModelSet(Ok(model)) => {
                self.say(format!("Going on with {model}."), out);
                self.model = model;
            }
            Heard::ModelSet(Err(why)) => self.say(format!("Couldn't switch: {why}."), out),
            Heard::Jobs(jobs) => self.say(jobs, out),
            Heard::Running(jobs) => self.jobs = jobs,
            Heard::JobFinished { id, ended, command } => {
                let command = command.lines().next().unwrap_or_default();
                self.push(Item::Note(format!("Background job {id} finished ({ended}): {command}")));
                // Idle, the model hears of it now; working, at its next step.
                if !self.working {
                    self.start_turn(String::new(), out);
                }
            }
            Heard::Asks { call, name, .. } => self.agent(Command::Refuse { call, why: format!("nothing here answers `{name}`") }, out),
            Heard::Text(text) => self.reply(text),
            Heard::Steered(said) => {
                for text in said {
                    if let Some(ix) = self.queued.iter().position(|q| *q == text) {
                        self.queued.remove(ix);
                    }
                    self.user(text);
                }
            }
            Heard::ToolCall { id, name, summary } => self.push(Item::Tool(Tool { id, name, summary, output: None, diff: None, open: false, started: self.now, took: None })),
            Heard::ToolResult { id, output, error } => {
                let now = self.now;
                self.change_tool(&id, |tool| (tool.output, tool.took) = (Some((output, error)), Some(now.saturating_sub(tool.started))));
            }
            Heard::Diff { id, diff } => self.change_tool(&id, |tool| tool.diff = Some(diff)),
            Heard::Described(description) => {
                self.titled = true;
                self.title = Some(description);
                // The call isn't shown: what's said after it is still a paragraph of its own.
                if matches!(self.items.last(), Some(Item::Reply(_))) {
                    self.reply("\n\n".into());
                }
            }
            Heard::Usage { context, written } => self.usage = Some((context, written)),
            Heard::Error(message) => self.push(Item::Error(message)),
            Heard::Done { left } => self.turn_ended(left, out),
            Heard::Start { .. } => {}
        }
    }

    /// Every item a block, its node built only if it's changed since it was last shown.
    fn blocks(&self) -> Vec<Shown> {
        let mut stale = self.stale.borrow_mut();
        let blocks = (0..self.items.len()).map(|ix| self.block(ix, stale.get(ix).is_none_or(|&stale| stale))).collect();
        *stale = vec![false; self.items.len()];
        blocks
    }

    fn block(&self, ix: usize, build: bool) -> Shown {
        let item = &self.items[ix];
        let growing = match item {
            Item::Reply(_) => self.working && ix + 1 == self.items.len(),
            Item::Tool(tool) => tool.output.is_none(),
            _ => false,
        };
        Shown { id: ix as u64, growing, node: build.then(|| item.node(ix)) }
    }

    /// Item `ix`, to be built again when it's next shown.
    fn touch(&mut self, ix: usize) {
        if let Some(stale) = self.stale.get_mut().get_mut(ix) {
            *stale = true;
        }
    }

    fn push(&mut self, item: Item) {
        self.items.push(item);
    }

    fn say(&mut self, note: String, out: &mut Vec<Cmd>) {
        self.push(Item::Note(note));
        out.push(Cmd::Scroll(Scroll::End));
    }

    fn set_field(&mut self, text: String, out: &mut Vec<Cmd>) {
        self.typed = text.clone();
        out.push(Cmd::SetField { id: PROMPT.into(), text });
    }

    fn key(&mut self, key: Key, out: &mut Vec<Cmd>) {
        let scroll = match key {
            Key::Escape => return self.interrupt(AfterTurn::GiveBack, out),
            Key::Up => Scroll::Up,
            Key::Down => Scroll::Down,
            Key::FastUp => Scroll::PageUp,
            Key::FastDown => Scroll::PageDown,
            _ => return,
        };
        out.push(Cmd::Scroll(scroll));
    }

    fn entered(&mut self, text: String, when: When, out: &mut Vec<Cmd>) {
        self.set_field(String::new(), out);
        self.submit(text.trim().to_string(), when, out);
    }

    fn user(&mut self, text: String) {
        if !self.titled {
            self.titled = true;
            self.title = Some(text.lines().next().unwrap_or_default().chars().take(60).collect());
        }
        self.push(Item::User(text));
    }

    fn reply(&mut self, more: String) {
        match self.items.last_mut() {
            Some(Item::Reply(text)) => {
                text.push_str(&more);
                self.touch(self.items.len() - 1);
            }
            _ => self.push(Item::Reply(more)),
        }
    }

    fn change_tool(&mut self, id: &str, change: impl FnOnce(&mut Tool)) {
        let found = self.items.iter().rposition(|item| matches!(item, Item::Tool(tool) if tool.id == id));
        if let Some(ix) = found
            && let Item::Tool(tool) = &mut self.items[ix]
        {
            change(tool);
            self.touch(ix);
        }
    }

    fn pressed(&mut self, what: &str, out: &mut Vec<Cmd>) {
        let (what, ix) = what.split_once(':').unwrap_or((what, ""));
        match (what, ix.parse::<usize>().ok()) {
            ("toggle", Some(ix)) => {
                if let Some(Item::Tool(tool)) = self.items.get_mut(ix) {
                    tool.open = !tool.open;
                    self.touch(ix);
                }
            }
            ("send", None) => self.interrupt(AfterTurn::Send, out),
            // It goes first, and the turn's interrupted for it.
            ("send", Some(ix)) => {
                if let Some(text) = self.followups.remove(ix) {
                    self.interrupt(AfterTurn::Send, out);
                    self.steer(text, out);
                }
            }
            ("unsteer", Some(ix)) => {
                if let Some(text) = self.queued.get(ix).cloned() {
                    self.agent(Command::Withdraw(text), out);
                }
            }
            ("drop", Some(ix)) => drop(self.followups.remove(ix)),
            _ => {}
        }
    }

    /// The conversation; under it what's waiting, and the prompt.
    fn layout(&self) -> Node {
        // The mathematical tau, as on the icon.
        let empty = text("\u{1D70F}").color(Color::Dim).size(44).into();
        let placeholder = match (self.working, &self.context) {
            (true, _) => WORKING_PLACEHOLDER,
            (false, Some(_)) => "Ask about it: it's been told what you're looking at",
            (false, None) => IDLE_PLACEHOLDER,
        };
        let footer = div()
            .fill(Color::Surface)
            .pad(16, 12)
            .gap(8)
            .rule(if self.working { Color::Accent } else { Color::Border })
            .children(self.waiting())
            .child(Node::Field { id: PROMPT.into(), placeholder: placeholder.into() });
        div().grow().child(Node::Blocks { empty: Some(Box::new(empty)) }).child(footer).into()
    }

    /// What's waiting: steers (at the model's next step), then follow-ups (each a turn, in order).
    fn waiting(&self) -> Vec<Div> {
        let row = |label: String, said: &str, send: String, withdraw: String| {
            let button = |label: &str, press| div().child(text(label)).press(press).pad(8, 0).round(3).color(Color::Accent).hover(Color::User);
            div()
                .row()
                .gap(12)
                .center()
                .size(size::SMALL)
                .child(text(label).color(Color::Dim).width(76))
                .child(text(said).color(Color::Muted).grow())
                .child(button("send now", send))
                .child(button("×", withdraw))
        };
        let steers = self.queued.iter().enumerate().map(|(ix, text)| row("next step".into(), text, "send".into(), format!("unsteer:{ix}")));
        let followups = self.followups.iter().enumerate().map(|(ix, text)| row(format!("queued {}", ix + 1), text, format!("send:{ix}"), format!("drop:{ix}")));
        steers.chain(followups).collect()
    }

    fn status(&self) -> Node {
        let jobs = (self.jobs > 0).then(|| text(format!("{} job{} running", self.jobs, if self.jobs == 1 { "" } else { "s" })).color(Color::Accent).into());
        let status: Option<Node> = match (self.working, self.usage) {
            (true, _) if self.stopping.is_some() => Some(text("stopping…").into()),
            (true, _) => Some(div().row().child(text("working… ")).child(Node::Clock { since: self.turn_started }).into()),
            (false, Some((context, written))) => Some(text(format!("context {} · written {}", tokens(context), tokens(written))).into()),
            (false, None) => None,
        };
        div().row().gap(12).size(size::SMALL).color(Color::Dim).children([jobs, status, Some(text(self.model.clone()).into())].into_iter().flatten()).into()
    }

    fn submit(&mut self, text: String, when: When, out: &mut Vec<Cmd>) {
        if self.working {
            if when == When::Later {
                if !text.is_empty() {
                    self.followups.push_back(text);
                }
                return;
            }
            // Stopped before the message is there, so the turn being stopped can't take it.
            if when == When::Now && !(text.is_empty() && self.queued.is_empty()) {
                self.interrupt(AfterTurn::Send, out);
            }
            if !text.is_empty() {
                self.steer(text, out);
            }
            return;
        }
        if text.is_empty() {
            return;
        }
        self.start_turn(text, out);
    }

    fn steer(&mut self, text: String, out: &mut Vec<Cmd>) {
        self.agent(Command::Steer(text.clone()), out);
        self.queued.push(text);
    }

    fn interrupt(&mut self, after: AfterTurn, out: &mut Vec<Cmd>) {
        if self.working {
            self.stopping = Some(after);
            self.agent(Command::Cancel, out);
        }
    }

    fn run_command(&mut self, name: &str, arg: String, out: &mut Vec<Cmd>) {
        match name {
            "clear" => {
                self.agent(Command::Clear, out);
                out.push(Cmd::Save);
                self.items.clear();
                self.stale.get_mut().clear();
                (self.usage, self.titled) = (None, false);
                self.say("Started over.".into(), out);
            }
            "copy" => match self.items.iter().rev().find_map(|item| if let Item::Reply(text) = item { Some(text.clone()) } else { None }) {
                Some(text) => {
                    out.push(Cmd::Copy(text));
                    self.say("Copied the last reply's source.".into(), out);
                }
                None => self.say("There's no reply to copy yet.".into(), out),
            },
            "jobs" => self.agent(Command::Jobs, out),
            "plugins" => out.push(Cmd::ListPlugins),
            "model" => self.agent(Command::SetModel(arg), out),
            _ => {}
        }
    }

    /// A turn with `prompt` (empty: only what's in the inbox, a job's end, say).
    fn start_turn(&mut self, prompt: String, out: &mut Vec<Cmd>) {
        (self.working, self.stopping, self.turn_started) = (true, None, self.now);
        // What the user sends is shown; what comes of it, they scroll to.
        if !prompt.is_empty() {
            self.user(prompt.clone());
            out.push(Cmd::Scroll(Scroll::End));
        }
        let prompt = match self.context.take() {
            Some(context) if !prompt.is_empty() => format!("<context>\n{context}\n</context>\n\n{prompt}"),
            context => {
                self.context = context;
                prompt
            }
        };
        self.agent(Command::Run(prompt), out);
    }

    fn turn_ended(&mut self, left: Vec<String>, out: &mut Vec<Cmd>) {
        let stopped = self.stopping.take();
        self.working = false;
        self.queued.clear();
        if stopped == Some(AfterTurn::GiveBack) {
            self.push(Item::Note("Stopped.".into()));
            // Everything waiting goes back in the prompt, steers and follow-ups alike.
            let waiting: Vec<String> = left.into_iter().chain(self.followups.drain(..)).collect();
            if !waiting.is_empty() {
                let back = waiting.into_iter().chain((!self.typed.is_empty()).then(|| self.typed.clone())).collect::<Vec<_>>().join(" ");
                self.set_field(back, out);
            }
            out.push(Cmd::Save);
            return;
        }
        if stopped.is_some() {
            self.push(Item::Note("Interrupted.".into()));
        }
        // Before the next turn takes the agent.
        out.push(Cmd::Save);
        // What steered and wasn't handed over goes first; then the next follow-up.
        let next = if left.is_empty() { self.followups.pop_front() } else { Some(left.join("\n\n")) };
        if let Some(prompt) = next {
            self.start_turn(prompt, out);
        }
    }
}

tau_sdk::app!(Chat);

/// A count of tokens, short: 850, 12.3k, 1.2M.
fn tokens(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..100_000 => format!("{:.1}k", n as f64 / 1000.),
        100_000..1_000_000 => format!("{}k", n / 1000),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

/// A model of `family` ("opus"), on the provider of `current` if it has one; none if it's on one.
fn of_family(models: &[Model], current: &str, family: &str) -> Option<String> {
    let provider = current.split('/').next().unwrap_or_default();
    let of = |m: &&Model| m.id.to_lowercase().contains(family) || m.name.to_lowercase().contains(family);
    let model = models.iter().filter(of).find(|m| m.provider == provider).or_else(|| models.iter().find(of))?;
    Some(model.full()).filter(|full| full != current)
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tau_protocol::{Plugin, Step};
    use tau_sdk::Runtime;

    use super::*;

    type Running = Runtime<Chat>;

    fn opened(saved: Option<String>, grants: Vec<Grant>) -> (Running, Step) {
        let mut chat = Running::default();
        let step = chat.init(Flags { saved, grants, ..Flags::default() }, 0);
        (chat, step)
    }

    fn fresh() -> Running {
        opened(None, vec![Grant::Models, Grant::Tools]).0
    }

    fn model(chat: &Running) -> &Chat {
        chat.app().unwrap()
    }

    fn agent(command: Command) -> Cmd {
        Cmd::Agent(MAIN, command)
    }

    fn send(chat: &mut Running, text: &str, when: When) -> Step {
        chat.update(Msg::Entered { field: PROMPT.into(), text: text.into(), when }, 0)
    }

    fn hear(chat: &mut Running, heard: Heard, now: u64) -> Step {
        chat.update(Msg::Agent(MAIN, heard), now)
    }

    fn started(step: &Step) -> Option<&str> {
        step.cmds.iter().find_map(|c| if let Cmd::Agent(MAIN, Command::Run(prompt)) = c { Some(prompt.as_str()) } else { None })
    }

    fn done(chat: &mut Running, left: &[&str]) -> Step {
        hear(chat, Heard::Done { left: left.iter().map(|s| s.to_string()).collect() }, 0)
    }

    fn view(step: &Step) -> &View {
        step.view.as_ref().unwrap()
    }

    /// The blocks told whole, as text.
    fn shown(step: &Step) -> String {
        format!("{:?}", view(step).blocks.iter().filter(|b| b.node.is_some()).collect::<Vec<_>>())
    }

    fn setup(step: &Step) -> Option<&Setup> {
        view(step).agents.first().map(|agent| &agent.setup)
    }

    #[test]
    fn what_is_typed_while_working_waits_its_turn() {
        let mut chat = fresh();
        assert_eq!(started(&send(&mut chat, "go", When::Next)), Some("go"));
        assert!(send(&mut chat, "also this", When::Next).cmds.contains(&agent(Command::Steer("also this".into()))));
        send(&mut chat, "then that", When::Later);
        let ended = done(&mut chat, &["also this"]);
        assert_eq!(started(&ended), Some("also this"), "what wasn't handed over goes first");
        assert!(ended.cmds.iter().position(|c| *c == Cmd::Save) < ended.cmds.iter().position(|c| matches!(c, Cmd::Agent(_, Command::Run(_)))));
        assert_eq!(started(&done(&mut chat, &[])), Some("then that"));
        assert_eq!(started(&done(&mut chat, &[])), None);
    }

    #[test]
    fn stopping_gives_everything_back() {
        let mut chat = fresh();
        send(&mut chat, "go", When::Next);
        send(&mut chat, "one", When::Next);
        send(&mut chat, "two", When::Later);
        assert_eq!(chat.update(Msg::Key { field: Some(PROMPT.into()), key: Key::Escape }, 0).cmds[0], agent(Command::Cancel));
        let ended = done(&mut chat, &["one"]);
        assert!(ended.cmds.contains(&Cmd::SetField { id: PROMPT.into(), text: "one two".into() }));
        assert!(model(&chat).waiting().is_empty());
        assert_eq!(started(&ended), None);
    }

    #[test]
    fn sending_now_interrupts_before_it_steers() {
        let mut chat = fresh();
        send(&mut chat, "go", When::Next);
        let now = send(&mut chat, "instead", When::Now);
        let told: Vec<&Cmd> = now.cmds.iter().filter(|c| matches!(c, Cmd::Agent(..))).collect();
        assert_eq!(told, [&agent(Command::Cancel), &agent(Command::Steer("instead".into()))]);
        let ended = done(&mut chat, &["instead"]);
        assert!(shown(&ended).contains("Interrupted."));
        assert_eq!(started(&ended), Some("instead"));
    }

    #[test]
    fn commands_are_in_its_presence_and_what_is_typed_is_a_prompt() {
        let (mut chat, first) = opened(None, vec![Grant::Models, Grant::Tools]);
        assert!(view(&first).presence.as_ref().unwrap().actions.iter().any(|a| a.id == "clear"));
        let done = chat.update(Msg::Owner(Message::Do("model claude/sonnet".into())), 0);
        assert!(done.cmds.contains(&agent(Command::SetModel("claude/sonnet".into()))));
        assert_eq!(started(&send(&mut chat, "/clear", When::Next)), Some("/clear"), "typed, it's said to the model");
        let mut chat = fresh();
        let named = chat.update(Msg::Props(json!({ "title": "Tutor: questions" })), 0);
        assert_eq!(view(&named).title, "Tutor: questions", "the session that started it names it");
        assert_eq!(view(&send(&mut chat, "why?", When::Next)).title, "Tutor: questions", "and what's asked doesn't rename it");
    }

    #[test]
    fn what_its_opener_tells_it_goes_to_the_model_with_the_first_question() {
        let mut chat = fresh();
        chat.update(Msg::Props(json!({ "title": "Tutor: Group", "context": "On the card: a group's identity." })), 0);
        let first = send(&mut chat, "why unique?", When::Next);
        assert_eq!(started(&first), Some("<context>\nOn the card: a group's identity.\n</context>\n\nwhy unique?"));
        assert!(format!("{:?}", view(&first).blocks).contains("why unique?") && !format!("{:?}", view(&first).blocks).contains("<context>"));
    }

    #[test]
    fn its_opener_can_want_it_on_a_family_of_models() {
        let mut chat = fresh();
        chat.update(Msg::Props(json!({ "model": "opus" })), 0);
        let model = |id: &str, name: &str| Model { provider: "claude".into(), id: id.into(), name: name.into(), about: String::new() };
        let models = vec![model("sonnet", "Sonnet"), model("opus", "Opus")];
        let out = chat.update(Msg::Agent(MAIN, Heard::Models { models: models.clone(), current: "claude/sonnet".into() }), 0);
        assert!(out.cmds.contains(&Cmd::Agent(MAIN, Command::SetModel("claude/opus".into()))));
        let again = chat.update(Msg::Agent(MAIN, Heard::Models { models, current: "claude/sonnet".into() }), 0);
        assert!(!again.cmds.iter().any(|cmd| matches!(cmd, Cmd::Agent(_, Command::SetModel(_)))), "only at the start");
    }

    #[test]
    fn a_saved_conversation_comes_back_as_it_was() {
        let saved = json!({ "usage": [10, 5], "items": [
            { "user": "fix it\nplease" },
            { "assistant": "*done*" },
            { "tool": "bash", "id": "1", "summary": "ls", "output": ["a", true], "diff": "@@ -1 +1 @@\n-a\n+b\n", "took_ms": 1500 },
            { "error": "no" },
            { "note": "Stopped." },
        ], "title": "Fixing" });
        let (chat, first) = opened(Some(saved.to_string()), vec![]);
        assert_eq!(view(&first).blocks.len(), 5);
        assert_eq!(view(&first).title, "Fixing");
        let again: Value = serde_json::from_str(&chat.save().unwrap()).unwrap();
        assert_eq!((&again["items"], &again["usage"]), (&saved["items"], &saved["usage"]), "saved as it was");
        assert_eq!(fresh().save(), None, "nothing said: nothing to save");
    }

    #[test]
    fn its_agent_is_there_once_it_may_use_the_models_and_the_tools() {
        let (mut chat, first) = opened(None, vec![Grant::Models]);
        assert!(view(&first).agents.is_empty() && view(&first).children.is_empty());
        let given = chat.update(Msg::Grants(vec![Grant::Models, Grant::Tools]), 0);
        assert!(setup(&given).unwrap().instructions.contains("You are tau"));
    }

    #[test]
    fn a_call_it_wasnt_given_is_refused() {
        let mut chat = fresh();
        send(&mut chat, "write", When::Next);
        let asks = Heard::Asks { call: "c".into(), name: "look".into(), input: "{}".into() };
        assert!(matches!(&hear(&mut chat, asks, 0).cmds[..], [Cmd::Agent(_, Command::Refuse { .. }), ..]));
    }

    #[test]
    fn a_tool_shows_its_clock_and_unfolds_when_pressed() {
        let mut chat = fresh();
        send(&mut chat, "go", When::Next);
        let call = hear(&mut chat, Heard::ToolCall { id: "t".into(), name: "bash".into(), summary: "seq 20".into() }, 1000);
        assert!(shown(&call).contains("Clock { since: 1000 }"));
        let output = (1..=20).map(|n| n.to_string()).collect::<Vec<_>>().join("\n");
        let result = hear(&mut chat, Heard::ToolResult { id: "t".into(), output, error: false }, 3500);
        assert!(shown(&result).contains("2.5s") && shown(&result).contains("12 more lines"));
        let open = chat.update(Msg::Pressed("toggle:1".into()), 4000);
        assert!(!shown(&open).contains("more lines"));
    }

    #[test]
    fn a_reply_grows_until_something_follows_it() {
        let mut chat = fresh();
        send(&mut chat, "go", When::Next);
        assert!(shown(&hear(&mut chat, Heard::Text("Hel".into()), 0)).contains("growing: true"));
        let more = hear(&mut chat, Heard::Text("lo".into()), 0);
        assert_eq!(view(&more).blocks.iter().filter(|b| b.node.is_some()).map(|b| b.id).collect::<Vec<_>>(), [1], "only what grew");
        let ended = done(&mut chat, &[]);
        assert!(view(&ended).blocks.iter().all(|b| !b.growing), "it stopped growing");
    }

    #[test]
    fn what_hasnt_changed_isnt_built_again() {
        let mut chat = fresh();
        send(&mut chat, "go", When::Next);
        hear(&mut chat, Heard::Text("Hel".into()), 0);
        assert!(model(&chat).blocks().iter().all(|b| b.node.is_none()), "all shown already");
        hear(&mut chat, Heard::Text("lo".into()), 0);
        let blocks = model(&chat).blocks();
        assert!(blocks.iter().all(|b| b.node.is_none()));
        chat.update(Msg::Pressed("toggle:0".into()), 0);
        let cleared = chat.update(Msg::Pressed("x".into()), 0);
        assert_eq!(view(&cleared).blocks.len(), 2, "every item still a block");
    }
}
