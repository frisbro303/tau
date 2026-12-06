use serde::{Deserialize, Serialize};

// The protocol's version, "major.minor". A plugin is refused only when its major differs from
// tau's. Raise the major only for a breaking change: a variant or field renamed, removed, or
// given another type or meaning. Raise the minor for anything added.
//
// Rules for changing what's here:
// - Never rename or remove: add, and deprecate what's replaced.
// - A field added to a struct or variant gets #[serde(default)], so what's older still reads.
// - Both sides skip what they can't read: plugins a message, tau a command.
pub const PROTOCOL: &str = "1.0";

pub fn compatible(theirs: &str) -> bool {
    theirs.split('.').next() == PROTOCOL.split('.').next()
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

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Presence {
    pub actions: Vec<Action>,
    pub status: Option<Node>,
    pub notice: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Action {
    pub id: String,
    pub name: String,
    pub about: String,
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
}

impl Grant {
    /// All there is: the manager's.
    pub fn all() -> Vec<Grant> {
        vec![Grant::Models, Grant::Tools, Grant::Clipboard]
    }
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
    pub approve: bool,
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
    Allow { call: String },
    Refuse { call: String, why: String },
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
    Warning,
    Success,
    Link,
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
    /// Side by side, from its start, as wide as it's given. Each is as wide as it needs, but
    /// those that grow (see [`Node::grows`]) share the room that's left, equally. `center`
    /// lines them up on their middles, not their tops.
    Row {
        children: Vec<Node>,
        gap: u8,
        center: bool,
    },
    /// In a row, the room that's left: what's after it is at the row's end.
    Space,
    /// One under another (with `gap`), in a box. In a row, it's as wide as what's in it.
    Frame(Frame),
    /// Takes the height there is, its children one under another: blocks, sessions and what's
    /// over them in it take what's left.
    Column(Vec<Node>),
    /// The blocks shown, scrolled; while there are none, `empty`, in the middle.
    Blocks {
        empty: Option<Box<Node>>,
    },
    /// The child `id`.
    Child {
        id: String,
    },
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

/// What an instance starts with: what it saved, and what its owner gives it (`props`, `grants`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Flags {
    pub saved: Option<String>,
    #[serde(default)]
    pub props: serde_json::Value,
    #[serde(default)]
    pub grants: Vec<Grant>,
}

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
    Scroll(Scroll),
    Copy(String),
    ListPlugins,
    /// It's saved, as `save` has it.
    Save,
}

/// How an instance is, whole: tau makes the world match it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub title: String,
    pub listed: bool,
    pub ui: Option<Node>,
    pub blocks: Vec<Shown>,
    pub presence: Option<Presence>,
    pub children: Vec<Child>,
    pub agents: Vec<Agent>,
}

/// A block, in order: its node, unless it's as it was last told.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    pub id: BlockId,
    pub growing: bool,
    pub node: Option<Node>,
}

/// An instance it owns, named by it: of `plugin` (or the saved `session`), given `props` and
/// `grants`. It's drawn where its owner's `ui` has `Node::Child`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Child {
    pub id: String,
    pub plugin: String,
    pub session: Option<u64>,
    pub props: serde_json::Value,
    pub grants: Vec<Grant>,
    /// Started only if its plugin's there.
    pub optional: bool,
}

/// An agent: set up when it's declared, and anew when its setup changes, before what the
/// update that changed it asks for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Agent {
    pub id: AgentId,
    pub setup: Setup,
}

/// What an instance answers: what it asks for, and how it is now.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub cmds: Vec<Cmd>,
    /// None: as it was.
    pub view: Option<View>,
}

/// What's a plugin's, not an instance's: read from its build.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub name: String,
    pub protocol: String,
    pub commands: Vec<Entry>,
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
}

impl Node {
    /// Whether it takes what room a row has: fields, blocks, sessions,
    /// what's typeset (replies, code, diffs), text marked to, and space; and whatever has
    /// one of these in it. The rest are as wide as they need.
    pub fn grows(&self) -> bool {
        match self {
            Node::Text(text) => text.grow,
            Node::Row { children, .. } | Node::Column(children) => children.iter().any(Node::grows),
            Node::Frame(frame) => frame.children.iter().any(Node::grows),
            Node::Over { under, .. } => under.grows(),
            Node::Field { .. }
            | Node::Blocks { .. }
            | Node::Child { .. }
            | Node::Typst(_)
            | Node::Code { .. }
            | Node::Diff { .. }
            | Node::Space => true,
            Node::Since { .. } | Node::Button { .. } => false,
        }
    }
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

#[cfg(test)]
mod tests {
    use super::{Frame, Node, Text};

    #[test]
    fn a_plugin_is_refused_only_for_another_major() {
        assert!(super::compatible("1.0") && super::compatible("1.7") && super::compatible("1"));
        assert!(!super::compatible("2.0") && !super::compatible("0f1e2d3c4b5a6978"));
    }

    #[test]
    fn in_a_row_what_grows_is_what_has_room_to_fill_in_it() {
        let text = |grow| Node::Text(Text { text: "a".into(), grow, ..Text::default() });
        let framed = |children| Node::Frame(Frame { children, ..Frame::default() });
        assert!(!framed(vec![text(false)]).grows(), "a frame is as wide as what's in it");
        assert!(framed(vec![Node::Row { children: vec![text(false), Node::Space], gap: 0, center: false }]).grows());
        assert!(Node::Field { id: "f".into(), placeholder: String::new() }.grows());
    }
}
