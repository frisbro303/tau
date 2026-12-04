//! Providers: what can run a turn. Each says what models it has and runs a turn on one;
//! the tools are tau's whichever it is, run here, so tau sees every side effect. They're
//! registered once ([`registered`]), and their models make one list, each known as
//! `provider/model`.
//!
//! - `claude`: Claude Code under the user's Claude login, through the Agent SDK ([`crate::sdk`])
//! - `anthropic`: Claude's Messages API, with `ANTHROPIC_API_KEY` ([`crate::anthropic`])
//! - `ollama`: the local Ollama, if it's running and has models ([`crate::openai`])
//! - any server that speaks OpenAI's chat completions, from `~/.tau/settings.json`:
//!   `"providers": [{ "name": "lmstudio", "url": "http://localhost:1234/v1", "key_env": null }]`

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;

use crate::{Event, inbox, tools};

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

#[derive(Clone, Debug, Default)]
pub struct Setup {
    pub instructions: String,
    pub tools: Option<Vec<String>>,
    pub offered: Vec<Offered>,
    pub approve: bool,
}

#[derive(Clone, Debug)]
pub struct Offered {
    pub name: String,
    pub description: String,
    pub schema: Value,
}

#[derive(Debug)]
pub enum Verdict {
    Run,
    Refuse(String),
    Answer(Result<String, String>),
}

pub type Gate<'a> = dyn Fn(&str, &str, &Value) -> Verdict + 'a;

pub struct Turn<'a> {
    pub system: String,
    pub cwd: PathBuf,
    pub setup: Setup,
    pub gate: &'a Gate<'a>,
}

impl<'a> Turn<'a> {
    pub fn new(system: &str, cwd: &Path) -> Self {
        Self { system: system.into(), cwd: cwd.into(), setup: Setup::default(), gate: &|_, _, _| Verdict::Run }
    }

    pub fn tools(&self) -> Value {
        let mut all = tools::schema();
        if let Some(all) = all.as_array_mut() {
            all.retain(|tool| tool["name"].as_str().is_some_and(|name| self.has(name)));
            all.extend(
                self.setup
                    .offered
                    .iter()
                    .filter(|tool| !tools::builtin_names().contains(&tool.name.as_str()))
                    .map(|tool| serde_json::json!({ "name": tool.name, "description": tool.description, "input_schema": tool.schema })),
            );
        }
        all
    }

    fn has(&self, name: &str) -> bool {
        self.setup.tools.as_ref().is_none_or(|tools| tools.iter().any(|tool| tool == name))
    }

    fn offers(&self, name: &str) -> bool {
        !tools::builtin_names().contains(&name) && self.setup.offered.iter().any(|tool| tool.name == name)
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
pub fn call_tool(id: &str, name: &str, input: &Value, turn: &Turn, cancel: &AtomicBool, emit: &mut dyn FnMut(Event)) -> (String, Option<tools::Picture>, bool) {
    let cwd = &turn.cwd;
    let offered = turn.offers(name);
    let had = offered || turn.has(name);
    // Not shown as a call: what it changes is what's seen.
    if name == tools::DESCRIBE && had {
        let description = input["description"].as_str().and_then(|d| d.trim().lines().next());
        let (output, error) = match description {
            Some(description) => {
                emit(Event::Described(description.chars().take(60).collect()));
                ("described".to_string(), false)
            }
            None => ("missing `description`".to_string(), true),
        };
        return (hand_over(output, cancel, emit), None, error);
    }
    emit(Event::ToolCall { id: id.into(), name: name.into(), summary: tools::describe(name, input) });
    let mut picture = None;
    let verdict = match () {
        _ if cancel.load(Ordering::SeqCst) => Verdict::Refuse("stopped by the user".into()),
        _ if !had => Verdict::Refuse(format!("there's no tool `{name}` here")),
        _ if offered || turn.setup.approve => (turn.gate)(id, name, input),
        _ => Verdict::Run,
    };
    let verdict = match verdict {
        Verdict::Run if offered => Verdict::Refuse(format!("`{name}` was given no answer")),
        other => other,
    };
    let run = matches!(verdict, Verdict::Run);
    let before = run.then(|| tools::changes(name, input, cwd)).flatten();
    let (output, error) = if let Verdict::Refuse(why) = verdict {
        (why, true)
    } else if let Verdict::Answer(answer) = verdict {
        match answer {
            Ok(out) => (tools::head(&out), false),
            Err(out) => (tools::head(&out), true),
        }
    } else if let Some(looked) = tools::look(name, input, cwd) {
        match looked {
            Ok((said, image)) => {
                picture = Some(image);
                (said, false)
            }
            Err(why) => (why, true),
        }
    } else {
        match tools::run(name, input, cwd, cancel) {
            Ok(out) => (out, false),
            Err(out) => (out, true),
        }
    };
    if !error
        && let Some((path, before)) = before
        && let Some(diff) = tools::diff(&path, &before)
    {
        emit(Event::Diff { id: id.into(), diff });
    }
    emit(Event::ToolResult { id: id.into(), output: output.clone(), error });
    (hand_over(output, cancel, emit), picture, error)
}

/// A tool's `output`, with what's waiting to be handed to the model.
fn hand_over(output: String, cancel: &AtomicBool, emit: &mut dyn FnMut(Event)) -> String {
    // A turn that's being stopped is handed nothing: what's waiting starts the next one.
    let (output, steered) = if cancel.load(Ordering::SeqCst) { (output, vec![]) } else { inbox::with_result(&output) };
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
    let mut out: Vec<Box<dyn Provider>> = vec![Box::new(crate::sdk::Sdk::new(cwd))];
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
    let Some(file) = std::env::home_dir().map(|home| home.join(".tau/settings.json")) else { return vec![] };
    let Some(settings) = std::fs::read_to_string(file).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) else { return vec![] };
    settings["providers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let key = p["key_env"].as_str().and_then(|var| std::env::var(var).ok());
            Some(crate::openai::OpenAi::new(p["name"].as_str()?, p["url"].as_str()?, key))
        })
        .collect()
}
