//! Commands: what plugins give, used by instances and their agents. Tau's own (native, built
//! in) and the plugins' (in a fresh instance of theirs) are all `<plugin>.<name>`, and are used
//! the same way: an instance may use those its plugin's manifest lists, which the user accepted
//! when they installed it; any other is refused. What a command says comes back as it says it.

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock, Weak};

use serde_json::Value;
use tau_natives::{Call, Native};
use tau_protocol::{Command, Msg, Part};

use crate::agent::Agents;
use crate::plugins::{Loaded, Provided};
use crate::tree::{Event, Id, Inbox};

/// What an instance may use.
#[derive(Clone, Debug, PartialEq)]
pub enum Uses {
    All,
    /// Those its manifest lists: full names, or `<plugin>.*`.
    Listed(Vec<String>),
}

impl Uses {
    pub fn takes(&self, command: &str) -> bool {
        match self {
            Uses::All => true,
            Uses::Listed(listed) => tau_protocol::uses(listed, command),
        }
    }
}

/// A command there is.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    /// `<plugin>.<name>`.
    pub name: String,
    pub command: Command,
    /// What its plugin can do, whichever of its commands is used.
    pub can: String,
}

/// Where a command is: a native plugin, by its own name for it, or of the plugins' loaded.
enum Found {
    Native(Arc<dyn Native>, String),
    Plugin(usize),
}

pub struct Router {
    natives: Vec<Arc<dyn Native>>,
    pub shell: Arc<tau_natives::shell::Shell>,
    pub agents: Arc<Agents>,
    inbox: Inbox,
    uses: RwLock<HashMap<Id, Uses>>,
}

impl Router {
    pub fn new(inbox: Inbox) -> Arc<Self> {
        Arc::new_cyclic(|me: &Weak<Router>| {
            let shell = Arc::new(tau_natives::shell::Shell::default());
            let agents = Arc::new(Agents::new(me.clone(), inbox.clone()));
            let mut natives: Vec<Arc<dyn Native>> = tau_natives::all().into_iter().filter(|native| native.name() != "shell").collect();
            natives.push(shell.clone());
            natives.push(agents.clone());
            Router { natives, shell, agents, inbox, uses: RwLock::default() }
        })
    }

    /// What instance `at` may use, from now on.
    pub fn admit(&self, at: Id, uses: Uses) {
        self.uses.write().unwrap_or_else(|e| e.into_inner()).insert(at, uses);
    }

    /// Instance `at` is gone: what it started goes too.
    pub fn closed(&self, at: Id) {
        self.uses.write().unwrap_or_else(|e| e.into_inner()).remove(&at);
        for native in &self.natives {
            native.closed(at);
        }
    }

    /// Tau quits.
    pub fn stop(&self) {
        for native in &self.natives {
            native.stop();
        }
    }

    pub fn may(&self, at: Id, command: &str) -> bool {
        self.uses.read().unwrap_or_else(|e| e.into_inner()).get(&at).is_some_and(|uses| uses.takes(command))
    }

    /// Every command there is: tau's own, then the plugins'.
    pub fn listed(&self) -> Vec<Listed> {
        let mut all: Vec<Listed> = self
            .natives
            .iter()
            .flat_map(|native| {
                native.provides().into_iter().map(|command| Listed { name: format!("{}.{}", native.name(), command.name), command, can: native.can().into() })
            })
            .collect();
        for provided in &crate::plugins::loaded().commands {
            let command =
                Command { name: provided.own.clone(), description: provided.description.clone(), input: provided.schema.clone(), asks: provided.asks };
            let can = match provided.uses.as_slice() {
                [] => "nothing but what it is".to_string(),
                uses => format!("use {}", uses.join(", ")),
            };
            all.push(Listed { name: provided.name.clone(), command, can });
        }
        all
    }

    /// What using `command` can do at most, for the user deciding to install what uses it.
    pub fn bound(&self, command: &str) -> String {
        let plugin = command.split_once('.').map_or(command, |(plugin, _)| plugin);
        if let Some(native) = self.natives.iter().find(|native| native.name() == plugin) {
            return format!("{}: it can {}", native.name(), native.can());
        }
        match crate::plugins::named(plugin).and_then(|plugin| plugin.read_manifest()) {
            Some(manifest) if manifest.uses.is_empty() => format!("{plugin}: it can do nothing but what it is"),
            Some(manifest) => format!("{plugin}: it can use {}", manifest.uses.join(", ")),
            None => format!("{plugin}: which isn't installed"),
        }
    }

    /// A use of `command` by instance `at`, its `call`: what it says is told it as `Reply`s.
    /// Quick ones are answered now, on this thread, in order; the rest on a thread each.
    pub fn start(self: &Arc<Self>, at: Id, call: u64, command: String, input: Value, stop: Arc<AtomicBool>) {
        let reply = {
            let inbox = self.inbox.clone();
            move |part: Part| {
                inbox.send(Event::Told(at, Msg::Reply { call, part }));
            }
        };
        if !self.may(at, &command) {
            return reply(Part::Done(Err(format!("it may not use `{command}`: its plugin's manifest doesn't list it in `uses`"))));
        }
        let quick =
            command.split_once('.').and_then(|(plugin, own)| self.natives.iter().find(|native| native.name() == plugin).map(|native| native.quick(own)));
        if quick == Some(true) {
            let said = self.run(at, &command, input, &stop, &|data| reply(Part::Data(data)));
            return reply(Part::Done(said));
        }
        let router = self.clone();
        std::thread::spawn(move || {
            let said = router.run(at, &command, input, &stop, &|data| reply(Part::Data(data)));
            reply(Part::Done(said));
        });
    }

    /// `command` used by `at`, if it may: what it says last; what it says before goes to `data`.
    pub fn use_as(&self, at: Id, command: &str, input: Value, stop: &AtomicBool, data: &(dyn Fn(Value) + Sync)) -> Result<Value, String> {
        if !self.may(at, command) {
            return Err(format!("there's no command `{command}` here"));
        }
        self.run(at, command, input, stop, data)
    }

    fn find(&self, command: &str, loaded: &Loaded) -> Option<Found> {
        let (plugin, own) = command.split_once('.')?;
        if let Some(native) = self.natives.iter().find(|native| native.name() == plugin) {
            return Some(Found::Native(native.clone(), own.to_string()));
        }
        loaded.commands.iter().position(|provided| provided.name == command).map(Found::Plugin)
    }

    /// `command`, used for `at`: whoever may use it's been checked.
    fn run(&self, at: Id, command: &str, input: Value, stop: &AtomicBool, data: &(dyn Fn(Value) + Sync)) -> Result<Value, String> {
        let loaded = crate::plugins::loaded();
        let changes = matches!(command, "files.write" | "files.edit" | "shell.bash") && input["dry"] != true;
        let said = match self.find(command, &loaded) {
            None => Err(format!("there's no command `{command}`")),
            Some(Found::Native(native, own)) => {
                let call = Call { caller: at, command: &own, input, stop, data };
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| native.call(call)))
                    .unwrap_or_else(|_| Err(format!("`{command}` failed: tau's {} plugin crashed", native.name())))
            }
            Some(Found::Plugin(at_)) => {
                let provided: &Provided = &loaded.commands[at_];
                let uses = Uses::Listed(provided.uses.clone());
                let run = |command: &str, input: Value| match uses.takes(command) {
                    true => self.run(at, command, input, stop, &|_| {}),
                    false => Err(format!("{} may not use `{command}`: its manifest doesn't list it", provided.plugin.name)),
                };
                let (said, starts) = provided.call(&input, stop, &run, data);
                for (plugin, props) in starts {
                    self.inbox.send(Event::Start(plugin, props));
                }
                said
            }
        };
        if changes && said.is_ok() {
            self.inbox.send(Event::Changed(at));
        }
        said
    }

    /// A use of `command`, in a line, for the user.
    pub fn summary(&self, command: &str, input: &Value) -> String {
        let (plugin, own) = command.split_once('.').unwrap_or((command, ""));
        match self.natives.iter().find(|native| native.name() == plugin) {
            Some(native) => native.summary(own, input),
            None => tau_natives::first_string(input),
        }
    }
}
