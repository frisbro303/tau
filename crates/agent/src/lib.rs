//! The agent: a conversation with the model, which asks for tools, has them
//! run, and goes on until it answers without asking for any.
//!
//! - [`sdk`]: Claude through the Agent SDK, under the user's Claude login (the default)
//! - [`api`]: Claude's Messages API, streamed, with an API key
//! - [`tools`]: read, write, edit, bash: the only tools, whichever way Claude is reached
//!
//! It blocks: run it on a thread of its own, and hear what happens through [`Event`]s.

pub mod api;
pub mod sdk;
pub mod tools;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};

pub const DEFAULT_MODEL: &str = "claude-sonnet-5-5";

/// What happens while the agent works, as it happens.
#[derive(Debug, Clone)]
pub enum Event {
    /// More of the model's text.
    Text(String),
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
         - Be concise; show file paths clearly.\n\n\
         Working directory: {}\nPlatform: {}",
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

    #[test]
    fn a_tool_call_runs_and_its_result_goes_back() {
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
