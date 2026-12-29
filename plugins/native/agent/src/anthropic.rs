//! `anthropic`: Claude's Messages API, with an API key. The loop is tau's: ask, run the
//! tools the model calls, ask again.

use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};

use crate::provider::{Model, Provider, Turn, call_tool};
use crate::{Event, api};

/// Claude's models, as the API knows them.
const MODELS: &[(&str, &str)] =
    &[("claude-opus-5-5", "Opus 5.5"), ("claude-sonnet-5-5", "Sonnet 5.5"), ("claude-haiku-5-5", "Haiku 5.5"), ("claude-fable-5-1", "Fable 5.1")];

pub struct Anthropic {
    client: api::Client,
    pub(crate) messages: Vec<Value>,
    written: u64,
}

impl Anthropic {
    pub fn new(client: api::Client) -> Self {
        Self { client, messages: vec![], written: 0 }
    }
}

impl Provider for Anthropic {
    fn name(&self) -> &str {
        "anthropic"
    }

    fn models(&mut self) -> Result<Vec<Model>, String> {
        Ok(MODELS
            .iter()
            .map(|(id, name)| Model {
                provider: self.name().into(),
                id: id.to_string(),
                resolved: None,
                name: name.to_string(),
                about: "with your API key".into(),
            })
            .collect())
    }

    fn clear(&mut self) {
        self.messages.clear();
    }

    fn save(&self) -> Value {
        json!(self.messages)
    }

    fn restore(&mut self, saved: &Value) {
        self.messages = saved.as_array().cloned().unwrap_or_default();
    }

    fn run(&mut self, model: &str, prompt: &str, turn: &Turn, cancel: &AtomicBool, emit: &mut dyn FnMut(Event)) {
        self.client.model = model.to_string();
        push_user(&mut self.messages, vec![json!({ "type": "text", "text": prompt })]);
        let tools = turn.tools();
        loop {
            let reply = match self.client.ask(&turn.system, &tools, &self.messages, cancel, &mut |text, thinking| {
                emit(if thinking { Event::Thinking(text.to_string()) } else { Event::Text(text.to_string()) })
            }) {
                Ok(reply) => reply,
                Err(e) => return emit(Event::Error(e)),
            };
            self.written += reply.usage.1;
            emit(Event::Usage { context: reply.usage.0 + reply.usage.1, written: self.written });
            // A reply cut short is dropped: its tool calls would have no results.
            if reply.stop_reason == "cancelled" {
                return;
            }
            let calls: Vec<Value> = reply.content.iter().filter(|b| b["type"] == "tool_use").cloned().collect();
            if !reply.content.is_empty() {
                self.messages.push(json!({ "role": "assistant", "content": reply.content }));
            }
            if calls.is_empty() {
                if reply.stop_reason == "max_tokens" {
                    emit(Event::Error("the reply hit the token limit".into()));
                }
                return;
            }
            let mut results = vec![];
            for call in &calls {
                let id = call["id"].as_str().unwrap_or_default();
                let (output, picture, error) = call_tool(id, call["name"].as_str().unwrap_or_default(), &call["input"], turn, cancel, emit);
                let content = match picture {
                    Some(p) => json!([
                        { "type": "text", "text": output },
                        { "type": "image", "source": { "type": "base64", "media_type": p.mime, "data": p.data } },
                    ]),
                    None => json!(output),
                };
                results.push(json!({ "type": "tool_result", "tool_use_id": id, "content": content, "is_error": error }));
            }
            push_user(&mut self.messages, results);
            if cancel.load(Ordering::SeqCst) {
                return;
            }
        }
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
