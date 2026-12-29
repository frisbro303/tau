//! Drawing what plugins describe ([`Node`]s): their layouts, and the blocks in them.

use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{AnyElement, Context, Hsla, Window, div, img, prelude::*};
use tau_protocol::{Canvas, Color, Div, Length, Node, On, Overflow, REFERENCE, Style, Text, elapsed};

use crate::events::Frame;

use crate::theme::Theme;
use crate::zoom::px;

/// What draws [`Node`]s, of each instance (`at`) in the tree: what's pressed in them goes to it,
/// and it has what they place.
pub trait Host: Sized + 'static {
    fn press(&mut self, at: u64, what: String, window: &mut Window, cx: &mut Context<Self>);

    /// The child it calls `id`, drawn.
    fn child(&self, at: u64, id: &str, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> AnyElement;

    fn tell_at(&mut self, at: u64, msg: tau_protocol::Msg, window: &mut Window, cx: &mut Context<Self>);

    fn focus_box(&self, at: u64, id: &str, cx: &mut Context<Self>) -> gpui::FocusHandle;

    fn scroll_box(&self, at: u64, id: &str) -> gpui::ScrollHandle;

    fn field(&self, at: u64, id: &str) -> AnyElement;

    /// What's written in its field `id`, if it has one.
    fn field_text(&self, at: u64, id: &str, cx: &Context<Self>) -> Option<String>;

    fn blocks(&self, at: u64) -> AnyElement;

    /// What's asked of the user, drawn where the root's `Node::Questions` is.
    fn questions(&self, at: u64, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> AnyElement;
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
}

impl Place {
    pub fn new(at: u64, slot: u64, growing: bool) -> Self {
        Self { at, slot, typeset: 0, pressed: 0, growing, in_row: false }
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
        Node::Text(text) => draw_text(text, place, theme),
        Node::Rich(rich) => {
            let shown = crate::draw::rich(rich, place.pressed(), theme, presser(place.at, cx));
            crate::style::styled(placed(gpui::div(), &rich.style, place.in_row), &rich.style, theme).child(shown).into_any_element()
        }
        Node::Image(image) => crate::style::styled(placed(crate::draw::image(image, cx), &image.style, place.in_row), &image.style, theme).into_any_element(),
        Node::Canvas(canvas) => draw_canvas(host, canvas, place, theme, cx),
        Node::Clock { since } => gpui::div().child(elapsed(now().saturating_sub(*since), false)).into_any_element(),
        Node::Typst { source, whole: false } => {
            // A reply, typeset: as much as is, then what's come since as it is, and if it
            // didn't compile, its source and why.
            let (name, id) = place.typeset();
            let blocks = crate::typeset::reply(&name, source, place.growing, width, window.scale_factor(), crate::zoom::get(), theme);
            let (press, ask) = (presser(place.at, cx), asker(place.at, cx));
            let pieces = blocks
                .into_iter()
                .enumerate()
                .map(|(i, shown)| render_shown(id + i as u64, shown, theme.foreground, theme, Some(press.clone()), Some(ask.clone())));
            gpui::div().flex().flex_col().gap(px(5.)).children(pieces).into_any_element()
        }
        Node::Typst { source, whole: true } => {
            let (name, id) = place.typeset();
            let shown = crate::typeset::whole(&name, source, width, window, theme);
            gpui::div().child(render_shown(id, shown, theme.foreground, theme, Some(presser(place.at, cx)), Some(asker(place.at, cx)))).into_any_element()
        }
        Node::Pdf { path, page } => {
            let (name, _) = place.typeset();
            draw_pdf(&name, path, *page, width, window, theme)
        }
        Node::Preview { field, root } => {
            let (name, _) = place.typeset();
            let source = host.field_text(place.at, field, cx).unwrap_or_default();
            draw_preview(&name, &source, root.as_deref(), width, window, theme)
        }
        Node::Field { id, .. } => host.field(place.at, id),
        Node::Editor(look) => host.field(place.at, &look.id),
        Node::Child { id } => host.child(place.at, id, theme, window, cx),
        Node::Blocks { .. } => host.blocks(place.at),
        Node::Questions => host.questions(place.at, theme, window, cx),
        Node::Graph(graph) => crate::graph::sized(graph, place.at, theme, cx),
    }
}

fn draw_div<V: Host>(host: &V, node: &Div, place: &mut Place, width: f32, theme: &Theme, window: &Window, cx: &mut Context<V>) -> AnyElement {
    let raised = node.style.raised == Some(true);
    let drawn = draw_box(host, node, place, width, theme, window, cx);
    match raised {
        true => gpui::deferred(Kept { child: drawn, id: node.id.clone().map(|id| format!("{}:{id}", place.at)) }).with_priority(1).into_any_element(),
        false => drawn,
    }
}

thread_local! {
    /// Where the blocks shown are seen, as last drawn: what's raised over them is kept inside it.
    static SEEN: std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>> = const { std::cell::Cell::new(None) };
    /// How far each raised box with an id was moved up, and how tall it was then: kept, so it
    /// stays put as it's scrolled, till it grows past the view.
    static MOVED: std::cell::RefCell<std::collections::HashMap<String, (gpui::Pixels, gpui::Pixels)>> = std::cell::RefCell::new(std::collections::HashMap::new());
    /// How many children each box that scrolls to its latest had, as last drawn.
    static LATEST: std::cell::RefCell<std::collections::HashMap<(u64, String), usize>> = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Where the blocks shown are seen, for what's raised over them.
pub fn seen(bounds: gpui::Bounds<gpui::Pixels>) {
    SEEN.with(|seen| seen.set(Some(bounds)));
}

/// What's raised, moved up as far as it takes to be seen whole (over what's above it, if need
/// be) rather than run off the bottom of the view: once, where it has an id, and again only if
/// it grows past the view.
struct Kept {
    child: AnyElement,
    id: Option<String>,
}

impl gpui::Element for Kept {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> (gpui::LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        let margin = crate::zoom::px(8.);
        let fitted = || {
            SEEN.with(|seen| seen.get()).map_or(gpui::px(0.), |seen| {
                let over = bounds.bottom() - (seen.bottom() - margin);
                let room = bounds.top() - (seen.top() + margin);
                over.min(room).max(gpui::px(0.))
            })
        };
        let shift = match &self.id {
            None => fitted(),
            Some(id) => MOVED.with(|moved| {
                let mut moved = moved.borrow_mut();
                let tall = bounds.size.height;
                let shift = match moved.get(id) {
                    Some((shift, was)) if *was >= tall - gpui::px(1.) => *shift,
                    Some((shift, _)) => fitted().max(*shift),
                    None => fitted(),
                };
                if moved.len() > 256 {
                    moved.clear();
                }
                moved.insert(id.clone(), (shift, tall));
                shift
            }),
        };
        window.with_element_offset(gpui::point(gpui::px(0.), -shift), |window| {
            self.child.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: gpui::Bounds<gpui::Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        self.child.paint(window, cx);
    }
}

fn draw_box<V: Host>(host: &V, node: &Div, place: &mut Place, width: f32, theme: &Theme, window: &Window, cx: &mut Context<V>) -> AnyElement {
    let style = &node.style;
    let width = box_width(style, width);
    let inner = width - across(style, width);
    let flow: Vec<&Node> = node.children.iter().filter(|child| !floats(child)).collect();
    let share = shared(style, &flow, inner);
    let row = style.row();
    let in_row = std::mem::replace(&mut place.in_row, row);
    let drawn: Vec<AnyElement> = node
        .children
        .iter()
        .map(|child| {
            let child_width = if floats(child) { width } else { child_width(style, child, inner, share) };
            let drawn = draw(host, child, place, child_width, theme, window, cx);
            match child {
                Node::Div(_) | Node::Text(_) | Node::Rich(_) | Node::Image(_) | Node::Canvas(_) => drawn,
                _ if !row => drawn,
                child if child.grows() => gpui::div().flex_1().min_w_0().flex().flex_col().child(drawn).into_any_element(),
                _ => gpui::div().flex_none().child(drawn).into_any_element(),
            }
        })
        .collect();
    place.in_row = in_row;
    let holds_floats = node.children.iter().any(floats);
    let bottom = style.overflow_y == Some(Overflow::Bottom);
    let latest = style.overflow_y == Some(Overflow::Latest);
    let scrolls = [style.overflow_x, style.overflow_y].contains(&Some(Overflow::Scroll)) || bottom || latest;
    let stateful = node.press.is_some() || node.active.is_some() || node.id.is_some() || !node.on.is_empty() || scrolls;
    let key = match (&node.id, stateful) {
        (Some(id), _) => id.clone(),
        (None, true) => format!("#{}", place.pressed()),
        (None, false) => String::new(),
    };
    let layered = crate::events::listening(&node.on, None);
    let base = placed(gpui::div().flex().flex_col(), style, in_row)
        .when((holds_floats || layered) && !style.floats(), |d| d.relative())
        .when(style.floats(), |d| d.occlude())
        .when(node.press.is_some(), |d| d.cursor_pointer());
    let boxed = crate::style::styled(base, style, theme).when_some(node.hover.as_deref(), |d, hover| d.hover(|r| crate::style::styled(r, hover, theme)));
    let boxed =
        boxed.when(layered, |d| d.child(crate::events::layer(element(&key, place.slot), &node.on, None, Frame::rems(), teller(place.at, cx)))).children(drawn);
    if !stateful {
        return boxed.into_any_element();
    }
    let boxed = listened(host, boxed, &node.on, place.at, cx).id(element(&key, place.slot));
    let boxed = boxed
        .when(style.overflow_x == Some(Overflow::Scroll), |d| d.overflow_x_scroll())
        .when(style.overflow_y == Some(Overflow::Scroll) || bottom || latest, |d| d.overflow_y_scroll())
        .when(scrolls, |d| d.track_scroll(&scroll_box(host, place.at, &key, bottom, latest.then_some(node.children.len()))))
        .when_some(node.active.as_deref(), |d, active| d.active(|r| crate::style::styled(r, active, theme)));
    match &node.press {
        Some(press) => {
            let (press, at) = (press.clone(), place.at);
            boxed
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.press(at, press.clone(), window, cx)
                }))
                .into_any_element()
        }
        None => boxed.into_any_element(),
    }
}

fn draw_canvas<V: Host>(host: &V, canvas: &Canvas, place: &mut Place, theme: &Theme, cx: &mut Context<V>) -> AnyElement {
    let sized = placed(gpui::div(), &canvas.style, place.in_row).relative().when_some(canvas.aspect(), |d, aspect| d.w_full().aspect_ratio(aspect));
    let painted = crate::style::styled(sized, &canvas.style, theme).child(crate::draw::canvas_of(canvas, theme));
    if !crate::events::listening(&canvas.on, canvas.press.as_ref()) && canvas.on.is_empty() {
        return painted.into_any_element();
    }
    let key = format!("#{}", place.pressed());
    let frame = Frame { view: canvas.view, unit: crate::zoom::get() };
    let layer = crate::events::layer(element(&key, place.slot), &canvas.on, canvas.press.clone(), frame, teller(place.at, cx));
    listened(host, painted.child(layer), &canvas.on, place.at, cx).into_any_element()
}

fn scroll_box<V: Host>(host: &V, at: u64, key: &str, bottom: bool, latest: Option<usize>) -> gpui::ScrollHandle {
    let handle = host.scroll_box(at, key);
    if bottom && handle.offset().y <= -handle.max_offset().y + gpui::px(2.) {
        handle.scroll_to_bottom();
    }
    if let Some(count) = latest {
        let had = LATEST.with(|seen| {
            let mut seen = seen.borrow_mut();
            if seen.len() > 256 {
                seen.clear();
            }
            seen.insert((at, key.to_string()), count)
        });
        if count > 0 && had.is_none_or(|had| count > had) {
            handle.scroll_to_top_of_item(count - 1);
        }
    }
    handle
}

fn element(key: &str, slot: u64) -> gpui::ElementId {
    gpui::ElementId::NamedInteger(key.to_string().into(), slot)
}

fn teller<V: Host>(at: u64, cx: &mut Context<V>) -> crate::events::Tell {
    let host = cx.entity().downgrade();
    std::rc::Rc::new(move |msg, window, cx| {
        host.update(cx, |host, cx| host.tell_at(at, msg, window, cx)).ok();
    })
}

fn listened<V: Host>(host: &V, d: gpui::Div, on: &On, at: u64, cx: &mut Context<V>) -> gpui::Div {
    let d = match &on.keys {
        Some(tag) => {
            let tag = tag.clone();
            let handle = host.focus_box(at, &tag, cx);
            let own = handle.clone();
            d.track_focus(&handle).on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                let Some(key) = crate::events::key(&event.keystroke).filter(|_| own.is_focused(window)) else { return };
                cx.stop_propagation();
                this.tell_at(at, tau_protocol::Msg::Key { field: Some(tag.clone()), key }, window, cx);
            }))
        }
        None => d,
    };
    match &on.drop {
        Some(tag) => {
            let tag = tag.clone();
            d.on_drop(cx.listener(move |this, dropped: &gpui::ExternalPaths, window, cx| {
                cx.stop_propagation();
                let paths = dropped.paths().iter().map(|path| path.to_string_lossy().into_owned()).collect();
                this.tell_at(at, tau_protocol::Msg::Dropped { tag: tag.clone(), paths }, window, cx);
            }))
        }
        None => d,
    }
}

fn draw_text(text: &Text, place: &Place, theme: &Theme) -> AnyElement {
    crate::style::styled(placed(gpui::div(), &text.style, place.in_row), &text.style, theme).child(text.text.clone()).into_any_element()
}

fn placed<E: Styled>(d: E, style: &Style, in_row: bool) -> E {
    match (style.grows(), in_row) {
        (true, _) => d.flex_1().min_w_0().min_h_0(),
        (false, true) => d.flex_none(),
        (false, false) => d,
    }
}

fn floats(node: &Node) -> bool {
    matches!(node, Node::Div(div) if div.style.floats())
}

fn box_width(style: &Style, width: f32) -> f32 {
    let fixed = style.shrink == Some(0.);
    let set = style.width.and_then(|set| crate::style::pixels(set, width)).map_or(width, |set| if fixed { set } else { set.min(width) });
    style.max_width.and_then(|most| crate::style::pixels(most, width)).map_or(set, |most| set.min(most))
}

fn across(style: &Style, width: f32) -> f32 {
    let side = |length: Option<Length>| length.and_then(|length| crate::style::pixels(length, width)).unwrap_or_default();
    side(style.padding.left) + side(style.padding.right)
}

fn shares(child: &Node) -> bool {
    child.grows() && !matches!(child, Node::Div(div) if div.style.fixed_width().is_some())
}

fn shared(style: &Style, flow: &[&Node], inner: f32) -> f32 {
    if !style.row() {
        return inner;
    }
    let zoom = crate::zoom::get();
    let gap = style.gap.and_then(|gap| crate::style::pixels(gap, inner)).unwrap_or_default();
    let gaps = gap * flow.len().saturating_sub(1) as f32;
    let growing = flow.iter().filter(|child| shares(child)).count().max(1) as f32;
    (inner - flow.iter().map(|child| reserved(child)).sum::<f32>() * zoom - gaps) / growing
}

fn child_width(style: &Style, child: &Node, inner: f32, share: f32) -> f32 {
    if style.row() && !shares(child) { inner } else { share }
}

pub fn blocks_width(node: &Node, width: f32) -> Option<f32> {
    match node {
        Node::Blocks { .. } => Some(width),
        Node::Div(div) => {
            let width = box_width(&div.style, width);
            let inner = width - across(&div.style, width);
            let flow: Vec<&Node> = div.children.iter().filter(|child| !floats(child)).collect();
            let share = shared(&div.style, &flow, inner);
            flow.iter().find_map(|child| blocks_width(child, child_width(&div.style, child, inner, share)))
        }
        _ => None,
    }
}

pub fn reserved(node: &Node) -> f32 {
    match node {
        Node::Div(div) => div.style.fixed_width().unwrap_or_default(),
        Node::Text(text) => match text.style.fixed_width() {
            Some(width) => width,
            None if text.style.grows() => 0.,
            None => {
                let size = text.style.size.and_then(Length::pixels).unwrap_or(REFERENCE);
                text.text.chars().count() as f32 * FIGURE * size / REFERENCE
            }
        },
        Node::Rich(rich) => match rich.style.fixed_width() {
            Some(width) => width,
            None if rich.style.grows() => 0.,
            None => {
                let size = rich.style.size.and_then(Length::pixels).unwrap_or(REFERENCE);
                rich.text().chars().count() as f32 * FIGURE * size / REFERENCE
            }
        },
        Node::Image(image) => image.style.fixed_width().unwrap_or_default(),
        Node::Canvas(canvas) => canvas.style.fixed_width().unwrap_or_default(),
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

/// What instance `at` is asked, of what's under the mouse in its typeset blocks.
fn asker<V: Host>(at: u64, cx: &mut Context<V>) -> crate::pick::Ask {
    let host = cx.entity().downgrade();
    std::rc::Rc::new(move |msg, window, cx| {
        host.update(cx, |host, cx| host.tell_at(at, msg, window, cx)).ok();
    })
}

/// A typeset block, selectable as block `id`; until it's typeset, its text in `color`.
/// A PDF's page drawn at the size of the steps of √2 just above `width`, so zooming within
/// one isn't drawn again, and scaled to fill its box: what was drawn last shows until the new
/// size is.
fn draw_pdf(name: &str, path: &str, page: u32, width: f32, window: &Window, theme: &Theme) -> AnyElement {
    let drawn = pdf_width(width, window.scale_factor());
    let path = path.replace('\\', "\\\\").replace('"', "\\\"");
    let source = format!("#set page(margin: 0pt)\n#block(fill: white, image(\"{path}\", page: {page}, width: 100%))");
    let strips = match crate::typeset::whole(name, &source, drawn, window, theme) {
        crate::typeset::Shown::Page(shown) => {
            let total = shown.height.max(1.);
            let strips = shown.images.iter().filter_map(|(image, height)| Some(img(crate::typeset::image(image)?).w_full().h(gpui::relative(height / total))));
            strips.collect::<Vec<_>>()
        }
        _ => vec![],
    };
    div().size_full().flex().flex_col().children(strips).into_any_element()
}

/// A Typst document's pages, one under another, each `width` wide; why the newest version
/// doesn't compile, under them.
fn draw_preview(name: &str, source: &str, root: Option<&str>, width: f32, window: &Window, theme: &Theme) -> AnyElement {
    let preview = tau_typeset::preview(name, source, root, width, window.scale_factor());
    let pages = preview.pages.iter().map(|page| {
        let total = page.height.max(1.);
        let strips = page.images.iter().filter_map(|(image, height)| Some(img(crate::typeset::image(image)?).w_full().h(gpui::relative(height / total))));
        div().w(px(width)).h(px(page.height * width / page.width.max(1.))).flex().flex_col().bg(gpui::white()).shadow_md().children(strips.collect::<Vec<_>>())
    });
    let failed = preview.failed.map(|why| div().text_color(theme.danger).whitespace_normal().child(why));
    let empty = (preview.pages.is_empty() && preview.waiting).then(|| div().text_color(theme.muted_foreground).child("Typesetting…"));
    div().flex().flex_col().gap(px(16.)).children(failed).children(empty).children(pages).into_any_element()
}

/// How wide a PDF's page `width` wide is drawn: the step of √2 (in the screen's pixels) at
/// or above it, at most 4800 pixels.
fn pdf_width(width: f32, scale: f32) -> f32 {
    let need = (width * scale).max(64.);
    2f32.powf((need.log2() * 2.).ceil() / 2.).min(4800.) / scale
}

pub fn render_shown(
    id: u64,
    shown: crate::typeset::Shown,
    color: Hsla,
    theme: &Theme,
    press: Option<crate::pick::Press>,
    ask: Option<crate::pick::Ask>,
) -> AnyElement {
    match shown {
        crate::typeset::Shown::Page(page) => div()
            .relative()
            .flex_none()
            .w(gpui::px(page.width))
            .h(gpui::px(page.height))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .children(page.images.iter().filter_map(|(image, height)| Some(img(crate::typeset::image(image)?).w_full().h(gpui::px(*height))))),
            )
            .child(crate::pick::overlay(id, page.glyphs, page.links, theme.link.opacity(0.35), press, ask))
            .into_any_element(),
        crate::typeset::Shown::Plain(text) => div().whitespace_normal().text_color(color).child(text).into_any_element(),
        crate::typeset::Shown::Waiting(text) => div().whitespace_normal().opacity(0.).child(text).into_any_element(),
        crate::typeset::Shown::Failed(text, why) => div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div().font_family(theme.mono_font.clone()).text_size(px(f32::from(tau_protocol::size::SMALL))).text_color(theme.muted_foreground).child(text),
            )
            .child(div().text_size(px(f32::from(tau_protocol::size::SMALL))).text_color(theme.danger).child(format!("Couldn't typeset this: {why}")))
            .into_any_element(),
    }
}

#[cfg(test)]
mod pdf_tests {
    use super::pdf_width;

    #[test]
    fn a_pdf_page_is_drawn_at_steps_at_least_as_wide_as_it_is() {
        let at = |width: f32| pdf_width(width, 2.);
        assert!(at(1000.) >= 1000. && at(1000.) < 1000. * 1.42);
        assert_eq!(at(1100.), at(1400.), "zoomed a little, it's not drawn again");
        assert!(at(1500.) > at(1000.));
        assert_eq!(at(5000.), 2400., "at most 4800 pixels");
    }
}
