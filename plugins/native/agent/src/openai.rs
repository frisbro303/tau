//! Servers that speak OpenAI's chat completions: Ollama, LM Studio, vLLM, OpenRouter,
//! OpenAI itself. Streamed, with tau's tools as functions; the loop is tau's.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Event;
use crate::provider::{Model, Provider, Turn, call_tool};
use crate::tools::Spec;

pub struct OpenAi {
    name: String,
    /// Up to `/v1`: `/chat/completions` and `/models` are under it.
    url: String,
    key: Option<String>,
    agent: ureq::Agent,
    pub(crate) messages: Vec<Message>,
    written: u64,
}

/// A message of the conversation, as chat completions have it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "lowercase")]
pub enum Message {
    System {
        content: String,
    },
    User {
        content: Said,
    },
    Assistant {
        content: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tool_calls: Vec<ToolCall>,
    },
    Tool {
        tool_call_id: String,
        content: String,
    },
}

/// What the user says: text, or text and pictures.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Said {
    Text(String),
    Parts(Vec<Part>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Part {
    Text { text: String },
    ImageUrl { image_url: Url },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Url {
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ToolCall {
    Function { id: String, function: Function },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Function {
    pub name: String,
    /// Its input, as JSON text.
    pub arguments: String,
}

#[derive(Serialize)]
struct Request<'a> {
    model: &'a str,
    messages: &'a [Message],
    stream: bool,
    stream_options: StreamOptions,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<Tool<'a>>,
}

#[derive(Serialize)]
struct StreamOptions {
    include_usage: bool,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Tool<'a> {
    Function { function: Described<'a> },
}

#[derive(Serialize)]
struct Described<'a> {
    name: &'a str,
    description: &'a str,
    parameters: &'a Value,
}

/// A chunk of a streamed reply.
#[derive(Deserialize)]
struct Chunk {
    #[serde(default)]
    choices: Option<Vec<Choice>>,
    #[serde(default)]
    usage: Option<Usage>,
    #[serde(default)]
    error: Option<Failure>,
}

#[derive(Deserialize)]
struct Failure {
    message: String,
}

#[derive(Deserialize)]
struct Usage {
    #[serde(default)]
    prompt_tokens: u64,
    #[serde(default)]
    completion_tokens: u64,
}

#[derive(Deserialize)]
struct Choice {
    #[serde(default)]
    delta: Option<Delta>,
    #[serde(default)]
    finish_reason: Option<Finish>,
}

#[derive(Deserialize)]
struct Delta {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    tool_calls: Option<Vec<CallDelta>>,
}

/// A piece of a tool call.
#[derive(Deserialize)]
struct CallDelta {
    #[serde(default)]
    index: Option<usize>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    function: Option<FunctionDelta>,
}

#[derive(Deserialize)]
struct FunctionDelta {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    arguments: Option<String>,
}

/// Why a reply stopped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Finish {
    #[default]
    Stop,
    Length,
    ToolCalls,
    /// Stopped here, by the user.
    Cancelled,
    #[serde(other)]
    Other,
}

/// The models a server lists.
#[derive(Deserialize)]
struct Listed {
    data: Vec<ListedModel>,
}

#[derive(Deserialize)]
struct ListedModel {
    id: String,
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
        let agent = crate::sse::client(Duration::from_secs(600));
        Self { name: name.to_string(), url: url.trim_end_matches('/').to_string(), key, agent, messages: vec![], written: 0 }
    }

    /// The local Ollama, if it's running and has models.
    pub fn ollama() -> Option<Self> {
        let mut ollama = Self::new("ollama", "http://localhost:11434/v1", None);
        ollama.agent = crate::sse::client(Duration::from_millis(400));
        let has = ollama.models().is_ok_and(|m| !m.is_empty());
        has.then(|| Self::new("ollama", "http://localhost:11434/v1", None))
    }

    fn post(&self, path: &str, body: &impl Serialize) -> Result<ureq::http::Response<ureq::Body>, String> {
        let mut request = self.agent.post(format!("{}{path}", self.url));
        if let Some(key) = &self.key {
            request = request.header("authorization", &format!("Bearer {key}"));
        }
        request.send_json(body).map_err(|e| format!("couldn't reach {}: {e}", self.name))
    }

    /// One request: the reply's text (streamed to `emit`), the tools it calls, and why it stopped.
    fn ask(&mut self, model: &str, tools: &[Spec], cancel: &AtomicBool, emit: &mut dyn FnMut(Event)) -> Result<(String, Vec<Call>, Finish), String> {
        let tools =
            tools.iter().map(|t| Tool::Function { function: Described { name: &t.name, description: &t.description, parameters: &t.input_schema } }).collect();
        let body = Request { model, messages: &self.messages, stream: true, stream_options: StreamOptions { include_usage: true }, tools };
        let response = self.post("/chat/completions", &body)?;
        let mut stream = Stream::default();
        for data in crate::sse::data(response, &self.name)? {
            if cancel.load(Ordering::SeqCst) {
                return Ok((stream.text, stream.calls, Finish::Cancelled));
            }
            let data = data?;
            if data == "[DONE]" {
                break;
            }
            let Ok(chunk) = serde_json::from_str::<Chunk>(&data) else { continue };
            if let Some(error) = chunk.error {
                return Err(error.message);
            }
            if let Some(usage) = chunk.usage {
                self.written += usage.completion_tokens;
                emit(Event::Usage { context: usage.prompt_tokens + usage.completion_tokens, written: self.written });
            }
            if let Some(choice) = chunk.choices.and_then(|choices| choices.into_iter().next()) {
                stream.take(choice, emit);
            }
        }
        Ok((stream.text, stream.calls, stream.stop))
    }
}

#[derive(Default)]
struct Stream {
    text: String,
    calls: Vec<Call>,
    stop: Finish,
}

impl Stream {
    fn take(&mut self, choice: Choice, emit: &mut dyn FnMut(Event)) {
        let Delta { content, tool_calls } = choice.delta.unwrap_or(Delta { content: None, tool_calls: None });
        if let Some(piece) = content.filter(|p| !p.is_empty()) {
            self.text.push_str(&piece);
            emit(Event::Text(piece));
        }
        for call in tool_calls.into_iter().flatten() {
            let at = call.index.unwrap_or(self.calls.len());
            while self.calls.len() <= at {
                self.calls.push(Call::default());
            }
            let slot = &mut self.calls[at];
            if let Some(id) = call.id {
                slot.id = id;
            }
            let FunctionDelta { name, arguments } = call.function.unwrap_or(FunctionDelta { name: None, arguments: None });
            slot.name.push_str(&name.unwrap_or_default());
            slot.arguments.push_str(&arguments.unwrap_or_default());
        }
        if let Some(reason) = choice.finish_reason {
            self.stop = reason;
        }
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
        let listed: Listed = response.body_mut().read_json().map_err(|e| e.to_string())?;
        Ok(listed
            .data
            .into_iter()
            .map(|m| Model { provider: self.name.clone(), name: m.id.clone(), id: m.id, resolved: None, about: format!("on {}", self.name) })
            .collect())
    }

    fn clear(&mut self) {
        self.messages.clear();
    }

    /// The conversation, as the server has it.
    fn save(&self) -> Value {
        serde_json::to_value(&self.messages).unwrap_or_default()
    }

    fn restore(&mut self, saved: &Value) {
        self.messages = serde_json::from_value(saved.clone()).unwrap_or_default();
    }

    fn run(&mut self, model: &str, prompt: &str, turn: &Turn, cancel: &AtomicBool, emit: &mut dyn FnMut(Event)) {
        // The system prompt leads, whatever's been said.
        match self.messages.first_mut() {
            Some(Message::System { content }) => *content = turn.system.clone(),
            _ => self.messages.insert(0, Message::System { content: turn.system.clone() }),
        }
        self.messages.push(Message::User { content: Said::Text(prompt.to_string()) });
        let tools = turn.tools();
        loop {
            let (text, calls, stop) = match self.ask(model, &tools, cancel, emit) {
                Ok(reply) => reply,
                Err(e) => return emit(Event::Error(e)),
            };
            if stop == Finish::Cancelled {
                return;
            }
            let tool_calls = calls
                .iter()
                .map(|c| ToolCall::Function { id: c.id.clone(), function: Function { name: c.name.clone(), arguments: c.arguments.clone() } })
                .collect();
            self.messages.push(Message::Assistant { content: text, tool_calls });
            if calls.is_empty() {
                if stop == Finish::Length {
                    emit(Event::Error("the reply hit the token limit".into()));
                }
                return;
            }
            // A tool's message is text only: images follow the results, as the user's.
            let mut images = vec![];
            for call in &calls {
                let input = serde_json::from_str::<Value>(&call.arguments).ok().filter(Value::is_object).unwrap_or_else(|| Value::Object(Default::default()));
                let (output, picture, _) = call_tool(&call.id, &call.name, &input, turn, cancel, emit);
                self.messages.push(Message::Tool { tool_call_id: call.id.clone(), content: output.clone() });
                if let Some(p) = picture {
                    images.push(Part::Text { text: output });
                    images.push(Part::ImageUrl { image_url: Url { url: format!("data:{};base64,{}", p.mime, p.data) } });
                }
            }
            if !images.is_empty() {
                self.messages.push(Message::User { content: Said::Parts(images) });
            }
            if cancel.load(Ordering::SeqCst) {
                return;
            }
        }
    }
}
