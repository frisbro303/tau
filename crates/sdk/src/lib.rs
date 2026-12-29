//! A plugin, the Elm way: its state (the `App`), how it changes with what happens (`update`,
//! which says what it asks for), and how it is (`view`), whole, which tau makes the world match.
//! `app!` makes one a plugin tau runs.

pub mod typst;

use std::collections::HashMap;

use serde_json::Value;

pub use serde_json;
pub use tau_protocol as protocol;
use tau_protocol::{BlockId, Cmd, Flags, Manifest, Msg, Node, PROTOCOL, Plugin, Shown, Step, View};

pub trait App: Sized {
    fn manifest() -> Manifest;
    fn init(flags: Flags) -> (Self, Vec<Cmd>);
    fn update(&mut self, msg: Msg, now: u64) -> Vec<Cmd>;
    fn view(&self) -> View;
    fn save(&self) -> Option<String> {
        None
    }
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

/// An `App`, run as a plugin: what it shows is told whole but for blocks as they were last told.
/// A block the app gives without its node (it knows it's unchanged) stays as it was.
pub struct Runtime<A: App> {
    app: Option<A>,
    name: String,
    sent: HashMap<BlockId, (bool, Node)>,
}

impl<A: App> Default for Runtime<A> {
    fn default() -> Self {
        Self { app: None, name: A::manifest().name, sent: HashMap::new() }
    }
}

impl<A: App> Runtime<A> {
    pub fn app(&self) -> Option<&A> {
        self.app.as_ref()
    }

    pub fn step(&mut self, cmds: Vec<Cmd>) -> Step {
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
}

impl<A: App> Plugin for Runtime<A> {
    fn name(&self) -> &str {
        &self.name
    }

    fn init(&mut self, flags: Flags, _now: u64) -> Step {
        let (app, cmds) = A::init(flags);
        self.app = Some(app);
        self.sent.clear();
        self.step(cmds)
    }

    fn update(&mut self, msg: Msg, now: u64) -> Step {
        let cmds = match &mut self.app {
            Some(app) => app.update(msg, now),
            None => vec![],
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
