//! Servers that speak OpenAI's chat completions: Ollama, LM Studio, vLLM, OpenRouter,
//! OpenAI itself. Streamed, with tau's tools as functions; the loop is tau's.

use std::io::{BufRead as _, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

use crate::provider::{Model, Provider, Turn, call_tool};
use crate::Event;

pub struct OpenAi {
    name: String,
    /// Up to `/v1`: `/chat/completions` and `/models` are under it.
    url: String,
    key: Option<String>,
    agent: ureq::Agent,
    pub(crate) messages: Vec<Value>,
    written: u64,
}

/// A tool call, while it's being streamed.
#[derive(Default)]
struct Call {
    id: String,
    name: String,
    arguments: String,
}

impl OpenAi {
    pub fn new(name: &str, url: &str, key: Option<String>) -> Self {
        let agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(600))).build().into();
        Self { name: name.to_string(), url: url.trim_end_matches('/').to_string(), key, agent, messages: vec![], written: 0 }
    }

    /// The local Ollama, if it's running and has models.
    pub fn ollama() -> Option<Self> {
        let mut ollama = Self::new("ollama", "http://localhost:11434/v1", None);
        ollama.agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_millis(400))).build().into();
        let has = ollama.models().is_ok_and(|m| !m.is_empty());
        has.then(|| Self::new("ollama", "http://localhost:11434/v1", None))
    }

    fn post(&self, path: &str, body: &Value) -> Result<ureq::http::Response<ureq::Body>, String> {
        let mut request = self.agent.post(format!("{}{path}", self.url));
        if let Some(key) = &self.key {
            request = request.header("authorization", &format!("Bearer {key}"));
        }
        request.send_json(body).map_err(|e| format!("couldn't reach {}: {e}", self.name))
    }

    /// One request: the reply's text (streamed to `emit`), the tools it calls, and why it stopped.
    fn ask(&mut self, model: &str, tools: &Value, cancel: &AtomicBool, emit: &mut dyn FnMut(Event)) -> Result<(String, Vec<Call>, String), String> {
        let functions: Vec<Value> = tools
            .as_array()
            .into_iter()
            .flatten()
            .map(|t| json!({ "type": "function", "function": { "name": t["name"], "description": t["description"], "parameters": t["input_schema"] } }))
            .collect();
        let mut body = json!({
            "model": model,
            "messages": self.messages,
            "stream": true,
            "stream_options": { "include_usage": true },
        });
        if !functions.is_empty() {
            body["tools"] = json!(functions);
        }
        let response = self.post("/chat/completions", &body)?;
        let status = response.status();
        let mut reader = BufReader::new(response.into_body().into_reader());
        if !status.is_success() {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut reader, &mut text).ok();
            let message = serde_json::from_str::<Value>(&text).ok().and_then(|v| v["error"]["message"].as_str().map(str::to_string)).unwrap_or(text);
            return Err(format!("{} {status}: {message}", self.name));
        }
        let (mut text, mut calls, mut stop) = (String::new(), Vec::<Call>::new(), String::new());
        for line in reader.lines() {
            if cancel.load(Ordering::SeqCst) {
                return Ok((text, calls, "cancelled".into()));
            }
            let line = line.map_err(|e| e.to_string())?;
            let Some(data) = line.strip_prefix("data:").map(str::trim) else { continue };
            if data == "[DONE]" {
                break;
            }
            let Ok(chunk) = serde_json::from_str::<Value>(data) else { continue };
            if let Some(error) = chunk["error"]["message"].as_str() {
                return Err(error.to_string());
            }
            if let Some(usage) = chunk.get("usage").filter(|u| u.is_object()) {
                let (read, wrote) = (usage["prompt_tokens"].as_u64().unwrap_or(0), usage["completion_tokens"].as_u64().unwrap_or(0));
                self.written += wrote;
                emit(Event::Usage { context: read + wrote, written: self.written });
            }
            let Some(choice) = chunk["choices"].get(0) else { continue };
            let delta = &choice["delta"];
            if let Some(piece) = delta["content"].as_str().filter(|p| !p.is_empty()) {
                text.push_str(piece);
                emit(Event::Text(piece.to_string()));
            }
            for call in delta["tool_calls"].as_array().into_iter().flatten() {
                let at = call["index"].as_u64().unwrap_or(calls.len() as u64) as usize;
                while calls.len() <= at {
                    calls.push(Call::default());
                }
                let slot = &mut calls[at];
                if let Some(id) = call["id"].as_str() {
                    slot.id = id.to_string();
                }
                if let Some(name) = call["function"]["name"].as_str() {
                    slot.name.push_str(name);
                }
                if let Some(arguments) = call["function"]["arguments"].as_str() {
                    slot.arguments.push_str(arguments);
                }
            }
            if let Some(reason) = choice["finish_reason"].as_str() {
                stop = reason.to_string();
            }
        }
        Ok((text, calls, stop))
    }
}

impl Provider for OpenAi {
    fn name(&self) -> &str {
        &self.name
    }

    fn models(&mut self) -> Result<Vec<Model>, String> {
        let mut request = self.agent.get(format!("{}/models", self.url));
        if let Some(key) = &self.key {
            request = request.header("authorization", &format!("Bearer {key}"));
        }
        let mut response = request.call().map_err(|e| format!("couldn't reach {}: {e}", self.name))?;
        let listed: Value = response.body_mut().read_json().map_err(|e| e.to_string())?;
        Ok(listed["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| m["id"].as_str())
            .map(|id| Model { provider: self.name.clone(), id: id.to_string(), resolved: None, name: id.to_string(), about: format!("on {}", self.name) })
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
        // The system prompt leads, whatever's been said.
        match self.messages.first_mut() {
            Some(first) if first["role"] == "system" => first["content"] = json!(turn.system),
            _ => self.messages.insert(0, json!({ "role": "system", "content": turn.system })),
        }
        self.messages.push(json!({ "role": "user", "content": prompt }));
        let tools = turn.tools();
        loop {
            let (text, calls, stop) = match self.ask(model, &tools, cancel, emit) {
                Ok(reply) => reply,
                Err(e) => return emit(Event::Error(e)),
            };
            if stop == "cancelled" {
                return;
            }
            let wire: Vec<Value> =
                calls.iter().map(|c| json!({ "id": c.id, "type": "function", "function": { "name": c.name, "arguments": c.arguments } })).collect();
            let mut said = json!({ "role": "assistant", "content": text });
            if !wire.is_empty() {
                said["tool_calls"] = json!(wire);
            }
            self.messages.push(said);
            if calls.is_empty() {
                if stop == "length" {
                    emit(Event::Error("the reply hit the token limit".into()));
                }
                return;
            }
            // A tool's message is text only: images follow the results, as the user's.
            let mut images = vec![];
            for call in &calls {
                let input = serde_json::from_str::<Value>(&call.arguments).unwrap_or_else(|_| json!({}));
                let (output, picture, _) = call_tool(&call.id, &call.name, &input, turn, cancel, emit);
                self.messages.push(json!({ "role": "tool", "tool_call_id": call.id, "content": output }));
                if let Some(p) = picture {
                    images.push(json!({ "type": "text", "text": output }));
                    images.push(json!({ "type": "image_url", "image_url": { "url": format!("data:{};base64,{}", p.mime, p.data) } }));
                }
            }
            if !images.is_empty() {
                self.messages.push(json!({ "role": "user", "content": images }));
            }
            if cancel.load(Ordering::SeqCst) {
                return;
            }
        }
    }
}
