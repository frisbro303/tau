//! The tree of instances: every plugin instance tau runs, each owned by the one that declared
//! it, the manager at the root. How each is, its plugin says whole (its `View`): the tree makes
//! the world match that, starting and closing the children it declares and setting up its
//! agents, and does what it asks for that isn't the screen's. What's the screen's (its fields,
//! scrolling, the clipboard) is handed out as [`Out`]s, for whatever draws it.
//!
//! It has no UI, and no thread of its own: what happens elsewhere (a plugin answering on its
//! thread, an agent heard, a job's end) comes to its [`Inbox`], whose
//! waker says there's something to [`Tree::pump`]. What instances tell each other is queued, and
//! told once what's telling is done, so no instance is told anything halfway through an update.
//!
//! Its parts: answering what plugins ask (`answer`), making the world match a view (`view`), the
//! instances owned (`children`), saving and reloading (`saving`), plugins on threads
//! (`running`), and the manager (`manager`).

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::SystemTime;

use serde_json::Value;
use tau_protocol::{Agent, BlockId, Child as Declared, Cmd, Grant, Heard, Msg, Node, Open, Plugin, Presence, Target};

use crate::agents::{Agents, Incoming};
use crate::plugins::Available;
use crate::session::Store;
use running::Runner;
pub use running::{Answer, Input};

mod answer;
mod children;
pub mod manager;
mod running;
mod saving;
#[cfg(test)]
mod tests;
mod view;

pub use saving::{changed, relaunch, reopened};

/// An instance, as the tree knows it.
pub type Id = u64;

/// What happened elsewhere, for the tree.
pub enum Event {
    Answer(Id, Answer),
    Agent(Id, Incoming),
    /// Its `Wake`.
    Woke(Id, String),
    /// What it asked for, come back.
    Told(Id, Msg),
}

/// What's for whatever draws the tree.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// What its plugin asked of the screen, answering what it was told `since`: moved past what's
    /// been typed since.
    Screen { at: Id, since: u64, cmd: Cmd },
    /// Its plugin's answered all it was told, up to `told`.
    Answered { at: Id, told: u64 },
    /// Its `ui` changed.
    Laid(Id),
    /// Its blocks were taken away or moved: what's known of how tall they were goes.
    Reset(Id),
    /// The session shown in the window.
    Shown(Id),
    /// Its plugin's reloaded: what's drawn of it starts afresh.
    Reloaded(Id),
    /// Gone: what's drawn of it goes.
    Gone(Id),
    /// The keys the window's to have: the plugins' commands'.
    Keys(Vec<String>),
    /// Tau's to relaunch, the sessions named (the one shown first) reopened: see [`Tree::keep_for_relaunch`].
    Relaunch(Vec<String>),
}

/// Where what happens elsewhere is sent: then it's woken, to be pumped.
#[derive(Clone)]
pub struct Inbox {
    send: Sender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Inbox {
    /// Whether the tree's still there.
    pub fn send(&self, event: Event) -> bool {
        let sent = self.send.send(event).is_ok();
        (self.wake)();
        sent
    }
}

/// A block an instance shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub id: BlockId,
    pub node: Node,
    pub growing: bool,
}

/// What an instance is opened with: its plugin, where it's from, what its owner gives it, the
/// model for its agents, and what was saved of it.
pub struct Opening {
    pub plugin: Box<dyn Plugin + Send>,
    pub from: Option<Available>,
    pub props: Value,
    pub given: Vec<Grant>,
    pub model: Option<String>,
    pub saved: Option<(u64, Value)>,
    /// On a thread of its own, or answering at once.
    pub thread: bool,
}

impl Opening {
    pub fn of(plugin: Box<dyn Plugin + Send>) -> Self {
        Self { plugin, from: None, props: Value::Null, given: vec![], model: None, saved: None, thread: false }
    }
}

pub struct Instance {
    runner: Runner,
    /// What its plugin last saved.
    saved: Option<String>,
    /// It's been closed: what told its plugin so; and whether that's been answered.
    closed: Option<u64>,
    ended: bool,
    /// Closed, and let go of by its owner: dropped once it's done.
    closing: bool,
    /// A turn's end, told its plugin: answered, and no other turn started, it's the user's move.
    turn_end: Option<u64>,
    from: Option<Available>,
    loaded: Option<SystemTime>,
    /// Its plugin isn't allowed yet: what it's to be opened with once it is.
    asking: Option<(Available, Option<String>)>,
    agents: Agents,
    /// The agents its plugin has, as they were set up.
    set_up: Vec<Agent>,
    ui: Option<Node>,
    blocks: Vec<Block>,
    props: Value,
    given: Vec<Grant>,
    /// Owned by another than the manager: saved with it, not resumed on its own.
    owned: bool,
    listed: bool,
    title: String,
    presence: Option<Presence>,
    session: Option<u64>,
    /// Those it owns, by the names its plugin gave them.
    children: BTreeMap<String, Child>,
    /// Those its plugin says it owns, as it last said.
    declared: Vec<Declared>,
    /// Those it was told are gone, still declared: not started again.
    gone: Vec<String>,
    /// Those it owned, saved with it: the sessions they're saved as, by name.
    restorable: BTreeMap<String, u64>,
    /// The one that owns it, and its name there.
    owner: Option<(Id, String)>,
    /// Whether there's anything typed in its fields, by field.
    typed: BTreeMap<String, bool>,
    /// A turn's ended while it wasn't shown.
    unseen: bool,
}

impl Instance {
    fn new(runner: Runner, agents: Agents, from: Option<Available>, props: Value, given: Vec<Grant>, owner: Option<(Id, String)>, owned: bool) -> Self {
        Instance {
            runner,
            saved: None,
            closed: None,
            ended: false,
            closing: false,
            turn_end: None,
            loaded: from.as_ref().and_then(changed),
            from,
            asking: None,
            agents,
            set_up: vec![],
            ui: None,
            blocks: vec![],
            props,
            given,
            owned,
            listed: false,
            title: String::new(),
            presence: None,
            session: None,
            children: BTreeMap::new(),
            declared: vec![],
            gone: vec![],
            restorable: BTreeMap::new(),
            owner,
            typed: BTreeMap::new(),
            unseen: false,
        }
    }

    fn restore(&mut self, session: u64, saved: &Value) -> Option<String> {
        self.session = Some(session);
        self.title = saved["description"].as_str().unwrap_or_default().to_string();
        self.listed = saved["listed"].as_bool().unwrap_or(false);
        for child in saved["children"].as_array().into_iter().flatten() {
            if let (Some(name), Some(session)) = (child["id"].as_str(), child["session"].as_u64()) {
                self.restorable.insert(name.to_string(), session);
            }
        }
        match &saved["model"] {
            Value::Null => None,
            Value::String(model) => Some(model.clone()),
            model => Some(model.to_string()),
        }
    }

    pub fn ui(&self) -> Option<&Node> {
        self.ui.as_ref()
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// The plugin it's waiting to be allowed to run.
    pub fn asking(&self) -> Option<&Available> {
        self.asking.as_ref().map(|(plugin, _)| plugin)
    }

    /// It's a session that was saved: it's opened at its end.
    pub fn resumed(&self) -> bool {
        self.session.is_some()
    }

    pub fn session(&self) -> Option<u64> {
        self.session
    }

    pub fn plugin(&self) -> &str {
        self.runner.name()
    }

    pub fn has(&self, grant: &Grant) -> bool {
        self.given.contains(grant)
    }

    /// What it's listed as: its title, or till it has one "New session".
    pub fn description(&self) -> String {
        match self.title.trim() {
            "" => "New session".into(),
            title => title.into(),
        }
    }
}

/// One an instance owns, as its plugin declares it.
pub(crate) struct Child {
    id: Id,
    declared: Declared,
}

type Make = Box<dyn Fn() -> Box<dyn Plugin + Send>>;

pub struct Tree {
    instances: HashMap<Id, Instance>,
    root: Id,
    next: Id,
    inbox: Inbox,
    events: Receiver<Event>,
    /// What's to be told, in order, once what's telling is done.
    queue: VecDeque<(Id, Msg)>,
    out: Vec<Out>,
    /// The sessions, as the root was last told them.
    told: Vec<Open>,
    /// The session shown in the window.
    shown: Option<Id>,
    store: Option<Store>,
    /// Plugins run on threads of their own.
    threads: bool,
    /// Plugins that aren't files: tau's own, and the tests'.
    made: HashMap<String, Make>,
}

impl Tree {
    /// A tree with nothing in it yet: `wake` is called when there's something to pump.
    pub fn new(store: Option<Store>, threads: bool, wake: impl Fn() + Send + Sync + 'static) -> Self {
        crate::plugins::lend();
        let (send, events) = channel();
        Self {
            instances: HashMap::new(),
            root: 0,
            next: 0,
            inbox: Inbox { send, wake: Arc::new(wake) },
            events,
            queue: VecDeque::new(),
            out: vec![],
            told: vec![],
            shown: None,
            store,
            threads,
            made: HashMap::new(),
        }
    }

    /// Tau's: the manager at the root, the sessions open when tau relaunched reopened.
    pub fn window(wake: impl Fn() + Send + Sync + 'static) -> Self {
        let mut tree = Self::new(Store::new(), true, wake);
        tree.open_manager();
        tree
    }

    /// Every turn stopped, and every background job killed: tau quits.
    pub fn stop(&mut self) {
        for instance in self.instances.values_mut() {
            instance.agents.stop();
        }
    }

    /// The manager at the root, the sessions open when tau relaunched reopened.
    pub fn open_manager(&mut self) -> Id {
        let manager = Box::new(tau_sdk::Runtime::<manager::Manager>::default());
        self.open_root(Opening { props: serde_json::json!({ "reopen": reopened() }), given: Grant::all(), ..Opening::of(manager) })
    }

    /// The root: what it's given, it has.
    pub fn open_root(&mut self, opening: Opening) -> Id {
        let (id, saved) = self.make(opening, None);
        self.root = id;
        self.opened(id, saved);
        self.settle();
        id
    }

    /// Plugin `name`, made here, not read from a file.
    pub fn provide(&mut self, name: &str, make: impl Fn() -> Box<dyn Plugin + Send> + 'static) {
        self.made.insert(name.into(), Box::new(make));
    }

    pub fn root(&self) -> Id {
        self.root
    }

    pub fn get(&self, at: Id) -> Option<&Instance> {
        self.instances.get(&at)
    }

    /// The session shown in the window.
    pub fn shown(&self) -> Option<Id> {
        self.shown
    }

    /// Whether it's what's on screen: the root, or the session shown.
    pub fn is_shown(&self, at: Id) -> bool {
        at == self.root || Some(at) == self.shown
    }

    /// The child it calls `name`.
    pub fn child(&self, at: Id, name: &str) -> Option<Id> {
        Some(self.instances.get(&at)?.children.get(name)?.id)
    }

    /// Whether a turn runs anywhere.
    pub fn working(&self) -> bool {
        self.instances.values().any(|instance| instance.agents.working())
    }

    /// What's for whatever draws it, since it was last taken.
    pub fn take_out(&mut self) -> Vec<Out> {
        std::mem::take(&mut self.out)
    }

    /// What's come to its inbox, handled.
    pub fn pump(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            self.handle(event);
        }
        self.settle();
    }

    /// Tell it `msg`, now: what it was told is numbered, for what it answers to be moved past
    /// what's been typed since.
    pub fn tell(&mut self, at: Id, msg: Msg) -> u64 {
        let sent = self.input(at, Input::Update(msg));
        self.settle();
        sent
    }

    /// Something from tau itself, for the user: in the session shown.
    pub fn say(&mut self, said: String) {
        let at = self.shown.unwrap_or(self.root);
        self.tell(at, Msg::Failed(said));
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Answer(at, answer) => self.answered(at, answer),
            Event::Agent(at, incoming) => {
                let Some(instance) = self.instances.get_mut(&at) else { return };
                let mut ran = false;
                for (id, heard) in instance.agents.receive(incoming) {
                    ran |= matches!(heard, Heard::ToolResult { .. });
                    let msg = match heard {
                        Heard::Start { plugin, props } => (self.root, Msg::Start { plugin, props }),
                        heard => (at, Msg::Agent(id, heard)),
                    };
                    self.queue.push_back(msg);
                }
                if ran {
                    let others: Vec<Id> = self.instances.keys().copied().filter(|id| *id != at).collect();
                    self.queue.extend(others.into_iter().map(|id| (id, Msg::FilesChanged)));
                }
            }
            Event::Woke(at, tag) => self.queue.push_back((at, Msg::Woke(tag))),
            Event::Told(at, msg) => self.queue.push_back((at, msg)),
        }
    }

    /// What's queued, told, and what comes of it, till there's nothing left to tell: those closed
    /// and done let go of, and the root told of the sessions when they've changed.
    fn settle(&mut self) {
        loop {
            while let Some((at, msg)) = self.queue.pop_front() {
                self.input(at, Input::Update(msg));
            }
            self.sweep();
            self.sync();
            if self.queue.is_empty() {
                break;
            }
        }
    }

    pub(super) fn input(&mut self, at: Id, input: Input) -> u64 {
        let Some(instance) = self.instances.get_mut(&at).filter(|instance| instance.asking.is_none()) else { return 0 };
        if let Input::Update(Msg::Typed { field, text }) = &input {
            instance.typed.insert(field.clone(), !text.is_empty());
        }
        let closing = matches!(input, Input::Update(Msg::Closing));
        let done = matches!(input, Input::Update(Msg::Agent(_, Heard::Done { .. })));
        let (sent, answer) = instance.runner.tell(input);
        if closing {
            instance.closed = Some(sent);
        }
        if done {
            instance.turn_end = Some(sent);
        }
        if let Some(answer) = answer {
            self.answered(at, answer);
        }
        sent
    }

    /// A new instance, not yet started: and what it saved, to be started with.
    fn make(&mut self, opening: Opening, owner: Option<(Id, String)>) -> (Id, Option<String>) {
        let Opening { plugin, from, props, given, model, saved, thread } = opening;
        self.next += 1;
        let id = self.next;
        let restoring = saved.as_ref().map(|(_, session)| session["agent"].clone());
        let wanted = if saved.is_some() { None } else { model.or_else(|| std::env::var("TAU_MODEL").ok()) };
        let inbox = self.inbox.clone();
        let agents = Agents::new(wanted, restoring, move |incoming| {
            inbox.send(Event::Agent(id, incoming));
        });
        let runner = match thread {
            true => {
                let inbox = self.inbox.clone();
                Runner::thread(plugin, move |answer| inbox.send(Event::Answer(id, answer)))
            }
            false => Runner::inline(plugin),
        };
        let owned = owner.as_ref().is_some_and(|(owner, _)| *owner != self.root);
        let mut instance = Instance::new(runner, agents, from.clone(), props, given, owner, owned);
        let saved = saved.and_then(|(session, saved)| instance.restore(session, &saved));
        let saved = match from.filter(|plugin| !plugin.allowed()) {
            Some(plugin) => {
                instance.asking = Some((plugin, saved));
                None
            }
            None => saved,
        };
        self.instances.insert(id, instance);
        (id, saved)
    }

    /// Its plugin started, with what it saved, and what it's given.
    fn opened(&mut self, at: Id, saved: Option<String>) {
        let Some(instance) = self.instances.get(&at) else { return };
        if instance.asking.is_some() {
            return;
        }
        let flags = tau_protocol::Flags { saved, props: instance.props.clone(), grants: instance.given.clone() };
        self.input(at, Input::Init(flags));
    }

    /// Plugin `name`, to open, and where it's from.
    fn plugin(&self, name: &str) -> Option<(Box<dyn Plugin + Send>, Option<Available>)> {
        if let Some(make) = self.made.get(name) {
            return Some((make(), None));
        }
        let available = crate::plugins::named(name)?;
        Some((Box::new(available.open()), Some(available)))
    }

    /// Its agent's model, or that of the first it owns that has one.
    fn model(&self, at: Id) -> String {
        let Some(instance) = self.instances.get(&at) else { return String::new() };
        match instance.agents.model() {
            "" => self.owned(at).into_iter().map(|child| self.model(child)).find(|model| !model.is_empty()).unwrap_or_default(),
            model => model.into(),
        }
    }

    /// Those it owns: the root's are sessions of their own.
    fn owned(&self, at: Id) -> Vec<Id> {
        let Some(instance) = self.instances.get(&at).filter(|_| at != self.root) else { return vec![] };
        instance.children.values().map(|child| child.id).collect()
    }

    /// What it may do beyond itself.
    pub fn grants(&self, at: Id) -> Vec<Grant> {
        self.instances.get(&at).map(|instance| instance.given.clone()).unwrap_or_default()
    }

    fn has(&self, at: Id, grant: &Grant) -> bool {
        self.instances.get(&at).is_some_and(|instance| instance.has(grant))
    }

    /// A turn of its own runs, or of one it owns.
    fn working_in(&self, at: Id) -> bool {
        self.instances.get(&at).is_some_and(|instance| instance.agents.working()) || self.owned(at).into_iter().any(|child| self.working_in(child))
    }

    /// A turn, or a background job of its own, is running.
    fn busy(&self, at: Id) -> bool {
        let Some(instance) = self.instances.get(&at) else { return false };
        instance.agents.working() || instance.agents.jobs() > 0 || self.owned(at).into_iter().any(|child| self.busy(child))
    }

    /// Nothing said, typed or going on: it can give way without a trace.
    fn blank(&self, at: Id) -> bool {
        let Some(instance) = self.instances.get(&at) else { return true };
        instance.session.is_none() && (instance.asking.is_some() || instance.saved.is_none()) && !self.busy(at) && !instance.typed.values().any(|&typed| typed)
    }
}

/// How long ago, roughly.
pub fn ago(time: std::time::Duration) -> String {
    match time.as_secs() {
        0..60 => "just now".into(),
        s @ 60..3600 => format!("{}m ago", s / 60),
        s @ 3600..86400 => format!("{}h ago", s / 3600),
        s => format!("{}d ago", s / 86400),
    }
}
