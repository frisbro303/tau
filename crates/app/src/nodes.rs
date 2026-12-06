//! Drawing what plugins describe ([`Node`]s): their layouts, and the blocks in them.

use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{AnyElement, Context, FontWeight, Hsla, Window, div, img, prelude::*};
use tau_protocol::{Fill, Node, Round, Text, Tone, elapsed};

use crate::theme::Theme;
use crate::zoom::px;

/// What draws [`Node`]s, of each instance (`at`) in the tree: what's pressed in them goes to it,
/// and it has what they place.
pub trait Host: Sized + 'static {
    fn press(&mut self, at: u64, what: String, outer: bool, window: &mut Window, cx: &mut Context<Self>);

    /// The child it calls `id`, drawn.
    fn child(&self, at: u64, id: &str, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> AnyElement;

    fn field(&self, at: u64, id: &str) -> AnyElement;

    /// What the one it's in puts where it has [`Node::Beside`].
    fn beside(&self, at: u64) -> &[Node];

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
    in_row: bool,
    /// Its presses aren't its host's own: they're passed on.
    pub outer: bool,
}

impl Place {
    pub fn new(at: u64, slot: u64, growing: bool) -> Self {
        Self { at, slot, typeset: 0, pressed: 0, growing, in_row: false, outer: false }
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

/// `node`, drawn: in a row, as wide as it needs or sharing what's left, as [`Node::grows`] says.
pub fn draw<V: Host>(host: &V, node: &Node, place: &mut Place, width: f32, theme: &Theme, window: &Window, cx: &mut Context<V>) -> AnyElement {
    let in_row = place.in_row;
    let drawn = draw_one(host, node, place, width, theme, window, cx);
    if !in_row {
        return drawn;
    }
    match node {
        Node::Text(Text { width: Some(fixed), .. }) => div().flex_none().w(px(f32::from(*fixed))).child(drawn).into_any_element(),
        node if node.grows() => div().flex_1().min_w_0().child(drawn).into_any_element(),
        _ => div().flex_none().child(drawn).into_any_element(),
    }
}

fn draw_one<V: Host>(host: &V, node: &Node, place: &mut Place, width: f32, theme: &Theme, window: &Window, cx: &mut Context<V>) -> AnyElement {
    let zoom = crate::zoom::get();
    let in_row = place.in_row;
    match node {
        Node::Text(Text { text, tone, bold, small, size, width: _, grow: _, room: _ }) => div()
            .when_some(*tone, |d, tone| d.text_color(color(tone, theme)))
            .when(*bold, |d| d.font_weight(FontWeight::BOLD))
            .when(*small, |d| d.text_sm())
            .when_some(*size, |d, size| d.text_size(px(f32::from(size))).line_height(px(f32::from(size) * 1.1)))
            .child(text.clone())
            .into_any_element(),
        Node::Since { before, at, tone } => div()
            .text_color(color(*tone, theme))
            .child(format!("{before}{}", elapsed(now().saturating_sub(*at), false)))
            .into_any_element(),
        Node::Typst(source) => {
            // A reply, typeset: as much as is, then what's come since as it is, and if it
            // didn't compile, its source and why.
            let (name, id) = place.typeset();
            let blocks = crate::typeset::reply(&name, source, place.growing, width, window.scale_factor(), zoom, theme);
            let pieces = blocks.into_iter().enumerate().map(|(i, shown)| render_shown(id + i as u64, shown, theme.foreground, theme));
            div().flex().flex_col().gap(px(5.)).children(pieces).into_any_element()
        }
        Node::Document(source) => {
            let (name, id) = place.typeset();
            let shown = crate::typeset::document(&name, source, width, window, theme);
            div().child(render_shown(id, shown, theme.foreground, theme)).into_any_element()
        }
        Node::Code { text, lang, tone } => {
            let (name, id) = place.typeset();
            let color = color(*tone, theme);
            let shown = crate::typeset::code(&name, text, lang.as_deref(), color, width, window, theme);
            div().child(render_shown(id, shown, color, theme)).into_any_element()
        }
        Node::Diff { text, lang } => {
            let (name, id) = place.typeset();
            let shown = crate::typeset::diff(&name, text, lang.as_deref(), width, window, theme);
            div().child(render_shown(id, shown, theme.foreground, theme)).into_any_element()
        }
        Node::Button { label, press } => {
            let (press, outer, at) = (press.clone(), place.outer, place.at);
            div()
                .id(("button", place.pressed()))
                .px_2()
                .rounded_sm()
                .text_sm()
                .text_color(theme.accent)
                .cursor_pointer()
                .hover(|style| style.bg(theme.user_message))
                .child(label.clone())
                .on_click(cx.listener(move |this, _, window, cx| this.press(at, press.clone(), outer, window, cx)))
                .into_any_element()
        }
        Node::Row { children, gap, center } => {
            let gaps = f32::from(*gap) * children.len().saturating_sub(1) as f32;
            let beside = width - (children.iter().map(reserved).sum::<f32>() + gaps) * zoom;
            place.in_row = true;
            let drawn: Vec<AnyElement> = children.iter().map(|child| draw(host, child, place, beside, theme, window, cx)).collect();
            place.in_row = in_row;
            div()
                .flex()
                .gap(px(f32::from(*gap)))
                .when(*center, |d| d.items_center())
                .children(drawn)
                .into_any_element()
        }
        Node::Frame(frame) => {
            let inner = width - 2. * f32::from(frame.pad.0) * zoom;
            place.in_row = false;
            let drawn: Vec<AnyElement> = frame.children.iter().map(|child| draw(host, child, place, inner, theme, window, cx)).collect();
            place.in_row = in_row;
            let framed = div()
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
                    let (press, outer, at) = (press.clone(), place.outer, place.at);
                    framed
                        .id(("press", place.pressed()))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| this.press(at, press.clone(), outer, window, cx)))
                        .into_any_element()
                }
                None => framed.into_any_element(),
            }
        }
        Node::Child { id, .. } => host.child(place.at, id, theme, window, cx),
        Node::Field { id, .. } | Node::Editor(tau_protocol::Editor { id, .. }) => host.field(place.at, id),
        Node::Blocks { .. } => host.blocks(place.at),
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
            let drawn: Vec<AnyElement> = host.beside(place.at).iter().map(|node| draw(host, node, place, width, theme, window, cx)).collect();
            place.outer = outer;
            div().flex().gap_3().items_center().children(drawn).into_any_element()
        }
        Node::Space => div().into_any_element(),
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
