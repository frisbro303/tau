//! Providers: what can run a turn. Each says what models it has and runs a turn on one;
//! the tools are tau's whichever it is, run here, so tau sees every side effect. They're
//! registered once ([`registered`]), and their models make one list, each known as
//! `provider/model`.
//!
//! - `claude`: Claude Code under the user's Claude login, through the Agent SDK ([`crate::claude`])
//! - `anthropic`: Claude's Messages API, with `ANTHROPIC_API_KEY` ([`crate::anthropic`])
//! - `ollama`: the local Ollama, if it's running and has models ([`crate::openai`])
//! - any server that speaks OpenAI's chat completions, from `~/.tau/settings.json`:
//!   `"providers": [{ "name": "lmstudio", "url": "http://localhost:1234/v1", "key_env": null }]`

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;
use tau_protocol::calls::Image;

use crate::inbox::Inbox;
use crate::tools::{self, Said, Tools};
use crate::{Event, Setup};

/// A model a provider has: its id there, the model it stands for (an alias's), and what
/// it's called and for.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub provider: String,
    pub id: String,
    pub resolved: Option<String>,
    pub name: String,
    pub about: String,
}

impl Model {
    /// What it's known as in the list: `provider/id`.
    pub fn full(&self) -> String {
        format!("{}/{}", self.provider, self.id)
    }
}

#[derive(Debug)]
pub enum Verdict {
    Run,
    Refuse(String),
}

pub type Gate<'a> = dyn Fn(&str, &str, &Value) -> Verdict + 'a;

pub struct Turn<'a> {
    pub system: String,
    pub cwd: PathBuf,
    pub setup: Setup,
    pub gate: &'a Gate<'a>,
    /// The conversation's: what its tools hand over.
    pub inbox: Inbox,
    /// The commands it may use.
    pub commands: Arc<dyn Tools>,
}

impl<'a> Turn<'a> {
    pub fn new(system: &str, cwd: &Path) -> Self {
        let commands: Arc<dyn Tools> = Arc::new(tools::NoTools);
        Self { system: system.into(), cwd: cwd.into(), setup: Setup::default(), gate: &|_, _, _| Verdict::Run, inbox: Inbox::default(), commands }
    }

    /// Its tools, as the API wants them described: its own, then the commands'.
    pub fn tools(&self) -> Value {
        let allowed = self.setup.tools.as_deref();
        let mut all = tools::own(allowed, &self.commands.skills());
        all.extend(self.commands.schema(allowed));
        Value::Array(all)
    }

    pub(crate) fn has(&self, name: &str) -> bool {
        self.tools().as_array().is_some_and(|all| all.iter().any(|tool| tool["name"] == name))
    }
}

/// Something that runs turns.
pub trait Provider: Send {
    /// Its name: the first part of its models' names.
    fn name(&self) -> &str;

    /// The models it has (asked of it, so it can take a moment).
    fn models(&mut self) -> Result<Vec<Model>, String>;

    /// One turn on `model`: `prompt`, then as many rounds of tools as the model wants.
    /// It keeps the conversation, turn to turn, until [`clear`](Provider::clear).
    fn run(&mut self, model: &str, prompt: &str, turn: &Turn, cancel: &AtomicBool, emit: &mut dyn FnMut(Event));

    /// Forget the conversation.
    fn clear(&mut self);

    /// What it needs to go on with the conversation another time.
    fn save(&self) -> Value;

    /// Take up what [`save`](Provider::save) gave.
    fn restore(&mut self, saved: &Value);
}

/// Run a tool the model called, telling `emit` of it and what it said: what goes back to
/// the model (with what the user wrote meanwhile), the image to show it, if the tool has
/// one, and whether it failed.
pub fn call_tool(id: &str, name: &str, input: &Value, turn: &Turn, cancel: &AtomicBool, emit: &mut dyn FnMut(Event)) -> (String, Option<Image>, bool) {
    let had = turn.has(name);
    // Not shown as a call: what it changes is what's seen.
    if name == tools::DESCRIBE && had {
        let (output, error) = describe(input, emit);
        return (hand_over(&turn.inbox, output, cancel, emit), None, error);
    }
    let summary = match name {
        tools::SKILL => input["name"].as_str().unwrap_or_default().to_string(),
        _ => turn.commands.summary(name, input),
    };
    emit(Event::ToolCall { id: id.into(), name: name.into(), command: turn.commands.command(name), input: input.clone(), summary });
    let verdict = match () {
        _ if cancel.load(Ordering::SeqCst) => Verdict::Refuse("stopped by the user".into()),
        _ if !had => Verdict::Refuse(format!("there's no tool `{name}` here")),
        _ if turn.setup.approve => {
            if let Some(diff) = turn.commands.proposed(name, input) {
                emit(Event::Diff { id: id.into(), diff });
            }
            (turn.gate)(id, name, input)
        }
        _ => Verdict::Run,
    };
    let said = match verdict {
        Verdict::Refuse(why) => Said::error(why),
        Verdict::Run if name == tools::SKILL => {
            let skill = input["name"].as_str().unwrap_or_default();
            match turn.commands.skill(skill) {
                Some(text) => Said { text, ..Said::default() },
                None => Said::error(format!("there's no skill `{skill}`")),
            }
        }
        Verdict::Run => turn.commands.call(name, input, cancel, &turn.inbox),
    };
    if let Some(diff) = said.diff.filter(|_| !said.error) {
        emit(Event::Diff { id: id.into(), diff });
    }
    emit(Event::ToolResult { id: id.into(), output: said.text.clone(), error: said.error, image: said.picture.is_some() });
    (hand_over(&turn.inbox, said.text, cancel, emit), said.picture, said.error)
}

fn describe(input: &Value, emit: &mut dyn FnMut(Event)) -> (String, bool) {
    match input["description"].as_str().and_then(|d| d.trim().lines().next()) {
        Some(description) => {
            emit(Event::Described(description.chars().take(60).collect()));
            ("described".to_string(), false)
        }
        None => ("missing `description`".to_string(), true),
    }
}

/// A tool's `output`, with what's waiting to be handed to the model.
fn hand_over(inbox: &Inbox, output: String, cancel: &AtomicBool, emit: &mut dyn FnMut(Event)) -> String {
    // A turn that's being stopped is handed nothing: what's waiting starts the next one.
    let (output, steered) = if cancel.load(Ordering::SeqCst) { (output, vec![]) } else { inbox.with_result(&output) };
    if !steered.is_empty() {
        emit(Event::Steered(steered));
    }
    output
}

/// The conversation as it's gone, whichever provider ran each turn: what's carried over
/// when the next turn's on another one.
#[derive(Default, Clone)]
pub struct Transcript {
    turns: Vec<(String, String)>,
}

impl Transcript {
    pub fn push(&mut self, said: &str, replied: &str) {
        self.turns.push((said.to_string(), replied.to_string()));
    }

    pub fn clear(&mut self) {
        self.turns.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.turns.is_empty()
    }

    pub fn save(&self) -> Value {
        serde_json::json!(self.turns)
    }

    pub fn restore(saved: &Value) -> Self {
        let pair = |turn: &Value| Some((turn[0].as_str()?.to_string(), turn[1].as_str()?.to_string()));
        Self { turns: saved.as_array().into_iter().flatten().filter_map(pair).collect() }
    }

    /// As a new provider's model reads it, ahead of the turn.
    pub fn render(&self) -> String {
        let turns: Vec<String> = self.turns.iter().map(|(said, replied)| format!("<user>\n{said}\n</user>\n<assistant>\n{replied}\n</assistant>")).collect();
        format!(
            "This conversation is already under way; it goes on with you. What was said so far (tool calls shown in brackets):\n\n{}\n\nNow the user says:",
            turns.join("\n\n")
        )
    }
}

/// The providers there are on this machine: the Claude login always; the API with a key;
/// Ollama, if it's up with models; and what `~/.tau/settings.json` adds.
pub fn registered(cwd: &Path) -> Vec<Box<dyn Provider>> {
    crate::remote::start();
    crate::remote::ready(std::time::Duration::from_secs(4));
    let mut out: Vec<Box<dyn Provider>> = vec![Box::new(crate::claude::Claude::new(cwd))];
    if let Some(key) = crate::api::key() {
        out.push(Box::new(crate::anthropic::Anthropic::new(crate::api::Client::new(&key, ""))));
    }
    if let Some(ollama) = crate::openai::OpenAi::ollama() {
        out.push(Box::new(ollama));
    }
    for configured in configured() {
        if out.iter().all(|p| p.name() != configured.name()) {
            out.push(Box::new(configured));
        }
    }
    out
}

/// Servers named in `~/.tau/settings.json`, under `providers`.
fn configured() -> Vec<crate::openai::OpenAi> {
    tau_config::settings()
        .providers
        .into_iter()
        .map(|p| {
            let key = p.key_env.and_then(|var| std::env::var(var).ok());
            crate::openai::OpenAi::new(&p.name, &p.url, key)
        })
        .collect()
}
