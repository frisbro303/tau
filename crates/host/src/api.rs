//! Claude's Messages API, streamed: one request, and the reply assembled from
//! its server-sent events, its text handed over as it comes.

use std::io::{BufRead as _, BufReader};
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
        let agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(600))).build().into();
        Self { agent, key: key.to_string(), model: model.to_string(), url: url.to_string() }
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
        let status = response.status();
        let mut reader = BufReader::new(response.into_body().into_reader());
        if !status.is_success() {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut reader, &mut text).ok();
            let message = serde_json::from_str::<Value>(&text).ok().and_then(|v| v["error"]["message"].as_str().map(str::to_string)).unwrap_or(text);
            return Err(format!("Claude API {status}: {message}"));
        }

        let mut blocks: Vec<Block> = vec![];
        let mut reply = Reply::default();
        for line in reader.lines() {
            if cancel.load(Ordering::SeqCst) {
                reply.stop_reason = "cancelled".into();
                break;
            }
            let line = line.map_err(|e| e.to_string())?;
            let Some(event) = line.strip_prefix("data:").and_then(|data| serde_json::from_str::<Value>(data.trim()).ok()) else { continue };
            match event["type"].as_str().unwrap_or_default() {
                "message_start" => reply.usage.0 = tokens_in(&event["message"]["usage"]),
                "content_block_start" => {
                    let block = &event["content_block"];
                    if matches!(block["type"].as_str(), Some("thinking" | "redacted_thinking")) {
                        on_text("", true);
                    }
                    blocks.push(match block["type"].as_str() {
                        Some("text") => Block::Text(block["text"].as_str().unwrap_or_default().to_string()),
                        Some("tool_use") => Block::ToolUse {
                            id: block["id"].as_str().unwrap_or_default().to_string(),
                            name: block["name"].as_str().unwrap_or_default().to_string(),
                            json: String::new(),
                        },
                        _ => Block::Other(block.clone()),
                    });
                }
                "content_block_delta" => {
                    let delta = &event["delta"];
                    match (blocks.last_mut(), delta["type"].as_str()) {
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
                "message_delta" => {
                    if let Some(reason) = event["delta"]["stop_reason"].as_str() {
                        reply.stop_reason = reason.to_string();
                    }
                    if let Some(written) = event["usage"]["output_tokens"].as_u64() {
                        reply.usage.1 = written;
                    }
                }
                "error" => return Err(event["error"]["message"].as_str().unwrap_or("Claude API error").to_string()),
                _ => {}
            }
        }
        reply.content = blocks.into_iter().filter_map(into_json).collect();
        Ok(reply)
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
