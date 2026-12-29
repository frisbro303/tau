//! An agent's tools: the commands its instance may use, given it by whoever runs it ([`Tools`]),
//! and two of its own, which reach nothing past it: `describe`, the session's description, and
//! `skill`, a skill's text.

use std::sync::atomic::AtomicBool;

use serde::Serialize;
use serde_json::{Value, json};

use crate::inbox::Inbox;

use tau_protocol::calls::Image;
pub use tau_protocol::calls::agent::{DESCRIBE, SKILL};

/// A tool as a model is told of it: its name, what it's for, and the JSON Schema of its input.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Spec {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

/// What a tool said.
#[derive(Default)]
pub struct Said {
    pub text: String,
    pub picture: Option<Image>,
    /// What it changed in a file.
    pub diff: Option<String>,
    pub error: bool,
}

impl Said {
    pub fn error(why: impl Into<String>) -> Self {
        Self { text: why.into(), error: true, ..Self::default() }
    }
}

/// The commands an agent may use, as tools: what's known to the model as `<plugin>_<name>`.
pub trait Tools: Send + Sync {
    /// Those there are, of `allowed` (commands by their full names; none: all of them), as the
    /// API wants them described.
    fn schema(&self, allowed: Option<&[String]>) -> Vec<Spec>;
    /// Tool `name`, called: what's for the model to hear later (a background job's end, say)
    /// goes to `inbox`.
    fn call(&self, name: &str, input: &Value, cancel: &AtomicBool, inbox: &Inbox) -> Said;
    /// What a call would change in a file, before it's made.
    fn proposed(&self, name: &str, input: &Value) -> Option<String>;
    /// A call, in a line, for the user.
    fn summary(&self, name: &str, input: &Value) -> String;
    /// A call of it waits for the user, always.
    fn asks(&self, name: &str) -> bool;
    /// The command tool `name` is, in full (`files.read`): none if it's not one.
    fn command(&self, _name: &str) -> Option<String> {
        None
    }
    fn skill(&self, name: &str) -> Option<String>;
    /// Each skill's name and description.
    fn skills(&self) -> Vec<(String, String)>;
}

/// No tools at all.
pub struct NoTools;

impl Tools for NoTools {
    fn schema(&self, _: Option<&[String]>) -> Vec<Spec> {
        vec![]
    }

    fn call(&self, name: &str, _: &Value, _: &AtomicBool, _: &Inbox) -> Said {
        Said::error(format!("there's no tool `{name}`"))
    }

    fn proposed(&self, _: &str, _: &Value) -> Option<String> {
        None
    }

    fn summary(&self, _: &str, input: &Value) -> String {
        input.to_string()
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

/// The agent's own tools, of those `allowed`, as the API wants them described: `skill` only if
/// there are skills.
pub fn own(allowed: Option<&[String]>, skills: &[(String, String)]) -> Vec<Spec> {
    let has = |name: &str| allowed.is_none_or(|allowed| allowed.iter().any(|tool| tool == name));
    let mut all = vec![];
    if has(DESCRIBE) {
        all.push(Spec {
            name: DESCRIBE.into(),
            description: "Set this session's description: what the user sees when looking for it among their sessions.".into(),
            input_schema: json!({ "type": "object", "properties": {
                "description": { "type": "string", "description": "What the session is about, in a few words (under 60 characters)" }
            }, "required": ["description"] }),
        });
    }
    if has(SKILL) && !skills.is_empty() {
        let names: Vec<&String> = skills.iter().map(|(name, _)| name).collect();
        all.push(Spec {
            name: SKILL.into(),
            description: "Read a skill: instructions a plugin gives for a kind of task. Read it before doing that task.".into(),
            input_schema: json!({ "type": "object", "properties": {
                "name": { "type": "string", "enum": names }
            }, "required": ["name"] }),
        });
    }
    all
}

/// What `describe` is given.
#[derive(serde::Deserialize)]
pub struct Describe {
    pub description: String,
}

/// What `skill` is given.
#[derive(serde::Deserialize)]
pub struct ReadSkill {
    pub name: String,
}

/// The skills there are, listed for its instructions, if it may read them.
pub fn skills_listed(allowed: Option<&[String]>, skills: &[(String, String)]) -> String {
    if skills.is_empty() || allowed.is_some_and(|allowed| !allowed.iter().any(|tool| tool == SKILL)) {
        return String::new();
    }
    let mut said =
        String::from("\n\nSkills: instructions for kinds of task. When a task is one of these, read its skill with the skill tool first, and follow it.");
    for (name, description) in skills {
        said.push_str(&format!("\n- {name}: {}", description.trim()));
    }
    said
}

/// What a tool says at most: more is cut, with a note.
const MAX_LINES: usize = 2000;
const MAX_BYTES: usize = 50 * 1024;

/// The start of `text`, within the limits.
pub fn head(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut kept = 0;
    let mut bytes = 0;
    for line in &lines {
        if kept == MAX_LINES || bytes + line.len() > MAX_BYTES {
            break;
        }
        bytes += line.len() + 1;
        kept += 1;
    }
    let shown = lines[..kept].join("\n");
    if kept < lines.len() { format!("{shown}\n[{} more lines cut]", lines.len() - kept) } else { text.to_string() }
}
