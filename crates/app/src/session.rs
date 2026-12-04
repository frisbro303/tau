//! A session on screen: what's been said, the prompt under it, and a status bar. The
//! [workspace](crate::workspace) holds the open ones, and shows one; the others go on
//! meanwhile.
//!
//! What happens in it, and what's in it, is its plugin's to decide: tau tells the plugin
//! what happened, and does what it asks (see [`tau_protocol`]): drawing its blocks, its
//! footer and its prompt, running its agents (each on a thread of its own, their events
//! coming back over a channel), and saving what it gives.
//!
//! The conversation doesn't scroll itself as the agent works: the user follows along,
//! and a "↓" says there's more. What's typeset (replies, code, diffs) is selectable.
//! Files dropped on the window go into the prompt as paths.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use gpui::AnimationExt as _;
use gpui::{AnyElement, App, Context, Entity, EventEmitter, FontWeight, Hsla, KeyBinding, ScrollHandle, Subscription, Window, actions, div, img, prelude::*};
use serde_json::Value;
use tau_agent::inbox::Inbox;
use tau_agent::session::Store;
use tau_agent::{Agent, Event, Verdict, jobs};
use tau_protocol::{AgentId, Command, Effect, Event as Told, Fill, Heard, Node, Plugin, Round, Suggestion, Text, Tone, When, elapsed};

use crate::theme::{Theme, theme};
use crate::ui::text_field::{TextField, TextFieldEvent};
use crate::zoom::px;

actions!(session, [Stop, CopySelected, ReloadPlugin]);

/// When notices are counted from: each one's animation is told apart by when it began.
static NOTICES_SINCE: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// Slots given out so far. What's typeset and selected is known by slot, so no two
/// sessions have the same.
static SLOTS: AtomicU64 = AtomicU64::new(0);

fn next_slot() -> u64 {
    SLOTS.fetch_add(1, Ordering::Relaxed) + 1
}

const FIGURE: f32 = 7.23;

fn now() -> u64 {
    static EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// What a session asks of the workspace.
pub enum SessionEvent {
    /// List the sessions, to go on with one.
    Find,
    /// It's the user's move.
    Idle,
    /// What says a session's waiting was clicked: show it.
    ShowWaiting,
    /// It was asked whether its plugin may run, and the answer was no.
    Close,
}

impl EventEmitter<SessionEvent> for Session {}

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", Stop, Some("Session")), KeyBinding::new("cmd-c", CopySelected, Some("Session")), KeyBinding::new("cmd-r", ReloadPlugin, Some("Session"))]);
}

const GLIDE: f32 = 0.06;

struct Glide {
    to: gpui::Pixels,
    at: gpui::Pixels,
    last: Instant,
}

const MAIN: AgentId = 0;

struct Hosted {
    agent: Arc<Mutex<Agent>>,
    model: String,
    /// What's written to the agent while it works, and its jobs' ends.
    inbox: Inbox,
    /// While a turn runs: what stops it.
    cancel: Option<Arc<AtomicBool>>,
    asking: HashMap<String, std::sync::mpsc::Sender<Verdict>>,
    jobs: usize,
}

enum FromTurn {
    Said(Event),
    Asks { call: String, name: String, input: String, answer: std::sync::mpsc::Sender<Verdict> },
}

struct Block {
    id: u64,
    node: Node,
    growing: bool,
    slot: u64,
}

struct Place {
    slot: u64,
    typeset: u64,
    pressed: u64,
    growing: bool,
    in_row: bool,
}

impl Place {
    fn new(slot: u64, growing: bool) -> Self {
        Self { slot, typeset: 0, pressed: 0, growing, in_row: false }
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

pub struct Session {
    plugin: Box<dyn Plugin>,
    agents: BTreeMap<AgentId, Hosted>,
    wanted: Option<String>,
    restoring: Option<Value>,
    blocks: Vec<Block>,
    above: Vec<Node>,
    status: Option<Node>,
    welcome: Option<String>,
    prompting: bool,
    accent: bool,
    /// Whether it's the session shown; and if not, whether a turn's ended unseen.
    shown: bool,
    unseen: bool,
    /// The open sessions, in a few words, for the status bar; and which of the others
    /// are waiting for the user, if any are.
    pub elsewhere: String,
    pub waiting: Option<String>,
    /// Which of the commands suggested for what's typed is picked.
    suggested: usize,
    /// The commands' list was closed (Esc), until what's typed changes.
    dismissed: bool,
    /// Where conversations are saved, and this one's id once it has been.
    store: Option<Store>,
    session: Option<u64>,
    /// What it was last described as.
    description: Option<String>,
    input: Entity<TextField>,
    scroll: ScrollHandle,
    glide: Option<Glide>,
    layout: crate::transcript::Layout,
    pinned: bool,
    asking: Option<(crate::sandboxed::Available, Option<String>)>,
    /// Where its plugin came from, and when its file last changed, as it was loaded.
    from: Option<crate::sandboxed::Available>,
    loaded: Option<std::time::SystemTime>,
    _subscription: Subscription,
}

impl Session {
    /// A new session run by `plugin`, on `model` if one's given; or `saved`, gone on with.
    pub fn new(plugin: Box<dyn Plugin>, from: Option<crate::sandboxed::Available>, model: Option<String>, saved: Option<(u64, Value)>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextField::new("", "", cx));
        let subscription = cx.subscribe_in(&input, window, |this, _, event, _, cx| match event {
            TextFieldEvent::Submit => this.submit(When::Next, cx),
            TextFieldEvent::SubmitNow => this.submit(When::Now, cx),
            TextFieldEvent::SubmitLater => this.submit(When::Later, cx),
            // Esc: closes the commands' list if it's open; else stops.
            TextFieldEvent::Cancel if !this.suggestions(cx).is_empty() => {
                this.dismissed = true;
                cx.notify();
            }
            TextFieldEvent::Cancel => this.tell(Told::Cancel, cx),
            TextFieldEvent::Changed => {
                this.suggested = 0;
                this.dismissed = false;
                cx.notify();
            }
            TextFieldEvent::Up => this.move_suggestion(-1, cx),
            TextFieldEvent::Down => this.move_suggestion(1, cx),
            TextFieldEvent::FastUp => this.jump(-1, cx),
            TextFieldEvent::FastDown => this.jump(1, cx),
            TextFieldEvent::Complete => drop(this.complete(cx)),
        });
        let restoring = saved.as_ref().map(|(_, session)| session["agent"].clone());
        let wanted = if saved.is_some() { None } else { model.or_else(|| std::env::var("TAU_MODEL").ok()) };

        let mut session = Self {
            plugin,
            store: Store::new(),
            session: None,
            description: None,
            agents: BTreeMap::new(),
            wanted,
            restoring,
            blocks: vec![],
            above: vec![],
            status: None,
            welcome: None,
            prompting: false,
            accent: false,
            shown: false,
            unseen: false,
            elsewhere: String::new(),
            waiting: None,
            suggested: 0,
            dismissed: false,
            input,
            scroll: ScrollHandle::new(),
            glide: None,
            layout: Default::default(),
            pinned: false,
            asking: None,
            loaded: from.as_ref().and_then(changed),
            from: from.clone(),
            _subscription: subscription,
        };
        let saved = saved.map(|(id, mut saved)| {
            session.session = Some(id);
            session.description = saved["description"].as_str().map(str::to_string);
            session.pinned = true;
            if let Some(fields) = saved.as_object_mut() {
                for ours in ["plugin", "description", "agent"] {
                    fields.remove(ours);
                }
            }
            saved.to_string()
        });
        match from.filter(|plugin| !plugin.allowed()) {
            Some(plugin) => session.asking = Some((plugin, saved)),
            None => session.tell(Told::Opened { saved }, cx),
        }
        session
    }

    /// It's the one on screen: the prompt takes what's typed, and what's selected with
    /// shift held.
    pub fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.shown, self.unseen) = (true, false);
        self.input.read(cx).focus(window);
        // A selection is this session's blocks, no one else's.
        crate::pick::forget();
        self.layout.reset();
        let session = cx.entity().downgrade();
        let field = self.input.clone();
        crate::pick::on_into_prompt(move |text, window, cx| {
            field.update(cx, |field, cx| field.insert(&text, cx));
            field.read(cx).focus(window);
            session.update(cx, |_, cx| cx.notify()).ok();
        });
        cx.notify();
    }

    pub fn hide(&mut self) {
        self.shown = false;
    }

    /// What it's listed as: as the model's described it, or till then the first thing said.
    pub fn description(&self) -> String {
        self.description.clone().unwrap_or_else(|| "New session".into())
    }

    /// Its id, once it's been saved.
    pub fn session(&self) -> Option<u64> {
        self.session
    }

    pub fn model(&self) -> &str {
        self.agents.get(&MAIN).map_or("", |hosted| &hosted.model)
    }

    pub fn working(&self) -> bool {
        self.agents.values().any(|hosted| hosted.cancel.is_some())
    }

    /// Its turn's ended while another session was shown: it's the user's move.
    pub fn waiting(&self) -> bool {
        self.unseen && !self.working()
    }

    /// A turn, or a background job of its own, is running.
    pub fn busy(&self) -> bool {
        self.working() || self.jobs() > 0
    }

    /// Nothing said, typed or going on: it can give way without a trace.
    pub fn blank(&self, cx: &App) -> bool {
        self.session.is_none() && (self.asking.is_some() || self.plugin.save().is_none()) && !self.busy() && self.input.read(cx).text().is_empty()
    }

    /// Whether `job` is one it started.
    pub fn owns(&self, job: &jobs::Job) -> bool {
        self.agents.values().any(|hosted| job.owner == hosted.inbox)
    }

    fn jobs(&self) -> usize {
        self.agents.values().map(|hosted| jobs::running(&hosted.inbox)).sum()
    }

    /// It's being closed.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.asking.is_none() {
            self.tell(Told::Closing, cx);
        }
    }

    /// A note of the workspace's.
    pub fn say(&mut self, note: String, cx: &mut Context<Self>) {
        self.tell(Told::Notice(note), cx);
    }

    fn save_session(&mut self) -> Result<(), String> {
        let (Some(state), Some(store)) = (self.plugin.save(), &self.store) else { return Ok(()) };
        let mut session: serde_json::Map<String, Value> = serde_json::from_str(&state).map_err(|e| e.to_string())?;
        let agent = self.agents.get(&MAIN).map(|hosted| hosted.agent.lock().unwrap_or_else(|e| e.into_inner()).save());
        session.insert("plugin".into(), self.plugin.name().into());
        session.insert("description".into(), self.description().into());
        session.insert("agent".into(), agent.unwrap_or_default());
        let id = match self.session {
            Some(id) => id,
            None => store.create().map_err(|e| e.to_string())?,
        };
        store.save(id, &Value::Object(session)).map_err(|e| e.to_string())?;
        self.session = Some(id);
        Ok(())
    }

    fn submit(&mut self, when: When, cx: &mut Context<Self>) {
        // A command half typed: Enter completes it, and runs it if that's all it needs.
        let typed = self.input.read(cx).text().to_string();
        if let Some(picked) = self.suggestions(cx).into_iter().nth(self.suggested)
            && picked.text.trim() != typed.trim()
        {
            self.complete(cx);
            if !picked.complete {
                return cx.notify();
            }
        }
        let text = self.input.read(cx).expanded().trim().to_string();
        self.input.update(cx, |field, cx| field.set_text("", cx));
        self.tell(Told::Submitted { text, when }, cx);
    }

    fn suggestions(&self, cx: &App) -> Vec<Suggestion> {
        if self.dismissed || self.asking.is_some() {
            return vec![];
        }
        self.plugin.suggestions(self.input.read(cx).text())
    }

    fn move_suggestion(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.suggestions(cx).len();
        if count > 0 {
            self.suggested = (self.suggested as isize + by).rem_euclid(count as isize) as usize;
            cx.notify();
        } else {
            self.scroll_by(px(60.) * by as f32, cx);
        }
    }

    fn jump(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.suggestions(cx).len();
        if count > 0 {
            self.suggested = self.suggested.saturating_add_signed(by * crate::workspace::JUMP as isize).min(count - 1);
            cx.notify();
        } else {
            self.scroll_by(self.scroll.bounds().size.height * 0.5 * by as f32, cx);
        }
    }

    fn scroll_by(&mut self, by: gpui::Pixels, cx: &mut Context<Self>) {
        self.pinned = false;
        let at = self.scroll.offset().y;
        let (from, last) = self.glide.as_ref().map_or((at, Instant::now()), |glide| (glide.to, glide.last));
        let to = (from - by).max(-self.scroll.max_offset().height).min(px(0.));
        self.glide = Some(Glide { to, at, last });
        cx.notify();
    }

    fn advance_glide(&mut self, window: &mut Window) {
        let Some(glide) = &mut self.glide else { return };
        let mut offset = self.scroll.offset();
        if (offset.y - glide.at).abs() > gpui::px(1.) {
            self.glide = None;
            return;
        }
        let now = Instant::now();
        let share = 1. - (-now.duration_since(glide.last).as_secs_f32() / GLIDE).exp();
        offset.y += (glide.to - offset.y) * share;
        let arrived = (glide.to - offset.y).abs() < gpui::px(0.5);
        if arrived {
            offset.y = glide.to;
        }
        (glide.at, glide.last) = (offset.y, now);
        self.scroll.set_offset(offset);
        if arrived {
            self.glide = None;
        } else {
            window.request_animation_frame();
        }
    }

    /// Tab: what's typed becomes the picked suggestion. Whether there was one to take.
    fn complete(&mut self, cx: &mut Context<Self>) -> Option<Suggestion> {
        let picked = self.suggestions(cx).into_iter().nth(self.suggested)?;
        self.input.update(cx, |field, cx| field.set_text(picked.text.clone(), cx));
        self.suggested = 0;
        Some(picked)
    }

    fn tell(&mut self, event: Told, cx: &mut Context<Self>) {
        if self.asking.is_some() {
            return;
        }
        let mut events = std::collections::VecDeque::from([event]);
        while let Some(event) = events.pop_front() {
            for effect in self.plugin.handle(event, now()) {
                events.extend(self.perform(effect, cx));
            }
        }
        cx.notify();
    }

    fn perform(&mut self, effect: Effect, cx: &mut Context<Self>) -> Option<Told> {
        match effect {
            Effect::Show { block, node, growing } => match self.blocks.iter_mut().rev().find(|b| b.id == block) {
                Some(shown) => (shown.node, shown.growing) = (node, growing),
                None => self.blocks.push(Block { id: block, node, growing, slot: next_slot() }),
            },
            Effect::Append { block, text } => {
                if let Some(source) = self.blocks.iter_mut().rev().find(|b| b.id == block).and_then(|b| source_in(&mut b.node)) {
                    source.push_str(&text);
                }
            }
            Effect::Clear => {
                self.blocks.clear();
                self.layout.reset();
                crate::pick::forget();
                (self.session, self.description) = (None, None);
            }
            Effect::Above(nodes) => self.above = nodes,
            Effect::Status(node) => self.status = Some(node),
            Effect::Welcome(sign) => self.welcome = Some(sign),
            Effect::Placeholder(text) => {
                self.prompting = true;
                self.input.update(cx, |field, cx| field.set_placeholder(text, cx));
            }
            Effect::Accent(accent) => self.accent = accent,
            Effect::Prepend(waiting) => {
                let typed = self.input.read(cx).text().to_string();
                let back = waiting.into_iter().chain((!typed.is_empty()).then_some(typed)).collect::<Vec<_>>().join(" ");
                self.input.update(cx, |field, cx| field.set_text(back, cx));
            }
            Effect::ScrollToEnd => self.scroll.scroll_to_bottom(),
            Effect::Describe(description) => self.description = Some(description),
            Effect::Save => return self.save_session().err().map(|why| Told::Failed(format!("Couldn't save the conversation: {why}"))),
            Effect::Agent(id, command) => return self.command(id, command, cx).map(|heard| Told::Agent(id, heard)),
            Effect::Copy(text) => cx.write_to_clipboard(gpui::ClipboardItem::new_string(text)),
            Effect::ListPlugins => {
                return Some(Told::Plugins(match tau_agent::plugins::ready() {
                    Some(loaded) => tau_agent::plugins::report(loaded),
                    None => "The plugins are still loading.".into(),
                }));
            }
            Effect::FindSession => cx.emit(SessionEvent::Find),
            Effect::YourTurn => {
                self.unseen = !self.shown;
                cx.emit(SessionEvent::Idle);
            }
        }
        None
    }

    fn command(&mut self, id: AgentId, command: Command, cx: &mut Context<Self>) -> Option<Heard> {
        if let Command::Create(setup) = command {
            return Some(self.create(id, setup, cx));
        }
        let hosted = self.agents.get_mut(&id)?;
        let idle = hosted.cancel.is_none();
        let busy = || Heard::Error("the agent is working".into());
        match command {
            Command::Create(_) => {}
            Command::Run(prompt) if idle => self.start_turn(id, prompt, cx),
            Command::Run(_) => return Some(busy()),
            Command::Cancel => {
                if let Some(cancel) = &hosted.cancel {
                    cancel.store(true, Ordering::SeqCst);
                }
            }
            Command::Steer(text) => hosted.inbox.steer(text),
            Command::Withdraw(text) => return hosted.inbox.withdraw(&text).then_some(Heard::Withdrawn(text)),
            Command::SetModel(wanted) if idle => {
                let set = hosted.agent.lock().unwrap_or_else(|e| e.into_inner()).set_model(&wanted);
                if let Ok(model) = &set {
                    hosted.model = model.clone();
                    if id == MAIN {
                        remember_model(model);
                    }
                }
                return Some(Heard::ModelSet(set));
            }
            Command::SetModel(_) => return Some(Heard::ModelSet(Err("it's working".into()))),
            Command::Clear if idle => hosted.agent.lock().unwrap_or_else(|e| e.into_inner()).clear(),
            Command::Clear => return Some(busy()),
            Command::Jobs => return Some(Heard::Jobs(jobs::list(&hosted.inbox))),
            Command::KillJobs => {
                jobs::kill_of(&hosted.inbox);
                hosted.jobs = jobs::running(&hosted.inbox);
                return Some(Heard::Running(hosted.jobs));
            }
            Command::Allow { call } => drop(hosted.asking.remove(&call).map(|answer| answer.send(Verdict::Run))),
            Command::Refuse { call, why } => drop(hosted.asking.remove(&call).map(|answer| answer.send(Verdict::Refuse(why)))),
            Command::Return { call, result } => drop(hosted.asking.remove(&call).map(|answer| answer.send(Verdict::Answer(result)))),
        }
        None
    }

    fn create(&mut self, id: AgentId, setup: tau_protocol::Setup, cx: &mut Context<Self>) -> Heard {
        let offered = setup.offered.into_iter().filter_map(|tool| {
            let schema = serde_json::from_str(&tool.schema).ok()?;
            Some(tau_agent::Offered { name: tool.name, description: tool.description, schema })
        });
        let setup = tau_agent::Setup { instructions: setup.instructions, tools: setup.tools, offered: offered.collect(), approve: setup.approve };
        // Asked for again, by a plugin reloaded: it's the same agent, set up anew.
        if let Some(hosted) = self.agents.get(&id) {
            let agent = hosted.agent.clone();
            agent.lock().unwrap_or_else(|e| e.into_inner()).set_up(setup);
            let model = hosted.model.clone();
            self.list_models(id, agent, None, cx);
            return Heard::Created { model };
        }
        // Every provider there is; turns go to the default model, or the one asked for,
        // once the list's in.
        let mut agent = Agent::new();
        let restoring = (id == MAIN).then(|| self.restoring.take()).flatten();
        // Restored before anything else has the agent: no waiting for it.
        if let Some(saved) = &restoring {
            agent.restore(saved);
        }
        agent.set_up(setup);
        let wanted = self.wanted.clone().filter(|_| restoring.is_none());
        if restoring.is_none()
            && wanted.is_none()
            && let Some(last) = last_model_file().and_then(|file| std::fs::read_to_string(file).ok())
        {
            agent.start_on(&last);
        }
        let model = wanted.clone().unwrap_or_else(|| agent.model());
        let inbox = agent.inbox();
        let agent = Arc::new(Mutex::new(agent));
        self.agents.insert(id, Hosted { agent: agent.clone(), model: model.clone(), inbox, cancel: None, asking: HashMap::new(), jobs: 0 });
        self.list_models(id, agent, wanted, cx);
        Heard::Created { model }
    }

    /// The models every provider has, asked for in the background, and told.
    fn list_models(&mut self, id: AgentId, agent: Arc<Mutex<Agent>>, wanted: Option<String>, cx: &mut Context<Self>) {
        let (tx, rx) = futures::channel::oneshot::channel();
        std::thread::spawn(move || {
            let mut agent = agent.lock().unwrap_or_else(|e| e.into_inner());
            let models = agent.models();
            let wanted = wanted.map(|m| agent.set_model(&m));
            drop(tx.send((models, agent.model(), wanted)));
        });
        cx.spawn(async move |this, cx| {
            if let Ok((models, current, wanted)) = rx.await {
                this.update(cx, |this, cx| {
                    if let Some(hosted) = this.agents.get_mut(&id) {
                        hosted.model = current.clone();
                    }
                    if let Some(Err(why)) = wanted {
                        this.tell(Told::Agent(id, Heard::Error(format!("Couldn't use the model asked for: {why}"))), cx);
                    }
                    let models = models.into_iter().map(|m| tau_protocol::Model { provider: m.provider, id: m.id, name: m.name, about: m.about }).collect();
                    this.tell(Told::Agent(id, Heard::Models { models, current }), cx);
                })
                .ok();
            }
        })
        .detach();
    }

    fn start_turn(&mut self, id: AgentId, prompt: String, cx: &mut Context<Self>) {
        let ticking = self.working();
        let Some(hosted) = self.agents.get_mut(&id) else { return };
        let agent = hosted.agent.clone();
        if id == MAIN {
            remember_model(&hosted.model);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        hosted.cancel = Some(cancel.clone());
        if !ticking {
            // The clocks (the turn's, and a running tool's) go on while it works.
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(500)).await;
                    let going = this.update(cx, |this, cx| {
                        cx.notify();
                        this.working()
                    });
                    if !matches!(going, Ok(true)) {
                        break;
                    }
                }
            })
            .detach();
        }

        let (tx, mut rx) = futures::channel::mpsc::unbounded::<FromTurn>();
        std::thread::spawn(move || {
            let mut agent = agent.lock().unwrap_or_else(|e| e.into_inner());
            let asking = tx.clone();
            let stopped = cancel.clone();
            let gate = move |call: &str, name: &str, input: &Value| {
                let (answer, answered) = std::sync::mpsc::channel();
                drop(asking.unbounded_send(FromTurn::Asks { call: call.into(), name: name.into(), input: input.to_string(), answer }));
                loop {
                    match answered.recv_timeout(Duration::from_millis(50)) {
                        Ok(verdict) => return verdict,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) if !stopped.load(Ordering::SeqCst) => {}
                        Err(_) => return Verdict::Refuse("stopped by the user".into()),
                    }
                }
            };
            agent.run_gated(&prompt, &cancel, &gate, &mut |event| drop(tx.unbounded_send(FromTurn::Said(event))));
        });
        cx.spawn(async move |this, cx| {
            while let Some(event) = rx.next().await {
                // One redraw for everything that's come in.
                let mut events = vec![event];
                while let Ok(event) = rx.try_recv() {
                    events.push(event);
                }
                if this.update(cx, |this, cx| events.into_iter().for_each(|event| this.hear(id, event, cx))).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn hear(&mut self, id: AgentId, event: FromTurn, cx: &mut Context<Self>) {
        let Some(hosted) = self.agents.get_mut(&id) else { return };
        let heard = match event {
            FromTurn::Asks { call, name, input, answer } => {
                hosted.asking.insert(call.clone(), answer);
                Heard::Asks { call, name, input }
            }
            FromTurn::Said(event) => match event {
                Event::Text(text) => Heard::Text(text),
                Event::Steered(said) => Heard::Steered(said),
                Event::ToolCall { id, name, summary } => Heard::ToolCall { id, name, summary },
                Event::ToolResult { id, output, error } => Heard::ToolResult { id, output, error },
                Event::Diff { id, diff } => Heard::Diff { id, diff },
                Event::Described(description) => Heard::Described(description),
                Event::Usage { context, written } => Heard::Usage { context, written },
                Event::Error(why) => Heard::Error(why),
                Event::Done => {
                    hosted.cancel = None;
                    hosted.asking.clear();
                    Heard::Done { left: hosted.inbox.take_back() }
                }
            },
        };
        self.tell(Told::Agent(id, heard), cx);
        self.count_jobs(id, cx);
    }

    fn count_jobs(&mut self, id: AgentId, cx: &mut Context<Self>) {
        let Some(hosted) = self.agents.get_mut(&id) else { return };
        let running = jobs::running(&hosted.inbox);
        if running != hosted.jobs {
            hosted.jobs = running;
            self.tell(Told::Agent(id, Heard::Running(running)), cx);
        }
    }

    pub fn job_finished(&mut self, job: jobs::Job, cx: &mut Context<Self>) {
        let Some(&id) = self.agents.iter().find(|(_, hosted)| job.owner == hosted.inbox).map(|(id, _)| id) else { return };
        let ended = job.ended.map(|ended| ended.to_string()).unwrap_or_default();
        self.count_jobs(id, cx);
        self.tell(Told::Agent(id, Heard::JobFinished { id: job.id, ended, command: job.command }), cx);
    }

    /// Files, put in the prompt where the cursor is, as [`mention`] has them.
    fn attach(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        if !self.prompting {
            return;
        }
        let home = std::env::home_dir().unwrap_or_else(|| "/".into());
        let text = paths.iter().map(|p| mention(p, &home)).collect::<Vec<_>>().join(" ");
        let before = self.input.read(cx).text().to_string();
        let gap = if before.is_empty() || before.ends_with(char::is_whitespace) { "" } else { " " };
        self.input.update(cx, |field, cx| field.insert(&format!("{gap}{text} "), cx));
        self.input.read(cx).focus(window);
        cx.notify();
    }

    fn press(&mut self, what: String, cx: &mut Context<Self>) {
        // A drag across its text selects it: that's not a click.
        if crate::pick::selected().is_some() {
            return;
        }
        self.layout.release();
        self.tell(Told::Pressed(what), cx);
    }

    fn draw(&self, node: &Node, place: &mut Place, width: f32, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let zoom = crate::zoom::get();
        let in_row = place.in_row;
        match node {
            Node::Text(Text { text, tone, bold, small, width: fixed, grow, room: _ }) => div()
                .when(in_row && fixed.is_none() && !grow, |d| d.flex_none())
                .when_some(*fixed, |d, fixed| d.flex_none().w(px(f32::from(fixed))))
                .when(*grow, |d| d.flex_1().min_w_0())
                .when_some(*tone, |d, tone| d.text_color(color(tone, theme)))
                .when(*bold, |d| d.font_weight(FontWeight::BOLD))
                .when(*small, |d| d.text_sm())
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
                let press = press.clone();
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
                    .on_click(cx.listener(move |this, _, _, cx| this.tell(Told::Pressed(press.clone()), cx)))
                    .into_any_element()
            }
            Node::Row { children, gap, center } => {
                let gaps = f32::from(*gap) * children.len().saturating_sub(1) as f32;
                let beside = width - (children.iter().map(reserved).sum::<f32>() + gaps) * zoom;
                place.in_row = true;
                let drawn: Vec<AnyElement> = children.iter().map(|child| self.draw(child, place, beside, theme, window, cx)).collect();
                place.in_row = in_row;
                div()
                    .when(in_row, |d| d.flex_1().min_w_0())
                    .flex()
                    .gap(px(f32::from(*gap)))
                    .when(*center, |d| d.items_center())
                    .children(drawn)
                    .into_any_element()
            }
            Node::Frame(frame) => {
                let inner = width - 2. * f32::from(frame.pad.0) * zoom;
                place.in_row = false;
                let drawn: Vec<AnyElement> = frame.children.iter().map(|child| self.draw(child, place, inner, theme, window, cx)).collect();
                place.in_row = in_row;
                let framed = div()
                    .when(in_row, |d| d.flex_1().min_w_0())
                    .when_some(frame.fill, |d, fill| d.bg(filled(fill, theme)))
                    .px(px(f32::from(frame.pad.0)))
                    .py(px(f32::from(frame.pad.1)))
                    .mt(px(f32::from(frame.top)))
                    .when(frame.round == Round::Small, |d| d.rounded_sm())
                    .when(frame.round == Round::Medium, |d| d.rounded_md())
                    .when(frame.mono, |d| d.font_family(theme.mono_font.clone()).text_size(px(12.)))
                    .when(frame.gap > 0, |d| d.flex().flex_col().gap(px(f32::from(frame.gap))))
                    .children(drawn);
                match &frame.press {
                    Some(press) => {
                        let press = press.clone();
                        framed
                            .id(("press", place.pressed()))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| this.press(press.clone(), cx)))
                            .into_any_element()
                    }
                    None => framed.into_any_element(),
                }
            }
        }
    }
}

fn changed(plugin: &crate::sandboxed::Available) -> Option<std::time::SystemTime> {
    std::fs::metadata(&plugin.file).and_then(|m| m.modified()).ok()
}

fn last_model_file() -> Option<PathBuf> {
    std::env::home_dir().map(|home| home.join(".tau/model"))
}

fn remember_model(model: &str) {
    if let Some(file) = last_model_file() {
        drop(std::fs::write(file, model));
    }
}

fn reserved(node: &Node) -> f32 {
    match node {
        Node::Text(Text { width: Some(width), .. }) => f32::from(*width),
        Node::Text(Text { grow: false, room: 0, text, .. }) => text.chars().count() as f32 * FIGURE,
        Node::Text(Text { room, .. }) => f32::from(*room) * FIGURE,
        Node::Since { before, .. } => (before.chars().count() + 9) as f32 * FIGURE,
        _ => 0.,
    }
}

fn source_in(node: &mut Node) -> Option<&mut String> {
    match node {
        Node::Typst(source) => Some(source),
        Node::Row { children, .. } => children.iter_mut().find_map(source_in),
        Node::Frame(frame) => frame.children.iter_mut().find_map(source_in),
        _ => None,
    }
}

fn color(tone: Tone, theme: &Theme) -> Hsla {
    match tone {
        Tone::Foreground => theme.foreground,
        Tone::Muted => theme.muted_foreground,
        Tone::Dim => theme.dim,
        Tone::Accent => theme.accent,
        Tone::Danger => theme.danger,
    }
}

fn filled(fill: Fill, theme: &Theme) -> Hsla {
    match fill {
        Fill::User => theme.user_message,
        Fill::Pending => theme.tool_pending,
        Fill::Success => theme.tool_success,
        Fill::Failure => theme.tool_error,
        Fill::Background => theme.background,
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

impl Session {
    /// What an empty conversation shows: a faint sign.
    fn welcome(&self, sign: String, theme: &Theme) -> impl IntoElement {
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(div().font_family("STIX Two Math").text_size(px(44.)).line_height(px(48.)).text_color(theme.dim.opacity(0.5)).child(sign))
    }
}

impl Session {
    /// Its plugin, anew, from its file as it is now: what it had is handed to the new one
    /// (its agents and what's shown stay tau's). Not while a turn runs.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.from.as_ref().map(|from| from.name.clone()) else { return };
        if self.working() {
            return self.tell(Told::Notice("Still working: reload the plugin (⌘R) once the turn has ended.".into()), cx);
        }
        let Some(plugin) = crate::sandboxed::named(&name) else {
            return self.tell(Told::Notice(format!("There's no plugin “{name}” to reload.")), cx);
        };
        let saved = match self.asking.take() {
            Some((_, saved)) => saved,
            None => self.plugin.save(),
        };
        self.plugin = Box::new(plugin.open());
        (self.loaded, self.from) = (changed(&plugin), Some(plugin.clone()));
        self.blocks.clear();
        self.above.clear();
        (self.status, self.welcome, self.prompting, self.accent) = (None, None, false, false);
        self.layout.reset();
        crate::pick::forget();
        self.pinned = true;
        if plugin.allowed() {
            self.tell(Told::Opened { saved }, cx);
        } else {
            self.asking = Some((plugin, saved));
        }
        cx.notify();
    }

    /// Reload, if its plugin's file has changed since it was loaded, and it's idle.
    pub fn check_plugin(&mut self, cx: &mut Context<Self>) {
        let Some(from) = &self.from else { return };
        if self.working() || changed(from) == self.loaded {
            return;
        }
        self.reload(cx);
    }

    fn allow(&mut self, always: bool, cx: &mut Context<Self>) {
        let Some((plugin, saved)) = self.asking.take() else { return };
        if let Err(why) = plugin.allow(always) {
            eprintln!("tau: couldn't keep that {} is allowed: {why}", plugin.name);
        }
        self.tell(Told::Opened { saved }, cx);
    }

    /// Tau's own question, before a plugin it hasn't been allowed to runs: the plugin has no
    /// part in it.
    fn asking(&self, plugin: crate::sandboxed::Available, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme(cx).clone();
        let from = plugin.file.display().to_string();
        let can = [
            "show what it likes in its sessions, and read what you type there",
            "run agents on your models, with tau's tools: they can read and change any of your files and run any command",
            "save its sessions",
        ];
        let button = |id: &'static str, label: &'static str, strong: bool| {
            div()
                .id(id)
                .px_3()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .when(strong, |d| d.bg(theme.accent).text_color(theme.background))
                .when(!strong, |d| d.border_1().border_color(theme.border))
                .child(label)
        };
        div().size_full().flex().items_center().justify_center().bg(theme.background).text_color(theme.foreground).font_family(theme.ui_font.clone()).text_size(px(14.)).child(
            div()
                .w(px(520.))
                .max_w_full()
                .p_5()
                .flex()
                .flex_col()
                .gap_3()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .bg(theme.surface)
                .child(div().font_weight(FontWeight::BOLD).child(format!("Run the plugin “{}”?", plugin.name)))
                .child(div().text_sm().text_color(theme.muted_foreground).child(format!("From {from}. Tau hasn't run it before. Allowed, it can:")))
                .children(can.map(|can| div().text_sm().child(format!("• {can}"))))
                .child(div().text_sm().text_color(theme.dim).child("Allowed this version, you're asked again if the file changes. Always allowed, its rebuilds run without asking: for plugins you're making."))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .justify_end()
                        .child(button("refuse", "Close", false).on_click(cx.listener(|_, _, _, cx| cx.emit(SessionEvent::Close))))
                        .child(button("always", "Always allow this file", false).on_click(cx.listener(|this, _, window, cx| {
                            this.allow(true, cx);
                            this.show(window, cx);
                        })))
                        .child(button("allow", "Allow this version", true).on_click(cx.listener(|this, _, window, cx| {
                            this.allow(false, cx);
                            this.show(window, cx);
                        }))),
                ),
        )
    }
}

/// A typeset block, selectable as block `id`; until it's typeset, its text in `color`.
fn render_shown(id: u64, shown: crate::typeset::Shown, color: Hsla, theme: &Theme) -> AnyElement {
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

/// A file, as the prompt mentions it: from home if it's in it, quoted if it has spaces.
fn mention(path: &std::path::Path, home: &std::path::Path) -> String {
    let shown = path.strip_prefix(home).ok().filter(|p| !p.as_os_str().is_empty()).unwrap_or(path).to_string_lossy().to_string();
    let shown = if path.is_dir() && !shown.ends_with('/') { format!("{shown}/") } else { shown };
    if shown.contains(char::is_whitespace) || shown.contains('\'') { format!("\"{}\"", shown.replace('"', "\\\"")) } else { shown }
}

impl Render for Session {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some((plugin, _)) = &self.asking {
            return self.asking(plugin.clone(), cx).into_any_element();
        }
        let moved = self.layout.take_moved();
        if let Some(glide) = &mut self.glide {
            (glide.to, glide.at) = (glide.to + moved, glide.at + moved);
        }
        self.advance_glide(window);
        crate::zoom::apply(window);
        crate::pick::frame();
        let theme = theme(cx).clone();
        if let Some(ratio) = self.layout.fit(self.blocks.len(), crate::zoom::get()) {
            let mut offset = self.scroll.offset();
            offset.y *= ratio;
            self.scroll.set_offset(offset);
            self.glide = None;
        }
        let (from, view) = (-self.scroll.offset().y, self.scroll.bounds().size.height);
        let mut pending = false;
        let width = f32::from(window.viewport_size().width) - 2. * 16. * crate::zoom::get();
        let items = (0..self.blocks.len())
            .map(|ix| {
                let busy = self.blocks[ix].growing;
                let skipped = (!busy && !self.pinned).then(|| self.layout.skipped(ix, from, view)).flatten();
                let (content, settled) = match skipped {
                    Some(height) => (div().h(height).into_any_element(), true),
                    None => {
                        crate::typeset::take_pending();
                        let block = &self.blocks[ix];
                        let content = self.draw(&block.node, &mut Place::new(block.slot, busy), width, &theme, window, cx);
                        let waiting = crate::typeset::take_pending();
                        pending |= waiting;
                        (content, !waiting && !busy)
                    }
                };
                crate::transcript::Item { content, skipped: skipped.is_some(), settled, growing: busy }
            })
            .collect();
        self.layout.hold((!self.pinned).then_some(from));
        if self.pinned {
            self.scroll.scroll_to_bottom();
            self.pinned = pending;
        }
        let mut footer = Place::new(0, false);
        let queued: Vec<AnyElement> = self.above.iter().map(|node| self.draw(node, &mut footer, width, &theme, window, cx)).collect();
        let status = self.status.as_ref().map(|node| self.draw(node, &mut footer, width, &theme, window, cx));
        // The commands what's typed could be: the picked one marked; a click takes one.
        let suggestions: Vec<AnyElement> = self
            .suggestions(cx)
            .into_iter()
            .filter(|_| self.prompting)
            .enumerate()
            .map(|(ix, suggestion)| {
                let picked = ix == self.suggested;
                div()
                    .id(("suggestion", ix))
                    .flex()
                    .gap_3()
                    .px_2()
                    .py(px(3.))
                    .rounded_sm()
                    .text_sm()
                    .cursor_pointer()
                    .when(picked, |d| d.bg(theme.user_message))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.suggested = ix;
                        this.complete(cx);
                        this.input.read(cx).focus(window);
                    }))
                    .child(div().font_family(theme.mono_font.clone()).text_color(if picked { theme.foreground } else { theme.accent }).child(suggestion.label))
                    .child(div().text_color(theme.muted_foreground).child(suggestion.about))
                    .into_any_element()
            })
            .collect();
        let working = self.working();
        let prompting = self.prompting;
        let footed = prompting || !queued.is_empty();
        let barred = status.is_some() || !self.elsewhere.is_empty() || self.waiting.is_some();
        // "Copied" (or "Added to prompt"), for a moment, where a selection was taken.
        // "Copied" (or "Added to prompt"): a small label in the conversation's corner,
        // there for a moment and fading out.
        let copied = crate::pick::notice().map(|(what, when, lasts)| {
            let started = when.duration_since(*NOTICES_SINCE.get_or_init(std::time::Instant::now)).as_millis() as usize;
            let left = lasts.saturating_sub(when.elapsed());
            div()
                .absolute()
                .bottom(px(10.))
                .right(px(18.))
                .px_2()
                .py(px(2.))
                .rounded_md()
                .bg(theme.foreground)
                .text_xs()
                .text_color(theme.background)
                .child(what)
                .with_animation(("notice", started), gpui::Animation::new(left), |label, done| {
                    // Held, then faded.
                    label.opacity(if done < 0.5 { 1. } else { 1. - (done - 0.5) / 0.5 })
                })
        });
        // Not following along: there's more below, a click away.
        let below = (!self.blocks.is_empty() && self.scroll.max_offset().height + self.scroll.offset().y > px(40.)).then(|| {
            div().absolute().bottom(px(10.)).left_0().w_full().flex().justify_center().child(
                div()
                    .id("more-below")
                    .px_3()
                    .py(px(2.))
                    .rounded_md()
                    .bg(theme.surface)
                    .border_1()
                    .border_color(theme.border)
                    .text_sm()
                    .text_color(if working { theme.accent } else { theme.dim })
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.scroll_by(this.scroll.max_offset().height * 2., cx)))
                    .child("↓"),
            )
        });
        div()
            .key_context("Session")
            .relative()
            // Files dropped on the window: their paths, into the prompt, for the agent to read.
            .on_drop(cx.listener(|this, dropped: &gpui::ExternalPaths, window, cx| this.attach(dropped.paths(), window, cx)))
            .on_action(cx.listener(|this, _: &Stop, _, cx| this.tell(Told::Cancel, cx)))
            .on_action(cx.listener(|this, _: &ReloadPlugin, window, cx| {
                this.reload(cx);
                this.show(window, cx);
            }))
            .on_action(|_: &CopySelected, _, cx| {
                crate::pick::copy(cx);
            })
            // A click anywhere drops what's selected (a click on a reply then selects anew).
            .capture_any_mouse_down(|_, window, _| {
                if crate::pick::clear() {
                    window.refresh();
                }
            })
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .font_family(theme.ui_font.clone())
            .text_size(px(14.))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        // Padded inside: padding on the scrolled box itself would make it overflow by as much.
                        div()
                            .id("transcript")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .on_scroll_wheel(cx.listener(|this, _, _, _| this.pinned = false))
                            .child(self.layout.column(items, &self.scroll)),
                    )
                    .child(crate::ui::scrollbar::scrollbar(&self.scroll, theme.muted_foreground))
                    .children(self.welcome.clone().filter(|_| self.blocks.is_empty()).map(|sign| self.welcome(sign, &theme)))
                    .children(below)
                    .children(copied),
            )
            .children(footed.then(|| {
                div()
                    .border_t_1()
                    .border_color(if self.accent { theme.accent } else { theme.border })
                    .drag_over::<gpui::ExternalPaths>(move |style, _, _, _| style.bg(theme.user_message))
                    .bg(theme.surface)
                    .px_4()
                    .py_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(queued)
                    .children(suggestions)
                    .children(prompting.then(|| self.input.clone()))
            }))
            .children(barred.then(|| {
                div().px_4().py_1().bg(theme.surface).text_xs().text_color(theme.dim).child(
                    div()
                        .flex()
                        .gap_3()
                        .children((!self.elsewhere.is_empty()).then(|| div().child(self.elsewhere.clone())))
                        .children(self.waiting.clone().map(|waiting| {
                            div()
                                .id("waiting")
                                .cursor_pointer()
                                .text_color(theme.accent)
                                .font_weight(FontWeight::BOLD)
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(SessionEvent::ShowWaiting)))
                                .child(waiting)
                        }))
                        .child(div().flex_1())
                        .children(status),
                )
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_file_is_mentioned_from_home_and_quoted_if_need_be() {
        let home = std::path::Path::new("/Users/me");
        assert_eq!(mention(std::path::Path::new("/Users/me/notes/a.md"), home), "notes/a.md");
        assert_eq!(mention(std::path::Path::new("/tmp/My Shot.png"), home), "\"/tmp/My Shot.png\"");
        assert_eq!(mention(home, home), "/Users/me");
    }

    struct Shows(std::rc::Rc<std::cell::RefCell<Vec<Told>>>);

    impl Plugin for Shows {
        fn name(&self) -> &str {
            "shows"
        }

        fn suggestions(&self, _: &str) -> Vec<Suggestion> {
            vec![]
        }

        fn save(&self) -> Option<String> {
            None
        }

        fn handle(&mut self, event: Told, _: u64) -> Vec<Effect> {
            self.0.borrow_mut().push(event.clone());
            if !matches!(event, Told::Opened { .. }) {
                return vec![];
            }
            let text = |text: &str| Node::Text(Text { text: text.into(), ..Text::default() });
            let all = Node::Row {
                children: vec![
                    text("name"),
                    Node::Code { text: "ls".into(), lang: None, tone: Tone::Accent },
                    Node::Since { before: "for ".into(), at: 0, tone: Tone::Dim },
                    Node::Button { label: "go".into(), press: "go".into() },
                ],
                gap: 8,
                center: true,
            };
            let framed = Node::Frame(tau_protocol::Frame {
                children: vec![all.clone(), Node::Typst("*a*".into()), Node::Diff { text: "+a".into(), lang: None }],
                press: Some("open".into()),
                ..Default::default()
            });
            vec![
                Effect::Show { block: 7, node: framed, growing: true },
                Effect::Show { block: 8, node: Node::Typst("b".into()), growing: true },
                Effect::Append { block: 8, text: "c".into() },
                Effect::Above(vec![all.clone(), all.clone()]),
                Effect::Status(all),
                Effect::Placeholder("Say…".into()),
            ]
        }
    }

    #[gpui::test]
    fn what_a_plugin_shows_is_drawn_and_what_is_pressed_it_is_told(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
        let told = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
        let plugin = Box::new(Shows(told.clone()));
        let (session, cx) = cx.add_window_view(|window, cx| Session::new(plugin, None, None, None, window, cx));
        cx.run_until_parked();
        session.update(cx, |session, cx| {
            assert!(matches!(&session.blocks[1].node, Node::Typst(source) if source == "bc"));
            assert!(session.blank(cx), "nothing to save");
            session.press("open".into(), cx);
        });
        assert_eq!(told.borrow().last(), Some(&Told::Pressed("open".into())));
    }

    #[gpui::test]
    fn a_plugin_not_yet_allowed_is_told_nothing(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
        let told = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
        let plugin = Box::new(Shows(told.clone()));
        let ask = Some(crate::sandboxed::Available { name: "shows".into(), file: "/nowhere/shows.wasm".into(), fingerprint: "x".into() });
        let (session, cx) = cx.add_window_view(|window, cx| Session::new(plugin, ask, None, None, window, cx));
        cx.run_until_parked();
        session.update(cx, |session, cx| {
            session.say("hello".into(), cx);
            session.close(cx);
            assert!(session.blank(cx) && session.blocks.is_empty());
        });
        assert!(told.borrow().is_empty());
    }

    #[gpui::test]
    fn an_agent_asked_for_again_is_the_same_one(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
        let plugin = Box::new(Shows(Default::default()));
        let (session, cx) = cx.add_window_view(|window, cx| Session::new(plugin, None, None, None, window, cx));
        session.update(cx, |session, cx| {
            let setup = tau_protocol::Setup { tools: Some(vec![]), ..Default::default() };
            session.command(MAIN, Command::Create(setup.clone()), cx);
            let first = session.agents[&MAIN].agent.clone();
            first.lock().unwrap().cwd = "/somewhere".into();
            session.command(MAIN, Command::Create(setup), cx);
            assert!(Arc::ptr_eq(&first, &session.agents[&MAIN].agent));
            assert_eq!(session.agents.len(), 1);
        });
    }
}
