//! The window: the open sessions, hosted. Which are open, which is shown, what the keys
//! below do, and how the window is put together around them is the sessions plugin's to say
//! (`plugins/sessions`, which tau ships): it's told what the sessions are doing and what's
//! pressed, and answers with a layout of [`Node`]s that places them.
//!
//! - ⌘T: a new session, ⌘W: close this one (it stays saved).
//! - ⌃Tab or ⌥Tab: the sessions, the last used first, while the key is held.
//! - ⌘P or `/resume`: find a session, open or saved, by its description.

use std::collections::{BTreeMap, VecDeque};
use std::time::SystemTime;

use gpui::{AnyElement, App, Context, Entity, KeyBinding, ModifiersChangedEvent, Subscription, Window, actions, div, prelude::*};
use tau_agent::jobs;
use tau_agent::sandboxed::{Available, available};
use tau_agent::session::Store;
use tau_protocol::{Effect, Event, Key, Listed, Node, Open, Plugin, Target};

use crate::nodes::{Host, Place};
use crate::session::{Session, SessionEvent, ago, changed};
use crate::theme::theme;
use crate::ui::text_field::{Cancel, Down, FastDown, FastUp, Submit, TextField, TextFieldEvent, Up};
use crate::zoom::px;

/// The plugin that has the sessions.
const MANAGER: &str = "sessions";

actions!(workspace, [NewSession, CloseSession, FindSession, EarlierSession, LaterSession]);

pub fn bind_keys(cx: &mut App) {
    let ctx = Some("Workspace");
    cx.bind_keys([
        KeyBinding::new("cmd-t", NewSession, ctx),
        KeyBinding::new("cmd-w", CloseSession, ctx),
        KeyBinding::new("cmd-p", FindSession, ctx),
        KeyBinding::new("ctrl-tab", EarlierSession, ctx),
        KeyBinding::new("alt-tab", EarlierSession, ctx),
        KeyBinding::new("ctrl-shift-tab", LaterSession, ctx),
        KeyBinding::new("alt-shift-tab", LaterSession, ctx),
    ]);
}

struct Hosted {
    view: Entity<Session>,
    _subscriptions: [Subscription; 2],
}

pub struct Workspace {
    sessions: BTreeMap<u64, Hosted>,
    next: u64,
    /// Closed while working: kept until the turn's ended.
    closing: Vec<Hosted>,
    manager: Box<dyn Plugin>,
    from: Available,
    loaded: Option<SystemTime>,
    layout: Option<Node>,
    focused: Option<u64>,
    /// The sessions as the manager was last told them.
    told: Vec<Open>,
    field: Entity<TextField>,
    slot: u64,
    _field: Subscription,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (finished_tx, mut finished_rx) = futures::channel::mpsc::unbounded::<jobs::Job>();
        jobs::on_finished(move |job| drop(finished_tx.unbounded_send(job.clone())));
        cx.spawn(async move |this, cx| {
            use futures::StreamExt as _;
            while let Some(job) = finished_rx.next().await {
                let told = this.update(cx, |this: &mut Self, cx| {
                    if let Some(hosted) = this.sessions.values().chain(&this.closing).find(|hosted| hosted.view.read(cx).owns(&job)) {
                        hosted.view.update(cx, |session, cx| session.job_finished(job, cx));
                    }
                });
                if told.is_err() {
                    break;
                }
            }
        })
        .detach();
        // Plugins' files are looked at now and then: what's been rebuilt is taken up once it's idle.
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                let looked = this.update_in(cx, |this: &mut Self, window, cx| {
                    for hosted in this.sessions.values().chain(&this.closing) {
                        hosted.view.update(cx, |session, cx| session.check_plugin(cx));
                    }
                    if changed(&this.from) != this.loaded {
                        this.reload(window, cx);
                    }
                });
                if looked.is_err() {
                    break;
                }
            }
        })
        .detach();

        let field = cx.new(|cx| TextField::new("", "", cx));
        let typed = cx.subscribe_in(&field, window, |this, field, event, window, cx| {
            if *event == TextFieldEvent::Changed {
                let text = field.read(cx).text().to_string();
                this.tell(Event::Typed(text), window, cx);
            }
        });
        let from = tau_agent::sandboxed::ours(MANAGER);
        let mut this = Self {
            sessions: BTreeMap::new(),
            next: 0,
            closing: vec![],
            manager: Box::new(from.open()),
            loaded: changed(&from),
            from,
            layout: None,
            focused: None,
            told: vec![],
            field,
            slot: crate::nodes::next_slot(),
            _field: typed,
        };
        let first = this.create(tau_agent::sandboxed::chat(), None, None, window, cx);
        this.focus(first, window, cx);
        this.tell(Event::Opened { saved: None }, window, cx);
        this.sync(window, cx);
        this
    }

    fn tell(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        let mut events = VecDeque::from([event]);
        while let Some(event) = events.pop_front() {
            for effect in self.manager.handle(event, crate::nodes::now()) {
                events.extend(self.perform(effect, window, cx));
            }
        }
        cx.notify();
    }

    fn perform(&mut self, effect: Effect, window: &mut Window, cx: &mut Context<Self>) -> Vec<Event> {
        match effect {
            Effect::Layout(node) => {
                let (had, has) = (self.layout.as_ref().is_some_and(has_field), has_field(&node));
                self.layout = Some(node);
                if has && !had {
                    self.field.update(cx, |field, cx| field.set_text("", cx));
                    self.field.read(cx).focus(window);
                } else if had
                    && !has
                    && let Some(key) = self.focused
                {
                    self.focus(key, window, cx);
                }
            }
            Effect::Start(target) => {
                return match self.start(target, window, cx) {
                    Ok(key) => vec![self.retold(cx), Event::Started(key)],
                    Err(why) => vec![Event::Failed(why)],
                };
            }
            Effect::Focus(key) => self.focus(key, window, cx),
            Effect::CloseSession(key) => {
                self.close(key, cx);
                return vec![self.retold(cx)];
            }
            Effect::Say { to, text } => {
                if let Some(hosted) = self.sessions.get(&to) {
                    hosted.view.update(cx, |session, cx| session.say(text, cx));
                }
            }
            Effect::ListSessions => return vec![Event::Sessions(self.listed(cx))],
            _ => {}
        }
        vec![]
    }

    /// A session of `plugin`, hosted: its key.
    fn create(
        &mut self,
        plugin: Available,
        model: Option<String>,
        saved: Option<(u64, serde_json::Value)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> u64 {
        let view = cx.new(|cx| Session::new(Box::new(plugin.open()), Some(plugin), model, saved, window, cx));
        self.host(view, window, cx)
    }

    fn host(&mut self, view: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> u64 {
        let key = self.next;
        self.next += 1;
        let events = cx.subscribe_in(&view, window, move |this, session, event, window, cx| match event {
            SessionEvent::Idle => {
                this.closing.retain(|hosted| hosted.view != *session);
                this.sync(window, cx);
            }
            SessionEvent::Ask(request) => this.tell(Event::Request { from: key, request: request.clone() }, window, cx),
            SessionEvent::Pressed(what) => this.tell(Event::Pressed(what.clone()), window, cx),
        });
        let changes = cx.observe_in(&view, window, |this, _, window, cx| this.sync(window, cx));
        self.sessions.insert(key, Hosted { view, _subscriptions: [events, changes] });
        key
    }

    fn start(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) -> Result<u64, String> {
        match target {
            Target::Open(key) => self.sessions.contains_key(&key).then_some(key).ok_or_else(|| "that session's closed".into()),
            Target::Saved(id) => {
                let is_it = |hosted: &Hosted| hosted.view.read(cx).session() == Some(id);
                if let Some((&key, _)) = self.sessions.iter().find(|(_, hosted)| is_it(hosted)) {
                    return Ok(key);
                }
                // Closed a moment ago, and still stopping: it's back.
                if let Some(ix) = self.closing.iter().position(is_it) {
                    let hosted = self.closing.remove(ix);
                    return Ok(self.host(hosted.view, window, cx));
                }
                let saved = Store::new().ok_or("there's nowhere it's saved".to_string())?.load(id).map_err(|e| format!("Couldn't resume: {e}."))?;
                let name = saved["plugin"].as_str().unwrap_or("chat").to_string();
                let plugin =
                    tau_agent::sandboxed::named(&name).ok_or(format!("Couldn't resume: it's a session of “{name}”, which isn't in ~/.tau/plugins/."))?;
                Ok(self.create(plugin, None, Some((id, saved)), window, cx))
            }
            Target::New(name) => {
                let plugin = tau_agent::sandboxed::named(&name).filter(|_| name != MANAGER).ok_or(format!("There's no plugin “{name}”."))?;
                let model = self.focused.and_then(|key| self.sessions.get(&key)).map(|hosted| hosted.view.read(cx).model().to_string());
                Ok(self.create(plugin, model.filter(|m| !m.is_empty()), None, window, cx))
            }
        }
    }

    fn focus(&mut self, key: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sessions.contains_key(&key) {
            return;
        }
        for (&other, hosted) in &self.sessions {
            if other != key {
                hosted.view.update(cx, |session, _| session.hide());
            }
        }
        self.focused = Some(key);
        self.sessions[&key].view.update(cx, |session, cx| session.show(window, cx));
    }

    fn close(&mut self, key: u64, cx: &mut Context<Self>) {
        let Some(hosted) = self.sessions.remove(&key) else { return };
        let working = hosted.view.read(cx).working();
        hosted.view.update(cx, |session, cx| {
            session.hide();
            session.close(cx);
        });
        if working {
            self.closing.push(hosted);
        }
        if self.focused == Some(key) {
            self.focused = None;
        }
    }

    fn snapshot(&self, cx: &App) -> Vec<Open> {
        let snapshot = |(&key, hosted): (&u64, &Hosted)| {
            let session = hosted.view.read(cx);
            Open {
                key,
                description: session.description(),
                plugin: session.plugin().to_string(),
                working: session.working(),
                waiting: session.waiting(),
                busy: session.busy(),
                blank: session.blank(cx),
            }
        };
        self.sessions.iter().map(snapshot).collect()
    }

    fn retold(&mut self, cx: &App) -> Event {
        self.told = self.snapshot(cx);
        Event::Open(self.told.clone())
    }

    /// The manager's told of the sessions when they've changed.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.snapshot(cx);
        if now != self.told {
            self.told = now.clone();
            self.tell(Event::Open(now), window, cx);
        }
    }

    /// What's saved and not open, then a new session of each plugin.
    fn listed(&self, cx: &App) -> Vec<Listed> {
        let open: Vec<u64> = self.sessions.values().filter_map(|hosted| hosted.view.read(cx).session()).collect();
        let mut all = vec![];
        if let Some(store) = Store::new() {
            let now = SystemTime::now();
            all.extend(store.list().into_iter().filter(|s| !open.contains(&s.id)).map(|s| {
                let about = ago(now.duration_since(s.saved).unwrap_or_default());
                Listed { target: Target::Saved(s.id), description: s.description, about }
            }));
        }
        all.extend(available().into_iter().filter(|plugin| plugin.name != MANAGER).map(|plugin| {
            let about = if plugin.allowed() { "plugin" } else { "plugin, not run before" };
            Listed { description: format!("New {} session", plugin.name), about: about.into(), target: Target::New(plugin.name) }
        }));
        all
    }

    /// The manager, anew from its file: what it had is handed to the new one.
    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let from = tau_agent::sandboxed::ours(MANAGER);
        let saved = self.manager.save();
        (self.manager, self.loaded, self.from) = (Box::new(from.open()), changed(&from), from);
        self.told.clear();
        self.tell(Event::Opened { saved }, window, cx);
        self.sync(window, cx);
    }

    fn overlaid(&self) -> bool {
        fn over(node: &Node) -> bool {
            match node {
                Node::Over { .. } => true,
                Node::Row { children, .. } => children.iter().any(over),
                Node::Frame(frame) => frame.children.iter().any(over),
                _ => false,
            }
        }
        self.layout.as_ref().is_some_and(over)
    }

    fn key(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        self.tell(Event::Key(key), window, cx);
    }

    fn modifiers_changed(&mut self, event: &ModifiersChangedEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlaid() && !event.modifiers.control && !event.modifiers.alt {
            self.key(Key::LetGo, window, cx);
        }
    }

    /// ⌃Tab, and with nothing held to let go of (from the menu, say), taken at once.
    fn step(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        self.key(key, window, cx);
        let held = window.modifiers();
        if !held.control && !held.alt {
            self.key(Key::LetGo, window, cx);
        }
    }
}

fn has_field(node: &Node) -> bool {
    match node {
        Node::Field { .. } => true,
        Node::Row { children, .. } => children.iter().any(has_field),
        Node::Frame(frame) => frame.children.iter().any(has_field),
        Node::Over { under, over } => has_field(under) || has_field(over),
        _ => false,
    }
}

/// Each session the layout places, with what goes beside it.
fn placed(node: &Node, out: &mut Vec<(u64, Vec<Node>)>) {
    match node {
        Node::Session { key, beside } => out.push((*key, beside.clone())),
        Node::Row { children, .. } => children.iter().for_each(|child| placed(child, out)),
        Node::Frame(frame) => frame.children.iter().for_each(|child| placed(child, out)),
        Node::Over { under, over } => {
            placed(under, out);
            placed(over, out);
        }
        _ => {}
    }
}

impl Host for Workspace {
    fn press(&mut self, what: String, _: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.tell(Event::Pressed(what), window, cx);
    }

    fn session(&self, key: u64, _: &[Node]) -> AnyElement {
        match self.sessions.get(&key) {
            Some(hosted) => div().flex_1().min_h_0().child(hosted.view.clone()).into_any_element(),
            None => div().flex_1().into_any_element(),
        }
    }

    fn field(&self) -> AnyElement {
        div().w_full().child(self.field.clone()).into_any_element()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Until the manager's said how, the session focused, alone.
        let fallback = self.focused.or(self.sessions.keys().next().copied()).map(|key| Node::Session { key, beside: vec![] });
        let layout = self.layout.clone().or(fallback);
        let mut sessions = vec![];
        if let Some(layout) = &layout {
            placed(layout, &mut sessions);
        }
        for (key, beside) in sessions {
            if let Some(hosted) = self.sessions.get(&key) {
                hosted.view.update(cx, |session, cx| {
                    if session.beside != beside {
                        session.beside = beside;
                        cx.notify();
                    }
                });
            }
        }
        let theme = theme(cx).clone();
        let width = f32::from(window.viewport_size().width);
        let drawn = layout.map(|layout| crate::nodes::draw(self, &layout, &mut Place::new(self.slot, false), width, &theme, window, cx));
        let overlaid = self.overlaid();
        let capture = move |key: Key| {
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                if overlaid {
                    this.key(key, window, cx);
                    cx.stop_propagation();
                }
            }
        };
        let up = capture(Key::Up);
        let down = capture(Key::Down);
        let fast_up = capture(Key::FastUp);
        let fast_down = capture(Key::FastDown);
        let enter = capture(Key::Enter);
        let escape = capture(Key::Escape);
        div()
            .key_context("Workspace")
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .font_family(theme.ui_font.clone())
            .text_size(px(14.))
            .on_action(cx.listener(|this, _: &NewSession, window, cx| this.key(Key::New, window, cx)))
            .on_action(cx.listener(|this, _: &CloseSession, window, cx| this.key(Key::Close, window, cx)))
            .on_action(cx.listener(|this, _: &FindSession, window, cx| this.key(Key::Find, window, cx)))
            .on_action(cx.listener(|this, _: &EarlierSession, window, cx| this.step(Key::Earlier, window, cx)))
            .on_action(cx.listener(|this, _: &LaterSession, window, cx| this.step(Key::Later, window, cx)))
            .capture_action(cx.listener(move |this, _: &Up, window, cx| up(this, window, cx)))
            .capture_action(cx.listener(move |this, _: &Down, window, cx| down(this, window, cx)))
            .capture_action(cx.listener(move |this, _: &FastUp, window, cx| fast_up(this, window, cx)))
            .capture_action(cx.listener(move |this, _: &FastDown, window, cx| fast_down(this, window, cx)))
            .capture_action(cx.listener(move |this, _: &Submit, window, cx| enter(this, window, cx)))
            .capture_action(cx.listener(move |this, _: &Cancel, window, cx| escape(this, window, cx)))
            .on_modifiers_changed(cx.listener(Self::modifiers_changed))
            .children(drawn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn the_sessions_plugin_lays_out_the_window(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
        let (workspace, cx) = cx.add_window_view(Workspace::new);
        cx.run_until_parked();
        workspace.update_in(cx, |this, window, cx| {
            assert!(matches!(this.layout, Some(Node::Session { key: 0, .. })), "{:?}", this.layout);
            this.key(Key::Find, window, cx);
            assert!(this.overlaid() && this.layout.as_ref().is_some_and(has_field));
            this.key(Key::Escape, window, cx);
            assert!(!this.overlaid());
            this.key(Key::Close, window, cx);
        });
        cx.run_until_parked();
        workspace.update(cx, |this, _| {
            assert_eq!(this.sessions.keys().copied().collect::<Vec<_>>(), [1], "the last closed, a new one's started");
            assert!(matches!(this.layout, Some(Node::Session { key: 1, .. })));
            assert_eq!(this.focused, Some(1));
        });
    }
}
