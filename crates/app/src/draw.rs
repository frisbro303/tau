use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use base64::Engine;
use gpui::{
    AnyElement, App, BorderStyle, Bounds, FontStyle, FontWeight, HighlightStyle, Hsla, ImageFormat, InteractiveText, ObjectFit, PathBuilder, Pixels, Point,
    SharedString, StrikethroughStyle, StyledText, TextAlign, TextRun, UnderlineStyle, Window, canvas, img, point, prelude::*, px, quad, size,
    transparent_black,
};
use tau_protocol::{Anchor, Canvas, Fit, Font, Format, Image, Paint, Rich, Segment, Shape, Source, Span, Stroke};

use crate::pick::Press;
use crate::style::paint;
use crate::theme::Theme;

pub fn rich(rich: &Rich, id: u64, theme: &Theme, press: Press) -> AnyElement {
    let text: SharedString = rich.text().into();
    let mut at = 0;
    let mut highlights = Vec::new();
    let mut fonts = Vec::new();
    let mut pressed: Vec<(Range<usize>, String)> = Vec::new();
    for span in &rich.spans {
        let range = at..at + span.text.len();
        at = range.end;
        if range.is_empty() {
            continue;
        }
        if !span.is_plain() {
            highlights.push((range.clone(), highlight(span, theme)));
        }
        if let Some(font) = &span.font {
            fonts.push((range.clone(), family(font, theme)));
        }
        if let Some(what) = &span.press {
            pressed.push((range, what.clone()));
        }
    }
    let styled = StyledText::new(text).with_highlights(highlights).with_font_family_overrides(fonts);
    let shown = if pressed.is_empty() {
        styled.into_any_element()
    } else {
        let ranges = pressed.iter().map(|(range, _)| range.clone()).collect();
        InteractiveText::new(("rich", id), styled)
            .on_click(ranges, move |i, window, cx| {
                cx.stop_propagation();
                press(pressed[i].1.clone(), window, cx)
            })
            .into_any_element()
    };
    shown
}

fn highlight(span: &Span, theme: &Theme) -> HighlightStyle {
    let color = span.color.map(|color| paint(color, theme));
    HighlightStyle {
        color,
        font_weight: span.weight.map(|weight| FontWeight(f32::from(weight))),
        font_style: span.italic.then_some(FontStyle::Italic),
        background_color: span.background.map(|fill| paint(fill, theme)),
        underline: span.underline.then(|| UnderlineStyle { thickness: px(1.), color, wavy: false }),
        strikethrough: span.strike.then(|| StrikethroughStyle { thickness: px(1.), color }),
        fade_out: None,
    }
}

pub fn family(font: &Font, theme: &Theme) -> SharedString {
    match font {
        Font::Ui => theme.ui_font.clone(),
        Font::Mono => theme.mono_font.clone(),
        Font::Named(name) => name.clone().into(),
    }
}

thread_local! {
    static DECODED: RefCell<HashMap<String, Arc<gpui::Image>>> = RefCell::new(HashMap::new());
}

pub fn image(image: &Image) -> gpui::Img {
    let fit = match image.fit {
        Fit::Contain => ObjectFit::Contain,
        Fit::Cover => ObjectFit::Cover,
        Fit::Fill => ObjectFit::Fill,
        Fit::ScaleDown => ObjectFit::ScaleDown,
        Fit::None => ObjectFit::None,
    };
    let shown = match &image.source {
        Source::Path(path) => img(std::path::PathBuf::from(expand(path))),
        Source::Bytes { format, base64 } => img(decoded(*format, base64)),
    };
    shown.object_fit(fit)
}

fn expand(path: &str) -> String {
    match path.strip_prefix("~/") {
        Some(rest) => std::env::var("HOME").map_or_else(|_| path.to_string(), |home| format!("{home}/{rest}")),
        None => path.to_string(),
    }
}

fn decoded(format: Format, base64: &str) -> Arc<gpui::Image> {
    DECODED.with_borrow_mut(|decoded| {
        if let Some(image) = decoded.get(base64) {
            return image.clone();
        }
        if decoded.len() >= 64 {
            decoded.clear();
        }
        let bytes = base64::engine::general_purpose::STANDARD.decode(base64.trim()).unwrap_or_default();
        let format = match format {
            Format::Png => ImageFormat::Png,
            Format::Jpeg => ImageFormat::Jpeg,
            Format::Webp => ImageFormat::Webp,
            Format::Gif => ImageFormat::Gif,
            Format::Svg => ImageFormat::Svg,
            Format::Bmp => ImageFormat::Bmp,
        };
        let image = Arc::new(gpui::Image::from_bytes(format, bytes));
        decoded.insert(base64.to_string(), image.clone());
        image
    })
}

struct Painting {
    shapes: Vec<Shape>,
    view: Option<tau_protocol::ViewBox>,
    theme: Theme,
    zoom: f32,
}

pub fn canvas_of(drawn: &Canvas, theme: &Theme) -> AnyElement {
    let painting = Painting { shapes: drawn.shapes.clone(), view: drawn.view, theme: theme.clone(), zoom: crate::zoom::get() };
    canvas(|_, _, _| (), move |bounds, (), window, cx| painting.paint(bounds, window, cx)).size_full().into_any_element()
}

impl Painting {
    fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let (scale, origin) = self.fitted(bounds);
        let at = |x: f32, y: f32| point(px(origin.0 + x * scale), px(origin.1 + y * scale));
        let color = |paint: Paint| self::paint(paint, &self.theme);
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            for shape in &self.shapes {
                match shape {
                    Shape::Rect { x, y, width, height, radius, fill, stroke } => {
                        let bounds = Bounds::new(at(*x, *y), size(px(width * scale), px(height * scale)));
                        window.paint_quad(boxed(bounds, radius * scale, fill.map(color), *stroke, scale, &self.theme));
                    }
                    Shape::Circle { x, y, r, fill, stroke } => {
                        let bounds = Bounds::new(at(x - r, y - r), size(px(2. * r * scale), px(2. * r * scale)));
                        window.paint_quad(boxed(bounds, r * scale, fill.map(color), *stroke, scale, &self.theme));
                    }
                    Shape::Path { segments, closed, fill, stroke } => {
                        if let Some(fill) = fill {
                            if let Some(path) = traced(PathBuilder::fill(), segments, *closed, &at) {
                                window.paint_path(path, color(*fill));
                            }
                        }
                        if let Some(stroke) = stroke {
                            let width = px(stroke.width * scale);
                            let builder = PathBuilder::stroke(width);
                            let builder = if stroke.dashed { builder.dash_array(&[width * 3., width * 2.]) } else { builder };
                            if let Some(path) = traced(builder, segments, *closed, &at) {
                                window.paint_path(path, color(stroke.paint));
                            }
                        }
                    }
                    Shape::Text { x, y, text, size, color: paint, anchor, font, weight } => {
                        let mut face = gpui::font(font.as_ref().map_or_else(|| self.theme.ui_font.clone(), |font| family(font, &self.theme)));
                        face.weight = weight.map_or(FontWeight::NORMAL, |weight| FontWeight(f32::from(weight)));
                        let run = TextRun { len: text.len(), font: face, color: color(*paint), background_color: None, underline: None, strikethrough: None };
                        let shaped = window.text_system().shape_line(text.clone().into(), px(size * scale), &[run], None);
                        let shift = match anchor {
                            Anchor::Start => px(0.),
                            Anchor::Middle => shaped.width / 2.,
                            Anchor::End => shaped.width,
                        };
                        let base = at(*x, *y);
                        let origin = point(base.x - shift, base.y - shaped.ascent);
                        shaped.paint(origin, shaped.ascent + shaped.descent, TextAlign::Left, None, window, cx).ok();
                    }
                }
            }
        });
    }

    fn fitted(&self, bounds: Bounds<Pixels>) -> (f32, (f32, f32)) {
        let (left, top) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        match self.view.filter(|view| view.width > 0. && view.height > 0.) {
            Some(view) => {
                let scale = (width / view.width).min(height / view.height);
                (scale, (left + (width - view.width * scale) / 2. - view.x * scale, top + (height - view.height * scale) / 2. - view.y * scale))
            }
            None => (self.zoom, (left, top)),
        }
    }
}

fn boxed(bounds: Bounds<Pixels>, radius: f32, fill: Option<Hsla>, stroke: Option<Stroke>, scale: f32, theme: &Theme) -> gpui::PaintQuad {
    let (width, color, style) = match stroke {
        Some(stroke) => (px(stroke.width * scale), paint(stroke.paint, theme), if stroke.dashed { BorderStyle::Dashed } else { BorderStyle::Solid }),
        None => (px(0.), transparent_black(), BorderStyle::Solid),
    };
    quad(bounds, px(radius), fill.unwrap_or(transparent_black()), width, color, style)
}

fn traced(mut builder: PathBuilder, segments: &[Segment], closed: bool, at: &impl Fn(f32, f32) -> Point<Pixels>) -> Option<gpui::Path> {
    for segment in segments {
        match *segment {
            Segment::Move { x, y } => builder.move_to(at(x, y)),
            Segment::Line { x, y } => builder.line_to(at(x, y)),
            Segment::Quad { cx, cy, x, y } => builder.curve_to(at(x, y), at(cx, cy)),
            Segment::Cubic { c1x, c1y, c2x, c2y, x, y } => builder.cubic_bezier_to(at(x, y), at(c1x, c1y), at(c2x, c2y)),
        }
    }
    if closed {
        builder.close();
    }
    builder.build().ok()
}
