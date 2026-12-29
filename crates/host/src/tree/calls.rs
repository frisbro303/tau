//! Commands used: each is told the one instance of the plugin that gives it, started the first
//! time one of its commands is used (with props `{"resident": true}`), and not a session. That instance answers whenever it's
//! ready, with `Reply`s, which go back to whoever used it; it's told when the call is given up
//! on (`Stopped`), and when one that used it is gone (`Left`). While it answers, it may use
//! commands as the one that called it (`UseWithin`): no more than that one may.
//!
//! An instance's agents are the `agent` plugin's: the tree opens them for it with a call that
//! goes on as long as they do, and what's said on it is the agents' news (`Msg::Agent`s, the
//! model they're on, whether a turn runs, and what's to be saved of them).

use serde_json::json;
use tau_protocol::Part;

use super::*;

/// A command in use.
#[derive(Clone)]
pub(super) struct Pending {
    /// Who's told what it says, and by its own number for the call; none, and it's the tree's.
    to: Option<(Id, u64)>,
    /// Whom it's used as.
    caller: Id,
    provider: Id,
    /// It changes files, if it's done.
    changes: bool,
    agents: bool,
}

impl Tree {
    pub fn may(&self, at: Id, command: &str) -> bool {
        self.instances.get(&at).is_some_and(|instance| instance.uses.takes(command))
    }

    /// `command` used by `to` (its number for the call with it) as `caller`, if `caller` may.
    pub(super) fn use_as(&mut self, to: (Id, u64), caller: Id, command: String, input: Value) {
        if !self.may(caller, &command) {
            let why = format!("it may not use `{command}`: its plugin's manifest doesn't list it in `uses`");
            return self.queue.push_back((to.0, Msg::Reply { call: to.1, part: Part::Done(Err(why)) }));
        }
        if command.starts_with("agent.") {
            self.open_agents(caller);
        }
        if let Err(why) = self.call(Some(to), caller, &command, input, false) {
            self.queue.push_back((to.0, Msg::Reply { call: to.1, part: Part::Done(Err(why)) }));
        }
    }

    /// `command`, told its plugin's instance, for `caller`: whoever may use it's been checked.
    fn call(&mut self, to: Option<(Id, u64)>, caller: Id, command: &str, input: Value, agents: bool) -> Result<u64, String> {
        let provider = self.provider(command)?;
        self.next_call += 1;
        let call = self.next_call;
        let changes = matches!(command, "files.write" | "files.edit" | "shell.bash") && input["dry"] != true;
        self.pending.insert(call, Pending { to, caller, provider, changes, agents });
        let own = command.split_once('.').map_or(command, |(_, own)| own).to_string();
        self.queue.push_back((provider, Msg::Used { call, command: own, input, caller }));
        Ok(call)
    }

    /// The instance of the plugin that gives `command`: started, if it isn't yet.
    fn provider(&mut self, command: &str) -> Result<Id, String> {
        if !crate::commands::exists(command) {
            return Err(format!("there's no command `{command}`"));
        }
        let plugin = command.split_once('.').map_or(command, |(plugin, _)| plugin).to_string();
        if let Some(&id) = self.providers.get(&plugin).filter(|id| self.instances.get(id).is_some_and(|instance| !instance.closing)) {
            return Ok(id);
        }
        let (opened, from) = match crate::bundled::open(&plugin) {
            Some(opened) => (opened, None),
            None => {
                let available = crate::plugins::named(&plugin).ok_or(format!("there's no plugin `{plugin}`"))?;
                if !available.allowed() {
                    return Err(format!("the plugin `{plugin}` isn't installed"));
                }
                (Box::new(available.open()) as Box<dyn Plugin + Send>, Some(available))
            }
        };
        let props = json!({ "resident": true });
        let (id, saved) = self.make(Opening { from, props, thread: self.threads, ..Opening::of(opened) }, None);
        if let Some(instance) = self.instances.get_mut(&id) {
            instance.resident = true;
        }
        self.providers.insert(plugin, id);
        self.opened(id, saved);
        Ok(id)
    }

    /// What `at` says of one of its commands' `call`: told whoever used it.
    pub(super) fn replied(&mut self, at: Id, call: u64, part: Part) {
        let Some(pending) = self.pending.get(&call).filter(|pending| pending.provider == at).cloned() else { return };
        let done = matches!(part, Part::Done(_));
        if done {
            self.pending.remove(&call);
            if pending.changes && matches!(part, Part::Done(Ok(_))) {
                let others: Vec<Id> = self.instances.keys().copied().filter(|id| *id != pending.caller).collect();
                self.queue.extend(others.into_iter().map(|id| (id, Msg::FilesChanged)));
            }
        }
        match (pending.agents, part) {
            (true, Part::Data(news)) => self.agents_said(pending.caller, news),
            (true, Part::Done(_)) => {
                if let Some(instance) = self.instances.get_mut(&pending.caller) {
                    (instance.agents, instance.working) = (None, false);
                }
            }
            (false, part) => {
                if let Some((to, theirs)) = pending.to {
                    self.queue.push_back((to, Msg::Reply { call: theirs, part }));
                }
            }
        }
    }

    /// `at`, answering a `call`, uses `command` as the one that called it.
    pub(super) fn use_within(&mut self, at: Id, within: u64, call: u64, command: String, input: Value) {
        match self.pending.get(&within).filter(|pending| pending.provider == at).map(|pending| pending.caller) {
            Some(caller) => self.use_as((at, call), caller, command, input),
            None => {
                let why = "it's used within a call it isn't answering".to_string();
                self.queue.push_back((at, Msg::Reply { call, part: Part::Done(Err(why)) }));
            }
        }
    }

    /// `at` gives up on its `call`: what answers it is told.
    pub(super) fn stop_call(&mut self, at: Id, call: u64) {
        let found = self.pending.iter().find(|(_, pending)| pending.to == Some((at, call))).map(|(&g, pending)| (g, pending.provider));
        if let Some((g, provider)) = found {
            self.queue.push_back((provider, Msg::Stopped(g)));
        }
    }

    /// The calls `at` made, given up on: it's gone, or its plugin's another. Calls to it, if it's
    /// gone, fail.
    pub(super) fn forget_calls(&mut self, at: Id, gone: bool) {
        let made: Vec<(u64, Id)> =
            self.pending.iter().filter(|(_, pending)| pending.to.is_some_and(|(to, _)| to == at)).map(|(&g, p)| (g, p.provider)).collect();
        for (g, provider) in made {
            self.pending.remove(&g);
            self.queue.push_back((provider, Msg::Stopped(g)));
        }
        let to_it: Vec<u64> = self.pending.iter().filter(|(_, pending)| pending.provider == at).map(|(&g, _)| g).collect();
        for g in to_it {
            self.replied(at, g, Part::Done(Err("its plugin stopped".into())));
        }
        if gone {
            self.providers.retain(|_, provider| *provider != at);
            let providers: Vec<Id> = self.providers.values().copied().collect();
            self.queue.extend(providers.into_iter().map(|provider| (provider, Msg::Left(at))));
        }
    }

    /// Its agents, opened if they aren't: on the model it was opened with, or as they were saved.
    pub(super) fn open_agents(&mut self, at: Id) {
        let Some(instance) = self.instances.get(&at).filter(|instance| instance.agents.is_none()) else { return };
        let input = json!({ "wanted": instance.wanted, "restoring": instance.agent_saved });
        match self.call(None, at, "agent.open", input, true) {
            Ok(call) => {
                if let Some(instance) = self.instances.get_mut(&at) {
                    instance.agents = Some(call);
                }
            }
            Err(why) => self.queue.push_back((at, Msg::Failed(format!("Its agents couldn't be opened: {why}")))),
        }
    }

    /// One of its agents' commands, the tree's own: what it says comes with their news.
    pub(super) fn tell_agents(&mut self, at: Id, command: &str, input: Value) {
        if self.instances.get(&at).is_some_and(|instance| instance.agents.is_some()) {
            self.call(None, at, command, input, false).ok();
        }
    }

    /// What its agents' plugin says of them.
    fn agents_said(&mut self, at: Id, news: Value) {
        if let (Some(agent), Ok(heard)) = (news["agent"].as_u64(), serde_json::from_value(news["heard"].clone())) {
            self.queue.push_back((at, Msg::Agent(agent as tau_protocol::AgentId, heard)));
        }
        let Some(instance) = self.instances.get_mut(&at) else { return };
        if let Some(working) = news["working"].as_bool() {
            instance.working = working;
        }
        if let Some(model) = news["model"].as_str().filter(|model| !model.is_empty()) {
            instance.model = model.to_string();
        }
        if let Some(saved) = news.get("saved") {
            instance.agent_saved = saved.clone();
        }
    }
}
