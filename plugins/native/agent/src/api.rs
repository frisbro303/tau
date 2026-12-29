//! Claude's Messages API, streamed: one request, and the reply assembled from
//! its server-sent events, its text handed over as it comes.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

const URL: &str = "https://api.anthropic.com/v1/messages";
const VERSION: &str = "2023-06-01";
const MAX_TOKENS: u32 = 32000;

pub struct Client {
    agent: ureq::Agent,
    key: String,
    pub model: String,
    url: String,
}

/// What a reply was: its content blocks, as they go back into the conversation, and why it stopped.
#[derive(Debug, Default)]
pub struct Reply {
    pub content: Vec<Value>,
    pub stop_reason: String,
    /// Tokens read (the prompt, cached or not) and written.
    pub usage: (u64, u64),
}

/// A content block, while it's being streamed.
enum Block {
    Text(String),
    ToolUse {
        id: String,
        name: String,
        json: String,
    },
    /// Thinking, and anything newer: kept as it started, with what streams into it.
    Other(Value),
}

impl Client {
    pub fn new(key: &str, model: &str) -> Self {
        Self::at(key, model, URL)
    }

    pub fn at(key: &str, model: &str, url: &str) -> Self {
        Self { agent: crate::sse::client(Duration::from_secs(600)), key: key.to_string(), model: model.to_string(), url: url.to_string() }
    }

    /// Ask once: `on_text` hears the text as it streams, and the thinking, marked `true`. Returns what's been
    /// assembled so far when `cancel` is set (with stop reason `cancelled`).
    pub fn ask(&self, system: &str, tools: &Value, messages: &[Value], cancel: &AtomicBool, on_text: &mut dyn FnMut(&str, bool)) -> Result<Reply, String> {
        let body = json!({
            "model": self.model,
            "max_tokens": MAX_TOKENS,
            "stream": true,
            "system": [{ "type": "text", "text": system, "cache_control": { "type": "ephemeral" } }],
            "tools": tools,
            // The conversation so far is resent each round: cached up to its end.
            "cache_control": { "type": "ephemeral" },
            "messages": messages,
        });
        let response = self
            .agent
            .post(&self.url)
            .header("x-api-key", &self.key)
            .header("anthropic-version", VERSION)
            .send_json(&body)
            .map_err(|e| format!("couldn't reach the Claude API: {e}"))?;
        let mut stream = Stream::default();
        for data in crate::sse::data(response, "Claude API")? {
            if cancel.load(Ordering::SeqCst) {
                stream.reply.stop_reason = "cancelled".into();
                break;
            }
            if let Ok(event) = serde_json::from_str::<Value>(&data?) {
                stream.take(&event, on_text)?;
            }
        }
        let Stream { blocks, mut reply } = stream;
        reply.content = blocks.into_iter().filter_map(into_json).collect();
        Ok(reply)
    }
}

#[derive(Default)]
struct Stream {
    blocks: Vec<Block>,
    reply: Reply,
}

impl Stream {
    fn take(&mut self, event: &Value, on_text: &mut dyn FnMut(&str, bool)) -> Result<(), String> {
        match event["type"].as_str().unwrap_or_default() {
            "message_start" => self.reply.usage.0 = tokens_in(&event["message"]["usage"]),
            "content_block_start" => self.start(&event["content_block"], on_text),
            "content_block_delta" => self.delta(&event["delta"], on_text),
            "message_delta" => {
                if let Some(reason) = event["delta"]["stop_reason"].as_str() {
                    self.reply.stop_reason = reason.to_string();
                }
                if let Some(written) = event["usage"]["output_tokens"].as_u64() {
                    self.reply.usage.1 = written;
                }
            }
            "error" => return Err(event["error"]["message"].as_str().unwrap_or("Claude API error").to_string()),
            _ => {}
        }
        Ok(())
    }

    fn start(&mut self, block: &Value, on_text: &mut dyn FnMut(&str, bool)) {
        if matches!(block["type"].as_str(), Some("thinking" | "redacted_thinking")) {
            on_text("", true);
        }
        self.blocks.push(match block["type"].as_str() {
            Some("text") => Block::Text(block["text"].as_str().unwrap_or_default().to_string()),
            Some("tool_use") => Block::ToolUse {
                id: block["id"].as_str().unwrap_or_default().to_string(),
                name: block["name"].as_str().unwrap_or_default().to_string(),
                json: String::new(),
            },
            _ => Block::Other(block.clone()),
        });
    }

    fn delta(&mut self, delta: &Value, on_text: &mut dyn FnMut(&str, bool)) {
        match (self.blocks.last_mut(), delta["type"].as_str()) {
            (Some(Block::Text(text)), Some("text_delta")) => {
                let piece = delta["text"].as_str().unwrap_or_default();
                text.push_str(piece);
                on_text(piece, false);
            }
            (Some(Block::ToolUse { json, .. }), Some("input_json_delta")) => json.push_str(delta["partial_json"].as_str().unwrap_or_default()),
            (Some(Block::Other(block)), Some("thinking_delta")) => {
                on_text(delta["thinking"].as_str().unwrap_or_default(), true);
                append(block, "thinking", delta["thinking"].as_str());
            }
            (Some(Block::Other(block)), Some("signature_delta")) => append(block, "signature", delta["signature"].as_str()),
            _ => {}
        }
    }
}

fn append(block: &mut Value, key: &str, piece: Option<&str>) {
    let now = block[key].as_str().unwrap_or_default().to_string();
    block[key] = Value::String(now + piece.unwrap_or_default());
}

fn into_json(block: Block) -> Option<Value> {
    match block {
        Block::Text(text) if text.is_empty() => None,
        Block::Text(text) => Some(json!({ "type": "text", "text": text })),
        Block::ToolUse { id, name, json } => {
            let input = if json.trim().is_empty() { json!({}) } else { serde_json::from_str(&json).unwrap_or_else(|_| json!({})) };
            Some(json!({ "type": "tool_use", "id": id, "name": name, "input": input }))
        }
        Block::Other(block) => Some(block),
    }
}

/// All the prompt's tokens: those read fresh, from the cache, and written to it.
pub(crate) fn tokens_in(usage: &Value) -> u64 {
    ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"].iter().filter_map(|k| usage[k].as_u64()).sum()
}

/// A model asked once, as `agent.ask` says: its reply's text, or with `line`, its first line.
pub fn once(ask: &tau_protocol::calls::agent::Ask, stop: &AtomicBool) -> Result<String, tau_protocol::Error> {
    static CLIENTS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<Client>>>> = std::sync::OnceLock::new();
    let model = Some(ask.model.as_str()).filter(|model| !model.is_empty()).ok_or("missing `model`")?;
    let (prompt, instructions, line) = (ask.prompt.as_str(), ask.instructions.as_str(), ask.line);
    let client = {
        let mut clients = CLIENTS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
        match clients.get(model) {
            Some(client) => client.clone(),
            None => {
                let key = key().ok_or_else(|| tau_protocol::Error::new(tau_protocol::ErrorKind::Unavailable, "there's no Anthropic API key"))?;
                let client = std::sync::Arc::new(Client::new(&key, model));
                clients.insert(model.to_string(), client.clone());
                client
            }
        }
    };
    let mut said = String::new();
    client.ask(instructions, &json!([]), &[json!({ "role": "user", "content": prompt })], stop, &mut |piece, thinking| {
        if !thinking {
            said.push_str(piece);
            if line && said.contains('\n') {
                stop.store(true, Ordering::SeqCst);
            }
        }
    })?;
    Ok(match line {
        true => said.lines().next().unwrap_or_default().to_string(),
        false => said,
    })
}

/// The key: `ANTHROPIC_API_KEY`, else the one ghostwrite keeps in the Keychain
/// (an app opened from the Finder doesn't see the shell's environment).
pub fn key() -> Option<String> {
    if let Ok(key) = std::env::var("ANTHROPIC_API_KEY")
        && !key.trim().is_empty()
    {
        return Some(key.trim().to_string());
    }
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("/usr/bin/security")
            .args(["find-generic-password", "-s", "app.ghostwrite.Ghostwrite.anthropic-api-key", "-a", "default", "-w"])
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        let key = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if out.status.success() && !key.is_empty() {
            return Some(key);
        }
    }
    None
}
