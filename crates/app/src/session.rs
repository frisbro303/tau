//! A session on screen: what's been said, the prompt under it, and a status bar. The
//! [workspace](crate::workspace) holds the open ones, and shows one; the others go on
//! meanwhile.
//!
//! What happens in it, and what's in it, is its plugin's to decide: tau tells the plugin
//! what happened, and does what it asks (see [`tau_protocol`]): drawing its blocks, its
//! footer and its prompt, running its agents (each on a thread of its own, their events
//! coming back over a channel), and saving what it gives.
//!
//! The conversation doesn't scroll itself as the agent works. What's typeset (replies, code, diffs) is selectable.
//! Files dropped on the window go into the prompt as paths.

use std::path::PathBuf;
use std::time::Duration;

use futures::StreamExt as _;
use gpui::{AnyElement, App, Context, Entity, EventEmitter, KeyBinding, ScrollHandle, Subscription, Window, actions, div, prelude::*};
use serde_json::Value;
use tau_agent::host::{Host, Incoming};
use tau_agent::jobs;
use tau_agent::session::Store;
use tau_protocol::{Effect, Event as Told, Fill, Frame, Node, Plugin, Request, Round, Suggestion, Text, Tone, When};

use crate::theme::{Theme, theme};
use crate::ui::text_field::{TextField, TextFieldEvent};
use crate::zoom::px;

actions!(session, [Stop, CopySelected, ReloadPlugin]);

/// What a session asks of the workspace.
pub enum SessionEvent {
    /// It's the user's move.
    Idle,
    /// For the sessions plugin.
    Ask(Request),
    /// What the sessions plugin put in its status bar was pressed.
    Pressed(String),
}

impl EventEmitter<SessionEvent> for Session {}

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Stop, Some("Session")),
        KeyBinding::new("cmd-c", CopySelected, Some("Session")),
        KeyBinding::new("cmd-r", ReloadPlugin, Some("Session")),
    ]);
}

struct Block {
    id: u64,
    node: Node,
    growing: bool,
    slot: u64,
}

pub struct Session {
    plugin: Box<dyn Plugin>,
    host: Host,
    blocks: Vec<Block>,
    above: Vec<Node>,
    status: Option<Node>,
    welcome: Option<String>,
    prompting: bool,
    accent: bool,
    /// Whether it's the session shown; and if not, whether a turn's ended unseen.
    shown: bool,
    unseen: bool,
    /// What the sessions plugin puts in its status bar.
    pub beside: Vec<Node>,
    /// Which of the commands suggested for what's typed is picked.
    suggested: usize,
    /// The commands' list was closed (Esc), until what's typed changes.
    dismissed: bool,
    /// Where conversations are saved, and this one's id once it has been.
    store: Option<Store>,
    session: Option<u64>,
    /// What it was last described as.
    description: Option<String>,
    input: Entity<TextField>,
    scroll: ScrollHandle,
    layout: crate::transcript::Layout,
    pinned: bool,
    asking: Option<(tau_agent::sandboxed::Available, Option<String>)>,
    /// Where its plugin came from, and when its file last changed, as it was loaded.
    from: Option<tau_agent::sandboxed::Available>,
    loaded: Option<std::time::SystemTime>,
    _subscription: Subscription,
}

impl Session {
    /// A new session run by `plugin`, on `model` if one's given; or `saved`, gone on with.
    pub fn new(
        plugin: Box<dyn Plugin>,
        from: Option<tau_agent::sandboxed::Available>,
        model: Option<String>,
        saved: Option<(u64, Value)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| TextField::new("", "", cx));
        let subscription = cx.subscribe_in(&input, window, |this, _, event, _, cx| match event {
            TextFieldEvent::Submit => this.submit(When::Next, cx),
            TextFieldEvent::SubmitNow => this.submit(When::Now, cx),
            TextFieldEvent::SubmitLater => this.submit(When::Later, cx),
            // Esc: closes the commands' list if it's open; else stops.
            TextFieldEvent::Cancel if !this.suggestions(cx).is_empty() => {
                this.dismissed = true;
                cx.notify();
            }
            TextFieldEvent::Cancel => this.tell(Told::Cancel, cx),
            TextFieldEvent::Changed => {
                this.suggested = 0;
                this.dismissed = false;
                cx.notify();
            }
            TextFieldEvent::Up => this.move_suggestion(-1, cx),
            TextFieldEvent::Down => this.move_suggestion(1, cx),
            TextFieldEvent::FastUp => this.jump(-1, cx),
            TextFieldEvent::FastDown => this.jump(1, cx),
            TextFieldEvent::Complete => drop(this.complete(cx)),
        });
        let restoring = saved.as_ref().map(|(_, session)| session["agent"].clone());
        let wanted = if saved.is_some() { None } else { model.or_else(|| std::env::var("TAU_MODEL").ok()) };
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Incoming>();
        cx.spawn(async move |this, cx| {
            while let Some(incoming) = rx.next().await {
                let mut all = vec![incoming];
                while let Ok(incoming) = rx.try_recv() {
                    all.push(incoming);
                }
                if this.update(cx, |this, cx| all.into_iter().for_each(|incoming| this.receive(incoming, cx))).is_err() {
                    break;
                }
            }
        })
        .detach();

        let mut session = Self {
            plugin,
            store: Store::new(),
            session: None,
            description: None,
            host: Host::new(wanted, restoring, move |incoming| drop(tx.unbounded_send(incoming))),
            blocks: vec![],
            above: vec![],
            status: None,
            welcome: None,
            prompting: false,
            accent: false,
            shown: false,
            unseen: false,
            beside: vec![],
            suggested: 0,
            dismissed: false,
            input,
            scroll: ScrollHandle::new(),
            layout: Default::default(),
            pinned: false,
            asking: None,
            loaded: from.as_ref().and_then(changed),
            from: from.clone(),
            _subscription: subscription,
        };
        let saved = saved.map(|(id, mut saved)| {
            session.session = Some(id);
            session.description = saved["description"].as_str().map(str::to_string);
            session.pinned = true;
            if let Some(fields) = saved.as_object_mut() {
                for ours in ["plugin", "description", "agent"] {
                    fields.remove(ours);
                }
            }
            saved.to_string()
        });
        match from.filter(|plugin| !plugin.allowed()) {
            Some(plugin) => session.asking = Some((plugin, saved)),
            None => session.tell(Told::Opened { saved }, cx),
        }
        session
    }

    /// It's the one on screen: the prompt takes what's typed, and what's selected with
    /// shift held.
    pub fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.shown, self.unseen) = (true, false);
        self.input.read(cx).focus(window);
        // A selection is this session's blocks, no one else's.
        crate::pick::forget();
        self.layout.reset();
        let session = cx.entity().downgrade();
        let field = self.input.clone();
        crate::pick::on_into_prompt(move |text, window, cx| {
            field.update(cx, |field, cx| field.insert(&text, cx));
            field.read(cx).focus(window);
            session.update(cx, |_, cx| cx.notify()).ok();
        });
        cx.notify();
    }

    pub fn hide(&mut self) {
        self.shown = false;
    }

    /// What it's listed as: as the model's described it, or till then the first thing said.
    pub fn description(&self) -> String {
        self.description.clone().unwrap_or_else(|| "New session".into())
    }

    /// Its id, once it's been saved.
    pub fn session(&self) -> Option<u64> {
        self.session
    }

    pub fn model(&self) -> &str {
        self.host.model()
    }

    pub fn working(&self) -> bool {
        self.host.working()
    }

    /// Its turn's ended while another session was shown: it's the user's move.
    pub fn waiting(&self) -> bool {
        self.unseen && !self.working()
    }

    /// A turn, or a background job of its own, is running.
    pub fn busy(&self) -> bool {
        self.working() || self.host.jobs() > 0
    }

    /// Nothing said, typed or going on: it can give way without a trace.
    pub fn blank(&self, cx: &App) -> bool {
        self.session.is_none() && (self.asking.is_some() || self.plugin.save().is_none()) && !self.busy() && self.input.read(cx).text().is_empty()
    }

    /// Whether `job` is one it started.
    pub fn owns(&self, job: &jobs::Job) -> bool {
        self.host.owns(job)
    }

    /// It's being closed.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.asking.is_none() {
            self.tell(Told::Closing, cx);
        }
    }

    /// A note of the workspace's.
    pub fn say(&mut self, note: String, cx: &mut Context<Self>) {
        self.tell(Told::Notice(note), cx);
    }

    fn save_session(&mut self) -> Result<(), String> {
        let (Some(state), Some(store)) = (self.plugin.save(), &self.store) else { return Ok(()) };
        let mut session: serde_json::Map<String, Value> = serde_json::from_str(&state).map_err(|e| e.to_string())?;
        session.insert("plugin".into(), self.plugin.name().into());
        session.insert("description".into(), self.description().into());
        session.insert("agent".into(), self.host.save());
        let id = match self.session {
            Some(id) => id,
            None => store.create().map_err(|e| e.to_string())?,
        };
        store.save(id, &Value::Object(session)).map_err(|e| e.to_string())?;
        self.session = Some(id);
        Ok(())
    }

    fn submit(&mut self, when: When, cx: &mut Context<Self>) {
        // A command half typed: Enter completes it, and runs it if that's all it needs.
        let typed = self.input.read(cx).text().to_string();
        if let Some(picked) = self.suggestions(cx).into_iter().nth(self.suggested)
            && picked.text.trim() != typed.trim()
        {
            self.complete(cx);
            if !picked.complete {
                return cx.notify();
            }
        }
        let text = self.input.read(cx).expanded().trim().to_string();
        self.input.update(cx, |field, cx| field.set_text("", cx));
        self.tell(Told::Submitted { text, when }, cx);
    }

    fn suggestions(&self, cx: &App) -> Vec<Suggestion> {
        if self.dismissed || self.asking.is_some() {
            return vec![];
        }
        self.plugin.suggestions(self.input.read(cx).text())
    }

    fn move_suggestion(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.suggestions(cx).len();
        if count > 0 {
            self.suggested = crate::ui::list::step(self.suggested, by, count);
            cx.notify();
        } else {
            self.scroll_by(px(60.) * by as f32, cx);
        }
    }

    fn jump(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.suggestions(cx).len();
        if count > 0 {
            self.suggested = crate::ui::list::jump(self.suggested, by, count);
            cx.notify();
        } else {
            self.scroll_by(self.scroll.bounds().size.height * 0.5 * by as f32, cx);
        }
    }

    fn scroll_by(&mut self, by: gpui::Pixels, cx: &mut Context<Self>) {
        self.pinned = false;
        let mut offset = self.scroll.offset();
        offset.y = (offset.y - by).max(-self.scroll.max_offset().height).min(px(0.));
        self.scroll.set_offset(offset);
        cx.notify();
    }

    /// Tab: what's typed becomes the picked suggestion. Whether there was one to take.
    fn complete(&mut self, cx: &mut Context<Self>) -> Option<Suggestion> {
        let picked = self.suggestions(cx).into_iter().nth(self.suggested)?;
        self.input.update(cx, |field, cx| field.set_text(picked.text.clone(), cx));
        self.suggested = 0;
        Some(picked)
    }

    pub fn plugin(&self) -> &str {
        self.plugin.name()
    }

    fn tell(&mut self, event: Told, cx: &mut Context<Self>) {
        if self.asking.is_some() {
            return;
        }
        let mut events = std::collections::VecDeque::from([event]);
        while let Some(event) = events.pop_front() {
            for effect in self.plugin.handle(event, crate::nodes::now()) {
                events.extend(self.perform(effect, cx));
            }
        }
        cx.notify();
    }

    fn perform(&mut self, effect: Effect, cx: &mut Context<Self>) -> Option<Told> {
        match effect {
            Effect::Show { block, node, growing } => match self.blocks.iter_mut().rev().find(|b| b.id == block) {
                Some(shown) => (shown.node, shown.growing) = (node, growing),
                None => self.blocks.push(Block { id: block, node, growing, slot: crate::nodes::next_slot() }),
            },
            Effect::Append { block, text } => {
                if let Some(source) = self.blocks.iter_mut().rev().find(|b| b.id == block).and_then(|b| source_in(&mut b.node)) {
                    source.push_str(&text);
                }
            }
            Effect::Clear => {
                self.blocks.clear();
                self.layout.reset();
                crate::pick::forget();
                (self.session, self.description) = (None, None);
            }
            Effect::Above(nodes) => self.above = nodes,
            Effect::Status(node) => self.status = Some(node),
            Effect::Welcome(sign) => self.welcome = Some(sign),
            Effect::Placeholder(text) => {
                self.prompting = true;
                self.input.update(cx, |field, cx| field.set_placeholder(text, cx));
            }
            Effect::Accent(accent) => self.accent = accent,
            Effect::Prepend(waiting) => {
                let typed = self.input.read(cx).text().to_string();
                let back = waiting.into_iter().chain((!typed.is_empty()).then_some(typed)).collect::<Vec<_>>().join(" ");
                self.input.update(cx, |field, cx| field.set_text(back, cx));
            }
            Effect::ScrollToEnd => self.scroll.scroll_to_bottom(),
            Effect::Describe(description) => self.description = Some(description),
            Effect::Save => return self.save_session().err().map(|why| Told::Failed(format!("Couldn't save the conversation: {why}"))),
            Effect::Agent(id, command) => {
                let ticking = self.working();
                let heard = self.host.command(id, command);
                if !ticking && self.working() {
                    self.tick(cx);
                }
                return heard.map(|heard| Told::Agent(id, heard));
            }
            Effect::Copy(text) => cx.write_to_clipboard(gpui::ClipboardItem::new_string(text)),
            Effect::ListPlugins => {
                return Some(Told::Plugins(match tau_agent::plugins::ready() {
                    Some(loaded) => tau_agent::plugins::report(loaded),
                    None => "The plugins are still loading.".into(),
                }));
            }
            Effect::FindSession => cx.emit(SessionEvent::Ask(Request::Find)),
            Effect::Go(target) => cx.emit(SessionEvent::Ask(Request::Go(target))),
            Effect::Close => cx.emit(SessionEvent::Ask(Request::Close)),
            Effect::ListSessions | Effect::Layout(_) | Effect::Start(_) | Effect::Focus(_) | Effect::CloseSession(_) | Effect::Say { .. } => {}
            Effect::YourTurn => {
                self.unseen = !self.shown;
                cx.emit(SessionEvent::Idle);
            }
        }
        None
    }

    /// The clocks (the turn's, and a running tool's) go on while it works.
    fn tick(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                let going = this.update(cx, |this, cx| {
                    cx.notify();
                    this.working()
                });
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn receive(&mut self, incoming: Incoming, cx: &mut Context<Self>) {
        for (id, heard) in self.host.receive(incoming) {
            self.tell(Told::Agent(id, heard), cx);
        }
    }

    pub fn job_finished(&mut self, job: jobs::Job, cx: &mut Context<Self>) {
        for (id, heard) in self.host.job_finished(job) {
            self.tell(Told::Agent(id, heard), cx);
        }
    }

    /// Files, put in the prompt where the cursor is, as [`mention`] has them.
    fn attach(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        if !self.prompting {
            return;
        }
        let home = std::env::home_dir().unwrap_or_else(|| "/".into());
        let text = paths.iter().map(|p| mention(p, &home)).collect::<Vec<_>>().join(" ");
        let before = self.input.read(cx).text().to_string();
        let gap = if before.is_empty() || before.ends_with(char::is_whitespace) { "" } else { " " };
        self.input.update(cx, |field, cx| field.insert(&format!("{gap}{text} "), cx));
        self.input.read(cx).focus(window);
        cx.notify();
    }
}

impl crate::nodes::Host for Session {
    fn press(&mut self, what: String, outer: bool, window: &mut Window, cx: &mut Context<Self>) {
        if outer {
            return cx.emit(SessionEvent::Pressed(what));
        }
        if self.asking.is_some() {
            match what.as_str() {
                "always" | "allow" => {
                    self.allow(what == "always", cx);
                    self.show(window, cx);
                }
                _ => cx.emit(SessionEvent::Ask(Request::Close)),
            }
            return;
        }
        // A drag across its text selects it: that's not a click.
        if crate::pick::selected().is_some() {
            return;
        }
        self.layout.release();
        self.tell(Told::Pressed(what), cx);
    }
}

pub fn changed(plugin: &tau_agent::sandboxed::Available) -> Option<std::time::SystemTime> {
    std::fs::metadata(&plugin.file).and_then(|m| m.modified()).ok()
}

fn source_in(node: &mut Node) -> Option<&mut String> {
    match node {
        Node::Typst(source) => Some(source),
        Node::Row { children, .. } => children.iter_mut().find_map(source_in),
        Node::Frame(frame) => frame.children.iter_mut().find_map(source_in),
        _ => None,
    }
}

/// How long ago, roughly.
pub fn ago(time: Duration) -> String {
    match time.as_secs() {
        0..60 => "just now".into(),
        s @ 60..3600 => format!("{}m ago", s / 60),
        s @ 3600..86400 => format!("{}h ago", s / 3600),
        s => format!("{}d ago", s / 86400),
    }
}

impl Session {
    /// What an empty conversation shows: a faint sign.
    fn welcome(&self, sign: String, theme: &Theme) -> impl IntoElement {
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(div().font_family("STIX Two Math").text_size(px(44.)).line_height(px(48.)).text_color(theme.dim.opacity(0.5)).child(sign))
    }
}

impl Session {
    /// Its plugin, anew, from its file as it is now: what it had is handed to the new one
    /// (its agents and what's shown stay tau's). Not while a turn runs.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.from.as_ref().map(|from| from.name.clone()) else { return };
        if self.working() {
            return self.tell(Told::Notice("Still working: reload the plugin (⌘R) once the turn has ended.".into()), cx);
        }
        let Some(plugin) = tau_agent::sandboxed::named(&name) else {
            return self.tell(Told::Notice(format!("There's no plugin “{name}” to reload.")), cx);
        };
        let saved = match self.asking.take() {
            Some((_, saved)) => saved,
            None => self.plugin.save(),
        };
        self.plugin = Box::new(plugin.open());
        (self.loaded, self.from) = (changed(&plugin), Some(plugin.clone()));
        self.blocks.clear();
        self.above.clear();
        (self.status, self.welcome, self.prompting, self.accent) = (None, None, false, false);
        self.layout.reset();
        crate::pick::forget();
        self.pinned = true;
        if plugin.allowed() {
            self.tell(Told::Opened { saved }, cx);
        } else {
            self.asking = Some((plugin, saved));
        }
        cx.notify();
    }

    /// Reload, if its plugin's file has changed since it was loaded, and it's idle.
    pub fn check_plugin(&mut self, cx: &mut Context<Self>) {
        let Some(from) = &self.from else { return };
        if self.working() || changed(from) == self.loaded {
            return;
        }
        self.reload(cx);
    }

    fn allow(&mut self, always: bool, cx: &mut Context<Self>) {
        let Some((plugin, saved)) = self.asking.take() else { return };
        if let Err(why) = plugin.allow(always) {
            eprintln!("tau: couldn't keep that {} is allowed: {why}", plugin.name);
        }
        self.tell(Told::Opened { saved }, cx);
    }
}

/// Tau's own question, before a plugin it hasn't been allowed to runs: the plugin has no part in it.
fn consent(plugin: &tau_agent::sandboxed::Available) -> Node {
    let text = |text: String, tone: Option<Tone>, bold: bool, small: bool| Node::Text(Text { text, tone, bold, small, ..Text::default() });
    let can = [
        "show what it likes in its sessions, and read what you type there",
        "run agents on your models, with tau's tools: they can read and change any of your files and run any command",
        "save its sessions",
    ];
    let button = |label: &str, press: &str| Node::Button { label: label.into(), press: press.into() };
    let mut children = vec![
        text(format!("Run the plugin “{}”?", plugin.name), None, true, false),
        text(format!("From {}. Tau hasn't run it before. Allowed, it can:", plugin.file.display()), Some(Tone::Muted), false, true),
    ];
    children.extend(can.map(|can| text(format!("• {can}"), None, false, true)));
    children.push(text(
        "Allowed this version, you're asked again if the file changes. Always allowed, its rebuilds run without asking: for plugins you're making.".into(),
        Some(Tone::Dim),
        false,
        true,
    ));
    let buttons = vec![
        Node::Text(Text { grow: true, ..Text::default() }),
        button("Close", "refuse"),
        button("Always allow this file", "always"),
        button("Allow this version", "allow"),
    ];
    children.push(Node::Row { children: buttons, gap: 8, center: true });
    Node::Frame(Frame { children, fill: Some(Fill::Background), pad: (20, 20), gap: 12, round: Round::Medium, ..Frame::default() })
}

/// A file, as the prompt mentions it: from home if it's in it, quoted if it has spaces.
fn mention(path: &std::path::Path, home: &std::path::Path) -> String {
    let shown = path.strip_prefix(home).ok().filter(|p| !p.as_os_str().is_empty()).unwrap_or(path).to_string_lossy().to_string();
    let shown = if path.is_dir() && !shown.ends_with('/') { format!("{shown}/") } else { shown };
    if shown.contains(char::is_whitespace) || shown.contains('\'') { format!("\"{}\"", shown.replace('"', "\\\"")) } else { shown }
}

impl Render for Session {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some((plugin, _)) = &self.asking {
            let theme = theme(cx).clone();
            let card = crate::nodes::draw(self, &consent(plugin), &mut crate::nodes::Place::new(0, false), 520., &theme, window, cx);
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(theme.surface)
                .text_color(theme.foreground)
                .font_family(theme.ui_font.clone())
                .text_size(px(14.))
                .child(div().w(px(520.)).max_w_full().child(card))
                .into_any_element();
        }
        crate::zoom::apply(window);
        crate::pick::frame();
        let theme = theme(cx).clone();
        if let Some(ratio) = self.layout.fit(self.blocks.len(), crate::zoom::get()) {
            let mut offset = self.scroll.offset();
            offset.y *= ratio;
            self.scroll.set_offset(offset);
        }
        let (from, view) = (-self.scroll.offset().y, self.scroll.bounds().size.height);
        let mut pending = false;
        let width = f32::from(window.viewport_size().width) - 2. * 16. * crate::zoom::get();
        let items = (0..self.blocks.len())
            .map(|ix| {
                let busy = self.blocks[ix].growing;
                let skipped = (!busy && !self.pinned).then(|| self.layout.skipped(ix, from, view)).flatten();
                let (content, settled) = match skipped {
                    Some(height) => (div().h(height).into_any_element(), true),
                    None => {
                        crate::typeset::take_pending();
                        let block = &self.blocks[ix];
                        let content = crate::nodes::draw(self, &block.node, &mut crate::nodes::Place::new(block.slot, busy), width, &theme, window, cx);
                        let waiting = crate::typeset::take_pending();
                        pending |= waiting;
                        (content, !waiting && !busy)
                    }
                };
                crate::transcript::Item { content, skipped: skipped.is_some(), settled, growing: busy }
            })
            .collect();
        self.layout.hold((!self.pinned).then_some(from));
        if self.pinned {
            self.scroll.scroll_to_bottom();
            self.pinned = pending;
        }
        let mut footer = crate::nodes::Place::new(0, false);
        let queued: Vec<AnyElement> = self.above.iter().map(|node| crate::nodes::draw(self, node, &mut footer, width, &theme, window, cx)).collect();
        let status = self.status.as_ref().map(|node| crate::nodes::draw(self, node, &mut footer, width, &theme, window, cx));
        // The commands what's typed could be: the picked one marked; a click takes one.
        let from = self.suggested.saturating_sub(crate::ui::list::ROWS - 1);
        let suggestions: Vec<AnyElement> = self
            .suggestions(cx)
            .into_iter()
            .filter(|_| self.prompting)
            .enumerate()
            .skip(from)
            .take(crate::ui::list::ROWS)
            .map(|(ix, suggestion)| {
                let picked = ix == self.suggested;
                crate::ui::list::row(("suggestion", ix), picked, &theme)
                    .text_sm()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.suggested = ix;
                        this.complete(cx);
                        this.input.read(cx).focus(window);
                    }))
                    .child(div().font_family(theme.mono_font.clone()).text_color(if picked { theme.foreground } else { theme.accent }).child(suggestion.label))
                    .child(div().text_color(theme.muted_foreground).child(suggestion.about))
                    .into_any_element()
            })
            .collect();
        let prompting = self.prompting;
        let footed = prompting || !queued.is_empty();
        let mut outside = crate::nodes::Place::new(0, false);
        outside.outer = true;
        let beside: Vec<AnyElement> = self.beside.iter().map(|node| crate::nodes::draw(self, node, &mut outside, width, &theme, window, cx)).collect();
        let barred = status.is_some() || !beside.is_empty();
        let copied = crate::pick::notice().map(|what| {
            div()
                .absolute()
                .bottom(px(10.))
                .right(px(18.))
                .px_2()
                .py(px(2.))
                .rounded_md()
                .bg(theme.foreground)
                .text_xs()
                .text_color(theme.background)
                .child(what)
        });
        div()
            .key_context("Session")
            .relative()
            // Files dropped on the window: their paths, into the prompt, for the agent to read.
            .on_drop(cx.listener(|this, dropped: &gpui::ExternalPaths, window, cx| this.attach(dropped.paths(), window, cx)))
            .on_action(cx.listener(|this, _: &Stop, _, cx| this.tell(Told::Cancel, cx)))
            .on_action(cx.listener(|this, _: &ReloadPlugin, window, cx| {
                this.reload(cx);
                this.show(window, cx);
            }))
            .on_action(|_: &CopySelected, _, cx| {
                crate::pick::copy(cx);
            })
            // A click anywhere drops what's selected (a click on a reply then selects anew).
            .capture_any_mouse_down(|_, window, _| {
                if crate::pick::clear() {
                    window.refresh();
                }
            })
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .font_family(theme.ui_font.clone())
            .text_size(px(14.))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        // Padded inside: padding on the scrolled box itself would make it overflow by as much.
                        div()
                            .id("transcript")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .on_scroll_wheel(cx.listener(|this, _, _, _| this.pinned = false))
                            .child(self.layout.column(items, &self.scroll)),
                    )
                    .child(crate::ui::scrollbar::scrollbar(&self.scroll, theme.muted_foreground))
                    .children(self.welcome.clone().filter(|_| self.blocks.is_empty()).map(|sign| self.welcome(sign, &theme)))
                    .children(copied),
            )
            .children(footed.then(|| {
                div()
                    .border_t_1()
                    .border_color(if self.accent { theme.accent } else { theme.border })
                    .drag_over::<gpui::ExternalPaths>(move |style, _, _, _| style.bg(theme.user_message))
                    .bg(theme.surface)
                    .px_4()
                    .py_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(queued)
                    .children(suggestions)
                    .children(prompting.then(|| self.input.clone()))
            }))
            .children(barred.then(|| {
                div()
                    .px_4()
                    .py_1()
                    .bg(theme.surface)
                    .text_xs()
                    .text_color(theme.dim)
                    .child(div().flex().gap_3().children(beside).child(div().flex_1()).children(status))
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_file_is_mentioned_from_home_and_quoted_if_need_be() {
        let home = std::path::Path::new("/Users/me");
        assert_eq!(mention(std::path::Path::new("/Users/me/notes/a.md"), home), "notes/a.md");
        assert_eq!(mention(std::path::Path::new("/tmp/My Shot.png"), home), "\"/tmp/My Shot.png\"");
        assert_eq!(mention(home, home), "/Users/me");
    }

    struct Shows(std::rc::Rc<std::cell::RefCell<Vec<Told>>>);

    impl Plugin for Shows {
        fn name(&self) -> &str {
            "shows"
        }

        fn suggestions(&self, _: &str) -> Vec<Suggestion> {
            vec![]
        }

        fn save(&self) -> Option<String> {
            None
        }

        fn handle(&mut self, event: Told, _: u64) -> Vec<Effect> {
            self.0.borrow_mut().push(event.clone());
            if !matches!(event, Told::Opened { .. }) {
                return vec![];
            }
            let text = |text: &str| Node::Text(Text { text: text.into(), ..Text::default() });
            let all = Node::Row {
                children: vec![
                    text("name"),
                    Node::Code { text: "ls".into(), lang: None, tone: Tone::Accent },
                    Node::Since { before: "for ".into(), at: 0, tone: Tone::Dim },
                    Node::Button { label: "go".into(), press: "go".into() },
                ],
                gap: 8,
                center: true,
            };
            let framed = Node::Frame(tau_protocol::Frame {
                children: vec![all.clone(), Node::Typst("*a*".into()), Node::Diff { text: "+a".into(), lang: None }],
                press: Some("open".into()),
                ..Default::default()
            });
            vec![
                Effect::Show { block: 7, node: framed, growing: true },
                Effect::Show { block: 8, node: Node::Typst("b".into()), growing: true },
                Effect::Append { block: 8, text: "c".into() },
                Effect::Above(vec![all.clone(), all.clone()]),
                Effect::Status(all),
                Effect::Placeholder("Say…".into()),
            ]
        }
    }

    #[gpui::test]
    fn what_a_plugin_shows_is_drawn_and_what_is_pressed_it_is_told(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
        let told = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
        let plugin = Box::new(Shows(told.clone()));
        let (session, cx) = cx.add_window_view(|window, cx| Session::new(plugin, None, None, None, window, cx));
        cx.run_until_parked();
        session.update_in(cx, |session, window, cx| {
            assert!(matches!(&session.blocks[1].node, Node::Typst(source) if source == "bc"));
            assert!(session.blank(cx), "nothing to save");
            crate::nodes::Host::press(session, "open".into(), false, window, cx);
        });
        assert_eq!(told.borrow().last(), Some(&Told::Pressed("open".into())));
    }

    #[gpui::test]
    fn a_plugin_not_yet_allowed_is_told_nothing(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
        let told = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
        let plugin = Box::new(Shows(told.clone()));
        let ask = Some(tau_agent::sandboxed::Available { name: "shows".into(), file: "/nowhere/shows.wasm".into(), fingerprint: "x".into() });
        let (session, cx) = cx.add_window_view(|window, cx| Session::new(plugin, ask, None, None, window, cx));
        cx.run_until_parked();
        session.update_in(cx, |session, window, cx| {
            session.say("hello".into(), cx);
            crate::nodes::Host::press(session, "open".into(), false, window, cx);
            session.close(cx);
            assert!(session.blank(cx) && session.blocks.is_empty());
        });
        assert!(told.borrow().is_empty());
    }
}
