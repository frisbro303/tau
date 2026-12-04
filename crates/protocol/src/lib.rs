use serde::{Deserialize, Serialize};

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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Target {
    Open(u64),
    Saved(u64),
    New(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    pub target: Target,
    pub description: String,
    pub about: String,
}

/// An open session, as the sessions plugin sees it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Open {
    pub key: u64,
    pub description: String,
    pub plugin: String,
    pub working: bool,
    /// Its turn ended while it wasn't shown.
    pub waiting: bool,
    /// Working, or with jobs running.
    pub busy: bool,
    /// Nothing said, typed or going on.
    pub blank: bool,
}

/// What a session asks of the sessions plugin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Request {
    Find,
    Go(Target),
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Key {
    New,
    Close,
    Find,
    Earlier,
    Later,
    Up,
    Down,
    FastUp,
    FastDown,
    Enter,
    Escape,
    Tab,
    /// ⌘S.
    Save,
    /// ⌃ and ⌥ let go.
    LetGo,
}

/// What the user's asked to pick: a file to open, a folder, or where to save one (named so to
/// begin with).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Pick {
    File,
    Folder,
    New(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scroll {
    Up,
    Down,
    PageUp,
    PageDown,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum When {
    Next,
    Now,
    Later,
}

pub type AgentId = u32;

pub const MAIN: AgentId = 0;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Setup {
    pub instructions: String,
    pub tools: Option<Vec<String>>,
    pub offered: Vec<Tool>,
    pub approve: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub schema: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Command {
    Create(Setup),
    Run(String),
    Cancel,
    Steer(String),
    Withdraw(String),
    SetModel(String),
    Clear,
    Jobs,
    KillJobs,
    Allow { call: String },
    Refuse { call: String, why: String },
    Return { call: String, result: Result<String, String> },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Heard {
    Created { model: String },
    Models { models: Vec<Model>, current: String },
    Withdrawn(String),
    ModelSet(Result<String, String>),
    Jobs(String),
    Running(usize),
    JobFinished { id: u64, ended: String, command: String },
    Asks { call: String, name: String, input: String },
    Text(String),
    Steered(Vec<String>),
    ToolCall { id: String, name: String, summary: String },
    ToolResult { id: String, output: String, error: bool },
    Diff { id: String, diff: String },
    Described(String),
    Usage { context: u64, written: u64 },
    Error(String),
    Done { left: Vec<String> },
}

pub type BlockId = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tone {
    Foreground,
    Muted,
    Dim,
    Accent,
    Danger,
    Border,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fill {
    User,
    Pending,
    Success,
    Failure,
    Background,
    Surface,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Round {
    #[default]
    None,
    Small,
    Medium,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Text {
    pub text: String,
    pub tone: Option<Tone>,
    pub bold: bool,
    pub small: bool,
    /// In points, if not the usual.
    pub size: Option<u8>,
    pub width: Option<u16>,
    pub grow: bool,
    pub room: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub children: Vec<Node>,
    pub fill: Option<Fill>,
    pub pad: (u8, u8),
    pub top: u8,
    pub gap: u8,
    pub round: Round,
    pub mono: bool,
    pub press: Option<String>,
    /// A line along its top.
    pub rule: Option<Tone>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Node {
    Text(Text),
    Typst(String),
    Code {
        text: String,
        lang: Option<String>,
        tone: Tone,
    },
    Diff {
        text: String,
        lang: Option<String>,
    },
    Since {
        before: String,
        at: u64,
        tone: Tone,
    },
    Button {
        label: String,
        press: String,
    },
    Row {
        children: Vec<Node>,
        gap: u8,
        center: bool,
    },
    Frame(Frame),
    /// Takes the height there is, its children one under another: blocks, sessions and what's
    /// over them in it take what's left.
    Column(Vec<Node>),
    /// The blocks shown, scrolled; while there are none, `empty`, in the middle.
    Blocks {
        empty: Option<Box<Node>>,
    },
    /// What the surface this one's in puts here.
    Beside,
    /// Session `key`, with `beside` where it has [`Node::Beside`].
    Session {
        key: u64,
        beside: Vec<Node>,
    },
    /// A whole Typst document, typeset as one: while it doesn't compile, as it last did.
    Document(String),
    /// Side by side, as tall as they're given, each as wide as the others.
    Split(Vec<Node>),
    /// `over` floating on top of `under`.
    Over {
        under: Box<Node>,
        over: Box<Node>,
    },
    /// Text to type in: told as it changes, and when Enter's pressed.
    Field {
        id: String,
        placeholder: String,
    },
    /// Text to write: as tall as it's given, scrolled. Its changes are told as they happen
    /// (Edited), and where the selection is (Selected); `SetField` sets it all anew, `Edit`
    /// part of it.
    Editor {
        id: String,
        mono: bool,
    },
}

pub fn elapsed(ms: u64, done: bool) -> String {
    let secs = ms / 1000;
    match secs {
        0..60 if done => format!("{:.1}s", ms as f64 / 1000.),
        0..60 => format!("{secs}s"),
        60..3600 => format!("{}m {:02}s", secs / 60, secs % 60),
        _ => format!("{}h {:02}m", secs / 3600, secs % 3600 / 60),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    Opened {
        saved: Option<String>,
    },
    Agent(AgentId, Heard),
    Pressed(String),
    Plugins(String),
    Notice(String),
    Failed(String),
    Sessions(Vec<Listed>),
    Closing,
    Open(Vec<Open>),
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
    Request {
        from: u64,
        request: Request,
    },
    Started(u64),
    /// In an editor, `from..to` of the text as it was is now `text` (byte offsets).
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
    /// What the user picked (none, if they didn't): it, and all in it, the plugin can read and write.
    Picked(Option<String>),
    Read {
        path: String,
        text: Result<String, String>,
    },
    Wrote {
        path: String,
        done: Result<(), String>,
    },
    /// What's in a folder: its files and folders (these ending in `/`), by name.
    Files {
        path: String,
        files: Result<Vec<String>, String>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Effect {
    Show { block: BlockId, node: Node, growing: bool },
    Append { block: BlockId, text: String },
    Clear,
    Describe(String),
    Save,
    Agent(AgentId, Command),
    Copy(String),
    ListPlugins,
    FindSession,
    ListSessions,
    Go(Target),
    Close,
    YourTurn,
    Layout(Node),
    Start(Target),
    Focus(u64),
    CloseSession(u64),
    Say { to: u64, text: String },
    SetField { id: String, text: String },
    /// `from..to` of an editor's text replaced with `text`: it can be undone, and isn't told back.
    Edit { id: String, from: usize, to: usize, text: String },
    /// The user's asked to pick a file or folder; only what they've picked can be read or written.
    Pick(Pick),
    Read(String),
    Write { path: String, text: String },
    List(String),
    Scroll(Scroll),
}

pub trait Plugin {
    fn name(&self) -> &str;
    fn handle(&mut self, event: Event, now: u64) -> Vec<Effect>;
    fn save(&self) -> Option<String>;
}
