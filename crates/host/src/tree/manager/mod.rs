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
//!   is now, the sessions open reopened, once no model's working (asked again, at once; jobs
//!   running in the background are stopped); and have every instance take up its plugin's newest
//!   build.
//!
//! A session asked for of a plugin with one session, while it has it, is that one, given the
//! props asked with (told as `Props`), where it is.
//!
//! A plugin that works in the background has its one session from the start, unseen (not in
//! the order) till it's gone to; closed, it's only put out of sight again. A passing view with a
//! session saved is open from the start too, last among those ⌥Tab goes to.
//!
//! Its status bar, under the one shown, says how the others are getting on and what waits in them
//! (each one's `Presence`), and has the shown one's own status.

mod lists;
#[cfg(test)]
mod tests;
mod view;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use tau_protocol::{Child, Cmd, Key, Manifest, Message, Msg, Offered, Open, Presence, Request, Target, To, View};

use tau_sdk::{App, Started};

use lists::{List, ROWS};

/// What the manager's opened with: the sessions open when tau relaunched, the one shown first.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct Relaunched {
    pub reopen: Vec<u64>,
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
    type Saved = ();

    fn manifest() -> Manifest {
        tau_sdk::manifest("manager")
    }

    /// The sessions open when tau relaunched, reopened, the first shown; or a new chat.
    fn init(started: Started<()>) -> (Self, Vec<Cmd>) {
        let mut manager = Manager::default();
        let Relaunched { reopen } = serde_json::from_value(started.props).unwrap_or_default();
        for &session in reopen.iter().rev() {
            manager.declare("", Some(session), Value::Null);
        }
        if manager.sessions.is_empty() {
            manager.declare("chat", None, Value::Null);
        }
        (manager, vec![Cmd::Manage(Request::Entries)])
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
                if self.relaunching && self.holding().is_empty() {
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
            Msg::Entries(offered) => {
                self.offered = offered;
                self.start_background();
            }
            Msg::Start { plugin, props, show } => self.start(plugin, props, show),
            Msg::Pressed(what) => self.pressed(&what, out),
            Msg::Child { id, body: Message::Close } => self.close(&id),
            Msg::Child { body: Message::Do(what), .. } if what == "plugins" => out.push(Cmd::Manage(Request::Plugins)),
            Msg::Failed(said) | Msg::Plugins(said) => self.say(said, out),
            _ => {}
        }
    }

    fn start(&mut self, plugin: String, props: Value, show: bool) {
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
        let had = self.sessions.iter_mut().find(|session| session.plugin == plugin || self.open.iter().any(|o| o.id == session.id && o.plugin == plugin));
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

    fn pressed(&mut self, what: &str, out: &mut Vec<Cmd>) {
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
        } else if let Some(action) = what.strip_prefix("do:")
            && let Some(id) = self.order.first()
        {
            out.push(Cmd::Send { to: To::Child(id.clone()), body: Message::Do(action.into()) });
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

    /// The plugins that work in the background, each with its session, out of sight; and the
    /// passing views that have a session saved (Cards, once there's a deck), among those
    /// switched to, last.
    fn start_background(&mut self) {
        let kept = |offered: &Offered| offered.passing && offered.one && offered.saved.is_some();
        let wanted: Vec<Offered> = self.offered.iter().filter(|offered| offered.background || kept(offered)).cloned().collect();
        for offered in wanted {
            if self.sessions.iter().any(|session| session.plugin == offered.plugin || self.get(&session.id).is_some_and(|o| o.plugin == offered.plugin)) {
                continue;
            }
            self.made += 1;
            let id = format!("s{}", self.made);
            self.sessions.push(Session { id: id.clone(), plugin: offered.plugin.clone(), session: offered.saved, props: Value::Null });
            if !offered.background && !self.order.is_empty() {
                self.order.push(id);
            }
        }
    }

    fn plugin_of(&self, id: &str) -> Option<String> {
        let plugin = self.sessions.iter().find(|session| session.id == id).map(|session| session.plugin.clone()).filter(|plugin| !plugin.is_empty());
        plugin.or_else(|| self.get(id).map(|o| o.plugin.clone()))
    }

    fn background(&self, id: &str) -> bool {
        self.plugin_of(id).is_some_and(|plugin| self.offered.iter().any(|offered| offered.background && offered.plugin == plugin))
    }

    pub(super) fn passing(&self, id: &str) -> bool {
        self.plugin_of(id).is_some_and(|plugin| self.offered.iter().any(|offered| offered.passing && offered.plugin == plugin))
    }

    /// The order, without the passing views: what's reopened after a relaunch.
    pub(super) fn kept(&self) -> Vec<String> {
        self.order.iter().filter(|id| !self.passing(id)).cloned().collect()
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
                out.push(Cmd::Manage(Request::Entries));
            }
            Own::Earlier | Own::Later => {
                let count = self.order.len() as isize;
                if count < 2 {
                    return;
                }
                let by = if own == Own::Earlier { 1 } else { -1 };
                let fresh = self.list.as_ref().is_none_or(|list| list.finding || list.commands);
                let list = self.list.get_or_insert_with(List::default);
                if fresh {
                    *list = List::default();
                }
                let from = list.picked as isize;
                list.picked = (from + by).rem_euclid(count) as usize;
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

    /// What a relaunch waits for: each session working, or with something written in it not sent.
    fn holding(&self) -> Vec<String> {
        let unsent = |o: &Open| o.presence.as_ref().is_some_and(|presence| presence.unsent);
        self.open
            .iter()
            .filter_map(|o| match (o.working, unsent(o)) {
                (true, _) => Some(o.description.clone()),
                (false, true) => Some(format!("{}: not sent", o.description)),
                _ => None,
            })
            .collect()
    }

    /// Relaunched: now, if nothing's working or it's been asked for again; else once nothing is.
    fn relaunch(&mut self, out: &mut Vec<Cmd>) {
        let working = self.holding();
        if working.is_empty() || self.relaunching {
            self.relaunching = false;
            out.push(Cmd::Manage(Request::Restart(self.kept())));
            return;
        }
        self.relaunching = true;
        let said = format!("Relaunching once nothing's working and nothing written is left unsent ({}): ask again to relaunch now.", working.join(", "));
        self.say(said, out);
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
}

/// Every instance takes up its plugin's newest build; the commands, read again.
fn reload_plugins(out: &mut Vec<Cmd>) {
    out.push(Cmd::Manage(Request::ReloadPlugins));
    out.push(Cmd::Manage(Request::Entries));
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
