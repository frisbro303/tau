//! What plugins draw with: gpui's elements, plain, in the theme's colors.

use serde::{Deserialize, Serialize};

use crate::draw::*;
use crate::style::*;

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
    Typst {
        source: String,
        whole: bool,
    },
    /// Page `page` (from 1) of the PDF at `path`, filling the box it's in (give the box the
    /// page's aspect). Drawn at a few sizes only and scaled between them, so it can be zoomed
    /// smoothly; what was drawn shows until what's sharper is.
    Pdf {
        path: String,
        page: u32,
    },
    /// The Typst document written in field `field`, every page, typeset as it's written, as
    /// wide as it's given: compiled in the project `root` is in (its folder, or the one above it
    /// with `typst.toml` or `.git`), if it's given one, so what it imports and shows is found.
    Preview {
        field: String,
        #[serde(default)]
        root: Option<String>,
    },
    /// How long since `since` (milliseconds since tau started), going on.
    Clock {
        since: u64,
    },
    /// Text to type in: told as it changes, and when Enter's pressed.
    Field {
        id: String,
        placeholder: String,
    },
    /// Text to write: many lines, as tall as it's given, scrolled. Its changes are told as they
    /// happen (`Edited`), and where the selection is (`Selected`); `SetField` sets it all anew,
    /// `Edit` part of it, and `Mark` says how it looks.
    Editor(Editor),
    /// The child `id`.
    Child {
        id: String,
    },
    /// Where the window's owner, the manager, has what's asked of the user drawn (`Cmd::Ask`,
    /// and tau's own questions): nothing, while nothing's asked. Only the root's is drawn.
    Questions,
    /// The blocks shown, scrolled; while there are none, `empty`, in the middle.
    Blocks {
        empty: Option<Box<Node>>,
    },
    Graph(Graph),
    Rich(Rich),
    Image(Image),
    Canvas(Canvas),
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
#[serde(default)]
pub struct Div {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub style: Style,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hover: Option<Box<Style>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<Box<Style>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub press: Option<String>,
    #[serde(skip_serializing_if = "On::is_empty")]
    pub on: On,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Node>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Text {
    pub text: String,
    pub style: Style,
}

pub fn div() -> Div {
    Div::default()
}

pub fn text(text: impl Into<String>) -> Text {
    Text { text: text.into(), ..Text::default() }
}

fn shadow_lg() -> Vec<Shadow> {
    let black = Paint::Rgba(0x0000_001a);
    vec![
        Shadow { color: black, x: Length::Px(0.), y: Length::Px(10.), blur: Length::Px(15.), spread: Length::Px(-3.) },
        Shadow { color: black, x: Length::Px(0.), y: Length::Px(4.), blur: Length::Px(6.), spread: Length::Px(-4.) },
    ]
}

macro_rules! styled {
    ($kind:ty) => {
        impl $kind {
            pub fn style(mut self, edit: impl FnOnce(&mut Style)) -> Self {
                edit(&mut self.style);
                self
            }

            pub fn grow(self) -> Self {
                self.style(|s| s.grow = Some(1.))
            }

            pub fn width(self, width: u16) -> Self {
                self.style(|s| s.width = Some(Length::of(f32::from(width))))
            }

            pub fn color(self, color: impl Into<Paint>) -> Self {
                let color = color.into();
                self.style(|s| s.color = Some(color))
            }

            pub fn size(self, size: u8) -> Self {
                self.style(|s| s.size = Some(Length::of(f32::from(size::snap(size)))))
            }

            pub fn bold(self) -> Self {
                self.style(|s| s.weight = Some(700))
            }

            pub fn mono(self) -> Self {
                self.style(|s| s.font = Some(Font::Mono))
            }
        }
    };
}

styled!(Div);
listens!(Div);
listens!(Canvas);
styled!(Text);
styled!(Rich);
styled!(Image);
styled!(Canvas);

impl Div {
    pub fn id(self, id: impl Into<String>) -> Self {
        Self { id: Some(id.into()), ..self }
    }

    pub fn child(mut self, child: impl Into<Node>) -> Self {
        self.children.push(child.into());
        self
    }

    pub fn children<N: Into<Node>>(mut self, children: impl IntoIterator<Item = N>) -> Self {
        self.children.extend(children.into_iter().map(Into::into));
        self
    }

    pub fn row(self) -> Self {
        self.style(|s| s.direction = Some(Direction::Row))
    }

    pub fn gap(self, gap: u16) -> Self {
        self.style(|s| s.gap = Some(Length::of(f32::from(gap))))
    }

    pub fn pad(self, across: u16, down: u16) -> Self {
        self.style(|s| s.padding = Sides::axes(Length::of(f32::from(across)), Length::of(f32::from(down))))
    }

    pub fn center(self) -> Self {
        self.style(|s| s.align = Some(Align::Center))
    }

    pub fn float(self, top: u16) -> Self {
        self.style(|s| {
            s.position = Some(Position::Absolute);
            s.inset = Sides { top: Some(Length::of(f32::from(top))), left: Some(Length::Px(0.)), right: Some(Length::Px(0.)), bottom: None };
            s.margin = Sides { left: Some(Length::Auto), right: Some(Length::Auto), ..Sides::default() };
            s.max_width = Some(Length::Percent(100.));
        })
    }

    pub fn fill(self, fill: impl Into<Option<Color>>) -> Self {
        let fill = fill.into();
        self.style(|s| s.background = fill.map(|fill| Background::Paint(fill.into())))
    }

    pub fn border(self, border: Color) -> Self {
        self.style(|s| s.border = Some(Border { width: Sides::all(Length::Px(1.)), color: border.into(), dashed: false }))
    }

    pub fn rule(self, rule: Color) -> Self {
        self.style(|s| s.border = Some(Border { width: Sides { top: Some(Length::Px(1.)), ..Sides::default() }, color: rule.into(), dashed: false }))
    }

    pub fn round(self, round: u8) -> Self {
        self.style(|s| s.radius = Some(Corners::all(f32::from(round) / REFERENCE)))
    }

    pub fn shadow(self) -> Self {
        self.style(|s| s.shadows = shadow_lg())
    }

    pub fn press(self, press: impl Into<String>) -> Self {
        Self { press: Some(press.into()), ..self }
    }

    pub fn hover(mut self, hover: Color) -> Self {
        self.hover.get_or_insert_with(Default::default).background = Some(Background::Paint(hover.into()));
        self
    }

    pub fn hovered(mut self, edit: impl FnOnce(&mut Style)) -> Self {
        edit(self.hover.get_or_insert_with(Default::default));
        self
    }

    pub fn pressing(mut self, edit: impl FnOnce(&mut Style)) -> Self {
        edit(self.active.get_or_insert_with(Default::default));
        self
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
            Node::Div(div) => div.style.grows(),
            Node::Text(text) => text.style.grows(),
            Node::Rich(rich) => rich.style.grows(),
            Node::Image(image) => image.style.grows(),
            Node::Canvas(canvas) => canvas.style.grows(),
            Node::Field { .. } | Node::Editor(_) | Node::Blocks { .. } | Node::Child { .. } | Node::Typst { .. } | Node::Graph(_) => true,
            Node::Clock { .. } | Node::Pdf { .. } | Node::Preview { .. } | Node::Questions => false,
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
    /// what they'd do. `cmd-click` is a click with ⌘ held: the cursor's put there first.
    #[serde(default)]
    pub keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default)]
    pub code: bool,
}

/// How part of an editor's text looks.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MarkStyle {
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
    Style(MarkStyle),
    /// Not shown.
    Hide,
    /// Shown as `text`: in place of what's there, or (an empty range) as well as it, at its place.
    Show {
        text: String,
        style: MarkStyle,
    },
    /// What's likely typed next: `text`, shown grey at its place (an empty range) while the
    /// cursor's there. Its plugin takes it (Tab, say: one of its editor's `keys`) with an `Edit`.
    Ghost {
        text: String,
    },
    /// Styled so, and `text` said of it while the cursor's in it: what's wrong there, say.
    Note {
        text: String,
        style: MarkStyle,
    },
    /// What could be put in at its place, a list under it, `picked` marked: its plugin takes the
    /// keys that move through it and take one (as its editor's `keys`).
    Choices {
        choices: Vec<Choice>,
        picked: usize,
    },
    /// Typeset by Typst in place of what's there, on its line, in the editor's size and color:
    /// `source` is Typst (`$x^2$`, say). As it is till it's typeset, or if it can't be.
    Typeset {
        source: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        root: Option<String>,
    },
}

/// One of [`Look::Choices`]: what it's called, and a word on it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    pub label: String,
    #[serde(default)]
    pub detail: String,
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
