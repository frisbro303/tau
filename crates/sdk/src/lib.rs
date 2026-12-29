//! A plugin, the Elm way: its state (the `App`), how it changes with what happens (`update`,
//! which says what it asks for), and how it is (`view`), whole, which tau makes the world match.
//! `app!` makes one a plugin tau runs. What waits can be written as `async` ([`tasks`]).

pub mod tasks;
pub mod typst;

use std::collections::HashMap;

use serde_json::Value;

pub use serde_json;
pub use tau_protocol as protocol;
use tau_protocol::{Agent, AgentId, BlockId, Cmd, Flags, Heard, Manifest, Msg, Node, PROTOCOL, Part, Plugin, Shown, Step, View};

pub trait App: Sized {
    fn manifest() -> Manifest;
    fn init(flags: Flags) -> (Self, Vec<Cmd>);
    fn update(&mut self, msg: Msg, now: u64) -> Vec<Cmd>;
    fn view(&self) -> View;
    /// The agents it has, the `agent` plugin's: each set up as it's declared, and anew when that
    /// changes; one it no longer has is cancelled. What they say comes as `Msg::Agent`.
    fn agents(&self) -> Vec<Agent> {
        vec![]
    }
    fn save(&self) -> Option<String> {
        None
    }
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

    /// Calls to an app's commands, each answered from a thread of its own: what's long (a
    /// command run, a page fetched) holds up nothing else.
    #[derive(Clone, Default)]
    pub struct Working {
        stops: Arc<std::sync::Mutex<std::collections::HashMap<u64, Arc<std::sync::atomic::AtomicBool>>>>,
    }

    impl Working {
        /// `call` answered by `work`, on a thread: what it says before it's done (to `data`) as
        /// `Part::Data`, then what it says last. A panic is an error. Started from `update`.
        pub fn start<F>(&self, call: u64, work: F)
        where
            F: FnOnce(&std::sync::atomic::AtomicBool, &dyn Fn(serde_json::Value)) -> Result<serde_json::Value, String> + Send + 'static,
        {
            let Some(outbox) = current() else { return };
            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            self.stops.lock().unwrap_or_else(|e| e.into_inner()).insert(call, stop.clone());
            let stops = self.stops.clone();
            std::thread::spawn(move || {
                let data = |value| outbox.send(vec![Cmd::Reply { call, part: tau_protocol::Part::Data(value) }]);
                let said = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&stop, &data))).unwrap_or_else(|_| Err("it crashed".into()));
                stops.lock().unwrap_or_else(|e| e.into_inner()).remove(&call);
                outbox.send(vec![Cmd::Reply { call, part: tau_protocol::Part::Done(said) }]);
            });
        }

        /// `call` given up on: its work's told to stop.
        pub fn stop(&self, call: u64) {
            if let Some(stop) = self.stops.lock().unwrap_or_else(|e| e.into_inner()).remove(&call) {
                stop.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }
    }
}

/// A command, described, for a manifest's `provides`.
pub fn command(name: &str, description: &str, input: Value) -> tau_protocol::Command {
    tau_protocol::Command { name: name.into(), description: description.into(), input, ..tau_protocol::Command::default() }
}

/// The answer to a `Used` of `call`, at once.
pub fn done(call: u64, said: Result<Value, String>) -> Cmd {
    Cmd::Reply { call, part: tau_protocol::Part::Done(said) }
}

/// A manifest of `name`'s, of this protocol.
pub fn manifest(name: &str) -> Manifest {
    Manifest { name: name.into(), protocol: PROTOCOL.into(), ..Manifest::default() }
}

/// The commands an app's using: what each is for (`T`), by the number its `Use` has. Each
/// `Use` it makes has a number of its own.
#[derive(Clone, Debug)]
pub struct Calls<T> {
    next: u64,
    waiting: HashMap<u64, T>,
}

impl<T> Default for Calls<T> {
    fn default() -> Self {
        Self { next: 0, waiting: HashMap::new() }
    }
}

impl<T> Calls<T> {
    /// `command` used with `input`, for `what`.
    pub fn using(&mut self, command: &str, input: Value, what: T) -> Cmd {
        self.next += 1;
        self.waiting.insert(self.next, what);
        Cmd::Use { call: self.next, command: command.into(), input }
    }

    /// What `call` is for, while it's going on.
    pub fn of(&self, call: u64) -> Option<&T> {
        self.waiting.get(&call)
    }

    /// What `call` was for, now it's done.
    pub fn done(&mut self, call: u64) -> Option<T> {
        self.waiting.remove(&call)
    }

    /// Those going on for which `pick` holds, given up on: told no more.
    pub fn stop(&mut self, pick: impl Fn(&T) -> bool) -> Vec<Cmd> {
        let stopped: Vec<u64> = self.waiting.iter().filter(|(_, what)| pick(what)).map(|(call, _)| *call).collect();
        stopped
            .into_iter()
            .map(|call| {
                self.waiting.remove(&call);
                Cmd::Stop(call)
            })
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    /// Each use in `cmds` not yet numbered (its call 0) numbered, for what `what` makes of its
    /// command and input; one it makes nothing of stays 0, its reply not heard.
    pub fn number(&mut self, cmds: &mut [Cmd], what: impl Fn(&str, &Value) -> Option<T>) {
        for cmd in cmds {
            if let Cmd::Use { call: call @ 0, command, input } = cmd
                && let Some(what) = what(command, input)
            {
                self.next += 1;
                self.waiting.insert(self.next, what);
                *call = self.next;
            }
        }
    }
}

/// Files, through tau's `files` plugin: each use unnumbered, for [`Calls::number`].
pub mod files {
    use serde_json::json;
    use tau_protocol::Cmd;

    fn using(command: &str, input: serde_json::Value) -> Cmd {
        Cmd::Use { call: 0, command: format!("files.{command}"), input }
    }

    /// The text at `path`, whole.
    pub fn read(path: &str) -> Cmd {
        using("read", json!({ "path": path, "whole": true }))
    }

    /// The bytes at `path`, in base64.
    pub fn read_bytes(path: &str) -> Cmd {
        using("read", json!({ "path": path, "bytes": true }))
    }

    pub fn write(path: &str, text: &str) -> Cmd {
        using("write", json!({ "path": path, "content": text }))
    }

    /// `text` put at the end of `path`, made if it isn't there.
    pub fn append(path: &str, text: &str) -> Cmd {
        using("write", json!({ "path": path, "content": text, "append": true }))
    }

    /// The path a use of `files.*` is of.
    pub fn path(input: &serde_json::Value) -> String {
        input["path"].as_str().unwrap_or_default().to_string()
    }

    /// What a read said: its text.
    pub fn text(said: Result<serde_json::Value, String>) -> Result<String, String> {
        said.and_then(|said| said.as_str().map(str::to_string).ok_or("not text".into()))
    }
}

/// An app's answer to a `Used` of one of its commands, `call`: what it says, last.
pub fn reply(call: u64, said: Result<String, String>) -> Cmd {
    Cmd::Reply { call, part: tau_protocol::Part::Done(said.map(Value::String)) }
}

/// Its agent `agent` asked to `command` (`run`, `cancel`, `steer`, …), with `fields` beside
/// which agent: what comes of it is told as `Msg::Agent`, so its reply (of call 0) needn't be.
pub fn to_agent(agent: tau_protocol::AgentId, command: &str, fields: Value) -> Cmd {
    let mut input = match fields {
        Value::Object(map) => Value::Object(map),
        _ => serde_json::json!({}),
    };
    input["agent"] = serde_json::json!(agent);
    Cmd::Use { call: 0, command: format!("agent.{command}"), input }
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
    sent: HashMap<BlockId, (bool, Node)>,
    agents: Vec<Agent>,
    tasks: tasks::Shared,
    /// Its agents' setups and cancels going on, by their numbers.
    setting: HashMap<u64, AgentId>,
    next: u64,
}

impl<A: App> Default for Runtime<A> {
    fn default() -> Self {
        Self { app: None, name: A::manifest().name, sent: HashMap::new(), agents: vec![], tasks: tasks::Shared::default(), setting: HashMap::new(), next: OWN_CALLS }
    }
}

impl<A: App> Runtime<A> {
    pub fn app(&self) -> Option<&A> {
        self.app.as_ref()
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

    /// Its agents, from now on: each new or changed one set up, each gone cancelled.
    fn set_up(&mut self, agents: Vec<Agent>) -> Vec<Cmd> {
        let had = std::mem::replace(&mut self.agents, agents);
        let mut cmds = vec![];
        for agent in self.agents.clone().into_iter().filter(|agent| !had.contains(agent)) {
            cmds.push(self.use_for(agent.id, "agent.setup", serde_json::json!({ "agent": agent.id, "setup": agent.setup })));
        }
        let gone: Vec<AgentId> = had.iter().filter(|had| !self.agents.iter().any(|agent| agent.id == had.id)).map(|had| had.id).collect();
        for gone in gone {
            cmds.push(self.use_for(gone, "agent.cancel", serde_json::json!({ "agent": gone })));
        }
        cmds
    }

    fn use_for(&mut self, agent: AgentId, command: &str, input: Value) -> Cmd {
        self.next += 1;
        self.setting.insert(self.next, agent);
        Cmd::Use { call: self.next, command: command.into(), input }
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
        let cmds = self.told(|app| {
            let (started, cmds) = A::init(flags);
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

    fn save(&self) -> Option<String> {
        self.app.as_ref().and_then(A::save)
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
                    RUNTIME.with_borrow(|runtime| runtime.save())
                }
            }

            export!(Exported);
        }
    };
}

#[cfg(test)]
mod tests;
