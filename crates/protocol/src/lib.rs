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

/// A way to complete what's typed: what it becomes, what's shown, and what it's for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Suggestion {
    pub text: String,
    pub label: String,
    pub about: String,
    /// Whether it's whole as it is (ready to run), or wants an argument still.
    pub complete: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum When {
    Next,
    Now,
    Later,
}

pub type AgentId = u32;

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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fill {
    User,
    Pending,
    Success,
    Failure,
    Background,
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
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Node {
    Text(Text),
    Typst(String),
    Code { text: String, lang: Option<String>, tone: Tone },
    Diff { text: String, lang: Option<String> },
    Since { before: String, at: u64, tone: Tone },
    Button { label: String, press: String },
    Row { children: Vec<Node>, gap: u8, center: bool },
    Frame(Frame),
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
    Opened { saved: Option<String> },
    Agent(AgentId, Heard),
    Submitted { text: String, when: When },
    Cancel,
    Pressed(String),
    Plugins(String),
    Notice(String),
    Failed(String),
    Closing,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Effect {
    Show { block: BlockId, node: Node, growing: bool },
    Append { block: BlockId, text: String },
    Clear,
    Above(Vec<Node>),
    Status(Node),
    Welcome(String),
    Placeholder(String),
    Accent(bool),
    Prepend(Vec<String>),
    ScrollToEnd,
    Describe(String),
    Save,
    Agent(AgentId, Command),
    Copy(String),
    ListPlugins,
    FindSession,
    YourTurn,
}

pub trait Plugin {
    fn name(&self) -> &str;
    fn handle(&mut self, event: Event, now: u64) -> Vec<Effect>;
    fn suggestions(&self, typed: &str) -> Vec<Suggestion>;
    fn save(&self) -> Option<String>;
}
