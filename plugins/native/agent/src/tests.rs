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
                    let length = text.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|n| n.trim().parse::<usize>().unwrap()));
                    if got >= end + 4 + length.unwrap_or(0) {
                        break end + 4;
                    }
                }
            };
            bodies.push(serde_json::from_slice(&request[body_at..got]).unwrap());
            let body: String = events.iter().map(|e| format!("data: {e}\n\n")).collect();
            write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}", body.len()).unwrap();
        }
        bodies
    });
    (url, served)
}

/// The inbox and the jobs are the process's: tests that use them take turns.
static SHARED: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn tool_round() -> Vec<&'static str> {
    vec![
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"t1","name":"echo","input":{}}}"#,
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
    agent.commands = std::sync::Arc::new(Echo);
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
    agent.commands = std::sync::Arc::new(Echo);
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
fn an_openai_style_server_runs_tools_too() {
    let _turn = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    let (url, served) = stand_in(vec![
        openai_round(&[
            r#"{"choices":[{"delta":{"content":"Looking."}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"echo","arguments":"{\"command\": "}}]}}]}"#,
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
    let mut turn = Turn::new("be brief", &dir);
    turn.commands = std::sync::Arc::new(Echo);
    local.run("tiny", "what does echo say?", &turn, &AtomicBool::new(false), &mut |e| events.push(e));
    let bodies = served.join().unwrap();
    assert!(events.iter().any(|e| matches!(e, Event::ToolResult { output, error: false, .. } if output == "hi")));
    assert!(events.iter().any(|e| matches!(e, Event::Usage { written: 4, .. })));
    let second = bodies[1]["messages"].as_array().unwrap();
    assert_eq!(second[0]["role"], "system");
    assert_eq!(second[2]["tool_calls"][0]["function"]["arguments"], "{\"command\": \"echo hi\"}");
    assert_eq!(second[3]["role"], "tool");
    assert_eq!(second[3]["content"], "hi");
    assert_eq!(bodies[0]["tools"][1]["function"]["name"], "echo", "its tools, as functions");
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

/// An OpenAI-style server: a reply per round, its chunks as server-sent events.
fn openai_round(chunks: &[&str]) -> Vec<&'static str> {
    chunks.iter().map(|c| &*Box::leak(c.to_string().into_boxed_str())).chain(["[DONE]"]).collect()
}

/// A tool, `echo`, that says what it's given.
struct Echo;

impl tools::Tools for Echo {
    fn schema(&self, allowed: Option<&[String]>) -> Vec<tools::Spec> {
        let all = vec![tools::Spec { name: "echo".into(), description: String::new(), input_schema: json!({ "type": "object" }) }];
        all.into_iter().filter(|_| allowed.is_none_or(|allowed| allowed.iter().any(|tool| tool == "test.echo"))).collect()
    }

    fn call(&self, _: &str, input: &serde_json::Value, _: &AtomicBool, _: &inbox::Inbox) -> tools::Said {
        let command = input["command"].as_str().unwrap_or_default();
        tools::Said { text: command.strip_prefix("echo ").unwrap_or(command).into(), ..Default::default() }
    }

    fn proposed(&self, _: &str, _: &serde_json::Value) -> Option<String> {
        None
    }

    fn summary(&self, _: &str, input: &serde_json::Value) -> String {
        input["command"].as_str().unwrap_or_default().into()
    }

    fn asks(&self, _: &str) -> bool {
        false
    }

    fn skill(&self, _: &str) -> Option<String> {
        None
    }

    fn skills(&self) -> Vec<(String, String)> {
        vec![]
    }
}

#[test]
fn tools_are_only_those_given_and_may_be_refused() {
    let _turn = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    let no = AtomicBool::new(false);
    let call = |turn: &Turn, name: &str| provider::call_tool("1", name, &json!({"command": "hi"}), turn, &no, &mut |_| {});
    let mut turn = Turn::new("", &std::env::temp_dir());
    turn.commands = std::sync::Arc::new(Echo);
    turn.setup.tools = Some(vec!["describe".into()]);
    assert!(call(&turn, "echo").0.contains("no tool `echo`"), "even if the model asks for it");
    assert_eq!(turn.tools().len(), 1);

    turn.setup = Setup { approve: true, ..Setup::default() };
    turn.gate = &|_, _, _| Verdict::Refuse("not now".into());
    assert_eq!((call(&turn, "echo").0.as_str(), call(&turn, "echo").2), ("not now", true));

    turn.setup = Setup::default();
    assert_eq!(call(&turn, "echo").0, "hi");
}

#[test]
fn a_resumed_conversation_is_told_the_inbox_id_once() {
    let _turn = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    let answer = || openai_round(&[r#"{"choices":[{"delta":{"content":"ok"},"finish_reason":"stop"}]}"#]);
    let (url, served) = stand_in(vec![answer(), answer(), answer()]);
    let agent = || {
        let mut agent = Agent::with(vec![Box::new(openai::OpenAi::new("one", &url, None))], std::env::temp_dir());
        agent.commands = std::sync::Arc::new(Echo);
        agent.current.1 = "m".into();
        agent
    };
    let no = AtomicBool::new(false);
    let mut first = agent();
    first.run("a", &no, &mut |_| {});
    let mut saved = first.save();
    saved.inbox = Some("tau-inbox-of-another-run".into());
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
            r#"{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"t1","name":"echo","input":{}}}"#,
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
    agent.commands = std::sync::Arc::new(Echo);
    agent.current.1 = "a model".into();
    let mut events = vec![];
    agent.run("what does echo say?", &AtomicBool::new(false), &mut |e| events.push(e));
    let bodies = served.join().unwrap();

    let text: String = events.iter().filter_map(|e| if let Event::Text(t) = e { Some(t.as_str()) } else { None }).collect();
    assert_eq!(text, "Let me look.It says hello.");
    assert!(events.iter().any(|e| matches!(e, Event::ToolCall { name, summary, .. } if name == "echo" && summary == "echo hello")));
    assert!(events.iter().any(|e| matches!(e, Event::ToolResult { output, error: false, .. } if output == "hello")));
    assert!(matches!(events.last(), Some(Event::Done { .. })));

    let second = bodies[1]["messages"].as_array().unwrap();
    assert_eq!(second.len(), 3);
    assert_eq!(second[1]["content"][1]["input"]["command"], "echo hello");
    assert_eq!(second[2]["content"][0]["type"], "tool_result");
    assert_eq!(second[2]["content"][0]["content"], "hello");
    assert_eq!(agent.transcript.render().matches("<user>").count(), 1, "and the turn is kept");
}

#[test]
fn a_saved_api_conversation_comes_back_as_it_was() {
    let saved = json!([
        { "role": "user", "content": [{ "type": "text", "text": "look" }] },
        { "role": "assistant", "content": [
            { "type": "thinking", "thinking": "hm", "signature": "s" },
            { "type": "redacted_thinking", "data": "xyz" },
            { "type": "tool_use", "id": "t1", "name": "echo", "input": { "command": "echo hi" } },
        ] },
        { "role": "user", "content": [
            { "type": "tool_result", "tool_use_id": "t1", "content": "hi", "is_error": false },
            { "type": "tool_result", "tool_use_id": "t2", "content": [
                { "type": "text", "text": "a picture" },
                { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "AA==" } },
            ], "is_error": false },
        ] },
    ]);
    let mut anthropic = anthropic::Anthropic::new(api::Client::new("key", ""));
    anthropic.restore(&saved);
    assert!(matches!(&anthropic.messages[1].content[1], api::Content::Other(block) if block["type"] == "redacted_thinking"));
    assert_eq!(anthropic.save(), saved);
}
