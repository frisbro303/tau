//! Turns of its agent: what's sent, what it says as it works, the calls it asks about, and
//! what's waiting for it, steering or following up.

use serde_json::Value;
use tau_protocol::calls::agent::SKILL;
use tau_protocol::calls::{self, Call};
use tau_protocol::{Cmd, Heard, MAIN, Model, Scroll, When};

use crate::items::{Item, Tool};
use crate::{AfterTurn, Asking, Chat, Command, Mode, SHELL, view};

impl Chat {
    pub(crate) fn agent(&mut self, command: Command, out: &mut Vec<Cmd>) {
        out.push(agent_cmd(command));
    }

    pub(crate) fn heard(&mut self, heard: Heard, out: &mut Vec<Cmd>) {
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
            Heard::Asks { call, name, command, input, always }
                if always || (self.mode == Mode::Manual && !(self.reads_pass && reading(&name, command.as_deref()))) =>
            {
                self.ask(call, name, command, input, always, out);
                out.push(Cmd::Scroll(Scroll::End));
            }
            Heard::Asks { call, .. } => self.agent(Command::Allow { call }, out),
            Heard::Text(text) => self.reply(text),
            Heard::Thinking(more) => self.think(more),
            Heard::Steered(said) => self.steered(said),
            Heard::ToolCall { id, name, command, input, summary } => {
                let tool = Tool { id, name, command, input, summary, image: false, output: None, diff: None, open: false, started: self.now, took: None };
                self.push(Item::Tool(tool));
            }
            Heard::ToolResult { id, output, error, image } => self.tool_result(id, output, error, image),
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

    /// A call to wait for the user, asked in tau's strip.
    pub(crate) fn ask(&mut self, call: String, name: String, command: Option<String>, input: Value, always: bool, out: &mut Vec<Cmd>) {
        self.asked += 1;
        let summary = self.items.iter().rev().find_map(|item| match item {
            Item::Tool(tool) if tool.id == call => Some(tool.summary.clone()),
            _ => None,
        });
        let (question, detail, choices) = view::asked(&name, command.as_deref(), input, summary.unwrap_or_default());
        out.push(Cmd::Ask { tag: self.asked, question, detail: detail.map(Box::new), choices });
        self.asking.push_back(Asking { tag: self.asked, call, always });
    }

    /// The user's answer to a call it asked about in tau's strip.
    pub(crate) fn answered(&mut self, tag: u64, choice: Option<usize>, out: &mut Vec<Cmd>) {
        let Some(at) = self.asking.iter().position(|asking| asking.tag == tag) else { return };
        let Some(Asking { call, .. }) = self.asking.remove(at) else { return };
        let command = match choice {
            Some(0) => Command::Allow { call },
            _ => Command::Refuse { call, why: "The user refused this call.".into() },
        };
        self.agent(command, out);
    }

    pub(crate) fn answer(&mut self, refused: Option<String>, out: &mut Vec<Cmd>) {
        let Some(Asking { tag, call, .. }) = self.asking.pop_front() else { return };
        out.push(Cmd::Unask(tag));
        let command = match refused {
            None => Command::Allow { call },
            Some(why) => Command::Refuse { call, why },
        };
        self.agent(command, out);
    }

    pub(crate) fn models(&mut self, models: Vec<Model>, current: String, out: &mut Vec<Cmd>) {
        if let Some(wanted) = self.wanted.take()
            && let Some(model) = of_family(&models, &current, &wanted)
        {
            self.agent(Command::SetModel(model), out);
        }
        (self.models, self.model) = (models, current);
    }

    fn steered(&mut self, said: Vec<String>) {
        for text in said {
            if let Some(ix) = self.queued.iter().position(|q| *q == text) {
                self.queued.remove(ix);
            }
            self.user(text);
        }
    }

    pub(crate) fn tool_result(&mut self, id: String, output: String, error: bool, image: bool) {
        let now = self.now;
        let mut ran = None;
        self.change_tool(&id, |tool| {
            ran = Some(tool.summary.clone());
            (tool.output, tool.image, tool.took) = (Some((output.clone(), error)), image, Some(now.saturating_sub(tool.started)));
            if error {
                tool.diff = None;
            }
        });
        if let Some(command) = ran.filter(|_| id.starts_with(SHELL)) {
            self.shelled.push(format!("<user-shell>\n$ {command}\n{output}\n</user-shell>"));
        }
    }

    pub(crate) fn user(&mut self, text: String) {
        if !self.titled {
            self.titled = true;
            self.title = Some(text.lines().next().unwrap_or_default().chars().take(60).collect());
        }
        self.push(Item::User(text));
    }

    pub(crate) fn reply(&mut self, more: String) {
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

    pub(crate) fn submit(&mut self, text: String, when: When, out: &mut Vec<Cmd>) {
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

    pub(crate) fn steer(&mut self, text: String, out: &mut Vec<Cmd>) {
        self.agent(Command::Steer(text.clone()), out);
        self.queued.push(text);
    }

    pub(crate) fn interrupt(&mut self, after: AfterTurn, out: &mut Vec<Cmd>) {
        if self.working {
            self.stopping = Some(after);
            self.agent(Command::Cancel, out);
        }
    }

    /// A turn with `prompt` (empty: only what's in the inbox, a job's end, say).
    pub(crate) fn start_turn(&mut self, prompt: String, out: &mut Vec<Cmd>) {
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

    pub(crate) fn set_mode(&mut self, mode: Mode, out: &mut Vec<Cmd>) {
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
}

/// What's asked of its agent, as a command.
pub(crate) fn agent_cmd(command: Command) -> Cmd {
    use tau_protocol::calls::agent;
    let agent = MAIN;
    match command {
        Command::Run(prompt) => tau_sdk::send(agent::Run { agent, prompt }),
        Command::Cancel => tau_sdk::send(agent::Cancel { agent }),
        Command::Steer(text) => tau_sdk::send(agent::Steer { agent, text }),
        Command::Withdraw(text) => tau_sdk::send(agent::Withdraw { agent, text }),
        Command::SetModel(model) => tau_sdk::send(agent::Model { agent, model }),
        Command::Clear => tau_sdk::send(agent::Clear { agent }),
        Command::Allow { call } => tau_sdk::send(agent::Allow { agent, call }),
        Command::Refuse { call, why } => tau_sdk::send(agent::Refuse { agent, call, why: Some(why) }),
    }
}

/// Whether the call only reads: a file, a page, a skill or a job's output.
fn reading(name: &str, command: Option<&str>) -> bool {
    match command {
        Some(command) => [calls::files::Read::COMMAND, calls::web::Fetch::COMMAND, calls::shell::Jobs::COMMAND].contains(&command),
        None => name == SKILL,
    }
}

/// A model of `family` ("opus"), on the provider of `current` if it has one; none if it's on one.
fn of_family(models: &[Model], current: &str, family: &str) -> Option<String> {
    let provider = current.split('/').next().unwrap_or_default();
    let of = |m: &&Model| m.id.to_lowercase().contains(family) || m.name.to_lowercase().contains(family);
    let model = models.iter().filter(of).find(|m| m.provider == provider).or_else(|| models.iter().find(of))?;
    Some(model.full()).filter(|full| full != current)
}
