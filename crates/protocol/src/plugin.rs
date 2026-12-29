use serde::{Deserialize, Serialize};

use crate::*;

/// What an instance starts with: what it saved, and what its owner gives it (`props`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Flags {
    /// What it saved last, as it saved it.
    pub saved: Option<serde_json::Value>,
    pub props: serde_json::Value,
    /// It's the one instance of its plugin that its commands are told: not a session.
    pub resident: bool,
}

/// What's a plugin's, not an instance's: read from its build.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub name: String,
    pub protocol: String,
    /// What it can do, in a line, for the user deciding to install what uses its commands:
    /// tau's own say (`shell`: "run any command"); one installed is known by what it uses.
    #[serde(default)]
    pub about: String,
    /// What it puts in ⌘⇧P.
    #[serde(default)]
    pub entries: Vec<Entry>,
    /// The commands it gives: used, a fresh instance is told `Used`, and answers with `Reply`s.
    #[serde(default)]
    pub provides: Vec<Command>,
    /// The commands it uses, by their full names (`shell.bash`), or `<plugin>.*` for all of a
    /// plugin's: what the user accepts when they install it. It may use no other.
    #[serde(default)]
    pub uses: Vec<String>,
    /// Instructions for a kind of task, which agents read when a task is one.
    #[serde(default)]
    pub skills: Vec<Skill>,
}

/// A command a plugin gives: known to all as `<plugin>.<name>`, and to models as a tool,
/// `<plugin>_<name>`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Command {
    pub name: String,
    pub description: String,
    /// The JSON Schema of its input: an object.
    pub input: serde_json::Value,
    /// An agent's call of it waits for the user even where other calls run without asking: what
    /// it does is for them to accept (a flashcard proposed, say).
    #[serde(default)]
    pub asks: bool,
    /// What it does changes files: once it's done, every other instance is told `FilesChanged`.
    #[serde(default)]
    pub changes: bool,
    /// Given `"dry": true`, it changes nothing, and says what it would (`diff`).
    #[serde(default)]
    pub dry: bool,
    /// Each use of it is given ([`Given`], with `Msg::Used`) the commands its caller may use,
    /// and every skill there is. An agent's tools are so what its instance may use.
    #[serde(default)]
    pub given: bool,
    /// For plugins only: no agent has it as a tool.
    #[serde(default)]
    pub hidden: bool,
}

impl Manifest {
    /// Whether it may use `command`, a full name.
    pub fn uses(&self, command: &str) -> bool {
        uses(&self.uses, command)
    }
}

/// Whether what's listed in a manifest's `uses` takes in `command`.
pub fn uses(listed: &[String], command: &str) -> bool {
    let plugin = command.split_once('.').map_or(command, |(plugin, _)| plugin);
    listed.iter().any(|used| used == command || used.strip_suffix(".*") == Some(plugin))
}

/// What a model knows the command `full` (`cards.add`) as: `cards_add`.
pub fn tool_name(full: &str) -> String {
    full.replacen('.', "_", 1)
}

/// What a command that's given it is given with each use, past its input: the commands its
/// caller may use, but those of the command's own plugin, by their full names; and every skill
/// there is.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Given {
    pub commands: Vec<Command>,
    pub skills: Vec<Skill>,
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
    /// Its session is a passing view, not kept: switched to while it's open, but never found
    /// among the sessions, nor reopened.
    #[serde(default)]
    pub passing: bool,
}

/// A plugin's instance: started, told what happens, and saved.
pub trait Plugin {
    fn name(&self) -> &str;
    fn init(&mut self, flags: Flags, now: u64) -> Step;
    fn update(&mut self, msg: Msg, now: u64) -> Step;
    /// What it saves, if anything: given back as `Flags::saved` when it's resumed.
    fn save(&self) -> Option<serde_json::Value>;
    /// What it asked for that tau couldn't read.
    fn skipped(&mut self) -> Vec<String> {
        Vec::new()
    }
}
