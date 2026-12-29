//! Commands used: each is told the one instance of the plugin that gives it, started the first
//! time one of its commands is used (`resident`, and not a session). That instance answers
//! whenever it's ready, with `Reply`s, which go back to whoever used it; it's told when the call
//! is given up on (`Stopped`), and when one that used it closes (`Left`). While it answers, it may
//! use commands as the one that called it (`UseWithin`): no more than that one may.
//!
//! For those that use it, it may say what it's doing (`Doing`: shown on their sessions), keep
//! what's to be saved with their sessions (`Keep`, given back as `Kept` when they're resumed),
//! and, if it's built into tau, tell them what it likes (`Tell`): how an agent's news comes.

use serde_json::Value;
use tau_protocol::{Doing, Error, ErrorKind, Msg, Part, Plugin};

use super::{Id, Opening, Tree};

/// A command in use.
#[derive(Clone)]
pub(super) struct Pending {
    /// Who's told what it says, and by its own number for the call.
    to: (Id, u64),
    /// Whom it's used as.
    caller: Id,
    provider: Id,
    /// It changes files, if it's done.
    changes: bool,
}

impl Tree {
    pub fn may(&self, at: Id, command: &str) -> bool {
        self.instances.get(&at).is_some_and(|instance| instance.uses.takes(command))
    }

    /// `command` used by `to` (its number for the call with it) as `caller`, if `caller` may.
    pub(super) fn use_as(&mut self, to: (Id, u64), caller: Id, command: String, input: Value) {
        if let Err(why) = self.call(to, caller, &command, input) {
            self.queue.push_back((to.0, Msg::Reply { call: to.1, part: Part::Done(Err(why)) }));
        }
    }

    /// `command`, told its plugin's instance, for `caller`, if it may.
    fn call(&mut self, to: (Id, u64), caller: Id, command: &str, mut input: Value) -> Result<(), Error> {
        if !self.may(caller, command) {
            return Err(Error::new(ErrorKind::Refused, format!("it may not use `{command}`: its plugin's manifest doesn't list it in `uses`")));
        }
        let listed = crate::commands::find(command).ok_or_else(|| Error::new(ErrorKind::NoCommand, format!("there's no command `{command}`")))?;
        if listed.command.given {
            self.give(caller, &listed, &mut input);
        }
        let provider = self.provider(listed.plugin())?;
        self.next_call += 1;
        let call = self.next_call;
        let changes = listed.command.changes && !(listed.command.dry && input["dry"] == true);
        self.pending.insert(call, Pending { to, caller, provider, changes });
        self.queue.push_back((provider, Msg::Used { call, command: listed.command.name, input, caller }));
        Ok(())
    }

    /// What a command that's given it is given: the commands `caller` may use, but those of the
    /// command's own plugin, and every skill there is.
    fn give(&self, caller: Id, listed: &crate::commands::Listed, input: &mut Value) {
        let commands: Vec<Value> = crate::commands::listed()
            .iter()
            .filter(|other| other.plugin() != listed.plugin() && !other.command.hidden && self.may(caller, &other.name))
            .map(crate::commands::Listed::described)
            .collect();
        if !input.is_object() {
            *input = Value::Object(Default::default());
        }
        input["commands"] = Value::Array(commands);
        input["skills"] = serde_json::to_value(&crate::plugins::loaded().skills).unwrap_or_default();
    }

    /// The instance of `plugin` its commands are told: started, if it isn't yet.
    fn provider(&mut self, plugin: &str) -> Result<Id, Error> {
        if let Some(&id) = self.providers.get(plugin).filter(|id| self.instances.get(id).is_some_and(|instance| !instance.closing)) {
            return Ok(id);
        }
        let (opened, from) = match crate::bundled::open(plugin) {
            Some(opened) => (opened, None),
            None => {
                let available = crate::plugins::named(plugin).ok_or_else(|| Error::new(ErrorKind::NoCommand, format!("there's no plugin `{plugin}`")))?;
                if !available.allowed() {
                    return Err(Error::new(ErrorKind::Unavailable, format!("the plugin `{plugin}` isn't installed")));
                }
                (Box::new(available.open()) as Box<dyn Plugin + Send>, Some(available))
            }
        };
        let (id, saved) = self.make(Opening { from, thread: self.threads, ..Opening::of(opened) }, None);
        if let Some(instance) = self.instances.get_mut(&id) {
            instance.resident = true;
        }
        self.providers.insert(plugin.to_string(), id);
        self.opened(id, saved);
        Ok(id)
    }

    /// What `at` says of one of its commands' `call`: told whoever used it.
    pub(super) fn replied(&mut self, at: Id, call: u64, part: Part) {
        let Some(pending) = self.pending.get(&call).filter(|pending| pending.provider == at).cloned() else { return };
        if matches!(part, Part::Done(_)) {
            self.pending.remove(&call);
            if pending.changes && matches!(part, Part::Done(Ok(_))) {
                let others: Vec<Id> = self.instances.keys().copied().filter(|id| *id != pending.caller).collect();
                self.queue.extend(others.into_iter().map(|id| (id, Msg::FilesChanged)));
            }
        }
        self.queue.push_back((pending.to.0, Msg::Reply { call: pending.to.1, part }));
    }

    /// `at`, answering a `call`, uses `command` as the one that called it.
    pub(super) fn use_within(&mut self, at: Id, within: u64, call: u64, command: String, input: Value) {
        match self.pending.get(&within).filter(|pending| pending.provider == at).map(|pending| pending.caller) {
            Some(caller) => self.use_as((at, call), caller, command, input),
            None => {
                let why = Error::new(ErrorKind::Refused, "it's used within a call it isn't answering");
                self.queue.push_back((at, Msg::Reply { call, part: Part::Done(Err(why)) }));
            }
        }
    }

    /// `at` gives up on its `call`: what answers it is told.
    pub(super) fn stop_call(&mut self, at: Id, call: u64) {
        let found = self.pending.iter().find(|(_, pending)| pending.to == (at, call)).map(|(&g, pending)| (g, pending.provider));
        if let Some((g, provider)) = found {
            self.queue.push_back((provider, Msg::Stopped(g)));
        }
    }

    /// The calls `at` made, given up on: it's gone, or its plugin's another. Calls to it fail.
    pub(super) fn forget_calls(&mut self, at: Id) {
        let made: Vec<(u64, Id)> = self.pending.iter().filter(|(_, pending)| pending.to.0 == at).map(|(&g, p)| (g, p.provider)).collect();
        for (g, provider) in made {
            self.pending.remove(&g);
            self.queue.push_back((provider, Msg::Stopped(g)));
        }
        let to_it: Vec<u64> = self.pending.iter().filter(|(_, pending)| pending.provider == at).map(|(&g, _)| g).collect();
        for g in to_it {
            self.replied(at, g, Part::Done(Err("its plugin stopped".into())));
        }
        for instance in self.instances.values_mut() {
            instance.doing.remove(&at);
        }
    }

    /// `at` is gone: it's no plugin's caller.
    pub(super) fn gone(&mut self, at: Id) {
        self.forget_calls(at);
        self.providers.retain(|_, provider| *provider != at);
    }

    /// `at` is closing: every plugin it may have used is told so.
    pub(super) fn leaving(&mut self, at: Id) {
        let providers: Vec<Id> = self.providers.values().copied().filter(|provider| *provider != at).collect();
        self.queue.extend(providers.into_iter().map(|provider| (provider, Msg::Left(at))));
    }

    /// What it kept for those that used it, given back to it: started, if it isn't.
    pub(super) fn give_back(&mut self, caller: Id) {
        let kept: Vec<(String, Value)> = self.instances.get(&caller).map(|instance| instance.kept.clone().into_iter().collect()).unwrap_or_default();
        for (plugin, value) in kept {
            match self.provider(&plugin) {
                Ok(provider) => self.queue.push_back((provider, Msg::Kept { caller, value })),
                Err(why) => eprintln!("tau: what {plugin} kept for a session couldn't be given back: {why}"),
            }
        }
    }

    /// Whether `at` is the one instance of a plugin its commands are told, and `caller` there.
    fn serves(&self, at: Id, caller: Id) -> bool {
        self.instances.get(&at).is_some_and(|instance| instance.resident) && self.instances.contains_key(&caller)
    }

    /// `at` tells `caller` `msg`: if it's built into tau.
    pub(super) fn tell_caller(&mut self, at: Id, caller: Id, msg: Msg) {
        if self.serves(at, caller) && self.instances.get(&at).is_some_and(|instance| instance.from.is_none()) {
            self.queue.push_back((caller, msg));
        }
    }

    /// What `at` is doing for `caller`: its turn's end, if the caller's not shown, is for the user
    /// to see.
    pub(super) fn doing(&mut self, at: Id, caller: Id, doing: Doing) {
        if !self.serves(at, caller) {
            return;
        }
        let was = self.working_in(caller);
        let shown = self.is_shown(caller);
        let Some(instance) = self.instances.get_mut(&caller) else { return };
        match doing {
            Doing::Nothing => drop(instance.doing.remove(&at)),
            doing => drop(instance.doing.insert(at, doing)),
        }
        if was
            && !self.working_in(caller)
            && !shown
            && let Some(instance) = self.instances.get_mut(&caller)
        {
            instance.unseen = true;
        }
    }

    /// What `at` keeps for `caller`, to be saved with its session.
    pub(super) fn keep(&mut self, at: Id, caller: Id, value: Value) {
        if !self.serves(at, caller) {
            return;
        }
        let plugin = self.instances[&at].plugin().to_string();
        if let Some(instance) = self.instances.get_mut(&caller) {
            instance.kept.insert(plugin, value);
        }
    }
}
