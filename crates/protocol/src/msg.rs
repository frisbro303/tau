use serde::{Deserialize, Serialize};

use crate::*;

/// What happens, told an instance.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Msg {
    Agent(AgentId, Heard),
    Pressed(String),
    /// A key, in a field or not.
    Key {
        field: Option<String>,
        key: Key,
    },
    Typed {
        field: String,
        text: String,
    },
    /// Enter in a field: what's in it, long pastes whole.
    Entered {
        field: String,
        text: String,
        when: When,
    },
    /// In an editor, `from..to` of the text as it was is now `text`.
    Edited {
        field: String,
        from: usize,
        to: usize,
        text: String,
    },
    Selected {
        field: String,
        from: usize,
        to: usize,
    },
    Read {
        path: String,
        text: Result<String, String>,
    },
    Bytes {
        path: String,
        base64: Result<String, String>,
    },
    Wrote {
        path: String,
        done: Result<(), String>,
    },
    /// What's in the folder `path`, as `List` asked.
    Listed {
        path: String,
        files: Result<Vec<File>, String>,
    },
    /// What Typst found in what `Check` gave it.
    Checked {
        tag: u64,
        problems: Vec<Problem>,
    },
    /// An agent's tool has run, and may have changed files: what's shown from one is worth
    /// reading again now.
    FilesChanged,
    /// What Typst offers at the cursor `Complete` gave it: each replaces `from` up to the
    /// cursor. None, if it offers nothing there.
    Completed {
        tag: u64,
        from: usize,
        choices: Vec<Completion>,
    },
    /// What the plugin tool `tool` said to the `Call` of it.
    Called {
        tool: String,
        said: Result<String, String>,
    },
    /// The `Wake` of this tag.
    Woke(String),
    /// Its blocks were scrolled, and came to rest: the block a third of the way down the
    /// view, and how far into it that is (a share of its height), as `Reveal` takes it.
    Scrolled {
        block: BlockId,
        at: f32,
    },
    /// The time, as `Clock` asked: seconds since 1970 (UTC), and the local zone's minutes
    /// ahead of UTC.
    Clock {
        utc: i64,
        offset: i32,
    },
    /// The computer's time zone, by its IANA name ("Europe/Copenhagen"), as `Zone` asked; none
    /// if it has none.
    Zone(Option<String>),
    /// From its owner.
    Owner(Message),
    /// From one it owns, by the name it gave it.
    Child {
        id: String,
        body: Message,
    },
    /// A child of its is gone: it's to leave its view.
    Ended(String),
    /// What its owner gives it, as that changes.
    Props(serde_json::Value),
    Grants(Vec<Grant>),
    Plugins(String),
    Failed(String),
    Closing,
    /// The manager's: the sessions in the window.
    Open(Vec<Open>),
    /// The manager's: what's saved and not open.
    Sessions(Vec<Listed>),
    /// The manager's: the plugins' commands.
    Commands(Vec<Offered>),
    /// The manager's: a session of `plugin` to open, given `props`, as an instance asked.
    Start {
        plugin: String,
        props: serde_json::Value,
    },
    Pointer {
        tag: String,
        what: Pointer,
        x: f32,
        y: f32,
    },
    Dropped {
        tag: String,
        paths: Vec<String>,
    },
    /// A model called its plugin's tool `tool`: told a fresh instance, which answers it now.
    Call {
        tool: String,
        input: serde_json::Value,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    FastUp,
    FastDown,
    Enter,
    Escape,
    Tab,
    BackTab,
    /// ⌃ and ⌥ let go.
    LetGo,
    Char(char),
    Shortcut(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scroll {
    Up,
    Down,
    PageUp,
    PageDown,
    End,
    Top,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum When {
    Next,
    Now,
    Later,
}

/// What's in a folder: a file or folder, by name, and when it last changed (milliseconds since
/// 1970).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct File {
    pub name: String,
    pub folder: bool,
    pub modified: u64,
}

/// A problem Typst found in a source: where (byte offsets), and what.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Problem {
    pub from: usize,
    pub to: usize,
    pub message: String,
    pub error: bool,
}

/// A way Typst offers to finish what's typed: shown as `label`, put in as `apply` (snippet
/// syntax: `${}` or `${name}` where what's to be written goes), described by `detail`; `kind`
/// is what it is (`func`, `param`, `path`, `label`, `symbol`, …).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Completion {
    pub label: String,
    pub apply: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub kind: String,
}

/// A background job, as a list shows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JobShown {
    pub id: u64,
    pub command: String,
    /// How it ended, once it has.
    pub ended: Option<String>,
    /// How long it's run, or ran, in seconds.
    pub secs: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Heard {
    Created {
        model: String,
    },
    Models {
        models: Vec<Model>,
        current: String,
    },
    Withdrawn(String),
    ModelSet(Result<String, String>),
    Jobs(String),
    Running(usize),
    JobList(Vec<JobShown>),
    JobOutput {
        id: u64,
        text: String,
    },
    JobFinished {
        id: u64,
        ended: String,
        command: String,
    },
    Asks {
        call: String,
        name: String,
        input: String,
        /// Its tool waits for the user whatever else lets calls run (`Tool::asks`).
        #[serde(default)]
        always: bool,
    },
    Text(String),
    Thinking(String),
    Steered(Vec<String>),
    ToolCall {
        id: String,
        name: String,
        summary: String,
    },
    ToolResult {
        id: String,
        output: String,
        error: bool,
    },
    Diff {
        id: String,
        diff: String,
    },
    Described(String),
    Usage {
        context: u64,
        written: u64,
    },
    Error(String),
    Done {
        left: Vec<String>,
    },
    ShellCompleted {
        line: String,
        from: usize,
        options: Vec<String>,
    },
    /// A tool it called asks for a session of `plugin`: tau's, not told.
    Start {
        plugin: String,
        props: serde_json::Value,
    },
}

/// What instances say to each other, along the tree of owners: to their owner, or to one
/// they own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Message {
    /// Words for whoever's told: shown, say.
    Text(String),
    /// To its owner: close me (the owner drops it from its view).
    Close,
    /// One of the actions in its presence, picked.
    Do(String),
}
