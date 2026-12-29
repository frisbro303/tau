//! The agent: what runs a conversation's turns. The providers (under the Claude login, the
//! Agent SDK's loop; with the API or an OpenAI-compatible server, tau's own: ask, run the
//! tools, ask again), tau's tools and jobs. It knows nothing of plugins: their tools and skills
//! come through [`extensions`].
//!
//! - [`provider`]: what runs turns, the models they have, and the list they make
//! - [`claude`], [`anthropic`], [`openai`]: the providers there are
//! - [`api`]: Claude's Messages API, streamed
//! - [`remote`]: the tunnel to a machine that runs models
//! - [`tools`]: read, write, edit, bash, jobs, and the extensions': the tools, whichever model runs
//! - [`extensions`]: tools and skills from elsewhere (the plugins')
//! - [`jobs`]: background jobs
//! - [`agents`]: a session's agents, each turn on a thread of its own
//! - [`inbox`]: what the user wrote while the model works, and notes, handed over at its next step
//! - [`reaper`]: what tau starts dies with it
//!
//! It blocks: run it on a thread of its own, and hear what happens through [`Event`]s.

pub mod agents;
pub mod anthropic;
pub mod api;
pub mod claude;
pub mod extensions;
pub mod inbox;
pub mod jobs;
pub mod openai;
pub mod provider;
pub mod reaper;
pub mod remote;
mod sse;
pub mod tools;

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use serde_json::{Value, json};

use provider::Transcript;
pub use provider::{Gate, Model, Provider, Turn, Verdict};
pub use tau_protocol::{Heard as Event, Setup};

/// Milliseconds since tau started: the time plugins are told, and what they show times against.
pub fn now() -> u64 {
    static EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    EPOCH.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

/// The model turns run on to begin with: Claude's, under the login.
pub const DEFAULT_MODEL: &str = "claude/claude-opus-5-5";

/// Claude's models under the login, until its own list comes.
const CLAUDE: &[(&str, &str)] =
    &[("opus", "Opus"), ("sonnet", "Sonnet"), ("haiku", "Haiku"), ("claude-opus-5-5", "Opus 5.5"), ("claude-sonnet-5-5", "Sonnet 5.5")];

pub struct Agent {
    providers: Vec<Box<dyn Provider>>,
    /// The model turns run on: its provider's place, and its id there.
    current: (usize, String),
    /// The provider the last turn ran on: another one gets the conversation so far.
    last: Option<usize>,
    transcript: Transcript,
    /// Every provider's models, as last asked.
    models: Vec<Model>,
    /// What's written to it while it works, and its jobs' ends.
    inbox: inbox::Inbox,
    jobs: jobs::Jobs,
    setup: Setup,
    told: Option<String>,
    pub cwd: PathBuf,
}

pub fn system(instructions: &str, cwd: &Path) -> String {
    let instructions = own_prompt(instructions);
    format!(
        "{instructions}\
         {}{}\n\n\
         Working directory: {}\nPlatform: {}",
        inbox::explained(),
        users(),
        cwd.display(),
        std::env::consts::OS
    )
}

/// `instructions` with the user's own prompt (`~/.tau/prompt.md`) in place of tau's, if they've
/// written one.
fn own_prompt(instructions: &str) -> String {
    let own = std::fs::read_to_string(tau_config::home(tau_protocol::PROMPT_FILE)).unwrap_or_default();
    match own.trim() {
        "" => instructions.to_string(),
        own => instructions.replacen(tau_protocol::TAU_PROMPT, &format!("{own}\n"), 1),
    }
}

/// What the user wants every agent told, kept in `~/.tau/instructions.md`.
fn users() -> String {
    let said = tau_config::file("instructions.md").and_then(|file| std::fs::read_to_string(file).ok()).unwrap_or_default();
    match said.trim() {
        "" => String::new(),
        said => format!("\n\nThe user's own instructions, for every session (from ~/.tau/instructions.md):\n{said}"),
    }
}

impl Agent {
    /// Every provider there is on this machine ([`provider::registered`]), and the
    /// plugins, loading meanwhile.
    #[allow(clippy::new_without_default)] // It looks about the machine and loads plugins.
    pub fn new() -> Self {
        extensions::start();
        // Where commands run, and relative paths are from: home, always.
        let cwd = std::env::home_dir().unwrap_or_else(|| "/".into());
        Self::with(provider::registered(&cwd), cwd)
    }

    /// These providers; the first runs turns until another model's picked.
    pub fn with(providers: Vec<Box<dyn Provider>>, cwd: PathBuf) -> Self {
        let first = DEFAULT_MODEL.split_once('/').map_or(DEFAULT_MODEL, |(_, id)| id);
        let current = match providers.first().map(|p| p.name()) {
            Some("claude") | None => first.to_string(),
            Some(_) => String::new(),
        };
        let inbox = inbox::Inbox::default();
        Self {
            providers,
            current: (0, current),
            last: None,
            transcript: Transcript::default(),
            models: vec![],
            jobs: jobs::Jobs::new(inbox.clone(), |_| {}),
            inbox,
            setup: Setup::default(),
            told: None,
            cwd,
        }
    }

    pub fn set_up(&mut self, setup: Setup) {
        self.setup = setup;
    }

    /// This conversation's inbox: written to while a turn runs, without waiting for it.
    pub fn inbox(&self) -> inbox::Inbox {
        self.inbox.clone()
    }

    /// This conversation's background jobs.
    pub fn jobs(&self) -> jobs::Jobs {
        self.jobs.clone()
    }

    /// Who's told when one of its jobs ends.
    pub fn on_job_finished(&mut self, finished: impl Fn(&jobs::Job) + Send + Sync + 'static) {
        self.jobs.on_finished(finished);
    }

    /// The model turns run on: `provider/id`.
    pub fn model(&self) -> String {
        match self.providers.get(self.current.0) {
            Some(p) => format!("{}/{}", p.name(), self.current.1),
            None => "no provider".into(),
        }
    }

    /// Every provider's models, asked of each (a provider that can't say has none, but
    /// the Claude login's are known without asking).
    pub fn models(&mut self) -> Vec<Model> {
        let mut all = vec![];
        for provider in &mut self.providers {
            let name = provider.name().to_string();
            match provider.models() {
                Ok(models) if !models.is_empty() => all.extend(models),
                _ if name == "claude" => all.extend(CLAUDE.iter().map(|(id, n)| Model {
                    provider: name.clone(),
                    id: id.to_string(),
                    resolved: None,
                    name: n.to_string(),
                    about: String::new(),
                })),
                _ => {}
            }
        }
        // The first provider's first model, if none's been picked.
        if self.current.1.is_empty()
            && let Some(first) = all.iter().find(|m| m.provider == self.providers[self.current.0].name())
        {
            self.current.1 = first.id.clone();
        }
        self.models = all.clone();
        all
    }

    /// Go on with `wanted`: `provider/model`, or a model's id (or what an alias stands for)
    /// if only one provider has it. What it's known as, or why not.
    pub fn set_model(&mut self, wanted: &str) -> Result<String, String> {
        if self.models.is_empty() {
            self.models();
        }
        let matches = |m: &Model, id: &str| m.id == id || m.resolved.as_deref() == Some(id);
        let found: Vec<&Model> = match wanted.split_once('/') {
            Some((provider, id)) if self.providers.iter().any(|p| p.name() == provider) => {
                self.models.iter().filter(|m| m.provider == provider && matches(m, id)).collect()
            }
            _ => self.models.iter().filter(|m| matches(m, wanted)).collect(),
        };
        let model = match found.as_slice() {
            [one] => (*one).clone(),
            [] => return Err(format!("there's no model \"{wanted}\"")),
            many => {
                let names: Vec<String> = many.iter().map(|m| m.full()).collect();
                return Err(format!("\"{wanted}\" could be {}: say which", names.join(" or ")));
            }
        };
        let at = self.providers.iter().position(|p| p.name() == model.provider).ok_or("its provider's gone")?;
        self.current = (at, model.id.clone());
        Ok(model.full())
    }

    pub fn start_on(&mut self, model: &str) {
        if let Some((provider, id)) = model.trim().split_once('/')
            && let Some(at) = self.providers.iter().position(|p| p.name() == provider)
        {
            self.current = (at, id.to_string());
        }
    }

    /// The providers there are.
    pub fn providers(&self) -> Vec<String> {
        self.providers.iter().map(|p| p.name().to_string()).collect()
    }

    /// Forget the conversation.
    pub fn clear(&mut self) {
        for provider in &mut self.providers {
            provider.clear();
        }
        self.transcript.clear();
        self.last = None;
        self.told = None;
    }

    /// The conversation as it can be saved: its model, what was said, and what each
    /// provider needs to go on with it.
    pub fn save(&self) -> Value {
        let providers: serde_json::Map<String, Value> = self.providers.iter().map(|p| (p.name().to_string(), p.save())).collect();
        json!({
            "model": self.model(),
            "last": self.last.and_then(|at| self.providers.get(at)).map(|p| p.name()),
            "transcript": self.transcript.save(),
            "inbox": self.told,
            "providers": providers,
        })
    }

    /// Go on with a saved conversation. If its model's provider is gone, the current
    /// model stays, and is told what was said.
    pub fn restore(&mut self, saved: &Value) {
        self.clear();
        for provider in &mut self.providers {
            let state = &saved["providers"][provider.name()];
            if !state.is_null() {
                provider.restore(state);
            }
        }
        self.transcript = Transcript::restore(&saved["transcript"]);
        self.told = saved["inbox"].as_str().map(str::to_string);
        let at = |name: &str| self.providers.iter().position(|p| p.name() == name);
        // A provider that's gone is none of these: the next turn's on another.
        self.last = saved["last"].as_str().map(|name| at(name).unwrap_or(usize::MAX));
        if let Some((provider, id)) = saved["model"].as_str().and_then(|m| m.split_once('/'))
            && let Some(at) = at(provider)
        {
            self.current = (at, id.to_string());
        }
    }

    /// One turn: `prompt`, then as many rounds of tools as the model wants.
    pub fn run(&mut self, prompt: &str, cancel: &AtomicBool, emit: &mut dyn FnMut(Event)) {
        self.run_gated(prompt, cancel, &|_, _, _| Verdict::Run, emit);
    }

    fn with_waiting(&self, prompt: &str, emit: &mut dyn FnMut(Event)) -> String {
        // The tools it runs hand over from this conversation's inbox.
        // What came in since the last turn goes with this one.
        let waiting = self.inbox.take();
        let users: Vec<String> = waiting.iter().filter_map(|w| if let inbox::Waiting::User(t) = w { Some(t.clone()) } else { None }).collect();
        if !users.is_empty() {
            emit(Event::Steered(users));
        }
        match (prompt.is_empty(), waiting.is_empty()) {
            (_, true) => prompt.to_string(),
            (true, false) => inbox::render(&waiting),
            (false, false) => format!("{}\n\n{prompt}", inbox::render(&waiting)),
        }
    }

    pub fn run_gated(&mut self, prompt: &str, cancel: &AtomicBool, gate: &Gate, emit: &mut dyn FnMut(Event)) {
        let said = self.with_waiting(prompt, emit);
        let Some(provider) = self.providers.get_mut(self.current.0) else {
            emit(Event::Error("there's no provider to run turns on".into()));
            return emit(Event::Done { left: self.inbox.take_back() });
        };
        // On another provider than the last turn's: the conversation so far, from the start.
        let moved = self.last.is_some_and(|last| last != self.current.0) && !self.transcript.is_empty();
        let replayed = format!("{}\n\n{said}", self.transcript.render());
        let stale = self.last.is_some() && self.told.as_deref() != Some(inbox::tag());
        let renewed = format!("{}\n\n{said}", inbox::renewed());
        let sent = if moved {
            provider.clear();
            &replayed
        } else if stale {
            &renewed
        } else {
            &said
        };
        // What it replies, and the tools it calls, for the transcript.
        let mut replied = String::new();
        let lost = std::cell::Cell::new(false);
        let mut hear = |event: Event| {
            match &event {
                // Claude Code keeps its sessions itself, and not for ever.
                Event::Error(why) if why.contains(claude::SESSION_GONE) => return lost.set(true),
                Event::Text(text) => replied.push_str(text),
                Event::ToolCall { name, summary, .. } => replied.push_str(&format!("\n[{name}: {summary}]\n")),
                _ => {}
            }
            emit(event);
        };
        let followed: String = self.setup.skills.iter().filter_map(|name| extensions::skill(name)).map(|text| format!("\n\n{}", text.trim())).collect();
        let instructions = format!("{}{followed}{}", self.setup.instructions, extensions::skills_listed(self.setup.tools.as_deref()));
        let turn = Turn {
            system: system(&instructions, &self.cwd),
            cwd: self.cwd.clone(),
            setup: self.setup.clone(),
            gate,
            inbox: self.inbox.clone(),
            jobs: self.jobs.clone(),
        };
        provider.run(&self.current.1, sent, &turn, cancel, &mut hear);
        // The provider's own record is gone: tell it what was said, and ask again.
        if lost.take() {
            provider.clear();
            let sent = if self.transcript.is_empty() { &said } else { &replayed };
            provider.run(&self.current.1, sent, &turn, cancel, &mut hear);
        }
        self.transcript.push(&said, replied.trim());
        self.told = Some(inbox::tag().to_string());
        self.last = Some(self.current.0);
        emit(Event::Done { left: self.inbox.take_back() });
    }
}

#[cfg(test)]
mod tests;
