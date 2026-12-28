use serde::{Deserialize, Serialize};

use crate::*;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Target {
    Open(String),
    Saved(u64),
    New(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    pub target: Target,
    #[serde(default)]
    pub plugin: String,
    pub description: String,
    pub about: String,
}

/// An open session, as the manager sees it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Open {
    pub id: String,
    pub description: String,
    pub plugin: String,
    pub working: bool,
    /// Its turn ended while it wasn't shown.
    pub waiting: bool,
    /// Working, or with jobs running.
    pub busy: bool,
    /// Nothing said, typed or going on.
    pub blank: bool,
    pub presence: Option<Presence>,
    /// Where it's saved, once it is.
    pub session: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Offered {
    pub plugin: String,
    pub id: String,
    pub name: String,
    pub about: String,
    pub keys: Option<String>,
    /// There's one session of it: run, the one open or saved last is gone to, if there's one.
    pub one: bool,
    /// The last saved and not open, of a plugin with one session.
    pub saved: Option<u64>,
    /// Its one session runs from when tau starts, unseen till it's gone to.
    #[serde(default)]
    pub background: bool,
    /// Its session is a passing view: switched to while open, never found nor reopened.
    #[serde(default)]
    pub passing: bool,
}
