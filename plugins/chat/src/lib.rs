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
//! It's a session: what it shows is its own, and the rest is done by those it owns, each with
//! only what it's given: its agent (`agent`: the models and tau's tools), what it learns from
//! replies that didn't typeset (`mistakes`), and the files its agent opens (`editors`: files,
//! models, and the window). It's the way between them: tools offered its agent go to it, and
//! its calls to them back; what they say the model's to know goes to the agent; what didn't
//! typeset goes to all of them.

mod commands;
#[cfg(target_arch = "wasm32")]
mod guest;
mod items;

use std::collections::VecDeque;

use commands::Suggestion;
use serde_json::{Value, json};
use tau_protocol::{Command, Effect, Event, Fill, Frame, Grant, Heard, Key, Message, Model, Node, Open, Peer, Plugin, Round, Scroll, Target, Text, Tone, When};

use items::{Item, Tool};

/// Those it starts, in order (the agent first, to take up a conversation saved from before it
/// was one it owns), and what each is given.
fn helpers() -> [(&'static str, Vec<Grant>); 3] {
    [
        ("agent", vec![Grant::Models, Grant::Tools]),
        ("mistakes", vec![]),
        ("editors", vec![Grant::Files("/".into()), Grant::Models, Grant::Window]),
    ]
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
    /// Those it owns; the tools offered its agent, and who offered them; and what's for the
    /// agent before it's there.
    owned: Vec<Open>,
    offers: Vec<(String, u64)>,
    for_agent: Vec<Message>,
    /// How many items it was opened with: what of those doesn't typeset was told before.
    loaded: usize,
}

impl Plugin for Chat {
    fn name(&self) -> &str {
        "chat"
    }

    fn save(&self) -> Option<String> {
        self.items.iter().any(|item| matches!(item, Item::User(_) | Item::Reply(_))).then(|| {
            let items: Vec<Value> = self.items.iter().map(Item::save).collect();
            json!({ "usage": self.usage, "items": items }).to_string()
        })
    }

    fn handle(&mut self, event: Event, now: u64) -> Vec<Effect> {
        self.now = now;
        let mut out = vec![];
        match event {
            Event::Opened { saved } => {
                for (plugin, _) in helpers() {
                    if self.owned_of(plugin).is_none() {
                        out.push(Effect::Start(Target::New(plugin.into())));
                    }
                }
                if let Some(saved) = saved {
                    self.load(&saved, &mut out);
                }
            }
            Event::Open(owned) => self.owned = owned,
            Event::Entered { text, when, .. } => self.entered(text, when, &mut out),
            Event::Typed { text, .. } => (self.typed, self.suggested, self.dismissed) = (text, 0, false),
            Event::Key { key, .. } => self.key(key, &mut out),
            Event::Pressed(what) => self.pressed(&what, &mut out),
            Event::Plugins(report) => self.say(report, &mut out),
            Event::Message { from: Peer::Owner, body: Message::Text(said) } => self.say(said, &mut out),
            Event::Message { from: Peer::Child(key), body } => self.from_owned(key, body, &mut out),
            Event::Untypeset { block, text, why } if block as usize >= self.loaded && matches!(self.items.get(block as usize), Some(Item::Reply(_))) => {
                for owned in &self.owned {
                    out.push(Effect::Send { to: Peer::Child(owned.key), body: Message::Untypeset { text: text.clone(), why: why.clone() } });
                }
            }
            Event::Started(key) => {
                let plugin = self.owned.iter().find(|owned| owned.key == key).map(|owned| owned.plugin.clone());
                let given = helpers().into_iter().find(|(helper, _)| plugin.as_deref() == Some(*helper)).map(|(_, given)| given);
                out.extend(given.into_iter().flatten().map(|grant| Effect::Grant { to: key, grant }));
                self.to_agent_waiting(&mut out);
            }
            Event::Ended(key) => self.offers.retain(|(_, by)| *by != key),
            Event::Failed(why) => self.push(Item::Error(why), &mut out),
            Event::Closing => {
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
    fn owned_of(&self, plugin: &str) -> Option<u64> {
        self.owned.iter().find(|owned| owned.plugin == plugin).map(|owned| owned.key)
    }

    /// `body` to its agent: now, or once it's there and given its part.
    fn to_agent(&mut self, body: Message, out: &mut Vec<Effect>) {
        match self.owned_of("agent") {
            Some(key) => out.push(Effect::Send { to: Peer::Child(key), body }),
            None => self.for_agent.push(body),
        }
    }

    fn agent(&mut self, command: Command, out: &mut Vec<Effect>) {
        self.to_agent(Message::Command(command), out);
    }

    fn to_agent_waiting(&mut self, out: &mut Vec<Effect>) {
        if self.owned_of("agent").is_some() {
            for body in std::mem::take(&mut self.for_agent) {
                self.to_agent(body, out);
            }
        }
    }

    /// What one it owns says: its agent what it heard, the others what they've to tell it.
    fn from_owned(&mut self, key: u64, body: Message, out: &mut Vec<Effect>) {
        match body {
            Message::Heard(heard) if Some(key) == self.owned_of("agent") => self.heard(heard, out),
            Message::Offer(tool) => {
                self.offers.retain(|(name, _)| *name != tool.name);
                self.offers.push((tool.name.clone(), key));
                self.to_agent(Message::Offer(tool), out);
            }
            Message::Context { .. } => self.to_agent(body, out),
            Message::Answer { call, result } => self.agent(Command::Return { call, result }, out),
            Message::Close => out.push(Effect::CloseSession(key)),
            Message::Text(said) => self.say(said, out),
            _ => {}
        }
    }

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
            Heard::Asks { call, name, input } => match self.offers.iter().find(|(offered, _)| *offered == name) {
                Some(&(_, by)) => out.push(Effect::Send { to: Peer::Child(by), body: Message::Call { call, name, input } }),
                None => self.agent(Command::Refuse { call, why: format!("nothing here answers `{name}`") }, out),
            },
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
            ("unsteer", Some(ix)) => {
                if let Some(text) = self.queued.get(ix).cloned() {
                    self.agent(Command::Withdraw(text), out);
                }
            }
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
                Node::Text(Text { text: suggestion.label, tone: Some(if picked { Tone::Foreground } else { Tone::Accent }), small: true, grow: true, ..Text::default() });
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
        let bar = Node::Row { children: vec![Node::Beside, Node::Space, self.status()], gap: 12, center: true };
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
        self.agent(Command::Steer(text.clone()), out);
        self.queued.push(text);
    }

    fn interrupt(&mut self, after: AfterTurn, out: &mut Vec<Effect>) {
        if self.working {
            self.stopping = Some(after);
            self.agent(Command::Cancel, out);
        }
    }

    fn run_command(&mut self, name: &str, arg: String, out: &mut Vec<Effect>) {
        match name {
            "clear" => {
                self.agent(Command::Clear, out);
                out.push(Effect::Clear);
                self.items.clear();
                (self.usage, self.titled) = (None, false);
                self.say("Started over.".into(), out);
            }
            "resume" => out.push(Effect::Send { to: Peer::Owner, body: Message::Find }),
            "relaunch" => out.push(Effect::Send { to: Peer::Owner, body: Message::Relaunch }),
            "reload" => out.push(Effect::Send { to: Peer::Owner, body: Message::ReloadPlugins }),
            "copy" => match self.items.iter().rev().find_map(|item| if let Item::Reply(text) = item { Some(text.clone()) } else { None }) {
                Some(text) => {
                    out.push(Effect::Copy(text));
                    self.say("Copied the last reply's source.".into(), out);
                }
                None => self.say("There's no reply to copy yet.".into(), out),
            },
            "jobs" => self.agent(Command::Jobs, out),
            "plugins" => out.push(Effect::ListPlugins),
            "model" if arg.is_empty() => {
                let others: Vec<String> = self.models.iter().map(Model::full).collect();
                self.say(format!("The model is {}. There are: {}.", self.model, others.join(", ")), out);
            }
            "model" => self.agent(Command::SetModel(arg), out),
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
        self.agent(Command::Run(prompt), out);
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

    /// A chat whose agent, mistakes and editors are 0, 1 and 2.
    fn with_owned() -> Chat {
        let mut chat = Chat::default();
        let open = |key, plugin: &str| Open { key, plugin: plugin.into(), ..Open::default() };
        chat.handle(Event::Open(vec![open(0, "agent"), open(1, "mistakes"), open(2, "editors")]), 0);
        chat
    }

    fn agent(command: Command) -> Effect {
        Effect::Send { to: Peer::Child(0), body: Message::Command(command) }
    }

    fn from(chat: &mut Chat, key: u64, body: Message) -> Vec<Effect> {
        chat.handle(Event::Message { from: Peer::Child(key), body }, 0)
    }

    fn send(chat: &mut Chat, text: &str, when: When) -> Vec<Effect> {
        chat.handle(Event::Entered { field: PROMPT.into(), text: text.into(), when }, 0)
    }

    fn hear(chat: &mut Chat, heard: Heard, now: u64) -> Vec<Effect> {
        chat.handle(Event::Message { from: Peer::Child(0), body: Message::Heard(heard) }, now)
    }

    fn started(effects: &[Effect]) -> Option<&str> {
        effects.iter().find_map(|e| if let Effect::Send { body: Message::Command(Command::Run(prompt)), .. } = e { Some(prompt.as_str()) } else { None })
    }

    fn done(chat: &mut Chat, left: &[&str]) -> Vec<Effect> {
        hear(chat, Heard::Done { left: left.iter().map(|s| s.to_string()).collect() }, 0)
    }

    fn shown(effects: &[Effect]) -> String {
        format!("{:?}", effects.iter().filter(|e| matches!(e, Effect::Show { .. })).collect::<Vec<_>>())
    }

    #[test]
    fn what_is_typed_while_working_waits_its_turn() {
        let mut chat = with_owned();
        assert_eq!(started(&send(&mut chat, "go", When::Next)), Some("go"));
        assert!(send(&mut chat, "also this", When::Next).contains(&agent(Command::Steer("also this".into()))));
        send(&mut chat, "then that", When::Later);
        let ended = done(&mut chat, &["also this"]);
        assert_eq!(started(&ended), Some("also this"), "what wasn't handed over goes first");
        assert!(ended.iter().position(|e| *e == Effect::Save) < ended.iter().position(|e| matches!(e, Effect::Send { body: Message::Command(Command::Run(_)), .. })));
        assert_eq!(started(&done(&mut chat, &[])), Some("then that"));
        let ended = done(&mut chat, &[]);
        assert_eq!(started(&ended), None);
        assert!(ended.contains(&Effect::YourTurn));
    }

    #[test]
    fn stopping_gives_everything_back() {
        let mut chat = with_owned();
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
        let mut chat = with_owned();
        send(&mut chat, "go", When::Next);
        let now = send(&mut chat, "instead", When::Now);
        let told: Vec<&Effect> = now.iter().filter(|e| matches!(e, Effect::Send { body: Message::Command(_), .. })).collect();
        assert_eq!(told, [&agent(Command::Cancel), &agent(Command::Steer("instead".into()))]);
        let ended = done(&mut chat, &["instead"]);
        assert!(shown(&ended).contains("Interrupted."));
        assert_eq!(started(&ended), Some("instead"));
    }

    #[test]
    fn commands_are_for_when_it_is_idle() {
        let mut chat = with_owned();
        assert!(send(&mut chat, "/resume", When::Next).contains(&Effect::Send { to: Peer::Owner, body: Message::Find }));
        assert!(send(&mut chat, "/relaunch", When::Next).contains(&Effect::Send { to: Peer::Owner, body: Message::Relaunch }));
        assert!(send(&mut chat, "/reload", When::Next).contains(&Effect::Send { to: Peer::Owner, body: Message::ReloadPlugins }));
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
        let mut chat = with_owned();
        let effects = chat.handle(Event::Opened { saved: Some(saved.to_string()) }, 0);
        assert_eq!(effects.iter().filter(|e| matches!(e, Effect::Show { .. })).count(), 5);
        assert_eq!(serde_json::from_str::<Value>(&chat.save().unwrap()).unwrap(), saved);
        assert_eq!(with_owned().save(), None, "nothing said: nothing to save");
    }

    #[test]
    fn it_starts_what_it_owns_and_gives_each_its_part() {
        let mut chat = Chat::default();
        let opened = chat.handle(Event::Opened { saved: None }, 0);
        let started: Vec<&Effect> = opened.iter().filter(|e| matches!(e, Effect::Start(_))).collect();
        let new = |plugin: &str| Effect::Start(Target::New(plugin.into()));
        assert_eq!(started, [&new("agent"), &new("mistakes"), &new("editors")], "the agent first");
        let early = send(&mut chat, "hi", When::Next);
        assert!(!early.iter().any(|e| matches!(e, Effect::Send { .. })), "the agent isn't there yet");
        chat.handle(Event::Open(vec![Open { key: 5, plugin: "agent".into(), ..Open::default() }]), 0);
        let given = chat.handle(Event::Started(5), 0);
        assert!(given.contains(&Effect::Grant { to: 5, grant: Grant::Models }) && given.contains(&Effect::Grant { to: 5, grant: Grant::Tools }));
        assert!(given.contains(&Effect::Send { to: Peer::Child(5), body: Message::Command(Command::Run("hi".into())) }), "what waited for it");
        let mut restored = Chat::default();
        restored.handle(Event::Open(vec![Open { key: 0, plugin: "agent".into(), ..Open::default() }]), 0);
        let opened = restored.handle(Event::Opened { saved: None }, 0);
        assert!(!opened.contains(&new("agent")) && opened.contains(&new("editors")), "what it owns, saved, is there");
    }

    #[test]
    fn what_didnt_typeset_goes_to_all_it_owns_and_what_they_say_to_the_agent() {
        let mut chat = with_owned();
        send(&mut chat, "price?", When::Next);
        hear(&mut chat, Heard::Text("It costs $5.".into()), 0);
        done(&mut chat, &[]);
        let reply = chat.items.iter().position(|item| matches!(item, Item::Reply(_))).unwrap() as u64;
        let failed = chat.handle(Event::Untypeset { block: reply, text: "It costs $5.".into(), why: "unclosed delimiter".into() }, 0);
        let told = Message::Untypeset { text: "It costs $5.".into(), why: "unclosed delimiter".into() };
        for key in 0..3 {
            assert!(failed.contains(&Effect::Send { to: Peer::Child(key), body: told.clone() }));
        }
        let context = Message::Context { tag: "typst-lessons".into(), about: String::new(), text: "escape $".into(), alone: true };
        assert_eq!(from(&mut chat, 1, context.clone()), [Effect::Send { to: Peer::Child(0), body: context }]);
        let mut again = with_owned();
        again.handle(Event::Opened { saved: chat.save() }, 0);
        let reopened = again.handle(Event::Untypeset { block: reply, text: "It costs $5.".into(), why: "unclosed delimiter".into() }, 0);
        assert!(!reopened.iter().any(|e| matches!(e, Effect::Send { .. })), "a reply from before isn't told again");
    }

    #[test]
    fn a_tool_offered_is_called_on_who_offered_it() {
        let mut chat = with_owned();
        let tool = tau_protocol::Tool { name: "open_editor".into(), description: String::new(), schema: "{}".into() };
        assert!(from(&mut chat, 2, Message::Offer(tool.clone())).contains(&Effect::Send { to: Peer::Child(0), body: Message::Offer(tool) }));
        send(&mut chat, "write", When::Next);
        let asks = |name: &str| Heard::Asks { call: "c".into(), name: name.into(), input: "{}".into() };
        let call = Message::Call { call: "c".into(), name: "open_editor".into(), input: "{}".into() };
        assert!(hear(&mut chat, asks("open_editor"), 0).contains(&Effect::Send { to: Peer::Child(2), body: call }));
        let answered = from(&mut chat, 2, Message::Answer { call: "c".into(), result: Ok("open".into()) });
        assert!(answered.contains(&agent(Command::Return { call: "c".into(), result: Ok("open".into()) })));
        assert!(matches!(&hear(&mut chat, asks("else"), 0)[..], [Effect::Send { body: Message::Command(Command::Refuse { .. }), .. }, ..]));
        chat.handle(Event::Ended(2), 0);
        assert!(matches!(&hear(&mut chat, asks("open_editor"), 0)[..], [Effect::Send { body: Message::Command(Command::Refuse { .. }), .. }, ..]), "gone");
        assert!(from(&mut chat, 7, Message::Close).contains(&Effect::CloseSession(7)));
    }

    #[test]
    fn a_tool_shows_its_clock_and_unfolds_when_pressed() {
        let mut chat = with_owned();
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
        let mut chat = with_owned();
        send(&mut chat, "go", When::Next);
        assert!(shown(&hear(&mut chat, Heard::Text("Hel".into()), 0)).contains("growing: true"));
        assert_eq!(hear(&mut chat, Heard::Text("lo".into()), 0), [Effect::Append { block: 1, text: "lo".into() }]);
        assert!(shown(&done(&mut chat, &[])).contains("growing: false"));
    }
}
