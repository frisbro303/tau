//! The instances an instance owns, as its plugin declares them, and in the window those
//! presented; closing them, and being closed.

use tau_protocol::{Listed, Offered, Place};

use super::*;

impl Tree {
    /// Those it owns, as its plugin declares them: started, given what's said (what it has of
    /// it), placed; those it no longer declares, closed. What can't be started, it's told is gone.
    pub(super) fn own(&mut self, at: Id, declared: Vec<Declared>) {
        let Some(instance) = self.instances.get_mut(&at) else { return };
        instance.gone.retain(|name| declared.iter().any(|wanted| wanted.id == *name));
        let dropped: Vec<String> = instance
            .children
            .iter()
            .filter(|(name, child)| child.presented.is_none() && !declared.iter().any(|wanted| wanted.id == **name))
            .map(|(name, _)| name.clone())
            .collect();
        for name in dropped {
            self.close_child(at, &name);
        }
        for wanted in &declared {
            if self.instances.get(&at).is_none_or(|instance| instance.gone.contains(&wanted.id)) {
                continue;
            }
            let wanted = Declared { grants: self.giveable(at, &wanted.grants), ..wanted.clone() };
            let Some(instance) = self.instances.get_mut(&at) else { return };
            match instance.children.get_mut(&wanted.id) {
                Some(child) if child.presented.is_none() => {
                    let had = child.declared.replace(wanted.clone()).unwrap_or_default();
                    let id = child.id;
                    if had.props != wanted.props {
                        if let Some(child) = self.instances.get_mut(&id) {
                            child.props = wanted.props.clone();
                        }
                        self.queue.push_back((id, Msg::Props(wanted.props.clone())));
                    }
                    if had.grants != wanted.grants {
                        self.give(id, wanted.grants.clone());
                    }
                    if had.place != wanted.place {
                        self.placed(at, id, &wanted, had.place == Place::Window);
                    }
                }
                Some(_) => {}
                None => {
                    if let Err(why) = self.create(at, &wanted) {
                        if let Some(instance) = self.instances.get_mut(&at) {
                            instance.gone.push(wanted.id.clone());
                        }
                        if !wanted.optional {
                            self.queue.push_back((at, Msg::Failed(why)));
                            self.queue.push_back((at, Msg::Ended(wanted.id.clone())));
                        }
                    }
                }
            }
        }
        if let Some(instance) = self.instances.get_mut(&at) {
            instance.declared = declared;
        }
    }

    /// What of `grants` it has, to give.
    fn giveable(&self, at: Id, grants: &[Grant]) -> Vec<Grant> {
        grants.iter().cloned().filter_map(|grant| powers::real(grant).ok()).filter(|grant| self.has(at, grant)).collect()
    }

    /// What its owner gives it now: its plugin's told, and what it gives those it owns is only
    /// what it still has.
    pub(super) fn give(&mut self, at: Id, grants: Vec<Grant>) {
        let Some(instance) = self.instances.get_mut(&at) else { return };
        instance.given = grants;
        let declared = instance.declared.clone();
        self.queue.push_back((at, Msg::Grants(self.grants(at))));
        self.own(at, declared);
    }

    /// One it owns, put in the window, or taken out of it: so long as it, and those it's under,
    /// may.
    fn placed(&mut self, at: Id, child: Id, wanted: &Declared, was_there: bool) {
        if at == self.root {
            return;
        }
        match wanted.place {
            Place::Window if self.may_present(at) => self.present(child, at, wanted.id.clone()),
            _ if was_there => self.withdraw(child),
            _ => {}
        }
    }

    fn may_present(&self, mut at: Id) -> bool {
        while at != self.root {
            let Some(instance) = self.instances.get(&at).filter(|instance| instance.has(&Grant::Window)) else { return false };
            let Some((owner, _)) = &instance.owner else { return false };
            at = *owner;
        }
        true
    }

    /// The root's: one another owns, shown in the window as a session of its own.
    fn present(&mut self, child: Id, owner: Id, name: String) {
        let Some(root) = self.instances.get_mut(&self.root) else { return };
        if root.children.values().any(|had| had.id == child) {
            return;
        }
        self.presented += 1;
        root.children.insert(format!("p{}", self.presented), Child { id: child, declared: None, presented: Some((owner, name)) });
    }

    fn withdraw(&mut self, child: Id) {
        if let Some(root) = self.instances.get_mut(&self.root) {
            root.children.retain(|_, shown| shown.presented.is_none() || shown.id != child);
        }
        if self.shown == Some(child) {
            self.shown = None;
        }
    }

    /// One it declares, started: what it's saved as, if it's saved; its plugin's, if not.
    fn create(&mut self, at: Id, wanted: &Declared) -> Result<(), String> {
        let session = wanted.session.or_else(|| self.instances.get(&at)?.restorable.get(&wanted.id).copied());
        // Closed a moment ago, and still stopping: it's back.
        let stopping = session.and_then(|session| self.instances.iter().find(|(_, instance)| instance.closing && instance.session == Some(session)).map(|(id, _)| *id));
        if let Some(id) = stopping {
            let instance = self.instances.get_mut(&id).expect("it's there");
            (instance.closing, instance.owner) = (false, Some((at, wanted.id.clone())));
            self.adopt(at, id, wanted);
            return Ok(());
        }
        let saved = match session {
            Some(id) => Some((id, self.store.as_ref().ok_or("there's nowhere it's saved".to_string())?.load(id).map_err(|e| format!("Couldn't resume: {e}."))?)),
            None => None,
        };
        let name = saved.as_ref().and_then(|(_, saved)| saved["plugin"].as_str()).unwrap_or(&wanted.plugin).to_string();
        let (plugin, from) = self.plugin(&name).ok_or(match saved {
            Some(_) => format!("Couldn't resume: it's a session of “{name}”, which isn't in ~/.tau/plugins/."),
            None => format!("There's no plugin “{name}”."),
        })?;
        let model = match at == self.root {
            true => self.shown.map(|shown| self.model(shown)),
            false => Some(self.model(at)),
        };
        let opening = Opening {
            plugin,
            from,
            props: wanted.props.clone(),
            given: wanted.grants.clone(),
            model: model.filter(|m| !m.is_empty()),
            saved,
            thread: self.threads,
        };
        let (id, saved) = self.make(opening, Some((at, wanted.id.clone())));
        self.adopt(at, id, wanted);
        self.opened(id, saved);
        Ok(())
    }

    /// `id` as `wanted`, its: placed as it says.
    fn adopt(&mut self, at: Id, id: Id, wanted: &Declared) {
        if let Some(instance) = self.instances.get_mut(&at) {
            instance.children.insert(wanted.id.clone(), Child { id, declared: Some(wanted.clone()), presented: None });
        }
        self.placed(at, id, wanted, false);
    }

    /// One it has, closed; one presented, closed by its owner.
    pub(super) fn close_child(&mut self, at: Id, name: &str) {
        let Some(child) = self.instances.get_mut(&at).and_then(|instance| instance.children.remove(name)) else { return };
        match child.presented {
            Some((owner, there)) => self.end_child(owner, &there),
            None => self.close(child.id),
        }
    }

    /// One it owns, closed though it declares it (from the window, say): it's told, to let it go.
    pub(super) fn end_child(&mut self, at: Id, name: &str) {
        let Some(instance) = self.instances.get_mut(&at).filter(|instance| instance.children.contains_key(name)) else { return };
        instance.gone.push(name.to_string());
        self.close_child(at, name);
        self.queue.push_back((at, Msg::Ended(name.to_string())));
    }

    /// It's closed, and all it owns: its agents stop, and it's let go of once it's done.
    fn close(&mut self, at: Id) {
        self.withdraw(at);
        let Some(instance) = self.instances.get_mut(&at) else { return };
        (instance.owner, instance.closing) = (None, true);
        let owned: Vec<String> = instance.children.iter().filter(|(_, child)| child.presented.is_none()).map(|(name, _)| name.clone()).collect();
        for name in owned {
            self.close_child(at, &name);
        }
        self.input(at, Input::Update(Msg::Closing));
        let Some(instance) = self.instances.get_mut(&at) else { return };
        instance.agents.stop();
        if instance.asking.is_some() {
            instance.ended = true;
        }
    }

    /// Those closed, done: their plugins answered that, and their turns ended.
    pub(super) fn sweep(&mut self) {
        let done: Vec<Id> = self.instances.iter().filter(|(_, instance)| instance.closing && instance.ended && !instance.agents.working()).map(|(id, _)| *id).collect();
        for id in done {
            self.instances.remove(&id);
            self.out.push(Out::Gone(id));
        }
    }

    pub(super) fn snapshot(&self) -> Vec<Open> {
        let Some(root) = self.instances.get(&self.root) else { return vec![] };
        let snapshot = |(name, child): (&String, &Child)| {
            let instance = self.instances.get(&child.id)?;
            Some(Open {
                id: name.clone(),
                description: instance.description(),
                plugin: instance.plugin().to_string(),
                working: self.working_in(child.id),
                waiting: instance.unseen && !self.working_in(child.id),
                busy: self.busy(child.id),
                blank: self.blank(child.id),
                presented: child.presented.is_some(),
                presence: instance.presence.clone(),
                session: instance.session,
            })
        };
        root.children.iter().filter_map(snapshot).collect()
    }

    /// The root's told of the sessions when they've changed.
    pub(super) fn sync(&mut self) {
        let now = self.snapshot();
        if now != self.told {
            self.told = now.clone();
            self.queue.push_back((self.root, Msg::Open(now)));
        }
    }

    fn open_sessions(&self) -> Vec<u64> {
        self.instances.values().filter(|instance| !instance.closing).filter_map(|instance| instance.session).collect()
    }

    /// What's saved, listed, and not open.
    pub(super) fn listed(&self) -> Vec<Listed> {
        let open = self.open_sessions();
        let Some(store) = &self.store else { return vec![] };
        let now = SystemTime::now();
        store
            .list()
            .into_iter()
            .filter(|s| !open.contains(&s.id) && !s.owned && s.listed)
            .map(|s| {
                let about = ago(now.duration_since(s.saved).unwrap_or_default());
                Listed { target: Target::Saved(s.id), plugin: s.plugin, description: s.description, about }
            })
            .collect()
    }

    /// The plugins' commands: of a plugin with one session, the one saved last and not open.
    pub(super) fn commands(&self) -> Vec<Offered> {
        let open = self.open_sessions();
        let saved = self.store.as_ref().map(|store| store.list()).unwrap_or_default();
        let mut all = crate::sandboxed::commands();
        for command in all.iter_mut().filter(|command| command.one) {
            command.saved = saved.iter().filter(|s| s.plugin == command.plugin && !s.owned && !open.contains(&s.id)).max_by_key(|s| s.saved).map(|s| s.id);
        }
        all
    }
}
