//! `anthropic`: Claude's Messages API, with an API key. The loop is tau's: ask, run the
//! tools the model calls, ask again.

use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;

use crate::Event;
use crate::api::{self, Content, Message, Output, Role, Source, Stop};
use crate::provider::{Model, Provider, Turn, call_tool};

/// Claude's models, as the API knows them.
const MODELS: &[(&str, &str)] =
    &[("claude-opus-5-5", "Opus 5.5"), ("claude-sonnet-5-5", "Sonnet 5.5"), ("claude-haiku-5-5", "Haiku 5.5"), ("claude-fable-5-1", "Fable 5.1")];

pub struct Anthropic {
    client: api::Client,
    pub(crate) messages: Vec<Message>,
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

    /// The conversation, as the API has it.
    fn save(&self) -> Value {
        serde_json::to_value(&self.messages).unwrap_or_default()
    }

    fn restore(&mut self, saved: &Value) {
        self.messages = serde_json::from_value(saved.clone()).unwrap_or_default();
    }

    fn run(&mut self, model: &str, prompt: &str, turn: &Turn, cancel: &AtomicBool, emit: &mut dyn FnMut(Event)) {
        self.client.model = model.to_string();
        push_user(&mut self.messages, vec![Content::Text { text: prompt.to_string() }]);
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
            if reply.stop == Stop::Cancelled {
                return;
            }
            let calls: Vec<(String, String, Value)> = reply
                .content
                .iter()
                .filter_map(|block| match block {
                    Content::ToolUse { id, name, input } => Some((id.clone(), name.clone(), input.clone())),
                    _ => None,
                })
                .collect();
            if !reply.content.is_empty() {
                self.messages.push(Message { role: Role::Assistant, content: reply.content });
            }
            if calls.is_empty() {
                if reply.stop == Stop::MaxTokens {
                    emit(Event::Error("the reply hit the token limit".into()));
                }
                return;
            }
            let mut results = vec![];
            for (id, name, input) in calls {
                let (output, picture, error) = call_tool(&id, &name, &input, turn, cancel, emit);
                let content = match picture {
                    Some(p) => {
                        Output::Blocks(vec![Content::Text { text: output }, Content::Image { source: Source::Base64 { media_type: p.mime, data: p.data } }])
                    }
                    None => Output::Text(output),
                };
                results.push(Content::ToolResult { tool_use_id: id, content, is_error: error });
            }
            push_user(&mut self.messages, results);
            if cancel.load(Ordering::SeqCst) {
                return;
            }
        }
    }
}

/// Add to the user's side: after a stop the conversation may already end on it.
fn push_user(messages: &mut Vec<Message>, mut content: Vec<Content>) {
    match messages.last_mut() {
        Some(last) if last.role == Role::User => last.content.append(&mut content),
        _ => messages.push(Message { role: Role::User, content }),
    }
}
