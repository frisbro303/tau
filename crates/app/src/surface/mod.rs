//! A surface: a plugin, on screen. How it is, its plugin says whole (its `View`): tau makes the
//! world match that. It draws its `ui`, and hosts what that places: the blocks it shows
//! (scrolled, typeset, selectable), the fields it's typed in, and other surfaces. It runs the
//! agents it declares, starts and closes the children it declares, watches what it subscribes
//! to, saves what it gives, and tells it what happens. What isn't a part of how it is, it asks
//! for (`Cmd`).
//!
//! Each surface's plugin instance is owned by the one that declared it, and runs on a thread
//! of its own. It may message only its owner and those it owns, and do beyond itself only
//! what it's been granted ([`Grant`]): by its owner, who has it too. Closed, all it owns
//! closes with it; saved, it's saved with what it owns.
//!
//! The window is a surface of tau's manager (`manager`), the root, which has every grant: the
//! surfaces it places are the sessions, those it declares and those their owners present. It
//! has the window's keys (⌘T, ⌘W, ⌘P, ⌃Tab), and asks tau for what only it may.
//!
//! Files dropped on a surface go into its first field, as paths. Shift held, what's selected
//! goes there too.
//!
//! Its parts: telling its plugin what happens and doing what it asks (`plugin`), making the
//! world match its view (`view`), what it may do beyond itself (`powers`), its fields
//! (`fields`), the instances it owns (`tree`), saving and reloading it (`saving`), its blocks
//! (`blocks`), and what the inspector sees (`inspect`).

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
    Child as Declared, Cmd, Fill, Frame, Grant, Heard, Key, Listed, Mark, Message, Msg, Node, Open, Pick, Plugin, Presence, Request, Round, Scroll, Target,
    Text, To, Tone, Tool, When,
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
mod view;
mod watching;

use blocks::*;
use fields::*;
use plugin::*;
use powers::*;
use saving::*;
use tree::*;

use crate::nodes::{Host, Place, draw};
use crate::running::{Answer, Input, Runner};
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
    /// Its turn's ended, and it started no other: it's the user's move.
    Idle,
    /// A message to its owner.
    Message(Message),
    /// What the surface it's in put beside it was pressed.
    Pressed(String),
    /// What it offers its owner's agent, changed.
    Offered(Vec<Tool>),
    /// One it, or one under it, owns is to be shown in the window: it, its owner, and its name there.
    Present(Entity<Surface>, WeakEntity<Surface>, String),
    /// One it, or one under it, owns isn't to be in the window any more.
    Withdraw(Entity<Surface>),
    /// One in the window, to be gone to.
    Go(Entity<Surface>),
    /// What's asked of the manager.
    Ask(Request),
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
    /// Changes typed in its fields that its plugin hasn't answered yet: what it asks for in
    /// them is moved past these. What told it, the field, and what changed in an editor (a
    /// line's changes are told whole).
    unanswered: Vec<(u64, String, Option<Changed>)>,
    /// It's been closed: what told its plugin so; and whether that's been answered.
    closed: Option<u64>,
    ended: bool,
    /// A turn's end, told its plugin: answered, and no other turn started, it's the user's move.
    turn_end: Option<u64>,
    /// Where its plugin came from, and when its file last changed, as it was loaded.
    from: Option<Available>,
    loaded: Option<SystemTime>,
    /// Its plugin isn't allowed yet: what it's to be opened with once it is.
    asking: Option<(Available, Option<String>)>,
    agents: Agents,
    /// The agents its plugin has, as they were set up.
    set_up: Vec<tau_protocol::Agent>,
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
    /// What its owner gives it.
    props: Value,
    given: Vec<Grant>,
    /// What the user picked for it: its to use, as what it's given is.
    picked: Vec<Grant>,
    /// Owned by another than the manager: saved with it, not resumed on its own.
    owned: bool,
    listed: bool,
    title: String,
    presence: Option<Presence>,
    offers: Vec<Tool>,
    /// What the surface it's in puts where it has [`Node::Beside`].
    pub beside: Vec<Node>,
    /// Whether it's shown; and if not, whether a turn's ended unseen.
    shown: bool,
    unseen: bool,
    store: Option<Store>,
    session: Option<u64>,
    /// Those it owns, by the names its plugin gave them; in the window's, those presented too.
    children: BTreeMap<String, Child>,
    /// Those its plugin says it owns, as it last said.
    declared: Vec<Declared>,
    /// Those it was told are gone, still declared: not started again.
    gone: Vec<String>,
    /// Those it owned, saved with it: the sessions they're saved as, by name.
    restorable: BTreeMap<String, u64>,
    /// The window's: how many it's presented, for their names.
    next: u64,
    /// Closed while working: kept until the turn's ended.
    closing: Vec<Child>,
    /// The window's: the one shown.
    focused: Option<String>,
    /// The sessions in it, as its plugin was last told them.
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
    /// How often its plugin's told the time, and how many times that's changed.
    clock: Option<u64>,
    clocks: u64,
}

/// What a surface is opened with: its plugin, where it's from, what its owner gives it, the
/// model for its agents, and what was saved of it.
pub struct Opening {
    pub plugin: Box<dyn Plugin + Send>,
    pub from: Option<Available>,
    pub props: Value,
    pub given: Vec<Grant>,
    pub model: Option<String>,
    pub saved: Option<(u64, Value)>,
}

impl Opening {
    pub fn of(plugin: Box<dyn Plugin + Send>) -> Self {
        Self { plugin, from: None, props: Value::Null, given: vec![], model: None, saved: None }
    }
}

impl Surface {
    pub fn new(opening: Opening, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::made(opening, false, window, cx)
    }

    fn made(opening: Opening, root: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Opening { plugin, from, props, given, model, saved } = opening;
        let restoring = saved.as_ref().map(|(_, session)| session["agent"].clone());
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
            unanswered: vec![],
            closed: None,
            ended: false,
            turn_end: None,
            loaded: from.as_ref().and_then(changed),
            from: from.clone(),
            asking: None,
            agents: Agents::new(wanted, restoring, move |incoming| drop(tx.unbounded_send(incoming))),
            set_up: vec![],
            layout: None,
            blocks: vec![],
            scroll: ScrollHandle::new(),
            transcript: Default::default(),
            pinned: false,
            untypeset: Default::default(),
            ending: false,
            fields: BTreeMap::new(),
            focus_order: vec![],
            props,
            given,
            picked: vec![],
            owned: false,
            listed: false,
            title: String::new(),
            presence: None,
            offers: vec![],
            beside: vec![],
            shown: false,
            unseen: false,
            store: store(),
            session: None,
            children: BTreeMap::new(),
            declared: vec![],
            gone: vec![],
            restorable: BTreeMap::new(),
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
            clock: None,
            clocks: 0,
        };
        let saved = saved.and_then(|(id, saved)| {
            surface.session = Some(id);
            surface.title = saved["description"].as_str().unwrap_or_default().to_string();
            surface.pinned = true;
            surface.picked = serde_json::from_value(saved["picked"].clone()).unwrap_or_default();
            surface.owned = saved["owned"].as_bool().unwrap_or(false);
            surface.listed = saved["listed"].as_bool().unwrap_or(false);
            for child in saved["children"].as_array().into_iter().flatten() {
                if let (Some(id), Some(session)) = (child["id"].as_str(), child["session"].as_u64()) {
                    surface.restorable.insert(id.to_string(), session);
                }
            }
            match &saved["model"] {
                Value::Null => None,
                Value::String(model) => Some(model.clone()),
                model => Some(model.to_string()),
            }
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

    /// The window: a surface of tau's manager, with every grant and the window's keys. The
    /// sessions open when tau relaunched are its to reopen.
    pub fn window(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let manager: Box<dyn Plugin + Send> = Box::new(tau_sdk::Runtime::<crate::manager::Manager>::default());
        let reopen = Value::from(reopened());
        let opening = Opening { props: serde_json::json!({ "reopen": reopen }), given: Grant::all(), ..Opening::of(manager) };
        let mut this = Self::made(opening, true, window, cx);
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
        this.sync(window, cx);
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

    /// What it's listed as: its title, or till it has one "New session".
    pub fn description(&self) -> String {
        match self.title.trim() {
            "" => "New session".into(),
            title => title.into(),
        }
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
        self.children.values().filter(|child| !self.root && !child.present() && child.presented.is_none()).map(|child| &child.view)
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
        self.tell(Msg::Failed(note), window, cx);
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
            self.tell(Msg::Agent(id, heard), window, cx);
        }
    }

    /// A background job finished: told to the surface that started it.
    fn job_finished(&mut self, job: &jobs::Job, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.agents.owns(job) {
            for (id, heard) in self.agents.job_finished(job.clone()) {
                self.tell(Msg::Agent(id, heard), window, cx);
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
        self.tell(Msg::Key { field: None, key }, window, cx);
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
        self.tell(Msg::Pressed(what), window, cx);
    }

    fn child(&self, id: &str) -> AnyElement {
        match self.children.get(id) {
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
        let layout = self.layout.clone();
        let (mut sessions, mut blocks) = (vec![], None);
        if let Some(layout) = &layout {
            placed(layout, 1., &mut sessions, &mut blocks);
        }
        for (id, beside) in sessions {
            if let Some(child) = self.children.get(&id) {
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
