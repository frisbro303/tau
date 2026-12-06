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

/// A color of tau's theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Color {
    Foreground,
    Muted,
    Dim,
    Accent,
    Danger,
    Warning,
    Success,
    Link,
    Border,
    Background,
    Surface,
    /// What the user said, behind it.
    User,
    /// Behind a tool call: running, done, failed.
    Pending,
    Passed,
    Failed,
}

/// What's drawn: gpui's elements, plain. A [`Div`] lays out what's in it as flexbox does, one
/// under another or in a row, and sets how the text in it looks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Node {
    Div(Div),
    Text(Text),
    /// Typst, typeset as wide as it's given: a reply, a block at a time (as it grows, while
    /// its block does); or `whole`, as one page with no margin (code, say). Its source can use
    /// the theme's colors, as `tau.accent` and so on.
    Typst { source: String, whole: bool },
    /// How long since `since` (milliseconds since tau started), going on.
    Clock { since: u64 },
    /// Text to type in: told as it changes, and when Enter's pressed.
    Field { id: String, placeholder: String },
    /// The child `id`.
    Child { id: String },
    /// The blocks shown, scrolled; while there are none, `empty`, in the middle.
    Blocks { empty: Option<Box<Node>> },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Div {
    pub children: Vec<Node>,
    /// Side by side; else one under another.
    pub row: bool,
    pub gap: u16,
    /// Room inside it: across, and down.
    pub pad: (u16, u16),
    /// It takes the room there is: in a row, shared with the others that do.
    pub grow: bool,
    pub width: Option<u16>,
    /// What's in it lined up on their middles.
    pub center: bool,
    /// Over what's before it in the one it's in, `top` down from its top, in the middle.
    pub float: Option<u16>,
    pub fill: Option<Color>,
    pub border: Option<Color>,
    /// A line along its top.
    pub rule: Option<Color>,
    pub round: u8,
    pub shadow: bool,
    /// Told as `Pressed` when it's clicked.
    pub press: Option<String>,
    pub hover: Option<Color>,
    /// How the text in it looks, unless the text says.
    pub color: Option<Color>,
    pub size: Option<u8>,
    pub bold: bool,
    pub mono: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Text {
    pub text: String,
    pub color: Option<Color>,
    pub size: Option<u8>,
    pub bold: bool,
    /// In a row, it takes the room there is; or it's this wide.
    pub grow: bool,
    pub width: Option<u16>,
}

/// A box, to build on as gpui's `div()` is.
pub fn div() -> Div {
    Div::default()
}

pub fn text(text: impl Into<String>) -> Text {
    Text { text: text.into(), ..Text::default() }
}

impl Div {
    pub fn child(mut self, child: impl Into<Node>) -> Self {
        self.children.push(child.into());
        self
    }

    pub fn children<N: Into<Node>>(mut self, children: impl IntoIterator<Item = N>) -> Self {
        self.children.extend(children.into_iter().map(Into::into));
        self
    }

    pub fn row(self) -> Self {
        Self { row: true, ..self }
    }

    pub fn gap(self, gap: u16) -> Self {
        Self { gap, ..self }
    }

    pub fn pad(self, across: u16, down: u16) -> Self {
        Self { pad: (across, down), ..self }
    }

    pub fn grow(self) -> Self {
        Self { grow: true, ..self }
    }

    pub fn width(self, width: u16) -> Self {
        Self { width: Some(width), ..self }
    }

    pub fn center(self) -> Self {
        Self { center: true, ..self }
    }

    pub fn float(self, top: u16) -> Self {
        Self { float: Some(top), ..self }
    }

    pub fn fill(self, fill: impl Into<Option<Color>>) -> Self {
        Self { fill: fill.into(), ..self }
    }

    pub fn border(self, border: Color) -> Self {
        Self { border: Some(border), ..self }
    }

    pub fn rule(self, rule: Color) -> Self {
        Self { rule: Some(rule), ..self }
    }

    pub fn round(self, round: u8) -> Self {
        Self { round, ..self }
    }

    pub fn shadow(self) -> Self {
        Self { shadow: true, ..self }
    }

    pub fn press(self, press: impl Into<String>) -> Self {
        Self { press: Some(press.into()), ..self }
    }

    pub fn hover(self, hover: Color) -> Self {
        Self { hover: Some(hover), ..self }
    }

    pub fn color(self, color: Color) -> Self {
        Self { color: Some(color), ..self }
    }

    pub fn size(self, size: u8) -> Self {
        Self { size: Some(size), ..self }
    }

    pub fn bold(self) -> Self {
        Self { bold: true, ..self }
    }

    pub fn mono(self) -> Self {
        Self { mono: true, ..self }
    }
}

impl Text {
    pub fn color(self, color: Color) -> Self {
        Self { color: Some(color), ..self }
    }

    pub fn size(self, size: u8) -> Self {
        Self { size: Some(size), ..self }
    }

    pub fn bold(self) -> Self {
        Self { bold: true, ..self }
    }

    pub fn grow(self) -> Self {
        Self { grow: true, ..self }
    }

    pub fn width(self, width: u16) -> Self {
        Self { width: Some(width), ..self }
    }
}

impl From<Div> for Node {
    fn from(div: Div) -> Node {
        Node::Div(div)
    }
}

impl From<Text> for Node {
    fn from(text: Text) -> Node {
        Node::Text(text)
    }
}

impl Node {
    /// Whether it takes the room a row has: what's marked to, fields, blocks, children and
    /// what's typeset.
    pub fn grows(&self) -> bool {
        match self {
            Node::Div(div) => div.grow,
            Node::Text(text) => text.grow,
            Node::Field { .. } | Node::Blocks { .. } | Node::Child { .. } | Node::Typst { .. } => true,
            Node::Clock { .. } => false,
        }
    }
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
    use super::{Node, div, text};

    #[test]
    fn a_plugin_is_refused_only_for_another_major() {
        assert!(super::compatible("1.0") && super::compatible("1.7") && super::compatible("1"));
        assert!(!super::compatible("2.0") && !super::compatible("0f1e2d3c4b5a6978"));
    }

    #[test]
    fn what_takes_the_room_in_a_row_is_what_says_so_and_what_fills() {
        assert!(!Node::from(div().child(text("a"))).grows() && Node::from(div().grow()).grows());
        assert!(Node::from(text("a").grow()).grows() && !Node::from(text("a")).grows());
        assert!(Node::Field { id: "f".into(), placeholder: String::new() }.grows() && !Node::Clock { since: 0 }.grows());
    }
}
