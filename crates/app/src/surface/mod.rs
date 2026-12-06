//! A surface: a plugin, on screen. What's on it, and how it's put together, is its plugin's
//! to say ([`Effect::Layout`]): tau draws that, and hosts what it places: the blocks it
//! shows (scrolled, typeset, selectable), the fields it's typed in, and other surfaces.
//! It runs the plugin's agents, saves what it gives, and tells it what happens.
//!
//! Each surface's plugin instance is owned by the one that started it, and runs on a thread
//! of its own. It may message only its owner and those it owns, and do beyond itself only
//! what it's been granted ([`Grant`]): by its owner, who has it too. Closed, all it owns
//! closes with it; saved, it's saved with what it owns.
//!
//! The window is a surface of tau's manager (`manager`), the root, which has every grant: the
//! surfaces it places are the sessions, those it owns and those their owners present. It has
//! the window's keys (⌘T, ⌘W, ⌘P, ⌃Tab).
//!
//! Files dropped on a surface go into its first field, as paths. Shift held, what's selected
//! goes there too.
//!
//! Its parts: telling its plugin what happens and doing what it asks (`plugin`), what it may do
//! beyond itself (`powers`), its fields (`fields`), the instances it owns (`tree`), saving and
//! reloading it (`saving`), its blocks (`blocks`), and what the inspector sees (`inspect`).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use futures::StreamExt as _;
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, KeyBinding, KeyDownEvent, ModifiersChangedEvent, ScrollHandle, Subscription, WeakEntity, Window,
    actions, div, prelude::*,
};
use serde_json::Value;
use tau_host::host::{Host as Agents, Incoming};
use tau_host::jobs;
use tau_host::sandboxed::Available;
use tau_host::session::Store;
use tau_protocol::{
    Command, Effect, Event, Fill, Frame, Grant, Heard, Key, Listed, Mark, Message, Node, Open, Peer, Pick, Plugin, Round, Scroll, Target, Text, Tone, When,
};

mod blocks;
mod fields;
mod inspect;
mod plugin;
mod powers;
mod saving;
#[cfg(test)]
mod tests;
mod tree;
mod watching;

use blocks::*;
use fields::*;
use plugin::*;
use powers::*;
use saving::*;
use tree::*;

use crate::nodes::{Host, Place, draw};
use crate::running::{Answer, Runner};
use crate::theme::theme;
use crate::ui::editor::{Editor, EditorEvent};
use crate::ui::text_field::{Cancel, Down, FastDown, FastUp, Submit, TextField, TextFieldEvent, Up};
use crate::zoom::px;

actions!(surface, [Stop, CopySelected]);

#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = surface, no_json)]
pub struct Shortcut {
    pub keys: String,
}

pub(crate) fn store() -> Option<Store> {
    if cfg!(test) {
        return Some(Store::under(std::env::temp_dir().join(format!("tau-test-sessions-{}", std::process::id()))));
    }
    Store::new()
}

fn agent_child_conversation(session: &Value) -> Value {
    let store = store();
    session["children"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|child| store.as_ref()?.load(child["session"].as_u64()?).ok())
        .find(|child| child["plugin"] == "agent" && !child["agent"].is_null())
        .map(|child| child["agent"].clone())
        .unwrap_or_default()
}

static TAKEN: std::sync::Mutex<Vec<(String, gpui::Keystroke)>> = std::sync::Mutex::new(vec![]);

pub fn bind_keys(cx: &mut App, shortcuts: &[String]) {
    let ctx = Some("Surface");
    cx.bind_keys([KeyBinding::new("escape", Stop, ctx), KeyBinding::new("cmd-c", CopySelected, ctx)]);
    let own = crate::manager::KEYS.iter().map(|(keys, _)| keys.to_string());
    let mut all: Vec<String> = own.chain(shortcuts.iter().cloned()).collect();
    all.sort();
    all.dedup();
    let taken: Vec<(String, gpui::Keystroke)> = all.iter().filter_map(|keys| Some((keys.clone(), gpui::Keystroke::parse(keys).ok()?))).collect();
    cx.bind_keys(taken.iter().map(|(keys, _)| KeyBinding::new(keys, Shortcut { keys: keys.clone() }, None)));
    *TAKEN.lock().unwrap_or_else(|e| e.into_inner()) = taken;
}

pub fn taken(pressed: &gpui::Keystroke) -> Option<String> {
    let taken = TAKEN.lock().unwrap_or_else(|e| e.into_inner());
    taken.iter().find(|(_, key)| key.modifiers == pressed.modifiers && key.key.eq_ignore_ascii_case(&pressed.key)).map(|(keys, _)| keys.clone())
}

pub fn intercept(cx: &mut App) {
    cx.intercept_keystrokes(|event, window, cx| {
        let Some(keys) = taken(&event.keystroke) else { return };
        let Some(Some(root)) = window.root::<Surface>() else { return };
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
                    if let Some(Some(root)) = window.root::<Surface>() {
                        root.update(cx, |root, cx| root.shortcut(keys, window, cx));
                    }
                })
                .ok();
        });
    });
}

/// What a surface tells the one that owns it, or the window it's presented in.
pub enum SurfaceEvent {
    /// It's the user's move.
    Idle,
    /// A message to its owner.
    Message(Message),
    /// What the surface it's in put beside it was pressed.
    Pressed(String),
    /// One it, or one under it, owns is to be shown in the window: it, its owner, and its key there.
    Present(Entity<Surface>, WeakEntity<Surface>, u64),
    /// It's being closed: the window drops it.
    Gone,
    /// Closed, its plugin's done what it asked for as it was, and so have those it owned.
    Closed,
    /// It's been saved for the first time: its owner's saved with it in.
    Stored,
}

impl EventEmitter<SurfaceEvent> for Surface {}

struct Block {
    id: u64,
    node: Node,
    growing: bool,
    slot: u64,
}

pub struct Surface {
    plugin: Runner,
    /// What its plugin last saved.
    saved: Option<String>,
    /// The window's, opened: it starts a chat if its plugin doesn't start a session.
    starting: bool,
    /// Changes typed in its fields that its plugin hasn't answered yet: what it asks for in
    /// them is moved past these. The event that told it, the field, and what changed in an
    /// editor (a line's changes are told whole).
    unanswered: Vec<(u64, String, Option<Changed>)>,
    /// It's been closed: the event that told its plugin so; and whether that's been answered.
    closed: Option<u64>,
    ended: bool,
    /// Where its plugin came from, and when its file last changed, as it was loaded.
    from: Option<Available>,
    loaded: Option<SystemTime>,
    /// Its plugin isn't allowed yet: what it's to be opened with once it is.
    asking: Option<(Available, Option<String>)>,
    agents: Agents,
    layout: Option<Node>,
    blocks: Vec<Block>,
    scroll: ScrollHandle,
    transcript: crate::transcript::Layout,
    /// Kept at the end, as what was opened is typeset.
    pinned: bool,
    /// What of its blocks didn't typeset, and its plugin's been told so.
    untypeset: std::collections::HashSet<(u64, String, String)>,
    /// Going to the end this frame: where the view was isn't held.
    ending: bool,
    fields: BTreeMap<String, Field>,
    /// Its fields in the order they were focused: the last takes what's typed.
    focus_order: Vec<String>,
    /// What its plugin may do beyond itself.
    grants: Vec<Grant>,
    /// Owned by another than the manager: saved with it, not resumed on its own.
    owned: bool,
    listed: bool,
    /// What the surface it's in puts where it has [`Node::Beside`].
    pub beside: Vec<Node>,
    /// Whether it's shown; and if not, whether a turn's ended unseen.
    shown: bool,
    unseen: bool,
    store: Option<Store>,
    session: Option<u64>,
    description: Option<String>,
    children: BTreeMap<u64, Child>,
    next: u64,
    /// Closed while working: kept until the turn's ended.
    closing: Vec<Child>,
    focused: Option<u64>,
    /// The surfaces in it, as its plugin was last told them.
    told: Vec<Open>,
    /// The window's: it has the window's keys.
    root: bool,
    /// The one that owns it, and its slot.
    owner: WeakEntity<Surface>,
    owner_slot: u64,
    /// The window's, since another session was shown: a scroll's momentum from before isn't
    /// the new one's, so the scrolling's dropped till a new scroll starts, or it stops.
    settling: std::rc::Rc<std::cell::Cell<Option<std::time::Instant>>>,
    slot: u64,
    drawn_blocks: RefCell<Option<AnyElement>>,
    keys: FocusHandle,
    watches: Vec<watching::Watch>,
    presence: Option<tau_protocol::Presence>,
}

impl Surface {
    /// A surface of `plugin`, with `grants`, on `model` if one's given; or `saved`, gone on with.
    pub fn new(
        plugin: Box<dyn Plugin + Send>,
        from: Option<Available>,
        grants: Vec<Grant>,
        model: Option<String>,
        saved: Option<(u64, Value)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::made(plugin, from, grants, model, saved, false, window, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn made(
        plugin: Box<dyn Plugin + Send>,
        from: Option<Available>,
        grants: Vec<Grant>,
        model: Option<String>,
        saved: Option<(u64, Value)>,
        root: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let restoring = saved.as_ref().map(|(_, session)| match &session["agent"] {
            Value::Null => agent_child_conversation(session),
            had => had.clone(),
        });
        let wanted = if saved.is_some() { None } else { model.or_else(|| std::env::var("TAU_MODEL").ok()) };
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Incoming>();
        cx.spawn_in(window, async move |this, cx| {
            while let Some(incoming) = rx.next().await {
                let mut all = vec![incoming];
                while let Ok(incoming) = rx.try_recv() {
                    all.push(incoming);
                }
                if this.update_in(cx, |this, window, cx| all.into_iter().for_each(|incoming| this.receive(incoming, window, cx))).is_err() {
                    break;
                }
            }
        })
        .detach();
        let plugin = if cfg!(test) || from.is_none() { Runner::inline(plugin) } else { Self::threaded(plugin, window, cx) };
        let mut surface = Self {
            plugin,
            saved: None,
            starting: false,
            unanswered: vec![],
            closed: None,
            ended: false,
            loaded: from.as_ref().and_then(changed),
            from: from.clone(),
            asking: None,
            agents: Agents::new(wanted, restoring, move |incoming| drop(tx.unbounded_send(incoming))),
            layout: None,
            blocks: vec![],
            scroll: ScrollHandle::new(),
            transcript: Default::default(),
            pinned: false,
            untypeset: Default::default(),
            ending: false,
            fields: BTreeMap::new(),
            focus_order: vec![],
            grants,
            owned: false,
            listed: false,
            beside: vec![],
            shown: false,
            unseen: false,
            store: store(),
            session: None,
            description: None,
            children: BTreeMap::new(),
            next: 0,
            closing: vec![],
            focused: None,
            told: vec![],
            root,
            owner: WeakEntity::new_invalid(),
            owner_slot: 0,
            settling: Default::default(),
            slot: crate::nodes::next_slot(),
            drawn_blocks: RefCell::default(),
            keys: cx.focus_handle(),
            watches: vec![],
            presence: None,
        };
        let saved = saved.map(|(id, mut saved)| {
            surface.session = Some(id);
            surface.description = saved["description"].as_str().map(str::to_string);
            surface.pinned = true;
            let saved_grants: Vec<Grant> = serde_json::from_value(saved["grants"].clone()).unwrap_or_default();
            for grant in saved_grants {
                if !surface.has(&grant) {
                    surface.grants.push(grant);
                }
            }
            let granted = saved["granted"].as_array().into_iter().flatten().filter_map(Value::as_str);
            surface.grants.extend(granted.map(|path| Grant::Files(path.into())));
            surface.owned = saved["owned"].as_bool().unwrap_or(false);
            surface.listed = saved["listed"].as_bool().unwrap_or(false);
            surface.next = saved["next"].as_u64().unwrap_or(0);
            let children: Vec<Value> = saved["children"].as_array().cloned().unwrap_or_default();
            surface.restore(&children, window, cx);
            if let Some(fields) = saved.as_object_mut() {
                for ours in ["plugin", "description", "agent", "granted", "grants", "owned", "listed", "next", "children"] {
                    fields.remove(ours);
                }
            }
            saved.to_string()
        });
        match from.filter(|plugin| !plugin.allowed()) {
            Some(plugin) => surface.asking = Some((plugin, saved)),
            None => surface.opened(saved, window, cx),
        }
        surface
    }

    /// `plugin` on a thread of its own: what it asks for is done here as it comes.
    fn threaded(plugin: Box<dyn Plugin + Send>, window: &mut Window, cx: &mut Context<Self>) -> Runner {
        let (answers, mut answered) = futures::channel::mpsc::unbounded::<Answer>();
        cx.spawn_in(window, async move |this, cx| {
            while let Some(answer) = answered.next().await {
                if this.update_in(cx, |this, window, cx| this.answered(answer, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        Runner::thread(plugin, move |answer| answers.unbounded_send(answer).is_ok())
    }

    /// The window: a surface of tau's manager, with every grant and the window's keys.
    pub fn window(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self::made(Box::new(crate::manager::Manager::default()), None, Grant::all(), None, None, true, window, cx);
        this.shown = true;
        let (finished_tx, mut finished_rx) = futures::channel::mpsc::unbounded::<jobs::Job>();
        jobs::on_finished(move |job| drop(finished_tx.unbounded_send(job.clone())));
        cx.spawn_in(window, async move |this, cx| {
            while let Some(job) = finished_rx.next().await {
                if this.update_in(cx, |this: &mut Self, window, cx| this.job_finished(&job, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        // Plugins' files are looked at now and then: what's been rebuilt is taken up once it's idle.
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this.update_in(cx, |this: &mut Self, window, cx| this.check_plugins(window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        this.reopen(window, cx);
        this.starting = true;
        let open = this.retold(cx);
        this.tell(open, window, cx);
        this
    }

    fn scroll_by(&mut self, by: gpui::Pixels) {
        self.pinned = false;
        let mut offset = self.scroll.offset();
        offset.y = (offset.y + by).max(-self.scroll.max_offset().height).min(px(0.));
        self.scroll.set_offset(offset);
    }

    /// It's the one on screen: its focused field takes what's typed, and its first line what's
    /// selected with shift held.
    pub fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.shown, self.unseen) = (true, false);
        // A selection is this surface's blocks, no one else's.
        crate::pick::forget();
        match self.focused_field() {
            Some(field) => field.view.focus(window, cx),
            None => self.take_keys(window),
        }
        if let Some(field) = self.first_field().cloned() {
            let surface = cx.entity().downgrade();
            crate::pick::on_into_prompt(move |text, window, cx| {
                field.update(cx, |field, cx| field.insert(&text, cx));
                field.read(cx).focus(window);
                surface.update(cx, |_, cx| cx.notify()).ok();
            });
        }
        cx.notify();
    }

    pub fn hide(&mut self) {
        self.shown = false;
    }

    /// What it's listed as: as it's been described, or till then "New session".
    pub fn description(&self) -> String {
        self.description.clone().unwrap_or_else(|| "New session".into())
    }

    /// Its agent's model, or that of the first it owns that has one.
    pub fn model(&self, cx: &App) -> String {
        match self.agents.model() {
            "" => self.owned_views().find_map(|child| Some(child.read(cx).model(cx)).filter(|m| !m.is_empty())).unwrap_or_default(),
            model => model.into(),
        }
    }

    /// A turn of its own runs, or of one it owns that isn't a session of its own.
    pub fn working(&self, cx: &App) -> bool {
        self.agents.working() || self.owned_views().any(|child| child.read(cx).working(cx))
    }

    /// Those it owns, but not those shown in the window as sessions of their own.
    fn owned_views(&self) -> impl Iterator<Item = &Entity<Surface>> {
        self.children.values().filter(|child| !self.root && !child.present && child.presented.is_none()).map(|child| &child.view)
    }

    /// Its turn's ended while it wasn't shown: it's the user's move.
    fn waiting(&self, cx: &App) -> bool {
        self.unseen && !self.working(cx)
    }

    /// A turn, or a background job of its own, is running.
    fn busy(&self, cx: &App) -> bool {
        self.agents.working() || self.agents.jobs() > 0 || self.owned_views().any(|child| child.read(cx).busy(cx))
    }

    /// Nothing said, typed or going on: it can give way without a trace.
    fn blank(&self, cx: &App) -> bool {
        let typed = self.fields.values().any(|field| !field.view.text(cx).is_empty());
        self.session.is_none() && (self.asking.is_some() || self.saved.is_none()) && !self.busy(cx) && !typed
    }

    /// Something from tau itself: its plugin's told, as something that failed.
    pub fn say(&mut self, note: String, window: &mut Window, cx: &mut Context<Self>) {
        self.tell(Event::Failed(note), window, cx);
    }

    /// The clocks (a turn's, and a running tool's) go on while it works: its own, and those
    /// of the ones that own it, which show its turns.
    fn tick(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                let going = this.update(cx, |this, cx| {
                    cx.notify();
                    let mut owner = this.owner.clone();
                    while let Some(up) = owner.upgrade() {
                        owner = up.update(cx, |up, cx| {
                            cx.notify();
                            up.owner.clone()
                        });
                    }
                    this.agents.working()
                });
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn receive(&mut self, incoming: Incoming, window: &mut Window, cx: &mut Context<Self>) {
        for (id, heard) in self.agents.receive(incoming) {
            self.tell(Event::Agent(id, heard), window, cx);
        }
    }

    /// A background job finished: told to the surface that started it.
    fn job_finished(&mut self, job: &jobs::Job, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.agents.owns(job) {
            for (id, heard) in self.agents.job_finished(job.clone()) {
                self.tell(Event::Agent(id, heard), window, cx);
            }
            return true;
        }
        let children: Vec<Entity<Surface>> = self.children.values().chain(&self.closing).map(|child| child.view.clone()).collect();
        children.into_iter().any(|child| child.update(cx, |child, cx| child.job_finished(job, window, cx)))
    }

    /// Files, put in its first field where the cursor is, as [`mention`] has them.
    fn attach(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.first_field().cloned() else { return };
        let home = std::env::home_dir().unwrap_or_else(|| "/".into());
        let text = paths.iter().map(|p| mention(p, &home)).collect::<Vec<_>>().join(" ");
        let before = field.read(cx).text().to_string();
        let gap = if before.is_empty() || before.ends_with(char::is_whitespace) { "" } else { " " };
        field.update(cx, |field, cx| field.insert(&format!("{gap}{text} "), cx));
        field.read(cx).focus(window);
        cx.notify();
    }
}

/// The surfaces in one: those it owns, and in the window, those presented.
impl Surface {
    fn overlaid(&self) -> bool {
        fn over(node: &Node) -> bool {
            match node {
                Node::Over { .. } => true,
                Node::Row { children, .. } | Node::Column(children) | Node::Split(children) => children.iter().any(over),
                Node::Frame(frame) => frame.children.iter().any(over),
                _ => false,
            }
        }
        self.layout.as_ref().is_some_and(over)
    }

    fn key(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        self.tell(Event::Key { field: None, key }, window, cx);
    }

    pub(super) fn take_keys(&self, window: &mut Window) {
        if !self.root {
            window.focus(&self.keys);
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.keys.is_focused(window) {
            return;
        }
        let stroke = &event.keystroke;
        let held = stroke.modifiers;
        if held.platform || held.control || held.function {
            return;
        }
        let key = match (stroke.key.as_str(), held.alt) {
            ("enter", false) => Key::Enter,
            ("escape", false) => Key::Escape,
            ("tab", false) if held.shift => Key::BackTab,
            ("tab", false) => Key::Tab,
            ("up", false) => Key::Up,
            ("down", false) => Key::Down,
            ("left", false) => Key::Left,
            ("right", false) => Key::Right,
            _ => match stroke.key_char.as_deref().map(|typed| {
                let mut chars = typed.chars();
                (chars.next(), chars.next())
            }) {
                Some((Some(typed), None)) if !typed.is_control() => Key::Char(typed),
                _ => return,
            },
        };
        cx.stop_propagation();
        self.key(key, window, cx);
    }

    /// A key the manager declared; with nothing held to let go of (from the menu, say, or not
    /// ⌃Tab), let go of at once.
    pub(crate) fn shortcut(&mut self, keys: String, window: &mut Window, cx: &mut Context<Self>) {
        self.key(Key::Shortcut(keys), window, cx);
        let held = window.modifiers();
        if !held.control && !held.alt {
            self.key(Key::LetGo, window, cx);
        }
    }

    fn modifiers_changed(&mut self, event: &ModifiersChangedEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlaid() && !event.modifiers.control && !event.modifiers.alt {
            self.key(Key::LetGo, window, cx);
        }
    }
}

impl Host for Surface {
    fn press(&mut self, what: String, outer: bool, window: &mut Window, cx: &mut Context<Self>) {
        if outer {
            return cx.emit(SurfaceEvent::Pressed(what));
        }
        if self.asking.is_some() {
            match what.as_str() {
                "always" | "allow" => self.allow(what == "always", window, cx),
                _ => cx.emit(SurfaceEvent::Message(Message::Close)),
            }
            return;
        }
        // A drag across its text selects it: that's not a click.
        if crate::pick::selected().is_some() {
            return;
        }
        self.transcript.release();
        self.tell(Event::Pressed(what), window, cx);
    }

    fn session(&self, key: u64) -> AnyElement {
        match self.children.get(&key) {
            Some(child) => div().flex_1().min_h_0().child(child.view.clone()).into_any_element(),
            None => div().flex_1().into_any_element(),
        }
    }

    fn field(&self, id: &str) -> AnyElement {
        match self.fields.get(id) {
            Some(field) => field.view.element(),
            None => div().into_any_element(),
        }
    }

    fn beside(&self) -> &[Node] {
        &self.beside
    }

    fn blocks(&self) -> AnyElement {
        self.drawn_blocks.borrow_mut().take().unwrap_or_else(|| div().flex_1().into_any_element())
    }
}

/// How long ago, roughly.
pub fn ago(time: Duration) -> String {
    match time.as_secs() {
        0..60 => "just now".into(),
        s @ 60..3600 => format!("{}m ago", s / 60),
        s @ 3600..86400 => format!("{}h ago", s / 3600),
        s => format!("{}d ago", s / 86400),
    }
}

/// A file, as a field mentions it: from home if it's in it, quoted if it has spaces.
fn mention(path: &std::path::Path, home: &std::path::Path) -> String {
    let shown = path.strip_prefix(home).ok().filter(|p| !p.as_os_str().is_empty()).unwrap_or(path).to_string_lossy().to_string();
    let shown = if path.is_dir() && !shown.ends_with('/') { format!("{shown}/") } else { shown };
    if shown.contains(char::is_whitespace) || shown.contains('\'') { format!("\"{}\"", shown.replace('"', "\\\"")) } else { shown }
}

impl Render for Surface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme(cx).clone();
        let base = div().size_full().flex().flex_col().text_color(theme.foreground).font_family(theme.ui_font.clone()).text_size(px(14.));
        if let Some((plugin, _)) = &self.asking {
            let card = draw(self, &consent(plugin), &mut Place::new(self.slot, false), 520., &theme, window, cx);
            return base.items_center().justify_center().bg(theme.surface).child(div().w(px(520.)).max_w_full().child(card)).into_any_element();
        }
        crate::zoom::apply(window);
        let layout = self.layout.clone().or_else(|| self.focused.map(|key| Node::Session { key, beside: vec![] }));
        let (mut sessions, mut blocks) = (vec![], None);
        if let Some(layout) = &layout {
            placed(layout, 1., &mut sessions, &mut blocks);
        }
        for (key, beside) in sessions {
            if let Some(child) = self.children.get(&key) {
                child.view.update(cx, |surface, cx| {
                    if surface.beside != beside {
                        surface.beside = beside;
                        cx.notify();
                    }
                });
            }
        }
        if let Some((empty, share)) = blocks {
            crate::pick::frame();
            let empty = empty.cloned();
            let drawn = self.draw_blocks(empty.as_ref(), share, window, cx);
            *self.drawn_blocks.borrow_mut() = Some(drawn);
        }
        let width = f32::from(window.viewport_size().width);
        let drawn = layout.map(|layout| draw(self, &layout, &mut Place::new(self.slot, false), width, &theme, window, cx));
        let overlaid = self.root && self.overlaid();
        let capture = move |key: Key| {
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                if overlaid {
                    this.key(key.clone(), window, cx);
                    cx.stop_propagation();
                }
            }
        };
        let (up, down, fast_up, fast_down, enter, escape) =
            (capture(Key::Up), capture(Key::Down), capture(Key::FastUp), capture(Key::FastDown), capture(Key::Enter), capture(Key::Escape));
        let root = self.root;
        base.key_context("Surface")
            .track_focus(&self.keys)
            .on_key_down(cx.listener(Self::key_down))
            .bg(theme.background)
            .on_drop(cx.listener(|this, dropped: &gpui::ExternalPaths, window, cx| this.attach(dropped.paths(), window, cx)))
            .on_action(cx.listener(|this, _: &Stop, window, cx| this.key(Key::Escape, window, cx)))
            .on_action(|_: &CopySelected, _, cx| {
                crate::pick::copy(cx);
            })
            .when(root, |d| {
                d.on_action(cx.listener(|this, shortcut: &Shortcut, window, cx| this.shortcut(shortcut.keys.clone(), window, cx)))
                    .on_modifiers_changed(cx.listener(Self::modifiers_changed))
            })
            .capture_action(cx.listener(move |this, _: &Up, window, cx| up(this, window, cx)))
            .capture_action(cx.listener(move |this, _: &Down, window, cx| down(this, window, cx)))
            .capture_action(cx.listener(move |this, _: &FastUp, window, cx| fast_up(this, window, cx)))
            .capture_action(cx.listener(move |this, _: &FastDown, window, cx| fast_down(this, window, cx)))
            .capture_action(cx.listener(move |this, _: &Submit, window, cx| enter(this, window, cx)))
            .capture_action(cx.listener(move |this, _: &Cancel, window, cx| escape(this, window, cx)))
            // A click anywhere drops what's selected (a click on a reply then selects anew).
            .capture_any_mouse_down(|_, window, _| {
                if crate::pick::clear() {
                    window.refresh();
                }
            })
            .children(drawn)
            .when(root, |d| d.child(settled(self.settling.clone())))
            .into_any_element()
    }
}

/// What drops the scrolling a session was shown in the middle of: till a new scroll starts,
/// or there's a pause.
fn settled(settling: std::rc::Rc<std::cell::Cell<Option<std::time::Instant>>>) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            let settling = settling.clone();
            window.on_mouse_event(move |event: &gpui::ScrollWheelEvent, phase, _, cx| {
                let Some(since) = settling.get().filter(|_| phase == gpui::DispatchPhase::Capture) else { return };
                let now = std::time::Instant::now();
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
