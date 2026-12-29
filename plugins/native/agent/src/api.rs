//! Claude's Messages API, streamed: one request, and the reply assembled from
//! its server-sent events, its text handed over as it comes.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::tools::Spec;

const URL: &str = "https://api.anthropic.com/v1/messages";
const VERSION: &str = "2023-06-01";
const MAX_TOKENS: u32 = 32000;

pub struct Client {
    agent: ureq::Agent,
    key: String,
    pub model: String,
    url: String,
}

/// A message of the conversation, as the API has it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: Vec<Content>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
}

/// A content block.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Content {
    Text {
        text: String,
    },
    Image {
        source: Source,
    },
    ToolUse {
        id: String,
        name: String,
        input: Value,
    },
    ToolResult {
        tool_use_id: String,
        content: Output,
        is_error: bool,
    },
    Thinking {
        thinking: String,
        #[serde(default)]
        signature: String,
    },
    /// Anything else (redacted thinking, say, or what's newer): sent back as it came.
    #[serde(untagged)]
    Other(Value),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Source {
    Base64 { media_type: String, data: String },
}

/// What a tool said: its text, or that with a picture.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Output {
    Text(String),
    Blocks(Vec<Content>),
}

/// Why a reply stopped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stop {
    #[default]
    EndTurn,
    ToolUse,
    MaxTokens,
    /// Stopped here, by the user.
    Cancelled,
    #[serde(other)]
    Other,
}

/// What a reply was: its content blocks, as they go back into the conversation, and why it stopped.
#[derive(Debug, Default)]
pub struct Reply {
    pub content: Vec<Content>,
    pub stop: Stop,
    /// Tokens read (the prompt, cached or not) and written.
    pub usage: (u64, u64),
}

#[derive(Serialize)]
struct Request<'a> {
    model: &'a str,
    max_tokens: u32,
    stream: bool,
    system: [System<'a>; 1],
    tools: &'a [Spec],
    /// The conversation so far is resent each round: cached up to its end.
    cache_control: Cache,
    messages: &'a [Message],
}

#[derive(Serialize)]
struct System<'a> {
    r#type: &'static str,
    text: &'a str,
    cache_control: Cache,
}

#[derive(Clone, Copy, Serialize)]
struct Cache {
    r#type: &'static str,
}

const EPHEMERAL: Cache = Cache { r#type: "ephemeral" };

/// A server-sent event of a reply.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Streamed {
    MessageStart {
        message: Started,
    },
    ContentBlockStart {
        content_block: Content,
    },
    ContentBlockDelta {
        delta: Delta,
    },
    MessageDelta {
        delta: Stopping,
        #[serde(default)]
        usage: Option<Written>,
    },
    Error {
        error: Failure,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct Started {
    #[serde(default)]
    usage: Usage,
}

/// The prompt's tokens: those read fresh, from the cache, and written to it.
#[derive(Default, Deserialize)]
struct Usage {
    input_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct Stopping {
    stop_reason: Option<Stop>,
}

#[derive(Deserialize)]
struct Written {
    output_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct Failure {
    message: String,
}

/// What streams into a content block.
#[derive(Deserialize)]
#[serde(tag = "type")]
enum Delta {
    #[serde(rename = "text_delta")]
    Text { text: String },
    #[serde(rename = "input_json_delta")]
    InputJson { partial_json: String },
    #[serde(rename = "thinking_delta")]
    Thinking { thinking: String },
    #[serde(rename = "signature_delta")]
    Signature { signature: String },
    #[serde(other)]
    Other,
}

/// A content block, while it's being streamed.
enum Block {
    Text(String),
    ToolUse {
        id: String,
        name: String,
        json: String,
    },
    Thinking {
        thinking: String,
        signature: String,
    },
    /// Anything else: kept as it started.
    Other(Content),
}

impl Client {
    pub fn new(key: &str, model: &str) -> Self {
        Self::at(key, model, URL)
    }

    pub fn at(key: &str, model: &str, url: &str) -> Self {
        Self { agent: crate::sse::client(Duration::from_secs(600)), key: key.to_string(), model: model.to_string(), url: url.to_string() }
    }

    /// Ask once: `on_text` hears the text as it streams, and the thinking, marked `true`. Returns what's been
    /// assembled so far when `cancel` is set (stopped as [`Stop::Cancelled`]).
    pub fn ask(&self, system: &str, tools: &[Spec], messages: &[Message], cancel: &AtomicBool, on_text: &mut dyn FnMut(&str, bool)) -> Result<Reply, String> {
        let body = Request {
            model: &self.model,
            max_tokens: MAX_TOKENS,
            stream: true,
            system: [System { r#type: "text", text: system, cache_control: EPHEMERAL }],
            tools,
            cache_control: EPHEMERAL,
            messages,
        };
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
                stream.reply.stop = Stop::Cancelled;
                break;
            }
            if let Ok(event) = serde_json::from_str::<Streamed>(&data?) {
                stream.take(event, on_text)?;
            }
        }
        let Stream { blocks, mut reply } = stream;
        reply.content = blocks.into_iter().filter_map(Block::done).collect();
        Ok(reply)
    }
}

#[derive(Default)]
struct Stream {
    blocks: Vec<Block>,
    reply: Reply,
}

impl Stream {
    fn take(&mut self, event: Streamed, on_text: &mut dyn FnMut(&str, bool)) -> Result<(), String> {
        match event {
            Streamed::MessageStart { message } => {
                let Usage { input_tokens, cache_read_input_tokens, cache_creation_input_tokens } = message.usage;
                self.reply.usage.0 = [input_tokens, cache_read_input_tokens, cache_creation_input_tokens].into_iter().flatten().sum();
            }
            Streamed::ContentBlockStart { content_block } => self.start(content_block, on_text),
            Streamed::ContentBlockDelta { delta } => self.delta(delta, on_text),
            Streamed::MessageDelta { delta, usage } => {
                if let Some(stop) = delta.stop_reason {
                    self.reply.stop = stop;
                }
                if let Some(written) = usage.and_then(|usage| usage.output_tokens) {
                    self.reply.usage.1 = written;
                }
            }
            Streamed::Error { error } => return Err(error.message),
            Streamed::Other => {}
        }
        Ok(())
    }

    fn start(&mut self, block: Content, on_text: &mut dyn FnMut(&str, bool)) {
        self.blocks.push(match block {
            Content::Text { text } => Block::Text(text),
            Content::ToolUse { id, name, .. } => Block::ToolUse { id, name, json: String::new() },
            Content::Thinking { thinking, signature } => {
                on_text("", true);
                Block::Thinking { thinking, signature }
            }
            other => {
                if matches!(&other, Content::Other(block) if block["type"] == "redacted_thinking") {
                    on_text("", true);
                }
                Block::Other(other)
            }
        });
    }

    fn delta(&mut self, delta: Delta, on_text: &mut dyn FnMut(&str, bool)) {
        match (self.blocks.last_mut(), delta) {
            (Some(Block::Text(text)), Delta::Text { text: piece }) => {
                text.push_str(&piece);
                on_text(&piece, false);
            }
            (Some(Block::ToolUse { json, .. }), Delta::InputJson { partial_json }) => json.push_str(&partial_json),
            (Some(Block::Thinking { thinking, .. }), Delta::Thinking { thinking: piece }) => {
                on_text(&piece, true);
                thinking.push_str(&piece);
            }
            (Some(Block::Thinking { signature, .. }), Delta::Signature { signature: piece }) => signature.push_str(&piece),
            _ => {}
        }
    }
}

impl Block {
    /// As it goes back into the conversation: none, if it's empty text.
    fn done(self) -> Option<Content> {
        match self {
            Block::Text(text) if text.is_empty() => None,
            Block::Text(text) => Some(Content::Text { text }),
            Block::ToolUse { id, name, json } => {
                let input = serde_json::from_str(&json).ok().filter(Value::is_object).unwrap_or_else(|| Value::Object(Default::default()));
                Some(Content::ToolUse { id, name, input })
            }
            Block::Thinking { thinking, signature } => Some(Content::Thinking { thinking, signature }),
            Block::Other(block) => Some(block),
        }
    }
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
    let asked = [Message { role: Role::User, content: vec![Content::Text { text: prompt.to_string() }] }];
    client.ask(instructions, &[], &asked, stop, &mut |piece, thinking| {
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
