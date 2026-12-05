//! Drawing what plugins describe ([`Node`]s): their layouts, and the blocks in them.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use std::sync::Arc;

use gpui::{
    AnyElement, Bounds, Context, Corners, DispatchPhase, FontWeight, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, RenderImage,
    ScrollWheelEvent, Window, canvas, div, img, prelude::*,
};
use tau_protocol::{Fill, Node, Pointer, Round, Text, Tone, elapsed};

use crate::theme::Theme;
use crate::zoom::px;

/// What draws [`Node`]s: what's pressed in them goes to it, and it has what they place.
pub trait Host: Sized + 'static {
    fn press(&mut self, what: String, outer: bool, window: &mut Window, cx: &mut Context<Self>);

    fn session(&self, key: u64) -> AnyElement;

    fn field(&self, id: &str) -> AnyElement;

    fn editor(&self, id: &str) -> Option<gpui::Entity<crate::ui::editor::Editor>>;

    /// What the host it's in puts where it has [`Node::Beside`].
    fn beside(&self) -> &[Node];

    fn blocks(&self) -> AnyElement;

    /// What canvas `id` was last painted with.
    fn painted(&self, id: &str) -> Option<Arc<RenderImage>>;

    /// Canvas `id` was drawn `width` by `height` points, at `scale` pixels to a point, and in
    /// view or not.
    fn seen(&mut self, id: String, size: (f32, f32, f32), visible: bool, window: &mut Window, cx: &mut Context<Self>);

    fn pointer(&mut self, id: String, pointer: Pointer, at: (f32, f32), window: &mut Window, cx: &mut Context<Self>);

    fn slid(&mut self, id: String, value: f64, window: &mut Window, cx: &mut Context<Self>);
}

/// Slots given out so far. What's typeset and selected is known by slot, so no two
/// sessions have the same.
static SLOTS: AtomicU64 = AtomicU64::new(0);

pub fn next_slot() -> u64 {
    SLOTS.fetch_add(1, Ordering::Relaxed) + 1
}

pub const FIGURE: f32 = 7.23;

pub fn now() -> u64 {
    static EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_millis() as u64
}

pub struct Place {
    slot: u64,
    typeset: u64,
    pressed: u64,
    growing: bool,
    in_row: bool,
    /// Its presses aren't its host's own: they're passed on.
    pub outer: bool,
}

impl Place {
    pub fn new(slot: u64, growing: bool) -> Self {
        Self { slot, typeset: 0, pressed: 0, growing, in_row: false, outer: false }
    }

    fn typeset(&mut self) -> (String, u64) {
        let n = self.typeset;
        self.typeset += 1;
        (format!("{}.{n}", self.slot), self.slot * 1_000_000 + n * 10_000)
    }

    fn pressed(&mut self) -> u64 {
        self.pressed += 1;
        self.slot * 1000 + self.pressed
    }
}

pub fn draw<V: Host>(host: &V, node: &Node, place: &mut Place, width: f32, theme: &Theme, window: &Window, cx: &mut Context<V>) -> AnyElement {
    let zoom = crate::zoom::get();
    let in_row = place.in_row;
    match node {
        Node::Text(Text { text, tone, bold, small, size, width: fixed, grow, room: _ }) => div()
            .when(in_row && fixed.is_none() && !grow, |d| d.flex_none())
            .when_some(*fixed, |d, fixed| d.flex_none().w(px(f32::from(fixed))))
            .when(*grow, |d| d.flex_1().min_w_0())
            .when_some(*tone, |d, tone| d.text_color(color(tone, theme)))
            .when(*bold, |d| d.font_weight(FontWeight::BOLD))
            .when(*small, |d| d.text_sm())
            .when_some(*size, |d, size| d.text_size(px(f32::from(size))).line_height(px(f32::from(size) * 1.1)))
            .child(text.clone())
            .into_any_element(),
        Node::Since { before, at, tone } => div()
            .when(in_row, |d| d.flex_none())
            .text_color(color(*tone, theme))
            .child(format!("{before}{}", elapsed(now().saturating_sub(*at), false)))
            .into_any_element(),
        Node::Typst(source) => {
            // A reply, typeset: as much as is, then what's come since as it is, and if it
            // didn't compile, its source and why.
            let (name, id) = place.typeset();
            let blocks = crate::typeset::reply(&name, source, place.growing, width, window.scale_factor(), zoom, theme);
            let pieces = blocks.into_iter().enumerate().map(|(i, shown)| render_shown(id + i as u64, shown, theme.foreground, theme));
            div().when(in_row, |d| d.flex_1().min_w_0()).flex().flex_col().gap(px(5.)).children(pieces).into_any_element()
        }
        Node::Document(source) => {
            let (name, id) = place.typeset();
            let shown = crate::typeset::document(&name, source, width, window, theme);
            div().when(in_row, |d| d.flex_1().min_w_0()).child(render_shown(id, shown, theme.foreground, theme)).into_any_element()
        }
        Node::Code { text, lang, tone } => {
            let (name, id) = place.typeset();
            let color = color(*tone, theme);
            let shown = crate::typeset::code(&name, text, lang.as_deref(), color, width, window, theme);
            div().when(in_row, |d| d.flex_1().min_w_0()).child(render_shown(id, shown, color, theme)).into_any_element()
        }
        Node::Diff { text, lang } => {
            let (name, id) = place.typeset();
            let shown = crate::typeset::diff(&name, text, lang.as_deref(), width, window, theme);
            div().when(in_row, |d| d.flex_1().min_w_0()).child(render_shown(id, shown, theme.foreground, theme)).into_any_element()
        }
        Node::Button { label, press } => {
            let (press, outer) = (press.clone(), place.outer);
            div()
                .id(("button", place.pressed()))
                .flex_none()
                .px_2()
                .rounded_sm()
                .text_sm()
                .text_color(theme.accent)
                .cursor_pointer()
                .hover(|style| style.bg(theme.user_message))
                .child(label.clone())
                .on_click(cx.listener(move |this, _, window, cx| this.press(press.clone(), outer, window, cx)))
                .into_any_element()
        }
        Node::Row { children, gap, center } => {
            let gaps = f32::from(*gap) * children.len().saturating_sub(1) as f32;
            let beside = width - (children.iter().map(reserved).sum::<f32>() + gaps) * zoom;
            place.in_row = true;
            let drawn: Vec<AnyElement> = children.iter().map(|child| draw(host, child, place, beside, theme, window, cx)).collect();
            place.in_row = in_row;
            div().when(in_row, |d| d.flex_1().min_w_0()).flex().gap(px(f32::from(*gap))).when(*center, |d| d.items_center()).children(drawn).into_any_element()
        }
        Node::Frame(frame) => {
            let inner = width - 2. * f32::from(frame.pad.0) * zoom;
            place.in_row = false;
            let drawn: Vec<AnyElement> = frame.children.iter().map(|child| draw(host, child, place, inner, theme, window, cx)).collect();
            place.in_row = in_row;
            let framed = div()
                .when(in_row, |d| d.flex_1().min_w_0())
                .when_some(frame.fill, |d, fill| d.bg(filled(fill, theme)))
                .px(px(f32::from(frame.pad.0)))
                .py(px(f32::from(frame.pad.1)))
                .mt(px(f32::from(frame.top)))
                .when_some(frame.rule, |d, rule| d.border_t_1().border_color(color(rule, theme)))
                .when(frame.round == Round::Small, |d| d.rounded_sm())
                .when(frame.round == Round::Medium, |d| d.rounded_md())
                .when(frame.mono, |d| d.font_family(theme.mono_font.clone()).text_size(px(12.)))
                .when(frame.gap > 0, |d| d.flex().flex_col().gap(px(f32::from(frame.gap))))
                .children(drawn);
            match &frame.press {
                Some(press) => {
                    let (press, outer) = (press.clone(), place.outer);
                    framed
                        .id(("press", place.pressed()))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| this.press(press.clone(), outer, window, cx)))
                        .into_any_element()
                }
                None => framed.into_any_element(),
            }
        }
        Node::Session { key, .. } => host.session(*key),
        Node::Field { id, .. } => host.field(id),
        Node::Editor(tau_protocol::Editor { id, .. }) => {
            if let Some(editor) = host.editor(id) {
                let below = editor.read(cx).below();
                let drawn = below.iter().map(|node| draw(host, node, place, width, theme, window, cx)).collect();
                editor.update(cx, |editor, _| editor.set_below(drawn));
            }
            host.field(id)
        }
        Node::Blocks { .. } => host.blocks(),
        Node::Canvas { id, height } => drawn_canvas(host, id.clone(), f32::from(*height) * zoom, cx),
        Node::Slider { id, min, max, value, step } => drawn_slider(id.clone(), (*min, *max, *step), *value, in_row, theme, cx),
        Node::Column(children) => {
            place.in_row = false;
            let drawn: Vec<AnyElement> = children.iter().map(|child| draw(host, child, place, width, theme, window, cx)).collect();
            place.in_row = in_row;
            div().flex_1().min_h_0().w_full().flex().flex_col().children(drawn).into_any_element()
        }
        Node::Split(children) => {
            let share = width / children.len().max(1) as f32;
            place.in_row = false;
            let drawn = children.iter().enumerate().map(|(ix, child)| {
                let child = draw(host, child, place, share, theme, window, cx);
                div().flex_1().min_w_0().h_full().flex().flex_col().when(ix > 0, |d| d.border_l_1().border_color(theme.border)).child(child)
            });
            let drawn: Vec<gpui::Div> = drawn.collect();
            place.in_row = in_row;
            div().flex_1().min_h_0().w_full().flex().children(drawn).into_any_element()
        }
        Node::Beside => {
            let outer = std::mem::replace(&mut place.outer, true);
            let drawn: Vec<AnyElement> = host.beside().iter().map(|node| draw(host, node, place, width, theme, window, cx)).collect();
            place.outer = outer;
            div().flex_none().flex().gap_3().items_center().children(drawn).into_any_element()
        }
        Node::Over { under, over } => {
            let under = draw(host, under, place, width, theme, window, cx);
            let over = draw(host, over, place, 520f32.min(width), theme, window, cx);
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(under)
                .child(
                    div().absolute().top(px(40.)).left_0().w_full().flex().justify_center().child(
                        div()
                            .occlude()
                            .w(px(520.))
                            .max_w_full()
                            .rounded_md()
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.surface)
                            .shadow_lg()
                            .text_size(px(13.))
                            .child(over),
                    ),
                )
                .into_any_element()
        }
    }
}

pub fn reserved(node: &Node) -> f32 {
    match node {
        Node::Text(Text { width: Some(width), .. }) => f32::from(*width),
        Node::Text(Text { grow: false, room: 0, text, .. }) => text.chars().count() as f32 * FIGURE,
        Node::Text(Text { room, .. }) => f32::from(*room) * FIGURE,
        Node::Since { before, .. } => (before.chars().count() + 9) as f32 * FIGURE,
        _ => 0.,
    }
}

pub fn color(tone: Tone, theme: &Theme) -> Hsla {
    match tone {
        Tone::Foreground => theme.foreground,
        Tone::Muted => theme.muted_foreground,
        Tone::Dim => theme.dim,
        Tone::Accent => theme.accent,
        Tone::Danger => theme.danger,
        Tone::Border => theme.border,
        Tone::Warning => theme.syntax[2],
        Tone::Success => theme.syntax[4],
        Tone::Link => theme.link,
    }
}

pub fn filled(fill: Fill, theme: &Theme) -> Hsla {
    match fill {
        Fill::User => theme.user_message,
        Fill::Pending => theme.tool_pending,
        Fill::Success => theme.tool_success,
        Fill::Failure => theme.tool_error,
        Fill::Background => theme.background,
        Fill::Surface => theme.surface,
    }
}

/// A typeset block, selectable as block `id`; until it's typeset, its text in `color`.
pub fn render_shown(id: u64, shown: crate::typeset::Shown, color: Hsla, theme: &Theme) -> AnyElement {
    match shown {
        crate::typeset::Shown::Page(page) => div()
            .relative()
            .flex_none()
            .w(gpui::px(page.width))
            .h(gpui::px(page.height))
            .child(img(page.image).size_full())
            .child(crate::pick::overlay(id, page.glyphs, page.links, theme.link.opacity(0.35)))
            .into_any_element(),
        crate::typeset::Shown::Plain(text) => div().whitespace_normal().text_color(color).child(text).into_any_element(),
        crate::typeset::Shown::Waiting(text) => div().whitespace_normal().opacity(0.).child(text).into_any_element(),
        crate::typeset::Shown::Failed(text, why) => div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().font_family(theme.mono_font.clone()).text_size(px(12.)).text_color(theme.muted_foreground).child(text))
            .child(div().text_xs().text_color(theme.danger).child(format!("Couldn't typeset this: {why}")))
            .into_any_element(),
    }
}

thread_local! {
    /// The canvas the pointer was pressed in, while it's held: by its host, and its id.
    static PRESSED: std::cell::RefCell<Option<(gpui::EntityId, String)>> = const { std::cell::RefCell::new(None) };
    /// The slider being dragged, and where to: shown there till its plugin says where it is.
    static SLIDING: std::cell::RefCell<Option<(gpui::EntityId, String, f64)>> = const { std::cell::RefCell::new(None) };
}

/// A slider: a track, filled to its value, and a knob; pressed or dragged, the value under the
/// pointer is told (in steps, if it has them), and shown till the pointer lets go.
fn drawn_slider<V: Host>(id: String, (min, max, step): (f64, f64, Option<f64>), value: f64, in_row: bool, theme: &Theme, cx: &mut Context<V>) -> AnyElement {
    let this = cx.entity().downgrade();
    let key = (cx.entity_id(), id.clone());
    let shown = SLIDING
        .with_borrow(|sliding| sliding.as_ref().filter(|(entity, slider, _)| (*entity, slider) == (key.0, &key.1)).map(|(.., value)| *value))
        .unwrap_or(value);
    let span = (max - min).max(f64::EPSILON);
    let share = ((shown - min) / span).clamp(0., 1.) as f32;
    let (track, fill_color, knob) = (theme.border, theme.accent, theme.foreground);
    div()
        .when(in_row, |d| d.flex_1().min_w(gpui::px(60.)))
        .when(!in_row, |d| d.w_full())
        .h(gpui::px(18.))
        .child(
            canvas(
                |bounds, _, _| bounds,
                move |bounds, _, window, _| {
                    let middle = bounds.center().y;
                    let (left, width) = (bounds.left() + gpui::px(7.), (bounds.size.width - gpui::px(14.)).max(gpui::px(1.)));
                    let at = left + width * share;
                    let bar = |from: Pixels, to: Pixels, color: Hsla| {
                        gpui::fill(Bounds::from_corners(gpui::point(from, middle - gpui::px(2.)), gpui::point(to, middle + gpui::px(2.))), color)
                            .corner_radii(gpui::px(2.))
                    };
                    window.paint_quad(bar(left, left + width, track));
                    window.paint_quad(bar(left, at, fill_color));
                    let knob_bounds = Bounds::centered_at(gpui::point(at, middle), gpui::size(gpui::px(12.), gpui::px(12.)));
                    window.paint_quad(gpui::fill(knob_bounds, knob).corner_radii(gpui::px(6.)));
                    let value_at = move |x: Pixels| {
                        let share = f64::from(((x - left) / width).clamp(0., 1.));
                        let value = min + share * span;
                        step.filter(|step| *step > 0.).map_or(value, |step| (min + ((value - min) / step).round() * step).clamp(min, max))
                    };
                    let tell = {
                        let (this, id, key) = (this.clone(), id.clone(), key.clone());
                        move |value: f64, window: &mut Window, cx: &mut gpui::App| {
                            SLIDING.set(Some((key.0, key.1.clone(), value)));
                            this.update(cx, |host, cx| host.slid(id.clone(), value, window, cx)).ok();
                        }
                    };
                    let pressing = (key.0, format!("slider:{}", key.1));
                    let (down, tell_down) = (pressing.clone(), tell.clone());
                    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble && event.button == MouseButton::Left && bounds.contains(&event.position) {
                            PRESSED.set(Some(down.clone()));
                            tell_down(value_at(event.position.x), window, cx);
                            cx.stop_propagation();
                        }
                    });
                    let moving = pressing.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble && PRESSED.with_borrow(|pressed| pressed.as_ref() == Some(&moving)) {
                            tell(value_at(event.position.x), window, cx);
                            cx.stop_propagation();
                        }
                    });
                    window.on_mouse_event(move |_: &MouseUpEvent, phase, window, _| {
                        if phase == DispatchPhase::Bubble && PRESSED.with_borrow(|pressed| pressed.as_ref() == Some(&pressing)) {
                            PRESSED.set(None);
                            SLIDING.set(None);
                            window.refresh();
                        }
                    });
                },
            )
            .size_full(),
        )
        .into_any_element()
}

/// A canvas: what its plugin painted, stretched to it; its size told when it changes, and the
/// pointer while it's pressed in it (drags go on outside it).
fn drawn_canvas<V: Host>(host: &V, id: String, height: f32, cx: &mut Context<V>) -> AnyElement {
    let image = host.painted(&id);
    let this = cx.entity().downgrade();
    let key = (cx.entity_id(), id.clone());
    let size = move |bounds: Bounds<Pixels>, window: &Window| (f32::from(bounds.size.width), f32::from(bounds.size.height), window.scale_factor());
    div()
        .w_full()
        .when(height > 0., |d| d.h(gpui::px(height)).flex_none())
        .when(height <= 0., |d| d.flex_1().min_h_0())
        .child(
            canvas(
                |bounds, _, _| bounds,
                move |bounds, _, window, cx| {
                    let visible = !bounds.intersect(&window.content_mask().bounds).is_empty();
                    if let Some(image) = image.filter(|_| visible) {
                        window.paint_image(bounds, Corners::default(), image, 0, false).ok();
                    }
                    let now = size(bounds, window);
                    {
                        let (this, id) = (this.clone(), id.clone());
                        window.defer(cx, move |window, cx| {
                            this.update(cx, |host, cx| host.seen(id, now, visible, window, cx)).ok();
                        });
                    }
                    let pressed = move || PRESSED.with_borrow(|pressed| pressed.as_ref() == Some(&key));
                    let at = move |position: gpui::Point<Pixels>| (f32::from(position.x - bounds.origin.x), f32::from(position.y - bounds.origin.y));
                    let tell = {
                        let (this, id) = (this.clone(), id.clone());
                        move |pointer: Pointer, xy: (f32, f32), window: &mut Window, cx: &mut gpui::App| {
                            this.update(cx, |host, cx| host.pointer(id.clone(), pointer, xy, window, cx)).ok();
                        }
                    };
                    let (down, tell_down) = ((this.entity_id(), id.clone()), tell.clone());
                    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble && event.button == MouseButton::Left && bounds.contains(&event.position) {
                            PRESSED.set(Some(down.clone()));
                            tell_down(Pointer::Down, at(event.position), window, cx);
                            cx.stop_propagation();
                        }
                    });
                    let (moving, tell_move) = (pressed.clone(), tell.clone());
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble && moving() {
                            tell_move(Pointer::Move, at(event.position), window, cx);
                            cx.stop_propagation();
                        }
                    });
                    let (up, tell_up) = (pressed, tell.clone());
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble && up() {
                            PRESSED.set(None);
                            tell_up(Pointer::Up, at(event.position), window, cx);
                            cx.stop_propagation();
                        }
                    });
                    window.on_mouse_event(move |event: &ScrollWheelEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble && bounds.contains(&event.position) && event.modifiers.platform {
                            let delta = event.delta.pixel_delta(gpui::px(16.));
                            tell(Pointer::Scroll { dx: f32::from(delta.x), dy: f32::from(delta.y) }, at(event.position), window, cx);
                            cx.stop_propagation();
                        }
                    });
                },
            )
            .size_full(),
        )
        .into_any_element()
}
