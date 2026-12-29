//! A plugin, the Elm way: its state (the `App`), how it changes with what happens (`update`,
//! which says what it asks for), and how it is (`view`), whole, which tau makes the world match.
//! `app!` makes one a plugin tau runs. What waits can be written as `async` ([`tasks`]).

pub mod peeks;
pub mod tasks;
pub mod typst;

use std::collections::HashMap;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

pub use serde_json;
pub use tau_protocol as protocol;
use tau_protocol::calls::{agent, files};
use tau_protocol::{Agent, AgentId, BlockId, Call, Cmd, Flags, Heard, Manifest, Mark, Msg, Node, PROTOCOL, Part, Plugin, Shown, Step, View};

pub trait App: Sized {
    /// What it saves, given back when its session's resumed: `()`, if it saves nothing.
    type Saved: Serialize + DeserializeOwned;

    fn manifest() -> Manifest;
    fn init(started: Started<Self::Saved>) -> (Self, Vec<Cmd>);
    fn update(&mut self, msg: Msg, now: u64) -> Vec<Cmd>;
    fn view(&self) -> View;
    /// The agents it has, the `agent` plugin's: each set up as it's declared, and anew when that
    /// changes; one it no longer has is cancelled. What they say comes as `Msg::Agent`.
    fn agents(&self) -> Vec<Agent> {
        vec![]
    }
    /// How its editors' text looks, by their fields: told each as it changes, and an editor no
    /// longer here told it has none.
    fn marks(&self) -> Vec<(String, Vec<Mark>)> {
        vec![]
    }
    fn save(&self) -> Option<Self::Saved> {
        None
    }
    /// Files it keeps beside what it saves, by their paths: each written, when it's changed, as
    /// it saves (`Cmd::Save`).
    fn save_files(&self) -> Vec<(String, String)> {
        vec![]
    }
}

/// What an app's started with: its props (typed: `calls::Props`), whether it's the one instance
/// of its plugin its commands are told, and what it saved last, if it did and it can be read.
#[derive(Debug, Default)]
pub struct Started<S> {
    pub props: Value,
    pub resident: bool,
    pub saved: Option<S>,
}

/// What a plugin built into tau sends from threads of its own: `Cmd`s, done as if it had
/// answered them (a `Reply` once a long command's done, say). Wasm has no threads, so no
/// outbox: it answers only when it's told something.
#[cfg(not(target_arch = "wasm32"))]
pub mod outbox {
    use std::cell::RefCell;
    use std::sync::Arc;

    use tau_protocol::Cmd;

    #[derive(Clone)]
    pub struct Outbox(Arc<dyn Fn(Vec<Cmd>) + Send + Sync>);

    impl Outbox {
        pub fn new(send: impl Fn(Vec<Cmd>) + Send + Sync + 'static) -> Self {
            Self(Arc::new(send))
        }

        pub fn send(&self, cmds: Vec<Cmd>) {
            (self.0)(cmds);
        }
    }

    thread_local! {
        static CURRENT: RefCell<Option<Outbox>> = const { RefCell::new(None) };
    }

    /// The outbox of the plugin being told something on this thread: what its `init` and
    /// `update` keep, to send from elsewhere later. None outside tau (in tests, say).
    pub fn current() -> Option<Outbox> {
        CURRENT.with(|current| current.borrow().clone())
    }

    /// `told`, with `outbox` the current one.
    pub fn with<R>(outbox: &Outbox, told: impl FnOnce() -> R) -> R {
        let had = CURRENT.with(|current| current.replace(Some(outbox.clone())));
        let said = told();
        CURRENT.with(|current| current.replace(had));
        said
    }
}

pub use tau_protocol::calls::{command, tool};

/// The answer to a `Used` of `call`, at once.
pub fn done(call: u64, said: Result<Value, tau_protocol::Error>) -> Cmd {
    Cmd::Reply { call, part: tau_protocol::Part::Done(said) }
}

/// A manifest of `name`'s, of this protocol.
pub fn manifest(name: &str) -> Manifest {
    Manifest { name: name.into(), protocol: PROTOCOL.into(), ..Manifest::default() }
}

/// An app's answer to a `Used` of its command `C`, `call`: what it says, last.
pub fn reply<C: Call>(call: u64, said: Result<C::Said, tau_protocol::Error>) -> Cmd {
    done(call, said.and_then(|said| serde_json::to_value(said).map_err(|why| tau_protocol::Error::new(tau_protocol::ErrorKind::Invalid, why.to_string()))))
}

/// A session of `P`'s plugin opened with `props`, beside the one shown; with `show`, gone to.
pub fn start<P: tau_protocol::calls::Props>(props: &P, show: bool) -> Cmd {
    Cmd::Start { plugin: P::PLUGIN.into(), props: serde_json::to_value(props).unwrap_or_default(), show }
}

/// `asked` used, its reply (of call 0) not heard: for what's told otherwise, as what comes of
/// an agent's `agent.run` is, as `Msg::Agent`.
pub fn send<C: Call>(asked: C) -> Cmd {
    Cmd::Use { call: 0, command: C::COMMAND.into(), input: input(&asked) }
}

/// What a use of `C` is given, as JSON.
fn input<C: Call>(asked: &C) -> Value {
    serde_json::to_value(asked).unwrap_or_default()
}

/// A block, whole.
pub fn block(id: BlockId, node: Node, growing: bool) -> Shown {
    Shown { id, growing, node: Some(node) }
}

/// Where the child `id` is drawn.
pub fn child(id: &str) -> Node {
    Node::Child { id: id.into() }
}

/// The calls the runtime makes itself are numbered from here: an app's own are below.
const OWN_CALLS: u64 = 1 << 62;

/// An `App`, run as a plugin: what it shows is told whole but for blocks as they were last told.
/// A block the app gives without its node (it knows it's unchanged) stays as it was. Its agents
/// are set up as it declares them: why one couldn't be is told it as the agent's error.
pub struct Runtime<A: App> {
    app: Option<A>,
    name: String,
    /// The commands its manifest lists in `uses`: with the `strict` feature (a plugin's tests),
    /// using another panics.
    #[cfg_attr(not(any(test, feature = "strict")), allow(dead_code))]
    uses: Vec<String>,
    sent: HashMap<BlockId, (bool, Node)>,
    agents: Vec<Agent>,
    marked: HashMap<String, Vec<Mark>>,
    written: HashMap<String, String>,
    tasks: tasks::Shared,
    /// Its agents' setups and cancels going on, by their numbers.
    setting: HashMap<u64, AgentId>,
    next: u64,
}

impl<A: App> Default for Runtime<A> {
    fn default() -> Self {
        let manifest = A::manifest();
        Self {
            app: None,
            name: manifest.name,
            uses: manifest.uses,
            sent: HashMap::new(),
            agents: vec![],
            marked: HashMap::new(),
            written: HashMap::new(),
            tasks: tasks::Shared::default(),
            setting: HashMap::new(),
            next: OWN_CALLS,
        }
    }
}

impl<A: App> Runtime<A> {
    pub fn app(&self) -> Option<&A> {
        self.app.as_ref()
    }

    pub fn app_mut(&mut self) -> Option<&mut A> {
        self.app.as_mut()
    }

    pub fn step(&mut self, cmds: Vec<Cmd>) -> Step {
        let Some(app) = &self.app else { return Step { cmds, view: None } };
        let agents = app.agents();
        let cmds = match agents == self.agents {
            true => cmds,
            false => {
                let mut set = self.set_up(agents);
                set.extend(cmds);
                set
            }
        };
        let mut cmds = cmds;
        self.mark(&mut cmds);
        self.write(&mut cmds);
        #[cfg(any(test, feature = "strict"))]
        for cmd in &cmds {
            if let Cmd::Use { command, .. } = cmd {
                assert!(tau_protocol::uses(&self.uses, command), "`{}` uses `{command}`, which its manifest doesn't list in `uses`", self.name);
            }
        }
        let Some(app) = &self.app else { return Step { cmds, view: None } };
        let mut view = app.view();
        let mut sent = HashMap::with_capacity(view.blocks.len());
        for shown in &mut view.blocks {
            let was = self.sent.remove(&shown.id);
            let Some(node) = shown.node.take() else {
                if let Some((_, node)) = was {
                    sent.insert(shown.id, (shown.growing, node));
                }
                continue;
            };
            if was.as_ref() != Some(&(shown.growing, node.clone())) {
                shown.node = Some(node.clone());
            }
            sent.insert(shown.id, (shown.growing, node));
        }
        self.sent = sent;
        Step { cmds, view: Some(view) }
    }

    /// Its editors' marks told, those that changed, after what it asked for.
    fn mark(&mut self, cmds: &mut Vec<Cmd>) {
        let Some(app) = &self.app else { return };
        let marks: HashMap<String, Vec<Mark>> = app.marks().into_iter().collect();
        for (id, had) in &self.marked {
            if !had.is_empty() && !marks.contains_key(id) {
                cmds.push(Cmd::Mark { id: id.clone(), marks: vec![] });
            }
        }
        for (id, now) in &marks {
            if self.marked.get(id).map_or(!now.is_empty(), |had| had != now) {
                cmds.push(Cmd::Mark { id: id.clone(), marks: now.clone() });
            }
        }
        self.marked = marks;
    }

    /// The files it keeps beside what it saves, written if it saves and they've changed.
    fn write(&mut self, cmds: &mut Vec<Cmd>) {
        let Some(app) = self.app.as_ref().filter(|_| cmds.contains(&Cmd::Save)) else { return };
        for (path, text) in app.save_files() {
            if self.written.get(&path) != Some(&text) {
                self.next += 1;
                let write = files::Write { path: path.clone(), content: text.clone(), ..files::Write::default() };
                cmds.push(Cmd::Use { call: self.next, command: files::Write::COMMAND.into(), input: input(&write) });
                self.written.insert(path, text);
            }
        }
    }

    /// Its agents, from now on: each new or changed one set up, each gone cancelled.
    fn set_up(&mut self, agents: Vec<Agent>) -> Vec<Cmd> {
        let had = std::mem::replace(&mut self.agents, agents);
        let mut cmds = vec![];
        for agent in self.agents.clone().into_iter().filter(|agent| !had.contains(agent)) {
            cmds.push(self.use_for(agent.id, agent::Setup { agent: agent.id, setup: agent.setup }));
        }
        let gone: Vec<AgentId> = had.iter().filter(|had| !self.agents.iter().any(|agent| agent.id == had.id)).map(|had| had.id).collect();
        for gone in gone {
            cmds.push(self.use_for(gone, agent::Cancel { agent: gone }));
        }
        cmds
    }

    fn use_for<C: Call>(&mut self, agent: AgentId, asked: C) -> Cmd {
        self.next += 1;
        self.setting.insert(self.next, agent);
        Cmd::Use { call: self.next, command: C::COMMAND.into(), input: input(&asked) }
    }

    /// What's told the app of `msg`: a reply to one of the runtime's own calls isn't, but why it
    /// failed is, as the agent's.
    fn for_app(&mut self, msg: Msg) -> Option<Msg> {
        match msg {
            Msg::Reply { call, part } if call > OWN_CALLS => match part {
                Part::Done(said) => {
                    let agent = self.setting.remove(&call)?;
                    said.err().map(|why| Msg::Agent(agent, Heard::Error(format!("It couldn't be set up: {why}"))))
                }
                Part::Data(_) => None,
            },
            msg => Some(msg),
        }
    }
}

impl<A: App + 'static> Runtime<A> {
    /// The app told something (`tell`), then its tasks run as far as they go: what it all asks for.
    fn told(&mut self, tell: impl FnOnce(&mut Option<A>) -> Vec<Cmd>) -> Vec<Cmd> {
        let tasks = self.tasks.clone();
        let mut cmds = tasks::with(&tasks, || tell(&mut self.app));
        if let Some(app) = &mut self.app {
            cmds.extend(tasks::run(&tasks, app));
        }
        cmds
    }
}

impl<A: App + 'static> Plugin for Runtime<A> {
    fn name(&self) -> &str {
        &self.name
    }

    fn init(&mut self, flags: Flags, _now: u64) -> Step {
        self.tasks = tasks::Shared::default();
        self.sent.clear();
        self.agents.clear();
        self.marked.clear();
        self.written.clear();
        let saved = flags.saved.and_then(|saved| serde_json::from_value(saved).ok());
        let started = Started { props: flags.props, resident: flags.resident, saved };
        let cmds = self.told(|app| {
            let (started, cmds) = A::init(started);
            *app = Some(started);
            cmds
        });
        self.step(cmds)
    }

    fn update(&mut self, msg: Msg, now: u64) -> Step {
        let theirs = self.tasks.lock().unwrap_or_else(|e| e.into_inner()).told(msg);
        let msg = theirs.and_then(|msg| self.for_app(msg));
        let cmds = match msg {
            Some(msg) => self.told(|app| app.as_mut().map_or_else(Vec::new, |app| app.update(msg, now))),
            None => self.told(|_| vec![]),
        };
        self.step(cmds)
    }

    fn save(&self) -> Option<Value> {
        self.app.as_ref().and_then(A::save).and_then(|saved| serde_json::to_value(saved).ok())
    }
}

/// `app` as the plugin this crate builds: `tau_sdk::app!(Chat);`.
#[macro_export]
macro_rules! app {
    ($app:ty) => {
        #[cfg(target_arch = "wasm32")]
        type __TauApp = $app;

        #[cfg(target_arch = "wasm32")]
        mod __tau_guest {
            use $crate::protocol::Plugin as _;

            wit_bindgen::generate!({
                inline: "package tau:plugin@0.1.0;
                world app {
                  export manifest: func() -> string;
                  export init: func(given: string, now: u64) -> string;
                  export update: func(msg: string, now: u64) -> string;
                  export save: func() -> option<string>;
                }",
            });

            thread_local! {
                static RUNTIME: std::cell::RefCell<$crate::Runtime<super::__TauApp>> = std::cell::RefCell::default();
            }

            fn answer(step: $crate::protocol::Step) -> String {
                $crate::serde_json::to_string(&step).unwrap_or_else(|_| "{\"cmds\":[],\"view\":null}".into())
            }

            struct Exported;

            impl Guest for Exported {
                fn manifest() -> String {
                    $crate::serde_json::to_string(&<super::__TauApp as $crate::App>::manifest()).unwrap_or_default()
                }

                fn init(given: String, now: u64) -> String {
                    let flags = $crate::serde_json::from_str(&given).unwrap_or_default();
                    answer(RUNTIME.with_borrow_mut(|runtime| runtime.init(flags, now)))
                }

                fn update(msg: String, now: u64) -> String {
                    answer(RUNTIME.with_borrow_mut(|runtime| match $crate::serde_json::from_str(&msg) {
                        Ok(msg) => runtime.update(msg, now),
                        Err(_) => runtime.step(vec![]),
                    }))
                }

                fn save() -> Option<String> {
                    RUNTIME.with_borrow(|runtime| runtime.save()).map(|saved| saved.to_string())
                }
            }

            export!(Exported);
        }
    };
}

#[cfg(test)]
mod tests;
