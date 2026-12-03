//! The agent: a conversation with the model, which asks for tools, has them
//! run, and goes on until it answers without asking for any.
//!
//! - [`sdk`]: Claude through the Agent SDK, under the user's Claude login (the default)
//! - [`api`]: Claude's Messages API, streamed, with an API key
//! - [`tools`]: read, write, edit, bash, jobs: the only tools, whichever way Claude is reached
//! - [`jobs`]: background jobs
//! - [`inbox`]: what the user wrote while the model works, and notes, handed over at its next step
//!
//! It blocks: run it on a thread of its own, and hear what happens through [`Event`]s.

pub mod api;
pub mod inbox;
pub mod jobs;
pub mod sdk;
pub mod tools;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};

pub const DEFAULT_MODEL: &str = "claude-sonnet-5-5";

/// Claude's models, for `/model`, until the login's own list comes ([`Agent::models`]).
pub const MODELS: &[&str] = &["claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5", "claude-fable-5-1"];

/// A model that can be used: its id (what `/model` takes), the model it stands for (an
/// alias's), and what it's called and for.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub id: String,
    pub resolved: Option<String>,
    pub name: String,
    pub about: String,
}

/// What happens while the agent works, as it happens.
#[derive(Debug, Clone)]
pub enum Event {
    /// More of the model's text.
    Text(String),
    /// What the user wrote while the model worked, handed over to it.
    Steered(Vec<String>),
    /// The model asked for a tool.
    ToolCall {
        id: String,
        name: String,
        summary: String,
    },
    /// What the tool said.
    ToolResult {
        id: String,
        output: String,
        error: bool,
    },
    /// Tokens: the last request's prompt (the context so far), and all written.
    Usage {
        context: u64,
        written: u64,
    },
    Error(String),
    /// The turn is over: the model answered, was stopped, or failed.
    Done,
}

/// How Claude is reached.
enum Backend {
    Sdk(sdk::Sdk),
    Api { client: api::Client, messages: Vec<Value>, written: u64 },
}

pub struct Agent {
    backend: Backend,
    pub cwd: PathBuf,
}

/// What tau tells the model about itself and where it is.
pub fn system(cwd: &Path) -> String {
    format!(
        "You are tau, a coding agent working in the user's project, through tools: read, write, edit, and bash.\n\
         - Look before you change: read files, use bash for ls, rg, find, git.\n\
         - Use edit for targeted changes, write for new files or full rewrites.\n\
         - Be concise; show file paths clearly.\n\
         - Write your replies in Typst markup, not Markdown: tau typesets them with Typst. \
         = Heading, == Subheading; *bold*, _italic_; - bullets, + numbered; `code` and ```rust fenced blocks```; \
         #link(\"https://…\")[text]; math as $x_i^2$ in a line and $ sum_(i=1)^n x_i $ (spaces inside) on its own line, \
         in Typst's math (frac(a, b), sqrt(x), overline(x), alpha, RR, arrows as -> or arrow.r); tables as #table(columns: 2, [a], [b]). \
         Escape a literal * _ $ # @ or < with a backslash. Keep to markup: no #set, #show, #import or loops.\n\n\
         {}\n\n\
         Working directory: {}\nPlatform: {}",
        inbox::explained(),
        cwd.display(),
        std::env::consts::OS
    )
}

impl Agent {
    /// Claude under the user's Claude login, through the Agent SDK.
    pub fn with_login(model: &str, cwd: PathBuf) -> Self {
        Self { backend: Backend::Sdk(sdk::Sdk::new(model, &cwd, system(&cwd))), cwd }
    }

    /// Claude's API, with a key.
    pub fn with_api(client: api::Client, cwd: PathBuf) -> Self {
        Self { backend: Backend::Api { client, messages: vec![], written: 0 }, cwd }
    }

    pub fn model(&self) -> &str {
        match &self.backend {
            Backend::Sdk(sdk) => &sdk.model,
            Backend::Api { client, .. } => &client.model,
        }
    }

    /// The models that can be used: under the login, the ones it has; with an API key, Claude's.
    pub fn models(&mut self) -> Vec<Model> {
        let known = || MODELS.iter().map(|m| Model { id: m.to_string(), resolved: None, name: m.to_string(), about: String::new() }).collect();
        match &mut self.backend {
            Backend::Sdk(sdk) => sdk.models().ok().filter(|m| !m.is_empty()).unwrap_or_else(known),
            Backend::Api { .. } => known(),
        }
    }

    /// Go on with `model`: the conversation carries on.
    pub fn set_model(&mut self, model: &str) {
        match &mut self.backend {
            Backend::Sdk(sdk) => sdk.model = model.to_string(),
            Backend::Api { client, .. } => client.model = model.to_string(),
        }
    }

    /// Forget the conversation.
    pub fn clear(&mut self) {
        match &mut self.backend {
            Backend::Sdk(sdk) => sdk.clear(),
            Backend::Api { messages, .. } => messages.clear(),
        }
    }

    /// One turn: `prompt`, then as many rounds of tools as the model wants.
    pub fn run(&mut self, prompt: &str, cancel: &AtomicBool, emit: &mut dyn FnMut(Event)) {
        let cwd = self.cwd.clone();
        // What came in since the last turn goes with this one.
        let waiting = inbox::take();
        let users: Vec<String> = waiting.iter().filter_map(|w| if let inbox::Waiting::User(t) = w { Some(t.clone()) } else { None }).collect();
        if !users.is_empty() {
            emit(Event::Steered(users));
        }
        let prompt = match (prompt.is_empty(), waiting.is_empty()) {
            (_, true) => prompt.to_string(),
            (true, false) => inbox::render(&waiting),
            (false, false) => format!("{}\n\n{prompt}", inbox::render(&waiting)),
        };
        let prompt = prompt.as_str();
        match &mut self.backend {
            Backend::Sdk(sdk) => sdk.run(prompt, cancel, emit),
            Backend::Api { client, messages, written } => run_api(client, messages, written, &cwd, prompt, cancel, emit),
        }
        emit(Event::Done);
    }
}

/// Add to the user's side: after a stop the conversation may already end on it.
fn push_user(messages: &mut Vec<Value>, mut content: Vec<Value>) {
    match messages.last_mut() {
        Some(last) if last["role"] == "user" => {
            if let Some(blocks) = last["content"].as_array_mut() {
                blocks.append(&mut content);
            }
        }
        _ => messages.push(json!({ "role": "user", "content": content })),
    }
}

/// The loop, with the API: ask, run the tools it calls, ask again.
fn run_api(client: &api::Client, messages: &mut Vec<Value>, written: &mut u64, cwd: &Path, prompt: &str, cancel: &AtomicBool, emit: &mut dyn FnMut(Event)) {
    push_user(messages, vec![json!({ "type": "text", "text": prompt })]);
    let system = system(cwd);
    let tools = tools::schema();
    loop {
        let reply = match client.ask(&system, &tools, messages, cancel, &mut |text| emit(Event::Text(text.to_string()))) {
            Ok(reply) => reply,
            Err(e) => return emit(Event::Error(e)),
        };
        *written += reply.usage.1;
        emit(Event::Usage { context: reply.usage.0 + reply.usage.1, written: *written });
        // A reply cut short is dropped: its tool calls would have no results.
        if reply.stop_reason == "cancelled" {
            return;
        }
        let calls: Vec<Value> = reply.content.iter().filter(|b| b["type"] == "tool_use").cloned().collect();
        if !reply.content.is_empty() {
            messages.push(json!({ "role": "assistant", "content": reply.content }));
        }
        if calls.is_empty() {
            if reply.stop_reason == "max_tokens" {
                emit(Event::Error("the reply hit the token limit".into()));
            }
            return;
        }
        let mut results = vec![];
        for call in &calls {
            let (id, name) = (call["id"].as_str().unwrap_or_default(), call["name"].as_str().unwrap_or_default());
            emit(Event::ToolCall { id: id.into(), name: name.into(), summary: tools::describe(name, &call["input"]) });
            let (output, error) = if cancel.load(Ordering::SeqCst) {
                ("stopped by the user".to_string(), true)
            } else {
                match tools::run(name, &call["input"], cwd, cancel) {
                    Ok(out) => (out, false),
                    Err(out) => (out, true),
                }
            };
            emit(Event::ToolResult { id: id.into(), output: output.clone(), error });
            let (output, steered) = inbox::with_result(&output);
            if !steered.is_empty() {
                emit(Event::Steered(steered));
            }
            results.push(json!({ "type": "tool_result", "tool_use_id": id, "content": output, "is_error": error }));
        }
        push_user(messages, results);
        if cancel.load(Ordering::SeqCst) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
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
        inbox::take();
        let (url, served) = stand_in(vec![tool_round(), answer_round()]);
        let mut agent = Agent::with_api(api::Client::at("key", "a model", &url), std::env::temp_dir());
        let mut events = vec![];
        agent.run("go", &AtomicBool::new(false), &mut |e| {
            if matches!(e, Event::ToolCall { .. }) {
                inbox::steer("use python instead");
            }
            events.push(e);
        });
        let bodies = served.join().unwrap();
        let result = bodies[1]["messages"][2]["content"][0]["content"].as_str().unwrap().to_string();
        assert!(result.starts_with("hi") && result.contains("use python instead"), "{result}");
        assert!(events.iter().any(|e| matches!(e, Event::Steered(said) if said == &["use python instead"])));
        assert!(inbox::take().is_empty());
    }

    #[test]
    fn a_steer_can_be_taken_back_before_it_is_handed_over() {
        let _turn = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        inbox::take();
        inbox::steer("one");
        inbox::steer("two");
        inbox::note("a job ended");
        assert!(inbox::withdraw("one") && !inbox::withdraw("one"));
        assert_eq!(inbox::take(), [inbox::Waiting::User("two".into()), inbox::Waiting::Note("a job ended".into())]);
    }

    #[test]
    fn a_background_job_runs_on_and_its_end_is_told() {
        let _turn = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        inbox::take();
        let no = AtomicBool::new(false);
        let started = tools::run("bash", &json!({"command": "echo one; sleep 0.3; echo two", "background": true}), &std::env::temp_dir(), &no).unwrap();
        let id: u64 = started.split_whitespace().nth(3).unwrap().trim_end_matches('.').parse().unwrap();
        assert!(tools::run("jobs", &json!({"action": "list"}), &std::env::temp_dir(), &no).unwrap().contains("running"));
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while jobs::all().iter().any(|j| j.id == id && j.ended.is_none()) && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let out = tools::run("jobs", &json!({"action": "output", "id": id}), &std::env::temp_dir(), &no).unwrap();
        assert!(out.contains("exit code 0") && out.contains("one\ntwo"), "{out}");
        let told = inbox::render(&inbox::take());
        assert!(told.contains(&format!("Background job {id}")) && told.contains("exit code 0"), "{told}");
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
        let mut agent = Agent::with_api(api::Client::at("key", "a model", &url), std::env::temp_dir());
        let mut events = vec![];
        agent.run("what does echo say?", &AtomicBool::new(false), &mut |e| events.push(e));
        let bodies = served.join().unwrap();

        let text: String = events.iter().filter_map(|e| if let Event::Text(t) = e { Some(t.as_str()) } else { None }).collect();
        assert_eq!(text, "Let me look.It says hello.");
        assert!(events.iter().any(|e| matches!(e, Event::ToolCall { name, summary, .. } if name == "bash" && summary == "echo hello")));
        assert!(events.iter().any(|e| matches!(e, Event::ToolResult { output, error: false, .. } if output == "hello")));
        assert!(matches!(events.last(), Some(Event::Done)));

        let second = bodies[1]["messages"].as_array().unwrap();
        assert_eq!(second.len(), 3);
        assert_eq!(second[1]["content"][1]["input"]["command"], "echo hello");
        assert_eq!(second[2]["content"][0]["type"], "tool_result");
        assert_eq!(second[2]["content"][0]["content"], "hello");
        let Backend::Api { messages, .. } = &agent.backend else { unreachable!() };
        assert_eq!(messages.len(), 4, "and the answer is kept");
    }
}
