//! The window: the tree of instances ([`Tree`]), drawn. The tree has what each plugin says it
//! is, and makes the world match it; this is what's on screen of each: what its `ui` lays out,
//! the blocks it shows (scrolled, typeset, selectable), the fields it's typed in, and the
//! instances it places, drawn within it. What happens on screen, the tree's told; what the
//! tree hands out for the screen (its [`Out`]s), done here.
//!
//! One entity, [`Tau`], draws them all: what's on screen of each instance is its [`Screen`],
//! kept by its id. The root's is the window's: the manager's, with the window's keys (⌘T, ⌘W,
//! ⌘P, ⌃Tab).
//!
//! Files dropped on an instance go into its first field, as paths. Shift held, what's selected
//! goes there too.
//!
//! Its parts: what the tree hands out, done (`outs`), the fields (`fields`), and the blocks
//! (`blocks`).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use gpui::{
    AnyElement, App, Context, FocusHandle, Focusable as _, KeyBinding, KeyDownEvent, ModifiersChangedEvent, ScrollHandle, Window, actions, div, prelude::*,
};
use tau_host::tree::{Id, Tree};
use tau_protocol::{BlockId, Color, Key, Msg, Node, Scroll, div as boxed, text};

mod blocks;
mod fields;
mod outs;
use outs::Changed;
#[cfg(test)]
mod tests;

use fields::Field;

use crate::nodes::{Host, Place, draw};
use crate::theme::{Theme, theme};
use crate::ui::text_field::{Cancel, Down, FastDown, FastUp, Submit, Up};
use crate::zoom::px;

actions!(surface, [Stop, CopySelected]);

#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = surface, no_json)]
pub struct Shortcut {
    pub keys: String,
}

static TAKEN: std::sync::Mutex<Vec<(String, gpui::Keystroke)>> = std::sync::Mutex::new(vec![]);

pub fn bind_keys(cx: &mut App, shortcuts: &[String]) {
    let ctx = Some("Surface");
    cx.bind_keys([KeyBinding::new("escape", Stop, ctx), KeyBinding::new("cmd-c", CopySelected, ctx)]);
    let own = tau_host::tree::manager::keys().map(str::to_string);
    let mut all: Vec<String> = own.chain(shortcuts.iter().cloned()).collect();
    all.sort();
    all.dedup();
    let os = cx.platform_info().os;
    let taken: Vec<(String, gpui::Keystroke)> = all.iter().filter_map(|keys| Some((keys.clone(), gpui::Keystroke::parse_with_os(keys, os).ok()?))).collect();
    let bindings: Vec<KeyBinding> = taken.iter().filter_map(|(keys, _)| binding(keys, Shortcut { keys: keys.clone() }, None, cx)).collect();
    cx.bind_keys(bindings);
    *TAKEN.lock().unwrap_or_else(|e| e.into_inner()) = taken;
}

/// `keys` bound to `action` where `context` is, if they're keys.
pub fn binding<A: gpui::Action>(keys: &str, action: A, context: Option<&str>, cx: &App) -> Option<KeyBinding> {
    let context = context.map(|context| gpui::KeyBindingContextPredicate::parse(context).map(Rc::new)).transpose().ok()?;
    KeyBinding::load(keys, Box::new(action), context, false, None, cx).ok()
}

pub fn taken(pressed: &gpui::Keystroke) -> Option<String> {
    let taken = TAKEN.lock().unwrap_or_else(|e| e.into_inner());
    taken.iter().find(|(_, key)| key.modifiers == pressed.modifiers && key.key.eq_ignore_ascii_case(&pressed.key)).map(|(keys, _)| keys.clone())
}

pub fn intercept(cx: &mut App) {
    cx.intercept_keystrokes(|event, window, cx| {
        let Some(keys) = taken(&event.keystroke) else { return };
        let Some(Some(root)) = window.root::<Tau>() else { return };
        root.update(cx, |root, cx| root.shortcut(keys, window, cx));
        cx.stop_propagation();
    })
    .detach();
    cx.on_action(|shortcut: &Shortcut, cx| {
        let keys = shortcut.keys.clone();
        cx.defer(move |cx| {
            let Some(handle) = cx.active_window().or_else(|| cx.windows().first().copied()) else { return };
            handle
                .update(cx, |_, window, cx| {
                    if let Some(Some(root)) = window.root::<Tau>() {
                        root.update(cx, |root, cx| root.shortcut(keys, window, cx));
                    }
                })
                .ok();
        });
    });
}

/// What's on screen of an instance.
pub(crate) struct Screen {
    /// What what's typeset and selected in it is known by.
    slot: u64,
    /// Its blocks', by block.
    slots: HashMap<BlockId, u64>,
    /// It has the keys when none of its fields does.
    keys: FocusHandle,
    fields: BTreeMap<String, Field>,
    /// Its fields in the order they were focused: the last takes what's typed.
    focus_order: Vec<String>,
    /// Its `ui`, as its fields were made for it.
    laid: Option<Node>,
    /// What's been typed in its fields that its plugin hasn't answered yet: what told it, the
    /// field, and in an editor, what changed.
    unanswered: Vec<(u64, String, Option<Changed>)>,
    scroll: ScrollHandle,
    transcript: crate::transcript::Layout,
    /// Kept at the end, as what was opened is typeset.
    pinned: bool,
    /// Going to the end this frame: where the view was isn't held.
    ending: bool,
    reveal: Option<(BlockId, f32)>,
    drawn_blocks: RefCell<Option<AnyElement>>,
    boxes: RefCell<HashMap<String, FocusHandle>>,
    /// The box last asked to take what's typed: given it whenever no field has it.
    keys_to: Option<String>,
    scrolls: RefCell<HashMap<String, ScrollHandle>>,
    /// When its blocks were last scrolled, and where they last came to rest, as told.
    moved: Option<Instant>,
    rested: Option<(BlockId, f32)>,
}

impl Screen {
    fn new(keys: FocusHandle, pinned: bool) -> Self {
        Self {
            slot: crate::nodes::next_slot(),
            slots: HashMap::new(),
            keys,
            fields: BTreeMap::new(),
            focus_order: vec![],
            laid: None,
            unanswered: vec![],
            scroll: ScrollHandle::new(),
            transcript: Default::default(),
            pinned,
            ending: false,
            reveal: None,
            drawn_blocks: RefCell::default(),
            boxes: RefCell::default(),
            keys_to: None,
            moved: None,
            rested: None,
            scrolls: RefCell::default(),
        }
    }

    fn scroll_by(&mut self, by: gpui::Pixels) {
        self.pinned = false;
        let mut offset = self.scroll.offset();
        offset.y = (offset.y + by).max(-self.scroll.max_offset().y).min(px(0.));
        self.scroll.set_offset(offset);
    }

    fn scroll_to(&mut self, to: Scroll) {
        let page = self.scroll.bounds().size.height * 0.5;
        match to {
            Scroll::Up => self.scroll_by(px(60.)),
            Scroll::Down => self.scroll_by(-px(60.)),
            Scroll::PageUp => self.scroll_by(page),
            Scroll::PageDown => self.scroll_by(-page),
            Scroll::Top => {
                self.pinned = false;
                self.scroll.set_offset(gpui::point(px(0.), px(0.)));
            }
            Scroll::End => {
                self.scroll.scroll_to_bottom();
                self.ending = true;
            }
        }
    }

    fn scroll_in(&self, id: &str, to: Scroll) {
        let handle = self.scrolls.borrow().get(id).cloned().unwrap_or_default();
        let page = handle.bounds().size.height * 0.5;
        let by = |by: gpui::Pixels| {
            let mut offset = handle.offset();
            offset.y = (offset.y + by).max(-handle.max_offset().y).min(px(0.));
            handle.set_offset(offset);
        };
        match to {
            Scroll::Up => by(px(60.)),
            Scroll::Down => by(-px(60.)),
            Scroll::PageUp => by(page),
            Scroll::PageDown => by(-page),
            Scroll::Top => handle.set_offset(gpui::point(px(0.), px(0.))),
            Scroll::End => handle.scroll_to_bottom(),
        }
    }
}

pub struct Tau {
    tree: Tree,
    screens: HashMap<Id, Screen>,
    /// Since another session was shown: a scroll's momentum from before isn't the new one's, so
    /// the scrolling's dropped till a new scroll starts, or it stops.
    settling: Rc<Cell<Option<Instant>>>,
    /// A shortcut was pressed with ⌃ or ⌥ held (⌥Tab): letting go of them is what picks.
    switching: bool,
    watching: bool,
}

impl Tau {
    /// Tau's window: the manager at the root.
    pub fn window(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (wake, woken) = futures::channel::mpsc::unbounded::<()>();
        let tree = Tree::window(move || drop(wake.unbounded_send(())));
        let mut this = Self::with(tree, woken, window, cx);
        cx.on_app_quit(|this, _| {
            this.tree.stop();
            async {}
        })
        .detach();
        cx.on_release(|this, _| this.tree.stop()).detach();
        // Plugins' files are looked at now and then: what's been rebuilt is taken up once it's idle.
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let checked = this.update_in(cx, |this: &mut Self, window, cx| {
                    this.tree.check_plugins();
                    this.flush(window, cx);
                });
                if checked.is_err() {
                    break;
                }
            }
        })
        .detach();
        // The clocks (a turn's, and a running tool's) go on while a turn runs.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                let ticked = this.update(cx, |this: &mut Self, cx| {
                    if this.tree.working() {
                        cx.notify();
                    }
                });
                if ticked.is_err() {
                    break;
                }
            }
        })
        .detach();
        this.flush(window, cx);
        this
    }

    /// `tree` drawn: what comes to its inbox is pumped when `woken`.
    pub fn with(tree: Tree, mut woken: futures::channel::mpsc::UnboundedReceiver<()>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.spawn_in(window, async move |this, cx| {
            while woken.next().await.is_some() {
                while woken.try_recv().is_ok() {}
                let pumped = this.update_in(cx, |this: &mut Self, window, cx| {
                    this.tree.pump();
                    this.flush(window, cx);
                });
                if pumped.is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.intercept_keystrokes(|_, _, cx| crate::pick::keyed(cx)).detach();
        Self { tree, screens: HashMap::new(), settling: Default::default(), switching: false, watching: false }
    }

    /// What's on screen of it: made, if it's not yet.
    fn screen(&mut self, at: Id, cx: &mut Context<Self>) -> &mut Screen {
        let pinned = self.tree.get(at).is_some_and(|instance| instance.resumed());
        self.screens.entry(at).or_insert_with(|| Screen::new(cx.focus_handle(), pinned))
    }

    /// It's told what happened on screen, and what comes of it is done.
    pub(crate) fn tell(&mut self, at: Id, msg: Msg, window: &mut Window, cx: &mut Context<Self>) {
        self.send(at, msg, cx);
        self.flush(window, cx);
    }

    /// It's told: what's typed is kept till it's answered.
    fn send(&mut self, at: Id, msg: Msg, cx: &mut Context<Self>) {
        let edited = match &msg {
            Msg::Edited { field, from, to, text } => Some((field.clone(), Some(Changed { from: *from, to: *to, len: text.len() }))),
            Msg::Typed { field, .. } => Some((field.clone(), None)),
            _ => None,
        };
        let sent = self.tree.tell(at, msg);
        if let Some((field, changed)) = edited {
            // A preview of what's written is drawn anew.
            if changed.is_some() {
                cx.notify();
            }
            self.screen(at, cx).unanswered.push((sent, field, changed));
        }
    }

    fn key(&mut self, at: Id, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        let field = self.screens.get(&at).and_then(|screen| {
            let id = screen.keys_to.as_ref()?;
            screen.boxes.borrow().get(id).filter(|handle| handle.is_focused(window)).map(|_| id.clone())
        });
        self.tell(at, Msg::Key { field, key }, window, cx);
    }

    /// The one shown: its focused field takes what's typed, and its first line what's selected
    /// with shift held.
    fn show(&mut self, at: Id, window: &mut Window, cx: &mut Context<Self>) {
        // A selection is this one's blocks, no one else's.
        crate::pick::forget(cx);
        match self.focused_field(at) {
            Some(field) => field.view.focus(window, cx),
            None => self.take_keys(at, window, cx),
        }
        if let Some(field) = self.first_field(at).cloned() {
            let tau = cx.entity().downgrade();
            crate::pick::on_into_prompt(
                move |text, window, cx| {
                    field.update(cx, |field, cx| field.insert(&text, cx));
                    let handle = field.read(cx).focus_handle(cx);
                    window.focus(&handle, cx);
                    tau.update(cx, |_, cx| cx.notify()).ok();
                },
                cx,
            );
        }
        cx.notify();
    }

    /// Its keys, its own: the root's are the window's.
    fn take_keys(&self, at: Id, window: &mut Window, cx: &mut App) {
        if let Some(screen) = self.screens.get(&at).filter(|_| at != self.tree.root()) {
            let asked = screen.keys_to.as_ref().and_then(|id| screen.boxes.borrow().get(id).cloned());
            window.focus(asked.as_ref().unwrap_or(&screen.keys), cx);
        }
    }

    /// Files, put in its first field where the cursor is, as [`mention`] has them.
    fn attach(&mut self, at: Id, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.first_field(at).cloned() else { return };
        let home = std::env::home_dir().unwrap_or_else(|| "/".into());
        let text = paths.iter().map(|p| mention(p, &home)).collect::<Vec<_>>().join(" ");
        let before = field.read(cx).text().to_string();
        let gap = if before.is_empty() || before.ends_with(char::is_whitespace) { "" } else { " " };
        field.update(cx, |field, cx| field.insert(&format!("{gap}{text} "), cx));
        let handle = field.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        cx.notify();
    }

    /// Tau's strip, where the manager has it: what's asked of the user, if anything.
    fn strip(&self, width: f32, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let asked = self.tree.questions();
        let root = self.tree.root();
        let slot = self.screens.get(&root)?.slot;
        let shown = self.tree.shown();
        let from = |at: Id| (Some(at) != shown).then(|| self.tree.get(at).map(|instance| instance.description())).flatten();
        let all = boxed().gap(16).children(asked.iter().map(|asked| question(asked, from(asked.at))));
        let drawn = draw(self, &all.into(), &mut Place::new(root, slot, false), width - 32., theme, window, cx);
        (!asked.is_empty()).then(|| div().flex_none().bg(theme.surface).border_t_1().border_color(theme.border).px(px(16.)).py(px(12.)).child(drawn))
    }

    fn overlaid(&self, at: Id) -> bool {
        fn over(node: &Node) -> bool {
            match node {
                Node::Div(div) => div.style.floats() || div.children.iter().any(over),
                _ => false,
            }
        }
        self.tree.get(at).and_then(|instance| instance.ui()).is_some_and(over)
    }

    fn key_down(&mut self, at: Id, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.screens.get(&at).is_some_and(|screen| screen.keys.is_focused(window)) {
            return;
        }
        let Some(key) = crate::events::key(&event.keystroke) else { return };
        cx.stop_propagation();
        if let Key::Char(typed) = key
            && self.type_in(at, typed, window, cx)
        {
            return;
        }
        self.key(at, key, window, cx);
    }

    /// A key the manager declared; with nothing held to let go of (from the menu, say, or not
    /// ⌃Tab), let go of at once.
    fn shortcut(&mut self, keys: String, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.tree.root();
        self.key(root, Key::Shortcut(keys), window, cx);
        let held = window.modifiers();
        self.switching = held.control || held.alt;
        if !self.switching {
            self.key(root, Key::LetGo, window, cx);
        } else if !self.watching {
            self.watching = true;
            cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(40)).await;
                    let went = this.update_in(cx, |this: &mut Self, window, cx| {
                        if !this.switching {
                            this.watching = false;
                            return true;
                        }
                        if held_down(window) {
                            return false;
                        }
                        (this.switching, this.watching) = (false, false);
                        let root = this.tree.root();
                        this.key(root, Key::LetGo, window, cx);
                        true
                    });
                    if went.unwrap_or(true) {
                        break;
                    }
                }
            })
            .detach();
        }
    }

    fn modifiers_changed(&mut self, event: &ModifiersChangedEvent, window: &mut Window, cx: &mut Context<Self>) {
        crate::pick::modifiers(event.modifiers, window, cx);
        let root = self.tree.root();
        if (self.switching || self.overlaid(root)) && !event.modifiers.control && !event.modifiers.alt {
            self.switching = false;
            self.key(root, Key::LetGo, window, cx);
        }
    }

    /// Before it's drawn: a screen for each instance on it, and their blocks drawn (as they scroll, they're its to keep).
    fn prepare(&mut self, at: Id, width: f32, window: &mut Window, cx: &mut Context<Self>) {
        self.screen(at, cx);
        let Some(instance) = self.tree.get(at).filter(|instance| instance.asking().is_none()) else { return };
        let Some(ui) = instance.ui().cloned() else { return };
        let (mut placed, mut blocks) = (vec![], None);
        blocks::placed(&ui, &mut placed, &mut blocks);
        for name in placed {
            if let Some(child) = self.tree.child(at, &name) {
                self.prepare(child, width, window, cx);
            }
        }
        if let Some(empty) = blocks {
            crate::pick::frame(cx);
            let width = crate::nodes::blocks_width(&ui, width).unwrap_or(width);
            let drawn = self.draw_blocks(at, empty.cloned().as_ref(), width, window, cx);
            *self.screen(at, cx).drawn_blocks.borrow_mut() = Some(drawn);
        }
    }

    /// An instance, drawn: what its plugin lays out, or till it's allowed to run, tau's
    /// question.
    fn instance(&self, at: Id, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let base = div()
            .size_full()
            .flex()
            .flex_col()
            .text_color(theme.foreground)
            .font_family(theme.ui_font.clone())
            .text_size(px(f32::from(tau_protocol::size::BODY)));
        let Some(screen) = self.screens.get(&at) else { return base };
        let Some(instance) = self.tree.get(at) else { return base };
        let base = base
            .key_context("Surface")
            .track_focus(&screen.keys)
            .on_key_down(cx.listener(move |this, event, window, cx| this.key_down(at, event, window, cx)))
            .on_action(cx.listener(move |this, _: &Stop, window, cx| this.key(at, Key::Escape, window, cx)))
            .on_drop(cx.listener(move |this, dropped: &gpui::ExternalPaths, window, cx| this.attach(at, dropped.paths(), window, cx)));
        if let Some(plugin) = instance.asking() {
            let said = text(format!("“{}” isn't installed yet: tau asks below whether to install it.", plugin.name)).color(Color::Muted);
            let card = draw(self, &said.into(), &mut Place::new(at, screen.slot, false), 520., theme, window, cx);
            return base.items_center().justify_center().bg(theme.surface).child(div().w(px(520.)).max_w_full().child(card));
        }
        let width = f32::from(window.viewport_size().width);
        let drawn = instance.ui().map(|ui| draw(self, ui, &mut Place::new(at, screen.slot, false), width, theme, window, cx));
        base.bg(theme.background).children(drawn)
    }
}

impl Host for Tau {
    fn press(&mut self, at: Id, what: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((asker, tag, choice)) = answered(&what) {
            let installing = tag.is_none();
            self.tree.answer(asker, tag, Some(choice));
            self.flush(window, cx);
            if installing && self.tree.is_shown(asker) {
                self.show(asker, window, cx);
            }
            return;
        }
        // A drag across its text selects it: that's not a click.
        if crate::pick::selected(cx).is_some() {
            return;
        }
        if let Some(screen) = self.screens.get(&at) {
            screen.transcript.release();
        }
        self.tell(at, Msg::Pressed(what), window, cx);
    }

    fn child(&self, at: Id, id: &str, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        match self.tree.child(at, id) {
            Some(child) => div().flex_1().min_h_0().flex().flex_col().child(self.instance(child, theme, window, cx)).into_any_element(),
            None => div().flex_1().into_any_element(),
        }
    }

    fn tell_at(&mut self, at: Id, msg: Msg, window: &mut Window, cx: &mut Context<Self>) {
        self.tell(at, msg, window, cx);
    }

    fn focus_box(&self, at: Id, id: &str, cx: &mut Context<Self>) -> FocusHandle {
        match self.screens.get(&at) {
            Some(screen) => screen.boxes.borrow_mut().entry(id.to_string()).or_insert_with(|| cx.focus_handle()).clone(),
            None => cx.focus_handle(),
        }
    }

    fn scroll_box(&self, at: Id, id: &str) -> ScrollHandle {
        match self.screens.get(&at) {
            Some(screen) => screen.scrolls.borrow_mut().entry(id.to_string()).or_default().clone(),
            None => ScrollHandle::new(),
        }
    }

    fn field(&self, at: Id, id: &str) -> AnyElement {
        match self.screens.get(&at).and_then(|screen| screen.fields.get(id)) {
            Some(field) => field.view.element(),
            None => div().into_any_element(),
        }
    }

    fn field_text(&self, at: Id, id: &str, cx: &Context<Self>) -> Option<String> {
        Some(self.screens.get(&at)?.fields.get(id)?.view.text(cx).to_string())
    }

    fn blocks(&self, at: Id) -> AnyElement {
        let drawn = self.screens.get(&at).and_then(|screen| screen.drawn_blocks.borrow_mut().take());
        drawn.unwrap_or_else(|| div().flex_1().into_any_element())
    }

    fn questions(&self, at: Id, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let width = f32::from(window.viewport_size().width);
        let strip = (at == self.tree.root()).then(|| self.strip(width, theme, window, cx)).flatten();
        strip.map_or_else(|| div().into_any_element(), IntoElement::into_any_element)
    }
}

impl Render for Tau {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme(cx).clone();
        let root = self.tree.root();
        crate::zoom::apply(window);
        let width = f32::from(window.viewport_size().width);
        self.prepare(root, width, window, cx);
        let overlaid = self.overlaid(root);
        let capture = move |key: Key| {
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                if overlaid {
                    this.key(root, key.clone(), window, cx);
                    cx.stop_propagation();
                }
            }
        };
        let (up, down, fast_up, fast_down, enter, escape) =
            (capture(Key::Up), capture(Key::Down), capture(Key::FastUp), capture(Key::FastDown), capture(Key::Enter), capture(Key::Escape));
        self.instance(root, &theme, window, cx)
            .on_action(|_: &CopySelected, _, cx| {
                crate::pick::copy(cx);
            })
            .on_action(cx.listener(|this, shortcut: &Shortcut, window, cx| this.shortcut(shortcut.keys.clone(), window, cx)))
            .on_modifiers_changed(cx.listener(Self::modifiers_changed))
            .capture_action(cx.listener(move |this, _: &Up, window, cx| up(this, window, cx)))
            .capture_action(cx.listener(move |this, _: &Down, window, cx| down(this, window, cx)))
            .capture_action(cx.listener(move |this, _: &FastUp, window, cx| fast_up(this, window, cx)))
            .capture_action(cx.listener(move |this, _: &FastDown, window, cx| fast_down(this, window, cx)))
            .capture_action(cx.listener(move |this, _: &Submit, window, cx| enter(this, window, cx)))
            .capture_action(cx.listener(move |this, _: &Cancel, window, cx| escape(this, window, cx)))
            // A click anywhere drops what's selected (a click on a reply then selects anew).
            .capture_any_mouse_down(|_, window, cx| {
                if crate::pick::clear(cx) {
                    window.refresh();
                }
            })
            .child(settled(self.settling.clone()))
            .children(crate::hover::popover(&theme, window, cx))
    }
}

#[cfg(target_os = "macos")]
fn held_down(_: &Window) -> bool {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceFlagsState(state: i32) -> u64;
    }
    let flags = unsafe { CGEventSourceFlagsState(0) };
    flags & (0x40000 | 0x80000) != 0
}

#[cfg(not(target_os = "macos"))]
fn held_down(window: &Window) -> bool {
    let held = window.modifiers();
    held.control || held.alt
}

/// What drops the scrolling a session was shown in the middle of: till a new scroll starts,
/// or there's a pause.
fn settled(settling: Rc<Cell<Option<Instant>>>) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            let settling = settling.clone();
            window.on_mouse_event(move |event: &gpui::ScrollEvent, phase, _, cx| {
                let Some(since) = settling.get().filter(|_| phase == gpui::DispatchPhase::Capture) else { return };
                let now = Instant::now();
                if matches!(event.touch_phase, gpui::TouchPhase::Started) || now.duration_since(since) > Duration::from_millis(150) {
                    settling.set(None);
                } else {
                    settling.set(Some(now));
                    cx.stop_propagation();
                }
            });
        },
    )
    .absolute()
    .size_0()
}

/// A file, as a field mentions it: from home if it's in it, quoted if it has spaces.
fn mention(path: &std::path::Path, home: &std::path::Path) -> String {
    let shown = path.strip_prefix(home).ok().filter(|p| !p.as_os_str().is_empty()).unwrap_or(path).to_string_lossy().to_string();
    let shown = if path.is_dir() && !shown.ends_with('/') { format!("{shown}/") } else { shown };
    if shown.contains(char::is_whitespace) || shown.contains('\'') { format!("\"{}\"", shown.replace('"', "\\\"")) } else { shown }
}

/// A question's choice, pressed: whose question, its tag (none: tau's own, whether to install a
/// plugin), and which choice.
fn answered(pressed: &str) -> Option<(Id, Option<u64>, usize)> {
    let mut parts = pressed.strip_prefix(QUESTION)?.split(':');
    let at = parts.next()?.parse().ok()?;
    let tag = match parts.next()? {
        "-" => None,
        tag => Some(tag.parse().ok()?),
    };
    Some((at, tag, parts.next()?.parse().ok()?))
}

const QUESTION: &str = "tau-question:";

/// What's asked of the user, as tau's strip at the bottom of the window shows it: whose
/// question, if it's not the session shown's, and its choices.
fn question(asked: &tau_host::tree::Question, from: Option<String>) -> Node {
    let tag = asked.tag.map_or("-".to_string(), |tag| tag.to_string());
    let button = |n: usize, label: &str| {
        let color = if n == 0 { Color::Accent } else { Color::Muted };
        boxed().child(text(label)).press(format!("{QUESTION}{}:{tag}:{n}", asked.at)).pad(8, 3).round(3).color(color).hover(Color::User)
    };
    let buttons = boxed().row().gap(8).center().children(asked.choices.iter().enumerate().map(|(n, label)| button(n, label)));
    boxed()
        .gap(6)
        .children(from.map(|from| text(format!("From “{from}”")).color(Color::Dim).size(tau_protocol::size::SMALL)))
        .child(text(&asked.question).bold())
        .children(asked.detail.clone())
        .child(buttons)
        .into()
}
