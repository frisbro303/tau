use gpui::{
    App, AvailableSpace, Bounds, Element, ElementId, ElementInputHandler, Entity, GlobalElementId, LayoutId, PaintQuad, Pixels, Point, SharedString, Style,
    TextAlign, TextRun, UnderlineStyle, Window, WrappedLine, fill, point, px, relative, size,
};

use super::TextField;
use crate::theme::theme;

pub(super) struct TextFieldElement {
    pub(super) field: Entity<TextField>,
}

/// The text's lines (one per paragraph, each wrapped), each with where it starts in the text
/// and how far down it's drawn.
#[derive(Clone)]
pub(super) struct Lines {
    pub(super) lines: Vec<(usize, std::rc::Rc<WrappedLine>, Pixels)>,
    pub(super) line_height: Pixels,
}

impl Lines {
    pub(super) fn new(shaped: impl IntoIterator<Item = WrappedLine>, line_height: Pixels) -> Self {
        let (mut start, mut y, mut lines) = (0, px(0.), vec![]);
        for line in shaped {
            let (len, rows) = (line.len(), line.wrap_boundaries().len() + 1);
            lines.push((start, std::rc::Rc::new(line), y));
            start += len + 1;
            y += line_height * rows as f32;
        }
        Self { lines, line_height }
    }

    pub(super) fn rows(&self) -> usize {
        self.lines.iter().map(|(_, line, _)| line.wrap_boundaries().len() + 1).sum::<usize>().max(1)
    }

    pub(super) fn height(&self) -> Pixels {
        self.line_height * self.rows() as f32
    }

    pub(super) fn ascent_descent(&self) -> Pixels {
        self.lines.first().map_or(px(0.), |(_, line, _)| line.unwrapped_layout.ascent + line.unwrapped_layout.descent)
    }

    /// The line `at` is in.
    pub(super) fn holding(&self, at: usize) -> Option<&(usize, std::rc::Rc<WrappedLine>, Pixels)> {
        self.lines.iter().rev().find(|(start, _, _)| *start <= at)
    }

    /// The line drawn at height `y`, the first or last past them.
    pub(super) fn at_height(&self, y: Pixels) -> Option<&(usize, std::rc::Rc<WrappedLine>, Pixels)> {
        self.lines.iter().rev().find(|(_, _, top)| *top <= y).or(self.lines.first())
    }

    pub(super) fn position(&self, at: usize) -> Option<Point<Pixels>> {
        let (start, line, y) = self.holding(at)?;
        Some(line.position_for_index(at - start, self.line_height)? + point(px(0.), *y))
    }

    pub(super) fn closest(&self, local: Point<Pixels>) -> usize {
        let local = point(local.x.max(px(0.)), local.y.clamp(px(0.), self.height() - px(1.)));
        let Some((start, line, y)) = self.at_height(local.y) else { return 0 };
        let rows = line.wrap_boundaries().len() + 1;
        let inside = point(local.x, (local.y - *y).min(self.line_height * rows as f32 - px(1.)));
        start + line.closest_index_for_position(inside, self.line_height).unwrap_or_else(|at| at)
    }

    pub(super) fn index(&self, local: Point<Pixels>) -> Option<usize> {
        let (start, line, y) = self.at_height(local.y)?;
        Some(start + line.index_for_position(local - point(px(0.), *y), self.line_height).ok()?)
    }
}

pub(super) struct Prepainted {
    lines: Lines,
    /// Where the first line is drawn: up from the top, to keep the cursor in a short field.
    origin: Point<Pixels>,
    cursor: Option<PaintQuad>,
    selection: Vec<PaintQuad>,
}

/// What the field shows, in what runs: its text or the placeholder, with what's being
/// composed underlined.
pub(super) fn shown(field: &TextField, window: &Window, cx: &App) -> (SharedString, Vec<TextRun>, Pixels) {
    let style = window.text_style();
    let (shown, color) = if field.text.is_empty() { (field.placeholder.clone(), theme(cx).muted_foreground) } else { (field.text.clone().into(), style.color) };
    let run = TextRun { len: shown.len(), font: style.font(), color, background_color: None, underline: None, strikethrough: None };
    let heard = field.dictation.heard();
    let (marked, marked_color) = match (field.marked.clone(), heard) {
        (Some(marked), _) => (Some(marked), color),
        (None, Some(heard)) if heard.end <= field.text.len() => (Some(heard), theme(cx).muted_foreground),
        _ => (None, color),
    };
    let runs = match marked.as_ref().filter(|_| !field.text.is_empty()) {
        Some(marked) => [
            TextRun { len: marked.start, ..run.clone() },
            TextRun {
                len: marked.len(),
                color: marked_color,
                underline: Some(UnderlineStyle { color: Some(marked_color), thickness: px(1.), wavy: false }),
                ..run.clone()
            },
            TextRun { len: shown.len() - marked.end, ..run },
        ]
        .into_iter()
        .filter(|r| r.len > 0)
        .collect(),
        None => vec![run],
    };
    (shown, runs, style.font_size.to_pixels(window.rem_size()))
}

pub(super) fn shape(shown: SharedString, runs: &[TextRun], font_size: Pixels, width: Pixels, line_height: Pixels, window: &Window) -> Lines {
    Lines::new(window.text_system().shape_text(shown, font_size, runs, Some(width), None).ok().into_iter().flatten(), line_height)
}

impl Element for TextFieldElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepainted;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let (shown, runs, font_size) = shown(self.field.read(cx), window, cx);
        let line_height = window.line_height();
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let layout = window.request_measured_layout(style, move |known, available, window, _| {
            let width = known.width.or(match available.width {
                AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            let rows = width.map_or(1, |width| shape(shown.clone(), &runs, font_size, width, line_height, window).rows());
            let height = line_height * rows as f32;
            // Where its height is fixed, it scrolls instead.
            let room = match available.height {
                AvailableSpace::Definite(room) => room.max(line_height),
                _ => height,
            };
            size(width.unwrap_or_default(), height.min(room))
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Prepainted {
        let field = self.field.read(cx);
        let theme = theme(cx);
        let line_height = window.line_height();
        let (shown, runs, font_size) = shown(field, window, cx);
        let lines = shape(shown, &runs, font_size, bounds.size.width, line_height, window);
        let at = |index: usize| lines.position(index).unwrap_or_default();
        let cursor = if field.text.is_empty() { point(px(0.), px(0.)) } else { at(field.cursor()) };
        let scroll = (cursor.y + line_height - bounds.size.height).max(px(0.));
        let origin = bounds.origin - point(px(0.), scroll);
        let (cursor, selection) = if field.selected.is_empty() {
            let glyphs = lines.ascent_descent();
            let height = if glyphs > px(0.) { glyphs } else { font_size * 1.2 }.min(line_height);
            let caret = point(cursor.x, cursor.y + (line_height - height) / 2.);
            (Some(fill(Bounds::new(origin + caret, size(px(2.), height)), theme.cursor_insert)), vec![])
        } else {
            let (from, to) = (at(field.selected.start), at(field.selected.end));
            let rows = ((to.y - from.y) / line_height).round() as usize;
            let quads = (0..=rows).map(|row| {
                let y = from.y + line_height * row as f32;
                let left = if row == 0 { from.x } else { px(0.) };
                let right = if row == rows { to.x } else { bounds.size.width };
                fill(Bounds::from_corners(origin + point(left, y), origin + point(right, y + line_height)), theme.selection)
            });
            (None, quads.collect())
        };
        Prepainted { lines, origin, cursor, selection }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepainted: &mut Prepainted,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.field.read(cx).focus.clone();
        let line_height = prepainted.lines.line_height;
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.field.clone()), cx);
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            for quad in prepainted.selection.drain(..) {
                window.paint_quad(quad);
            }
            for (_, line, y) in &prepainted.lines.lines {
                line.paint(prepainted.origin + point(px(0.), *y), line_height, TextAlign::Left, None, window, cx).ok();
            }
            if focus.is_focused(window)
                && let Some(cursor) = prepainted.cursor.take()
            {
                window.paint_quad(cursor);
            }
        });
        let layout = (prepainted.lines.clone(), prepainted.origin);
        self.field.update(cx, |field, _| (field.last_layout, field.drawn) = (Some(layout), Some(bounds)));
    }
}
