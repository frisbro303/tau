//! The window: the open sessions, one of them shown. The others go on meanwhile.
//!
//! - ⌘T: a new session, ⌘W: close this one (it stays saved). While it's working, or has
//!   jobs running, ⌘W asks to be pressed again.
//! - ⌃Tab or ⌥Tab: the session used before. Hold ⌃ or ⌥ and press Tab again to go
//!   further back (with ⇧, the other way); let go to take it.
//! - ⌘P or `/resume`: find a session, open or saved by its description.
//! - When another session's turn ends, the status bar says it's waiting; a click shows it.
//!
//! Which sessions are open is this run's own; the saved ones are everyone's. The open sessions are kept in the order they were last used, the shown one first.

use std::time::{Duration, SystemTime};

use gpui::{Animation, AnimationExt as _, App, Context, Entity, KeyBinding, ModifiersChangedEvent, SharedString, Subscription, Window, actions, div, prelude::*};
use tau_agent::jobs;
use tau_agent::session::Store;

use crate::sandboxed::{Available, available};
use crate::session::{Session, SessionEvent, ago};
use crate::theme::theme;
use crate::ui::text_field::{Down, FastDown, FastUp, TextField, TextFieldEvent, Up};
use crate::zoom::px;

actions!(workspace, [NewSession, CloseSession, FindSession, EarlierSession, LaterSession]);

/// How many sessions a list shows at once.
const ROWS: usize = 12;

pub const JUMP: usize = ROWS / 2;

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

/// A session, open.
struct Open {
    view: Entity<Session>,
    _subscriptions: [Subscription; 2],
}

/// A session the finder offers: an open one (its place), or a saved one (its id).
#[derive(Clone, Copy)]
enum Target {
    Open(usize),
    Saved(u64),
    New(usize),
}

/// A row of a list of sessions.
#[derive(Clone)]
struct Row {
    description: String,
    about: String,
}

/// ⌘P, while it's open.
struct Finder {
    plugins: Vec<Available>,
    query: Entity<TextField>,
    /// Everything there is to find; what's typed picks among them.
    all: Vec<(Target, Row)>,
    picked: usize,
    _subscription: Subscription,
}

pub struct Workspace {
    /// Never empty; the last used first, so the first is shown.
    open: Vec<Open>,
    /// Closed while working: kept until the turn's ended, and saved.
    closing: Vec<Open>,
    /// While ⌃ or ⌥ is held after Tab: the place that letting go takes.
    switching: Option<usize>,
    finder: Option<Finder>,
    /// ⌘W was pressed on a busy session: pressed again, it closes.
    confirming: bool,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Background jobs finishing: told to the session that started each.
        let (finished_tx, mut finished_rx) = futures::channel::mpsc::unbounded::<jobs::Job>();
        jobs::on_finished(move |job| drop(finished_tx.unbounded_send(job.clone())));
        cx.spawn(async move |this, cx| {
            use futures::StreamExt as _;
            while let Some(job) = finished_rx.next().await {
                let told = this.update(cx, |this: &mut Self, cx| {
                    if let Some(open) = this.open.iter().find(|open| open.view.read(cx).owns(&job)) {
                        open.view.update(cx, |session, cx| session.job_finished(job, cx));
                    }
                });
                if told.is_err() {
                    break;
                }
            }
        })
        .detach();

        let first = Self::session(crate::sandboxed::chat(), None, None, window, cx);
        first.view.update(cx, |session, cx| session.show(window, cx));
        // Plugins' files are looked at now and then: a session whose plugin's been rebuilt takes
        // it up, once it's idle.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                let looked = this.update(cx, |this: &mut Self, cx| {
                    for open in this.open.iter().chain(&this.closing) {
                        open.view.update(cx, |session, cx| session.check_plugin(cx));
                    }
                });
                if looked.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self { open: vec![first], closing: vec![], switching: None, finder: None, confirming: false }
    }

    /// A session, listened to.
    fn session(plugin: Available, model: Option<String>, saved: Option<(u64, serde_json::Value)>, window: &mut Window, cx: &mut Context<Self>) -> Open {
        let view = cx.new(|cx| Session::new(Box::new(plugin.open()), Some(plugin), model, saved, window, cx));
        let events = cx.subscribe_in(&view, window, |this, session, event, window, cx| match event {
            SessionEvent::Find => this.find(window, cx),
            SessionEvent::ShowWaiting => {
                if let Some(place) = this.open.iter().position(|open| open.view.read(cx).waiting()) {
                    this.switch(place, window, cx);
                }
            }
            SessionEvent::Close => {
                if this.open[0].view == *session {
                    this.close(window, cx);
                }
            }
            SessionEvent::Idle => {
                this.closing.retain(|open| open.view != *session);
                // What was asked about is over: another turn's another question.
                if this.open[0].view == *session {
                    this.confirming = false;
                }
                cx.notify();
            }
        });
        // The status bar says how the others are getting on.
        let changes = cx.observe(&view, |_, _, cx| cx.notify());
        Open { view, _subscriptions: [events, changes] }
    }

    fn current(&self) -> &Entity<Session> {
        &self.open[0].view
    }

    /// Show the session at `place`: it moves to the front.
    fn switch(&mut self, place: usize, window: &mut Window, cx: &mut Context<Self>) {
        if place < self.open.len() {
            self.current().update(cx, |session, _| session.hide());
            let open = self.open.remove(place);
            self.open.insert(0, open);
        }
        self.show(window, cx);
    }

    fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.switching, self.finder, self.confirming) = (None, None, false);
        self.current().update(cx, |session, cx| session.show(window, cx));
        cx.notify();
    }

    /// `open`, shown: in the current one's place if that's blank.
    fn add(&mut self, open: Open, window: &mut Window, cx: &mut Context<Self>) {
        if self.current().read(cx).blank(cx) {
            self.open.remove(0);
        } else {
            self.current().update(cx, |session, _| session.hide());
        }
        self.open.insert(0, open);
        self.show(window, cx);
    }

    fn new_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.current().read(cx).blank(cx) {
            return self.show(window, cx);
        }
        // On the same model as the one it's started from.
        let model = Some(self.current().read(cx).model().to_string());
        let open = Self::session(crate::sandboxed::chat(), model, None, window, cx);
        self.add(open, window, cx);
    }

    /// Saved session `id`: switched to if it's open, else opened.
    fn resume(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let is_it = |open: &Open| open.view.read(cx).session() == Some(id);
        if let Some(place) = self.open.iter().position(is_it) {
            return self.switch(place, window, cx);
        }
        // Closed a moment ago, and still stopping: it's back.
        if let Some(ix) = self.closing.iter().position(is_it) {
            let open = self.closing.remove(ix);
            return self.add(open, window, cx);
        }
        let loaded = Store::new().ok_or("there's nowhere it's saved".to_string()).and_then(|store| store.load(id));
        match loaded {
            Ok(saved) => {
                let name = saved["plugin"].as_str().unwrap_or("chat").to_string();
                match crate::sandboxed::named(&name) {
                    Some(plugin) => {
                        let open = Self::session(plugin, None, Some((id, saved)), window, cx);
                        self.add(open, window, cx);
                    }
                    None => self.current().update(cx, |session, cx| {
                        session.say(format!("Couldn't resume: it's a session of the plugin “{name}”, which isn't in ~/.tau/plugins/."), cx)
                    }),
                }
            }
            Err(why) => self.current().update(cx, |session, cx| session.say(format!("Couldn't resume: {why}."), cx)),
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.finder.is_some() {
            return self.show(window, cx);
        }
        if self.current().read(cx).busy() && !self.confirming {
            self.confirming = true;
            self.current().update(cx, |session, cx| session.say("Still working: ⌘W again to stop it and close.".into(), cx));
            return;
        }
        let open = self.open.remove(0);
        let working = open.view.read(cx).working();
        open.view.update(cx, |session, cx| {
            session.hide();
            session.close(cx);
        });
        if working {
            self.closing.push(open);
        }
        if self.open.is_empty() {
            let new = Self::session(crate::sandboxed::chat(), None, None, window, cx);
            self.open.push(new);
        }
        self.show(window, cx);
    }

    /// ⌃Tab (`by` 1) or with ⇧ (-1), while the key's held.
    fn step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.open.len() as isize;
        if count < 2 {
            return;
        }
        if self.finder.is_some() {
            self.show(window, cx);
        }
        let from = self.switching.unwrap_or(0) as isize;
        self.switching = Some((from + by).rem_euclid(count) as usize);
        // From the menu, say, with nothing held to let go of.
        let held = window.modifiers();
        if !held.control && !held.alt {
            return self.take(window, cx);
        }
        cx.notify();
    }

    fn jump(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(picked) = self.switching {
            let to = picked.saturating_add_signed(by * JUMP as isize).min(self.open.len() - 1);
            self.step(to as isize - picked as isize, window, cx);
        }
    }

    /// ⌃ or ⌥ let go: the session picked is the one.
    fn take(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(place) = self.switching.take() {
            self.switch(place, window, cx);
        }
    }

    fn modifiers_changed(&mut self, event: &ModifiersChangedEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !event.modifiers.control && !event.modifiers.alt {
            self.take(window, cx);
        }
    }

    /// How an open session is, in a word.
    fn state(session: &Session) -> &'static str {
        if session.working() {
            "working…"
        } else if session.waiting() {
            "waiting for you"
        } else {
            "open"
        }
    }

    fn row(&self, place: usize, cx: &App) -> Row {
        let session = self.open[place].view.read(cx);
        let about = if place == 0 { "this one" } else { Self::state(session) };
        Row { description: session.description(), about: about.into() }
    }

    fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.finder.is_some() {
            return self.show(window, cx);
        }
        self.switching = None;
        // The others open, then this one, then what's saved and not open.
        let places = (1..self.open.len()).chain([0]);
        let mut all: Vec<(Target, Row)> = places.map(|place| (Target::Open(place), self.row(place, cx))).collect();
        let open: Vec<u64> = self.open.iter().filter_map(|open| open.view.read(cx).session()).collect();
        if let Some(store) = Store::new() {
            let now = SystemTime::now();
            all.extend(store.list().into_iter().filter(|s| !open.contains(&s.id)).map(|s| {
                let about = ago(now.duration_since(s.saved).unwrap_or_default());
                (Target::Saved(s.id), Row { description: s.description, about })
            }));
        }
        let plugins = available();
        all.extend(plugins.iter().enumerate().map(|(ix, plugin)| {
            let about = if plugin.allowed() { "plugin" } else { "plugin, not run before" };
            (Target::New(ix), Row { description: format!("New {} session", plugin.name), about: about.into() })
        }));
        let query = cx.new(|cx| TextField::new("", "Find a session…", cx));
        query.read(cx).focus(window);
        let subscription = cx.subscribe_in(&query, window, |this, _, event, window, cx| {
            let Some(finder) = &mut this.finder else { return };
            let count = matching(&finder.all, finder.query.read(cx).text()).len();
            match event {
                TextFieldEvent::Changed => finder.picked = 0,
                TextFieldEvent::Up if count > 0 => finder.picked = (finder.picked + count - 1) % count,
                TextFieldEvent::Down if count > 0 => finder.picked = (finder.picked + 1) % count,
                TextFieldEvent::FastUp => finder.picked = finder.picked.saturating_sub(JUMP),
                TextFieldEvent::FastDown if count > 0 => finder.picked = (finder.picked + JUMP).min(count - 1),
                TextFieldEvent::Submit | TextFieldEvent::SubmitNow => {
                    let picked = finder.picked;
                    return this.choose(picked, window, cx);
                }
                TextFieldEvent::Cancel => return this.show(window, cx),
                _ => {}
            }
            cx.notify();
        });
        self.finder = Some(Finder { plugins, query, all, picked: 0, _subscription: subscription });
        cx.notify();
    }

    /// The finder's `picked`th match.
    fn choose(&mut self, picked: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(finder) = &self.finder else { return };
        let Some(&at) = matching(&finder.all, finder.query.read(cx).text()).get(picked) else { return };
        match finder.all[at].0 {
            Target::Open(place) => self.switch(place, window, cx),
            Target::New(ix) => {
                let plugin = finder.plugins[ix].clone();
                self.finder = None;
                let open = Self::session(plugin, None, None, window, cx);
                self.add(open, window, cx);
            }
            Target::Saved(id) => {
                self.finder = None;
                self.resume(id, window, cx);
            }
        }
    }

    /// The open sessions, in a few words.
    fn elsewhere(&self, cx: &App) -> String {
        if self.open.len() < 2 {
            return String::new();
        }
        let working = self.open.iter().filter(|open| open.view.read(cx).working()).count();
        let mut said = format!("{} sessions", self.open.len());
        if working > 0 {
            said.push_str(&format!(" · {working} working"));
        }
        said
    }

    /// Which of the other sessions are waiting for the user.
    fn waiting(&self, cx: &App) -> Option<String> {
        let others = self.open.iter().skip(1).map(|open| open.view.read(cx));
        waiting_said(&others.filter(|session| session.waiting()).map(|session| session.description()).collect::<Vec<_>>())
    }

    /// A list of sessions over the conversation, `picked` marked; a click takes one.
    fn list(&self, rows: Vec<Row>, picked: usize, head: Option<Entity<TextField>>, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme(cx).clone();
        // As many as fit, the picked one among them.
        let from = picked.saturating_sub(ROWS - 1);
        let finding = head.is_some();
        let none = rows.is_empty().then(|| div().px_2().text_color(theme.dim).child("No session matches."));
        let rows: Vec<_> = rows
            .into_iter()
            .enumerate()
            .skip(from)
            .take(ROWS)
            .map(|(ix, row)| {
                div()
                    .id(("session", ix))
                    .flex()
                    .gap_3()
                    .px_2()
                    .py(px(3.))
                    .rounded_sm()
                    .cursor_pointer()
                    .when(ix == picked, |d| d.bg(theme.user_message))
                    .on_click(cx.listener(move |this, _, window, cx| match finding {
                        true => this.choose(ix, window, cx),
                        false => this.switch(ix, window, cx),
                    }))
                    .child(div().flex_1().min_w_0().truncate().child(SharedString::from(row.description)))
                    .child(div().flex_none().text_color(theme.dim).child(row.about))
            })
            .collect();
        div().absolute().top(px(40.)).left_0().w_full().flex().justify_center().child(
            div()
                .occlude()
                .w(px(520.))
                .max_w_full()
                .p_2()
                .flex()
                .flex_col()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .bg(theme.surface)
                .shadow_lg()
                .text_color(theme.foreground)
                .font_family(theme.ui_font.clone())
                .text_size(px(13.))
                .children(head.map(|query| div().px_2().pb_2().mb_1().border_b_1().border_color(theme.border).child(query)))
                .children(rows)
                .children(none),
        )
        .with_animation("sessions", Animation::new(Duration::from_millis(100)), |list, done| list.opacity(done))
    }
}

/// What's said of the sessions waiting, by their descriptions; nothing if none are.
fn waiting_said(waiting: &[String]) -> Option<String> {
    match waiting {
        [] => None,
        [one] => {
            let short: String = one.chars().take(40).collect();
            let cut = if short.len() < one.len() { "…" } else { "" };
            Some(format!("● {short}{cut} is waiting for you"))
        }
        many => Some(format!("● {} sessions are waiting for you", many.len())),
    }
}

/// Which of `all` have what's `typed` in their description: as it is first, then its letters
/// in order; each group as `all` has them.
fn matching(all: &[(Target, Row)], typed: &str) -> Vec<usize> {
    let typed = typed.to_lowercase();
    let mut found: Vec<(u8, usize)> = all.iter().enumerate().filter_map(|(ix, (_, row))| Some((rank(&row.description.to_lowercase(), &typed)?, ix))).collect();
    found.sort();
    found.into_iter().map(|(_, ix)| ix).collect()
}

/// How well `description` matches `typed`, the lower the better; none if it doesn't.
fn rank(description: &str, typed: &str) -> Option<u8> {
    if description.contains(typed) {
        return Some(0);
    }
    let mut letters = description.chars();
    typed.chars().filter(|c| !c.is_whitespace()).all(|c| letters.any(|l| l == c)).then_some(1)
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (elsewhere, waiting) = (self.elsewhere(cx), self.waiting(cx));
        self.current().update(cx, |session, _| (session.elsewhere, session.waiting) = (elsewhere, waiting));
        let switcher = self.switching.map(|picked| {
            let rows = (0..self.open.len()).map(|place| self.row(place, cx)).collect();
            self.list(rows, picked, None, cx).into_any_element()
        });
        let finder = self.finder.as_ref().map(|finder| {
            let rows = matching(&finder.all, finder.query.read(cx).text()).into_iter().map(|ix| finder.all[ix].1.clone()).collect();
            (rows, finder.picked, finder.query.clone())
        });
        let finder = finder.map(|(rows, picked, query)| self.list(rows, picked, Some(query), cx).into_any_element());
        div()
            .key_context("Workspace")
            .relative()
            .size_full()
            .on_action(cx.listener(|this, _: &NewSession, window, cx| this.new_session(window, cx)))
            .on_action(cx.listener(|this, _: &CloseSession, window, cx| this.close(window, cx)))
            .on_action(cx.listener(|this, _: &FindSession, window, cx| this.find(window, cx)))
            .on_action(cx.listener(|this, _: &EarlierSession, window, cx| this.step(1, window, cx)))
            .on_action(cx.listener(|this, _: &LaterSession, window, cx| this.step(-1, window, cx)))
            .capture_action(cx.listener(|this, _: &Down, window, cx| {
                if this.switching.is_some() {
                    this.step(1, window, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &Up, window, cx| {
                if this.switching.is_some() {
                    this.step(-1, window, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &FastDown, window, cx| {
                if this.switching.is_some() {
                    this.jump(1, window, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &FastUp, window, cx| {
                if this.switching.is_some() {
                    this.jump(-1, window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_modifiers_changed(cx.listener(Self::modifiers_changed))
            .child(self.current().clone())
            .children(switcher)
            .children(finder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_are_found_by_their_descriptions_the_closest_first() {
        let all: Vec<(Target, Row)> = ["Fix the build", "Buffers in tau", "bundle the app"]
            .iter()
            .enumerate()
            .map(|(i, text)| (Target::Open(i), Row { description: text.to_string(), about: String::new() }))
            .collect();
        assert_eq!(matching(&all, ""), [0, 1, 2]);
        assert_eq!(matching(&all, "BU"), [0, 1, 2]);
        assert_eq!(matching(&all, "buf"), [1], "Buffers");
        assert_eq!(matching(&all, "bde"), [2], "letters in order");
        assert_eq!(matching(&all, "tau"), [1]);
        assert!(matching(&all, "zzz").is_empty());
    }

    #[test]
    fn whats_waiting_is_named_or_counted() {
        assert_eq!(waiting_said(&[]), None);
        assert_eq!(waiting_said(&["Fix the build".into()]).as_deref(), Some("● Fix the build is waiting for you"));
        assert_eq!(waiting_said(&["é".repeat(41)]), Some(format!("● {}… is waiting for you", "é".repeat(40))));
        assert_eq!(waiting_said(&["a".into(), "b".into()]).as_deref(), Some("● 2 sessions are waiting for you"));
    }
}
