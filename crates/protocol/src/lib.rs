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
    /// Owned by another session, which shows it in the window.
    pub presented: bool,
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
    /// To its owner: close me (the owner drops it from its view). From the manager, to a session
    /// another presents in the window: it's closed, and its owner told `Ended`.
    Close,
    /// One of the actions in its presence, picked.
    Do(String),
    /// A call to a tool a child offers (`View::offers`), and its answer.
    Call { call: String, name: String, input: String },
    Answer { call: String, result: Result<String, String> },
    /// What the model's to know with what's sent next. What's told under one `tag` goes in one
    /// block, after the latest `about`; told `alone`, it's all there is under it.
    Context { tag: String, about: String, text: String, alone: bool },
    /// From a session, to those it owns: part of a reply of its didn't typeset, and why.
    Untypeset { text: String, why: String },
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

/// An instance, as the inspector sees it: `id` is its own, and `depth` how far down the tree
/// it is (the manager's sessions are 1), listed each before those it owns.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Instance {
    pub id: u64,
    pub depth: u8,
    pub plugin: String,
    pub description: String,
    pub grants: Vec<Grant>,
    pub working: bool,
    /// Shown in the window as a session of its own.
    pub present: bool,
}

/// A message, as the inspector sees it: when (milliseconds since tau started), from and to
/// which instance, and what, in short.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Said {
    pub at: u64,
    pub from: u64,
    pub to: u64,
    pub what: String,
}

/// What an instance may do beyond itself: given it by its owner, who has it too. The manager
/// has all of them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Grant {
    /// Read and write a file, or all in a folder: a full path.
    Files(String),
    /// Ask the user to pick a file or folder, which it may then use.
    Pick,
    /// Agents on the user's models.
    Models,
    /// Tau's tools for those agents: they read and change any file, and run any command.
    Tools,
    Clipboard,
    /// Have the instances it owns shown in the window as sessions of their own.
    Window,
    /// See the whole tree of instances: each one's plugin, what it's been given, and what's
    /// said between them. Only to look at.
    Inspect,
}

impl Grant {
    /// Whether having this means having `other`: a folder has what's in it.
    pub fn covers(&self, other: &Grant) -> bool {
        match (self, other) {
            (Grant::Files(mine), Grant::Files(theirs)) => std::path::Path::new(theirs).starts_with(mine),
            _ => self == other,
        }
    }

    /// All there is: the manager's.
    pub fn all() -> Vec<Grant> {
        vec![Grant::Files("/".into()), Grant::Pick, Grant::Models, Grant::Tools, Grant::Clipboard, Grant::Window, Grant::Inspect]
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
pub struct Opener {
    pub plugin: String,
    pub tool: Tool,
    pub file: Option<String>,
    pub models: bool,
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
    /// What the surface this one's in puts here.
    Beside,
    /// The child `id` (placed `Inline`), with `beside` where it has [`Node::Beside`].
    Child {
        id: String,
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
    /// part of it, and `Mark` says how it looks.
    Editor(Editor),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Editor {
    pub id: String,
    pub mono: bool,
    /// The text's column, in pixels: all it's given, if none.
    pub width: Option<u16>,
    /// The page the column is part of, as wide as this: all of it (column, sizes) is scaled
    /// so the page fits what it's given, from 0.6 to 1.75 times.
    pub page: Option<u16>,
    pub font: Option<String>,
    pub size: Option<u8>,
    /// A line's height, in hundredths of its size.
    pub leading: Option<u16>,
    /// Its keys: a keystroke (`"ctrl-j"`, `"cmd-shift-z"`) and what it does. No others do
    /// anything but type.
    pub keys: Vec<(String, Act)>,
}

/// What a key does in an editor: something it does itself, or `Tell` its plugin (`Keystroke`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Act {
    Backspace,
    Delete,
    DeleteWord,
    DeleteToLineStart,
    Left,
    Right,
    Up,
    Down,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    TextStart,
    TextEnd,
    PageUp,
    PageDown,
    SelectLeft,
    SelectRight,
    SelectUp,
    SelectDown,
    SelectWordLeft,
    SelectWordRight,
    SelectLineStart,
    SelectLineEnd,
    SelectTextStart,
    SelectTextEnd,
    SelectAll,
    Deselect,
    /// A new line, as indented as the one it's on.
    Newline,
    Indent,
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
    Tell,
}

/// How part of an editor's text looks.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    /// The size of the line it's on: its largest.
    pub size: Option<u8>,
    pub tone: Option<Tone>,
    pub mono: bool,
    pub underline: Option<Tone>,
    pub wavy: bool,
    pub strike: bool,
    pub fill: Option<Tone>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Look {
    Style(Style),
    /// Not shown (its plugin shows it again when the cursor's at it, if it should be).
    Hide,
    /// Shown as `text`: in place of what's there, or (an empty range) as well as it, at its place.
    Show {
        text: String,
        style: Style,
    },
    /// Shown typeset by Typst in place of what's there, on its line, in the editor's size and
    /// color: `source` is Typst (math, say: `$x^2$`). As it is till it's typeset, or if it can't be.
    Typeset {
        source: String,
    },
}

/// `from..to` of an editor's text (byte offsets), as `look` says.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub from: usize,
    pub to: usize,
    pub look: Look,
}

/// A problem Typst found: where, and what.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Problem {
    pub from: usize,
    pub to: usize,
    pub message: String,
    pub error: bool,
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

/// What an instance starts with: what it saved, what its owner gives it (`props`, `grants`),
/// what its plugin remembered (`Remember`), and the plugins' openers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Flags {
    pub saved: Option<String>,
    #[serde(default)]
    pub props: serde_json::Value,
    #[serde(default)]
    pub grants: Vec<Grant>,
    #[serde(default)]
    pub remembered: Option<String>,
    #[serde(default)]
    pub openers: Vec<Opener>,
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
    /// A keystroke an editor's plugin took, as it was named in `keys`.
    Keystroke {
        field: String,
        keystroke: String,
    },
    /// From its owner.
    Owner(Message),
    /// From one it owns, by the name it gave it.
    Child {
        id: String,
        body: Message,
    },
    /// What a child offers its owner's agent (`View::offers`), as it changes.
    Offered {
        child: String,
        tools: Vec<Tool>,
    },
    /// A child of its is gone (closed in the window, say): it's to leave its view.
    Ended(String),
    /// What its owner gives it, as that changes.
    Props(serde_json::Value),
    Grants(Vec<Grant>),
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
    Checked {
        id: String,
        tag: u64,
        problems: Vec<Problem>,
    },
    /// What `Inspect` asked for: the tree, and the last that was said in it, the newest last.
    Inspected {
        tree: Vec<Instance>,
        said: Vec<Said>,
    },
    Plugins(String),
    Woke(String),
    /// Something under a path it watches (`Sub::Watch`) changed.
    Changed(String),
    /// The time, as `Sub::Clock` has it told: milliseconds since 1970, and minutes east of UTC.
    Clock {
        utc: u64,
        offset: i32,
    },
    /// Part of a block it shows (`text`, of a `Node::Typst`) didn't typeset, and why: told once.
    Untypeset {
        block: BlockId,
        text: String,
        why: String,
    },
    Failed(String),
    Closing,
    /// The manager's: the sessions in the window.
    Open(Vec<Open>),
    /// The manager's: what a session asked of it.
    Asked {
        from: String,
        request: Request,
    },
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

/// What an instance asks of the manager; the manager's own asks are tau's to do.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Request {
    /// The finder, opened.
    Find,
    /// That session shown, or started.
    Go(Target),
    /// Tau relaunched, from its app as it is now, the sessions open reopened; once nothing's
    /// working, or at once if asked again.
    Relaunch,
    /// Every instance takes up its plugin's newest build, once it's idle: told as `Plugins`.
    ReloadPlugins,
    /// The manager's: what's saved, told as `Sessions`.
    Sessions,
    /// The manager's: the plugins' commands, told as `Commands`.
    Commands,
    /// The manager's: relaunched now, the sessions `open` (the one shown first) reopened.
    Restart(Vec<String>),
    /// The manager's: a session's plugin taken up anew from its file, now.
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
    /// A child placed in the window, shown.
    Go(String),
    Ask(Request),
    SetField {
        id: String,
        text: String,
    },
    /// `from..to` of an editor's text replaced with `text`: it can be undone, and isn't told back.
    Edit {
        id: String,
        from: usize,
        to: usize,
        text: String,
    },
    /// An editor's selection (the cursor, if empty), scrolled to.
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
    /// What's typed goes to the field `id`. Each surface has one field that takes what's typed:
    /// the one last asked for so, or else the one that last came into its layout, or else its
    /// first; when that one leaves the layout, the one that had it before takes it back.
    FocusField(String),
    Scroll(Scroll),
    /// The user's asked to pick a file or folder; only what they've picked can be read or written.
    Pick(Pick),
    Read(String),
    Write {
        path: String,
        text: String,
    },
    List(String),
    /// What Typst makes of `source`, told as `Checked`; a newer one of the same `id` takes the
    /// place of one not yet begun.
    Check {
        id: String,
        tag: u64,
        source: String,
    },
    Copy(String),
    /// What its plugin's to remember, for all its instances, now and later: given in `Flags`.
    Remember(String),
    ListPlugins,
    /// The tree of instances, and what's been said in it, told as `Inspected` (`Grant::Inspect`).
    Inspect,
    /// It's saved, as `save` has it.
    Save,
    /// `Woke(tag)` told after `after` milliseconds.
    Wake {
        after: u64,
        tag: String,
    },
}

/// How an instance is, whole: tau makes the world match it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub title: String,
    pub listed: bool,
    pub ui: Option<Node>,
    pub blocks: Vec<Shown>,
    pub presence: Option<Presence>,
    /// Tools for its owner's agent, called with `Message::Call`.
    pub offers: Vec<Tool>,
    pub children: Vec<Child>,
    pub agents: Vec<Agent>,
    pub subs: Vec<Sub>,
}

/// A block, in order: its node, unless it's as it was last told.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    pub id: BlockId,
    pub growing: bool,
    pub node: Option<Node>,
}

/// An instance it owns, named by it: of `plugin` (or the saved `session`), given `props` and
/// `grants`, and placed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Child {
    pub id: String,
    pub plugin: String,
    pub session: Option<u64>,
    pub props: serde_json::Value,
    pub grants: Vec<Grant>,
    pub place: Place,
    /// Started only if its plugin's there.
    pub optional: bool,
}

/// Where a child is: nowhere, where its owner's `ui` has `Node::Child`, or in the window as a
/// session of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Place {
    #[default]
    None,
    Inline,
    Window,
}

/// An agent: set up when it's declared, and anew when its setup changes, before what the
/// update that changed it asks for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Agent {
    pub id: AgentId,
    pub setup: Setup,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Sub {
    /// `Changed(path)` told when something under it changes.
    Watch(String),
    /// `Clock` told now, and every `every` milliseconds.
    Clock { every: u64 },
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
    pub openers: Vec<OpenerEntry>,
    pub skills: Vec<Skill>,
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

/// A tool that opens an instance of the plugin, beside the chat that called it, with the
/// call's input as its props: given the file named by the input's `file` field, and the models
/// if it says.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OpenerEntry {
    pub name: String,
    pub description: String,
    pub schema: String,
    pub file: Option<String>,
    pub models: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub text: String,
}

impl Node {
    /// Whether it takes what room a row has: fields, editors, blocks, sessions, documents,
    /// what's typeset (replies, code, diffs), text marked to, and space; and whatever has
    /// one of these in it. The rest are as wide as they need.
    pub fn grows(&self) -> bool {
        match self {
            Node::Text(text) => text.grow,
            Node::Row { children, .. } | Node::Column(children) | Node::Split(children) => children.iter().any(Node::grows),
            Node::Frame(frame) => frame.children.iter().any(Node::grows),
            Node::Over { under, .. } => under.grows(),
            Node::Field { .. }
            | Node::Editor(_)
            | Node::Blocks { .. }
            | Node::Child { .. }
            | Node::Document(_)
            | Node::Typst(_)
            | Node::Code { .. }
            | Node::Diff { .. }
            | Node::Space => true,
            Node::Since { .. } | Node::Button { .. } | Node::Beside => false,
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
    use super::{Frame, Grant, Node, Text};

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
        assert!(Node::Field { id: "f".into(), placeholder: String::new() }.grows() && !Node::Beside.grows());
    }

    #[test]
    fn a_folder_given_covers_what_is_in_it_and_nothing_else() {
        let given = Grant::Files("/d/notes".into());
        assert!(given.covers(&Grant::Files("/d/notes/a.typ".into())));
        assert!(given.covers(&Grant::Files("/d/notes".into())));
        assert!(!given.covers(&Grant::Files("/d/notes-old/a.typ".into())), "by whole names");
        assert!(!given.covers(&Grant::Models));
        assert!(Grant::all().iter().any(|all| all.covers(&Grant::Files("/anywhere".into()))));
    }
}
