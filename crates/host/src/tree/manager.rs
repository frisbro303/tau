//! The manager: tau's own, the root of the tree of instances. The sessions in the window are
//! those it declares; it keeps them in the order they were last used (the first shown), and has
//! what the keys do:
//!
//! - ⌘T: a new chat session; ⌘W: close the one shown (busy, it asks for ⌘W again).
//! - ⌃Tab or ⌥Tab: the open sessions, the one before first, while the key's held; let go to
//!   take the one picked.
//! - ⌘P: the sessions, open or saved, the last used first: the ten closest to what's typed.
//!   Only sessions; never a command.
//! - ⌘⇧P: the commands: the shown session's actions, then the plugins' (a new chat, say; each
//!   on its keys, if its plugin gives it some), then tau's own: relaunch tau from its app as it
//!   is now, the sessions open reopened, once nothing's working (asked again, at once); and have
//!   every instance take up its plugin's newest build.
//!
//! A session asked for of a plugin with one session, while it has it, is that one, given the
//! props asked with (told as `Props`), where it is.
//!
//! A plugin that works in the background has its one session from the start, unseen (not in
//! the order) till it's gone to; closed, it's only put out of sight again.
//!
//! Its status bar, under the one shown, says how the others are getting on and what waits in them
//! (each one's `Presence`), and has the shown one's own status.

use serde_json::{Value, json};
use tau_protocol::{Child, Cmd, Color, Flags, Grant, Key, Listed, Manifest, Message, Msg, Node, Offered, Open, Presence, Request, Target, To, View, div, text};
use tau_sdk::App;

/// How many rows a list shows at once; ⌃U and ⌃D move half as many.
const ROWS: usize = 12;

/// How many sessions the finder lists.
const FOUND: usize = 10;

/// What a row of a list is for: a session to go to or start, or one of tau's own commands.
#[derive(Clone, Debug, PartialEq)]
enum Pick {
    Go(Target),
    Relaunch,
    ReloadPlugins,
    Do(String, String),
    Run(Offered),
    ReloadShown,
    Own(Own),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Own {
    New,
    Close,
    Find,
    Commands,
    Earlier,
    Later,
}

const KEYS: [(&str, Own); 8] = [
    ("cmd-t", Own::New),
    ("cmd-w", Own::Close),
    ("cmd-p", Own::Find),
    ("cmd-shift-p", Own::Commands),
    ("ctrl-tab", Own::Earlier),
    ("alt-tab", Own::Earlier),
    ("ctrl-shift-tab", Own::Later),
    ("alt-shift-tab", Own::Later),
];

/// The window's keys that are the manager's own.
pub fn keys() -> impl Iterator<Item = &'static str> {
    KEYS.iter().map(|(keys, _)| *keys)
}

fn own_key(keys: &str) -> Option<Own> {
    KEYS.iter().find(|(had, _)| *had == keys).map(|(_, own)| *own)
}

fn keys_of(own: Own) -> String {
    KEYS.iter().find(|(_, had)| *had == own).map(|(keys, _)| pretty(keys)).unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq)]
struct Row {
    pick: Pick,
    description: String,
    about: String,
}

impl From<Listed> for Row {
    fn from(listed: Listed) -> Self {
        Row { pick: Pick::Go(listed.target), description: listed.description, about: listed.about }
    }
}

fn own_commands() -> Vec<Row> {
    let row = |pick, description: &str, about: &str| Row { pick, description: description.into(), about: about.into() };
    vec![
        row(Pick::Own(Own::Find), "Find a session", &keys_of(Own::Find)),
        row(Pick::Own(Own::Close), "Close this session", &keys_of(Own::Close)),
        row(Pick::Relaunch, "Relaunch Tau", "from its app as it is now, the sessions open reopened"),
        row(Pick::ReloadPlugins, "Reload plugins", "from their builds, each instance once it's idle"),
        row(Pick::ReloadShown, "Reload this session's plugin", "at once, from its file as it is now"),
    ]
}

#[derive(Default)]
struct List {
    finding: bool,
    commands: bool,
    picked: usize,
    typed: String,
    /// What's saved and not open: told by tau.
    more: Vec<Listed>,
}

/// A session it declares: of a plugin, or saved; given props (a command's, say).
#[derive(Clone, Debug, PartialEq)]
struct Session {
    id: String,
    plugin: String,
    session: Option<u64>,
    props: Value,
}

#[derive(Default)]
pub struct Manager {
    sessions: Vec<Session>,
    /// How many it's declared, for their names.
    made: u64,
    /// The sessions in the window, as tau tells them.
    open: Vec<Open>,
    /// The last used first.
    order: Vec<String>,
    list: Option<List>,
    /// ⌘W was pressed on a busy session: pressed again, it closes.
    confirming: bool,
    /// It's to relaunch once nothing's working.
    relaunching: bool,
    offered: Vec<Offered>,
}

impl App for Manager {
    fn manifest() -> Manifest {
        tau_sdk::manifest("manager")
    }

    /// The sessions open when tau relaunched, reopened, the first shown; or a new chat.
    fn init(flags: Flags) -> (Self, Vec<Cmd>) {
        let mut manager = Manager::default();
        let reopen: Vec<u64> = flags.props["reopen"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
        for &session in reopen.iter().rev() {
            manager.declare("", Some(session), Value::Null);
        }
        if manager.sessions.is_empty() {
            manager.declare("chat", None, Value::Null);
        }
        (manager, vec![Cmd::Ask(Request::Commands)])
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        let mut out = vec![];
        self.handle(msg, &mut out);
        out
    }

    fn view(&self) -> View {
        let child = |session: &Session| Child {
            id: session.id.clone(),
            plugin: session.plugin.clone(),
            session: session.session,
            props: session.props.clone(),
            grants: Grant::all(),
            optional: false,
        };
        View { title: "Tau".into(), ui: Some(self.layout()), children: self.sessions.iter().map(child).collect(), ..View::default() }
    }
}

impl Manager {
    fn get(&self, id: &str) -> Option<&Open> {
        self.open.iter().find(|open| open.id == id)
    }

    fn current(&self) -> Option<&Open> {
        self.order.first().and_then(|id| self.get(id))
    }

    fn handle(&mut self, msg: Msg, out: &mut Vec<Cmd>) {
        match msg {
            Msg::Open(open) => {
                let ours = |id: &String| self.sessions.iter().any(|session| session.id == *id);
                self.order.retain(ours);
                self.open = open;
                if self.relaunching && !self.open.iter().any(|o| o.busy) {
                    self.relaunch(out);
                }
            }
            Msg::Ended(id) => self.forget(&id),
            Msg::Key { key, .. } => self.key(key, out),
            Msg::Typed { text: typed, .. } => {
                if let Some(list) = &mut self.list {
                    (list.typed, list.picked) = (typed, 0);
                }
            }
            Msg::Sessions(more) => {
                if let Some(list) = &mut self.list {
                    list.more = more;
                }
            }
            Msg::Commands(offered) => {
                self.offered = offered;
                self.start_background();
            }
            Msg::Start { plugin, mut props } => {
                let show = props.as_object_mut().and_then(|props| props.remove("show")) == Some(Value::Bool(true));
                let without_at = |props: &Value| {
                    let mut props = props.clone();
                    props.as_object_mut().map(|props| props.remove("at"));
                    props
                };
                let wanted = without_at(&props);
                let same = self
                    .sessions
                    .iter_mut()
                    .find(|session| show && session.plugin == plugin && without_at(&session.props) == wanted && self.order.contains(&session.id));
                if let Some(session) = same {
                    if props.get("at").is_some() {
                        session.props = props;
                    }
                    let id = session.id.clone();
                    return self.show(&id);
                }
                let one = self.offered.iter().any(|offered| offered.one && offered.plugin == plugin);
                let had =
                    self.sessions.iter_mut().find(|session| session.plugin == plugin || self.open.iter().any(|o| o.id == session.id && o.plugin == plugin));
                if let Some(session) = had.filter(|_| one) {
                    session.props = props;
                    let id = session.id.clone();
                    if show {
                        self.show(&id);
                    }
                    return;
                }
                self.made += 1;
                let id = format!("s{}", self.made);
                self.sessions.push(Session { id: id.clone(), plugin, session: None, props });
                self.order.insert(self.order.len().min(1), id.clone());
                if show {
                    self.show(&id);
                }
            }
            Msg::Pressed(what) => {
                if what == "relaunch" {
                    if !self.relaunching {
                        self.relaunch(out);
                    }
                } else if what == "waiting"
                    && let Some(id) = self.others().into_iter().find(|id| self.waits(id))
                {
                    self.show(&id);
                } else if let Some(ix) = what.strip_prefix("pick:").and_then(|ix| ix.parse().ok()) {
                    self.take(ix, out);
                }
            }
            Msg::Child { id, body: Message::Close } => self.close(&id),
            Msg::Failed(said) | Msg::Plugins(said) => self.say(said, out),
            _ => {}
        }
    }

    /// A session of `plugin`, or the one saved as `session`, shown.
    fn declare(&mut self, plugin: &str, session: Option<u64>, props: Value) {
        self.made += 1;
        let id = format!("s{}", self.made);
        self.sessions.push(Session { id: id.clone(), plugin: plugin.into(), session, props });
        self.show(&id);
    }

    /// One that's gone: if it was the last shown, a new chat.
    fn forget(&mut self, id: &str) {
        self.sessions.retain(|session| session.id != id);
        self.order.retain(|had| had != id);
        self.open.retain(|o| o.id != id);
        if self.order.is_empty() {
            self.declare("chat", None, Value::Null);
        }
    }

    /// The plugins that work in the background, each with its session, out of sight.
    fn start_background(&mut self) {
        let wanted: Vec<Offered> = self.offered.iter().filter(|offered| offered.background).cloned().collect();
        for offered in wanted {
            if self.sessions.iter().any(|session| session.plugin == offered.plugin || self.get(&session.id).is_some_and(|o| o.plugin == offered.plugin)) {
                continue;
            }
            self.made += 1;
            let id = format!("s{}", self.made);
            self.sessions.push(Session { id, plugin: offered.plugin.clone(), session: offered.saved, props: Value::Null });
        }
    }

    fn background(&self, id: &str) -> bool {
        let plugin = self.sessions.iter().find(|session| session.id == id).map(|session| session.plugin.clone()).filter(|plugin| !plugin.is_empty());
        let plugin = plugin.or_else(|| self.get(id).map(|o| o.plugin.clone()));
        plugin.is_some_and(|plugin| self.offered.iter().any(|offered| offered.background && offered.plugin == plugin))
    }

    fn offered_keys(&self) -> Vec<(&str, &Offered)> {
        let mut all: Vec<(&str, &Offered)> = vec![];
        for offered in &self.offered {
            if let Some(keys) = offered.keys.as_deref()
                && own_key(keys).is_none()
                && !all.iter().any(|(had, _)| *had == keys)
            {
                all.push((keys, offered));
            }
        }
        all
    }

    /// A plugin's command: a new session of it, given the command; or, of a plugin with one
    /// session, the one open, or saved last.
    fn run(&mut self, offered: Offered) {
        self.list = None;
        if offered.one {
            let ours = |session: &&Session| session.plugin == offered.plugin || self.get(&session.id).is_some_and(|o| o.plugin == offered.plugin);
            let open = self.order.iter().find(|id| self.get(id).is_some_and(|o| o.plugin == offered.plugin)).cloned();
            let open = open.or_else(|| self.sessions.iter().find(ours).map(|session| session.id.clone()));
            if let Some(id) = open {
                return self.show(&id);
            }
            if let Some(saved) = offered.saved {
                return self.go(Target::Saved(saved));
            }
        }
        self.replace_blank();
        self.declare(&offered.plugin, None, json!({ "command": offered.id }));
    }

    fn presence(&self, id: &str) -> Option<&Presence> {
        self.get(id)?.presence.as_ref()
    }

    fn own(&mut self, own: Own, out: &mut Vec<Cmd>) {
        match own {
            Own::New => {
                self.list = None;
                if !self.current().is_some_and(|current| current.blank) {
                    self.declare("chat", None, Value::Null);
                }
            }
            Own::Close if self.list.is_some() => self.list = None,
            Own::Close => {
                let Some(current) = self.current().cloned() else { return };
                if current.busy && !self.confirming {
                    self.confirming = true;
                    let said = format!("Still working: {} again to stop it and close.", keys_of(Own::Close));
                    out.push(Cmd::Send { to: To::Child(current.id), body: Message::Text(said) });
                } else {
                    self.close(&current.id);
                }
            }
            Own::Find if self.list.as_ref().is_some_and(|list| list.finding) => self.list = None,
            Own::Find => self.find(out),
            Own::Commands if self.list.as_ref().is_some_and(|list| list.commands) => self.list = None,
            Own::Commands => {
                self.list = Some(List { commands: true, ..List::default() });
                out.push(Cmd::Ask(Request::Commands));
            }
            Own::Earlier | Own::Later if self.order.len() < 2 => {}
            Own::Earlier | Own::Later => {
                let by = if own == Own::Earlier { 1 } else { -1 };
                let list = self.list.get_or_insert_with(List::default);
                if list.finding || list.commands {
                    *list = List::default();
                }
                list.picked = (list.picked as isize + by).rem_euclid(self.order.len() as isize) as usize;
            }
        }
    }

    fn key(&mut self, key: Key, out: &mut Vec<Cmd>) {
        let own = match &key {
            Key::Shortcut(keys) => own_key(keys),
            _ => None,
        };
        if own != Some(Own::Close) {
            self.confirming = false;
        }
        if let Some(own) = own {
            return self.own(own, out);
        }
        let count = self.rows().len();
        let step = |by: isize, list: &mut Option<List>| {
            if let Some(list) = list {
                list.picked = (list.picked as isize + by).rem_euclid(count as isize) as usize;
            }
        };
        match key {
            Key::Tab | Key::BackTab if count > 0 => step(if key == Key::Tab { 1 } else { -1 }, &mut self.list),
            Key::Up | Key::Down if count > 0 => step(if key == Key::Down { 1 } else { -1 }, &mut self.list),
            Key::FastUp | Key::FastDown if count > 0 => {
                let by = if key == Key::FastDown { ROWS as isize / 2 } else { -(ROWS as isize) / 2 };
                if let Some(list) = &mut self.list {
                    list.picked = list.picked.saturating_add_signed(by).min(count - 1);
                }
            }
            Key::Enter => {
                if let Some(picked) = self.list.as_ref().map(|list| list.picked) {
                    self.take(picked, out);
                }
            }
            Key::LetGo if self.list.as_ref().is_some_and(|list| !list.finding && !list.commands) => {
                let picked = self.list.as_ref().map_or(0, |list| list.picked);
                self.take(picked, out);
            }
            Key::Escape => self.list = None,
            Key::Shortcut(keys) => {
                if let Some((_, offered)) = self.offered_keys().into_iter().find(|(had, _)| *had == keys) {
                    let offered = offered.clone();
                    self.run(offered);
                }
            }
            _ => {}
        }
    }

    /// Something for the user, in the session shown.
    fn say(&self, said: String, out: &mut Vec<Cmd>) {
        if let Some(id) = self.order.first() {
            out.push(Cmd::Send { to: To::Child(id.clone()), body: Message::Text(said) });
        }
    }

    /// Relaunched: now, if nothing's working or it's been asked for again; else once nothing is.
    fn relaunch(&mut self, out: &mut Vec<Cmd>) {
        let working: Vec<&str> = self.open.iter().filter(|o| o.busy).map(|o| o.description.as_str()).collect();
        if working.is_empty() || self.relaunching {
            self.relaunching = false;
            out.push(Cmd::Ask(Request::Restart(self.order.clone())));
            return;
        }
        self.relaunching = true;
        let said = format!("Relaunching once nothing's working ({}): ask again to relaunch now.", working.join(", "));
        self.say(said, out);
    }

    fn find(&mut self, out: &mut Vec<Cmd>) {
        self.list = Some(List { finding: true, ..List::default() });
        out.push(Cmd::Ask(Request::Sessions));
    }

    /// The rows of the list that's open: the open sessions while switching; while finding, the
    /// others open, then the one shown, then what tau listed, the ten matching what's typed best.
    fn rows(&self) -> Vec<Row> {
        let Some(list) = &self.list else { return vec![] };
        if list.commands {
            let shown = self.order.first().cloned();
            let theirs = shown.and_then(|id| Some((id.clone(), self.presence(&id)?))).into_iter().flat_map(|(id, presence)| {
                presence.actions.iter().map(move |action| Row {
                    pick: Pick::Do(id.clone(), action.id.clone()),
                    description: action.name.clone(),
                    about: action.about.clone(),
                })
            });
            let offered = self.offered.iter().map(|offered| Row {
                pick: Pick::Run(offered.clone()),
                description: offered.name.clone(),
                about: offered.keys.as_deref().map(pretty).unwrap_or_else(|| offered.about.clone()),
            });
            let all: Vec<Row> = theirs.chain(offered).chain(own_commands()).collect();
            let descriptions: Vec<&str> = all.iter().map(|row| row.description.as_str()).collect();
            return matching(&descriptions, &list.typed).into_iter().map(|ix| all[ix].clone()).collect();
        }
        let state = |o: &Open| {
            if o.working {
                "working…"
            } else if o.waiting {
                "waiting for you"
            } else {
                "open"
            }
        };
        let row = |id: &str, about: &str| {
            let o = self.get(id)?;
            Some(Row { pick: Pick::Go(Target::Open(id.into())), description: o.description.clone(), about: about.into() })
        };
        if !list.finding {
            let loading = |id: &String| {
                let plugin = self.sessions.iter().find(|session| session.id == *id).map(|session| session.plugin.as_str()).filter(|plugin| !plugin.is_empty());
                let description = plugin.map_or("A session".to_string(), |plugin| plugin[..1].to_uppercase() + &plugin[1..]);
                Row { pick: Pick::Go(Target::Open(id.clone())), description, about: "loading…".into() }
            };
            return self
                .order
                .iter()
                .enumerate()
                .map(|(ix, id)| match self.get(id) {
                    Some(o) => row(id, if ix == 0 { "this one" } else { state(o) }).unwrap_or_else(|| loading(id)),
                    None => loading(id),
                })
                .collect();
        }
        let others = self.order.iter().skip(1).filter_map(|id| row(id, state(self.get(id)?)));
        let this = self.order.first().and_then(|id| row(id, "this one"));
        let saved = list.more.iter().filter(|listed| !matches!(listed.target, Target::New(_))).cloned().map(Row::from);
        let all: Vec<Row> = others.chain(this).chain(saved).collect();
        let descriptions: Vec<&str> = all.iter().map(|l| l.description.as_str()).collect();
        matching(&descriptions, &list.typed).into_iter().take(FOUND).map(|ix| all[ix].clone()).collect()
    }

    fn take(&mut self, picked: usize, out: &mut Vec<Cmd>) {
        let Some(row) = self.rows().into_iter().nth(picked) else { return };
        self.list = None;
        match row.pick {
            Pick::Go(target) => self.go(target),
            Pick::Relaunch => self.relaunch(out),
            Pick::ReloadPlugins => reload_plugins(out),
            Pick::Do(id, action) => out.push(Cmd::Send { to: To::Child(id), body: Message::Do(action) }),
            Pick::Run(offered) => self.run(offered),
            Pick::ReloadShown => {
                if let Some(id) = self.order.first() {
                    out.push(Cmd::Ask(Request::Reload(id.clone())));
                }
            }
            Pick::Own(own) => self.own(own, out),
        }
    }

    /// What's started takes a blank one's place.
    fn go(&mut self, target: Target) {
        match target {
            Target::Open(id) => self.show(&id),
            Target::Saved(saved) => match self.open.iter().find(|o| o.session == Some(saved)) {
                Some(open) => {
                    let id = open.id.clone();
                    self.show(&id);
                }
                None => {
                    self.replace_blank();
                    self.declare("", Some(saved), Value::Null);
                }
            },
            Target::New(plugin) => {
                self.replace_blank();
                self.declare(&plugin, None, Value::Null);
            }
        }
    }

    /// The one shown, if it's blank, and its own: given way.
    fn replace_blank(&mut self) {
        if let Some(blank) = self.current().filter(|current| current.blank).map(|current| current.id.clone()) {
            self.sessions.retain(|session| session.id != blank);
            self.order.retain(|id| *id != blank);
        }
    }

    fn show(&mut self, id: &str) {
        self.order.retain(|had| had != id);
        self.order.insert(0, id.to_string());
        (self.list, self.confirming) = (None, false);
    }

    fn close(&mut self, id: &str) {
        (self.list, self.confirming) = (None, false);
        if !self.background(id) {
            return self.forget(id);
        }
        self.order.retain(|had| had != id);
        if self.order.is_empty() {
            self.declare("chat", None, Value::Null);
        }
    }

    /// The one shown, its bar under it; over them, a list, if one's open.
    fn layout(&self) -> Node {
        let Some(id) = self.order.first() else { return text("").into() };
        let session = div().grow().child(tau_sdk::child(id)).child(self.bar(id));
        let Some(list) = &self.list else { return session.into() };
        let rows = self.rows();
        let from = list.picked.saturating_sub(ROWS - 1);
        let mut over = div().pad(8, 8).gap(2).width(520).fill(Color::Surface).border(Color::Border).round(6).shadow().size(13).float(40);
        if list.finding {
            over = over.child(Node::Field { id: "find".into(), placeholder: "Find a session…".into() });
        }
        if list.commands {
            over = over.child(Node::Field { id: "command".into(), placeholder: "Do…".into() });
        }
        over = over.children(rows.iter().enumerate().skip(from).take(ROWS).map(|(ix, row)| {
            let line = div().row().gap(12).center().child(text(row.description.clone()).grow()).child(text(row.about.clone()).color(Color::Dim));
            div().child(line).fill((ix == list.picked).then_some(Color::User)).pad(8, 3).round(3).press(format!("pick:{ix}"))
        }));
        if rows.is_empty() {
            over = over.child(text(if list.commands { "No command matches." } else { "No session matches." }).color(Color::Dim));
        }
        session.child(over).into()
    }

    fn notice(&self, id: &str) -> Option<&str> {
        self.presence(id)?.notice.as_deref().filter(|notice| !notice.trim().is_empty())
    }

    /// The sessions not shown: those in sight, the last used first, then those out of it.
    fn others(&self) -> Vec<String> {
        let hidden = self.sessions.iter().map(|session| &session.id).filter(|id| !self.order.contains(id));
        self.order.iter().skip(1).chain(hidden).cloned().collect()
    }

    fn waits(&self, id: &str) -> bool {
        self.get(id).is_some_and(|o| o.waiting) || self.notice(id).is_some()
    }

    fn waiting_for(&self, id: &str) -> Option<String> {
        let o = self.get(id)?;
        Some(match self.notice(id) {
            Some(notice) => format!("{}: {}", shortened(&o.description, 24), shortened(notice, 48)),
            None => format!("{} waiting", shortened(&o.description, 24)),
        })
    }

    fn bar(&self, id: &str) -> Node {
        let row =
            div().row().gap(12).center().children(self.status()).child(div().grow()).children(self.presence(id).and_then(|presence| presence.status.clone()));
        div().child(row).fill(Color::Surface).pad(16, 4).into()
    }

    /// How the others are getting on: how many are open and working, and which are waiting.
    fn status(&self) -> Vec<Node> {
        let mut out = vec![];
        if self.order.len() > 1 {
            let working = self.open.iter().filter(|o| o.working && self.order.contains(&o.id)).count();
            let said = if working > 0 { format!("{} sessions · {working} working", self.order.len()) } else { format!("{} sessions", self.order.len()) };
            out.push(text(said).color(Color::Dim).into());
        }
        let waiting: Vec<String> = self.others().iter().filter(|id| self.waits(id)).filter_map(|id| self.waiting_for(id)).collect();
        if let Some(said) = waiting_said(&waiting) {
            let line = div().row().gap(5).center().child(text("●").color(Color::Accent)).child(text(said).color(Color::Muted));
            out.push(div().child(line).press("waiting").into());
        }
        out
    }
}

/// Every instance takes up its plugin's newest build; the commands, read again.
fn reload_plugins(out: &mut Vec<Cmd>) {
    out.push(Cmd::Ask(Request::ReloadPlugins));
    out.push(Cmd::Ask(Request::Commands));
}

fn pretty(keys: &str) -> String {
    keys.split('-')
        .map(|part| match part {
            "cmd" => "⌘".to_string(),
            "shift" => "⇧".to_string(),
            "alt" => "⌥".to_string(),
            "ctrl" => "⌃".to_string(),
            key => key.to_uppercase(),
        })
        .collect()
}

fn waiting_said(waiting: &[String]) -> Option<String> {
    match waiting {
        [] => None,
        [one] => Some(one.clone()),
        many => Some(format!("{} waiting", many.len())),
    }
}

/// `said` in at most `most` letters, cut at a word where it can be.
fn shortened(said: &str, most: usize) -> String {
    let said = said.trim();
    if said.chars().count() <= most {
        return said.to_string();
    }
    let head: String = said.chars().take(most).collect();
    let head = match head.rfind(' ') {
        Some(at) if at > 0 => &head[..at],
        _ => &head,
    };
    format!("{}…", head.trim_end_matches(|c: char| c.is_whitespace() || c.is_ascii_punctuation()))
}

/// Which of `all` have what's `typed` in them: as it is first, then its letters in order;
/// each group in the order given.
fn matching(all: &[&str], typed: &str) -> Vec<usize> {
    let typed = typed.to_lowercase();
    let mut found: Vec<(u8, usize)> = all.iter().enumerate().filter_map(|(ix, d)| Some((rank(&d.to_lowercase(), &typed)?, ix))).collect();
    found.sort();
    found.into_iter().map(|(_, ix)| ix).collect()
}

fn rank(description: &str, typed: &str) -> Option<u8> {
    if description.contains(typed) {
        return Some(0);
    }
    let mut letters = description.chars();
    typed.chars().filter(|c| !c.is_whitespace()).all(|c| letters.any(|l| l == c)).then_some(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tau_protocol::Action;

    fn open(id: &str, description: &str) -> Open {
        Open { id: id.into(), description: description.into(), plugin: "chat".into(), ..Open::default() }
    }

    /// A manager with sessions `a`, `b`, …: its own, as tau has them, the last shown.
    fn with(descriptions: &[&str]) -> Manager {
        let mut m = Manager::default();
        for _ in descriptions {
            m.declare("chat", None, Value::Null);
        }
        let open = descriptions.iter().enumerate().map(|(ix, d)| open(&format!("s{}", ix + 1), d)).collect();
        m.update(Msg::Open(open), 0);
        m
    }

    fn shown(m: &Manager) -> Option<String> {
        crate::tree::view::shown_child(&m.view().ui?)
    }

    fn listing(m: &Manager) -> bool {
        fn floats(node: &Node) -> bool {
            matches!(node, Node::Div(div) if div.style.floats() || div.children.iter().any(floats))
        }
        m.view().ui.as_ref().is_some_and(floats)
    }

    fn declared(m: &Manager) -> Vec<String> {
        m.view().children.into_iter().map(|child| child.id).collect()
    }

    fn key(m: &mut Manager, keys: &str) -> Vec<Cmd> {
        m.update(Msg::Key { field: None, key: Key::Shortcut(keys.into()) }, 0)
    }

    fn press(m: &mut Manager, key: Key) -> Vec<Cmd> {
        m.update(Msg::Key { field: None, key }, 0)
    }

    #[test]
    fn a_session_asked_for_opens_beside_the_one_shown() {
        let mut m = with(&["a"]);
        m.update(Msg::Start { plugin: "editor".into(), props: json!({ "path": "/a.typ" }) }, 0);
        let started = m.view().children.into_iter().find(|child| child.plugin == "editor").unwrap();
        assert_eq!(started.props, json!({ "path": "/a.typ" }));
        assert_eq!((shown(&m), m.order.clone()), (Some("s1".into()), vec!["s1".to_string(), started.id]));
    }

    #[test]
    fn a_session_asked_to_be_shown_is_gone_to_and_one_open_on_the_same_is_not_made_again() {
        let mut m = with(&["a"]);
        m.update(Msg::Start { plugin: "editor".into(), props: json!({ "path": "/a.rs", "show": true }) }, 0);
        let editor = shown(&m).unwrap();
        assert_ne!(editor, "s1");
        assert_eq!(m.view().children.iter().find(|child| child.id == editor).unwrap().props, json!({ "path": "/a.rs" }));
        m.update(Msg::Child { id: editor.clone(), body: Message::Close }, 0);
        m.update(Msg::Start { plugin: "editor".into(), props: json!({ "path": "/b.rs" }) }, 0);
        m.update(Msg::Start { plugin: "editor".into(), props: json!({ "path": "/b.rs", "show": true }) }, 0);
        let editors = m.view().children.iter().filter(|child| child.plugin == "editor").count();
        assert_eq!(editors, 1, "the closed one is gone, and /b.rs is opened once");
    }

    #[test]
    fn going_to_a_place_in_a_file_already_open_tells_its_session_where() {
        let mut m = with(&["a"]);
        m.update(Msg::Start { plugin: "editor".into(), props: json!({ "path": "/a.rs", "show": true }) }, 0);
        let editor = shown(&m).unwrap();
        let at = json!({ "path": "/a.rs", "at": { "line": 3, "character": 4, "n": 1 }, "show": true });
        m.update(Msg::Start { plugin: "editor".into(), props: at }, 0);
        let editors: Vec<_> = m.view().children.into_iter().filter(|child| child.plugin == "editor").collect();
        assert_eq!(editors.len(), 1);
        assert_eq!((editors[0].id.clone(), editors[0].props["at"]["line"].clone()), (editor, json!(3)));
    }

    #[test]
    fn it_starts_with_what_was_open_when_tau_relaunched_or_a_chat() {
        let (m, cmds) = Manager::init(Flags::default());
        assert_eq!(m.view().children[0].plugin, "chat");
        assert_eq!(cmds, [Cmd::Ask(Request::Commands)]);
        let (m, _) = Manager::init(Flags { props: json!({ "reopen": [7, 3] }), ..Flags::default() });
        let saved: Vec<Option<u64>> = m.view().children.iter().map(|child| child.session).collect();
        assert_eq!(saved, [Some(3), Some(7)]);
        let first = m.view().children.into_iter().find(|child| child.session == Some(7)).unwrap();
        assert_eq!(shown(&m), Some(first.id), "the first shown");
    }

    #[test]
    fn a_session_closes_by_message() {
        let mut m = with(&["a", "b"]);
        m.update(Msg::Child { id: "s2".into(), body: Message::Close }, 0);
        assert_eq!(declared(&m), ["s1"]);
        assert_eq!(shown(&m).as_deref(), Some("s1"));
        m.update(Msg::Child { id: "s1".into(), body: Message::Close }, 0);
        assert_eq!(m.view().children.len(), 1, "the last closed, a new chat");
        assert_eq!(m.view().children[0].plugin, "chat");
    }

    #[test]
    fn sessions_are_found_by_their_descriptions_the_closest_first() {
        let all = ["Fix the build", "Buffers in tau", "bundle the app"];
        assert_eq!(matching(&all, ""), [0, 1, 2]);
        assert_eq!(matching(&all, "BU"), [0, 1, 2]);
        assert_eq!(matching(&all, "buf"), [1], "Buffers");
        assert_eq!(matching(&all, "bde"), [2], "letters in order");
        assert_eq!(matching(&all, "tau"), [1]);
        assert!(matching(&all, "zzz").is_empty());
    }

    #[test]
    fn the_commands_are_the_shown_sessions_then_the_plugins_then_taus_own() {
        let mut m = with(&["a", "b"]);
        let action = |id: &str, name: &str| Action { id: id.into(), name: name.into(), about: String::new() };
        let presence = |actions| Some(Presence { actions, ..Presence::default() });
        let a = Open { presence: presence(vec![action("x", "Not this one's")]), ..open("s1", "a") };
        let b = Open { presence: presence(vec![action("new", "New course"), action("pick", "Change folder")]), ..open("s2", "b") };
        m.update(Msg::Open(vec![a, b]), 0);
        assert_eq!(key(&mut m, "cmd-shift-p"), [Cmd::Ask(Request::Commands)]);
        m.update(Msg::Commands(vec![offered("chat", "new", "New chat", None)]), 0);
        let names: Vec<String> = m.rows().into_iter().map(|row| row.description).collect();
        assert_eq!(names[..3], ["New course", "Change folder", "New chat"]);
        assert!(!names.contains(&"Not this one's".to_string()));
        let count = m.rows().len();
        press(&mut m, Key::Tab);
        assert_eq!(m.list.as_ref().unwrap().picked, 1);
        for _ in 1..count {
            press(&mut m, Key::Tab);
        }
        assert_eq!(m.list.as_ref().unwrap().picked, 0, "round again");
        press(&mut m, Key::BackTab);
        assert_eq!(m.list.as_ref().unwrap().picked, count - 1, "and back");
        m.update(Msg::Typed { field: "command".into(), text: "folder".into() }, 0);
        let cmds = press(&mut m, Key::Enter);
        assert_eq!(cmds, [Cmd::Send { to: To::Child("s2".into()), body: Message::Do("pick".into()) }]);
        assert!(m.list.is_none());
        key(&mut m, "cmd-shift-p");
        m.update(Msg::Typed { field: "command".into(), text: "relaunch".into() }, 0);
        assert!(press(&mut m, Key::Enter).iter().any(|cmd| matches!(cmd, Cmd::Ask(Request::Restart(_)))));
    }

    #[test]
    fn whats_waiting_is_named_or_counted() {
        let mut m = with(&["Fix the build", "Seminal diffusion model papers", "Tutor", &"é".repeat(41)]);
        m.open[0].waiting = true;
        assert_eq!(m.waiting_for("s1").as_deref(), Some("Fix the build waiting"));
        m.open[1].waiting = true;
        assert_eq!(m.waiting_for("s2").as_deref(), Some("Seminal diffusion model… waiting"));
        m.open[3].waiting = true;
        assert_eq!(m.waiting_for("s4"), Some(format!("{}… waiting", "é".repeat(24))));
        assert_eq!(waiting_said(&[]), None);
        assert_eq!(waiting_said(&["a".into(), "b".into()]).as_deref(), Some("2 waiting"));
    }

    #[test]
    fn a_session_says_what_waits_in_it_and_its_status_for_the_bar() {
        let mut m = with(&["Chat", "Tutor"]);
        m.show("s1");
        let status = text("opus").into();
        let chat = Open { presence: Some(Presence { status: Some(status), ..Presence::default() }), ..open("s1", "Chat") };
        let tutor = Open { presence: Some(Presence { notice: Some("The outline to accept".into()), ..Presence::default() }), ..open("s2", "Tutor") };
        m.update(Msg::Open(vec![chat.clone(), tutor]), 0);
        let said = format!("{:?}", m.view().ui);
        assert!(said.contains("opus") && said.contains("Tutor: The outline to accept"), "{said}");
        m.update(Msg::Pressed("waiting".into()), 0);
        assert_eq!(shown(&m).as_deref(), Some("s2"));
        let said = format!("{:?}", m.view().ui);
        assert!(!said.contains("opus") && !said.contains("outline"), "its own isn't told it, and the chat's status is the chat's: {said}");
        m.update(Msg::Open(vec![chat, open("s2", "Tutor")]), 0);
        assert!(!m.waits("s2"));
    }

    #[test]
    fn switching_goes_back_to_the_one_before_and_the_order_follows() {
        let mut m = with(&["a", "b", "c"]);
        assert_eq!(m.order, ["s3", "s2", "s1"]);
        key(&mut m, "ctrl-tab");
        press(&mut m, Key::LetGo);
        assert_eq!(shown(&m).as_deref(), Some("s2"));
        assert_eq!(m.order, ["s2", "s3", "s1"]);
    }

    #[test]
    fn switching_can_go_to_a_session_still_loading() {
        let mut m = with(&["a", "b"]);
        m.update(Msg::Start { plugin: "tutor".into(), props: Value::Null }, 0);
        let loading = m.order[1].clone();
        assert_eq!(m.order.len(), 3);
        key(&mut m, "ctrl-tab");
        assert_eq!(m.rows().len(), 3, "the one loading is listed");
        assert_eq!(m.rows()[1].description, "Tutor");
        press(&mut m, Key::LetGo);
        assert_eq!(m.order[0], loading);
        key(&mut m, "ctrl-tab");
        key(&mut m, "ctrl-tab");
        press(&mut m, Key::LetGo);
        assert_eq!(m.order[0], "s1", "the last of three, picked");
    }

    #[test]
    fn found_and_taken_and_a_blank_one_gives_way() {
        let mut m = with(&["New session"]);
        m.open[0].blank = true;
        let cmds = key(&mut m, "cmd-p");
        assert_eq!(cmds, [Cmd::Ask(Request::Sessions)]);
        assert!(listing(&m));
        let saved = Listed { target: Target::Saved(7), plugin: "chat".into(), description: "Fix the build".into(), about: "1h ago".into() };
        m.update(Msg::Sessions(vec![saved]), 0);
        m.update(Msg::Typed { field: "find".into(), text: "fix".into() }, 0);
        press(&mut m, Key::Enter);
        let children = m.view().children;
        assert_eq!(children.len(), 1, "the blank one gave way");
        assert_eq!((children[0].session, shown(&m)), (Some(7), Some(children[0].id.clone())));
        m.update(Msg::Open(vec![Open { session: Some(7), ..open(&children[0].id, "Fix the build") }]), 0);
        m.go(Target::Saved(7));
        assert_eq!(m.view().children.len(), 1, "open already: gone to");
    }

    #[test]
    fn the_finder_lists_only_sessions_the_last_ten_used() {
        let mut m = with(&["a", "b"]);
        key(&mut m, "cmd-p");
        let saved = (1..=20).map(|n| Listed { target: Target::Saved(n), plugin: "chat".into(), description: format!("saved {n}"), about: String::new() });
        m.update(Msg::Sessions(saved.collect()), 0);
        let names: Vec<String> = m.rows().into_iter().map(|row| row.description).collect();
        assert_eq!(names, ["a", "b", "saved 1", "saved 2", "saved 3", "saved 4", "saved 5", "saved 6", "saved 7", "saved 8"]);
        m.update(Msg::Typed { field: "find".into(), text: "relaunch".into() }, 0);
        assert!(m.rows().is_empty(), "no commands among the sessions");
        m.update(Msg::Typed { field: "find".into(), text: "saved 19".into() }, 0);
        assert_eq!(m.rows().len(), 1, "an older one, found by name");
    }

    #[test]
    fn it_relaunches_once_nothing_is_working_or_when_asked_again() {
        let mut m = with(&["a", "b"]);
        m.update(Msg::Open(vec![open("s1", "a"), Open { busy: true, ..open("s2", "b") }]), 0);
        let relaunch = |m: &mut Manager| {
            let mut out = vec![];
            m.relaunch(&mut out);
            out
        };
        let relaunched = |cmds: &[Cmd]| cmds.iter().find_map(|cmd| if let Cmd::Ask(Request::Restart(open)) = cmd { Some(open.clone()) } else { None });
        let cmds = relaunch(&mut m);
        assert_eq!(relaunched(&cmds), None);
        assert!(matches!(&cmds[0], Cmd::Send { to: To::Child(to), body: Message::Text(said) } if to == "s2" && said.contains("(b)")));
        let cmds = m.update(Msg::Open(vec![open("s1", "a"), open("s2", "b")]), 0);
        assert_eq!(relaunched(&cmds), Some(vec!["s2".into(), "s1".into()]), "the one shown first");
        m.update(Msg::Open(vec![open("s1", "a"), Open { busy: true, ..open("s2", "b") }]), 0);
        relaunch(&mut m);
        assert!(relaunched(&relaunch(&mut m)).is_some(), "asked again: now");
    }

    #[test]
    fn a_relaunch_asked_from_outside_always_waits_for_the_work() {
        let mut m = with(&["a", "b"]);
        m.update(Msg::Open(vec![open("s1", "a"), Open { busy: true, ..open("s2", "b") }]), 0);
        let restarts = |cmds: &[Cmd]| cmds.iter().any(|cmd| matches!(cmd, Cmd::Ask(Request::Restart(_))));
        assert!(!restarts(&m.update(Msg::Pressed("relaunch".into()), 0)));
        assert!(!restarts(&m.update(Msg::Pressed("relaunch".into()), 0)), "asked again from outside, it still waits");
        assert!(restarts(&m.update(Msg::Open(vec![open("s1", "a"), open("s2", "b")]), 0)));
    }

    fn offered(plugin: &str, id: &str, name: &str, keys: Option<&str>) -> Offered {
        Offered {
            plugin: plugin.into(),
            id: id.into(),
            name: name.into(),
            about: String::new(),
            keys: keys.map(Into::into),
            one: false,
            saved: None,
            background: false,
        }
    }

    #[test]
    fn a_plugins_command_starts_it_or_goes_to_its_one_session() {
        let mut m = with(&["a"]);
        let tutor = Offered { one: true, saved: Some(9), ..offered("tutor", "tutor", "Tutor", Some("cmd-l")) };
        m.update(Msg::Commands(vec![offered("chat", "new", "New chat", None), tutor]), 0);
        key(&mut m, "cmd-p");
        let names: Vec<String> = m.rows().into_iter().map(|row| row.description).collect();
        assert!(!names.contains(&"Tutor".to_string()) && !names.contains(&"New chat".to_string()), "not found: {names:?}");
        key(&mut m, "cmd-l");
        let started = m.view().children.into_iter().last().unwrap();
        assert_eq!((started.session, shown(&m)), (Some(9), Some(started.id.clone())), "its one session, saved");
        m.update(Msg::Open(vec![open("s1", "a"), Open { plugin: "tutor".into(), ..open(&started.id, "Courses") }]), 0);
        m.show("s1");
        key(&mut m, "cmd-l");
        assert_eq!(shown(&m), Some(started.id), "open: gone to");
        key(&mut m, "cmd-shift-p");
        m.update(Msg::Typed { field: "command".into(), text: "new chat".into() }, 0);
        press(&mut m, Key::Enter);
        let new = m.view().children.into_iter().last().unwrap();
        assert_eq!((new.plugin.as_str(), new.props), ("chat", json!({ "command": "new" })));
    }

    #[test]
    fn a_background_plugin_runs_unseen_till_gone_to_and_closing_hides_it() {
        let mut m = with(&["a"]);
        let notes = Offered { one: true, background: true, saved: Some(4), ..offered("notes", "notes", "Notes", None) };
        m.update(Msg::Commands(vec![notes.clone()]), 0);
        let hidden = m.sessions.iter().find(|session| session.plugin == "notes").map(|session| session.id.clone()).unwrap();
        assert_eq!(m.view().children.iter().find(|child| child.id == hidden).unwrap().session, Some(4), "its saved session");
        assert_eq!(m.order, ["s1"], "out of sight");
        m.update(Msg::Commands(vec![notes.clone()]), 0);
        assert_eq!(m.sessions.len(), 2, "started once");
        m.update(Msg::Open(vec![open("s1", "a"), Open { plugin: "notes".into(), ..open(&hidden, "Notes") }]), 0);
        m.run(notes);
        assert_eq!(shown(&m), Some(hidden.clone()), "gone to, not started again");
        m.update(Msg::Child { id: hidden.clone(), body: Message::Close }, 0);
        assert_eq!((m.order.clone(), m.sessions.len()), (vec!["s1".to_string()], 2), "closed, it's only hidden");
    }

    #[test]
    fn a_session_asked_for_of_a_plugin_with_one_is_given_the_props_where_it_is() {
        let mut m = with(&["a"]);
        m.update(Msg::Commands(vec![Offered { one: true, background: true, ..offered("notes", "notes", "Notes", None) }]), 0);
        let props = json!({ "add": { "title": "Buy milk" } });
        m.update(Msg::Start { plugin: "notes".into(), props: props.clone() }, 0);
        let notes = m.view().children.into_iter().find(|child| child.plugin == "notes").unwrap();
        assert_eq!((notes.props, m.order.clone(), m.sessions.len()), (props, vec!["s1".to_string()], 2), "not another, and not shown");
    }

    #[test]
    fn taus_commands_are_among_the_commands() {
        let mut m = with(&["a"]);
        key(&mut m, "cmd-shift-p");
        m.update(Msg::Typed { field: "command".into(), text: "reload plugins".into() }, 0);
        assert_eq!(press(&mut m, Key::Enter), [Cmd::Ask(Request::ReloadPlugins), Cmd::Ask(Request::Commands)]);
    }

    #[test]
    fn a_busy_one_closes_on_the_second_ask() {
        let mut m = with(&["a", "b"]);
        m.update(Msg::Open(vec![open("s1", "a"), Open { busy: true, ..open("s2", "b") }]), 0);
        let cmds = key(&mut m, "cmd-w");
        assert!(matches!(&cmds[0], Cmd::Send { to: To::Child(to), .. } if to == "s2"));
        assert_eq!(declared(&m), ["s1", "s2"]);
        key(&mut m, "cmd-w");
        assert_eq!(declared(&m), ["s1"]);
        assert_eq!(shown(&m).as_deref(), Some("s1"));
    }

    #[test]
    fn a_new_chat_is_not_started_over_a_blank_one() {
        let mut m = with(&["a"]);
        key(&mut m, "cmd-t");
        assert_eq!(declared(&m), ["s1", "s2"]);
        m.update(Msg::Open(vec![open("s1", "a"), Open { blank: true, ..open("s2", "New session") }]), 0);
        key(&mut m, "cmd-t");
        assert_eq!(declared(&m), ["s1", "s2"]);
    }
}
