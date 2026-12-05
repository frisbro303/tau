//! A surface: a plugin, on screen. What's on it, and how it's put together, is its plugin's
//! to say ([`Effect::Layout`]): tau draws that, and hosts what it places: the blocks it
//! shows (scrolled, typeset, selectable), the fields it's typed in, and other surfaces.
//! It runs the plugin's agents, saves what it gives, and tells it what happens.
//!
//! The window is a surface, of the `sessions` plugin: the surfaces it places are the
//! sessions, chat's and others'. It has the window's keys (⌘T, ⌘W, ⌘P, ⌃Tab).
//!
//! Files dropped on a surface go into its first field, as paths. Shift held, what's selected
//! goes there too.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use futures::StreamExt as _;
use gpui::{AnyElement, App, Context, Entity, EventEmitter, KeyBinding, ModifiersChangedEvent, ScrollHandle, Subscription, Window, actions, div, prelude::*};
use serde_json::Value;
use tau_agent::host::{Host as Agents, Incoming};
use tau_agent::jobs;
use tau_agent::sandboxed::{Available, available};
use tau_agent::session::Store;
use tau_protocol::{Bytes, Effect, Event, Fill, Frame, Key, Listed, Mark, Node, Open, Pick, Plugin, Pointer, Request, Round, Scroll, Target, Text, Tone, When};

use crate::nodes::{Host, Place, draw};
use crate::running::{Answer, Runner};
use crate::theme::theme;
use crate::ui::editor::{Editor, EditorEvent};
use crate::ui::text_field::{Cancel, Down, FastDown, FastUp, Submit, TextField, TextFieldEvent, Up};
use crate::zoom::px;

/// The plugin the window is.
const WINDOW: &str = "sessions";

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

/// What a surface asks of the one it's in.
pub enum SurfaceEvent {
    /// It's the user's move.
    Idle,
    Ask(Request),
    /// What the surface it's in put beside it was pressed.
    Pressed(String),
    /// Closed, its plugin's done what it asked for as it was.
    Closed,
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
    _subscriptions: [Subscription; 2],
}

pub struct Surface {
    plugin: Runner,
    /// What its plugin last saved.
    saved: Option<String>,
    /// What its plugin's canvases are to show, come with its answer.
    pixels: BTreeMap<String, Vec<u8>>,
    /// The window's, opened: it starts a chat if its plugin doesn't start a session.
    starting: bool,
    /// Changes typed in its editors that its plugin hasn't answered yet: what it asks for in
    /// them is moved past these. The event that told it, the editor, and what changed.
    unanswered: Vec<(u64, String, Changed)>,
    /// It's been closed: the event that told its plugin so.
    closed: Option<u64>,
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
    /// Going to the end this frame: where the view was isn't held.
    ending: bool,
    fields: BTreeMap<String, Field>,
    /// What the user's picked for its plugin: it can read and write these, and what's in them.
    granted: Vec<PathBuf>,
    /// What its plugin's canvases were last painted with, and how they were last seen.
    painted: BTreeMap<String, std::sync::Arc<gpui::RenderImage>>,
    canvases: BTreeMap<String, Seen>,
    /// It's on screen: the window's, or in one that is (a session not shown isn't).
    on_screen: bool,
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
    slot: u64,
    drawn_blocks: RefCell<Option<AnyElement>>,
}

impl Surface {
    /// A surface of `plugin`, on `model` if one's given; or `saved`, gone on with.
    pub fn new(
        plugin: Box<dyn Plugin + Send>,
        from: Option<Available>,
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
        let plugin = if cfg!(test) {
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
            pixels: BTreeMap::new(),
            starting: false,
            unanswered: vec![],
            closed: None,
            loaded: from.as_ref().and_then(changed),
            from: from.clone(),
            asking: None,
            agents: Agents::new(wanted, restoring, move |incoming| drop(tx.unbounded_send(incoming))),
            layout: None,
            blocks: vec![],
            scroll: ScrollHandle::new(),
            transcript: Default::default(),
            pinned: false,
            ending: false,
            fields: BTreeMap::new(),
            granted: vec![],
            painted: BTreeMap::new(),
            canvases: BTreeMap::new(),
            on_screen: false,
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
            slot: crate::nodes::next_slot(),
            drawn_blocks: RefCell::default(),
        };
        let saved = saved.map(|(id, mut saved)| {
            surface.session = Some(id);
            surface.description = saved["description"].as_str().map(str::to_string);
            surface.pinned = true;
            surface.granted = saved["granted"].as_array().into_iter().flatten().filter_map(|path| path.as_str().map(PathBuf::from)).collect();
            if let Some(fields) = saved.as_object_mut() {
                for ours in ["plugin", "description", "agent", "granted"] {
                    fields.remove(ours);
                }
            }
            saved.to_string()
        });
        match from.filter(|plugin| !plugin.allowed()) {
            Some(plugin) => surface.asking = Some((plugin, saved)),
            None => surface.tell(Event::Opened { saved }, window, cx),
        }
        surface
    }

    /// The window: a surface of the `sessions` plugin, with the window's keys.
    pub fn window(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let from = tau_agent::sandboxed::ours(WINDOW);
        let mut this = Self::new(Box::new(from.open()), Some(from), None, None, window, cx);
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

    fn tell(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking.is_some() {
            return;
        }
        let edited = match &event {
            Event::Edited { field, from, to, text } => Some((field.clone(), Changed { from: *from, to: *to, len: text.len() })),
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
        self.unanswered.iter().filter(|(_, id, _)| id == field).fold(at, |at, (.., changed)| changed.moved(at))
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
        if let Some(saved) = answer.saved {
            self.saved = saved;
        }
        self.pixels.extend(answer.pixels);
        self.unanswered.retain(|(sent, ..)| *sent > answer.told);
        let mut events = vec![];
        let mut crossed = vec![];
        for effect in answer.effects {
            if let Effect::Edit { id, .. } = &effect
                && self.unanswered.iter().any(|(_, field, _)| field == id)
                && !crossed.contains(id)
            {
                crossed.push(id.clone());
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
            self.closed = None;
            cx.emit(SurfaceEvent::Closed);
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
            Effect::Give { to, path } => match (self.may_use(&path), self.children.get(&to)) {
                (Ok(real), Some(child)) => {
                    child.view.update(cx, |child, cx| child.given(real, window, cx));
                    None
                }
                (Err(why), _) => Some(Event::Failed(format!("Couldn't give it {path}: {why}"))),
                (_, None) => None,
            },
            Effect::Hand { plugin, path } => match self.may_use(&path) {
                Ok(real) => {
                    cx.emit(SurfaceEvent::Ask(Request::Hand { plugin, path: real.display().to_string() }));
                    None
                }
                Err(why) => Some(Event::Failed(format!("Couldn't open {path}: {why}"))),
            },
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
            Effect::Load(path) => {
                let bytes = self.may_use(&path).and_then(|file| std::fs::read(file).map(Bytes).map_err(|e| e.to_string()));
                Some(Event::Loaded { path, bytes })
            }
            Effect::Paint { canvas, width, height } => {
                let mut pixels = self.pixels.remove(&canvas).unwrap_or_default();
                if pixels.len() == width as usize * height as usize * 4 {
                    for pixel in pixels.chunks_exact_mut(4) {
                        pixel.swap(0, 2);
                    }
                    if let Some(frame) = image::RgbaImage::from_raw(width, height, pixels) {
                        let image = std::sync::Arc::new(gpui::RenderImage::new(vec![image::Frame::new(frame)]));
                        if let Some(old) = self.painted.insert(canvas, image) {
                            cx.drop_image(old, Some(window));
                        }
                    }
                }
                None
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
            Effect::Describe(description) => {
                self.description = Some(description);
                None
            }
            Effect::Save => self.save_session().err().map(|why| Event::Failed(format!("Couldn't save the conversation: {why}"))),
            Effect::Agent(id, command) => {
                let ticking = self.working();
                let heard = self.agents.command(id, command);
                if !ticking && self.working() {
                    self.tick(cx);
                }
                heard.map(|heard| Event::Agent(id, heard))
            }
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
            Effect::FindSession => {
                cx.emit(SurfaceEvent::Ask(Request::Find));
                None
            }
            Effect::Go(target) => {
                cx.emit(SurfaceEvent::Ask(Request::Go(target)));
                None
            }
            Effect::Close => {
                cx.emit(SurfaceEvent::Ask(Request::Close));
                None
            }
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
            Effect::Say { to, text } => {
                if let Some(child) = self.children.get(&to) {
                    child.view.update(cx, |surface, cx| surface.say(text, window, cx));
                }
                None
            }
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

    /// `path`, if its plugin may hand it on: it's been picked for it or given it, or it's one of
    /// tau's own (chat's agent can read and write anything anyway).
    /// `path`, if its plugin may read and write it: tau's own may use any file, as chat's agent
    /// can; others what's been picked for them, or given them.
    fn may_use(&self, path: &str) -> Result<PathBuf, String> {
        let ours = self.from.as_ref().is_some_and(|plugin| tau_agent::sandboxed::SHIPPED.contains(&plugin.name.as_str()));
        if ours { resolved(Path::new(path)) } else { granted(&self.granted, path) }
    }

    /// A file or folder the surface it's in gave it: its plugin may use it.
    fn given(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if !self.granted.contains(&path) {
            self.granted.push(path.clone());
        }
        self.tell(Event::Given(path.display().to_string()), window, cx);
    }

    fn picked(&mut self, picked: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let picked = picked.and_then(|path| resolved(&path).ok());
        if let Some(path) = &picked
            && !self.granted.contains(path)
        {
            self.granted.push(path.clone());
        }
        self.tell(Event::Picked(picked.map(|path| path.display().to_string())), window, cx);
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
        self.set_on_screen(true, window, cx);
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

    pub fn hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shown = false;
        self.set_on_screen(false, window, cx);
    }

    /// On screen or not, and the surfaces in it (but the window's, whose sessions are shown one
    /// at a time).
    fn set_on_screen(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.on_screen = on;
        self.tell_shown(window, cx);
        if !self.root {
            let children: Vec<Entity<Surface>> = self.children.values().map(|child| child.view.clone()).collect();
            for child in children {
                child.update(cx, |child, cx| child.set_on_screen(on, window, cx));
            }
        }
    }

    /// Its plugin's told which of its canvases can be seen, when that changes.
    fn tell_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on_screen = self.on_screen;
        let changed: Vec<(String, bool)> = self
            .canvases
            .iter_mut()
            .filter_map(|(canvas, seen)| {
                let shown = seen.visible && on_screen;
                (seen.told != Some(shown)).then(|| {
                    seen.told = Some(shown);
                    (canvas.clone(), shown)
                })
            })
            .collect();
        for (canvas, shown) in changed {
            self.tell(Event::Shown { canvas, shown }, window, cx);
        }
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

    /// It's being closed.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tell(Event::Closing, window, cx);
    }

    /// A note from the surface it's in.
    pub fn say(&mut self, note: String, window: &mut Window, cx: &mut Context<Self>) {
        self.tell(Event::Notice(note), window, cx);
    }

    fn save_session(&mut self) -> Result<(), String> {
        let (Some(state), Some(store)) = (self.saved.clone(), &self.store) else { return Ok(()) };
        let mut session: serde_json::Map<String, Value> = serde_json::from_str(&state).map_err(|e| e.to_string())?;
        session.insert("plugin".into(), self.plugin.name().into());
        session.insert("description".into(), self.description().into());
        session.insert("agent".into(), self.agents.save());
        if !self.granted.is_empty() {
            session.insert("granted".into(), self.granted.iter().map(|path| path.display().to_string()).collect());
        }
        let id = match self.session {
            Some(id) => id,
            None => store.create().map_err(|e| e.to_string())?,
        };
        store.save(id, &Value::Object(session)).map_err(|e| e.to_string())?;
        self.session = Some(id);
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
        let before = self.plugin.swap(Box::new(plugin.open()));
        let saved = match self.asking.take() {
            Some((_, saved)) => saved,
            None => before,
        };
        (self.loaded, self.from) = (changed(&plugin), Some(plugin.clone()));
        (self.layout, self.pinned) = (None, true);
        self.blocks.clear();
        self.told.clear();
        self.transcript.reset();
        crate::pick::forget();
        if plugin.allowed() {
            self.tell(Event::Opened { saved }, window, cx);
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
        self.tell(Event::Opened { saved }, window, cx);
        self.show(window, cx);
    }
}

/// The surfaces in one.
impl Surface {
    fn create(&mut self, plugin: Available, model: Option<String>, saved: Option<(u64, Value)>, window: &mut Window, cx: &mut Context<Self>) -> u64 {
        let view = cx.new(|cx| Surface::new(Box::new(plugin.open()), Some(plugin), model, saved, window, cx));
        let on_screen = self.on_screen && !self.root;
        view.update(cx, |child, cx| child.set_on_screen(on_screen, window, cx));
        self.adopt(view, window, cx)
    }

    fn adopt(&mut self, view: Entity<Surface>, window: &mut Window, cx: &mut Context<Self>) -> u64 {
        let key = self.next;
        self.next += 1;
        let events = cx.subscribe_in(&view, window, move |this, child, event, window, cx| match event {
            SurfaceEvent::Idle => {
                this.closing.retain(|closing| closing.view != *child);
                this.sync(window, cx);
            }
            SurfaceEvent::Ask(request) => {
                if this.children.contains_key(&key) {
                    this.tell(Event::Request { from: key, request: request.clone() }, window, cx);
                }
            }
            SurfaceEvent::Pressed(what) => this.tell(Event::Pressed(what.clone()), window, cx),
            SurfaceEvent::Closed => {
                if !child.read(cx).working() {
                    this.closing.retain(|closing| closing.view != *child);
                }
            }
        });
        let changes = cx.observe_in(&view, window, |this, _, window, cx| this.sync(window, cx));
        self.children.insert(key, Child { view, _subscriptions: [events, changes] });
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
                    return Ok(self.adopt(child.view, window, cx));
                }
                let saved = Store::new().ok_or("there's nowhere it's saved".to_string())?.load(id).map_err(|e| format!("Couldn't resume: {e}."))?;
                let name = saved["plugin"].as_str().unwrap_or("chat").to_string();
                let plugin =
                    tau_agent::sandboxed::named(&name).ok_or(format!("Couldn't resume: it's a session of “{name}”, which isn't in ~/.tau/plugins/."))?;
                Ok(self.create(plugin, None, Some((id, saved)), window, cx))
            }
            Target::New(name) => {
                let plugin = tau_agent::sandboxed::named(&name).filter(|_| name != WINDOW).ok_or(format!("There's no plugin “{name}”."))?;
                let model = self.focused.and_then(|key| self.children.get(&key)).map(|child| child.view.read(cx).model().to_string());
                Ok(self.create(plugin, model.filter(|m| !m.is_empty()), None, window, cx))
            }
        }
    }

    fn focus(&mut self, key: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.children.contains_key(&key) {
            return;
        }
        for (&other, child) in &self.children {
            if other != key {
                child.view.update(cx, |surface, cx| surface.hide(window, cx));
            }
        }
        self.focused = Some(key);
        self.children[&key].view.update(cx, |surface, cx| surface.show(window, cx));
    }

    fn close_child(&mut self, key: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(child) = self.children.remove(&key) else { return };
        child.view.update(cx, |surface, cx| {
            surface.hide(window, cx);
            surface.close(window, cx);
        });
        self.closing.push(child);
        if self.focused == Some(key) {
            self.focused = None;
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
            all.extend(store.list().into_iter().filter(|s| !open.contains(&s.id)).map(|s| {
                let about = ago(now.duration_since(s.saved).unwrap_or_default());
                Listed { target: Target::Saved(s.id), description: s.description, about }
            }));
        }
        all.extend(available().into_iter().filter(|plugin| plugin.name != WINDOW && !tau_agent::sandboxed::GIVEN.contains(&plugin.name.as_str())).map(
            |plugin| {
                let about = if plugin.allowed() { "plugin" } else { "plugin, not run before" };
                Listed { description: format!("New {} session", plugin.name), about: about.into(), target: Target::New(plugin.name) }
            },
        ));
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
                _ => cx.emit(SurfaceEvent::Ask(Request::Close)),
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

    fn editor(&self, id: &str) -> Option<Entity<Editor>> {
        match self.fields.get(id).map(|field| &field.view) {
            Some(View::Text(editor)) => Some(editor.clone()),
            _ => None,
        }
    }

    fn beside(&self) -> &[Node] {
        &self.beside
    }

    fn blocks(&self) -> AnyElement {
        self.drawn_blocks.borrow_mut().take().unwrap_or_else(|| div().flex_1().into_any_element())
    }

    fn painted(&self, id: &str) -> Option<std::sync::Arc<gpui::RenderImage>> {
        self.painted.get(id).cloned()
    }

    fn seen(&mut self, canvas: String, size: (f32, f32, f32), visible: bool, window: &mut Window, cx: &mut Context<Self>) {
        let seen = self.canvases.entry(canvas.clone()).or_default();
        let resized = seen.size != Some(size);
        (seen.size, seen.visible) = (Some(size), visible);
        if resized {
            let (width, height, scale) = size;
            self.tell(Event::Sized { canvas, width, height, scale }, window, cx);
        }
        self.tell_shown(window, cx);
    }

    fn pointer(&mut self, canvas: String, pointer: Pointer, (x, y): (f32, f32), window: &mut Window, cx: &mut Context<Self>) {
        self.tell(Event::Pointer { canvas, pointer, x, y }, window, cx);
    }

    fn slid(&mut self, id: String, value: f64, window: &mut Window, cx: &mut Context<Self>) {
        self.tell(Event::Slid { id, value }, window, cx);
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

/// `path`, if it's one of `granted` or in one: as it really is.
fn granted(granted: &[PathBuf], path: &str) -> Result<PathBuf, String> {
    let path = resolved(Path::new(path))?;
    match granted.iter().any(|ok| path.starts_with(ok)) {
        true => Ok(path),
        false => Err(format!("{} hasn't been picked", path.display())),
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
        let width = f32::from(window.viewport_size().width) * share - 2. * 16. * crate::zoom::get();
        let items = (0..self.blocks.len())
            .map(|ix| {
                let busy = self.blocks[ix].growing;
                let skipped = (!busy && !self.pinned).then(|| self.transcript.skipped(ix, from, view)).flatten();
                let (content, settled) = match skipped {
                    Some(height) => (div().h(height).into_any_element(), true),
                    None => {
                        crate::typeset::take_pending();
                        let block = &self.blocks[ix];
                        let content = draw(self, &block.node, &mut Place::new(block.slot, busy), width, &theme, window, cx);
                        let waiting = crate::typeset::take_pending();
                        pending |= waiting;
                        (content, !waiting && !busy)
                    }
                };
                crate::transcript::Item { content, skipped: skipped.is_some(), settled, growing: busy }
            })
            .collect();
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
        let overlaid = self.overlaid();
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
            .into_any_element()
    }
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
        let (surface, cx) = cx.add_window_view(|window, cx| Surface::new(plugin, None, None, None, window, cx));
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
        let (surface, cx) = cx.add_window_view(|window, cx| Surface::new(plugin, ask, None, None, window, cx));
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
    fn only_what_was_picked_can_be_used() {
        let dir = std::env::temp_dir().join(format!("tau-granted-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("in/deeper")).unwrap();
        std::fs::write(dir.join("in/a.typ"), "a").unwrap();
        std::fs::write(dir.join("out.typ"), "b").unwrap();
        let picked = [resolved(&dir.join("in")).unwrap()];
        let path = |rest: &str| dir.join(rest).display().to_string();
        assert!(granted(&picked, &path("in/a.typ")).is_ok());
        assert!(granted(&picked, &path("in/new.typ")).is_ok(), "a new file in a picked folder");
        assert!(granted(&picked, &path("in/deeper/../a.typ")).is_ok());
        assert!(granted(&picked, &path("out.typ")).is_err());
        assert!(granted(&picked, &path("in/../out.typ")).is_err(), "out by going up");
        assert!(granted(&picked, &path("in/..")).is_err());
        assert!(granted(&picked, "in/a.typ").is_err(), "not a full path");
        write(&dir.join("in/a.typ"), "new").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("in/a.typ")).unwrap(), "new");
        assert_eq!(files(&dir.join("in")).unwrap(), ["a.typ", "deeper/"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[gpui::test]
    fn the_window_is_the_sessions_plugins(cx: &mut gpui::TestAppContext) {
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

/// How a canvas was last drawn: its size, whether it was in view, and whether its plugin was
/// last told it can be seen.
#[derive(Default)]
struct Seen {
    size: Option<(f32, f32, f32)>,
    visible: bool,
    told: Option<bool>,
}
