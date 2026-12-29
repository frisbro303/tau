//! `agent`'s commands: an instance's agents, worked; and a model asked once.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Call;
use crate::{AgentId, Command, Skill};

/// An agent's own tool, not a command: the model keeps its session's description with it.
pub const DESCRIBE: &str = "describe";
/// An agent's own tool, not a command: a skill's text.
pub const SKILL: &str = "skill";

/// One of its agents set up as it's declared, anew if it was before: what it may use is what
/// its instance may.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Setup {
    /// Which of its agents
    pub agent: AgentId,
    pub setup: crate::Setup,
    /// Given by tau: the commands its instance may use.
    #[serde(default)]
    #[schemars(skip)]
    pub commands: Vec<Command>,
    /// Given by tau: every skill there is.
    #[serde(default)]
    #[schemars(skip)]
    pub skills: Vec<Skill>,
}

impl Call for Setup {
    const COMMAND: &'static str = "agent.setup";
    type Said = ();
    const GIVEN: bool = true;
}

/// A turn of one of its agents: `prompt`, then as many rounds of tools as the model wants.
/// What it says comes as `Msg::Agent`; the call's done when the turn is.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Run {
    /// Which of its agents
    pub agent: AgentId,
    pub prompt: String,
}

impl Call for Run {
    const COMMAND: &'static str = "agent.run";
    type Said = ();
}

/// Its turn stopped.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Cancel {
    /// Which of its agents
    pub agent: AgentId,
}

impl Call for Cancel {
    const COMMAND: &'static str = "agent.cancel";
    type Said = ();
}

/// Words for it while it works, handed over at its next step.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Steer {
    /// Which of its agents
    pub agent: AgentId,
    pub text: String,
}

impl Call for Steer {
    const COMMAND: &'static str = "agent.steer";
    type Said = ();
}

/// Words given with `steer`, taken back if they're not yet handed over.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Withdraw {
    /// Which of its agents
    pub agent: AgentId,
    pub text: String,
}

impl Call for Withdraw {
    const COMMAND: &'static str = "agent.withdraw";
    type Said = ();
}

/// The model it goes on with: `provider/model`, or a model's id.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Model {
    /// Which of its agents
    pub agent: AgentId,
    pub model: String,
}

impl Call for Model {
    const COMMAND: &'static str = "agent.model";
    type Said = ();
}

/// Its conversation forgotten.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Clear {
    /// Which of its agents
    pub agent: AgentId,
}

impl Call for Clear {
    const COMMAND: &'static str = "agent.clear";
    type Said = ();
}

/// A call it asked about (`Heard::Asks`), let run.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Allow {
    /// Which of its agents
    pub agent: AgentId,
    pub call: String,
}

impl Call for Allow {
    const COMMAND: &'static str = "agent.allow";
    type Said = ();
}

/// A call it asked about, refused: the model's told why.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Refuse {
    /// Which of its agents
    pub agent: AgentId,
    pub call: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

impl Call for Refuse {
    const COMMAND: &'static str = "agent.refuse";
    type Said = ();
}

/// A model asked once, with no agent: `model` (an Anthropic model's id) given `instructions`
/// and `prompt`, its reply's text; with `line`, only its first line.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Ask {
    pub model: String,
    #[serde(default)]
    pub instructions: String,
    pub prompt: String,
    #[serde(default)]
    pub line: bool,
}

impl Call for Ask {
    const COMMAND: &'static str = "agent.ask";
    type Said = String;
}
