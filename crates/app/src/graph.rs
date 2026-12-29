use std::collections::{BTreeSet, HashMap};

use gpui::{
    AnyElement, BorderStyle, Bounds, Context, CursorStyle, DispatchPhase, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels,
    Point, ScrollEvent, SharedString, TextRun, Window, canvas, font, point, prelude::*, quad, size,
};
use tau_protocol::{Dot, Graph, Line};

use crate::nodes::{Host, color};
use crate::theme::Theme;
use crate::zoom::px;

#[derive(Clone, Copy)]
struct Fit {
    center: (f32, f32),
    mid: (f32, f32),
    scale: f32,
}

impl Fit {
    fn at(&self, view: &View, x: f32, y: f32) -> (f32, f32) {
        let s = self.scale * view.zoom;
        (self.center.0 + (x - self.mid.0) * s + view.pan.0, self.center.1 + (y - self.mid.1) * s + view.pan.1)
    }
}

struct View {
    zoom: f32,
    pan: (f32, f32),
    hover: Option<usize>,
    told: Option<(Option<usize>, i32, u32, Option<usize>)>,
    goal: Option<(f32, (f32, f32))>,
    tick: Option<std::time::Instant>,
    down: Option<(f32, f32)>,
    last: (f32, f32),
    dragged: bool,
}

impl Default for View {
    fn default() -> Self {
        Self { zoom: 1., pan: (0., 0.), hover: None, told: None, goal: None, tick: None, down: None, last: (0., 0.), dragged: false }
    }
}

#[derive(Default)]
struct Views(HashMap<(u64, String), View>);

impl gpui::Global for Views {}

fn with<R>(key: &(u64, String), cx: &mut gpui::App, f: impl FnOnce(&mut View) -> R) -> R {
    f(cx.default_global::<Views>().0.entry(key.clone()).or_default())
}

fn xy(p: Point<Pixels>) -> (f32, f32) {
    (f32::from(p.x), f32::from(p.y))
}

fn extent(graph: &Graph) -> ((f32, f32), (f32, f32)) {
    let things = graph.dots.iter().map(|d| (d.x, d.y, d.r)).chain(graph.areas.iter().map(|a| (a.x, a.y, a.r)));
    let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
    for (x, y, r) in things {
        lo = (lo.0.min(x - r), lo.1.min(y - r));
        hi = (hi.0.max(x + r), hi.1.max(y + r));
    }
    if lo.0 > hi.0 { ((0., 0.), (1., 1.)) } else { (lo, hi) }
}

fn fit(graph: &Graph, bounds: Bounds<Pixels>) -> Fit {
    let ((x0, y0), (x1, y1)) = extent(graph);
    let (w, h) = (f32::from(bounds.size.width).max(1.), f32::from(bounds.size.height).max(1.));
    let scale = 0.94 * (w / (x1 - x0).max(1e-3)).min(h / (y1 - y0).max(1e-3));
    let center = (f32::from(bounds.origin.x) + w / 2., f32::from(bounds.origin.y) + h / 2.);
    Fit { center, mid: ((x0 + x1) / 2., (y0 + y1) / 2.), scale }
}

fn under(graph: &Graph, fit: &Fit, view: &View, at: (f32, f32)) -> Option<usize> {
    let s = fit.scale * view.zoom;
    graph
        .dots
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let (x, y) = fit.at(view, d.x, d.y);
            (i, ((x - at.0).powi(2) + (y - at.1).powi(2)).sqrt() - (d.r * s).max(3.))
        })
        .filter(|(_, away)| *away < 5.)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

fn faint(c: Hsla, by: f32) -> Hsla {
    Hsla { a: c.a * by, ..c }
}

fn circle(x: f32, y: f32, r: f32, fill: Hsla, border: f32, edge: Hsla) -> gpui::PaintQuad {
    let bounds = Bounds::new(point(gpui::px(x - r), gpui::px(y - r)), size(gpui::px(2. * r), gpui::px(2. * r)));
    quad(bounds, gpui::px(r), fill, gpui::px(border), edge, BorderStyle::Solid)
}

fn segment(window: &mut Window, from: (f32, f32), to: (f32, f32), width: f32, c: Hsla) {
    let mut path = PathBuilder::stroke(gpui::px(width));
    path.move_to(point(gpui::px(from.0), gpui::px(from.1)));
    path.line_to(point(gpui::px(to.0), gpui::px(to.1)));
    if let Ok(path) = path.build() {
        window.paint_path(path, c);
    }
}

struct Label {
    text: SharedString,
    at: (f32, f32),
    size: f32,
    color: Hsla,
    behind: Option<Hsla>,
}

struct Placed {
    shaped: gpui::ShapedLine,
    origin: (f32, f32),
    width: f32,
    line: f32,
    behind: Option<Hsla>,
}

impl Placed {
    fn overlaps(&self, other: &Placed) -> bool {
        let gap = 4.;
        let (a0, a1) = ((self.origin.0 - gap, self.origin.1), (self.origin.0 + self.width + gap, self.origin.1 + self.line));
        let (b0, b1) = ((other.origin.0 - gap, other.origin.1), (other.origin.0 + other.width + gap, other.origin.1 + other.line));
        a0.0 < b1.0 && b0.0 < a1.0 && a0.1 < b1.1 && b0.1 < a1.1
    }
}

fn shape(label: Label, ui: &SharedString, window: &mut Window) -> Placed {
    let run = TextRun { len: label.text.len(), font: font(ui.clone()), color: label.color, background_color: None, underline: None, strikethrough: None };
    let shaped = window.text_system().shape_line(label.text, gpui::px(label.size), &[run], None);
    let width = f32::from(shaped.width);
    let line = label.size * 1.3;
    let origin = (label.at.0 - width / 2., label.at.1 - line / 2.);
    Placed { shaped, origin, width, line, behind: label.behind }
}

fn place(label: Label, ui: &SharedString, placed: &mut Vec<Placed>, window: &mut Window) {
    let new = shape(label, ui, window);
    if !placed.iter().any(|had| had.overlaps(&new)) {
        placed.push(new);
    }
}

fn paint_labels(placed: Vec<Placed>, window: &mut Window, cx: &mut gpui::App) {
    for label in placed {
        if let Some(behind) = label.behind {
            let bounds = Bounds::new(point(gpui::px(label.origin.0 - 4.), gpui::px(label.origin.1)), size(gpui::px(label.width + 8.), gpui::px(label.line)));
            window.paint_quad(quad(bounds, gpui::px(4.), behind, gpui::px(0.), behind, BorderStyle::Solid));
        }
        label.shaped.paint(point(gpui::px(label.origin.0), gpui::px(label.origin.1)), gpui::px(label.line), gpui::TextAlign::Left, None, window, cx).ok();
    }
}

fn parents(graph: &Graph) -> Vec<Option<usize>> {
    let areas = &graph.areas;
    (0..areas.len())
        .map(|i| {
            let a = &areas[i];
            (0..areas.len())
                .filter(|&j| j != i && (areas[j].r > a.r || (areas[j].r == a.r && j < i)))
                .filter(|&j| ((areas[j].x - a.x).powi(2) + (areas[j].y - a.y).powi(2)).sqrt() + a.r <= areas[j].r * 1.001 + 1e-3)
                .min_by(|&p, &q| areas[p].r.total_cmp(&areas[q].r))
        })
        .collect()
}

struct Colors {
    dots: Vec<Hsla>,
    lines: Vec<Hsla>,
    areas: Vec<Hsla>,
    text: Hsla,
    muted: Hsla,
    behind: Hsla,
    accent: Hsla,
    ui: SharedString,
}

pub fn draw<V: Host>(graph: &Graph, at: u64, theme: &Theme, cx: &mut Context<V>) -> AnyElement {
    let key = (at, graph.id.clone());
    let presses: Vec<Option<String>> = graph.dots.iter().map(|d| d.press.clone()).collect();
    let clicked = {
        let key = key.clone();
        cx.listener(move |this: &mut V, _: &gpui::ClickEvent, window, cx| {
            let press = with(&key, cx, |v| if v.dragged { None } else { v.hover });
            if let Some(press) = press.and_then(|i| presses.get(i).cloned().flatten()) {
                this.press(at, press, window, cx);
            }
        })
    };
    let colors = Colors {
        dots: graph.dots.iter().map(|d| color(d.color, theme)).collect(),
        lines: graph.lines.iter().map(|l| color(l.color, theme)).collect(),
        areas: graph.areas.iter().map(|a| color(a.color, theme)).collect(),
        text: theme.foreground,
        muted: theme.muted_foreground,
        behind: faint(theme.background, 0.85),
        accent: theme.accent,
        ui: theme.ui_font.clone(),
    };
    let graph = graph.clone();
    let painted = canvas(
        |bounds, window, _| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal),
        move |bounds, hitbox, window, cx| paint(&graph, &key, &colors, bounds, hitbox, window, cx),
    )
    .size_full();
    let base = gpui::div().id(("graph", at)).w_full().overflow_hidden().on_click(clicked).child(painted);
    base.flex_1().min_h(px(200.)).into_any_element()
}

pub fn sized<V: Host>(graph: &Graph, at: u64, theme: &Theme, cx: &mut Context<V>) -> AnyElement {
    match graph.height {
        Some(height) => gpui::div().w_full().h(px(f32::from(height))).flex().flex_col().child(draw(graph, at, theme, cx)).into_any_element(),
        None => draw(graph, at, theme, cx),
    }
}

fn paint(graph: &Graph, key: &(u64, String), colors: &Colors, bounds: Bounds<Pixels>, hitbox: gpui::Hitbox, window: &mut Window, cx: &mut gpui::App) {
    let fit = fit(graph, bounds);
    let selected = graph.selected.filter(|&i| i < graph.dots.len());
    if with(key, cx, |v| {
        follow(graph, &fit, bounds, selected, v);
        glide(&fit, v)
    }) {
        window.request_animation_frame();
    }
    let (zoom, pan, hover) = with(key, cx, |v| (v.zoom, v.pan, v.hover.filter(|&i| i < graph.dots.len())));
    let view = View { zoom, pan, hover, ..View::default() };
    let scene = Scene::new(graph, colors, &fit, view, selected);
    window.set_cursor_style(
        match hover.and_then(|h| graph.dots[h].press.as_ref()) {
            Some(_) => CursorStyle::PointingHand,
            None => CursorStyle::Arrow,
        },
        &hitbox,
    );
    window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
        scene.shapes(window);
        let placed = scene.labels(window);
        paint_labels(placed, window, cx);
    });
    listen(graph, key, fit, hitbox, window);
}

/// A graph as it's painted this frame: where it's seen from, and what's picked out.
struct Scene<'a> {
    graph: &'a Graph,
    colors: &'a Colors,
    fit: &'a Fit,
    view: View,
    /// Pixels a unit of the graph's.
    scale: f32,
    zoom: f32,
    hover: Option<usize>,
    selected: Option<usize>,
    /// The dot hovered, or else the one selected.
    focus: Option<usize>,
    /// The area marked.
    marked: Option<usize>,
    /// The focus and the dots a line joins it to: the rest are faint.
    near: BTreeSet<usize>,
}

impl<'a> Scene<'a> {
    fn new(graph: &'a Graph, colors: &'a Colors, fit: &'a Fit, view: View, selected: Option<usize>) -> Self {
        let (hover, scale) = (view.hover, fit.scale * view.zoom);
        let focus = hover.or(selected);
        let near = match focus.filter(|_| !graph.lines.is_empty()) {
            Some(h) => graph
                .lines
                .iter()
                .filter_map(|l| match (l.from == h, l.to == h) {
                    (true, _) => Some(l.to),
                    (_, true) => Some(l.from),
                    _ => None,
                })
                .chain([h])
                .collect(),
            None => BTreeSet::new(),
        };
        let marked = graph.area.filter(|&i| i < graph.areas.len());
        Self { graph, colors, fit, view, scale, zoom: crate::zoom::get(), hover, selected, focus, marked, near }
    }

    fn lit(&self, i: usize) -> bool {
        self.near.is_empty() || self.near.contains(&i)
    }

    fn area_size(&self, level: u8) -> f32 {
        f32::from([tau_protocol::size::HEADING, tau_protocol::size::BODY, tau_protocol::size::SMALL][usize::from(level).min(2)]) * self.zoom
    }

    /// A line from `a` to `b`, in `c`, `width` wide: from their edges, with a head if it's an arrow.
    fn line(&self, window: &mut Window, a: &Dot, b: &Dot, line: &Line, c: Hsla, width: f32) {
        let (fit, view, s) = (self.fit, &self.view, self.scale);
        let (from, to) = (fit.at(view, a.x, a.y), fit.at(view, b.x, b.y));
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let length = (dx * dx + dy * dy).sqrt();
        if length < 1. {
            return;
        }
        let (ux, uy) = (dx / length, dy / length);
        let start = (from.0 + ux * a.r * s, from.1 + uy * a.r * s);
        let end = (to.0 - ux * (b.r * s).max(2.5), to.1 - uy * (b.r * s).max(2.5));
        segment(window, start, end, width, c);
        if line.arrow {
            let head = 6.;
            for side in [-1., 1.] {
                let back = (end.0 - ux * head - side * uy * head * 0.5, end.1 - uy * head + side * ux * head * 0.5);
                segment(window, end, back, width, c);
            }
        }
    }

    /// Areas, then lines, then dots over them.
    fn shapes(&self, window: &mut Window) {
        let (graph, colors, s) = (self.graph, self.colors, self.scale);
        for (i, (area, c)) in graph.areas.iter().zip(&colors.areas).enumerate() {
            let (x, y) = self.fit.at(&self.view, area.x, area.y);
            let dim = if self.near.is_empty() { 1. } else { 0.5 };
            match Some(i) == self.marked {
                true => window.paint_quad(circle(x, y, area.r * s, faint(colors.accent, 0.08), 2., colors.accent)),
                false => window.paint_quad(circle(x, y, area.r * s, faint(*c, 0.05 * dim), 1., faint(*c, 0.35 * dim))),
            }
        }
        for (line, c) in graph.lines.iter().zip(&colors.lines) {
            let (Some(a), Some(b)) = (graph.dots.get(line.from), graph.dots.get(line.to)) else { continue };
            let touches = self.focus.is_some_and(|h| line.from == h || line.to == h);
            let (c, width) = match (self.focus, touches) {
                (None, _) => (faint(*c, 0.45), 1.),
                (Some(_), true) => (colors.accent, 1.6),
                (Some(_), false) => (faint(*c, 0.12), 1.),
            };
            self.line(window, a, b, line, c, width);
        }
        for (i, (dot, c)) in graph.dots.iter().zip(&colors.dots).enumerate() {
            let (x, y) = self.fit.at(&self.view, dot.x, dot.y);
            let r = (dot.r * s).max(2.5);
            let by = if self.lit(i) { 1. } else { 0.2 };
            let ring = if Some(i) == self.focus { 2.5 } else { 1.5 };
            match dot.hollow {
                true => window.paint_quad(circle(x, y, r, faint(*c, 0.12 * by), ring, faint(*c, by))),
                false => window.paint_quad(circle(x, y, r, faint(*c, by), if Some(i) == self.hover { 2. } else { 0. }, colors.text)),
            }
            if Some(i) == self.selected {
                window.paint_quad(circle(x, y, r + 5., faint(colors.accent, 0.), 2., colors.accent));
            }
        }
    }

    /// The labels, most wanted first, so that one placed later gives way to them: the
    /// focus's name, the marked area's, the areas in the frame, and the dots named.
    fn labels(&self, window: &mut Window) -> Vec<Placed> {
        let (graph, colors, s) = (self.graph, self.colors, self.scale);
        let mut placed: Vec<Placed> = vec![];
        let mut label = |text: &str, at, size, color, window: &mut Window| {
            place(Label { text: text.to_string().into(), at, size, color, behind: Some(colors.behind) }, &colors.ui, &mut placed, window)
        };
        if let Some(dot) = self.focus.map(|i| &graph.dots[i]).filter(|dot| !dot.name.is_empty()) {
            let (x, y) = self.fit.at(&self.view, dot.x, dot.y);
            let size = f32::from(tau_protocol::size::BODY) * self.zoom;
            label(&dot.name, (x, y - (dot.r * s).max(2.5) - size), size, colors.text, window);
        }
        if let Some(i) = self.marked {
            let area = &graph.areas[i];
            let (x, y) = self.fit.at(&self.view, area.x, area.y);
            let (r, size) = (area.r * s, self.area_size(area.level));
            let at = if r < size * 2.5 { (x, y - r - size) } else { (x, y - r + size * 1.2) };
            label(&area.name, at, size.max(f32::from(tau_protocol::size::BODY) * self.zoom), colors.text, window);
        }
        let frame = graph.frame.filter(|&i| i < graph.areas.len());
        let up = parents(graph);
        let mut level: Vec<usize> = (0..graph.areas.len()).filter(|&i| Some(i) != self.marked && up[i] == frame).collect();
        level.sort_by(|&a, &b| graph.areas[b].r.total_cmp(&graph.areas[a].r));
        for i in level {
            let (area, c) = (&graph.areas[i], colors.areas[i]);
            let (x, y) = self.fit.at(&self.view, area.x, area.y);
            let (r, size) = (area.r * s, self.area_size(area.level));
            if r < size * 2.5 {
                continue;
            }
            let c = if area.level == 0 { colors.text } else { faint(c, 0.9) };
            let c = if self.near.is_empty() { c } else { faint(c, 0.5) };
            label(&area.name, (x, y - r + size * 1.2), size, c, window);
        }
        for (i, dot) in graph.dots.iter().enumerate() {
            let shown = Some(i) == self.hover || Some(i) == self.selected || self.near.contains(&i) || (self.focus.is_none() && dot.named);
            if !shown || dot.name.is_empty() || Some(i) == self.focus {
                continue;
            }
            let (x, y) = self.fit.at(&self.view, dot.x, dot.y);
            let size = f32::from(tau_protocol::size::SMALL) * self.zoom;
            label(&dot.name, (x, y - (dot.r * s).max(2.5) - size), size, colors.muted, window);
        }
        placed
    }
}

fn follow(graph: &Graph, fit: &Fit, bounds: Bounds<Pixels>, selected: Option<usize>, v: &mut View) {
    let frame = graph.frame.filter(|&i| i < graph.areas.len());
    let told = (selected, graph.zooms, graph.fits, frame);
    let first = v.told.is_none();
    let (was, zooms, fits, framed) = v.told.replace(told).unwrap_or((selected, graph.zooms, graph.fits.wrapping_add(1), None));
    if (was, zooms, fits, framed) == told {
        return;
    }
    let (zoom, pan) = v.goal.unwrap_or((v.zoom, v.pan));
    let mut aim = View { zoom, pan, ..View::default() };
    if fits != graph.fits || framed != frame {
        aim.zoom = 1.;
        aim.pan = (0., 0.);
        if let Some(area) = frame.map(|i| &graph.areas[i]) {
            let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            aim.zoom = (0.46 * w.min(h) / (area.r * fit.scale).max(1e-3)).clamp(0.4, 16.);
            let (x, y) = fit.at(&aim, area.x, area.y);
            aim.pan = (fit.center.0 - x, fit.center.1 - y);
        }
    }
    if !first && zooms != graph.zooms {
        let about = match (selected, graph.area.and_then(|i| graph.areas.get(i))) {
            (Some(i), _) => fit.at(&aim, graph.dots[i].x, graph.dots[i].y),
            (None, Some(area)) => fit.at(&aim, area.x, area.y),
            (None, None) => fit.center,
        };
        let s = fit.scale * aim.zoom;
        let world = ((about.0 - fit.center.0 - aim.pan.0) / s, (about.1 - fit.center.1 - aim.pan.1) / s);
        aim.zoom = (aim.zoom * 1.5f32.powi(graph.zooms - zooms)).clamp(0.4, 16.);
        let s = fit.scale * aim.zoom;
        aim.pan = (about.0 - fit.center.0 - world.0 * s, about.1 - fit.center.1 - world.1 * s);
    }
    if let Some(i) = selected
        && (was != selected || zooms != graph.zooms)
    {
        let (x, y) = fit.at(&aim, graph.dots[i].x, graph.dots[i].y);
        let (left, top) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
        let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let margin = 0.15;
        if x < left + w * margin || x > left + w * (1. - margin) || y < top + h * margin || y > top + h * (1. - margin) {
            aim.pan = (aim.pan.0 + fit.center.0 - x, aim.pan.1 + fit.center.1 - y);
        }
    }
    if first {
        (v.zoom, v.pan, v.goal) = (aim.zoom, aim.pan, None);
    } else if (aim.zoom, aim.pan) != (v.zoom, v.pan) {
        v.goal = Some((aim.zoom, aim.pan));
    }
}

fn glide(fit: &Fit, v: &mut View) -> bool {
    let Some((zoom, pan)) = v.goal else {
        v.tick = None;
        return false;
    };
    let now = std::time::Instant::now();
    let dt = v.tick.map_or(1. / 60., |then| now.duration_since(then).as_secs_f32()).clamp(0., 0.05);
    v.tick = Some(now);
    let k = 1. - (-dt / 0.085).exp();
    let centre = |zoom: f32, pan: (f32, f32)| (fit.mid.0 - pan.0 / (fit.scale * zoom), fit.mid.1 - pan.1 / (fit.scale * zoom));
    let (from, to) = (centre(v.zoom, v.pan), centre(zoom, pan));
    let z = (v.zoom.ln() + (zoom.ln() - v.zoom.ln()) * k).exp();
    let c = (from.0 + (to.0 - from.0) * k, from.1 + (to.1 - from.1) * k);
    let s = fit.scale * z;
    let off = ((to.0 - c.0).powi(2) + (to.1 - c.1).powi(2)).sqrt() * s;
    if (zoom.ln() - z.ln()).abs() < 0.002 && off < 0.5 {
        (v.zoom, v.pan, v.goal, v.tick) = (zoom, pan, None, None);
        return false;
    }
    v.zoom = z;
    v.pan = (-(c.0 - fit.mid.0) * s, -(c.1 - fit.mid.1) * s);
    true
}

fn listen(graph: &Graph, key: &(u64, String), fit: Fit, hitbox: gpui::Hitbox, window: &mut Window) {
    {
        let (key, hitbox) = (key.clone(), hitbox.clone());
        window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || e.button != MouseButton::Left || !hitbox.is_hovered(window) {
                return;
            }
            let at = xy(e.position);
            with(&key, cx, |v| {
                v.down = Some(at);
                v.last = at;
                v.dragged = false;
            });
        });
    }
    {
        let (key, hitbox, graph) = (key.clone(), hitbox.clone(), graph.clone());
        window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let at = xy(e.position);
            let changed = with(&key, cx, |v| {
                if let (Some(down), Some(MouseButton::Left)) = (v.down, e.pressed_button) {
                    v.goal = None;
                    v.pan = (v.pan.0 + at.0 - v.last.0, v.pan.1 + at.1 - v.last.1);
                    v.last = at;
                    v.dragged |= (at.0 - down.0).abs() + (at.1 - down.1).abs() > 4.;
                    return true;
                }
                let hover = if hitbox.is_hovered(window) { under(&graph, &fit, v, at) } else { None };
                std::mem::replace(&mut v.hover, hover) != hover
            });
            if changed {
                window.refresh();
            }
        });
    }
    {
        let key = key.clone();
        window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Bubble && e.button == MouseButton::Left {
                with(&key, cx, |v| v.down = None);
            }
        });
    }
    {
        let key = key.clone();
        window.on_mouse_event(move |e: &ScrollEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || !hitbox.is_hovered(window) {
                return;
            }
            let dy = f32::from(e.delta.pixel_delta(gpui::px(16.)).y);
            let at = xy(e.position);
            with(&key, cx, |v| {
                v.goal = None;
                let s = fit.scale * v.zoom;
                let world = ((at.0 - fit.center.0 - v.pan.0) / s, (at.1 - fit.center.1 - v.pan.1) / s);
                v.zoom = (v.zoom * (dy * 0.004).exp()).clamp(0.4, 16.);
                let s = fit.scale * v.zoom;
                v.pan = (at.0 - fit.center.0 - world.0 * s, at.1 - fit.center.1 - world.1 * s);
            });
            window.refresh();
        });
    }
}
