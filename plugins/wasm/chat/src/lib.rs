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
#[cfg(test)]
mod tests;
mod view;

use std::cell::RefCell;

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use serde_json::Value;

use tau_protocol::{
    Agent, Cmd, Entry, Flags, Heard, JobShown, Key, MAIN, Manifest, Message, Model, Msg, PROMPT_FILE, Peek, Presence, Scroll, Setup, Shown, TAU_PROMPT, To,
    View, When,
};

use tau_sdk::App;
use tau_sdk::tasks::{self, Stream, Task, uses};

use items::{Item, Tool};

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
        chat.watching = Some(watch(tasks::stream("shell.jobs", serde_json::json!({ "action": "watch" }))));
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

/// What a task comes to, done with the chat.
fn then<T: Send + 'static>(done: impl FnOnce(&mut Chat, T, &mut Vec<Cmd>) + Send + 'static) -> impl FnOnce(&mut Chat, T) -> Vec<Cmd> + Send + 'static {
    move |chat: &mut Chat, said: T| {
        let mut out = vec![];
        done(chat, said, &mut out);
        out
    }
}

/// Its jobs, watched: each time they change, told the chat.
fn watch(mut jobs: Stream) -> Task {
    let next = async move {
        let changed = jobs.next_part().await;
        (changed, jobs)
    };
    tasks::spawn(
        next,
        then(|chat: &mut Chat, (changed, jobs): (Option<Value>, Stream), out: &mut Vec<Cmd>| {
            if let Some(changed) = changed {
                chat.jobs_changed(changed, out);
                chat.watching = Some(watch(jobs));
            }
        }),
    )
}

/// What a command said, as text.
fn text(said: &Result<Value, String>) -> String {
    match said {
        Ok(Value::String(text)) => text.clone(),
        Ok(Value::Null) => String::new(),
        Ok(said) => said["text"].as_str().map_or_else(|| said.to_string(), str::to_string),
        Err(why) => why.clone(),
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
            Msg::Peek { asked, on: Peek::Link { url, word, column } } => self.peek(asked, url, word, column),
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

    fn agent(&mut self, command: Command, out: &mut Vec<Cmd>) {
        out.push(agent_cmd(command));
    }

    /// Its jobs, as they are now.
    fn jobs_changed(&mut self, data: Value, out: &mut Vec<Cmd>) {
        {
            let jobs: Vec<JobShown> = serde_json::from_value(data).unwrap_or_default();
            self.jobs = jobs.iter().filter(|job| job.ended.is_none()).count();
            let ended: Vec<JobShown> =
                jobs.iter().filter(|job| job.ended.is_some() && self.jobs_seen.iter().any(|seen| seen.id == job.id && seen.ended.is_none())).cloned().collect();
            if self.job_list.is_some() {
                self.job_list = Some(jobs.clone());
            }
            self.jobs_seen = jobs;
            for job in ended {
                self.job_finished(job.id, job.ended.unwrap_or_default(), &job.command, out);
            }
        }
    }

    /// What the word `word` in its link `url` is, `column` characters into its line: asked of
    /// the language servers, looked for near the files it's shown, the latest first.
    fn peek(&mut self, asked: u64, url: String, word: String, column: usize) {
        let mut near: Vec<&str> = vec![];
        for item in self.items.iter().rev() {
            if let Item::Tool(tool) = item
                && let Some((path, _)) = tool.file()
                && !near.contains(&path)
            {
                near.push(path);
            }
        }
        let input = serde_json::json!({ "url": url, "word": word, "column": column, "near": near });
        let said =
            move |_: &mut Chat, said: Result<Value, String>| vec![Cmd::Peek { asked, typst: said.ok().and_then(|said| said.as_str().map(str::to_string)) }];
        tasks::spawn(uses("lsp.peek", input), said).detach();
    }

    /// What `command` says, used with `input`, given `done` with the chat.
    fn using(&mut self, command: &str, input: Value, done: impl FnOnce(&mut Chat, Result<Value, String>, &mut Vec<Cmd>) + Send + 'static) -> Task {
        tasks::spawn(uses(command, input), then(done))
    }

    /// The user's answer to a call it asked about in tau's strip.
    fn answered(&mut self, tag: u64, choice: Option<usize>, out: &mut Vec<Cmd>) {
        let Some(at) = self.asking.iter().position(|asking| asking.tag == tag) else { return };
        let Some(Asking { call, .. }) = self.asking.remove(at) else { return };
        let command = match choice {
            Some(0) => Command::Allow { call },
            _ => Command::Refuse { call, why: "The user refused this call.".into() },
        };
        self.agent(command, out);
    }

    /// A call to wait for the user, asked in tau's strip.
    fn ask(&mut self, call: String, name: String, input: String, always: bool, out: &mut Vec<Cmd>) {
        self.asked += 1;
        let summary = self.items.iter().rev().find_map(|item| match item {
            Item::Tool(tool) if tool.id == call => Some(tool.summary.clone()),
            _ => None,
        });
        let (question, detail, choices) = view::asked(&name, &input, summary.unwrap_or_default());
        out.push(Cmd::Ask { tag: self.asked, question, detail: detail.map(Box::new), choices });
        self.asking.push_back(Asking { tag: self.asked, call, always });
    }

    fn heard(&mut self, heard: Heard, out: &mut Vec<Cmd>) {
        self.thinking = match &heard {
            Heard::Thinking(_) => true,
            Heard::Text(_) | Heard::ToolCall { .. } | Heard::Done { .. } | Heard::Error(_) => false,
            _ => self.thinking,
        };
        match heard {
            Heard::Created { model } => self.model = model,
            Heard::Models { models, current } => self.models(models, current, out),
            Heard::Withdrawn(text) => self.queued.retain(|q| *q != text),
            Heard::ModelSet(Ok(model)) if self.items.is_empty() => self.model = model,
            Heard::ModelSet(Ok(model)) => {
                self.say(format!("Going on with {model}."), out);
                self.model = model;
            }
            Heard::ModelSet(Err(why)) => self.say(format!("Couldn't switch: {why}."), out),
            Heard::Asks { call, name, input, always } if always || (self.mode == Mode::Manual && !(self.reads_pass && reading(&name))) => {
                self.ask(call, name, input, always, out);
                out.push(Cmd::Scroll(Scroll::End));
            }
            Heard::Asks { call, .. } => self.agent(Command::Allow { call }, out),
            Heard::Text(text) => self.reply(text),
            Heard::Thinking(more) => self.think(more),
            Heard::Steered(said) => self.steered(said),
            Heard::ToolCall { id, name, summary } => {
                let name = if id.starts_with(SHELL) { "!".into() } else { name };
                self.push(Item::Tool(Tool { id, name, summary, output: None, diff: None, open: false, started: self.now, took: None }));
            }
            Heard::ToolResult { id, output, error } => self.tool_result(id, output, error),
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

    fn models(&mut self, models: Vec<Model>, current: String, out: &mut Vec<Cmd>) {
        if let Some(wanted) = self.wanted.take()
            && let Some(model) = of_family(&models, &current, &wanted)
        {
            self.agent(Command::SetModel(model), out);
        }
        (self.models, self.model) = (models, current);
    }

    /// The prompt opened to edit: tau's own written there first, if it's not been yet.
    fn edit_prompt(&mut self, had: Option<String>, out: &mut Vec<Cmd>) {
        match had.filter(|text| !text.trim().is_empty()) {
            Some(_) => out.push(Cmd::Start { plugin: "editor".into(), props: serde_json::json!({ "path": PROMPT_FILE, "show": true }) }),
            None => {
                let input = serde_json::json!({ "path": PROMPT_FILE, "content": TAU_PROMPT });
                let written = |chat: &mut Chat, said: Result<Value, String>, out: &mut Vec<Cmd>| match said {
                    Ok(_) => out.push(Cmd::Start { plugin: "editor".into(), props: serde_json::json!({ "path": PROMPT_FILE, "show": true }) }),
                    Err(why) => chat.say(format!("Couldn't write {PROMPT_FILE}: {why}"), out),
                };
                self.using("files.write", input, written).detach();
            }
        }
    }

    fn toggle_jobs(&mut self, out: &mut Vec<Cmd>) {
        match self.job_list.take() {
            Some(_) => self.job_output = None,
            None => {
                self.job_list = Some(self.jobs_seen.clone());
                out.push(Cmd::Wake { after: JOBS_EVERY, tag: JOBS.into() });
            }
        }
    }

    fn jobs_ticked(&mut self, out: &mut Vec<Cmd>) {
        if self.job_list.is_none() {
            return;
        }
        if let Some((id, _)) = self.job_output {
            self.job_output(id);
        }
        out.push(Cmd::Wake { after: JOBS_EVERY, tag: JOBS.into() });
    }

    fn job_pressed(&mut self, what: &str) {
        let (what, id) = what.split_once(':').unwrap_or((what, ""));
        let id = id.parse::<u64>().ok();
        match (what, id) {
            ("jobs-close", _) => {
                (self.job_list, self.job_output) = (None, None);
            }
            ("jobs-kill-all", _) => {
                let running: Vec<u64> = self.jobs_seen.iter().filter(|job| job.ended.is_none()).map(|job| job.id).collect();
                for id in running {
                    self.kill(id);
                }
            }
            ("job-kill", Some(id)) => self.kill(id),
            ("job-output", Some(id)) => match self.job_output.as_ref().is_some_and(|(shown, _)| *shown == id) {
                true => self.job_output = None,
                false => {
                    self.job_output = Some((id, String::new()));
                    self.job_output(id);
                }
            },
            _ => {}
        }
    }

    fn kill(&mut self, id: u64) {
        self.using("shell.jobs", serde_json::json!({ "action": "kill", "id": id }), |_, _, _| {}).detach();
    }

    /// The end of job `id`'s output, for the panel, if it still shows it.
    fn job_output(&mut self, id: u64) {
        let said = move |chat: &mut Chat, said: Result<Value, String>, _: &mut Vec<Cmd>| {
            let said = text(&said);
            if let Some((shown, shows)) = &mut chat.job_output
                && *shown == id
            {
                *shows = said.split_once('\n').map_or(String::new(), |(_, rest)| rest.to_string());
            }
        };
        self.using("shell.jobs", serde_json::json!({ "action": "output", "id": id }), said).detach();
    }

    fn job_finished(&mut self, id: u64, ended: String, command: &str, out: &mut Vec<Cmd>) {
        let command = command.lines().next().unwrap_or_default();
        self.push(Item::Note(format!("Background job {id} finished ({ended}): {command}")));
        // Idle, the model hears of it now; working, at its next step.
        if !self.working {
            self.start_turn(String::new(), out);
        }
    }

    fn steered(&mut self, said: Vec<String>) {
        for text in said {
            if let Some(ix) = self.queued.iter().position(|q| *q == text) {
                self.queued.remove(ix);
            }
            self.user(text);
        }
    }

    fn tool_result(&mut self, id: String, output: String, error: bool) {
        let now = self.now;
        let mut ran = None;
        self.change_tool(&id, |tool| {
            ran = Some(tool.summary.clone());
            (tool.output, tool.took) = (Some((output.clone(), error)), Some(now.saturating_sub(tool.started)));
            if error {
                tool.diff = None;
            }
        });
        if let Some(command) = ran.filter(|_| id.starts_with(SHELL)) {
            self.shelled.push(format!("<user-shell>\n$ {command}\n{output}\n</user-shell>"));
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
                    let input = serde_json::json!({ "line": line });
                    let finished = move |chat: &mut Chat, said: Result<Value, String>, out: &mut Vec<Cmd>| {
                        let said = said.unwrap_or_default();
                        let options = said["options"].as_array().into_iter().flatten().filter_map(|o| o.as_str().map(str::to_string)).collect();
                        chat.completed(line, said["from"].as_u64().unwrap_or(0) as usize, options, out);
                    };
                    self.finishing = Some(self.using("shell.complete", input, finished));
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

    /// A command the user runs themselves, shown as a call of its own.
    fn shell(&mut self, command: String) {
        let id = format!("{SHELL}{}", self.calls_made());
        self.push(Item::Tool(Tool {
            id: id.clone(),
            name: "!".into(),
            summary: command.clone(),
            output: None,
            diff: None,
            open: false,
            started: self.now,
            took: None,
        }));
        let ran = {
            let id = id.clone();
            move |chat: &mut Chat, said: Result<Value, String>, _: &mut Vec<Cmd>| {
                chat.shells.remove(&id);
                chat.tool_result(id, text(&said), said.is_err());
            }
        };
        let task = self.using("shell.bash", serde_json::json!({ "command": command }), ran);
        self.shells.insert(id, task);
    }

    fn calls_made(&self) -> usize {
        self.items.iter().filter(|item| matches!(item, Item::Tool(tool) if tool.id.starts_with(SHELL))).count() + 1
    }

    fn answer(&mut self, refused: Option<String>, out: &mut Vec<Cmd>) {
        let Some(Asking { tag, call, .. }) = self.asking.pop_front() else { return };
        out.push(Cmd::Unask(tag));
        let command = match refused {
            None => Command::Allow { call },
            Some(why) => Command::Refuse { call, why },
        };
        self.agent(command, out);
    }

    fn set_mode(&mut self, mode: Mode, out: &mut Vec<Cmd>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        if mode == Mode::Auto {
            let (always, allowed) = std::mem::take(&mut self.asking).into_iter().partition(|asking| asking.always);
            self.asking = always;
            for Asking { tag, call, .. } in allowed {
                out.push(Cmd::Unask(tag));
                self.agent(Command::Allow { call }, out);
            }
        }
        let note = match mode {
            Mode::Manual => "Manual mode: each tool call waits for you. ⇧Tab goes back to auto.",
            Mode::Auto => "Auto mode: tools run without asking. ⇧Tab goes back to manual.",
        };
        self.say(note.into(), out);
        if !self.working {
            out.push(Cmd::Save);
        }
    }

    fn completed(&mut self, line: String, from: usize, options: Vec<String>, out: &mut Vec<Cmd>) {
        let Some(head) = self.typed.strip_suffix(&line).filter(|head| head.trim_start() == "!") else { return };
        let (base, word) = line.split_at(from.min(line.len()));
        let base = format!("{head}{base}");
        self.completions = None;
        match &options[..] {
            [] => {}
            [only] => {
                let space = if only.ends_with('/') { "" } else { " " };
                self.set_field(format!("{base}{only}{space}"), out);
            }
            _ => {
                let common = common_prefix(&options);
                if common.len() > word.len() {
                    self.set_field(format!("{base}{common}"), out);
                }
                self.completions = Some(Completions { base, options, picked: None });
            }
        }
    }

    fn step(&mut self, forward: bool, out: &mut Vec<Cmd>) {
        let Some(completions) = &mut self.completions else { return };
        let count = completions.options.len();
        let picked = match (completions.picked, forward) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(ix), true) => (ix + 1) % count,
            (Some(ix), false) => (ix + count - 1) % count,
        };
        completions.picked = Some(picked);
        let text = format!("{}{}", completions.base, completions.options[picked]);
        self.set_field(text, out);
    }

    fn shelling(&self) -> bool {
        self.items.iter().any(|item| matches!(item, Item::Tool(tool) if tool.id.starts_with(SHELL) && tool.output.is_none()))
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

    fn think(&mut self, more: String) {
        if more.is_empty() {
            return;
        }
        match self.items.last_mut() {
            Some(Item::Thought { text, .. }) => {
                text.push_str(&more);
                self.touch(self.items.len() - 1);
            }
            _ => self.push(Item::Thought { text: more, open: false }),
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
            "jobs" if arg == "every" => {
                self.using("shell.jobs", serde_json::json!({ "action": "list" }), |chat, said, out| chat.say(text(&said), out)).detach()
            }
            "jobs" => self.toggle_jobs(out),
            "plugins" => out.push(Cmd::Send { to: To::Owner, body: Message::Do("plugins".into()) }),
            "prompt" => {
                let read = |chat: &mut Chat, said: Result<Value, String>, out: &mut Vec<Cmd>| {
                    chat.edit_prompt(said.ok().and_then(|text| text.as_str().map(str::to_string)), out)
                };
                self.using("files.read", serde_json::json!({ "path": PROMPT_FILE, "whole": true }), read).detach();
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

    /// A turn with `prompt` (empty: only what's in the inbox, a job's end, say).
    fn start_turn(&mut self, prompt: String, out: &mut Vec<Cmd>) {
        (self.working, self.stopping, self.turn_started) = (true, None, self.now);
        // What the user sends is shown; what comes of it, they scroll to.
        if !prompt.is_empty() {
            self.user(prompt.clone());
            out.push(Cmd::Scroll(Scroll::End));
        }
        let shelled = std::mem::take(&mut self.shelled);
        let prompt = match shelled.is_empty() {
            true => prompt,
            false => format!("Commands I ran in the shell myself, and what they printed:\n{}\n\n{prompt}", shelled.join("\n")).trim_end().to_string(),
        };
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
        out.extend(self.asking.drain(..).map(|asking| Cmd::Unask(asking.tag)));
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

const MOST_LISTED: usize = 60;

/// What's asked of its agent, as a command.
fn agent_cmd(command: Command) -> Cmd {
    let (name, fields) = match command {
        Command::Run(prompt) => ("run", serde_json::json!({ "prompt": prompt })),
        Command::Cancel => ("cancel", serde_json::json!({})),
        Command::Steer(text) => ("steer", serde_json::json!({ "text": text })),
        Command::Withdraw(text) => ("withdraw", serde_json::json!({ "text": text })),
        Command::SetModel(model) => ("model", serde_json::json!({ "model": model })),
        Command::Clear => ("clear", serde_json::json!({})),
        Command::Allow { call } => ("allow", serde_json::json!({ "call": call })),
        Command::Refuse { call, why } => ("refuse", serde_json::json!({ "call": call, "why": why })),
    };
    tau_sdk::to_agent(MAIN, name, fields)
}

fn reading(tool: &str) -> bool {
    let tool = tool.rsplit("__").next().unwrap_or(tool);
    matches!(tool, "files_read" | "web_fetch" | "skill" | "shell_jobs")
}

fn common_prefix(options: &[String]) -> String {
    let first = &options[0];
    let mut len = first.len();
    for option in &options[1..] {
        len = first.char_indices().zip(option.chars()).find(|((_, a), b)| a != b).map_or(len.min(option.len()), |((at, _), _)| at.min(len));
    }
    first[..len].to_string()
}

fn shown_name(option: &str) -> &str {
    let trimmed = option.strip_suffix('/').unwrap_or(option);
    match trimmed.rfind('/') {
        Some(at) => &option[at + 1..],
        None => option,
    }
}

/// A model of `family` ("opus"), on the provider of `current` if it has one; none if it's on one.
fn of_family(models: &[Model], current: &str, family: &str) -> Option<String> {
    let provider = current.split('/').next().unwrap_or_default();
    let of = |m: &&Model| m.id.to_lowercase().contains(family) || m.name.to_lowercase().contains(family);
    let model = models.iter().filter(of).find(|m| m.provider == provider).or_else(|| models.iter().find(of))?;
    Some(model.full()).filter(|full| full != current)
}
