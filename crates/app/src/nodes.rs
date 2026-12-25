//! Drawing what plugins describe ([`Node`]s): their layouts, and the blocks in them.

use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{AnyElement, Context, FontWeight, Hsla, Window, div, img, prelude::*};
use tau_protocol::{Color, Div, Node, Text, elapsed};

use crate::theme::Theme;
use crate::zoom::px;

/// What draws [`Node`]s, of each instance (`at`) in the tree: what's pressed in them goes to it,
/// and it has what they place.
pub trait Host: Sized + 'static {
    fn press(&mut self, at: u64, what: String, window: &mut Window, cx: &mut Context<Self>);

    /// The child it calls `id`, drawn.
    fn child(&self, at: u64, id: &str, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> AnyElement;

    fn field(&self, at: u64, id: &str) -> AnyElement;

    fn blocks(&self, at: u64) -> AnyElement;
}

/// Slots given out so far. What's typeset and selected is known by slot, so no two
/// sessions have the same.
static SLOTS: AtomicU64 = AtomicU64::new(0);

pub fn next_slot() -> u64 {
    SLOTS.fetch_add(1, Ordering::Relaxed) + 1
}

pub const FIGURE: f32 = 7.23;

pub use tau_host::now;

pub struct Place {
    /// The instance drawn.
    pub at: u64,
    slot: u64,
    typeset: u64,
    pressed: u64,
    growing: bool,
}

impl Place {
    pub fn new(at: u64, slot: u64, growing: bool) -> Self {
        Self { at, slot, typeset: 0, pressed: 0, growing }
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

/// `node`, drawn `width` pixels wide at most.
pub fn draw<V: Host>(host: &V, node: &Node, place: &mut Place, width: f32, theme: &Theme, window: &Window, cx: &mut Context<V>) -> AnyElement {
    match node {
        Node::Div(div) => draw_div(host, div, place, width, theme, window, cx),
        Node::Text(Text { text, color, size, bold, .. }) => gpui::div()
            .when_some(*color, |d, c| d.text_color(self::color(c, theme)))
            .when(*bold, |d| d.font_weight(FontWeight::BOLD))
            .when_some(*size, sized)
            .child(text.clone())
            .into_any_element(),
        Node::Clock { since } => gpui::div().child(elapsed(now().saturating_sub(*since), false)).into_any_element(),
        Node::Typst { source, whole: false } => {
            // A reply, typeset: as much as is, then what's come since as it is, and if it
            // didn't compile, its source and why.
            let (name, id) = place.typeset();
            let blocks = crate::typeset::reply(&name, source, place.growing, width, window.scale_factor(), crate::zoom::get(), theme);
            let press = presser(place.at, cx);
            let pieces = blocks.into_iter().enumerate().map(|(i, shown)| render_shown(id + i as u64, shown, theme.foreground, theme, Some(press.clone())));
            gpui::div().flex().flex_col().gap(px(5.)).children(pieces).into_any_element()
        }
        Node::Typst { source, whole: true } => {
            let (name, id) = place.typeset();
            let shown = crate::typeset::whole(&name, source, width, window, theme);
            gpui::div().child(render_shown(id, shown, theme.foreground, theme, Some(presser(place.at, cx)))).into_any_element()
        }
        Node::Field { id, .. } => host.field(place.at, id),
        Node::Editor(look) => host.field(place.at, &look.id),
        Node::Child { id } => host.child(place.at, id, theme, window, cx),
        Node::Blocks { .. } => host.blocks(place.at),
        Node::Graph(graph) => crate::graph::sized(graph, place.at, theme, cx),
    }
}

/// A box, and what's in it: in a row, what doesn't grow is as wide as it needs, and what does
/// shares what's left; what floats is drawn over the rest.
fn draw_div<V: Host>(host: &V, node: &Div, place: &mut Place, width: f32, theme: &Theme, window: &Window, cx: &mut Context<V>) -> AnyElement {
    let zoom = crate::zoom::get();
    let width = node.width.map_or(width, |fixed| (f32::from(fixed) * zoom).min(width));
    let inner = width - 2. * f32::from(node.pad.0) * zoom;
    let (floats, flow): (Vec<&Node>, Vec<&Node>) = node.children.iter().partition(|child| matches!(child, Node::Div(Div { float: Some(_), .. })));
    let share = shared(node, &flow, inner);
    let drawn: Vec<AnyElement> = flow
        .into_iter()
        .map(|child| {
            let drawn = draw(host, child, place, child_width(node, child, inner, share), theme, window, cx);
            match (node.row, child) {
                (false, _) => drawn,
                (true, Node::Text(Text { width: Some(fixed), .. })) => gpui::div().flex_none().w(px(f32::from(*fixed))).child(drawn).into_any_element(),
                (true, Node::Div(Div { width: Some(fixed), grow: true, .. })) => {
                    gpui::div().flex_none().w(px(f32::from(*fixed))).flex().flex_col().child(drawn).into_any_element()
                }
                (true, child) if child.grows() => gpui::div().flex_1().min_w_0().flex().flex_col().child(drawn).into_any_element(),
                (true, _) => gpui::div().flex_none().child(drawn).into_any_element(),
            }
        })
        .collect();
    let floating: Vec<AnyElement> = floats
        .into_iter()
        .filter_map(|child| {
            let Node::Div(over) = child else { return None };
            let drawn = draw_div(host, &Div { float: None, ..over.clone() }, place, width, theme, window, cx);
            let top = px(f32::from(over.float.unwrap_or_default()));
            Some(gpui::div().absolute().top(top).left_0().w_full().flex().justify_center().child(gpui::div().occlude().max_w_full().child(drawn)).into_any_element())
        })
        .collect();
    let floated = !floating.is_empty();
    let boxed = gpui::div()
        .flex()
        .when(node.row, |d| d.flex_row())
        .when(!node.row, |d| d.flex_col())
        .when(node.gap > 0, |d| d.gap(px(f32::from(node.gap))))
        .px(px(f32::from(node.pad.0)))
        .py(px(f32::from(node.pad.1)))
        .when(node.grow, |d| d.flex_1().min_h_0().min_w_0())
        .when(node.center, |d| d.items_center())
        .when_some(node.width, |d, fixed| d.w(px(f32::from(fixed))))
        .when_some(node.fill, |d, fill| d.bg(color(fill, theme)))
        .when_some(node.border, |d, border| d.border_1().border_color(color(border, theme)))
        .when_some(node.rule, |d, rule| d.border_t_1().border_color(color(rule, theme)))
        .when(node.round > 0, |d| d.rounded(px(f32::from(node.round))))
        .when(node.shadow, |d| d.shadow_lg())
        .when_some(node.color, |d, c| d.text_color(color(c, theme)))
        .when_some(node.size, sized)
        .when(node.bold, |d| d.font_weight(FontWeight::BOLD))
        .when(node.mono, |d| d.font_family(theme.mono_font.clone()))
        .when(floated, |d| d.relative())
        .children(drawn)
        .children(floating);
    match &node.press {
        Some(press) => {
            let (press, at) = (press.clone(), place.at);
            boxed
                .id(("press", place.pressed()))
                .cursor_pointer()
                .when_some(node.hover, |d, hover| d.hover(|style| style.bg(color(hover, theme))))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.press(at, press.clone(), window, cx)
                }))
                .into_any_element()
        }
        None => boxed.into_any_element(),
    }
}

/// Whether it takes a row's room left: what grows, unless it's as wide as it says (then it
/// grows only down).
fn shares(child: &Node) -> bool {
    child.grows() && !matches!(child, Node::Div(Div { width: Some(_), .. }))
}

/// How wide each of a row's children that share its room is: what's left of `inner`.
fn shared(node: &Div, flow: &[&Node], inner: f32) -> f32 {
    if !node.row {
        return inner;
    }
    let zoom = crate::zoom::get();
    let gaps = f32::from(node.gap) * flow.len().saturating_sub(1) as f32;
    let growing = flow.iter().filter(|child| shares(child)).count().max(1) as f32;
    (inner - (flow.iter().map(|child| reserved(child)).sum::<f32>() + gaps) * zoom) / growing
}

fn child_width(node: &Div, child: &Node, inner: f32, share: f32) -> f32 {
    if node.row && !shares(child) { inner } else { share }
}

/// How wide the blocks are where `node` places them, given `width`.
pub fn blocks_width(node: &Node, width: f32) -> Option<f32> {
    match node {
        Node::Blocks { .. } => Some(width),
        Node::Div(div) => {
            let zoom = crate::zoom::get();
            let width = div.width.map_or(width, |fixed| (f32::from(fixed) * zoom).min(width));
            let inner = width - 2. * f32::from(div.pad.0) * zoom;
            let flow: Vec<&Node> = div.children.iter().filter(|child| !matches!(child, Node::Div(Div { float: Some(_), .. }))).collect();
            let share = shared(div, &flow, inner);
            flow.iter().find_map(|child| blocks_width(child, child_width(div, child, inner, share)))
        }
        _ => None,
    }
}

fn sized(d: gpui::Div, size: u8) -> gpui::Div {
    d.text_size(px(f32::from(tau_protocol::size::snap(size)))).line_height(gpui::relative(1.3))
}

/// How wide it is, unzoomed, if it doesn't grow: what it says, or a guess from its letters.
pub fn reserved(node: &Node) -> f32 {
    match node {
        Node::Text(Text { width: Some(width), .. }) | Node::Div(Div { width: Some(width), .. }) => f32::from(*width),
        Node::Text(Text { grow: false, text, size, .. }) => text.chars().count() as f32 * FIGURE * f32::from(size.unwrap_or(14)) / 14.,
        Node::Clock { .. } => 9. * FIGURE,
        _ => 0.,
    }
}

pub fn color(color: Color, theme: &Theme) -> Hsla {
    match color {
        Color::Foreground => theme.foreground,
        Color::Muted => theme.muted_foreground,
        Color::Dim => theme.dim,
        Color::Accent => theme.accent,
        Color::Danger => theme.danger,
        Color::Border => theme.border,
        Color::Warning => theme.syntax[2],
        Color::Success => theme.syntax[4],
        Color::Link => theme.link,
        Color::Background => theme.background,
        Color::Surface => theme.surface,
        Color::User => theme.user_message,
        Color::Pending => theme.tool_pending,
        Color::Passed => theme.tool_success,
        Color::Failed => theme.tool_error,
        Color::Comment => theme.syntax[0],
        Color::Keyword => theme.syntax[1],
        Color::Function => theme.syntax[2],
        Color::Str => theme.syntax[3],
        Color::Number => theme.syntax[4],
        Color::Type => theme.syntax[5],
    }
}

/// What presses go to from links in instance `at`'s typeset blocks.
fn presser<V: Host>(at: u64, cx: &mut Context<V>) -> crate::pick::Press {
    let host = cx.entity().downgrade();
    std::rc::Rc::new(move |what, window, cx| {
        host.update(cx, |host, cx| host.press(at, what, window, cx)).ok();
    })
}

/// A typeset block, selectable as block `id`; until it's typeset, its text in `color`.
pub fn render_shown(id: u64, shown: crate::typeset::Shown, color: Hsla, theme: &Theme, press: Option<crate::pick::Press>) -> AnyElement {
    match shown {
        crate::typeset::Shown::Page(page) => div()
            .relative()
            .flex_none()
            .w(gpui::px(page.width))
            .h(gpui::px(page.height))
            .child(div().flex().flex_col().children(page.images.iter().filter_map(|(image, height)| Some(img(crate::typeset::image(image)?).w_full().h(gpui::px(*height))))))
            .child(crate::pick::overlay(id, page.glyphs, page.links, theme.link.opacity(0.35), press))
            .into_any_element(),
        crate::typeset::Shown::Plain(text) => div().whitespace_normal().text_color(color).child(text).into_any_element(),
        crate::typeset::Shown::Waiting(text) => div().whitespace_normal().opacity(0.).child(text).into_any_element(),
        crate::typeset::Shown::Failed(text, why) => div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().font_family(theme.mono_font.clone()).text_size(px(f32::from(tau_protocol::size::SMALL))).text_color(theme.muted_foreground).child(text))
            .child(div().text_size(px(f32::from(tau_protocol::size::SMALL))).text_color(theme.danger).child(format!("Couldn't typeset this: {why}")))
            .into_any_element(),
    }
}
