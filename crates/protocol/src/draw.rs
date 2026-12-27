use serde::{Deserialize, Serialize};

use crate::style::*;
use crate::ui::Node;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rich {
    #[serde(skip_serializing_if = "is_plain")]
    pub style: Style,
    pub spans: Vec<Span>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Span {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Paint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<Paint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<Font>,
    #[serde(skip_serializing_if = "is_false")]
    pub italic: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub underline: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub strike: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub press: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Image {
    #[serde(default, skip_serializing_if = "is_plain")]
    pub style: Style,
    pub source: Source,
    #[serde(default)]
    pub fit: Fit,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    Path(String),
    Bytes { format: Format, base64: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Format {
    Png,
    Jpeg,
    Webp,
    Gif,
    Svg,
    Bmp,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fit {
    #[default]
    Contain,
    Cover,
    Fill,
    ScaleDown,
    None,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Canvas {
    #[serde(skip_serializing_if = "is_plain")]
    pub style: Style,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<ViewBox>,
    pub shapes: Vec<Shape>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub press: Option<String>,
    #[serde(skip_serializing_if = "On::is_empty")]
    pub on: On,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    Rect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        #[serde(default)]
        radius: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fill: Option<Paint>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke: Option<Stroke>,
    },
    Circle {
        x: f32,
        y: f32,
        r: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fill: Option<Paint>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke: Option<Stroke>,
    },
    Path {
        segments: Vec<Segment>,
        #[serde(default)]
        closed: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fill: Option<Paint>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke: Option<Stroke>,
    },
    Text {
        x: f32,
        y: f32,
        text: String,
        size: f32,
        color: Paint,
        #[serde(default)]
        anchor: Anchor,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        font: Option<Font>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        weight: Option<u16>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    pub paint: Paint,
    pub width: f32,
    #[serde(default)]
    pub dashed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Segment {
    Move { x: f32, y: f32 },
    Line { x: f32, y: f32 },
    Quad { cx: f32, cy: f32, x: f32, y: f32 },
    Cubic { c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Anchor {
    #[default]
    Start,
    Middle,
    End,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct On {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub double: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secondary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hover: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wheel: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pan: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drop: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keys: Option<String>,
}

impl On {
    pub fn is_empty(&self) -> bool {
        *self == On::default()
    }

    pub fn pointer(&self) -> bool {
        self.double.is_some() || self.secondary.is_some() || self.hover.is_some() || self.drag.is_some() || self.wheel.is_some() || self.pan.is_some()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Pointer {
    Press,
    Double,
    Secondary,
    Down,
    Move,
    Up,
    Enter,
    Leave,
    Wheel {
        dx: f32,
        dy: f32,
    },
    /// A sideways scroll, as a share of its width.
    Pan {
        dx: f32,
    },
}

macro_rules! listens {
    ($kind:ty) => {
        impl $kind {
            pub fn on(mut self, edit: impl FnOnce(&mut On)) -> Self {
                edit(&mut self.on);
                self
            }

            pub fn on_double(self, tag: impl Into<String>) -> Self {
                self.on(|on| on.double = Some(tag.into()))
            }

            pub fn on_secondary(self, tag: impl Into<String>) -> Self {
                self.on(|on| on.secondary = Some(tag.into()))
            }

            pub fn on_hover(self, tag: impl Into<String>) -> Self {
                self.on(|on| on.hover = Some(tag.into()))
            }

            pub fn on_drag(self, tag: impl Into<String>) -> Self {
                self.on(|on| on.drag = Some(tag.into()))
            }

            pub fn on_wheel(self, tag: impl Into<String>) -> Self {
                self.on(|on| on.wheel = Some(tag.into()))
            }

            pub fn on_pan(self, tag: impl Into<String>) -> Self {
                self.on(|on| on.pan = Some(tag.into()))
            }

            pub fn on_drop(self, tag: impl Into<String>) -> Self {
                self.on(|on| on.drop = Some(tag.into()))
            }

            pub fn on_keys(self, tag: impl Into<String>) -> Self {
                self.on(|on| on.keys = Some(tag.into()))
            }
        }
    };
}
pub(crate) use listens;

fn is_plain(style: &Style) -> bool {
    *style == Style::default()
}

fn is_false(b: &bool) -> bool {
    !*b
}

pub fn rich(spans: impl IntoIterator<Item = Span>) -> Rich {
    Rich { spans: spans.into_iter().collect(), ..Rich::default() }
}

pub fn span(text: impl Into<String>) -> Span {
    Span { text: text.into(), ..Span::default() }
}

pub fn image(source: Source) -> Image {
    Image { style: Style::default(), source, fit: Fit::default() }
}

pub fn canvas(view: Option<ViewBox>, shapes: impl IntoIterator<Item = Shape>) -> Canvas {
    Canvas { view, shapes: shapes.into_iter().collect(), ..Canvas::default() }
}

impl Rich {
    pub fn span(mut self, span: Span) -> Self {
        self.spans.push(span);
        self
    }

    pub fn text(&self) -> String {
        self.spans.iter().map(|span| span.text.as_str()).collect()
    }
}

impl Span {
    pub fn color(self, color: impl Into<Paint>) -> Self {
        Self { color: Some(color.into()), ..self }
    }

    pub fn fill(self, fill: impl Into<Paint>) -> Self {
        Self { background: Some(fill.into()), ..self }
    }

    pub fn bold(self) -> Self {
        Self { weight: Some(700), ..self }
    }

    pub fn italic(self) -> Self {
        Self { italic: true, ..self }
    }

    pub fn mono(self) -> Self {
        Self { font: Some(Font::Mono), ..self }
    }

    pub fn underline(self) -> Self {
        Self { underline: true, ..self }
    }

    pub fn strike(self) -> Self {
        Self { strike: true, ..self }
    }

    pub fn press(self, press: impl Into<String>) -> Self {
        Self { press: Some(press.into()), ..self }
    }

    pub fn is_plain(&self) -> bool {
        *self == Span { text: self.text.clone(), ..Span::default() }
    }
}

impl Image {
    pub fn fit(self, fit: Fit) -> Self {
        Self { fit, ..self }
    }
}

impl Canvas {
    pub fn press(self, press: impl Into<String>) -> Self {
        Self { press: Some(press.into()), ..self }
    }

    pub fn aspect(&self) -> Option<f32> {
        self.style.aspect.or(self.view.filter(|view| view.height > 0.).map(|view| view.width / view.height))
    }
}

impl From<Rich> for Node {
    fn from(rich: Rich) -> Node {
        Node::Rich(rich)
    }
}

impl From<Image> for Node {
    fn from(image: Image) -> Node {
        Node::Image(image)
    }
}

impl From<Canvas> for Node {
    fn from(canvas: Canvas) -> Node {
        Node::Canvas(canvas)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Color;

    #[test]
    fn what_a_model_writes_by_hand_reads() {
        let written = r#"{"Canvas": {"style": {"width": {"Rem": 10}}, "view": {"x": 0, "y": 0, "width": 2, "height": 1},
            "shapes": [{"Circle": {"x": 1, "y": 0.5, "r": 0.5, "fill": {"Theme": "Accent"}}},
                       {"Path": {"segments": [{"Move": {"x": 0, "y": 0}}, {"Line": {"x": 2, "y": 1}}], "stroke": {"paint": {"Rgba": 255}, "width": 0.1}}}]}}"#;
        let Node::Canvas(canvas) = serde_json::from_str(written).unwrap() else { panic!("a canvas") };
        assert_eq!((canvas.shapes.len(), canvas.aspect()), (2, Some(2.)));
        let said: Node = serde_json::from_str(r#"{"Rich": {"spans": [{"text": "a "}, {"text": "b", "weight": 700, "press": "b"}]}}"#).unwrap();
        assert_eq!(said, rich([span("a "), span("b").bold().press("b")]).into());
        let shown = image(Source::Path("a.png".into())).fit(Fit::Cover).color(Color::Accent);
        assert_eq!(serde_json::from_value::<Node>(serde_json::to_value(Node::from(shown.clone())).unwrap()).unwrap(), shown.into());
    }
}
