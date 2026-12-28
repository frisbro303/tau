use serde::{Deserialize, Serialize};

use crate::*;

/// What an instance starts with: what it saved, and what its owner gives it (`props`, `grants`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Flags {
    pub saved: Option<String>,
    #[serde(default)]
    pub props: serde_json::Value,
    #[serde(default)]
    pub grants: Vec<Grant>,
}

/// What's a plugin's, not an instance's: read from its build.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub name: String,
    pub protocol: String,
    pub commands: Vec<Entry>,
    /// Tools for every agent: a call is told a fresh instance (`Call`), which answers it (`Answer`).
    #[serde(default)]
    pub tools: Vec<Tool>,
    /// Instructions for a kind of task, which agents read when a task is one.
    #[serde(default)]
    pub skills: Vec<Skill>,
}

/// A tool, as the model's told of it: it knows it as `<plugin>_<name>`, or as the plugin's name
/// if the two are the same.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    pub description: String,
    /// The JSON Schema of its input: an object.
    pub input: serde_json::Value,
    /// A call waits for the user even where other calls run without asking: what it does is
    /// for them to accept (a flashcard proposed, say).
    #[serde(default)]
    pub asks: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub text: String,
}

/// A command a plugin puts in ⌘⇧P, on `keys` if it says: run, a new instance is opened with
/// `{"command": id}` as its props, or with `one`, the session of it open or saved last.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub about: String,
    pub keys: Option<String>,
    pub one: bool,
    /// Its one session runs from when tau starts, unseen till it's gone to; closed, it's only
    /// put out of sight.
    #[serde(default)]
    pub background: bool,
    /// Its session is a passing view, not kept: never among those to switch to or find, nor
    /// reopened; shown, then another shown, it closes.
    #[serde(default)]
    pub passing: bool,
}

/// A plugin's instance: started, told what happens, and saved.
pub trait Plugin {
    fn name(&self) -> &str;
    fn init(&mut self, flags: Flags, now: u64) -> Step;
    fn update(&mut self, msg: Msg, now: u64) -> Step;
    fn save(&self) -> Option<String>;
    /// What it asked for that tau couldn't read.
    fn skipped(&mut self) -> Vec<String> {
        Vec::new()
    }
}
