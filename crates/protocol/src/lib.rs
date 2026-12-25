use serde::{Deserialize, Serialize};

mod draw;
mod style;
mod ui;

pub use draw::*;
pub use style::*;
pub use ui::*;

// The protocol's version, "major.minor". A plugin is refused only when its major differs from
// tau's. Raise the major only for a breaking change: a variant or field renamed, removed, or
// given another type or meaning. Raise the minor for anything added.
//
// Rules for changing what's here:
// - Never rename or remove: add, and deprecate what's replaced.
// - A field added to a struct or variant gets #[serde(default)], so what's older still reads.
// - Both sides skip what they can't read: plugins a message, tau a command.
pub const PROTOCOL: &str = "2.0";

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
    /// Read and write any file.
    Files,
}

impl Grant {
    /// All there is: the manager's.
    pub fn all() -> Vec<Grant> {
        vec![Grant::Models, Grant::Tools, Grant::Clipboard, Grant::Files]
    }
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
    /// Its one session runs from when tau starts, unseen till it's gone to.
    #[serde(default)]
    pub background: bool,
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
    Shell(String),
    CompleteShell(String),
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
    JobFinished {
        id: u64,
        ended: String,
        command: String,
    },
    Asks {
        call: String,
        name: String,
        input: String,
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

pub type BlockId = u64;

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
    /// The `Wake` of this tag.
    Woke(String),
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

/// What's in a folder: a file or folder, by name, and when it last changed (milliseconds since
/// 1970).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct File {
    pub name: String,
    pub folder: bool,
    pub modified: u64,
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
    ScrollIn {
        id: String,
        to: Scroll,
    },
    Copy(String),
    /// A file, told as `Read` (`Grant::Files`).
    Read(String),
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
    #[test]
    fn a_plugin_is_refused_only_for_another_major() {
        assert!(super::compatible("2.0") && super::compatible("2.7") && super::compatible("2"));
        assert!(!super::compatible("1.3") && !super::compatible("3.0") && !super::compatible("0f1e2d3c4b5a6978"));
    }

    #[test]
    fn a_float_is_centred_and_no_wider_than_its_box() {
        let style = super::div().width(520).float(40).style;
        assert!(style.floats() && !style.grows());
        assert_eq!((style.margin.left, style.margin.right), (Some(super::Length::Auto), Some(super::Length::Auto)));
        assert_eq!(style.max_width, Some(super::Length::Percent(100.)));
        assert_eq!(style.fixed_width(), Some(520.));
    }
}
