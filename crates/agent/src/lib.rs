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
    format!(
        "{instructions}\
         {}\n\n\
         Working directory: {}\nPlatform: {}",
        inbox::explained(),
        cwd.display(),
        std::env::consts::OS
    )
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

    pub fn run_gated(&mut self, prompt: &str, cancel: &AtomicBool, gate: &Gate, emit: &mut dyn FnMut(Event)) {
        // The tools it runs hand over from this conversation's inbox.
        // What came in since the last turn goes with this one.
        let waiting = self.inbox.take();
        let users: Vec<String> = waiting.iter().filter_map(|w| if let inbox::Waiting::User(t) = w { Some(t.clone()) } else { None }).collect();
        if !users.is_empty() {
            emit(Event::Steered(users));
        }
        let said = match (prompt.is_empty(), waiting.is_empty()) {
            (_, true) => prompt.to_string(),
            (true, false) => inbox::render(&waiting),
            (false, false) => format!("{}\n\n{prompt}", inbox::render(&waiting)),
        };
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
        let instructions = format!("{}{}", self.setup.instructions, extensions::skills_listed(self.setup.tools.as_deref()));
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
mod tests {
    use serde_json::{Value, json};

    use super::*;

    /// A server that answers one request per round with its events, as server-sent
    /// events, and hands back the requests' bodies.
    fn stand_in(rounds: Vec<Vec<&'static str>>) -> (String, std::thread::JoinHandle<Vec<Value>>) {
        use std::io::{Read as _, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let served = std::thread::spawn(move || {
            let mut bodies = vec![];
            for events in rounds {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = vec![0; 1 << 20];
                let mut got = 0;
                let body_at = loop {
                    got += stream.read(&mut request[got..]).unwrap();
                    let text = String::from_utf8_lossy(&request[..got]);
                    if let Some(end) = text.find("\r\n\r\n") {
                        let length =
                            text.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|n| n.trim().parse::<usize>().unwrap()));
                        if got >= end + 4 + length.unwrap_or(0) {
                            break end + 4;
                        }
                    }
                };
                bodies.push(serde_json::from_slice(&request[body_at..got]).unwrap());
                let body: String = events.iter().map(|e| format!("data: {e}\n\n")).collect();
                write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}", body.len())
                    .unwrap();
            }
            bodies
        });
        (url, served)
    }

    /// The inbox and the jobs are the process's: tests that use them take turns.
    pub(crate) static SHARED: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn tool_round() -> Vec<&'static str> {
        vec![
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"t1","name":"bash","input":{}}}"#,
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"command\": \"echo hi\"}"}}"#,
            r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":5}}"#,
        ]
    }

    fn answer_round() -> Vec<&'static str> {
        vec![
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"ok"}}"#,
            r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":1}}"#,
        ]
    }

    #[test]
    fn what_the_user_writes_mid_turn_goes_with_the_next_tool_result() {
        let _turn = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        let (url, served) = stand_in(vec![tool_round(), answer_round()]);
        let mut agent = Agent::with(vec![Box::new(anthropic::Anthropic::new(api::Client::at("key", "", &url)))], std::env::temp_dir());
        agent.current.1 = "a model".into();
        let mut events = vec![];
        let (mine, other) = (agent.inbox(), inbox::Inbox::default());
        other.steer("for another conversation");
        agent.run("go", &AtomicBool::new(false), &mut |e| {
            if matches!(e, Event::ToolCall { .. }) {
                mine.steer("use python instead");
            }
            events.push(e);
        });
        let bodies = served.join().unwrap();
        let result = bodies[1]["messages"][2]["content"][0]["content"].as_str().unwrap().to_string();
        assert!(result.starts_with("hi") && result.contains("use python instead"), "{result}");
        assert!(events.iter().any(|e| matches!(e, Event::Steered(said) if said == &["use python instead"])));
        assert!(!result.contains("another conversation"), "{result}");
        assert!(mine.take().is_empty());
        assert_eq!(other.take(), [inbox::Waiting::User("for another conversation".into())]);
    }

    #[test]
    fn what_interrupts_a_turn_is_left_for_the_next_one() {
        let (url, served) = stand_in(vec![tool_round()]);
        let mut agent = Agent::with(vec![Box::new(anthropic::Anthropic::new(api::Client::at("key", "", &url)))], std::env::temp_dir());
        agent.current.1 = "a model".into();
        let (mine, cancel) = (agent.inbox(), AtomicBool::new(false));
        let mut events = vec![];
        agent.run("go", &cancel, &mut |e| {
            if matches!(e, Event::ToolCall { .. }) {
                cancel.store(true, std::sync::atomic::Ordering::SeqCst);
                mine.steer("do this instead");
            }
            events.push(e);
        });
        served.join().unwrap();
        assert!(!events.iter().any(|e| matches!(e, Event::Steered(_))), "a stopped turn is handed nothing");
        assert!(matches!(events.last(), Some(Event::Done { left }) if left == &["do this instead"]), "{events:?}");
    }

    #[test]
    fn a_steer_can_be_taken_back_before_it_is_handed_over() {
        let inbox = inbox::Inbox::default();
        inbox.steer("one");
        inbox.steer("two");
        inbox.note("a job ended");
        assert!(inbox.withdraw("one") && !inbox.withdraw("one"));
        assert_eq!(inbox.take(), [inbox::Waiting::User("two".into()), inbox::Waiting::Note("a job ended".into())]);
    }

    #[test]
    fn a_background_job_runs_on_and_its_end_is_told() {
        let (mine, other) = (inbox::Inbox::default(), inbox::Inbox::default());
        let (jobs, theirs) = (jobs::Jobs::new(mine.clone(), |_| {}), jobs::Jobs::new(other.clone(), |_| {}));
        let (no, dir) = (AtomicBool::new(false), std::env::temp_dir());
        let started = tools::run("bash", &json!({"command": "echo one; sleep 0.3; echo two", "background": true}), &dir, &jobs, &no).unwrap();
        let id: u64 = started.split_whitespace().nth(3).unwrap().trim_end_matches('.').parse().unwrap();
        assert!(tools::run("jobs", &json!({"action": "list"}), &dir, &jobs, &no).unwrap().contains("running"));
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while jobs.all().iter().any(|j| j.id == id && j.ended.is_none()) && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let out = tools::run("jobs", &json!({"action": "output", "id": id}), &dir, &jobs, &no).unwrap();
        assert!(out.contains("exit code 0") && out.contains("one\ntwo"), "{out}");
        assert!(other.take().is_empty(), "another conversation isn't told");
        assert_eq!(tools::run("jobs", &json!({"action": "list"}), &dir, &theirs, &no).unwrap(), "No background jobs.");
        assert!(tools::run("jobs", &json!({"action": "output", "id": id}), &dir, &theirs, &no).is_err());
        let told = inbox::render(&mine.take());
        assert!(told.contains(&format!("Background job {id}")) && told.contains("exit code 0"), "{told}");
    }

    #[test]
    fn what_a_job_left_running_goes_with_its_conversation() {
        let jobs = jobs::Jobs::default();
        let (no, dir) = (AtomicBool::new(false), std::env::temp_dir());
        let pid = dir.join(format!("tau-left-{}", std::process::id()));
        let command = format!("sleep 30 & echo $! > {}", pid.display());
        tools::run("bash", &json!({"command": command, "background": true}), &dir, &jobs, &no).unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while jobs.running() > 0 && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let left: i32 = std::fs::read_to_string(&pid).unwrap().trim().parse().unwrap();
        assert_eq!(unsafe { libc::kill(left, 0) }, 0, "still running after its job ended");
        jobs.kill();
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(
            std::process::Command::new("ps")
                .args(["-p", &left.to_string(), "-o", "stat="])
                .output()
                .unwrap()
                .stdout
                .trim_ascii()
                .first()
                .is_none_or(|&s| s == b'Z'),
            "killed"
        );
        std::fs::remove_file(pid).ok();
    }

    /// An OpenAI-style server: a reply per round, its chunks as server-sent events.
    fn openai_round(chunks: &[&str]) -> Vec<&'static str> {
        chunks.iter().map(|c| &*Box::leak(c.to_string().into_boxed_str())).chain(["[DONE]"]).collect()
    }

    #[test]
    fn an_openai_style_server_runs_tools_too() {
        let _turn = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        let (url, served) = stand_in(vec![
            openai_round(&[
                r#"{"choices":[{"delta":{"content":"Looking."}}]}"#,
                r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"bash","arguments":"{\"command\": "}}]}}]}"#,
                r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"echo hi\"}"}}]},"finish_reason":"tool_calls"}]}"#,
            ]),
            openai_round(&[
                r#"{"choices":[{"delta":{"content":"It says hi."},"finish_reason":"stop"}]}"#,
                r#"{"choices":[],"usage":{"prompt_tokens":20,"completion_tokens":4}}"#,
            ]),
        ]);
        let mut local = openai::OpenAi::new("local", &url, None);
        let mut events = vec![];
        let dir = std::env::temp_dir();
        local.run("tiny", "what does echo say?", &Turn::new("be brief", &dir), &AtomicBool::new(false), &mut |e| events.push(e));
        let bodies = served.join().unwrap();
        assert!(events.iter().any(|e| matches!(e, Event::ToolResult { output, error: false, .. } if output == "hi")));
        assert!(events.iter().any(|e| matches!(e, Event::Usage { written: 4, .. })));
        let second = bodies[1]["messages"].as_array().unwrap();
        assert_eq!(second[0]["role"], "system");
        assert_eq!(second[2]["tool_calls"][0]["function"]["arguments"], "{\"command\": \"echo hi\"}");
        assert_eq!(second[3]["role"], "tool");
        assert_eq!(second[3]["content"], "hi");
        assert_eq!(bodies[0]["tools"][3]["function"]["name"], "bash", "tau's tools, as functions");
    }

    #[test]
    fn another_provider_gets_the_conversation_so_far() {
        let _turn = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        let answer = |text: &str| openai_round(&[&format!(r#"{{"choices":[{{"delta":{{"content":"{text}"}},"finish_reason":"stop"}}]}}"#)]);
        let (one, first) = stand_in(vec![answer("Paris.")]);
        let (two, second) = stand_in(vec![answer("About two million.")]);
        let providers: Vec<Box<dyn Provider>> = vec![Box::new(openai::OpenAi::new("one", &one, None)), Box::new(openai::OpenAi::new("two", &two, None))];
        let mut agent = Agent::with(providers, std::env::temp_dir());
        agent.models =
            ["one", "two"].iter().map(|p| Model { provider: p.to_string(), id: "m".into(), resolved: None, name: "m".into(), about: String::new() }).collect();
        assert!(agent.set_model("m").unwrap_err().contains("one/m or two/m"), "a name two providers have is asked about");
        assert_eq!(agent.set_model("one/m").unwrap(), "one/m");
        agent.run("What's the capital of France?", &AtomicBool::new(false), &mut |_| {});
        assert_eq!(agent.set_model("two/m").unwrap(), "two/m");
        agent.run("How many live there?", &AtomicBool::new(false), &mut |_| {});
        first.join().unwrap();
        let asked = second.join().unwrap()[0]["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap().to_string();
        assert!(asked.contains("capital of France") && asked.contains("Paris.") && asked.ends_with("How many live there?"), "{asked}");
    }

    #[test]
    fn tools_are_only_those_given_and_may_be_refused() {
        let _turn = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        let no = AtomicBool::new(false);
        let call = |turn: &Turn, name: &str| provider::call_tool("1", name, &json!({"command": "echo hi"}), turn, &no, &mut |_| {});
        let mut turn = Turn::new("", &std::env::temp_dir());
        turn.setup.tools = Some(vec!["read".into()]);
        assert!(call(&turn, "bash").0.contains("no tool `bash`"), "even if the model asks for it");
        assert_eq!(turn.tools().as_array().unwrap().len(), 1);

        turn.setup = Setup { approve: true, ..Setup::default() };
        turn.gate = &|_, _, _| Verdict::Refuse("not now".into());
        assert_eq!((call(&turn, "bash").0.as_str(), call(&turn, "bash").2), ("not now", true));

        turn.setup = Setup::default();
        assert_eq!(call(&turn, "bash").0, "hi");
    }

    #[test]
    fn a_resumed_conversation_is_told_the_inbox_id_once() {
        let _turn = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        let answer = || openai_round(&[r#"{"choices":[{"delta":{"content":"ok"},"finish_reason":"stop"}]}"#]);
        let (url, served) = stand_in(vec![answer(), answer(), answer()]);
        let agent = || {
            let mut agent = Agent::with(vec![Box::new(openai::OpenAi::new("one", &url, None))], std::env::temp_dir());
            agent.current.1 = "m".into();
            agent
        };
        let no = AtomicBool::new(false);
        let mut first = agent();
        first.run("a", &no, &mut |_| {});
        let mut saved = first.save();
        saved["inbox"] = "tau-inbox-of-another-run".into();
        let mut second = agent();
        second.restore(&saved);
        second.run("b", &no, &mut |_| {});
        second.run("c", &no, &mut |_| {});
        let asked: Vec<String> =
            served.join().unwrap().iter().map(|body| body["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap().to_string()).collect();
        assert_eq!((asked[0].as_str(), asked[2].as_str()), ("a", "c"));
        assert!(asked[1].contains(inbox::tag()) && asked[1].ends_with("b"), "{}", asked[1]);
    }

    #[test]
    fn a_tool_call_runs_and_its_result_goes_back() {
        let _turn = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        let (url, served) = stand_in(vec![
            vec![
                r#"{"type":"message_start","message":{"usage":{"input_tokens":10}}}"#,
                r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
                r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Let me look."}}"#,
                r#"{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"t1","name":"bash","input":{}}}"#,
                r#"{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"command\": \"echo "}}"#,
                r#"{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"hello\"}"}}"#,
                r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":5}}"#,
            ],
            vec![
                r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
                r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"It says hello."}}"#,
                r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":4}}"#,
            ],
        ]);
        let mut agent = Agent::with(vec![Box::new(anthropic::Anthropic::new(api::Client::at("key", "", &url)))], std::env::temp_dir());
        agent.current.1 = "a model".into();
        let mut events = vec![];
        agent.run("what does echo say?", &AtomicBool::new(false), &mut |e| events.push(e));
        let bodies = served.join().unwrap();

        let text: String = events.iter().filter_map(|e| if let Event::Text(t) = e { Some(t.as_str()) } else { None }).collect();
        assert_eq!(text, "Let me look.It says hello.");
        assert!(events.iter().any(|e| matches!(e, Event::ToolCall { name, summary, .. } if name == "bash" && summary == "echo hello")));
        assert!(events.iter().any(|e| matches!(e, Event::ToolResult { output, error: false, .. } if output == "hello")));
        assert!(matches!(events.last(), Some(Event::Done { .. })));

        let second = bodies[1]["messages"].as_array().unwrap();
        assert_eq!(second.len(), 3);
        assert_eq!(second[1]["content"][1]["input"]["command"], "echo hello");
        assert_eq!(second[2]["content"][0]["type"], "tool_result");
        assert_eq!(second[2]["content"][0]["content"], "hello");
        assert_eq!(agent.transcript.render().matches("<user>").count(), 1, "and the turn is kept");
    }
}
