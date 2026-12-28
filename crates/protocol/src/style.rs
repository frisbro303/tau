use serde::{Deserialize, Serialize};

use crate::ui::Color;

pub const REFERENCE: f32 = crate::ui::size::BODY as f32;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Length {
    Rem(f32),
    Px(f32),
    Percent(f32),
    Auto,
}

impl Length {
    pub fn of(px: f32) -> Self {
        Length::Rem(px / REFERENCE)
    }
    pub fn pixels(self) -> Option<f32> {
        match self {
            Length::Rem(rem) => Some(rem * REFERENCE),
            Length::Px(px) => Some(px),
            Length::Percent(_) | Length::Auto => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Paint {
    Theme(Color),
    Rgba(u32),
}

impl From<Color> for Paint {
    fn from(color: Color) -> Self {
        Paint::Theme(color)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Background {
    Paint(Paint),
    Linear { angle: f32, from: Paint, to: Paint },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sides {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottom: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<Length>,
}

impl Sides {
    pub fn all(length: Length) -> Self {
        Self::axes(length, length)
    }

    pub fn axes(across: Length, down: Length) -> Self {
        Self { top: Some(down), right: Some(across), bottom: Some(down), left: Some(across) }
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Corners {
    pub top_left: f32,
    pub top_right: f32,
    pub bottom_right: f32,
    pub bottom_left: f32,
}

impl Corners {
    pub fn all(rem: f32) -> Self {
        Self { top_left: rem, top_right: rem, bottom_right: rem, bottom_left: rem }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Border {
    pub width: Sides,
    pub color: Paint,
    #[serde(default)]
    pub dashed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shadow {
    pub color: Paint,
    pub x: Length,
    pub y: Length,
    pub blur: Length,
    #[serde(default = "no_spread")]
    pub spread: Length,
}

fn no_spread() -> Length {
    Length::Px(0.)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Display {
    Flex,
    Grid { columns: u16 },
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Direction {
    Column,
    Row,
    ColumnReverse,
    RowReverse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
    Baseline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Justify {
    Start,
    Center,
    End,
    Between,
    Around,
    Evenly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Position {
    Relative,
    Absolute,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Overflow {
    Visible,
    Hidden,
    Scroll,
    /// Scrolls, shown first at its end, and kept there as it grows while it's there.
    Bottom,
    /// Scrolls, shown first at the start of its last child, and again whenever a child is
    /// added; as that grows it isn't followed, but left where it's scrolled to.
    Latest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cursor {
    Arrow,
    Pointer,
    Text,
    Grab,
    Grabbing,
    ResizeColumn,
    ResizeRow,
    NotAllowed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Font {
    Ui,
    Mono,
    Named(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display: Option<Display>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direction: Option<Direction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wrap: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<Align>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align_self: Option<Align>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub justify: Option<Justify>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap: Option<Length>,
    #[serde(skip_serializing_if = "Sides::is_empty")]
    pub padding: Sides,
    #[serde(skip_serializing_if = "Sides::is_empty")]
    pub margin: Sides,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_width: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_height: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_width: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_height: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grow: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shrink: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub basis: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aspect: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<Position>,
    #[serde(skip_serializing_if = "Sides::is_empty")]
    pub inset: Sides,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overflow_x: Option<Overflow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overflow_y: Option<Overflow>,
    /// Drawn over all else, what comes after it too (a card over the next block, say).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raised: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<Background>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border: Option<Border>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius: Option<Corners>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shadows: Vec<Shadow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<Cursor>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Paint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<Font>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub leading: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_align: Option<TextAlign>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strike: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub truncate: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nowrap: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<u16>,
}

impl Style {
    pub fn floats(&self) -> bool {
        self.position == Some(Position::Absolute)
    }
    pub fn grows(&self) -> bool {
        self.grow.is_some_and(|grow| grow > 0.)
    }
    pub fn fixed_width(&self) -> Option<f32> {
        self.width.and_then(Length::pixels)
    }

    pub fn row(&self) -> bool {
        matches!(self.direction, Some(Direction::Row | Direction::RowReverse))
    }
}
