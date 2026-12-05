//! Agent: a session's model, set up as tau. Its owner says what it's to do (`Command`) and is
//! told all it hears (`Heard`). What's offered it (`Offer`) are tools it may call, which its
//! owner has answered; what it's told it's to know (`Context`) goes with what's sent next.
//!
//! It's created once it may use the models and tau's tools; offered more, it's set up anew
//! when no turn runs.

#[cfg(target_arch = "wasm32")]
mod guest;

use tau_protocol::{Command, Effect, Event, Grant, Heard, MAIN, Message, Peer, Plugin, Setup, Tool};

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
struct Context {
    tag: String,
    about: String,
    texts: Vec<String>,
}

#[derive(Default)]
pub struct Agent {
    models: bool,
    tools: bool,
    created: bool,
    /// Set up with fewer tools than it's been offered: it's set up anew once the turn's ended.
    stale: bool,
    working: bool,
    /// It's had a turn, or was saved: there's a conversation to keep.
    talked: bool,
    offered: Vec<Tool>,
    context: Vec<Context>,
    /// What it was told to do before it was created.
    early: Vec<Command>,
}

impl Plugin for Agent {
    fn name(&self) -> &str {
        "agent"
    }

    fn save(&self) -> Option<String> {
        self.talked.then(|| "{}".into())
    }

    fn handle(&mut self, event: Event, _now: u64) -> Vec<Effect> {
        let mut out = vec![];
        match event {
            Event::Opened { saved } => self.talked = saved.is_some(),
            Event::Granted(Grant::Models) => {
                self.models = true;
                self.create(&mut out);
            }
            Event::Granted(Grant::Tools) => {
                self.tools = true;
                self.create(&mut out);
            }
            Event::Message { from: Peer::Owner, body } => self.told(body, &mut out),
            Event::Agent(MAIN, heard) => self.heard(heard, &mut out),
            Event::Closing => out.extend([agent(Command::KillJobs), agent(Command::Cancel)]),
            _ => {}
        }
        out
    }
}

fn agent(command: Command) -> Effect {
    Effect::Agent(MAIN, command)
}

fn owner(body: Message) -> Effect {
    Effect::Send { to: Peer::Owner, body }
}

impl Agent {
    fn create(&mut self, out: &mut Vec<Effect>) {
        if !(self.models && self.tools) {
            return;
        }
        if self.working {
            self.stale = true;
            return;
        }
        (self.created, self.stale) = (true, false);
        out.push(agent(Command::Create(Setup { instructions: instructions(), offered: self.offered.clone(), ..Setup::default() })));
        for command in std::mem::take(&mut self.early) {
            self.told(Message::Command(command), out);
        }
    }

    fn told(&mut self, body: Message, out: &mut Vec<Effect>) {
        match body {
            Message::Command(command) if !self.created => self.early.push(command),
            Message::Command(Command::Run(prompt)) => {
                self.working = true;
                out.push(agent(Command::Run(self.with_context(prompt))));
            }
            Message::Command(Command::Clear) => {
                out.extend([agent(Command::Clear), Effect::Save]);
            }
            Message::Command(command) => out.push(agent(command)),
            Message::Offer(tool) => {
                self.offered.retain(|had| had.name != tool.name);
                self.offered.push(tool);
                if self.created {
                    self.create(out);
                }
            }
            Message::Context { tag, about, text, alone } => match self.context.iter_mut().find(|context| context.tag == tag) {
                Some(context) => {
                    if alone {
                        context.texts.clear();
                    }
                    context.about = about;
                    context.texts.push(text);
                }
                None => self.context.push(Context { tag, about, texts: vec![text] }),
            },
            _ => {}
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

    fn heard(&mut self, heard: Heard, out: &mut Vec<Effect>) {
        if let Heard::Done { .. } = heard {
            (self.working, self.talked) = (false, true);
            out.push(Effect::Save);
            if self.stale {
                self.create(out);
            }
        }
        out.push(owner(Message::Heard(heard)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opened() -> Agent {
        let mut agent = Agent::default();
        agent.handle(Event::Opened { saved: None }, 0);
        agent
    }

    fn created(effects: &[Effect]) -> Option<&Setup> {
        effects.iter().find_map(|e| if let Effect::Agent(MAIN, Command::Create(setup)) = e { Some(setup) } else { None })
    }

    fn tool(name: &str) -> Tool {
        Tool { name: name.into(), description: String::new(), schema: "{}".into() }
    }

    fn told(agent: &mut Agent, body: Message) -> Vec<Effect> {
        agent.handle(Event::Message { from: Peer::Owner, body }, 0)
    }

    #[test]
    fn it_is_created_once_it_may_use_the_models_and_the_tools() {
        let mut agent = opened();
        assert!(created(&agent.handle(Event::Granted(Grant::Models), 0)).is_none());
        let setup = created(&agent.handle(Event::Granted(Grant::Tools), 0)).cloned().unwrap();
        assert!(setup.instructions.contains("You are tau"));
        assert_eq!(agent.save(), None, "nothing said: nothing to keep");
    }

    #[test]
    fn what_is_offered_it_is_taken_up_between_turns() {
        let mut agent = opened();
        told(&mut agent, Message::Offer(tool("open_editor")));
        agent.handle(Event::Granted(Grant::Models), 0);
        let setup = created(&agent.handle(Event::Granted(Grant::Tools), 0)).cloned().unwrap();
        assert_eq!(setup.offered, [tool("open_editor")]);
        told(&mut agent, Message::Command(Command::Run("go".into())));
        assert!(created(&told(&mut agent, Message::Offer(tool("more")))).is_none(), "not while a turn runs");
        let done = agent.handle(Event::Agent(MAIN, Heard::Done { left: vec![] }), 0);
        assert_eq!(created(&done).unwrap().offered.len(), 2);
        assert!(done.contains(&Effect::Save) && done.contains(&owner(Message::Heard(Heard::Done { left: vec![] }))));
        assert_eq!(agent.save().as_deref(), Some("{}"));
    }

    #[test]
    fn what_it_is_told_before_it_is_created_waits() {
        let mut agent = opened();
        assert!(told(&mut agent, Message::Command(Command::Run("hi".into()))).is_empty());
        agent.handle(Event::Granted(Grant::Models), 0);
        let created = agent.handle(Event::Granted(Grant::Tools), 0);
        assert!(matches!(&created[..], [Effect::Agent(MAIN, Command::Create(_)), run] if *run == agent_run("hi")));
    }

    #[test]
    fn what_it_is_told_goes_with_what_is_sent_next_once() {
        let mut agent = opened();
        agent.handle(Event::Granted(Grant::Models), 0);
        agent.handle(Event::Granted(Grant::Tools), 0);
        let context = |tag: &str, text: &str, alone| Message::Context { tag: tag.into(), about: format!("About {tag}:"), text: text.into(), alone };
        told(&mut agent, context("typst-failed", "- a", false));
        told(&mut agent, context("typst-lessons", "old", true));
        told(&mut agent, context("typst-failed", "- b", false));
        told(&mut agent, context("typst-lessons", "new", true));
        let run = told(&mut agent, Message::Command(Command::Run("hi".into())));
        assert_eq!(run, [agent_run("hi\n\n<typst-failed>\nAbout typst-failed:\n- a\n- b\n</typst-failed>\n\n<typst-lessons>\nAbout typst-lessons:\nnew\n</typst-lessons>")]);
        agent.handle(Event::Agent(MAIN, Heard::Done { left: vec![] }), 0);
        assert_eq!(told(&mut agent, Message::Command(Command::Run("again".into()))), [agent_run("again")]);
    }

    fn agent_run(prompt: &str) -> Effect {
        agent(Command::Run(prompt.into()))
    }
}
