use serde::{Deserialize, Serialize};

use crate::*;

pub type BlockId = u64;

pub type AgentId = u32;

pub const MAIN: AgentId = 0;

/// How an instance is, whole: tau makes the world match it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub title: String,
    pub listed: bool,
    pub ui: Option<Node>,
    pub blocks: Vec<Shown>,
    pub presence: Option<Presence>,
    pub children: Vec<Child>,
}

/// A block, in order: its node, unless it's as it was last told.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    pub id: BlockId,
    pub growing: bool,
    pub node: Option<Node>,
}

/// An instance it owns, named by it: of `plugin` (or the saved `session`), given `props`. It's
/// drawn where its owner's `ui` has `Node::Child`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Child {
    pub id: String,
    pub plugin: String,
    pub session: Option<u64>,
    pub props: serde_json::Value,
    /// Started only if its plugin's there.
    pub optional: bool,
}

/// An agent, the `agent` plugin's: set up (`agent.setup`) when it's declared (the SDK's
/// `App::agents`), and anew when its setup changes, before what the update that changed it asks
/// for; one no longer declared is cancelled.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Agent {
    pub id: AgentId,
    pub setup: Setup,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Presence {
    pub actions: Vec<Action>,
    pub status: Option<Node>,
    pub notice: Option<String>,
    /// Something's written in it and not sent yet: a relaunch waits for it.
    #[serde(default)]
    pub unsent: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Action {
    pub id: String,
    pub name: String,
    pub about: String,
}

/// What an instance answers: what it asks for, and how it is now.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub cmds: Vec<Cmd>,
    /// None: as it was.
    pub view: Option<View>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Model {
    pub provider: String,
    pub id: String,
    pub name: String,
    pub about: String,
}

impl Model {
    pub fn full(&self) -> String {
        format!("{}/{}", self.provider, self.id)
    }
}
