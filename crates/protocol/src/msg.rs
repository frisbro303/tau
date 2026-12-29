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
    /// An agent's tool has run, and may have changed files: what's shown from one is worth
    /// reading again now.
    FilesChanged,
    /// What a command it used says, of its `Use`'s `call`.
    Reply {
        call: u64,
        part: Part,
    },
    /// One of its plugin's commands, used: told the plugin's one instance for its commands
    /// (started `resident`, and not a session), which answers with `Reply`s of `call`, whenever
    /// it's ready. `caller` is who used it: what a plugin keeps for each (its jobs, its agents)
    /// is theirs.
    Used {
        call: u64,
        command: String,
        input: serde_json::Value,
        #[serde(default)]
        caller: u64,
    },
    /// A call to one of its commands, given up on by its caller: it's to stop, and say no more.
    Stopped(u64),
    /// A caller of its commands is closing: what it's doing for it is to stop, and what it has
    /// of it goes.
    Left(u64),
    /// What it kept for `caller` (`Cmd::Keep`), given back: the caller's session is resumed.
    Kept {
        caller: u64,
        value: serde_json::Value,
    },
    /// What the user picked of an `Ask`'s choices: none, if it went unanswered (the session
    /// closed).
    Answered {
        tag: u64,
        choice: Option<usize>,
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
    Plugins(String),
    Failed(String),
    Closing,
    /// The manager's: the sessions in the window.
    Open(Vec<Open>),
    /// The manager's: what's saved and not open.
    Sessions(Vec<Listed>),
    /// The manager's: what the plugins put in ⌘⇧P.
    Entries(Vec<Offered>),
    /// The manager's: a session of `plugin` to open, given `props`, as an instance asked.
    Start {
        plugin: String,
        props: serde_json::Value,
    },
    /// The mouse rests on `on`, in what it shows: what's to be said of it is asked, `Cmd::Peek`
    /// of `asked`; nothing, if it isn't answered.
    Peek {
        asked: u64,
        on: Peek,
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
}

/// What the mouse rests on.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Peek {
    /// A word in its editor `id`, starting at `at` (a byte offset).
    Field { id: String, at: usize, word: String },
    /// A word in a link of its typeset text: the link's `url`, the word, and how many characters
    /// into its line it starts.
    Link { url: String, word: String, column: usize },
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
    Asks {
        call: String,
        name: String,
        /// The command the tool is, in full (`files.write`): none for the agent's own tools.
        command: Option<String>,
        input: serde_json::Value,
        /// Its command waits for the user whatever else lets calls run (`Command::asks`).
        always: bool,
    },
    Text(String),
    Thinking(String),
    Steered(Vec<String>),
    /// A tool called: `name` as the model knows it, the `command` it is, in full (none for the
    /// agent's own tools: `skill`, `describe`), what it was given, and that in a line.
    ToolCall {
        id: String,
        name: String,
        command: Option<String>,
        input: serde_json::Value,
        summary: String,
    },
    /// What a tool said; with `image`, it showed the model a picture too.
    ToolResult {
        id: String,
        output: String,
        error: bool,
        image: bool,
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
