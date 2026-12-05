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
    /// A session of `plugin`, given `path` (one the session asking may use).
    Hand {
        plugin: String,
        path: String,
    },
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
    /// part of it, and `Mark` says how it looks.
    Editor(Editor),
    /// Pixels its plugin paints (`Paint`), as wide as it's given and `height` tall (or as
    /// tall as it's given, if 0): its size
    /// is told (`Sized`), and what the pointer does in it (`Pointer`).
    Canvas {
        id: String,
        height: u16,
    },
    /// A slider at `value`, from `min` to `max` (in steps of `step`, if there are): where it's
    /// dragged to is told (`Slid`).
    Slider {
        id: String,
        min: f64,
        max: f64,
        value: f64,
        step: Option<f64>,
    },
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
    /// `node`, `height` tall, under the line the mark ends on.
    Below {
        node: Box<Node>,
        height: u16,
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
    /// A keystroke an editor's plugin took, as it was named in `keys`.
    Keystroke {
        field: String,
        keystroke: String,
    },
    /// The surface it's in gave it a file or folder: it can read and write it, as if picked.
    Given(String),
    Woke(String),
    Checked {
        tag: u64,
        problems: Vec<Problem>,
    },
    /// A file's bytes, as `Load` asked.
    Loaded {
        path: String,
        bytes: Result<Bytes, String>,
    },
    /// A canvas's size, in points, and how many pixels are a point there.
    Sized {
        canvas: String,
        width: f32,
        height: f32,
        scale: f32,
    },
    /// A slider was dragged to `value`.
    Slid {
        id: String,
        value: f64,
    },
    /// Whether a canvas can be seen: in view, in a session that's shown.
    Shown {
        canvas: String,
        shown: bool,
    },
    /// What the pointer did in a canvas: where, in points from its top left.
    Pointer {
        canvas: String,
        pointer: Pointer,
        x: f32,
        y: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Pointer {
    Down,
    Move,
    Up,
    /// The wheel, or two fingers: by how much.
    Scroll {
        dx: f32,
        dy: f32,
    },
}

/// Bytes, as base64 between tau and its plugins.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bytes(pub Vec<u8>);

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

impl Serialize for Bytes {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = String::with_capacity(self.0.len().div_ceil(3) * 4);
        for chunk in self.0.chunks(3) {
            let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
            for i in 0..4 {
                out.push(if i <= chunk.len() { BASE64[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
            }
        }
        serializer.serialize_str(&out)
    }
}

impl<'de> Deserialize<'de> for Bytes {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        let value = |c: u8| BASE64.iter().position(|&b| b == c).map(|v| v as u32);
        let mut out = Vec::with_capacity(text.len() / 4 * 3);
        for chunk in text.trim_end_matches('=').as_bytes().chunks(4) {
            let mut n = 0;
            for (i, &c) in chunk.iter().enumerate() {
                n |= value(c).ok_or_else(|| serde::de::Error::custom("not base64"))? << (18 - 6 * i);
            }
            out.extend((0..chunk.len().saturating_sub(1)).map(|i| (n >> (16 - 8 * i)) as u8));
        }
        Ok(Bytes(out))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Effect {
    Show {
        block: BlockId,
        node: Node,
        growing: bool,
    },
    Append {
        block: BlockId,
        text: String,
    },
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
    Say {
        to: u64,
        text: String,
    },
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
    /// The user's asked to pick a file or folder; only what they've picked can be read or written.
    Pick(Pick),
    Read(String),
    Write {
        path: String,
        text: String,
    },
    List(String),
    /// How an editor's text looks: all of it, anew.
    Mark {
        id: String,
        marks: Vec<Mark>,
    },
    /// An editor's selection (the cursor, if empty), scrolled to.
    Select {
        id: String,
        from: usize,
        to: usize,
    },
    /// What's typed goes to the field `id`.
    FocusField(String),
    /// A file or folder for a surface in it, `to`: one it may use itself, or any, if it's one of tau's own.
    Give {
        to: u64,
        path: String,
    },
    /// A session of `plugin` given `path`, of what this may use: asked of the sessions plugin.
    Hand {
        plugin: String,
        path: String,
    },
    /// `Woke(tag)` told after `after` milliseconds.
    Wake {
        after: u64,
        tag: String,
    },
    /// What Typst makes of `source`, told as `Checked`.
    Check {
        tag: u64,
        source: String,
    },
    Scroll(Scroll),
    /// A file's bytes, told as `Loaded`.
    Load(String),
    /// Canvas `canvas` is to show what `pixels` gives for it now: `width` by `height` pixels.
    Paint {
        canvas: String,
        width: u32,
        height: u32,
    },
}

pub trait Plugin {
    fn name(&self) -> &str;
    fn handle(&mut self, event: Event, now: u64) -> Vec<Effect>;
    fn save(&self) -> Option<String>;
    /// What a canvas it painted shows: RGBA, top row first.
    fn pixels(&mut self, _canvas: &str) -> Vec<u8> {
        Vec::new()
    }
}

#[cfg(test)]
mod bytes {
    use super::Bytes;

    #[test]
    fn bytes_go_as_base64_and_come_back() {
        for n in 0..7 {
            let bytes = Bytes((0..n).map(|i| (i * 97 + 13) as u8).collect());
            let sent = serde_json::to_string(&bytes).unwrap();
            assert_eq!(serde_json::from_str::<Bytes>(&sent).unwrap(), bytes);
        }
        assert_eq!(serde_json::to_string(&Bytes(b"Man".to_vec())).unwrap(), "\"TWFu\"");
        assert_eq!(serde_json::to_string(&Bytes(b"Ma".to_vec())).unwrap(), "\"TWE=\"");
    }
}
