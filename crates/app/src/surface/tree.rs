//! The tree: the instances it owns, as its plugin declares them, and in the window those
//! presented; closing them, and being closed.

use tau_protocol::Place as Placed;

use super::*;

impl Surface {
    /// Those it owns, as its plugin declares them: started, given what's said (what it has of
    /// it), placed; those it no longer declares, closed. What can't be started, it's told is gone.
    pub(super) fn own(&mut self, declared: Vec<Declared>, window: &mut Window, cx: &mut Context<Self>) -> Vec<Msg> {
        self.gone.retain(|id| declared.iter().any(|wanted| wanted.id == *id));
        let dropped: Vec<String> =
            self.children.iter().filter(|(id, child)| child.presented.is_none() && !declared.iter().any(|wanted| wanted.id == **id)).map(|(id, _)| id.clone()).collect();
        for id in dropped {
            self.close_child(&id, window, cx);
        }
        let mut msgs = vec![];
        for wanted in &declared {
            if self.gone.contains(&wanted.id) {
                continue;
            }
            let wanted = Declared { grants: self.giveable(&wanted.grants), ..wanted.clone() };
            match self.children.get_mut(&wanted.id) {
                Some(child) if child.presented.is_none() => {
                    let had = child.declared.replace(wanted.clone()).unwrap_or_default();
                    let view = child.view.clone();
                    if had.props != wanted.props {
                        view.update(cx, |child, cx| {
                            child.props = wanted.props.clone();
                            child.tell(Msg::Props(wanted.props.clone()), window, cx);
                        });
                    }
                    if had.grants != wanted.grants {
                        view.update(cx, |child, cx| child.give(wanted.grants.clone(), window, cx));
                    }
                    if had.place != wanted.place {
                        self.placed(view, &wanted, had.place == Placed::Window, cx);
                    }
                }
                Some(_) => {}
                None => match self.create(&wanted, window, cx) {
                    Ok(offered) => msgs.extend(offered),
                    Err(why) => {
                        self.gone.push(wanted.id.clone());
                        if !wanted.optional {
                            msgs.push(Msg::Failed(why));
                            msgs.push(Msg::Ended(wanted.id.clone()));
                        }
                    }
                },
            }
        }
        self.declared = declared;
        msgs
    }

    /// What of `grants` it has, to give.
    fn giveable(&self, grants: &[Grant]) -> Vec<Grant> {
        grants.iter().cloned().filter_map(|grant| real(grant).ok()).filter(|grant| self.has(grant)).collect()
    }

    /// One it owns, put in the window, or taken out of it: so long as it may.
    fn placed(&mut self, view: Entity<Surface>, wanted: &Declared, was_there: bool, cx: &mut Context<Self>) {
        if self.root || !self.has(&Grant::Window) {
            return;
        }
        match wanted.place {
            Placed::Window => cx.emit(SurfaceEvent::Present(view, cx.entity().downgrade(), wanted.id.clone())),
            _ if was_there => cx.emit(SurfaceEvent::Withdraw(view)),
            _ => {}
        }
    }

    /// One it declares, started: what it's saved as, if it's saved; its plugin's, if not. What
    /// it offers is told.
    fn create(&mut self, wanted: &Declared, window: &mut Window, cx: &mut Context<Self>) -> Result<Option<Msg>, String> {
        let session = wanted.session.or_else(|| self.restorable.get(&wanted.id).copied());
        // Closed a moment ago, and still stopping: it's back.
        if let Some(id) = session
            && let Some(ix) = self.closing.iter().position(|child| child.view.read(cx).session == Some(id))
        {
            let view = self.closing.remove(ix).view;
            self.adopt(view.clone(), wanted.id.clone(), Some(wanted.clone()), None, window, cx);
            self.placed(view, wanted, false, cx);
            return Ok(None);
        }
        let saved = match session {
            Some(id) => Some((id, store().ok_or("there's nowhere it's saved".to_string())?.load(id).map_err(|e| format!("Couldn't resume: {e}."))?)),
            None => None,
        };
        let name = saved.as_ref().and_then(|(_, saved)| saved["plugin"].as_str()).unwrap_or(&wanted.plugin).to_string();
        let (plugin, from) = plugin(&name).ok_or(match saved {
            Some(_) => format!("Couldn't resume: it's a session of “{name}”, which isn't in ~/.tau/plugins/."),
            None => format!("There's no plugin “{name}”."),
        })?;
        let model = match self.root {
            true => self.focused.as_ref().and_then(|id| self.children.get(id)).map(|child| child.view.read(cx).model(cx)),
            false => Some(self.model(cx)),
        };
        let opening = Opening { plugin, from, props: wanted.props.clone(), given: wanted.grants.clone(), model: model.filter(|m| !m.is_empty()), saved };
        let owned = !self.root;
        let view = cx.new(|cx| {
            let mut child = Surface::new(opening, window, cx);
            child.owned = owned;
            child
        });
        self.adopt(view.clone(), wanted.id.clone(), Some(wanted.clone()), None, window, cx);
        self.placed(view.clone(), wanted, false, cx);
        if self.root {
            for (child, owner, at) in view.read(cx).presented(cx) {
                self.present(child, owner, at, window, cx);
            }
        }
        let offers = view.read(cx).offers.clone();
        Ok((!offers.is_empty()).then(|| Msg::Offered { child: wanted.id.clone(), tools: offers }))
    }

    /// Those it, and those it owns, put in the window: each, its owner, and its name there.
    pub(super) fn presented(&self, cx: &App) -> Vec<(Entity<Surface>, WeakEntity<Surface>, String)> {
        let mut all = vec![];
        for (id, child) in &self.children {
            if child.presented.is_some() {
                continue;
            }
            if !self.root && child.present() && self.has(&Grant::Window) {
                all.push((child.view.clone(), child.view.read(cx).owner.clone(), id.clone()));
            }
            all.extend(child.view.read(cx).presented(cx));
        }
        all
    }

    /// The window's: one another owns, shown in it as a session of its own.
    fn present(&mut self, view: Entity<Surface>, owner: WeakEntity<Surface>, at: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.children.values().any(|child| child.view == view) {
            return;
        }
        self.next += 1;
        self.adopt(view, format!("p{}", self.next), None, Some((owner, at)), window, cx);
    }

    /// `view` as `id`: owned, as `declared`, or presented in the window for `presented`'s owner.
    pub(super) fn adopt(
        &mut self,
        view: Entity<Surface>,
        id: String,
        declared: Option<Declared>,
        presented: Option<(WeakEntity<Surface>, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if presented.is_none() {
            let (me, slot) = (cx.entity().downgrade(), self.slot);
            view.update(cx, |child, _| (child.owner, child.owner_slot) = (me, slot));
        }
        let shown_only = presented.is_some();
        let name = id.clone();
        let events = cx.subscribe_in(&view, window, move |this, child, event, window, cx| match event {
            SurfaceEvent::Idle => {
                this.closing.retain(|closing| closing.view != *child);
                this.sync(window, cx);
                this.ended(cx);
            }
            SurfaceEvent::Message(body) if !shown_only => {
                if this.children.contains_key(&name) {
                    this.tell(Msg::Child { id: name.clone(), body: body.clone() }, window, cx);
                }
            }
            SurfaceEvent::Pressed(what) if this.root || !this.children.get(&name).is_some_and(Child::present) => this.tell(Msg::Pressed(what.clone()), window, cx),
            SurfaceEvent::Offered(tools) if !shown_only => this.tell(Msg::Offered { child: name.clone(), tools: tools.clone() }, window, cx),
            SurfaceEvent::Present(view, owner, at) if !shown_only => {
                if this.root {
                    this.present(view.clone(), owner.clone(), at.clone(), window, cx);
                    this.sync(window, cx);
                } else if this.has(&Grant::Window) {
                    cx.emit(SurfaceEvent::Present(view.clone(), owner.clone(), at.clone()));
                }
            }
            SurfaceEvent::Withdraw(view) if !shown_only => match this.root {
                true => {
                    this.children.retain(|_, shown| shown.presented.is_none() || shown.view != *view);
                    this.sync(window, cx);
                }
                false => cx.emit(SurfaceEvent::Withdraw(view.clone())),
            },
            SurfaceEvent::Go(view) if !shown_only => match this.root {
                true => {
                    if let Some(at) = this.children.iter().find(|(_, shown)| shown.view == *view).map(|(at, _)| at.clone()) {
                        this.tell(Msg::Asked { from: name.clone(), request: Request::Go(Target::Open(at)) }, window, cx);
                    }
                }
                false => cx.emit(SurfaceEvent::Go(view.clone())),
            },
            SurfaceEvent::Ask(request) if !shown_only => match this.root {
                true => this.tell(Msg::Asked { from: name.clone(), request: request.clone() }, window, cx),
                false => cx.emit(SurfaceEvent::Ask(request.clone())),
            },
            SurfaceEvent::Gone if shown_only => {
                this.children.retain(|_, shown| shown.view != *child);
                this.sync(window, cx);
            }
            SurfaceEvent::Closed if !shown_only => {
                if !child.read(cx).working(cx) {
                    this.closing.retain(|closing| closing.view != *child);
                }
                this.ended(cx);
            }
            SurfaceEvent::Stored if !shown_only && this.saved.is_some() => {
                this.save_session(cx).ok();
            }
            _ => {}
        });
        let changes = cx.observe_in(&view, window, |this, _, window, cx| this.sync(window, cx));
        self.children.insert(id, Child { view, declared, presented, _subscriptions: [events, changes] });
    }

    pub(super) fn focus(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.children.contains_key(id) {
            return;
        }
        if self.focused.as_deref() != Some(id) {
            self.settling.set(Some(std::time::Instant::now()));
        }
        for (other, child) in &self.children {
            if other != id {
                child.view.update(cx, |surface, _| surface.hide());
            }
        }
        self.focused = Some(id.to_string());
        self.children[id].view.update(cx, |surface, cx| surface.show(window, cx));
    }

    /// One it owns, closed; one presented, closed by its owner.
    pub(super) fn close_child(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(child) = self.children.remove(id) else { return };
        if self.focused.as_deref() == Some(id) {
            self.focused = None;
        }
        if let Some((owner, at)) = &child.presented {
            child.view.update(cx, |surface, _| surface.hide());
            owner.update(cx, |owner, cx| owner.end_child(at, window, cx)).ok();
            return;
        }
        child.view.update(cx, |surface, cx| {
            surface.hide();
            surface.close(window, cx);
        });
        self.closing.push(child);
    }

    /// One it owns, closed though it declares it (from the window): it's told, to let it go.
    pub(super) fn end_child(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.children.contains_key(id) {
            return;
        }
        self.gone.push(id.to_string());
        self.close_child(id, window, cx);
        self.tell(Msg::Ended(id.to_string()), window, cx);
    }

    pub(super) fn snapshot(&self, cx: &App) -> Vec<Open> {
        let snapshot = |(id, child): (&String, &Child)| {
            let surface = child.view.read(cx);
            Open {
                id: id.clone(),
                description: surface.description(),
                plugin: surface.plugin.name().to_string(),
                working: surface.working(cx),
                waiting: surface.waiting(cx),
                busy: surface.busy(cx),
                blank: surface.blank(cx),
                presented: child.presented.is_some(),
                presence: surface.presence.clone(),
                session: surface.session,
            }
        };
        self.children.iter().map(snapshot).collect()
    }

    /// The window's plugin's told of the sessions in it when they've changed.
    pub(super) fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.root {
            return;
        }
        let now = self.snapshot(cx);
        if now != self.told {
            self.told = now.clone();
            self.tell(Msg::Open(now), window, cx);
        }
    }

    fn open_sessions(&self, cx: &App) -> Vec<u64> {
        self.children.values().filter_map(|child| child.view.read(cx).session).collect()
    }

    /// What's saved, listed, and not open: the newest first.
    pub(super) fn listed(&self, cx: &App) -> Vec<Listed> {
        let open = self.open_sessions(cx);
        let Some(store) = store() else { return vec![] };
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
    pub(super) fn commands(&self, cx: &App) -> Vec<tau_protocol::Offered> {
        let open = self.open_sessions(cx);
        let saved = store().map(|store| store.list()).unwrap_or_default();
        let mut all = tau_host::sandboxed::commands();
        for command in all.iter_mut().filter(|command| command.one) {
            command.saved = saved.iter().filter(|s| s.plugin == command.plugin && !s.owned && !open.contains(&s.id)).max_by_key(|s| s.saved).map(|s| s.id);
        }
        all
    }

    /// It's being closed, and all it owns: its agents stop.
    pub(super) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(SurfaceEvent::Gone);
        let owned: Vec<String> = self.children.iter().filter(|(_, child)| child.presented.is_none()).map(|(id, _)| id.clone()).collect();
        for id in owned {
            self.close_child(&id, window, cx);
        }
        self.tell(Msg::Closing, window, cx);
        self.agents.stop();
        if self.asking.is_some() {
            self.ended = true;
            self.ended(cx);
        }
    }

    /// Closed, once its plugin and all it owned are done.
    pub(super) fn ended(&mut self, cx: &mut Context<Self>) {
        if self.ended && self.closing.is_empty() {
            cx.emit(SurfaceEvent::Closed);
        }
    }
}

/// The plugin `name`, to open, and where it's from.
#[cfg(not(test))]
fn plugin(name: &str) -> Option<(Box<dyn Plugin + Send>, Option<Available>)> {
    let available = tau_host::sandboxed::named(name)?;
    Some((Box::new(available.open()), Some(available)))
}

#[cfg(test)]
type Make = Box<dyn Fn() -> Box<dyn Plugin + Send>>;

#[cfg(test)]
thread_local! {
    /// Plugins for the tests, by name: what they make.
    pub(super) static MADE: RefCell<std::collections::HashMap<String, Make>> = RefCell::default();
}

#[cfg(test)]
fn plugin(name: &str) -> Option<(Box<dyn Plugin + Send>, Option<Available>)> {
    if let Some(made) = MADE.with_borrow(|made| made.get(name).map(|make| make())) {
        return Some((made, None));
    }
    let available = tau_host::sandboxed::named(name)?;
    Some((Box::new(available.open()), Some(available)))
}

pub(super) struct Child {
    pub(super) view: Entity<Surface>,
    /// Owned: as its owner declares it.
    pub(super) declared: Option<Declared>,
    /// Not owned but shown in the window: its owner, and its name there.
    pub(super) presented: Option<(WeakEntity<Surface>, String)>,
    pub(super) _subscriptions: [Subscription; 2],
}

impl Child {
    /// Owned, and placed in the window.
    pub(super) fn present(&self) -> bool {
        self.declared.as_ref().is_some_and(|declared| declared.place == Placed::Window)
    }
}
