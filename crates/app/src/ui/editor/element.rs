use std::rc::Rc;

use gpui::{
    App, Bounds, Element, ElementId, ElementInputHandler, Entity, GlobalElementId, LayoutId, PaintQuad, Pixels, Point, SharedString, TextRun, Window, fill,
    point, px, relative, size,
};
use tau_protocol::{Color, Look, Mark, MarkStyle};

use super::layout::{Base, Laid, Plan, Shaped, column, plan, shape};
use super::{Editor, MARGIN_LINES, pad};
use crate::theme::theme;

pub(super) struct EditorElement {
    pub(super) editor: Entity<Editor>,
}

pub(super) struct Prepainted {
    lines: Vec<Shaped>,
    origin: Point<Pixels>,
    cursor: Option<PaintQuad>,
    selection: Vec<PaintQuad>,
    numbers: Vec<(Point<Pixels>, gpui::ShapedLine, Pixels)>,
    current: Option<PaintQuad>,
}

fn selection(editor: &Editor, laid: &Laid, width: Pixels, theme: &crate::theme::Theme) -> Vec<PaintQuad> {
    let (from, to) = (editor.selected.start, editor.selected.end);
    let origin = laid.origin;
    let mut quads = vec![];
    for line in laid.lines.iter().filter(|line| line.start <= to && from <= line.end) {
        let place = |at: usize| line.place(line.shown_at(at.clamp(line.start, line.end))).unwrap_or_default();
        let (a, b) = (place(from), place(to));
        let rows = ((b.y - a.y) / line.line_height).round() as usize;
        for row in 0..=rows {
            let y = line.top + a.y + line.line_height * row as f32;
            let left = if row == 0 { a.x } else { line.hang };
            let right = if row == rows && to <= line.end { b.x } else { width };
            let corners = (origin + point(left, y), origin + point(right.max(left + px(4.)), y + line.line_height));
            quads.push(fill(Bounds::from_corners(corners.0, corners.1), theme.selection));
        }
    }
    quads
}

fn reveal(editor: &Editor, laid: &Laid, window: &mut Window) {
    let Some((at, height)) = laid.position(editor.cursor()) else { return };
    let scroll = &editor.scroll;
    let view = scroll.bounds();
    let cursor = at.y + pad().y;
    let top = -scroll.offset().y;
    let margin = editor.line_height() * MARGIN_LINES;
    let to = if cursor < top + margin {
        Some(cursor - margin)
    } else if cursor + height > top + view.size.height - margin {
        Some(cursor + height + margin - view.size.height)
    } else {
        None
    };
    if let Some(to) = to.filter(|_| view.size.height > px(0.)) {
        let mut offset = scroll.offset();
        offset.y = -to.max(px(0.)).min(scroll.max_offset().y.max(px(0.)));
        scroll.set_offset(offset);
        window.request_animation_frame();
    }
}

type Numbers = (Vec<(Point<Pixels>, gpui::ShapedLine, Pixels)>, Option<PaintQuad>);

fn numbers(editor: &Editor, laid: &Laid, bounds: Bounds<Pixels>, inset: Pixels, theme: &crate::theme::Theme, window: &mut Window) -> Numbers {
    let (origin, at) = (laid.origin, editor.cursor());
    let (mut numbers, mut current) = (vec![], None);
    let font = window.text_style().font();
    let mut number = 1 + editor.text[..laid.lines.first().map_or(0, |line| line.start)].matches('\n').count();
    let mut last = laid.lines.first().map_or(0, |line| line.start);
    for line in &laid.lines {
        number += editor.text[last..line.start].matches('\n').count();
        last = line.start;
        let here = line.start <= at && at <= line.end;
        if here {
            let top = origin.y + line.top;
            current = Some(fill(Bounds::from_corners(point(bounds.left(), top), point(bounds.right(), top + line.height())), theme.active_line));
        }
        let label: SharedString = number.to_string().into();
        let color = if here { theme.accent } else { theme.dim };
        let run = TextRun { len: label.len(), font: font.clone(), color, background_color: None, underline: None, strikethrough: None };
        let shaped = window.text_system().shape_line(label, editor.size(), &[run], None);
        let x = origin.x - inset + (inset - editor.size()) - shaped.width;
        numbers.push((point(x, origin.y + line.top), shaped, line.line_height));
    }
    (numbers, current)
}

fn gutter(editor: &Editor, window: &Window) -> Pixels {
    if !editor.look.code {
        return px(0.);
    }
    let digits = (editor.text.matches('\n').count() + 1).to_string().len().max(2);
    let font = window.text_style().font();
    let advance =
        window.text_system().advance(window.text_system().resolve_font(&font), editor.size(), '0').map_or(editor.size() * 0.6, |advance| advance.width);
    advance * (digits + 2) as f32
}

impl Element for EditorElement {
    type RequestLayoutState = Rc<Vec<Plan>>;
    type PrepaintState = Prepainted;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Rc<Vec<Plan>>) {
        let syntax = self.editor.update(cx, |editor, _| editor.highlighter.marks(&editor.text, editor.look.language.as_deref()));
        let editor = self.editor.read(cx);
        let theme = theme(cx);
        let style = window.text_style();
        let scale = editor.scale();
        let inset = gutter(editor, window);
        let font = style.font();
        let space = window.text_system().advance(window.text_system().resolve_font(&font), editor.size(), '\u{a0}').map_or(px(0.), |advance| advance.width);
        let base = Base {
            font,
            mono: theme.mono_font.clone(),
            color: style.color,
            size: editor.size(),
            line_height: editor.line_height(),
            scale,
            space,
            dpi: window.scale_factor(),
        };
        let problems = editor.problems.iter().map(|problem| Mark {
            from: problem.range.start,
            to: problem.range.end,
            look: Look::Style(MarkStyle { underline: Some(if problem.error { Color::Danger } else { Color::Warning }), wavy: true, ..MarkStyle::default() }),
        });
        let marks: Vec<Mark> = syntax.iter().chain(&editor.marks).cloned().chain(problems).chain(editor.ghost_mark()).collect();
        let heard = editor.dictation.heard().filter(|heard| heard.end <= editor.text.len());
        let plans = Rc::new(plan(&editor.text, &marks, editor.marked.as_ref().or(heard.as_ref()), &base, theme));
        let (measured, look) = (plans.clone(), editor.look.width);
        let line_height = base.line_height;
        let mut layout_style = gpui::Style::default();
        layout_style.size.width = relative(1.).into();
        let layout = window.request_measured_layout(layout_style, move |known, available, window, _| {
            let width = known.width.or(match available.width {
                gpui::AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            let Some(width) = width else { return size(px(0.), line_height) };
            let column = column(look, scale, width).0 - inset;
            let height = shape(&measured, column, window).last().map_or(line_height, |line| line.top + line.height());
            size(width, height + pad().y * 2. + line_height * MARGIN_LINES)
        });
        (layout, plans)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        plans: &mut Rc<Vec<Plan>>,
        window: &mut Window,
        cx: &mut App,
    ) -> Prepainted {
        let editor = self.editor.read(cx);
        let theme = theme(cx);
        let inset = gutter(editor, window);
        let (width, left) = column(editor.look.width, editor.scale(), bounds.size.width);
        let (width, left) = (width - inset, left + inset);
        let room = bounds.size.width - pad().x * 2.;
        if editor.look.page.is_some() && editor.room != room {
            window.request_animation_frame();
        }
        let lines = shape(plans, width, window);
        let origin = bounds.origin + point(left, pad().y);
        let laid = Laid { lines, origin };
        let (cursor, selection) = if editor.selected.is_empty() {
            let cursor = laid.caret(editor.cursor()).map(|(at, height)| fill(Bounds::new(origin + at, size(px(2.), height)), theme.cursor_insert));
            (cursor, vec![])
        } else {
            (None, selection(editor, &laid, width, theme))
        };
        if editor.reveal {
            reveal(editor, &laid, window);
        }
        let (numbers, current) = if editor.look.code { numbers(editor, &laid, bounds, inset, theme, window) } else { (vec![], None) };
        Prepainted { lines: laid.lines, origin, cursor, selection, numbers, current }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Rc<Vec<Plan>>,
        prepainted: &mut Prepainted,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.editor.read(cx).focus.clone();
        let column_width = {
            let editor = self.editor.read(cx);
            column(editor.look.width, editor.scale(), bounds.size.width).0
        };
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.editor.clone()), cx);
        let shown = window.content_mask().bounds;
        let visible = |line: &Shaped| {
            let y = prepainted.origin.y + line.top;
            !(y + line.height() < shown.top() || y > shown.bottom())
        };
        if let Some(current) = prepainted.current.take() {
            window.paint_quad(current);
        }
        for (at, number, height) in prepainted.numbers.drain(..) {
            if !(at.y + height < shown.top() || at.y > shown.bottom()) {
                number.paint(at, height, gpui::TextAlign::Left, None, window, cx).ok();
            }
        }
        for line in prepainted.lines.iter().filter(|line| visible(line)) {
            let at = point(prepainted.origin.x, prepainted.origin.y + line.top);
            line.paint(at, true, window, cx);
        }
        for quad in prepainted.selection.drain(..) {
            window.paint_quad(quad);
        }
        for line in prepainted.lines.iter().filter(|line| visible(line)) {
            let at = point(prepainted.origin.x, prepainted.origin.y + line.top);
            line.paint(at, false, window, cx);
            for picture in &line.pictures {
                let Some(place) = line.place(picture.at) else { continue };
                let (width, height) = (px(picture.page.width), px(picture.page.height));
                let down = match picture.page.baseline {
                    Some(baseline) => line.baseline() - px(baseline),
                    None => (line.line_height - height) / 2.,
                };
                let mut corner = at + place + point((picture.room - width) / 2., down);
                if picture.centred {
                    corner.x = at.x + ((column_width - width) / 2.).max(px(0.));
                }
                for (image, tall) in picture.page.images.iter() {
                    let bounds = Bounds::new(corner, size(width, px(*tall)));
                    if let Some(image) = crate::typeset::image(image) {
                        window.paint_image(bounds, bounds, Default::default(), image, 0, false).ok();
                    }
                    corner.y += px(*tall);
                }
            }
        }
        if focus.is_focused(window)
            && let Some(cursor) = prepainted.cursor.take()
        {
            window.paint_quad(cursor);
        }
        let laid = Laid { lines: std::mem::take(&mut prepainted.lines), origin: prepainted.origin };
        let room = bounds.size.width - pad().x * 2.;
        self.editor.update(cx, |editor, _| (editor.laid, editor.reveal, editor.room) = (Some(laid), false, room));
    }
}
