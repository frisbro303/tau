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

mod commands;
#[cfg(target_arch = "wasm32")]
mod guest;
mod items;

use std::collections::VecDeque;

use commands::Suggestion;
use serde_json::{Value, json};
use tau_protocol::{
    Command, Effect, Event, Fill, Frame, Grant, Heard, Key, Model, Node, Peer, Plugin, Request, Round, Scroll, Setup, Target, Text, Tone, When,
};

use items::{Item, Tool};

pub use tau_protocol::MAIN;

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

/// The tool that opens a file in the editor beside the chat.
const OPEN_EDITOR: &str = "open_editor";

fn setup() -> Setup {
    let open_editor = tau_protocol::Tool {
        name: OPEN_EDITOR.into(),
        description: "Open a file in an editor, a session of its own the user goes to with ⌥Tab, to read and write: a Typst \
                      document, say. What they type is saved to the file as they go, so read it again before you change it. Your own \
                      edits to it show up in the editor."
            .into(),
        schema: json!({
            "type": "object",
            "properties": { "path": { "type": "string", "description": "The file's full path. It's made if it isn't there." } },
            "required": ["path"],
        })
        .to_string(),
    };
    Setup { instructions: instructions(), offered: vec![open_editor], ..Setup::default() }
}

fn agent(command: Command) -> Effect {
    Effect::Agent(MAIN, command)
}

const IDLE_PLACEHOLDER: &str = "Ask tau… (Enter to send, / for commands)";
const WORKING_PLACEHOLDER: &str = "Steer tau… (Enter: at its next step · ⌥Enter: after this turn · ⌘Enter: now · Esc: stop)";

/// The prompt's field.
const PROMPT: &str = "prompt";

/// How many suggestions show at once.
const ROWS: usize = 12;

/// What happens to what's still queued when the turn ends.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AfterTurn {
    /// It's sent: the turn ended, or was interrupted to send now.
    Send,
    /// It goes back in the prompt: the user stopped the turn.
    GiveBack,
}

#[derive(Default)]
pub struct Chat {
    items: Vec<Item>,
    working: bool,
    /// The running turn's been told to stop, and what's to happen then.
    stopping: Option<AfterTurn>,
    /// What the user wrote while it works, not yet handed over.
    queued: Vec<String>,
    /// Follow-ups (⌥Enter): turns of their own, after this one, in order.
    followups: VecDeque<String>,
    model: String,
    /// The models the login can use: what `/model` takes.
    models: Vec<Model>,
    now: u64,
    turn_started: u64,
    jobs: usize,
    /// Tokens in the context, and written in all.
    usage: Option<(u64, u64)>,
    titled: bool,
    /// What's in the prompt, which of the commands it could be is picked, and whether their
    /// list was closed (Esc) since it changed.
    typed: String,
    suggested: usize,
    dismissed: bool,
    /// The layout as it was last given.
    layout: Option<Node>,
    /// The editors it owns, and their files; and what it's starting, in order.
    editors: Vec<(u64, String)>,
    starting: VecDeque<Starting>,
    /// The `mistakes` it owns: told what of its replies didn't typeset, it says what to learn.
    mistakes: Option<u64>,
    lessons: Option<String>,
    /// What's to go to the model with what's sent next: what didn't typeset, and the lessons
    /// if they've changed since they were told.
    untypeset: Vec<(String, String)>,
    lessons_told: bool,
    /// How many items it was opened with: what of those doesn't typeset was told before.
    loaded: usize,
}

/// An instance being started.
#[derive(Clone, PartialEq)]
enum Starting {
    Editor(String),
    Mistakes,
}

impl Plugin for Chat {
    fn name(&self) -> &str {
        "chat"
    }

    fn save(&self) -> Option<String> {
        self.items.iter().any(|item| matches!(item, Item::User(_) | Item::Reply(_))).then(|| {
            let items: Vec<Value> = self.items.iter().map(Item::save).collect();
            let mut saved = json!({ "usage": self.usage, "items": items });
            if !self.editors.is_empty() {
                saved["editors"] = json!(self.editors);
            }
            saved.to_string()
        })
    }

    fn handle(&mut self, event: Event, now: u64) -> Vec<Effect> {
        self.now = now;
        let mut out = vec![];
        match event {
            Event::Opened { saved } => {
                out.push(agent(Command::Create(setup())));
                self.starting.push_back(Starting::Mistakes);
                out.push(Effect::Start(Target::New("mistakes".into())));
                if let Some(saved) = saved {
                    self.load(&saved, &mut out);
                }
            }
            Event::Agent(MAIN, heard) => self.heard(heard, &mut out),
            Event::Agent(..) => {}
            Event::Entered { text, when, .. } => self.entered(text, when, &mut out),
            Event::Typed { text, .. } => (self.typed, self.suggested, self.dismissed) = (text, 0, false),
            Event::Key { key, .. } => self.key(key, &mut out),
            Event::Pressed(what) => self.pressed(&what, &mut out),
            Event::Plugins(report) => self.say(report, &mut out),
            Event::Message { from: Peer::Owner, body } => self.say(body, &mut out),
            Event::Message { from: Peer::Child(key), body } if self.mistakes == Some(key) => {
                let told: Value = serde_json::from_str(&body).unwrap_or_default();
                if let Some(lessons) = told["lessons"].as_str().filter(|lessons| self.lessons.as_deref() != Some(lessons)) {
                    (self.lessons, self.lessons_told) = (Some(lessons.into()), false);
                }
            }
            Event::Message { from: Peer::Child(key), body } => {
                if Request::from_body(&body) == Some(Request::Close) {
                    out.push(Effect::CloseSession(key));
                }
            }
            Event::Untypeset { block, text, why } if block as usize >= self.loaded && matches!(self.items.get(block as usize), Some(Item::Reply(_))) => {
                if let Some(mistakes) = self.mistakes {
                    out.push(Effect::Send { to: Peer::Child(mistakes), body: json!({ "failed": { "text": text, "why": why } }).to_string() });
                }
                self.untypeset.push((text, why));
            }
            Event::Started(key) => match self.starting.pop_front() {
                Some(Starting::Mistakes) => self.mistakes = Some(key),
                Some(Starting::Editor(path)) => {
                    out.extend([
                        Effect::Grant { to: key, grant: Grant::Files(path.clone()) },
                        Effect::Grant { to: key, grant: Grant::Models },
                        Effect::Send { to: Peer::Child(key), body: json!({ "open": path }).to_string() },
                        Effect::Present(key),
                    ]);
                    self.editors.push((key, path));
                    out.push(Effect::Save);
                }
                None => {}
            },
            Event::Ended(key) => self.editors.retain(|(editor, _)| *editor != key),
            Event::Failed(why) => self.push(Item::Error(why), &mut out),
            Event::Closing => {
                out.push(agent(Command::KillJobs));
                self.followups.clear();
                self.interrupt(AfterTurn::GiveBack, &mut out);
            }
            _ => {}
        }
        self.refresh(&mut out);
        out
    }
}

impl Chat {
    fn heard(&mut self, heard: Heard, out: &mut Vec<Effect>) {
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
                self.push(Item::Note(format!("Background job {id} finished ({ended}): {command}")), out);
                // Idle, the model hears of it now; working, at its next step.
                if !self.working {
                    self.start_turn(String::new(), out);
                }
            }
            Heard::Asks { call, name, input } if name == OPEN_EDITOR => {
                let input: Value = serde_json::from_str(&input).unwrap_or_default();
                match input["path"].as_str() {
                    Some(path) if path.starts_with('/') => {
                        let already = self.editors.iter().any(|(_, open)| open == path) || self.starting.contains(&Starting::Editor(path.into()));
                        let said = match already {
                            true => format!("{path} was open already, in an editor session of its own: the user goes to it with ⌥Tab."),
                            false => format!("{path} is open in an editor session of its own: the user goes to it with ⌥Tab."),
                        };
                        if !already {
                            self.starting.push_back(Starting::Editor(path.into()));
                            out.push(Effect::Start(Target::New("sezai".into())));
                        }
                        out.push(agent(Command::Return { call, result: Ok(said) }));
                    }
                    _ => out.push(agent(Command::Return { call, result: Err("`path` is to be a full path.".into()) })),
                }
            }
            Heard::Asks { call, .. } => out.push(agent(Command::Allow { call })),
            Heard::Text(text) => self.reply(text, out),
            Heard::Steered(said) => {
                for text in said {
                    if let Some(ix) = self.queued.iter().position(|q| *q == text) {
                        self.queued.remove(ix);
                    }
                    self.user(text, out);
                }
            }
            Heard::ToolCall { id, name, summary } => {
                self.push(Item::Tool(Tool { id, name, summary, output: None, diff: None, open: false, started: self.now, took: None }), out)
            }
            Heard::ToolResult { id, output, error } => {
                let now = self.now;
                self.change_tool(&id, out, |tool| (tool.output, tool.took) = (Some((output, error)), Some(now.saturating_sub(tool.started))));
            }
            Heard::Diff { id, diff } => self.change_tool(&id, out, |tool| tool.diff = Some(diff)),
            Heard::Described(description) => {
                self.titled = true;
                out.push(Effect::Describe(description));
                // The call isn't shown: what's said after it is still a paragraph of its own.
                if matches!(self.items.last(), Some(Item::Reply(_))) {
                    self.reply("\n\n".into(), out);
                }
            }
            Heard::Usage { context, written } => self.usage = Some((context, written)),
            Heard::Error(message) => self.push(Item::Error(message), out),
            Heard::Done { left } => self.turn_ended(left, out),
        }
    }

    fn load(&mut self, saved: &str, out: &mut Vec<Effect>) {
        let saved: Value = serde_json::from_str(saved).unwrap_or_default();
        self.items = saved["items"].as_array().into_iter().flatten().filter_map(Item::load).collect();
        self.usage = saved["usage"][0].as_u64().zip(saved["usage"][1].as_u64());
        self.editors = serde_json::from_value(saved["editors"].clone()).unwrap_or_default();
        self.titled = !self.items.is_empty();
        self.loaded = self.items.len();
        out.extend((0..self.items.len()).map(|ix| self.show(ix)));
    }

    fn show(&self, ix: usize) -> Effect {
        let item = &self.items[ix];
        let growing = match item {
            Item::Reply(_) => self.working && ix + 1 == self.items.len(),
            Item::Tool(tool) => tool.output.is_none(),
            _ => false,
        };
        Effect::Show { block: ix as u64, node: item.node(ix), growing }
    }

    fn push(&mut self, item: Item, out: &mut Vec<Effect>) {
        let replied = matches!(self.items.last(), Some(Item::Reply(_)));
        self.items.push(item);
        let last = self.items.len() - 1;
        if replied {
            out.push(self.show(last - 1));
        }
        out.push(self.show(last));
    }

    fn say(&mut self, note: String, out: &mut Vec<Effect>) {
        self.push(Item::Note(note), out);
        out.push(Effect::Scroll(Scroll::End));
    }

    /// The commands what's typed could be. Working, what's typed steers.
    fn suggestions(&self) -> Vec<Suggestion> {
        if self.working || self.dismissed { vec![] } else { commands::suggestions(&self.typed, &self.models) }
    }

    fn set_field(&mut self, text: String, out: &mut Vec<Effect>) {
        (self.typed, self.suggested, self.dismissed) = (text.clone(), 0, false);
        out.push(Effect::SetField { id: PROMPT.into(), text });
    }

    /// What's typed becomes the picked suggestion.
    fn complete(&mut self, out: &mut Vec<Effect>) -> Option<Suggestion> {
        let picked = self.suggestions().into_iter().nth(self.suggested)?;
        self.set_field(picked.text.clone(), out);
        Some(picked)
    }

    fn key(&mut self, key: Key, out: &mut Vec<Effect>) {
        let count = self.suggestions().len();
        match key {
            Key::Escape if count > 0 => self.dismissed = true,
            Key::Escape => self.interrupt(AfterTurn::GiveBack, out),
            Key::Tab => drop(self.complete(out)),
            Key::Up | Key::Down if count > 0 => {
                let by = if key == Key::Down { 1 } else { -1 };
                self.suggested = (self.suggested as isize + by).rem_euclid(count as isize) as usize;
            }
            Key::FastUp | Key::FastDown if count > 0 => {
                let by = if key == Key::FastDown { ROWS as isize / 2 } else { -(ROWS as isize) / 2 };
                self.suggested = self.suggested.saturating_add_signed(by).min(count - 1);
            }
            Key::Up => out.push(Effect::Scroll(Scroll::Up)),
            Key::Down => out.push(Effect::Scroll(Scroll::Down)),
            Key::FastUp => out.push(Effect::Scroll(Scroll::PageUp)),
            Key::FastDown => out.push(Effect::Scroll(Scroll::PageDown)),
            _ => {}
        }
    }

    /// Enter: a command half typed is completed, and run if that's all it needs; else what's
    /// typed is sent.
    fn entered(&mut self, mut text: String, when: When, out: &mut Vec<Effect>) {
        if let Some(picked) = self.suggestions().into_iter().nth(self.suggested)
            && picked.text.trim() != self.typed.trim()
        {
            self.complete(out);
            if !picked.complete {
                return;
            }
            text = picked.text;
        }
        self.set_field(String::new(), out);
        self.submit(text.trim().to_string(), when, out);
    }

    fn user(&mut self, text: String, out: &mut Vec<Effect>) {
        if !self.titled {
            self.titled = true;
            out.push(Effect::Describe(text.lines().next().unwrap_or_default().chars().take(60).collect()));
        }
        self.push(Item::User(text), out);
    }

    fn reply(&mut self, more: String, out: &mut Vec<Effect>) {
        let block = self.items.len().saturating_sub(1) as u64;
        match self.items.last_mut() {
            Some(Item::Reply(text)) => {
                text.push_str(&more);
                out.push(Effect::Append { block, text: more });
            }
            _ => self.push(Item::Reply(more), out),
        }
    }

    fn change_tool(&mut self, id: &str, out: &mut Vec<Effect>, change: impl FnOnce(&mut Tool)) {
        let found = self.items.iter().rposition(|item| matches!(item, Item::Tool(tool) if tool.id == id));
        if let Some(ix) = found
            && let Item::Tool(tool) = &mut self.items[ix]
        {
            change(tool);
            out.push(self.show(ix));
        }
    }

    fn pressed(&mut self, what: &str, out: &mut Vec<Effect>) {
        let (what, ix) = what.split_once(':').unwrap_or((what, ""));
        match (what, ix.parse::<usize>().ok()) {
            ("toggle", Some(ix)) => {
                if let Some(Item::Tool(tool)) = self.items.get_mut(ix) {
                    tool.open = !tool.open;
                    out.push(self.show(ix));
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
            ("unsteer", Some(ix)) => out.extend(self.queued.get(ix).map(|text| agent(Command::Withdraw(text.clone())))),
            ("drop", Some(ix)) => drop(self.followups.remove(ix)),
            ("suggest", Some(ix)) => {
                self.suggested = ix;
                self.complete(out);
            }
            _ => {}
        }
    }

    fn refresh(&mut self, out: &mut Vec<Effect>) {
        let layout = self.layout();
        if self.layout.as_ref() != Some(&layout) {
            self.layout = Some(layout.clone());
            out.push(Effect::Layout(layout));
        }
    }

    /// The conversation; under it what's waiting, the commands what's typed could be, and the
    /// prompt; and a status bar.
    fn layout(&self) -> Node {
        // The mathematical tau, as on the icon.
        let empty = Node::Text(Text { text: "\u{1D70F}".into(), tone: Some(Tone::Dim), size: Some(44), ..Text::default() });
        let suggestions = self.suggestions();
        let from = self.suggested.saturating_sub(ROWS - 1);
        let rows = suggestions.into_iter().enumerate().skip(from).take(ROWS).map(|(ix, suggestion)| {
            let picked = ix == self.suggested;
            let label =
                Node::Text(Text { text: suggestion.label, tone: Some(if picked { Tone::Foreground } else { Tone::Accent }), small: true, ..Text::default() });
            let about = Node::Text(Text { text: suggestion.about, tone: Some(Tone::Muted), small: true, grow: true, ..Text::default() });
            let label = Node::Frame(Frame { children: vec![label], mono: true, ..Frame::default() });
            let row = Node::Row { children: vec![label, about], gap: 12, center: true };
            Node::Frame(Frame {
                children: vec![row],
                fill: picked.then_some(Fill::User),
                pad: (8, 3),
                round: Round::Small,
                press: Some(format!("suggest:{ix}")),
                ..Frame::default()
            })
        });
        let placeholder = if self.working { WORKING_PLACEHOLDER } else { IDLE_PLACEHOLDER };
        let mut footer = self.waiting();
        footer.extend(rows);
        footer.push(Node::Field { id: PROMPT.into(), placeholder: placeholder.into() });
        let rule = Some(if self.working { Tone::Accent } else { Tone::Border });
        let footer = Node::Frame(Frame { children: footer, fill: Some(Fill::Surface), pad: (16, 12), gap: 8, rule, ..Frame::default() });
        let bar = Node::Row { children: vec![Node::Beside, Node::Text(Text { grow: true, ..Text::default() }), self.status()], gap: 12, center: true };
        let bar = Node::Frame(Frame { children: vec![bar], fill: Some(Fill::Surface), pad: (16, 4), ..Frame::default() });
        Node::Column(vec![Node::Blocks { empty: Some(Box::new(empty)) }, footer, bar])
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

    fn submit(&mut self, text: String, when: When, out: &mut Vec<Effect>) {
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
        match commands::parse(&text) {
            Some((name, arg)) => self.run_command(name, arg, out),
            None => self.start_turn(text, out),
        }
    }

    fn steer(&mut self, text: String, out: &mut Vec<Effect>) {
        out.push(agent(Command::Steer(text.clone())));
        self.queued.push(text);
    }

    fn interrupt(&mut self, after: AfterTurn, out: &mut Vec<Effect>) {
        if self.working {
            self.stopping = Some(after);
            out.push(agent(Command::Cancel));
        }
    }

    fn run_command(&mut self, name: &str, arg: String, out: &mut Vec<Effect>) {
        match name {
            "clear" => {
                out.extend([agent(Command::Clear), Effect::Clear]);
                self.items.clear();
                (self.usage, self.titled) = (None, false);
                self.say("Started over.".into(), out);
            }
            "resume" => out.push(Effect::Send { to: Peer::Owner, body: Request::Find.body() }),
            "copy" => match self.items.iter().rev().find_map(|item| if let Item::Reply(text) = item { Some(text.clone()) } else { None }) {
                Some(text) => {
                    out.push(Effect::Copy(text));
                    self.say("Copied the last reply's source.".into(), out);
                }
                None => self.say("There's no reply to copy yet.".into(), out),
            },
            "jobs" => out.push(agent(Command::Jobs)),
            "plugins" => out.push(Effect::ListPlugins),
            "model" if arg.is_empty() => {
                let others: Vec<String> = self.models.iter().map(Model::full).collect();
                self.say(format!("The model is {}. There are: {}.", self.model, others.join(", ")), out);
            }
            "model" => out.push(agent(Command::SetModel(arg))),
            _ => {}
        }
    }

    /// A turn with `prompt` (empty: only what's in the inbox, a job's end, say).
    fn start_turn(&mut self, prompt: String, out: &mut Vec<Effect>) {
        (self.working, self.stopping, self.turn_started) = (true, None, self.now);
        // What the user sends is shown; what comes of it, they scroll to.
        if !prompt.is_empty() {
            self.user(prompt.clone(), out);
            out.push(Effect::Scroll(Scroll::End));
        }
        let told = self.told_with(prompt);
        out.push(agent(Command::Run(told)));
    }

    /// `prompt`, and what the model's to know with it: what of its last replies didn't
    /// typeset, and the lessons from all that didn't, if they're new to it.
    fn told_with(&mut self, prompt: String) -> String {
        let mut told = prompt;
        if !self.untypeset.is_empty() {
            told.push_str("\n\n<typst-failed>\nThese parts of your replies didn't typeset; the user saw their source instead:");
            for (text, why) in self.untypeset.drain(..) {
                told.push_str(&format!("\n- {why}: {}", text.trim()));
            }
            told.push_str("\n</typst-failed>");
        }
        if let Some(lessons) = self.lessons.as_ref().filter(|_| !self.lessons_told) {
            told.push_str(&format!("\n\n<typst-lessons>\n{lessons}\n</typst-lessons>"));
            self.lessons_told = true;
        }
        told
    }

    fn turn_ended(&mut self, left: Vec<String>, out: &mut Vec<Effect>) {
        let stopped = self.stopping.take();
        self.working = false;
        self.queued.clear();
        if let Some(ix) = self.items.len().checked_sub(1)
            && matches!(self.items[ix], Item::Reply(_))
        {
            out.push(self.show(ix));
        }
        if stopped == Some(AfterTurn::GiveBack) {
            self.push(Item::Note("Stopped.".into()), out);
            // Everything waiting goes back in the prompt, steers and follow-ups alike.
            let waiting: Vec<String> = left.into_iter().chain(self.followups.drain(..)).collect();
            if !waiting.is_empty() {
                let back = waiting.into_iter().chain((!self.typed.is_empty()).then(|| self.typed.clone())).collect::<Vec<_>>().join(" ");
                self.set_field(back, out);
            }
            out.extend([Effect::Save, Effect::YourTurn]);
            return;
        }
        if stopped.is_some() {
            self.push(Item::Note("Interrupted.".into()), out);
        }
        // Before the next turn takes the agent.
        out.push(Effect::Save);
        // What steered and wasn't handed over goes first; then the next follow-up.
        let next = if left.is_empty() { self.followups.pop_front() } else { Some(left.join("\n\n")) };
        match next {
            Some(prompt) => self.start_turn(prompt, out),
            None => out.push(Effect::YourTurn),
        }
    }
}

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
    use super::*;

    fn send(chat: &mut Chat, text: &str, when: When) -> Vec<Effect> {
        chat.handle(Event::Entered { field: PROMPT.into(), text: text.into(), when }, 0)
    }

    fn hear(chat: &mut Chat, heard: Heard, now: u64) -> Vec<Effect> {
        chat.handle(Event::Agent(MAIN, heard), now)
    }

    fn started(effects: &[Effect]) -> Option<&str> {
        effects.iter().find_map(|e| if let Effect::Agent(MAIN, Command::Run(prompt)) = e { Some(prompt.as_str()) } else { None })
    }

    fn done(chat: &mut Chat, left: &[&str]) -> Vec<Effect> {
        hear(chat, Heard::Done { left: left.iter().map(|s| s.to_string()).collect() }, 0)
    }

    fn shown(effects: &[Effect]) -> String {
        format!("{:?}", effects.iter().filter(|e| matches!(e, Effect::Show { .. })).collect::<Vec<_>>())
    }

    #[test]
    fn what_is_typed_while_working_waits_its_turn() {
        let mut chat = Chat::default();
        assert_eq!(started(&send(&mut chat, "go", When::Next)), Some("go"));
        assert!(send(&mut chat, "also this", When::Next).contains(&agent(Command::Steer("also this".into()))));
        send(&mut chat, "then that", When::Later);
        let ended = done(&mut chat, &["also this"]);
        assert_eq!(started(&ended), Some("also this"), "what wasn't handed over goes first");
        assert!(ended.iter().position(|e| *e == Effect::Save) < ended.iter().position(|e| matches!(e, Effect::Agent(_, Command::Run(_)))));
        assert_eq!(started(&done(&mut chat, &[])), Some("then that"));
        let ended = done(&mut chat, &[]);
        assert_eq!(started(&ended), None);
        assert!(ended.contains(&Effect::YourTurn));
    }

    #[test]
    fn stopping_gives_everything_back() {
        let mut chat = Chat::default();
        send(&mut chat, "go", When::Next);
        send(&mut chat, "one", When::Next);
        send(&mut chat, "two", When::Later);
        assert_eq!(chat.handle(Event::Key { field: Some(PROMPT.into()), key: Key::Escape }, 0)[0], agent(Command::Cancel));
        let ended = done(&mut chat, &["one"]);
        assert!(ended.contains(&Effect::SetField { id: PROMPT.into(), text: "one two".into() }));
        assert!(chat.waiting().is_empty());
        assert_eq!(started(&ended), None);
    }

    #[test]
    fn sending_now_interrupts_before_it_steers() {
        let mut chat = Chat::default();
        send(&mut chat, "go", When::Next);
        let now = send(&mut chat, "instead", When::Now);
        let told: Vec<&Effect> = now.iter().filter(|e| matches!(e, Effect::Agent(..))).collect();
        assert_eq!(told, [&agent(Command::Cancel), &agent(Command::Steer("instead".into()))]);
        let ended = done(&mut chat, &["instead"]);
        assert!(shown(&ended).contains("Interrupted."));
        assert_eq!(started(&ended), Some("instead"));
    }

    #[test]
    fn commands_are_for_when_it_is_idle() {
        let mut chat = Chat::default();
        assert!(send(&mut chat, "/resume", When::Next).contains(&Effect::Send { to: Peer::Owner, body: Request::Find.body() }));
        chat.handle(Event::Typed { field: PROMPT.into(), text: "/".into() }, 0);
        assert!(!chat.suggestions().is_empty());
        let completed = send(&mut chat, "/", When::Next);
        assert!(completed.contains(&Effect::SetField { id: PROMPT.into(), text: "/clear".into() }), "Enter takes the one picked");
        chat.handle(Event::Typed { field: PROMPT.into(), text: String::new() }, 0);
        send(&mut chat, "go", When::Next);
        chat.handle(Event::Typed { field: PROMPT.into(), text: "/".into() }, 0);
        assert!(chat.suggestions().is_empty());
        assert!(send(&mut chat, "/resume", When::Next).contains(&agent(Command::Steer("/resume".into()))));
    }

    #[test]
    fn a_saved_conversation_comes_back_as_it_was() {
        let saved = json!({ "usage": [10, 5], "items": [
            { "user": "fix it\nplease" },
            { "assistant": "*done*" },
            { "tool": "bash", "id": "1", "summary": "ls", "output": ["a", true], "diff": "@@ -1 +1 @@\n-a\n+b\n", "took_ms": 1500 },
            { "error": "no" },
            { "note": "Stopped." },
        ] });
        let mut chat = Chat::default();
        let effects = chat.handle(Event::Opened { saved: Some(saved.to_string()) }, 0);
        assert_eq!(effects.iter().filter(|e| matches!(e, Effect::Show { .. })).count(), 5);
        assert_eq!(serde_json::from_str::<Value>(&chat.save().unwrap()).unwrap(), saved);
        assert_eq!(Chat::default().save(), None, "nothing said: nothing to save");
    }

    #[test]
    fn what_didnt_typeset_is_learned_from_and_told_the_model_with_what_is_sent_next() {
        let mut chat = Chat::default();
        let opened = chat.handle(Event::Opened { saved: None }, 0);
        assert!(opened.contains(&Effect::Start(Target::New("mistakes".into()))));
        chat.handle(Event::Started(1), 0);
        send(&mut chat, "price?", When::Next);
        hear(&mut chat, Heard::Text("It costs $5.".into()), 0);
        done(&mut chat, &[]);
        let reply = chat.items.iter().position(|item| matches!(item, Item::Reply(_))).unwrap() as u64;
        let failed = chat.handle(Event::Untypeset { block: reply, text: "It costs $5.".into(), why: "unclosed delimiter".into() }, 0);
        assert!(failed.iter().any(|e| matches!(e, Effect::Send { to: Peer::Child(1), body } if body.contains("unclosed delimiter"))));
        chat.handle(Event::Message { from: Peer::Child(1), body: json!({ "lessons": "escape $" }).to_string() }, 0);
        let next = send(&mut chat, "and in euros?", When::Next);
        let told = started(&next).unwrap();
        assert!(told.starts_with("and in euros?") && told.contains("unclosed delimiter: It costs $5.") && told.contains("escape $"), "{told}");
        assert!(shown(&next).contains("and in euros?") && !shown(&next).contains("typst-failed"), "the user sees what they sent");
        done(&mut chat, &[]);
        let after = started(&send(&mut chat, "thanks", When::Next)).unwrap().to_string();
        assert_eq!(after, "thanks", "told once");
        let mut again = Chat::default();
        again.handle(Event::Opened { saved: chat.save() }, 0);
        again.handle(Event::Started(1), 0);
        let reopened = again.handle(Event::Untypeset { block: reply, text: "It costs $5.".into(), why: "unclosed delimiter".into() }, 0);
        assert!(!reopened.iter().any(|e| matches!(e, Effect::Send { .. })), "a reply from before isn't told again");
    }

    #[test]
    fn the_agent_opens_a_file_in_an_editor_session() {
        let mut chat = Chat::default();
        send(&mut chat, "write", When::Next);
        let ask = |path: &str| Heard::Asks { call: "c".into(), name: OPEN_EDITOR.into(), input: json!({ "path": path }).to_string() };
        assert!(matches!(&hear(&mut chat, ask("notes.typ"), 0)[..], [Effect::Agent(MAIN, Command::Return { result: Err(_), .. }), ..]));
        let opened = hear(&mut chat, ask("/d/a.typ"), 0);
        assert!(opened.contains(&Effect::Start(Target::New("sezai".into()))));
        assert!(opened.iter().any(|e| matches!(e, Effect::Agent(MAIN, Command::Return { result: Ok(_), .. }))));
        let started = chat.handle(Event::Started(3), 0);
        for asked in [
            Effect::Grant { to: 3, grant: Grant::Files("/d/a.typ".into()) },
            Effect::Grant { to: 3, grant: Grant::Models },
            Effect::Send { to: Peer::Child(3), body: json!({ "open": "/d/a.typ" }).to_string() },
            Effect::Present(3),
        ] {
            assert!(started.contains(&asked), "{asked:?}");
        }
        let again = hear(&mut chat, ask("/d/a.typ"), 0);
        assert!(!again.iter().any(|e| matches!(e, Effect::Start(_))), "open already");
        assert!(again.iter().any(|e| matches!(e, Effect::Agent(MAIN, Command::Return { result: Ok(said), .. }) if said.contains("was open already"))));
        assert_eq!(serde_json::from_str::<Value>(&chat.save().unwrap()).unwrap()["editors"], json!([[3, "/d/a.typ"]]));
        assert!(chat.handle(Event::Message { from: Peer::Child(3), body: Request::Close.body() }, 0).contains(&Effect::CloseSession(3)));
        chat.handle(Event::Ended(3), 0);
        assert!(hear(&mut chat, ask("/d/a.typ"), 0).contains(&Effect::Start(Target::New("sezai".into()))), "closed, it's opened anew");
    }

    #[test]
    fn a_tool_shows_its_clock_and_unfolds_when_pressed() {
        let mut chat = Chat::default();
        send(&mut chat, "go", When::Next);
        let call = hear(&mut chat, Heard::ToolCall { id: "t".into(), name: "bash".into(), summary: "seq 20".into() }, 1000);
        assert!(shown(&call).contains("Since"));
        let output = (1..=20).map(|n| n.to_string()).collect::<Vec<_>>().join("\n");
        let result = hear(&mut chat, Heard::ToolResult { id: "t".into(), output, error: false }, 3500);
        assert!(shown(&result).contains("2.5s") && shown(&result).contains("12 more lines"));
        let open = chat.handle(Event::Pressed("toggle:1".into()), 4000);
        assert!(!shown(&open).contains("more lines"));
    }

    #[test]
    fn a_reply_grows_until_something_follows_it() {
        let mut chat = Chat::default();
        send(&mut chat, "go", When::Next);
        assert!(shown(&hear(&mut chat, Heard::Text("Hel".into()), 0)).contains("growing: true"));
        assert_eq!(hear(&mut chat, Heard::Text("lo".into()), 0), [Effect::Append { block: 1, text: "lo".into() }]);
        assert!(shown(&done(&mut chat, &[])).contains("growing: false"));
    }
}
