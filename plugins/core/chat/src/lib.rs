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
//! Its agent is its own: a model, set up as tau, with tau's tools and those offered it. It's set
//! up once the chat may use the models and tau's tools, and anew between turns when more are
//! offered. What it's told it's to know (`Context`) goes with what's sent next.
//!
//! It's a session: what it shows is its own, and the rest is done by those it owns, each with
//! only what it's given: what it learns from replies that didn't typeset (`mistakes`, if it's
//! installed: tau doesn't ship it), and the sessions its agent opens with the plugins' openers
//! (a sezai, say), shown beside it. It's the way between them and its agent: tools they offer
//! go to it, and its calls to them back; what they say the model's to know goes with what's
//! sent next; what didn't typeset goes to all of them.

mod commands;
mod items;

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tau_protocol::{
    Agent, Child, Cmd, Command, Entry, Fill, Flags, Frame, Grant, Heard, Key, MAIN, Manifest, Message, Model, Msg, Node, Opener, Place, Presence, Scroll, Setup,
    Shown, Text, Tone, To, View, When,
};
use tau_sdk::App;

use items::{Item, Tool};

const MISTAKES: &str = "mistakes";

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

/// What's to go with what's sent next, under a tag.
#[derive(Clone, Debug, PartialEq)]
struct Context {
    tag: String,
    about: String,
    texts: Vec<String>,
}

/// What happens to what's still queued when the turn ends.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AfterTurn {
    /// It's sent: the turn ended, or was interrupted to send now.
    Send,
    /// It goes back in the prompt: the user stopped the turn.
    GiveBack,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Opened {
    id: String,
    plugin: String,
    file: Option<String>,
    models: bool,
    #[serde(default)]
    input: Value,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Chat {
    #[serde(serialize_with = "items::save_all", deserialize_with = "items::load_all", default)]
    items: Vec<Item>,
    #[serde(default)]
    usage: Option<(u64, u64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    opened: Vec<Opened>,
    #[serde(default, skip_serializing_if = "is_zero")]
    opens: u64,
    #[serde(skip)]
    titled: bool,
    #[serde(skip)]
    working: bool,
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
    #[serde(skip)]
    tools: Vec<(String, tau_protocol::Tool)>,
    #[serde(skip)]
    openers: Vec<Opener>,
    #[serde(skip)]
    setup: Vec<tau_protocol::Tool>,
    #[serde(skip)]
    context: Vec<Context>,
    #[serde(skip)]
    loaded: usize,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl App for Chat {
    fn manifest() -> Manifest {
        let new = Entry { id: "new".into(), name: "New chat".into(), about: "a new session".into(), ..Entry::default() };
        Manifest { commands: vec![new], ..tau_sdk::manifest("chat") }
    }

    fn init(flags: Flags) -> (Chat, Vec<Cmd>) {
        let mut chat: Chat = flags.saved.and_then(|saved| serde_json::from_str(&saved).ok()).unwrap_or_default();
        chat.titled = chat.title.is_some() || !chat.items.is_empty();
        chat.loaded = chat.items.len();
        (chat.granted, chat.openers) = (flags.grants, flags.openers);
        chat.props(&flags.props);
        chat.setup = chat.tools();
        (chat, vec![])
    }

    fn update(&mut self, msg: Msg, now: u64) -> Vec<Cmd> {
        self.now = now;
        let mut out = vec![];
        self.handle(msg, &mut out);
        out
    }

    fn view(&self) -> View {
        let has = |grant: &Grant| self.granted.iter().any(|mine| mine.covers(grant));
        let agents = (has(&Grant::Models) && has(&Grant::Tools))
            .then(|| Agent { id: MAIN, setup: Setup { instructions: instructions(), offered: self.setup.clone(), ..Setup::default() } });
        let mut children = vec![Child { id: MISTAKES.into(), plugin: MISTAKES.into(), optional: true, ..Child::default() }];
        children.extend(self.opened.iter().map(|opened| {
            let mut grants: Vec<Grant> = opened.file.iter().map(|path| Grant::Files(path.clone())).collect();
            if opened.models {
                grants.push(Grant::Models);
            }
            let grants = grants.into_iter().filter(has).collect();
            Child { id: opened.id.clone(), plugin: opened.plugin.clone(), props: opened.input.clone(), grants, place: Place::Window, ..Child::default() }
        }));
        View {
            title: self.title.clone().unwrap_or_default(),
            listed: true,
            ui: Some(self.layout()),
            blocks: (0..self.items.len()).map(|ix| self.block(ix)).collect(),
            presence: Some(Presence { actions: commands::actions(&self.models, &self.model), status: Some(self.status()), ..Presence::default() }),
            agents: agents.into_iter().collect(),
            children,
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
            Msg::Owner(Message::Context { tag, about, text, alone }) => self.know(tag, about, text, alone),
            Msg::Owner(Message::Do(what)) => {
                if let Some((name, arg)) = commands::parse(&what) {
                    self.run_command(name, arg, out);
                }
            }
            Msg::Props(props) => self.props(&props),
            Msg::Child { id, body } => self.told_by(id, body, out),
            Msg::Offered { child, tools } => {
                self.tools.retain(|(by, _)| *by != child);
                self.tools.extend(tools.into_iter().map(|tool| (child.clone(), tool)));
                self.retool();
            }
            Msg::Ended(id) => {
                self.tools.retain(|(by, _)| *by != id);
                self.opened.retain(|opened| opened.id != id);
            }
            Msg::Untypeset { block, text, why } if block as usize >= self.loaded && matches!(self.items.get(block as usize), Some(Item::Reply(_))) => {
                let told = Message::Untypeset { text, why };
                let owned = [MISTAKES.to_string()].into_iter().chain(self.opened.iter().map(|opened| opened.id.clone()));
                for id in owned {
                    out.push(Cmd::Send { to: To::Child(id), body: told.clone() });
                }
            }
            Msg::Grants(grants) => self.granted = grants,
            Msg::Failed(why) => self.push(Item::Error(why)),
            Msg::Closing => {
                self.followups.clear();
                self.interrupt(AfterTurn::GiveBack, out);
            }
            _ => {}
        }
    }

    /// What its owner gives it: a title (a tutor's chat, say).
    fn props(&mut self, props: &Value) {
        if let Some(title) = props["title"].as_str() {
            self.titled = true;
            self.title = Some(title.chars().take(60).collect());
        }
    }

    /// The tools its agent may call: the plugins' openers, and what those it owns offer.
    fn tools(&self) -> Vec<tau_protocol::Tool> {
        self.openers.iter().map(|opener| opener.tool.clone()).chain(self.tools.iter().map(|(_, tool)| tool.clone())).collect()
    }

    fn retool(&mut self) {
        if !self.working {
            self.setup = self.tools();
        }
    }

    fn open(&mut self, name: &str, input: String) -> Result<String, String> {
        let Some(opener) = self.openers.iter().find(|opener| opener.tool.name == name).cloned() else {
            return Err(format!("nothing here answers `{name}`"));
        };
        let file = match &opener.file {
            Some(field) => {
                let given: Value = serde_json::from_str(&input).unwrap_or_default();
                match given[field].as_str().filter(|path| path.starts_with('/')) {
                    Some(path) => Some(path.to_string()),
                    None => return Err(format!("`{field}` is to be a full path.")),
                }
            }
            None => None,
        };
        let what = file.clone().unwrap_or_else(|| opener.plugin.clone());
        if file.is_some() && self.opened.iter().any(|opened| opened.plugin == opener.plugin && opened.file == file) {
            return Ok(format!("{what} was open already, in a session of its own beside this one: the user goes to it with ⌥Tab."));
        }
        self.opens += 1;
        let id = format!("{}:{}", opener.plugin, self.opens);
        let input = serde_json::from_str(&input).unwrap_or_default();
        self.opened.push(Opened { id, plugin: opener.plugin.clone(), file, models: opener.models, input });
        Ok(format!("{what} is open in a session of its own beside this one: the user goes to it with ⌥Tab."))
    }

    fn agent(&mut self, command: Command, out: &mut Vec<Cmd>) {
        out.push(Cmd::Agent(MAIN, command));
    }

    fn know(&mut self, tag: String, about: String, text: String, alone: bool) {
        match self.context.iter_mut().find(|context| context.tag == tag) {
            Some(context) => {
                if alone {
                    context.texts.clear();
                }
                context.about = about;
                context.texts.push(text);
            }
            None => self.context.push(Context { tag, about, texts: vec![text] }),
        }
    }

    /// `prompt`, and what the model's to know with it, each under its tag.
    fn with_context(&mut self, prompt: String) -> String {
        let mut told = prompt;
        for Context { tag, about, texts } in self.context.drain(..) {
            told.push_str(&format!("\n\n<{tag}>\n"));
            if !about.is_empty() {
                told.push_str(&format!("{about}\n"));
            }
            told.push_str(&format!("{}\n</{tag}>", texts.join("\n")));
        }
        told
    }

    /// What one it owns says.
    fn told_by(&mut self, id: String, body: Message, out: &mut Vec<Cmd>) {
        match body {
            Message::Context { tag, about, text, alone } => self.know(tag, about, text, alone),
            Message::Answer { call, result } => self.agent(Command::Return { call, result }, out),
            Message::Close => self.opened.retain(|opened| opened.id != id),
            Message::Text(said) => self.say(said, out),
            _ => {}
        }
    }

    fn heard(&mut self, heard: Heard, out: &mut Vec<Cmd>) {
        match heard {
            Heard::Created { model } => self.model = model,
            Heard::Models { models, current } => (self.models, self.model) = (models, current),
            Heard::Withdrawn(text) => self.queued.retain(|q| *q != text),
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
            Heard::Asks { call, name, input } if self.openers.iter().any(|opener| opener.tool.name == name) => {
                let result = self.open(&name, input);
                self.agent(Command::Return { call, result }, out);
            }
            Heard::Asks { call, name, input } => match self.tools.iter().find(|(_, tool)| tool.name == name) {
                Some((by, _)) => out.push(Cmd::Send { to: To::Child(by.clone()), body: Message::Call { call, name, input } }),
                None => self.agent(Command::Refuse { call, why: format!("nothing here answers `{name}`") }, out),
            },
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
        }
    }

    fn block(&self, ix: usize) -> Shown {
        let item = &self.items[ix];
        let growing = match item {
            Item::Reply(_) => self.working && ix + 1 == self.items.len(),
            Item::Tool(tool) => tool.output.is_none(),
            _ => false,
        };
        tau_sdk::block(ix as u64, item.node(ix), growing)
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
            Some(Item::Reply(text)) => text.push_str(&more),
            _ => self.push(Item::Reply(more)),
        }
    }

    fn change_tool(&mut self, id: &str, change: impl FnOnce(&mut Tool)) {
        let found = self.items.iter().rposition(|item| matches!(item, Item::Tool(tool) if tool.id == id));
        if let Some(ix) = found
            && let Item::Tool(tool) = &mut self.items[ix]
        {
            change(tool);
        }
    }

    fn pressed(&mut self, what: &str, out: &mut Vec<Cmd>) {
        let (what, ix) = what.split_once(':').unwrap_or((what, ""));
        match (what, ix.parse::<usize>().ok()) {
            ("toggle", Some(ix)) => {
                if let Some(Item::Tool(tool)) = self.items.get_mut(ix) {
                    tool.open = !tool.open;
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
        let empty = Node::Text(Text { text: "\u{1D70F}".into(), tone: Some(Tone::Dim), size: Some(44), ..Text::default() });
        let placeholder = if self.working { WORKING_PLACEHOLDER } else { IDLE_PLACEHOLDER };
        let mut footer = self.waiting();
        footer.push(Node::Field { id: PROMPT.into(), placeholder: placeholder.into() });
        let rule = Some(if self.working { Tone::Accent } else { Tone::Border });
        let footer = Node::Frame(Frame { children: footer, fill: Some(Fill::Surface), pad: (16, 12), gap: 8, rule, ..Frame::default() });
        Node::Column(vec![Node::Blocks { empty: Some(Box::new(empty)) }, footer])
    }

    /// What's waiting: steers (at the model's next step), then follow-ups (each a turn, in order).
    fn waiting(&self) -> Vec<Node> {
        let row = |label: String, text: &str, send: String, withdraw: String| {
            let said = |text: &str, tone, width, grow| Node::Text(Text { text: text.into(), tone: Some(tone), small: true, width, grow, ..Text::default() });
            let button = |label: &str, press| Node::Button { label: label.into(), press };
            let children = vec![said(&label, Tone::Dim, Some(76), false), said(text, Tone::Muted, None, true), button("send now", send), button("×", withdraw)];
            Node::Row { children, gap: 12, center: true }
        };
        let steers = self.queued.iter().enumerate().map(|(ix, text)| row("next step".into(), text, "send".into(), format!("unsteer:{ix}")));
        let followups = self.followups.iter().enumerate().map(|(ix, text)| row(format!("queued {}", ix + 1), text, format!("send:{ix}"), format!("drop:{ix}")));
        steers.chain(followups).collect()
    }

    fn status(&self) -> Node {
        let said = |text: String, tone: Option<Tone>| Node::Text(Text { text, tone: tone.or(Some(Tone::Dim)), small: true, ..Text::default() });
        let jobs = (self.jobs > 0).then(|| said(format!("{} job{} running", self.jobs, if self.jobs == 1 { "" } else { "s" }), Some(Tone::Accent)));
        let status = match (self.working, self.usage) {
            (true, _) if self.stopping.is_some() => Some(said("stopping…".into(), None)),
            (true, _) => Some(Node::Since { before: "working… ".into(), at: self.turn_started, tone: Tone::Dim }),
            (false, Some((context, written))) => Some(said(format!("context {} · written {}", tokens(context), tokens(written)), None)),
            (false, None) => None,
        };
        let children = [jobs, status, Some(said(self.model.clone(), None))].into_iter().flatten().collect();
        Node::Row { children, gap: 12, center: false }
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
                (self.usage, self.titled, self.loaded) = (None, false, 0);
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
        let prompt = self.with_context(prompt);
        self.agent(Command::Run(prompt), out);
    }

    fn turn_ended(&mut self, left: Vec<String>, out: &mut Vec<Cmd>) {
        let stopped = self.stopping.take();
        self.working = false;
        self.setup = self.tools();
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

    fn from(chat: &mut Running, id: &str, body: Message) -> Step {
        chat.update(Msg::Child { id: id.into(), body }, 0)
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

    fn tool(name: &str) -> tau_protocol::Tool {
        tau_protocol::Tool { name: name.into(), description: String::new(), schema: "{}".into() }
    }

    #[test]
    fn its_agent_is_there_once_it_may_use_the_models_and_the_tools() {
        let (mut chat, first) = opened(None, vec![Grant::Models]);
        assert!(view(&first).agents.is_empty());
        assert_eq!(view(&first).children[0], Child { id: MISTAKES.into(), plugin: MISTAKES.into(), optional: true, ..Child::default() });
        let given = chat.update(Msg::Grants(vec![Grant::Models, Grant::Tools]), 0);
        assert!(setup(&given).unwrap().instructions.contains("You are tau"));
    }

    #[test]
    fn what_is_offered_its_agent_is_taken_up_between_turns() {
        let mut chat = fresh();
        let offered = |chat: &mut Running, tools: Vec<tau_protocol::Tool>| chat.update(Msg::Offered { child: "sezai:1".into(), tools }, 0);
        assert_eq!(setup(&offered(&mut chat, vec![tool("look")])).unwrap().offered, [tool("look")], "idle: at once");
        send(&mut chat, "go", When::Next);
        send(&mut chat, "then", When::Later);
        assert_eq!(setup(&offered(&mut chat, vec![tool("look"), tool("more")])).unwrap().offered, [tool("look")], "not while a turn runs");
        let ended = done(&mut chat, &[]);
        assert_eq!(setup(&ended).unwrap().offered, [tool("look"), tool("more")], "before the next turn, which this update starts");
        assert_eq!(started(&ended), Some("then"));
    }

    #[test]
    fn what_didnt_typeset_goes_to_those_it_owns_and_what_they_say_to_the_agent() {
        let mut chat = fresh();
        send(&mut chat, "price?", When::Next);
        hear(&mut chat, Heard::Text("It costs $5.".into()), 0);
        done(&mut chat, &[]);
        let reply = model(&chat).items.iter().position(|item| matches!(item, Item::Reply(_))).unwrap() as u64;
        let untypeset = || Msg::Untypeset { block: reply, text: "It costs $5.".into(), why: "unclosed delimiter".into() };
        let failed = chat.update(untypeset(), 0);
        let told = Message::Untypeset { text: "It costs $5.".into(), why: "unclosed delimiter".into() };
        assert!(failed.cmds.contains(&Cmd::Send { to: To::Child(MISTAKES.into()), body: told }));
        let context = |tag: &str, text: &str, alone| Message::Context { tag: tag.into(), about: format!("About {tag}:"), text: text.into(), alone };
        assert!(from(&mut chat, MISTAKES, context("typst-failed", "- a", false)).cmds.is_empty(), "it goes with what's sent next");
        from(&mut chat, MISTAKES, context("typst-lessons", "old", true));
        from(&mut chat, MISTAKES, context("typst-failed", "- b", false));
        from(&mut chat, MISTAKES, context("typst-lessons", "new", true));
        chat.update(Msg::Owner(context("tutor", "the slide", true)), 0);
        let run = send(&mut chat, "hi", When::Next);
        let told = "hi\n\n<typst-failed>\nAbout typst-failed:\n- a\n- b\n</typst-failed>\n\n<typst-lessons>\nAbout typst-lessons:\nnew\n</typst-lessons>\n\n<tutor>\nAbout tutor:\nthe slide\n</tutor>";
        assert_eq!(started(&run), Some(told), "a chat's owner tells it what's in front of the user, too");
        assert!(shown(&run).contains("\"hi\""), "what's shown is what was typed");
        done(&mut chat, &[]);
        assert_eq!(started(&send(&mut chat, "again", When::Next)), Some("again"), "once");
        let (mut again, _) = opened(chat.save(), vec![]);
        assert!(again.update(untypeset(), 0).cmds.is_empty(), "a reply from before isn't told again");
    }

    #[test]
    fn a_tool_offered_is_called_on_who_offered_it() {
        let mut chat = fresh();
        chat.update(Msg::Offered { child: "sezai:1".into(), tools: vec![tool("look")] }, 0);
        send(&mut chat, "write", When::Next);
        let asks = |name: &str| Heard::Asks { call: "c".into(), name: name.into(), input: "{}".into() };
        let call = Message::Call { call: "c".into(), name: "look".into(), input: "{}".into() };
        assert!(hear(&mut chat, asks("look"), 0).cmds.contains(&Cmd::Send { to: To::Child("sezai:1".into()), body: call }));
        let answered = from(&mut chat, "sezai:1", Message::Answer { call: "c".into(), result: Ok("open".into()) });
        assert!(answered.cmds.contains(&agent(Command::Return { call: "c".into(), result: Ok("open".into()) })));
        assert!(matches!(&hear(&mut chat, asks("else"), 0).cmds[..], [Cmd::Agent(_, Command::Refuse { .. }), ..]));
        chat.update(Msg::Ended("sezai:1".into()), 0);
        assert!(matches!(&hear(&mut chat, asks("look"), 0).cmds[..], [Cmd::Agent(_, Command::Refuse { .. }), ..]), "gone");
    }

    #[test]
    fn an_opener_called_opens_its_plugin_beside_the_chat_with_the_file_alone() {
        let tool = tau_protocol::Tool { name: "open_sezai".into(), description: String::new(), schema: r#"{"type": "object"}"#.into() };
        let opener = Opener { plugin: "sezai".into(), tool: tool.clone(), file: Some("path".into()), models: true };
        let mut chat = Running::default();
        let grants = vec![Grant::Files("/".into()), Grant::Models, Grant::Tools, Grant::Window];
        let first = chat.init(Flags { grants, openers: vec![opener], ..Flags::default() }, 0);
        assert_eq!(setup(&first).unwrap().offered, [tool]);
        send(&mut chat, "write", When::Next);
        let asks = |path: &str| Heard::Asks { call: "c".into(), name: "open_sezai".into(), input: json!({ "path": path }).to_string() };
        let returned = |step: &Step| step.cmds.iter().find_map(|c| if let Cmd::Agent(_, Command::Return { result, .. }) = c { Some(result.clone()) } else { None });
        assert!(matches!(returned(&hear(&mut chat, asks("a.typ"), 0)), Some(Err(_))), "a full path");
        let asked = hear(&mut chat, asks("/d/a.typ"), 0);
        assert!(matches!(returned(&asked), Some(Ok(said)) if said.contains("/d/a.typ")));
        let sezai = view(&asked).children.iter().find(|child| child.plugin == "sezai").unwrap().clone();
        assert_eq!(sezai.grants, [Grant::Files("/d/a.typ".into()), Grant::Models], "the file alone, and the models");
        assert_eq!((sezai.place, sezai.props), (Place::Window, json!({ "path": "/d/a.typ" })));
        assert_eq!(view(&hear(&mut chat, asks("/d/a.typ"), 0)).children.len(), 2, "open already");
        let (again, _) = opened(chat.save(), vec![]);
        assert_eq!(model(&again).opened.len(), 1, "it comes back with it");
        chat.update(Msg::Ended(sezai.id), 0);
        assert_eq!(view(&hear(&mut chat, asks("/d/a.typ"), 0)).children.len(), 2, "closed, it opens again");
    }

    #[test]
    fn a_tool_shows_its_clock_and_unfolds_when_pressed() {
        let mut chat = fresh();
        send(&mut chat, "go", When::Next);
        let call = hear(&mut chat, Heard::ToolCall { id: "t".into(), name: "bash".into(), summary: "seq 20".into() }, 1000);
        assert!(shown(&call).contains("Since"));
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
        assert!(shown(&done(&mut chat, &[])).contains("growing: false"));
    }
}
