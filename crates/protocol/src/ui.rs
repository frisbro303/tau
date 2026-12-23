//! What plugins draw with: gpui's elements, plain, in the theme's colors.

use serde::{Deserialize, Serialize};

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
    /// Code's, as the theme highlights it.
    Comment,
    Keyword,
    Function,
    Str,
    Number,
    Type,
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
    /// Text to write: many lines, as tall as it's given, scrolled. Its changes are told as they
    /// happen (`Edited`), and where the selection is (`Selected`); `SetField` sets it all anew,
    /// `Edit` part of it, and `Mark` says how it looks.
    Editor(Editor),
    /// The child `id`.
    Child { id: String },
    /// The blocks shown, scrolled; while there are none, `empty`, in the middle.
    Blocks { empty: Option<Box<Node>> },
    Graph(Graph),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Graph {
    pub id: String,
    pub height: Option<u16>,
    pub dots: Vec<Dot>,
    pub lines: Vec<Line>,
    pub areas: Vec<Area>,
    #[serde(default)]
    pub selected: Option<usize>,
    #[serde(default)]
    pub area: Option<usize>,
    #[serde(default)]
    pub frame: Option<usize>,
    #[serde(default)]
    pub zooms: i32,
    #[serde(default)]
    pub fits: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Dot {
    pub x: f32,
    pub y: f32,
    pub r: f32,
    pub color: Color,
    #[serde(default)]
    pub hollow: bool,
    pub name: String,
    #[serde(default)]
    pub named: bool,
    pub press: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub from: usize,
    pub to: usize,
    pub color: Color,
    #[serde(default)]
    pub arrow: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub r: f32,
    pub name: String,
    pub level: u8,
    pub color: Color,
}

impl Dot {
    pub fn new(x: f32, y: f32, r: f32, color: Color, name: impl Into<String>) -> Self {
        Self { x, y, r, color, hollow: false, name: name.into(), named: false, press: None }
    }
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

/// Tau's text sizes: every size shown is one of these.
pub mod size {
    pub const SMALL: u8 = 12;
    pub const BODY: u8 = 14;
    pub const HEADING: u8 = 18;
    pub const TITLE: u8 = 24;
    pub const ALL: [u8; 4] = [SMALL, BODY, HEADING, TITLE];

    /// The size of the scale nearest `size`; past the largest, as it is.
    pub fn snap(size: u8) -> u8 {
        if size > TITLE + 8 {
            return size;
        }
        ALL.into_iter().min_by_key(|step| step.abs_diff(size)).unwrap_or(BODY)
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

impl From<Graph> for Node {
    fn from(graph: Graph) -> Node {
        Node::Graph(graph)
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
            Node::Field { .. } | Node::Editor(_) | Node::Blocks { .. } | Node::Child { .. } | Node::Typst { .. } | Node::Graph(_) => true,
            Node::Clock { .. } => false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Editor {
    pub id: String,
    /// The text's column, in pixels: all it's given, if none.
    pub width: Option<u16>,
    /// The page the column is part of, as wide as this: all of it (column, sizes) is scaled
    /// so the page fits what it's given, from 0.6 to 1.75 times.
    pub page: Option<u16>,
    pub font: Option<String>,
    pub size: Option<u8>,
    /// A line's height, in hundredths of its size.
    pub leading: Option<u16>,
    /// Keys its owner takes, as `cmd-k`: told as `Key { field, key: Shortcut }`, in place of
    /// what they'd do.
    #[serde(default)]
    pub keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default)]
    pub code: bool,
}

/// How part of an editor's text looks.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    /// The size of the line it's on: its largest.
    pub size: Option<u8>,
    pub color: Option<Color>,
    pub mono: bool,
    pub underline: Option<Color>,
    pub wavy: bool,
    pub fill: Option<Color>,
    #[serde(default)]
    pub strike: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Look {
    Style(Style),
    /// Not shown.
    Hide,
    /// Shown as `text`: in place of what's there, or (an empty range) as well as it, at its place.
    Show { text: String, style: Style },
    /// Typeset by Typst in place of what's there, on its line, in the editor's size and color:
    /// `source` is Typst (`$x^2$`, say). As it is till it's typeset, or if it can't be.
    Typeset {
        source: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        root: Option<String>,
    },
}

/// `from..to` of an editor's text (byte offsets), as `look` says.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub from: usize,
    pub to: usize,
    pub look: Look,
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

#[cfg(test)]
mod tests {
    use super::{Node, div, text};

    #[test]
    fn what_takes_the_room_in_a_row_is_what_says_so_and_what_fills() {
        assert!(!Node::from(div().child(text("a"))).grows() && Node::from(div().grow()).grows());
        assert!(Node::from(text("a").grow()).grows() && !Node::from(text("a")).grows());
        assert!(Node::Field { id: "f".into(), placeholder: String::new() }.grows() && !Node::Clock { since: 0 }.grows());
    }
}
