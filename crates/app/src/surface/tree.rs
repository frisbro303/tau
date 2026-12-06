//! The tree: the instances it owns, and in the window those presented; closing them, and
//! being closed.

use super::*;

impl Surface {
    /// One of `plugin` it owns, as `key` if it's to have that one: the manager's own have every
    /// grant, others none to begin with.
    pub(super) fn create(
        &mut self,
        plugin: Available,
        model: Option<String>,
        saved: Option<(u64, Value)>,
        key: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> u64 {
        let grants = if self.root { Grant::all() } else { vec![] };
        let owned = !self.root;
        let view = cx.new(|cx| {
            let mut child = Surface::new(Box::new(plugin.open()), Some(plugin), grants, model, saved, window, cx);
            child.owned = owned;
            child
        });
        let key = self.adopt(view.clone(), key, None, window, cx);
        if self.root {
            let presented = view.read(cx).presented(cx);
            for (child, owner, key) in presented {
                self.adopt(child, None, Some((owner, key)), window, cx);
            }
        }
        key
    }

    /// Those it owns, saved with it, as they were: their keys, and whether they're presented.
    pub(super) fn restore(&mut self, children: &[Value], window: &mut Window, cx: &mut Context<Self>) {
        let store = Store::new();
        for saved in children {
            let (Some(key), Some(id)) = (saved["key"].as_u64(), saved["session"].as_u64()) else { continue };
            let Some(session) = store.as_ref().and_then(|store| store.load(id).ok()) else { continue };
            let Some(plugin) = session["plugin"].as_str().and_then(tau_host::sandboxed::named) else { continue };
            self.create(plugin, None, Some((id, session)), Some(key), window, cx);
            self.next = self.next.max(key + 1);
            if let Some(child) = self.children.get_mut(&key) {
                child.present = saved["present"].as_bool().unwrap_or(false);
            }
        }
    }

    /// Those it, and those it owns, present in the window: each, its owner, and its key there.
    pub(super) fn presented(&self, cx: &App) -> Vec<(Entity<Surface>, WeakEntity<Surface>, u64)> {
        let mut all = vec![];
        for (&key, child) in &self.children {
            if child.presented.is_some() {
                continue;
            }
            if child.present {
                all.push((child.view.clone(), child.view.read(cx).owner.clone(), key));
            }
            all.extend(child.view.read(cx).presented(cx));
        }
        all
    }

    /// `view` as `key`, or the next: owned, or presented in the window for `presented`'s owner.
    pub(super) fn adopt(
        &mut self,
        view: Entity<Surface>,
        key: Option<u64>,
        presented: Option<(WeakEntity<Surface>, u64)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> u64 {
        let key = key.unwrap_or(self.next);
        self.next = self.next.max(key + 1);
        if presented.is_none() {
            let (me, slot) = (cx.entity().downgrade(), self.slot);
            view.update(cx, |child, _| (child.owner, child.owner_slot) = (me, slot));
        }
        let shown_only = presented.is_some();
        let events = cx.subscribe_in(&view, window, move |this, child, event, window, cx| match event {
            SurfaceEvent::Idle => {
                this.closing.retain(|closing| closing.view != *child);
                this.sync(window, cx);
                this.ended(cx);
            }
            SurfaceEvent::Message(body) if !shown_only => {
                if this.children.contains_key(&key) {
                    this.tell(Event::Message { from: Peer::Child(key), body: body.clone() }, window, cx);
                }
            }
            SurfaceEvent::Pressed(what) if this.root || !this.children.get(&key).is_some_and(|c| c.present) => {
                this.tell(Event::Pressed(what.clone()), window, cx)
            }
            SurfaceEvent::Present(view, owner, at) if !shown_only => {
                if this.root {
                    if !this.children.values().any(|child| child.view == *view) {
                        this.adopt(view.clone(), None, Some((owner.clone(), *at)), window, cx);
                        this.sync(window, cx);
                    }
                } else if this.has(&Grant::Window) {
                    cx.emit(SurfaceEvent::Present(view.clone(), owner.clone(), *at));
                }
            }
            SurfaceEvent::Gone if shown_only => {
                this.children.retain(|_, shown| shown.view != *child);
                if this.focused.is_some_and(|focused| !this.children.contains_key(&focused)) {
                    this.focused = None;
                }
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
        self.children.insert(key, Child { view, present: false, presented, _subscriptions: [events, changes] });
        key
    }

    pub(super) fn start(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) -> Result<u64, String> {
        match target {
            Target::Open(key) => self.children.contains_key(&key).then_some(key).ok_or_else(|| "that session's closed".into()),
            Target::Saved(id) => {
                let is_it = |child: &Child| child.view.read(cx).session == Some(id);
                if let Some((&key, _)) = self.children.iter().find(|(_, child)| is_it(child)) {
                    return Ok(key);
                }
                // Closed a moment ago, and still stopping: it's back.
                if let Some(ix) = self.closing.iter().position(is_it) {
                    let child = self.closing.remove(ix);
                    return Ok(self.adopt(child.view, None, None, window, cx));
                }
                let saved = Store::new().ok_or("there's nowhere it's saved".to_string())?.load(id).map_err(|e| format!("Couldn't resume: {e}."))?;
                let name = saved["plugin"].as_str().unwrap_or("chat").to_string();
                let plugin =
                    tau_host::sandboxed::named(&name).ok_or(format!("Couldn't resume: it's a session of “{name}”, which isn't in ~/.tau/plugins/."))?;
                Ok(self.create(plugin, None, Some((id, saved)), None, window, cx))
            }
            Target::New(name) => {
                let plugin = tau_host::sandboxed::named(&name).ok_or(format!("There's no plugin “{name}”."))?;
                let model = match self.root {
                    true => self.focused.and_then(|key| self.children.get(&key)).map(|child| child.view.read(cx).model(cx)),
                    false => Some(self.model(cx)),
                };
                // Saved from before its agent was one it owns: the conversation, and the model
                // it was to have, go to the first it starts.
                let (wanted, restoring) = self.agents.hand_over();
                let key = self.create(plugin, wanted.or(model.filter(|m| !m.is_empty())), None, None, window, cx);
                if let Some(restoring) = restoring
                    && let Some(child) = self.children.get(&key)
                {
                    child.view.update(cx, |child, _| child.agents.restore_later(restoring));
                }
                Ok(key)
            }
        }
    }

    pub(super) fn focus(&mut self, key: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.children.contains_key(&key) {
            return;
        }
        if self.focused != Some(key) {
            self.settling.set(Some(std::time::Instant::now()));
        }
        for (&other, child) in &self.children {
            if other != key {
                child.view.update(cx, |surface, _| surface.hide());
            }
        }
        self.focused = Some(key);
        self.children[&key].view.update(cx, |surface, cx| surface.show(window, cx));
    }

    /// One it owns, closed, and its plugin told; one presented, closed by its owner.
    pub(super) fn close_child(&mut self, key: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(child) = self.children.remove(&key) else { return };
        if self.focused == Some(key) {
            self.focused = None;
        }
        if let Some((owner, at)) = &child.presented {
            child.view.update(cx, |surface, _| surface.hide());
            owner.update(cx, |owner, cx| owner.close_child(*at, window, cx)).ok();
            return;
        }
        child.view.update(cx, |surface, cx| {
            surface.hide();
            surface.close(window, cx);
        });
        self.closing.push(child);
        if !self.root {
            self.tell(Event::Ended(key), window, cx);
        }
    }

    pub(super) fn snapshot(&self, cx: &App) -> Vec<Open> {
        let snapshot = |(&key, child): (&u64, &Child)| {
            let surface = child.view.read(cx);
            Open {
                key,
                description: surface.description(),
                plugin: surface.plugin.name().to_string(),
                working: surface.working(cx),
                waiting: surface.waiting(cx),
                busy: surface.busy(cx),
                blank: surface.blank(cx),
            }
        };
        self.children.iter().map(snapshot).collect()
    }

    pub(super) fn retold(&mut self, cx: &App) -> Event {
        self.told = self.snapshot(cx);
        Event::Open(self.told.clone())
    }

    /// Its plugin's told of the surfaces in it when they've changed.
    pub(super) fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.snapshot(cx);
        if now != self.told && (self.root || !now.is_empty()) {
            self.told = now.clone();
            self.tell(Event::Open(now), window, cx);
        }
    }

    /// What's saved and not open, then a new session of each plugin, which the manager offers as commands.
    pub(super) fn listed(&self, cx: &App) -> Vec<Listed> {
        let open: Vec<u64> = self.children.values().filter_map(|child| child.view.read(cx).session).collect();
        let mut all = vec![];
        if let Some(store) = Store::new() {
            let now = SystemTime::now();
            all.extend(store.list().into_iter().filter(|s| !open.contains(&s.id) && !s.owned && s.listed).map(|s| {
                let about = ago(now.duration_since(s.saved).unwrap_or_default());
                Listed { target: Target::Saved(s.id), description: s.description, about }
            }));
        }
        all
    }

    pub(super) fn saved_of(&self, plugin: &str, cx: &App) -> Vec<Listed> {
        let open: Vec<u64> = self.children.values().filter_map(|child| child.view.read(cx).session).collect();
        let Some(store) = Store::new() else { return vec![] };
        let now = SystemTime::now();
        store
            .list()
            .into_iter()
            .filter(|s| s.plugin == plugin && !open.contains(&s.id) && !s.owned)
            .map(|s| Listed { target: Target::Saved(s.id), description: s.description, about: ago(now.duration_since(s.saved).unwrap_or_default()) })
            .collect()
    }

    /// It's being closed, and all it owns.
    pub(super) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(SurfaceEvent::Gone);
        let owned: Vec<u64> = self.children.iter().filter(|(_, child)| child.presented.is_none()).map(|(&key, _)| key).collect();
        for key in owned {
            self.close_child(key, window, cx);
        }
        self.tell(Event::Closing, window, cx);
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

pub(super) struct Child {
    pub(super) view: Entity<Surface>,
    /// Owned: shown in the window too.
    pub(super) present: bool,
    /// Not owned but shown in the window: its owner, and its key there.
    pub(super) presented: Option<(WeakEntity<Surface>, u64)>,
    pub(super) _subscriptions: [Subscription; 2],
}
