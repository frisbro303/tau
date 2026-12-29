use serde::{Deserialize, Serialize};

use crate::*;

/// What an instance asks for: what isn't a part of how it is (its `View`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Cmd {
    Agent(AgentId, Command),
    Send {
        to: To,
        body: Message,
    },
    /// The manager's.
    Ask(Request),
    SetField {
        id: String,
        text: String,
    },
    /// What's typed goes to the field `id`. Each instance has one field that takes what's typed:
    /// the one last asked for so, or else the one that last came into its layout, or else its
    /// first; when that one leaves the layout, the one that had it before takes it back.
    FocusField(String),
    /// `from..to` of an editor's text replaced with `text`: it can be undone, and isn't told back.
    Edit {
        id: String,
        from: usize,
        to: usize,
        text: String,
    },
    /// What's selected in an editor (an empty range: where the cursor is), told back as `Selected`.
    Select {
        id: String,
        from: usize,
        to: usize,
    },
    /// How an editor's text looks: all of it, anew.
    Mark {
        id: String,
        marks: Vec<Mark>,
    },
    Scroll(Scroll),
    Reveal {
        block: BlockId,
        at: f32,
    },
    ScrollIn {
        id: String,
        to: Scroll,
    },
    Copy(String),
    /// A file, told as `Read` (`Grant::Files`).
    Read(String),
    ReadBytes(String),
    Write {
        path: String,
        text: String,
    },
    /// `text` put at the end of the file `path`, made if it isn't there: told as `Wrote`.
    Append {
        path: String,
        text: String,
    },
    /// What's in a folder, told as `Listed` (`Grant::Files`).
    List(String),
    /// What Typst makes of `source`, told as `Checked`: a newer one takes the place of one not
    /// yet begun. Its packages are fetched; what else it imports and reads is from `root`, the
    /// folder it's in (`Grant::Files`).
    Check {
        tag: u64,
        source: String,
        #[serde(default)]
        root: Option<String>,
    },
    /// What Typst's language support offers to finish what's typed at `at` in `source`, told
    /// as `Completed`: the user's own definitions, a function's parameters, files in `root`,
    /// labels, packages, symbols. A newer one takes the place of one not yet begun.
    Complete {
        tag: u64,
        source: String,
        at: usize,
        #[serde(default)]
        root: Option<String>,
    },
    /// The time, told as `Clock`.
    Clock,
    /// The computer's time zone, told as `Zone`.
    Zone,
    /// A plugin's tool, `<plugin>_<name>` as the model knows it, called with `input` as an agent
    /// would call it, told as `Called` (`Grant::Files`): the user is asked nothing.
    Call {
        tool: String,
        input: serde_json::Value,
    },
    /// Told `Woke(tag)` after `after` milliseconds.
    Wake {
        after: u64,
        tag: String,
    },
    ListPlugins,
    /// It's saved, as `save` has it.
    Save,
    /// What a `Call` says back to the model: what it did, or why it couldn't.
    Answer(Result<String, String>),
    /// A session of `plugin` opened, given `props`, beside the one shown.
    Start {
        plugin: String,
        props: serde_json::Value,
    },
}

/// Who a message goes to: its owner, or one it owns, by name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum To {
    Owner,
    Child(String),
}

/// What the manager asks of tau.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Request {
    /// Every instance takes up its plugin's newest build, once it's idle: told as `Plugins`.
    ReloadPlugins,
    /// What's saved, told as `Sessions`.
    Sessions,
    /// The plugins' commands, told as `Commands`.
    Commands,
    /// Relaunched now, the sessions `open` (the one shown first) reopened.
    Restart(Vec<String>),
    /// A session's plugin taken up anew from its file, now.
    Reload(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Command {
    Run(String),
    Cancel,
    Steer(String),
    Withdraw(String),
    SetModel(String),
    Clear,
    Jobs,
    KillJobs,
    /// Its own jobs, told as `Heard::JobList`.
    ListJobs,
    /// One of its jobs killed; then its jobs, told again.
    KillJob(u64),
    /// The end of a job's output, told as `Heard::JobOutput`.
    JobOutput(u64),
    Allow {
        call: String,
    },
    Refuse {
        call: String,
        why: String,
    },
    Shell(String),
    CompleteShell(String),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Setup {
    pub instructions: String,
    pub tools: Option<Vec<String>>,
    pub approve: bool,
    /// Skills (a plugin's, by name) it follows always: their text is put in its instructions,
    /// so it needn't read them.
    #[serde(default)]
    pub skills: Vec<String>,
}

/// What an instance may do beyond itself: given it by its owner, who has it too. The manager
/// has all of them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Grant {
    /// Agents on the user's models.
    Models,
    /// Tau's tools for those agents: they read and change any file, and run any command.
    Tools,
    Clipboard,
    /// Read and write any file.
    Files,
}

impl Grant {
    /// All there is: the manager's.
    pub fn all() -> Vec<Grant> {
        vec![Grant::Models, Grant::Tools, Grant::Clipboard, Grant::Files]
    }
}
