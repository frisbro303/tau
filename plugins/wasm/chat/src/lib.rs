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
//!
//! - [`turns`]: its agent's turns, what it says, and the calls it asks about
//! - [`shell`]: commands the user runs themselves
//! - [`jobs`]: background jobs, watched and listed
//! - [`items`], [`view`]: what's in the transcript, and how it looks

mod commands;
mod items;
mod jobs;
mod shell;
mod source;
#[cfg(test)]
mod tests;
mod turns;
mod view;

use std::cell::RefCell;

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use serde_json::Value;

use tau_protocol::{
    Agent, Cmd, Entry, Flags, Heard, JobShown, Key, MAIN, Manifest, Message, Model, Msg, PROMPT_FILE, Peek, Presence, Scroll, Setup, Shown, TAU_PROMPT, To,
    View, When,
};

use tau_protocol::calls::{self, Call};
use tau_sdk::App;
use tau_sdk::tasks::{self, Stream, Task, then};

use items::{Item, Tool};
use jobs::*;
use shell::*;

/// The prompt's field.
const JOBS: &str = "jobs";
const JOBS_EVERY: u64 = 1500;
const PROMPT: &str = "prompt";

const SHELL: &str = "shell-";

pub const TYPST: &str = include_str!("typst.md");

pub fn instructions() -> String {
    format!("{TAU_PROMPT}\n{TYPST}\n")
}

/// What happens to what's still queued when the turn ends.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AfterTurn {
    /// It's sent: the turn ended, or was interrupted to send now.
    Send,
    /// It goes back in the prompt: the user stopped the turn.
    GiveBack,
}

/// A tool call waiting for the user: asked in tau's strip, as `tag`.
struct Asking {
    tag: u64,
    call: String,
    always: bool,
}

/// What's asked of its agent.
#[derive(Clone, Debug, PartialEq)]
enum Command {
    Run(String),
    Cancel,
    Steer(String),
    Withdraw(String),
    SetModel(String),
    Clear,
    Allow { call: String },
    Refuse { call: String, why: String },
}

/// The commands its agent may use as tools.
const TOOLS: [&str; 11] =
    ["files.read", "files.write", "files.edit", "shell.bash", "shell.jobs", "web.fetch", "cards.add", "editor.open", "reader.open", "describe", "skill"];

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
    /// The jobs panel, while it's open: its jobs as last told.
    #[serde(skip)]
    job_list: Option<Vec<JobShown>>,
    /// The job whose output the panel shows, and the end of it.
    #[serde(skip)]
    job_output: Option<(u64, String)>,
    #[serde(skip)]
    typed: String,
    /// Its jobs, watched as they change.
    #[serde(skip)]
    watching: Option<Task>,
    /// The commands the user runs themselves, by their items' ids.
    #[serde(skip)]
    shells: std::collections::HashMap<String, Task>,
    /// What finishes the shell line, asked for.
    #[serde(skip)]
    finishing: Option<Task>,
    /// What words in its code are, as said.
    #[serde(skip)]
    peeks: tau_sdk::peeks::Peeks,
    /// Its jobs, as last told.
    #[serde(skip)]
    jobs_seen: Vec<JobShown>,
    #[serde(skip)]
    asked: u64,
    /// What its opener told it, for the model with the first thing the user says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    context: Option<String>,
    /// The model its opener wants it on (a family, "opus"), till the models are known.
    #[serde(skip)]
    wanted: Option<String>,
    #[serde(skip)]
    shelled: Vec<String>,
    #[serde(skip)]
    completions: Option<Completions>,
    #[serde(default)]
    mode: Mode,
    #[serde(default, skip_serializing)]
    manual: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    reads_pass: bool,
    #[serde(skip)]
    asking: VecDeque<Asking>,
    #[serde(skip)]
    thinking: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Auto,
    Manual,
}

impl Mode {
    fn other(self) -> Mode {
        match self {
            Mode::Auto => Mode::Manual,
            Mode::Manual => Mode::Auto,
        }
    }
}

struct Completions {
    base: String,
    options: Vec<String>,
    picked: Option<usize>,
}

impl App for Chat {
    fn manifest() -> Manifest {
        let new = Entry { id: "new".into(), name: "New chat".into(), about: "a new session".into(), ..Entry::default() };
        let uses = ["agent.*", "files.*", "shell.*", "web.fetch", "cards.add", "editor.open", "reader.open", "lsp.peek"].map(String::from).to_vec();
        Manifest { entries: vec![new], uses, ..tau_sdk::manifest("chat") }
    }

    fn init(flags: Flags) -> (Chat, Vec<Cmd>) {
        let mut chat: Chat = flags.saved.and_then(|saved| serde_json::from_str(&saved).ok()).unwrap_or_default();
        chat.titled = chat.title.is_some() || !chat.items.is_empty();
        if std::mem::take(&mut chat.manual) {
            chat.mode = Mode::Manual;
        }
        chat.props(&flags.props);
        chat.watching = Some(watch(tasks::stream(calls::shell::Jobs::COMMAND, serde_json::json!(calls::shell::Jobs { action: calls::shell::Action::Watch, id: None }))));
        (chat, vec![])
    }

    fn update(&mut self, msg: Msg, now: u64) -> Vec<Cmd> {
        self.now = now;
        let mut out = vec![];
        self.handle(msg, &mut out);
        out
    }

    fn view(&self) -> View {
        View {
            title: self.title.clone().unwrap_or_default(),
            listed: true,
            ui: Some(self.layout()),
            blocks: self.blocks(),
            presence: Some(Presence {
                actions: commands::actions(&self.models, &self.model, self.mode, self.reads_pass),
                status: Some(self.status()),
                unsent: !self.typed.trim().is_empty(),
                ..Presence::default()
            }),
            ..View::default()
        }
    }

    fn agents(&self) -> Vec<Agent> {
        let tools = Some(TOOLS.map(String::from).to_vec());
        vec![Agent { id: MAIN, setup: Setup { instructions: instructions(), tools, approve: true, ..Setup::default() } }]
    }

    fn save(&self) -> Option<String> {
        let kept = self.items.iter().any(|item| matches!(item, Item::User(_) | Item::Reply(_)));
        kept.then(|| serde_json::to_string(self).ok()).flatten()
    }
}

/// What a command said, as text.
fn text(said: &Result<Value, tau_protocol::Error>) -> String {
    match said {
        Ok(Value::String(text)) => text.clone(),
        Ok(Value::Null) => String::new(),
        Ok(said) => said["text"].as_str().map_or_else(|| said.to_string(), str::to_string),
        Err(why) => why.message.clone(),
    }
}

impl Chat {
    fn handle(&mut self, msg: Msg, out: &mut Vec<Cmd>) {
        match msg {
            Msg::Entered { text, when, .. } => self.entered(text, when, out),
            Msg::Typed { text, .. } => {
                if text != self.typed {
                    self.completions = None;
                }
                self.typed = text;
            }
            Msg::Key { key, .. } => self.key(key, out),
            Msg::Woke(tag) if tag == JOBS => self.jobs_ticked(out),
            Msg::Pressed(what) if what.starts_with("job") => self.job_pressed(&what),
            Msg::Pressed(what) => self.pressed(&what, out),
            Msg::Peek { asked, on: Peek::Link { url, word, column } } => out.extend(self.peek(asked, url, word, column)),
            Msg::Answered { tag, choice } => self.answered(tag, choice, out),
            Msg::Agent(MAIN, heard) => self.heard(heard, out),
            Msg::Owner(Message::Text(said)) => self.say(said, out),
            Msg::Owner(Message::Do(what)) => {
                if let Some((name, arg)) = commands::parse(&what) {
                    self.run_command(name, arg, out);
                }
            }
            Msg::Props(props) => self.props(&props),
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

    /// What the word `word` in its link `url` is, `column` characters into its line: asked of
    /// the language servers, looked for near the files it's shown, the latest first.
    fn peek(&mut self, asked: u64, url: String, word: String, column: usize) -> Vec<Cmd> {
        let mut near: Vec<String> = vec![];
        for item in self.items.iter().rev() {
            if let Item::Tool(tool) = item
                && let Some((path, _)) = tool.file()
                && !near.iter().any(|had| had == path)
            {
                near.push(path.to_string());
            }
        }
        self.peeks.peek(asked, url, word, column, near, |chat: &mut Chat| &mut chat.peeks)
    }

    /// What `asked` says, given `done` with the chat.
    fn using<C: Call>(&mut self, asked: C, done: impl FnOnce(&mut Chat, Result<C::Said, tau_protocol::Error>, &mut Vec<Cmd>) + Send + 'static) -> Task
    where
        C::Said: Send + 'static,
    {
        tasks::spawn(tasks::call(asked), then(done))
    }

    /// The prompt opened to edit: tau's own written there first, if it's not been yet.
    fn edit_prompt(&mut self, had: Option<String>, out: &mut Vec<Cmd>) {
        match had.filter(|text| !text.trim().is_empty()) {
            Some(_) => out.push(Cmd::Start { plugin: "editor".into(), props: serde_json::json!({ "path": PROMPT_FILE, "show": true }) }),
            None => {
                let write = calls::files::Write { path: PROMPT_FILE.into(), content: TAU_PROMPT.into(), ..calls::files::Write::default() };
                let written = |chat: &mut Chat, said: Result<calls::files::Written, tau_protocol::Error>, out: &mut Vec<Cmd>| match said {
                    Ok(_) => out.push(Cmd::Start { plugin: "editor".into(), props: serde_json::json!({ "path": PROMPT_FILE, "show": true }) }),
                    Err(why) => chat.say(format!("Couldn't write {PROMPT_FILE}: {why}"), out),
                };
                self.using(write, written).detach();
            }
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
            Item::Thought { .. } => self.thinking && ix + 1 == self.items.len(),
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
            Key::Escape if !self.working && self.shelling() => {
                self.shells.clear();
                let now = self.now;
                for item in &mut self.items {
                    if let Item::Tool(tool) = item
                        && tool.id.starts_with(SHELL)
                        && tool.output.is_none()
                    {
                        (tool.output, tool.took) = (Some(("[stopped]".into(), true)), Some(now.saturating_sub(tool.started)));
                    }
                }
                self.stale.get_mut().iter_mut().for_each(|stale| *stale = true);
                return;
            }
            Key::Escape => return self.interrupt(AfterTurn::GiveBack, out),
            Key::Tab | Key::BackTab if self.completions.is_some() => return self.step(key == Key::Tab, out),
            Key::BackTab => return self.set_mode(self.mode.other(), out),
            Key::Tab => {
                if let Some(line) = self.typed.trim_start().strip_prefix('!') {
                    let line = line.to_string();
                    let complete = calls::shell::Complete { line: line.clone() };
                    let finished = move |chat: &mut Chat, said: Result<calls::shell::Completed, tau_protocol::Error>, out: &mut Vec<Cmd>| {
                        let said = said.unwrap_or_default();
                        chat.completed(line, said.from, said.options, out);
                    };
                    self.finishing = Some(self.using(complete, finished));
                }
                return;
            }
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
        match text.trim().strip_prefix('!').map(str::trim) {
            Some("") => {}
            Some(command) => {
                self.shell(command.to_string());
                out.push(Cmd::Scroll(Scroll::End));
            }
            None if !self.asking.is_empty() && when != When::Later => {
                let refused = match text.trim() {
                    "" | "y" | "Y" | "yes" | "Yes" => None,
                    "n" | "N" | "no" | "No" => Some("The user refused this call.".to_string()),
                    why => Some(format!("The user refused this call: {why}")),
                };
                self.answer(refused, out);
            }
            None => self.submit(text.trim().to_string(), when, out),
        }
    }

    fn pressed(&mut self, what: &str, out: &mut Vec<Cmd>) {
        if let Some((ix, k)) = what.strip_prefix("open:").and_then(|rest| rest.split_once(':')) {
            let path = match (self.items.get(ix.parse().unwrap_or(usize::MAX)), k.parse::<usize>()) {
                (Some(Item::Tool(tool)), Ok(k)) => tool.opens().into_iter().nth(k),
                _ => None,
            };
            if let Some(path) = path {
                let plugin = if path.to_ascii_lowercase().ends_with(".pdf") { "reader" } else { "editor" };
                out.push(Cmd::Start { plugin: plugin.into(), props: serde_json::json!({ "path": path, "show": true }) });
            }
            return;
        }
        let (what, ix) = what.split_once(':').unwrap_or((what, ""));
        match (what, ix.parse::<usize>().ok()) {
            ("toggle", Some(ix)) => {
                match self.items.get_mut(ix) {
                    Some(Item::Tool(tool)) => tool.open = !tool.open,
                    Some(Item::Thought { open, .. }) => *open = !*open,
                    _ => return,
                }
                self.touch(ix);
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
            ("allow", None) => self.answer(None, out),
            ("refuse", None) => {
                let why = match self.typed.trim() {
                    "" => "The user refused this call.".to_string(),
                    typed => format!("The user refused this call: {typed}"),
                };
                self.set_field(String::new(), out);
                self.answer(Some(why), out);
            }
            _ => {}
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
            "jobs" if arg == "every" => {
                self.using(calls::shell::Jobs { action: calls::shell::Action::List, id: None }, |chat, said, out| chat.say(text(&said), out)).detach()
            }
            "jobs" => self.toggle_jobs(out),
            "plugins" => out.push(Cmd::Send { to: To::Owner, body: Message::Do("plugins".into()) }),
            "prompt" => {
                let read = |chat: &mut Chat, said: Result<Value, tau_protocol::Error>, out: &mut Vec<Cmd>| {
                    chat.edit_prompt(said.ok().and_then(|text| text.as_str().map(str::to_string)), out)
                };
                self.using(calls::files::Read { path: PROMPT_FILE.into(), whole: true, ..calls::files::Read::default() }, read).detach();
            }
            "model" => self.agent(Command::SetModel(arg), out),
            "mode" => {
                let mode = match arg.as_str() {
                    "manual" => Mode::Manual,
                    "auto" => Mode::Auto,
                    _ => self.mode.other(),
                };
                self.set_mode(mode, out);
            }
            "reads" => {
                self.reads_pass = !self.reads_pass;
                let note = if self.reads_pass { "Reads pass without asking; commands and edits still wait for you." } else { "Reads wait for you too." };
                self.say(note.into(), out);
                if !self.working {
                    out.push(Cmd::Save);
                }
            }
            _ => {}
        }
    }
}

tau_sdk::app!(Chat);

const MOST_LISTED: usize = 60;
