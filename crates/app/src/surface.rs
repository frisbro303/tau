//! A surface: a plugin, on screen. What's on it, and how it's put together, is its plugin's
//! to say ([`Effect::Layout`]): tau draws that, and hosts what it places: the blocks it
//! shows (scrolled, typeset, selectable), the fields it's typed in, and other surfaces.
//! It runs the plugin's agents, saves what it gives, and tells it what happens.
//!
//! Each surface's plugin instance is owned by the one that started it, and runs on a thread
//! of its own. It may message only its owner and those it owns, and do beyond itself only
//! what it's been granted ([`Grant`]): by its owner, who has it too. Closed, all it owns
//! closes with it; saved, it's saved with what it owns.
//!
//! The window is a surface of tau's manager (`manager`), the root, which has every grant: the
//! surfaces it places are the sessions, those it owns and those their owners present. It has
//! the window's keys (⌘T, ⌘W, ⌘P, ⌃Tab).
//!
//! Files dropped on a surface go into its first field, as paths. Shift held, what's selected
//! goes there too.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use futures::StreamExt as _;
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, KeyBinding, ModifiersChangedEvent, ScrollHandle, Subscription, WeakEntity, Window, actions, div, prelude::*,
};
use serde_json::Value;
use tau_agent::host::{Host as Agents, Incoming};
use tau_agent::jobs;
use tau_agent::sandboxed::{Available, available};
use tau_agent::session::Store;
use tau_protocol::{
    Command, Effect, Event, Fill, Frame, Grant, Heard, Key, Listed, Mark, Node, Open, Peer, Pick, Plugin, Round, Scroll, Target, Text, Tone, When,
};

use crate::nodes::{Host, Place, draw};
use crate::running::{Answer, Runner};
use crate::theme::theme;
use crate::ui::editor::{Editor, EditorEvent};
use crate::ui::text_field::{Cancel, Down, FastDown, FastUp, Submit, TextField, TextFieldEvent, Up};
use crate::zoom::px;

actions!(surface, [Stop, CopySelected, ReloadPlugin, NewSession, CloseSession, FindSession, EarlierSession, LaterSession]);

pub fn bind_keys(cx: &mut App) {
    let ctx = Some("Surface");
    cx.bind_keys([
        KeyBinding::new("escape", Stop, ctx),
        KeyBinding::new("cmd-c", CopySelected, ctx),
        KeyBinding::new("cmd-r", ReloadPlugin, ctx),
        KeyBinding::new("cmd-t", NewSession, ctx),
        KeyBinding::new("cmd-w", CloseSession, ctx),
        KeyBinding::new("cmd-p", FindSession, ctx),
        KeyBinding::new("ctrl-tab", EarlierSession, ctx),
        KeyBinding::new("alt-tab", EarlierSession, ctx),
        KeyBinding::new("ctrl-shift-tab", LaterSession, ctx),
        KeyBinding::new("alt-shift-tab", LaterSession, ctx),
    ]);
}

/// What a surface tells the one that owns it, or the window it's presented in.
pub enum SurfaceEvent {
    /// It's the user's move.
    Idle,
    /// A message to its owner.
    Message(String),
    /// What the surface it's in put beside it was pressed.
    Pressed(String),
    /// One it, or one under it, owns is to be shown in the window: it, its owner, and its key there.
    Present(Entity<Surface>, WeakEntity<Surface>, u64),
    /// It's being closed: the window drops it.
    Gone,
    /// Closed, its plugin's done what it asked for as it was, and so have those it owned.
    Closed,
    /// It's been saved for the first time: its owner's saved with it in.
    Stored,
}

impl EventEmitter<SurfaceEvent> for Surface {}

struct Block {
    id: u64,
    node: Node,
    growing: bool,
    slot: u64,
}

struct Field {
    view: View,
    _subscription: Subscription,
}

/// A line to type in, or an editor.
enum View {
    Line(Entity<TextField>),
    Text(Entity<Editor>),
}

/// What a layout wants of a field: a line, with its placeholder, or an editor, looking as it says.
#[derive(Clone, PartialEq)]
enum Wanted {
    Line(String),
    Text(tau_protocol::Editor),
}

impl View {
    fn text<'a>(&self, cx: &'a App) -> &'a str {
        match self {
            View::Line(line) => line.read(cx).text(),
            View::Text(editor) => editor.read(cx).text(),
        }
    }

    fn set_text(&self, text: String, cx: &mut App) {
        match self {
            View::Line(line) => line.update(cx, |line, cx| line.set_text(text, cx)),
            View::Text(editor) => editor.update(cx, |editor, cx| editor.set_text(text, cx)),
        }
    }

    fn focus(&self, window: &mut Window, cx: &App) {
        match self {
            View::Line(line) => line.read(cx).focus(window),
            View::Text(editor) => editor.read(cx).focus(window),
        }
    }

    fn element(&self) -> AnyElement {
        match self {
            View::Line(line) => div().w_full().child(line.clone()).into_any_element(),
            View::Text(editor) => div().flex_1().min_h_0().w_full().child(editor.clone()).into_any_element(),
        }
    }
}

struct Child {
    view: Entity<Surface>,
    /// Owned: shown in the window too.
    present: bool,
    /// Not owned but shown in the window: its owner, and its key there.
    presented: Option<(WeakEntity<Surface>, u64)>,
    _subscriptions: [Subscription; 2],
}

pub struct Surface {
    plugin: Runner,
    /// What its plugin last saved.
    saved: Option<String>,
    /// The window's, opened: it starts a chat if its plugin doesn't start a session.
    starting: bool,
    /// Changes typed in its fields that its plugin hasn't answered yet: what it asks for in
    /// them is moved past these. The event that told it, the field, and what changed in an
    /// editor (a line's changes are told whole).
    unanswered: Vec<(u64, String, Option<Changed>)>,
    /// It's been closed: the event that told its plugin so; and whether that's been answered.
    closed: Option<u64>,
    ended: bool,
    /// Where its plugin came from, and when its file last changed, as it was loaded.
    from: Option<Available>,
    loaded: Option<SystemTime>,
    /// Its plugin isn't allowed yet: what it's to be opened with once it is.
    asking: Option<(Available, Option<String>)>,
    agents: Agents,
    layout: Option<Node>,
    blocks: Vec<Block>,
    scroll: ScrollHandle,
    transcript: crate::transcript::Layout,
    /// Kept at the end, as what was opened is typeset.
    pinned: bool,
    /// What of its blocks didn't typeset, and its plugin's been told so.
    untypeset: std::collections::HashSet<(u64, String, String)>,
    /// Going to the end this frame: where the view was isn't held.
    ending: bool,
    fields: BTreeMap<String, Field>,
    /// What its plugin may do beyond itself.
    grants: Vec<Grant>,
    /// Owned by another than the manager: saved with it, not resumed on its own.
    owned: bool,
    /// What the surface it's in puts where it has [`Node::Beside`].
    pub beside: Vec<Node>,
    /// Whether it's shown; and if not, whether a turn's ended unseen.
    shown: bool,
    unseen: bool,
    store: Option<Store>,
    session: Option<u64>,
    description: Option<String>,
    children: BTreeMap<u64, Child>,
    next: u64,
    /// Closed while working: kept until the turn's ended.
    closing: Vec<Child>,
    focused: Option<u64>,
    /// The surfaces in it, as its plugin was last told them.
    told: Vec<Open>,
    /// The window's: it has the window's keys.
    root: bool,
    /// The one that owns it.
    owner: WeakEntity<Surface>,
    /// The window's, since another session was shown: a scroll's momentum from before isn't
    /// the new one's, so the scrolling's dropped till a new scroll starts, or it stops.
    settling: std::rc::Rc<std::cell::Cell<Option<std::time::Instant>>>,
    slot: u64,
    drawn_blocks: RefCell<Option<AnyElement>>,
}

impl Surface {
    /// A surface of `plugin`, with `grants`, on `model` if one's given; or `saved`, gone on with.
    pub fn new(
        plugin: Box<dyn Plugin + Send>,
        from: Option<Available>,
        grants: Vec<Grant>,
        model: Option<String>,
        saved: Option<(u64, Value)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let restoring = saved.as_ref().map(|(_, session)| session["agent"].clone());
        let wanted = if saved.is_some() { None } else { model.or_else(|| std::env::var("TAU_MODEL").ok()) };
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Incoming>();
        cx.spawn_in(window, async move |this, cx| {
            while let Some(incoming) = rx.next().await {
                let mut all = vec![incoming];
                while let Ok(incoming) = rx.try_recv() {
                    all.push(incoming);
                }
                if this.update_in(cx, |this, window, cx| all.into_iter().for_each(|incoming| this.receive(incoming, window, cx))).is_err() {
                    break;
                }
            }
        })
        .detach();
        let plugin = if cfg!(test) || from.is_none() {
            Runner::inline(plugin)
        } else {
            let (answers, mut answered) = futures::channel::mpsc::unbounded::<Answer>();
            cx.spawn_in(window, async move |this, cx| {
                while let Some(answer) = answered.next().await {
                    if this.update_in(cx, |this, window, cx| this.answered(answer, window, cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
            Runner::thread(plugin, move |answer| answers.unbounded_send(answer).is_ok())
        };
        let mut surface = Self {
            plugin,
            saved: None,
            starting: false,
            unanswered: vec![],
            closed: None,
            ended: false,
            loaded: from.as_ref().and_then(changed),
            from: from.clone(),
            asking: None,
            agents: Agents::new(wanted, restoring, move |incoming| drop(tx.unbounded_send(incoming))),
            layout: None,
            blocks: vec![],
            scroll: ScrollHandle::new(),
            transcript: Default::default(),
            pinned: false,
            untypeset: Default::default(),
            ending: false,
            fields: BTreeMap::new(),
            grants,
            owned: false,
            beside: vec![],
            shown: false,
            unseen: false,
            store: Store::new(),
            session: None,
            description: None,
            children: BTreeMap::new(),
            next: 0,
            closing: vec![],
            focused: None,
            told: vec![],
            root: false,
            owner: WeakEntity::new_invalid(),
            settling: Default::default(),
            slot: crate::nodes::next_slot(),
            drawn_blocks: RefCell::default(),
        };
        let saved = saved.map(|(id, mut saved)| {
            surface.session = Some(id);
            surface.description = saved["description"].as_str().map(str::to_string);
            surface.pinned = true;
            let saved_grants: Vec<Grant> = serde_json::from_value(saved["grants"].clone()).unwrap_or_default();
            for grant in saved_grants {
                if !surface.has(&grant) {
                    surface.grants.push(grant);
                }
            }
            let granted = saved["granted"].as_array().into_iter().flatten().filter_map(Value::as_str);
            surface.grants.extend(granted.map(|path| Grant::Files(path.into())));
            surface.owned = saved["owned"].as_bool().unwrap_or(false);
            surface.next = saved["next"].as_u64().unwrap_or(0);
            let children: Vec<Value> = saved["children"].as_array().cloned().unwrap_or_default();
            surface.restore(&children, window, cx);
            if let Some(fields) = saved.as_object_mut() {
                for ours in ["plugin", "description", "agent", "granted", "grants", "owned", "next", "children"] {
                    fields.remove(ours);
                }
            }
            saved.to_string()
        });
        match from.filter(|plugin| !plugin.allowed()) {
            Some(plugin) => surface.asking = Some((plugin, saved)),
            None => surface.opened(saved, window, cx),
        }
        surface
    }

    /// The window: a surface of tau's manager, with every grant and the window's keys.
    pub fn window(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self::new(Box::new(crate::manager::Manager::default()), None, Grant::all(), None, None, window, cx);
        (this.root, this.shown) = (true, true);
        let (finished_tx, mut finished_rx) = futures::channel::mpsc::unbounded::<jobs::Job>();
        jobs::on_finished(move |job| drop(finished_tx.unbounded_send(job.clone())));
        cx.spawn_in(window, async move |this, cx| {
            while let Some(job) = finished_rx.next().await {
                if this.update_in(cx, |this: &mut Self, window, cx| this.job_finished(&job, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        // Plugins' files are looked at now and then: what's been rebuilt is taken up once it's idle.
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this.update_in(cx, |this: &mut Self, window, cx| this.check_plugins(window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        this.starting = true;
        let open = this.retold(cx);
        this.tell(open, window, cx);
        this
    }

    /// Its plugin's opened with what it saved, and told what it may do.
    fn opened(&mut self, saved: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.tell(Event::Opened { saved }, window, cx);
        if let Some(memory) = self.memory() {
            self.tell(Event::Recalled(std::fs::read_to_string(memory).ok()), window, cx);
        }
        for grant in self.grants.clone() {
            self.tell(Event::Granted(grant), window, cx);
        }
    }

    fn tell(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking.is_some() {
            return;
        }
        let edited = match &event {
            Event::Edited { field, from, to, text } => Some((field.clone(), Some(Changed { from: *from, to: *to, len: text.len() }))),
            Event::Typed { field, .. } => Some((field.clone(), None)),
            _ => None,
        };
        let closing = matches!(event, Event::Closing);
        let (sent, answer) = self.plugin.tell(event);
        if closing {
            self.closed = Some(sent);
        }
        if let Some((field, changed)) = edited {
            self.unanswered.push((sent, field, changed));
        }
        if let Some(answer) = answer {
            self.answered(answer, window, cx);
        }
    }

    /// `at` in editor `field`'s text as its plugin had it, where it is now.
    fn moved(&self, field: &str, at: usize) -> usize {
        self.unanswered.iter().filter(|(_, id, _)| id == field).filter_map(|(.., changed)| changed.as_ref()).fold(at, |at, changed| changed.moved(at))
    }

    /// What its plugin asks of an editor, moved past what's been typed since it was told.
    fn rebased(&self, effect: Effect) -> Effect {
        match effect {
            Effect::Edit { id, from, to, text } => Effect::Edit { from: self.moved(&id, from), to: self.moved(&id, to), id, text },
            Effect::Select { id, from, to } => Effect::Select { from: self.moved(&id, from), to: self.moved(&id, to), id },
            Effect::Mark { id, marks } => {
                let marks = marks.into_iter().map(|mark| Mark { from: self.moved(&id, mark.from), to: self.moved(&id, mark.to), ..mark }).collect();
                Effect::Mark { id, marks }
            }
            effect => effect,
        }
    }

    /// What its plugin asked for, done; what comes of it, told.
    fn answered(&mut self, answer: Answer, window: &mut Window, cx: &mut Context<Self>) {
        if !self.plugin.current(&answer) {
            return;
        }
        if let Some(saved) = answer.saved {
            self.saved = saved;
        }
        self.unanswered.retain(|(sent, ..)| *sent > answer.told);
        let mut events = vec![];
        let mut crossed = vec![];
        for effect in answer.effects {
            let typed_in = |id: &str| self.unanswered.iter().any(|(_, field, _)| field == id);
            match &effect {
                // A line set as it was before what's been typed since: what's typed stands,
                // and its plugin's told it.
                Effect::SetField { id, .. } if typed_in(id) && matches!(self.fields.get(id).map(|f| &f.view), Some(View::Line(_))) => continue,
                Effect::Edit { id, .. } | Effect::SetField { id, .. } if typed_in(id) && !crossed.contains(id) => crossed.push(id.clone()),
                _ => {}
            }
            let effect = self.rebased(effect);
            events.extend(self.perform(effect, window, cx));
        }
        for event in events {
            self.tell(event, window, cx);
        }
        // Its plugin changed an editor's text as it was before what's been typed since: what's
        // typed will reach it as typed in the text without its change, so it's told the text
        // as it is now, whole, after that (as long as its copy, whatever went where).
        for field in crossed {
            if let Some(Field { view: View::Text(editor), .. }) = self.fields.get(&field) {
                let text = editor.read(cx).text().to_string();
                let (_, answer) = self.plugin.tell(Event::Edited { field, from: 0, to: text.len(), text });
                if let Some(answer) = answer {
                    self.answered(answer, window, cx);
                }
            }
        }
        if self.closed.is_some_and(|closed| answer.told >= closed) {
            (self.closed, self.ended) = (None, true);
            self.ended(cx);
        }
        // Its plugin didn't start one: a chat, alone.
        if std::mem::take(&mut self.starting)
            && self.children.is_empty()
            && let Ok(key) = self.start(Target::New("chat".into()), window, cx)
        {
            self.focus(key, window, cx);
        }
        cx.notify();
    }

    fn perform(&mut self, effect: Effect, window: &mut Window, cx: &mut Context<Self>) -> Vec<Event> {
        let event = match effect {
            Effect::Show { block, node, growing } => {
                match self.blocks.iter_mut().rev().find(|b| b.id == block) {
                    Some(shown) => (shown.node, shown.growing) = (node, growing),
                    None => self.blocks.push(Block { id: block, node, growing, slot: crate::nodes::next_slot() }),
                }
                None
            }
            Effect::Append { block, text } => {
                if let Some(source) = self.blocks.iter_mut().rev().find(|b| b.id == block).and_then(|b| source_in(&mut b.node)) {
                    source.push_str(&text);
                }
                None
            }
            Effect::Clear => {
                self.blocks.clear();
                self.transcript.reset();
                crate::pick::forget();
                (self.session, self.description, self.saved) = (None, None, None);
                None
            }
            Effect::Layout(node) => {
                self.lay_out(node, window, cx);
                None
            }
            Effect::SetField { id, text } => {
                if let Some(field) = self.fields.get(&id) {
                    field.view.set_text(text, cx);
                }
                None
            }
            Effect::Edit { id, from, to, text } => {
                if let Some(Field { view: View::Text(editor), .. }) = self.fields.get(&id) {
                    editor.update(cx, |editor, cx| editor.edit(from, to, &text, cx));
                }
                None
            }
            Effect::Select { id, from, to } => {
                if let Some(Field { view: View::Text(editor), .. }) = self.fields.get(&id) {
                    editor.update(cx, |editor, cx| editor.select(from, to, cx));
                }
                None
            }
            Effect::FocusField(id) => {
                if let Some(field) = self.fields.get(&id) {
                    field.view.focus(window, cx);
                }
                None
            }
            Effect::Mark { id, marks } => {
                if let Some(Field { view: View::Text(editor), .. }) = self.fields.get(&id) {
                    editor.update(cx, |editor, cx| editor.set_marks(marks, cx));
                }
                None
            }
            Effect::Wake { after, tag } => {
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(after)).await;
                    this.update_in(cx, |this, window, cx| this.tell(Event::Woke(tag), window, cx)).ok();
                })
                .detach();
                None
            }
            Effect::Check { tag, source } => {
                let (send, found) = futures::channel::oneshot::channel();
                crate::typeset::check(source, move |problems| drop(send.send(problems)));
                cx.spawn_in(window, async move |this, cx| {
                    if let Ok(problems) = found.await {
                        this.update_in(cx, |this, window, cx| this.tell(Event::Checked { tag, problems }, window, cx)).ok();
                    }
                })
                .detach();
                None
            }
            Effect::Pick(_) if !self.has(&Grant::Pick) => Some(self.refused("ask you to pick a file")),
            Effect::Pick(pick) => {
                self.pick(pick, window, cx);
                None
            }
            Effect::Read(path) => {
                let text = self.may_use(&path).and_then(|file| std::fs::read_to_string(file).map_err(|e| e.to_string()));
                Some(Event::Read { path, text })
            }
            Effect::Write { path, text } => {
                let done = self.may_use(&path).and_then(|file| write(&file, &text).map_err(|e| e.to_string()));
                Some(Event::Wrote { path, done })
            }
            Effect::List(path) => {
                let files = self.may_use(&path).and_then(|folder| files(&folder).map_err(|e| e.to_string()));
                Some(Event::Files { path, files })
            }
            Effect::Scroll(scroll) => {
                let page = self.scroll.bounds().size.height * 0.5;
                match scroll {
                    Scroll::Up => self.scroll_by(px(60.)),
                    Scroll::Down => self.scroll_by(-px(60.)),
                    Scroll::PageUp => self.scroll_by(page),
                    Scroll::PageDown => self.scroll_by(-page),
                    Scroll::End => {
                        self.scroll.scroll_to_bottom();
                        self.ending = true;
                    }
                }
                None
            }
            Effect::Remember(text) => {
                let memory = self.memory().ok_or_else(|| "there's nowhere to keep it".to_string());
                let kept = memory.and_then(|file| remember(&file, &text).map_err(|e| e.to_string()));
                kept.err().map(|why| Event::Failed(format!("Couldn't remember that: {why}")))
            }
            Effect::Describe(description) => {
                self.description = Some(description);
                None
            }
            Effect::Save => self.save_session(cx).err().map(|why| Event::Failed(format!("Couldn't save the conversation: {why}"))),
            Effect::Agent(id, Command::Create(setup)) if !self.has(&Grant::Models) || (setup.tools != Some(vec![]) && !self.has(&Grant::Tools)) => {
                let what = if self.has(&Grant::Models) { "tau's tools" } else { "your models" };
                Some(Event::Agent(id, Heard::Error(format!("It hasn't been given {what}."))))
            }
            Effect::Agent(id, command) => {
                let ticking = self.working();
                let heard = self.agents.command(id, command);
                if !ticking && self.working() {
                    self.tick(cx);
                }
                heard.map(|heard| Event::Agent(id, heard))
            }
            Effect::Copy(_) if !self.has(&Grant::Clipboard) => Some(self.refused("use the clipboard")),
            Effect::Copy(text) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                None
            }
            Effect::ListPlugins => Some(Event::Plugins(match tau_agent::plugins::ready() {
                Some(loaded) => tau_agent::plugins::report(loaded),
                None => "The plugins are still loading.".into(),
            })),
            Effect::YourTurn => {
                self.unseen = !self.shown;
                cx.emit(SurfaceEvent::Idle);
                None
            }
            Effect::ListSessions | Effect::Focus(_) if !self.root => Some(self.refused("manage the window")),
            Effect::Start(Target::Open(_) | Target::Saved(_)) if !self.root => Some(self.refused("open sessions")),
            Effect::ListSessions => Some(Event::Sessions(self.listed(cx))),
            Effect::Start(target) => {
                return match self.start(target, window, cx) {
                    Ok(key) => vec![self.retold(cx), Event::Started(key)],
                    Err(why) => vec![Event::Failed(why)],
                };
            }
            Effect::Focus(key) => {
                self.focus(key, window, cx);
                None
            }
            Effect::CloseSession(key) => {
                self.close_child(key, window, cx);
                Some(self.retold(cx))
            }
            Effect::Send { to: Peer::Owner, body } => {
                if !self.root {
                    cx.emit(SurfaceEvent::Message(body));
                }
                None
            }
            Effect::Send { to: Peer::Child(key), body } => {
                if let Some(child) = self.owned_child(key) {
                    child.update(cx, |child, cx| child.tell(Event::Message { from: Peer::Owner, body }, window, cx));
                }
                None
            }
            Effect::Grant { to, grant } => match (self.owned_child(to), real(grant)) {
                (_, Err(why)) => Some(Event::Failed(format!("Couldn't give that: {why}"))),
                (Some(child), Ok(grant)) if self.has(&grant) => {
                    child.update(cx, |child, cx| child.grant(grant, window, cx));
                    None
                }
                _ => Some(self.refused("give that")),
            },
            Effect::Revoke { to, grant } => {
                if let (Some(child), Ok(grant)) = (self.owned_child(to), real(grant)) {
                    child.update(cx, |child, cx| child.revoke(&grant, window, cx));
                }
                None
            }
            Effect::Present(key) => match self.owned_child(key) {
                Some(child) if self.has(&Grant::Window) && !self.root => {
                    if let Some(owned) = self.children.get_mut(&key) {
                        owned.present = true;
                    }
                    cx.emit(SurfaceEvent::Present(child, cx.entity().downgrade(), key));
                    None
                }
                _ => Some(self.refused("show sessions in the window")),
            },
        };
        event.into_iter().collect()
    }

    /// The user's asked to pick something for its plugin: what they pick, it's told, and may use.
    fn pick(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        let options = |files, directories| gpui::PathPromptOptions { files, directories, multiple: false, prompt: None };
        let home = std::env::home_dir().unwrap_or_default();
        let picked = match pick {
            Pick::File => cx.prompt_for_paths(options(true, false)),
            Pick::Folder => cx.prompt_for_paths(options(false, true)),
            Pick::New(name) => {
                let new = cx.prompt_for_new_path(&home, Some(&name));
                cx.spawn_in(window, async move |this, cx| {
                    let picked = new.await.ok().and_then(Result::ok).flatten();
                    this.update_in(cx, |this, window, cx| this.picked(picked, window, cx)).ok();
                })
                .detach();
                return;
            }
        };
        cx.spawn_in(window, async move |this, cx| {
            let picked = picked.await.ok().and_then(Result::ok).flatten().and_then(|paths| paths.into_iter().next());
            this.update_in(cx, |this, window, cx| this.picked(picked, window, cx)).ok();
        })
        .detach();
    }

    /// What the user picked: the user's to give, so its plugin may use it.
    fn picked(&mut self, picked: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let picked = picked.and_then(|path| resolved(&path).ok()).map(|path| path.display().to_string());
        if let Some(path) = &picked
            && !self.has(&Grant::Files(path.clone()))
        {
            self.grants.push(Grant::Files(path.clone()));
        }
        self.tell(Event::Picked(picked), window, cx);
    }

    /// Where what its plugin remembers is kept: `~/.tau/memory/<plugin>`.
    fn memory(&self) -> Option<PathBuf> {
        let name = &self.from.as_ref()?.name;
        Some(std::env::home_dir()?.join(".tau/memory").join(name))
    }

    fn has(&self, grant: &Grant) -> bool {
        self.grants.iter().any(|mine| mine.covers(grant))
    }

    /// `path`, as it really is, if its plugin may read and write it.
    fn may_use(&self, path: &str) -> Result<PathBuf, String> {
        usable(&self.grants, path)
    }

    fn refused(&self, what: &str) -> Event {
        Event::Failed(format!("It may not {what}: it hasn't been given that."))
    }

    /// More its plugin may do, from its owner.
    fn grant(&mut self, grant: Grant, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has(&grant) {
            self.grants.push(grant.clone());
            self.tell(Event::Granted(grant), window, cx);
        }
    }

    /// What `grant` covers, taken back from it and all it owns.
    fn revoke(&mut self, grant: &Grant, window: &mut Window, cx: &mut Context<Self>) {
        let (gone, kept) = std::mem::take(&mut self.grants).into_iter().partition(|mine| grant.covers(mine));
        self.grants = kept;
        for gone in gone {
            self.tell(Event::Revoked(gone), window, cx);
        }
        let owned: Vec<Entity<Surface>> = self.children.values().filter(|child| child.presented.is_none()).map(|child| child.view.clone()).collect();
        for child in owned {
            child.update(cx, |child, cx| child.revoke(grant, window, cx));
        }
    }

    /// One it owns, by its key.
    fn owned_child(&self, key: u64) -> Option<Entity<Surface>> {
        self.children.get(&key).filter(|child| child.presented.is_none()).map(|child| child.view.clone())
    }

    /// Its plugin's layout: the fields it has are made, and one new to it is typed in.
    fn lay_out(&mut self, node: Node, window: &mut Window, cx: &mut Context<Self>) {
        let mut wanted = vec![];
        fields_in(&node, &mut wanted);
        let had: Vec<(String, Wanted)> = self
            .layout
            .as_ref()
            .map(|layout| {
                let mut had = vec![];
                fields_in(layout, &mut had);
                had
            })
            .unwrap_or_default();
        self.layout = Some(node);
        for (id, want) in &wanted {
            let fits =
                matches!((self.fields.get(id).map(|field| &field.view), want), (Some(View::Line(_)), Wanted::Line(_)) | (Some(View::Text(_)), Wanted::Text(_)));
            if !fits {
                let field = self.field(id.clone(), want, window, cx);
                self.fields.insert(id.clone(), field);
            }
            match (&self.fields[id].view, want) {
                (View::Line(line), Wanted::Line(placeholder)) => line.update(cx, |line, cx| line.set_placeholder(placeholder.clone(), cx)),
                (View::Text(editor), Wanted::Text(look)) => editor.update(cx, |editor, cx| editor.set_look(look.clone(), cx)),
                _ => {}
            }
        }
        let new = wanted.iter().find(|(id, _)| !had.iter().any(|(was, _)| was == id));
        if let Some((id, _)) = new
            && self.shown
        {
            if self.root {
                self.fields[id].view.set_text(String::new(), cx);
            }
            self.fields[id].view.focus(window, cx);
        } else if self.root
            && wanted.is_empty()
            && !had.is_empty()
            && let Some(key) = self.focused
        {
            self.focus(key, window, cx);
        }
    }

    /// A field, `id`: what's typed in it, and its keys, told.
    fn field(&mut self, id: String, want: &Wanted, window: &mut Window, cx: &mut Context<Self>) -> Field {
        if let Wanted::Text(look) = want {
            let view = cx.new(|cx| Editor::new(look.clone(), cx));
            let subscription = cx.subscribe_in(&view, window, move |this, _, event, window, cx| {
                let field = id.clone();
                let event = match event.clone() {
                    EditorEvent::Edited { from, to, text } => Event::Edited { field, from, to, text },
                    EditorEvent::Selected(range) => Event::Selected { field, from: range.start, to: range.end },
                    EditorEvent::Keystroke(keystroke) => Event::Keystroke { field, keystroke },
                };
                this.tell(event, window, cx);
            });
            return Field { view: View::Text(view), _subscription: subscription };
        }
        let view = cx.new(|cx| TextField::new("", "", cx));
        let subscription = cx.subscribe_in(&view, window, move |this, view, event, window, cx| {
            let field = id.clone();
            let key = |key| Event::Key { field: Some(field.clone()), key };
            let entered = |when| Event::Entered { field: field.clone(), text: view.read(cx).expanded(), when };
            let event = match event {
                TextFieldEvent::Changed => Event::Typed { field: field.clone(), text: view.read(cx).text().to_string() },
                TextFieldEvent::Submit => entered(When::Next),
                TextFieldEvent::SubmitNow => entered(When::Now),
                TextFieldEvent::SubmitLater => entered(When::Later),
                TextFieldEvent::Cancel => key(Key::Escape),
                TextFieldEvent::Up => key(Key::Up),
                TextFieldEvent::Down => key(Key::Down),
                TextFieldEvent::FastUp => key(Key::FastUp),
                TextFieldEvent::FastDown => key(Key::FastDown),
                TextFieldEvent::Complete => key(Key::Tab),
            };
            this.tell(event, window, cx);
        });
        Field { view: View::Line(view), _subscription: subscription }
    }

    /// The first field it lays out: where what's dropped on it goes.
    fn first_field(&self) -> Option<&Entity<TextField>> {
        let mut all = vec![];
        fields_in(self.layout.as_ref()?, &mut all);
        all.iter().find_map(|(id, _)| match self.fields.get(id).map(|field| &field.view) {
            Some(View::Line(line)) => Some(line),
            _ => None,
        })
    }

    /// The first field it lays out, of whatever kind.
    fn any_field(&self) -> Option<&Field> {
        let mut all = vec![];
        fields_in(self.layout.as_ref()?, &mut all);
        all.iter().find_map(|(id, _)| self.fields.get(id))
    }

    fn scroll_by(&mut self, by: gpui::Pixels) {
        self.pinned = false;
        let mut offset = self.scroll.offset();
        offset.y = (offset.y + by).max(-self.scroll.max_offset().height).min(px(0.));
        self.scroll.set_offset(offset);
    }

    /// It's the one on screen: its first field takes what's typed, and what's selected with
    /// shift held.
    pub fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.shown, self.unseen) = (true, false);
        // A selection is this surface's blocks, no one else's.
        crate::pick::forget();
        if let Some(field) = self.first_field().cloned() {
            field.read(cx).focus(window);
            let surface = cx.entity().downgrade();
            crate::pick::on_into_prompt(move |text, window, cx| {
                field.update(cx, |field, cx| field.insert(&text, cx));
                field.read(cx).focus(window);
                surface.update(cx, |_, cx| cx.notify()).ok();
            });
        } else if let Some(field) = self.any_field() {
            field.view.focus(window, cx);
        }
        cx.notify();
    }

    pub fn hide(&mut self) {
        self.shown = false;
    }

    /// What it's listed as: as it's been described, or till then "New session".
    pub fn description(&self) -> String {
        self.description.clone().unwrap_or_else(|| "New session".into())
    }

    pub fn model(&self) -> &str {
        self.agents.model()
    }

    pub fn working(&self) -> bool {
        self.agents.working()
    }

    /// Its turn's ended while it wasn't shown: it's the user's move.
    fn waiting(&self) -> bool {
        self.unseen && !self.working()
    }

    /// A turn, or a background job of its own, is running.
    fn busy(&self) -> bool {
        self.working() || self.agents.jobs() > 0
    }

    /// Nothing said, typed or going on: it can give way without a trace.
    fn blank(&self, cx: &App) -> bool {
        let typed = self.fields.values().any(|field| !field.view.text(cx).is_empty());
        self.session.is_none() && (self.asking.is_some() || self.saved.is_none()) && !self.busy() && !typed
    }

    /// It's being closed, and all it owns.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
    fn ended(&mut self, cx: &mut Context<Self>) {
        if self.ended && self.closing.is_empty() {
            cx.emit(SurfaceEvent::Closed);
        }
    }

    /// Something from tau itself: its plugin's told, as something that failed.
    pub fn say(&mut self, note: String, window: &mut Window, cx: &mut Context<Self>) {
        self.tell(Event::Failed(note), window, cx);
    }

    fn save_session(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let (Some(state), Some(store)) = (self.saved.clone(), &self.store) else { return Ok(()) };
        let mut session: serde_json::Map<String, Value> = serde_json::from_str(&state).map_err(|e| e.to_string())?;
        session.insert("plugin".into(), self.plugin.name().into());
        session.insert("description".into(), self.description().into());
        session.insert("agent".into(), self.agents.save());
        session.insert("grants".into(), serde_json::to_value(&self.grants).unwrap_or_default());
        if self.owned {
            session.insert("owned".into(), true.into());
        }
        session.insert("next".into(), self.next.into());
        let children: Vec<Value> = self
            .children
            .iter()
            .filter(|(_, child)| child.presented.is_none())
            .filter_map(|(&key, child)| Some(serde_json::json!({ "key": key, "session": child.view.read(cx).session?, "present": child.present })))
            .collect();
        session.insert("children".into(), children.into());
        let id = match self.session {
            Some(id) => id,
            None => store.create().map_err(|e| e.to_string())?,
        };
        store.save(id, &Value::Object(session)).map_err(|e| e.to_string())?;
        if self.session.replace(id).is_none() {
            cx.emit(SurfaceEvent::Stored);
        }
        Ok(())
    }

    /// The clocks (a turn's, and a running tool's) go on while it works.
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

    fn receive(&mut self, incoming: Incoming, window: &mut Window, cx: &mut Context<Self>) {
        for (id, heard) in self.agents.receive(incoming) {
            self.tell(Event::Agent(id, heard), window, cx);
        }
    }

    /// A background job finished: told to the surface that started it.
    fn job_finished(&mut self, job: &jobs::Job, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.agents.owns(job) {
            for (id, heard) in self.agents.job_finished(job.clone()) {
                self.tell(Event::Agent(id, heard), window, cx);
            }
            return true;
        }
        let children: Vec<Entity<Surface>> = self.children.values().chain(&self.closing).map(|child| child.view.clone()).collect();
        children.into_iter().any(|child| child.update(cx, |child, cx| child.job_finished(job, window, cx)))
    }

    /// Files, put in its first field where the cursor is, as [`mention`] has them.
    fn attach(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.first_field().cloned() else { return };
        let home = std::env::home_dir().unwrap_or_else(|| "/".into());
        let text = paths.iter().map(|p| mention(p, &home)).collect::<Vec<_>>().join(" ");
        let before = field.read(cx).text().to_string();
        let gap = if before.is_empty() || before.ends_with(char::is_whitespace) { "" } else { " " };
        field.update(cx, |field, cx| field.insert(&format!("{gap}{text} "), cx));
        field.read(cx).focus(window);
        cx.notify();
    }

    /// Its plugin, anew, from its file as it is now: what it had is handed to the new one
    /// (its agents, and what's shown, stay tau's). Not while a turn runs.
    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.from.as_ref().map(|from| from.name.clone()) else { return };
        if self.working() {
            return self.say("Still working: reload the plugin (⌘R) once the turn has ended.".into(), window, cx);
        }
        let Some(plugin) = tau_agent::sandboxed::named(&name) else {
            return self.say(format!("There's no plugin “{name}” to reload."), window, cx);
        };
        self.plugin.swap(Box::new(plugin.open()));
        let saved = match self.asking.take() {
            Some((_, saved)) => saved,
            None => self.saved.clone(),
        };
        (self.loaded, self.from) = (changed(&plugin), Some(plugin.clone()));
        (self.layout, self.pinned) = (None, true);
        self.blocks.clear();
        self.told.clear();
        self.transcript.reset();
        crate::pick::forget();
        if plugin.allowed() {
            self.opened(saved, window, cx);
            self.sync(window, cx);
        } else {
            self.asking = Some((plugin, saved));
        }
        cx.notify();
    }

    /// Its plugin, and those of the surfaces in it, reloaded if their files have changed
    /// since, and they're idle.
    fn check_plugins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(from) = &self.from
            && !self.working()
            && changed(from) != self.loaded
        {
            self.reload(window, cx);
        }
        let children: Vec<Entity<Surface>> = self.children.values().chain(&self.closing).map(|child| child.view.clone()).collect();
        for child in children {
            child.update(cx, |child, cx| child.check_plugins(window, cx));
        }
    }

    fn allow(&mut self, always: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((plugin, saved)) = self.asking.take() else { return };
        if let Err(why) = plugin.allow(always) {
            eprintln!("tau: couldn't keep that {} is allowed: {why}", plugin.name);
        }
        self.opened(saved, window, cx);
        self.show(window, cx);
    }
}

/// The surfaces in one: those it owns, and in the window, those presented.
impl Surface {
    /// One of `plugin` it owns, as `key` if it's to have that one: the manager's own have every
    /// grant, others none to begin with.
    fn create(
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
    fn restore(&mut self, children: &[Value], window: &mut Window, cx: &mut Context<Self>) {
        let store = Store::new();
        for saved in children {
            let (Some(key), Some(id)) = (saved["key"].as_u64(), saved["session"].as_u64()) else { continue };
            let Some(session) = store.as_ref().and_then(|store| store.load(id).ok()) else { continue };
            let Some(plugin) = session["plugin"].as_str().and_then(tau_agent::sandboxed::named) else { continue };
            self.create(plugin, None, Some((id, session)), Some(key), window, cx);
            self.next = self.next.max(key + 1);
            if let Some(child) = self.children.get_mut(&key) {
                child.present = saved["present"].as_bool().unwrap_or(false);
            }
        }
    }

    /// Those it, and those it owns, present in the window: each, its owner, and its key there.
    fn presented(&self, cx: &App) -> Vec<(Entity<Surface>, WeakEntity<Surface>, u64)> {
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
    fn adopt(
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
            let me = cx.entity().downgrade();
            view.update(cx, |child, _| child.owner = me);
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
                if !child.read(cx).working() {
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

    fn start(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) -> Result<u64, String> {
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
                    tau_agent::sandboxed::named(&name).ok_or(format!("Couldn't resume: it's a session of “{name}”, which isn't in ~/.tau/plugins/."))?;
                Ok(self.create(plugin, None, Some((id, saved)), None, window, cx))
            }
            Target::New(name) => {
                let plugin = tau_agent::sandboxed::named(&name).ok_or(format!("There's no plugin “{name}”."))?;
                let model = match self.root {
                    true => self.focused.and_then(|key| self.children.get(&key)).map(|child| child.view.read(cx).model().to_string()),
                    false => Some(self.model().to_string()),
                };
                Ok(self.create(plugin, model.filter(|m| !m.is_empty()), None, None, window, cx))
            }
        }
    }

    fn focus(&mut self, key: u64, window: &mut Window, cx: &mut Context<Self>) {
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
    fn close_child(&mut self, key: u64, window: &mut Window, cx: &mut Context<Self>) {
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

    fn snapshot(&self, cx: &App) -> Vec<Open> {
        let snapshot = |(&key, child): (&u64, &Child)| {
            let surface = child.view.read(cx);
            Open {
                key,
                description: surface.description(),
                plugin: surface.plugin.name().to_string(),
                working: surface.working(),
                waiting: surface.waiting(),
                busy: surface.busy(),
                blank: surface.blank(cx),
            }
        };
        self.children.iter().map(snapshot).collect()
    }

    fn retold(&mut self, cx: &App) -> Event {
        self.told = self.snapshot(cx);
        Event::Open(self.told.clone())
    }

    /// Its plugin's told of the surfaces in it when they've changed.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.snapshot(cx);
        if now != self.told && (self.root || !now.is_empty()) {
            self.told = now.clone();
            self.tell(Event::Open(now), window, cx);
        }
    }

    /// What's saved and not open, then a new session of each plugin.
    fn listed(&self, cx: &App) -> Vec<Listed> {
        let open: Vec<u64> = self.children.values().filter_map(|child| child.view.read(cx).session).collect();
        let mut all = vec![];
        if let Some(store) = Store::new() {
            let now = SystemTime::now();
            all.extend(store.list().into_iter().filter(|s| !open.contains(&s.id) && !s.owned).map(|s| {
                let about = ago(now.duration_since(s.saved).unwrap_or_default());
                Listed { target: Target::Saved(s.id), description: s.description, about }
            }));
        }
        all.extend(available().into_iter().filter(|plugin| !tau_agent::sandboxed::GIVEN.contains(&plugin.name.as_str())).map(|plugin| {
            let about = if plugin.allowed() { "plugin" } else { "plugin, not run before" };
            Listed { description: format!("New {} session", plugin.name), about: about.into(), target: Target::New(plugin.name) }
        }));
        all
    }

    fn overlaid(&self) -> bool {
        fn over(node: &Node) -> bool {
            match node {
                Node::Over { .. } => true,
                Node::Row { children, .. } | Node::Column(children) | Node::Split(children) => children.iter().any(over),
                Node::Frame(frame) => frame.children.iter().any(over),
                _ => false,
            }
        }
        self.layout.as_ref().is_some_and(over)
    }

    fn key(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        self.tell(Event::Key { field: None, key }, window, cx);
    }

    /// ⌃Tab, and with nothing held to let go of (from the menu, say), taken at once.
    fn step(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        self.key(key, window, cx);
        let held = window.modifiers();
        if !held.control && !held.alt {
            self.key(Key::LetGo, window, cx);
        }
    }

    fn modifiers_changed(&mut self, event: &ModifiersChangedEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlaid() && !event.modifiers.control && !event.modifiers.alt {
            self.key(Key::LetGo, window, cx);
        }
    }
}

impl Host for Surface {
    fn press(&mut self, what: String, outer: bool, window: &mut Window, cx: &mut Context<Self>) {
        if outer {
            return cx.emit(SurfaceEvent::Pressed(what));
        }
        if self.asking.is_some() {
            match what.as_str() {
                "always" | "allow" => self.allow(what == "always", window, cx),
                _ => cx.emit(SurfaceEvent::Message(tau_protocol::Request::Close.body())),
            }
            return;
        }
        // A drag across its text selects it: that's not a click.
        if crate::pick::selected().is_some() {
            return;
        }
        self.transcript.release();
        self.tell(Event::Pressed(what), window, cx);
    }

    fn session(&self, key: u64) -> AnyElement {
        match self.children.get(&key) {
            Some(child) => div().flex_1().min_h_0().child(child.view.clone()).into_any_element(),
            None => div().flex_1().into_any_element(),
        }
    }

    fn field(&self, id: &str) -> AnyElement {
        match self.fields.get(id) {
            Some(field) => field.view.element(),
            None => div().into_any_element(),
        }
    }

    fn beside(&self) -> &[Node] {
        &self.beside
    }

    fn blocks(&self) -> AnyElement {
        self.drawn_blocks.borrow_mut().take().unwrap_or_else(|| div().flex_1().into_any_element())
    }
}

pub fn changed(plugin: &Available) -> Option<SystemTime> {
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

/// `grant`, its path as it really is.
fn real(grant: Grant) -> Result<Grant, String> {
    match grant {
        Grant::Files(path) => Ok(Grant::Files(resolved(Path::new(&path))?.display().to_string())),
        grant => Ok(grant),
    }
}

/// `path`, as it really is, if `grants` have it.
fn usable(grants: &[Grant], path: &str) -> Result<PathBuf, String> {
    let real = resolved(Path::new(path))?;
    match grants.iter().any(|grant| grant.covers(&Grant::Files(real.display().to_string()))) {
        true => Ok(real),
        false => Err(format!("{} hasn't been given it", real.display())),
    }
}

/// `path` with its links and `..` resolved, if it's there, or if the folder it'd be in is.
fn resolved(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err(format!("{} isn't a full path", path.display()));
    }
    if let Ok(real) = path.canonicalize() {
        return Ok(real);
    }
    match (path.parent().map(Path::canonicalize), path.file_name()) {
        (Some(Ok(folder)), Some(name)) if name != ".." => Ok(folder.join(name)),
        _ => Err(format!("there's no {}", path.display())),
    }
}

/// What a plugin remembers, in `file`: as private as the sessions, since it may hold what was said.
fn remember(file: &Path, text: &str) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(file.parent().unwrap_or(Path::new("/")))?;
    write(file, text)?;
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600))
}

/// `text` written to `file` whole: a new file, moved over the old.
fn write(file: &Path, text: &str) -> std::io::Result<()> {
    let new = file.with_file_name(format!(".{}.tau-new", file.file_name().unwrap_or_default().to_string_lossy()));
    std::fs::write(&new, text)?;
    std::fs::rename(&new, file)
}

fn files(folder: &Path) -> std::io::Result<Vec<String>> {
    let mut all: Vec<String> = std::fs::read_dir(folder)?
        .flatten()
        .map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) { name + "/" } else { name }
        })
        .collect();
    all.sort();
    Ok(all)
}

/// The fields in `node`, in order: their ids and what they're to be.
fn fields_in(node: &Node, out: &mut Vec<(String, Wanted)>) {
    match node {
        Node::Field { id, placeholder } => out.push((id.clone(), Wanted::Line(placeholder.clone()))),
        Node::Editor(look) => out.push((look.id.clone(), Wanted::Text(look.clone()))),
        Node::Row { children, .. } | Node::Column(children) | Node::Split(children) => children.iter().for_each(|child| fields_in(child, out)),
        Node::Frame(frame) => frame.children.iter().for_each(|child| fields_in(child, out)),
        Node::Over { under, over } => {
            fields_in(under, out);
            fields_in(over, out);
        }
        _ => {}
    }
}

/// Each surface `node` places, with what goes beside it; and where its blocks are, what's
/// shown while there are none.
fn placed<'a>(node: &'a Node, share: f32, sessions: &mut Vec<(u64, Vec<Node>)>, blocks: &mut Option<(Option<&'a Node>, f32)>) {
    match node {
        Node::Session { key, beside } => sessions.push((*key, beside.clone())),
        Node::Blocks { empty } => *blocks = Some((empty.as_deref(), share)),
        Node::Row { children, .. } | Node::Column(children) => children.iter().for_each(|child| placed(child, share, sessions, blocks)),
        Node::Split(children) => children.iter().for_each(|child| placed(child, share / children.len() as f32, sessions, blocks)),
        Node::Frame(frame) => frame.children.iter().for_each(|child| placed(child, share, sessions, blocks)),
        Node::Over { under, over } => {
            placed(under, share, sessions, blocks);
            placed(over, share, sessions, blocks);
        }
        _ => {}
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

/// Tau's own question, before a plugin it hasn't been allowed to runs: the plugin has no part in it.
fn consent(plugin: &Available) -> Node {
    let text = |text: String, tone: Option<Tone>, bold: bool, small: bool| Node::Text(Text { text, tone, bold, small, ..Text::default() });
    let can = [
        "show what it likes, and read what you type in it",
        "read and change any of your files",
        "run agents on your models, with tau's tools: they can read and change any of your files and run any command",
        "start other plugins, and give them any of this",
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

/// A file, as a field mentions it: from home if it's in it, quoted if it has spaces.
fn mention(path: &std::path::Path, home: &std::path::Path) -> String {
    let shown = path.strip_prefix(home).ok().filter(|p| !p.as_os_str().is_empty()).unwrap_or(path).to_string_lossy().to_string();
    let shown = if path.is_dir() && !shown.ends_with('/') { format!("{shown}/") } else { shown };
    if shown.contains(char::is_whitespace) || shown.contains('\'') { format!("\"{}\"", shown.replace('"', "\\\"")) } else { shown }
}

impl Surface {
    /// Its blocks, scrolled: as many as are in view, typeset; the others as tall as they were.
    fn draw_blocks(&mut self, empty: Option<&Node>, share: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = theme(cx).clone();
        if let Some(ratio) = self.transcript.fit(self.blocks.len(), crate::zoom::get()) {
            let mut offset = self.scroll.offset();
            offset.y *= ratio;
            self.scroll.set_offset(offset);
        }
        let (from, view) = (-self.scroll.offset().y, self.scroll.bounds().size.height);
        let mut pending = false;
        let mut untypeset = vec![];
        let width = f32::from(window.viewport_size().width) * share - 2. * 16. * crate::zoom::get();
        let items = (0..self.blocks.len())
            .map(|ix| {
                let busy = self.blocks[ix].growing;
                let skipped = (!busy && !self.pinned).then(|| self.transcript.skipped(ix, from, view)).flatten();
                let (content, settled) = match skipped {
                    Some(height) => (div().h(height).into_any_element(), true),
                    None => {
                        crate::typeset::take_pending();
                        crate::typeset::take_failed();
                        let block = &self.blocks[ix];
                        let content = draw(self, &block.node, &mut Place::new(block.slot, busy), width, &theme, window, cx);
                        let waiting = crate::typeset::take_pending();
                        let id = self.blocks[ix].id;
                        for (text, why) in crate::typeset::take_failed() {
                            if self.untypeset.insert((id, text.clone(), why.clone())) {
                                untypeset.push(Event::Untypeset { block: id, text, why });
                            }
                        }
                        pending |= waiting;
                        (content, !waiting && !busy)
                    }
                };
                crate::transcript::Item { content, skipped: skipped.is_some(), settled, growing: busy }
            })
            .collect();
        if !untypeset.is_empty() {
            cx.defer_in(window, move |this, window, cx| untypeset.into_iter().for_each(|event| this.tell(event, window, cx)));
        }
        let ending = std::mem::take(&mut self.ending);
        self.transcript.hold((!self.pinned && !ending).then_some(from));
        if self.pinned {
            self.scroll.scroll_to_bottom();
            self.pinned = pending;
        }
        let empty = empty.filter(|_| self.blocks.is_empty()).map(|empty| {
            let empty = draw(self, empty, &mut Place::new(self.slot, false), width, &theme, window, cx);
            div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().child(empty)
        });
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
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                // Padded inside: padding on the scrolled box itself would make it overflow by as much.
                div()
                    .id("blocks")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .on_scroll_wheel(cx.listener(|this, _, _, _| this.pinned = false))
                    .child(self.transcript.column(items, &self.scroll)),
            )
            .child(crate::ui::scrollbar::scrollbar(&self.scroll, theme.muted_foreground))
            .children(empty)
            .children(copied)
            .into_any_element()
    }
}

impl Render for Surface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme(cx).clone();
        let base = div().size_full().flex().flex_col().text_color(theme.foreground).font_family(theme.ui_font.clone()).text_size(px(14.));
        if let Some((plugin, _)) = &self.asking {
            let card = draw(self, &consent(plugin), &mut Place::new(self.slot, false), 520., &theme, window, cx);
            return base.items_center().justify_center().bg(theme.surface).child(div().w(px(520.)).max_w_full().child(card)).into_any_element();
        }
        crate::zoom::apply(window);
        let layout = self.layout.clone().or_else(|| self.focused.map(|key| Node::Session { key, beside: vec![] }));
        let (mut sessions, mut blocks) = (vec![], None);
        if let Some(layout) = &layout {
            placed(layout, 1., &mut sessions, &mut blocks);
        }
        for (key, beside) in sessions {
            if let Some(child) = self.children.get(&key) {
                child.view.update(cx, |surface, cx| {
                    if surface.beside != beside {
                        surface.beside = beside;
                        cx.notify();
                    }
                });
            }
        }
        if let Some((empty, share)) = blocks {
            crate::pick::frame();
            let empty = empty.cloned();
            let drawn = self.draw_blocks(empty.as_ref(), share, window, cx);
            *self.drawn_blocks.borrow_mut() = Some(drawn);
        }
        let width = f32::from(window.viewport_size().width);
        let drawn = layout.map(|layout| draw(self, &layout, &mut Place::new(self.slot, false), width, &theme, window, cx));
        let overlaid = self.root && self.overlaid();
        let capture = move |key: Key| {
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                if overlaid {
                    this.key(key, window, cx);
                    cx.stop_propagation();
                }
            }
        };
        let (up, down, fast_up, fast_down, enter, escape) =
            (capture(Key::Up), capture(Key::Down), capture(Key::FastUp), capture(Key::FastDown), capture(Key::Enter), capture(Key::Escape));
        let root = self.root;
        base.key_context("Surface")
            .bg(theme.background)
            .on_drop(cx.listener(|this, dropped: &gpui::ExternalPaths, window, cx| this.attach(dropped.paths(), window, cx)))
            .on_action(cx.listener(|this, _: &Stop, window, cx| this.key(Key::Escape, window, cx)))
            .on_action(cx.listener(|this, _: &ReloadPlugin, window, cx| {
                this.reload(window, cx);
                this.show(window, cx);
            }))
            .on_action(|_: &CopySelected, _, cx| {
                crate::pick::copy(cx);
            })
            .when(root, |d| {
                d.on_action(cx.listener(|this, _: &NewSession, window, cx| this.key(Key::New, window, cx)))
                    .on_action(cx.listener(|this, _: &CloseSession, window, cx| this.key(Key::Close, window, cx)))
                    .on_action(cx.listener(|this, _: &FindSession, window, cx| this.key(Key::Find, window, cx)))
                    .on_action(cx.listener(|this, _: &EarlierSession, window, cx| this.step(Key::Earlier, window, cx)))
                    .on_action(cx.listener(|this, _: &LaterSession, window, cx| this.step(Key::Later, window, cx)))
                    .on_modifiers_changed(cx.listener(Self::modifiers_changed))
            })
            .capture_action(cx.listener(move |this, _: &Up, window, cx| up(this, window, cx)))
            .capture_action(cx.listener(move |this, _: &Down, window, cx| down(this, window, cx)))
            .capture_action(cx.listener(move |this, _: &FastUp, window, cx| fast_up(this, window, cx)))
            .capture_action(cx.listener(move |this, _: &FastDown, window, cx| fast_down(this, window, cx)))
            .capture_action(cx.listener(move |this, _: &Submit, window, cx| enter(this, window, cx)))
            .capture_action(cx.listener(move |this, _: &Cancel, window, cx| escape(this, window, cx)))
            // A click anywhere drops what's selected (a click on a reply then selects anew).
            .capture_any_mouse_down(|_, window, _| {
                if crate::pick::clear() {
                    window.refresh();
                }
            })
            .children(drawn)
            .when(root, |d| d.child(settled(self.settling.clone())))
            .into_any_element()
    }
}

/// What drops the scrolling a session was shown in the middle of: till a new scroll starts,
/// or there's a pause.
fn settled(settling: std::rc::Rc<std::cell::Cell<Option<std::time::Instant>>>) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            let settling = settling.clone();
            window.on_mouse_event(move |event: &gpui::ScrollWheelEvent, phase, _, cx| {
                let Some(since) = settling.get().filter(|_| phase == gpui::DispatchPhase::Capture) else { return };
                let now = std::time::Instant::now();
                if matches!(event.touch_phase, gpui::TouchPhase::Started) || now.duration_since(since) > Duration::from_millis(150) {
                    settling.set(None);
                } else {
                    settling.set(Some(now));
                    cx.stop_propagation();
                }
            });
        },
    )
    .absolute()
    .size_0()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_plugin_asks_of_an_editor_is_moved_past_what_was_typed_since() {
        let typed = Changed { from: 4, to: 4, len: 3 };
        assert_eq!([2, 4, 5].map(|at| typed.moved(at)), [2, 4, 8]);
        let replaced = Changed { from: 2, to: 6, len: 1 };
        assert_eq!([1, 3, 6, 9].map(|at| replaced.moved(at)), [1, 3, 3, 6]);
    }

    #[test]
    fn a_dropped_file_is_mentioned_from_home_and_quoted_if_need_be() {
        let home = std::path::Path::new("/Users/me");
        assert_eq!(mention(std::path::Path::new("/Users/me/notes/a.md"), home), "notes/a.md");
        assert_eq!(mention(std::path::Path::new("/tmp/My Shot.png"), home), "\"/tmp/My Shot.png\"");
        assert_eq!(mention(home, home), "/Users/me");
    }

    struct Shows(std::sync::Arc<std::sync::Mutex<Vec<Event>>>);

    impl Plugin for Shows {
        fn name(&self) -> &str {
            "shows"
        }

        fn save(&self) -> Option<String> {
            None
        }

        fn handle(&mut self, event: Event, _: u64) -> Vec<Effect> {
            self.0.lock().unwrap().push(event.clone());
            if !matches!(event, Event::Opened { .. }) {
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
            let framed = Node::Frame(Frame {
                children: vec![all.clone(), Node::Typst("*a*".into()), Node::Diff { text: "+a".into(), lang: None }],
                press: Some("open".into()),
                ..Default::default()
            });
            let layout = Node::Column(vec![
                Node::Blocks { empty: Some(Box::new(text("τ"))) },
                Node::Frame(Frame {
                    children: vec![all.clone(), Node::Field { id: "say".into(), placeholder: "Say…".into() }],
                    rule: Some(Tone::Border),
                    ..Default::default()
                }),
                Node::Row { children: vec![Node::Beside, all], gap: 8, center: true },
            ]);
            vec![
                Effect::Show { block: 7, node: framed, growing: true },
                Effect::Show { block: 8, node: Node::Typst("b".into()), growing: true },
                Effect::Append { block: 8, text: "c".into() },
                Effect::Layout(layout),
            ]
        }
    }

    #[gpui::test]
    fn what_a_plugin_lays_out_is_drawn_and_what_happens_in_it_is_told(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
        let told = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let plugin = Box::new(Shows(told.clone()));
        let (surface, cx) = cx.add_window_view(|window, cx| Surface::new(plugin, None, vec![], None, None, window, cx));
        cx.run_until_parked();
        surface.update_in(cx, |surface, window, cx| {
            assert!(matches!(&surface.blocks[1].node, Node::Typst(source) if source == "bc"));
            assert!(surface.blank(cx), "nothing to save");
            Host::press(surface, "open".into(), false, window, cx);
            let View::Line(say) = &surface.fields["say"].view else { panic!() };
            say.update(cx, |field, cx| field.insert("hi", cx));
        });
        cx.run_until_parked();
        let told = told.lock().unwrap();
        assert!(told.contains(&Event::Pressed("open".into())));
        assert!(told.contains(&Event::Typed { field: "say".into(), text: "hi".into() }));
    }

    #[gpui::test]
    fn a_plugin_not_yet_allowed_is_told_nothing(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
        let told = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let plugin = Box::new(Shows(told.clone()));
        let ask = Some(Available { name: "shows".into(), file: "/nowhere/shows.wasm".into(), fingerprint: "x".into() });
        let (surface, cx) = cx.add_window_view(|window, cx| Surface::new(plugin, ask, vec![], None, None, window, cx));
        cx.run_until_parked();
        surface.update_in(cx, |surface, window, cx| {
            surface.say("hello".into(), window, cx);
            Host::press(surface, "open".into(), false, window, cx);
            surface.close(window, cx);
            assert!(surface.blank(cx) && surface.blocks.is_empty());
        });
        assert!(told.lock().unwrap().is_empty());
    }

    #[test]
    fn only_files_given_can_be_used() {
        let dir = std::env::temp_dir().join(format!("tau-granted-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("in/deeper")).unwrap();
        std::fs::write(dir.join("in/a.typ"), "a").unwrap();
        std::fs::write(dir.join("out.typ"), "b").unwrap();
        let picked = [real(Grant::Files(dir.join("in").display().to_string())).unwrap(), Grant::Models];
        let path = |rest: &str| dir.join(rest).display().to_string();
        assert!(usable(&picked, &path("in/a.typ")).is_ok());
        assert!(usable(&picked, &path("in/new.typ")).is_ok(), "a new file in a given folder");
        assert!(usable(&picked, &path("in/deeper/../a.typ")).is_ok());
        assert!(usable(&picked, &path("out.typ")).is_err());
        assert!(usable(&picked, &path("in/../out.typ")).is_err(), "out by going up");
        assert!(usable(&picked, &path("in/..")).is_err());
        assert!(usable(&picked, "in/a.typ").is_err(), "not a full path");
        assert!(usable(&Grant::all(), &path("out.typ")).is_ok(), "the manager's has all");
        write(&dir.join("in/a.typ"), "new").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("in/a.typ")).unwrap(), "new");
        assert_eq!(files(&dir.join("in")).unwrap(), ["a.typ", "deeper/"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    type Told = std::sync::Arc<std::sync::Mutex<Vec<Event>>>;
    type Asks = std::sync::Arc<std::sync::Mutex<Vec<Effect>>>;

    /// Tells what it's told; pressed "go", asks for what's been put in `asks`.
    struct Scripted(Told, Asks);

    impl Plugin for Scripted {
        fn name(&self) -> &str {
            "scripted"
        }

        fn save(&self) -> Option<String> {
            None
        }

        fn handle(&mut self, event: Event, _: u64) -> Vec<Effect> {
            let go = event == Event::Pressed("go".into());
            self.0.lock().unwrap().push(event);
            if go { std::mem::take(&mut *self.1.lock().unwrap()) } else { vec![] }
        }
    }

    fn scripted(grants: Vec<Grant>, window: &mut Window, cx: &mut Context<Surface>) -> (Entity<Surface>, Told, Asks) {
        let (told, asks) = (Told::default(), Asks::default());
        let plugin = Box::new(Scripted(told.clone(), asks.clone()));
        (cx.new(|cx| Surface::new(plugin, None, grants, None, None, window, cx)), told, asks)
    }

    fn ask(surface: &Entity<Surface>, asks: &Asks, effects: Vec<Effect>, cx: &mut gpui::VisualTestContext) {
        asks.lock().unwrap().extend(effects);
        surface.update_in(cx, |surface, window, cx| Host::press(surface, "go".into(), false, window, cx));
        cx.run_until_parked();
    }

    #[gpui::test]
    fn messages_and_grants_go_only_along_the_tree(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
        let (owner_told, owner_asks) = (Told::default(), Asks::default());
        let plugin = Box::new(Scripted(owner_told.clone(), owner_asks.clone()));
        let (owner, cx) = cx.add_window_view(|window, cx| Surface::new(plugin, None, vec![Grant::Models, Grant::Files("/tmp".into())], None, None, window, cx));
        let ((child, child_told, child_asks), (grandchild, grandchild_told, _)) = owner.update_in(cx, |owner, window, cx| {
            let child = scripted(vec![], window, cx);
            let grandchild = scripted(vec![], window, cx);
            owner.adopt(child.0.clone(), Some(4), None, window, cx);
            child.0.update(cx, |child, cx| child.adopt(grandchild.0.clone(), Some(0), None, window, cx));
            (child, grandchild)
        });
        ask(&owner, &owner_asks, vec![Effect::Send { to: Peer::Child(4), body: "hi".into() }], cx);
        assert!(child_told.lock().unwrap().contains(&Event::Message { from: Peer::Owner, body: "hi".into() }));
        ask(&child, &child_asks, vec![Effect::Send { to: Peer::Owner, body: "back".into() }], cx);
        assert!(owner_told.lock().unwrap().contains(&Event::Message { from: Peer::Child(4), body: "back".into() }));
        assert!(!grandchild_told.lock().unwrap().iter().any(|e| matches!(e, Event::Message { .. })), "not past its owner");

        ask(&owner, &owner_asks, vec![Effect::Grant { to: 4, grant: Grant::Models }, Effect::Grant { to: 4, grant: Grant::Tools }], cx);
        assert!(child_told.lock().unwrap().contains(&Event::Granted(Grant::Models)));
        assert!(!child_told.lock().unwrap().contains(&Event::Granted(Grant::Tools)), "what the owner hasn't, it can't give");
        assert!(owner_told.lock().unwrap().iter().any(|e| matches!(e, Event::Failed(_))));
        ask(&child, &child_asks, vec![Effect::Grant { to: 0, grant: Grant::Models }, Effect::Copy("x".into())], cx);
        assert!(grandchild_told.lock().unwrap().contains(&Event::Granted(Grant::Models)));
        assert!(child_told.lock().unwrap().iter().any(|e| matches!(e, Event::Failed(_))), "no clipboard");

        ask(&owner, &owner_asks, vec![Effect::Revoke { to: 4, grant: Grant::Models }], cx);
        assert!(grandchild.read_with(cx, |grandchild, _| !grandchild.has(&Grant::Models)), "taken from all it owns");
        assert!(grandchild_told.lock().unwrap().contains(&Event::Revoked(Grant::Models)));

        ask(&owner, &owner_asks, vec![Effect::CloseSession(4)], cx);
        assert!(child_told.lock().unwrap().contains(&Event::Closing));
        assert!(grandchild_told.lock().unwrap().contains(&Event::Closing), "closed with its owner");
        assert!(owner_told.lock().unwrap().contains(&Event::Ended(4)));
    }

    #[gpui::test]
    fn one_presented_is_shown_in_the_window_and_closed_by_its_owner(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
        let (window, cx) = cx.add_window_view(Surface::window);
        cx.run_until_parked();
        let ((owner, owner_told, owner_asks), (editor, editor_told, _)) = window.update_in(cx, |root, window, cx| {
            let owner = scripted(Grant::all(), window, cx);
            let editor = scripted(vec![], window, cx);
            root.adopt(owner.0.clone(), None, None, window, cx);
            owner.0.update(cx, |owner, cx| owner.adopt(editor.0.clone(), Some(0), None, window, cx));
            (owner, editor)
        });
        ask(&owner, &owner_asks, vec![Effect::Present(0)], cx);
        let shown_as =
            window.read_with(cx, |root, _| root.children.iter().find(|(_, child)| child.view == editor).map(|(&key, child)| (key, child.presented.is_some())));
        let Some((key, true)) = shown_as else { panic!("not presented: {shown_as:?}") };
        window.update_in(cx, |root, window, cx| root.close_child(key, window, cx));
        cx.run_until_parked();
        assert!(editor_told.lock().unwrap().contains(&Event::Closing), "closed by its owner");
        assert!(owner_told.lock().unwrap().contains(&Event::Ended(0)));
        assert!(window.read_with(cx, |root, _| !root.children.values().any(|child| child.view == editor)));
    }

    #[gpui::test]
    fn a_field_floating_over_a_session_has_its_own_enter_and_escape(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            crate::theme::install(gpui::WindowAppearance::Dark, cx);
            crate::ui::text_field::bind_keys(cx);
            bind_keys(cx);
        });
        let told = Told::default();
        let plugin = Box::new(Scripted(told.clone(), Asks::default()));
        let (surface, cx) = cx.add_window_view(|window, cx| Surface::new(plugin, None, vec![], None, None, window, cx));
        surface.update_in(cx, |surface, window, cx| {
            let field = Node::Field { id: "ask".into(), placeholder: String::new() };
            surface.lay_out(Node::Over { under: Box::new(Node::Blocks { empty: None }), over: Box::new(field) }, window, cx);
            surface.fields["ask"].view.focus(window, cx);
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("x enter escape");
        let told = told.lock().unwrap();
        assert!(told.iter().any(|e| matches!(e, Event::Entered { field, .. } if field == "ask")), "{told:?}");
        assert!(told.contains(&Event::Key { field: Some("ask".into()), key: Key::Escape }), "{told:?}");
    }

    #[gpui::test]
    fn a_line_set_by_a_plugin_behind_what_was_typed_keeps_what_was_typed(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
        let (told, asks) = (Told::default(), Asks::default());
        let plugin = Box::new(Scripted(told.clone(), asks.clone()));
        let (surface, cx) = cx.add_window_view(|window, cx| Surface::new(plugin, None, vec![], None, None, window, cx));
        surface.update_in(cx, |surface, window, cx| {
            surface.lay_out(Node::Field { id: "say".into(), placeholder: String::new() }, window, cx);
            surface.tell(Event::Pressed("ignored".into()), window, cx);
            surface.unanswered.push((surface.plugin.tell(Event::Pressed("later".into())).0 + 5, "say".into(), None));
            let answer = Answer { effects: vec![Effect::SetField { id: "say".into(), text: "stale".into() }], saved: None, told: 0, swaps: 0 };
            surface.answered(answer, window, cx);
            assert_eq!(surface.fields["say"].view.text(cx), "", "typed since: not set");
            surface.unanswered.clear();
            let answer = Answer { effects: vec![Effect::SetField { id: "say".into(), text: "now".into() }], saved: None, told: 9, swaps: 0 };
            surface.answered(answer, window, cx);
            assert_eq!(surface.fields["say"].view.text(cx), "now");
        });
    }

    #[gpui::test]
    fn the_window_is_the_managers(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
        let (window, cx) = cx.add_window_view(Surface::window);
        cx.run_until_parked();
        window.update_in(cx, |this, window, cx| {
            assert!(matches!(this.layout, Some(Node::Session { key: 0, .. })), "{:?}", this.layout);
            this.key(Key::Find, window, cx);
            assert!(this.overlaid() && this.fields.contains_key("find"));
            this.key(Key::Escape, window, cx);
            assert!(!this.overlaid());
            this.key(Key::Close, window, cx);
        });
        cx.run_until_parked();
        window.update(cx, |this, _| {
            assert_eq!(this.children.keys().copied().collect::<Vec<_>>(), [1], "the last closed, a new one's started");
            assert!(matches!(this.layout, Some(Node::Session { key: 1, .. })));
            assert_eq!(this.focused, Some(1));
        });
    }
}

/// `from..to` of an editor's text became `len` long.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Changed {
    from: usize,
    to: usize,
    len: usize,
}

impl Changed {
    /// Where `at` is after it: in what was replaced, at its end.
    fn moved(&self, at: usize) -> usize {
        if at <= self.from {
            at
        } else if at >= self.to {
            at + self.len - (self.to - self.from)
        } else {
            self.from + self.len
        }
    }
}
