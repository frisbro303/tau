//! The manager: tau's own, the root of the tree of instances. The sessions in the window are
//! those it declares, and those their owners present; it keeps them in the order they were
//! last used (the first shown), and has what the keys do:
//!
//! - ⌘T: a new chat session; ⌘W: close the one shown (busy, it asks for ⌘W again).
//! - ⌃Tab or ⌥Tab: the open sessions, the one before first, while the key's held; let go to
//!   take the one picked.
//! - ⌘P, or a session asking: find one, open or saved, by its description.
//! - ⌘⇧P: the shown session's actions, then the plugins' commands (each on its keys, if its
//!   plugin gives it some), then tau's own.
//! - One presented by its owner (an editor chat's agent opened): next to the one shown, not
//!   shown itself, so ⌥Tab once goes to it.
//!
//! - Tau's own commands, in the finder and ⌘⇧P, or asked for by a session: relaunch tau from
//!   its app as it is now, the sessions open reopened, once nothing's working (asked again, at
//!   once); and have every instance take up its plugin's newest build.
//!
//! Its status bar, under the one shown, says how the others are getting on and what waits in them
//! (each one's `Presence`), and has the shown one's own status.

use serde_json::{Value, json};
use tau_protocol::{
    Child, Cmd, Fill, Flags, Frame, Grant, Key, Listed, Manifest, Message, Msg, Node, Offered, Open, Place, Presence, Request, Round, Target, Text, To, Tone,
    View,
};
use tau_sdk::App;

/// How many rows a list shows at once; ⌃U and ⌃D move half as many.
const ROWS: usize = 12;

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

/// Tau's own commands, as the finder lists them.
fn commands() -> [Row; 2] {
    let row = |pick, description: &str, about: &str| Row { pick, description: description.into(), about: about.into() };
    [
        row(Pick::Relaunch, "Relaunch Tau", "from its app as it is now, the sessions open reopened"),
        row(Pick::ReloadPlugins, "Reload plugins", "from their builds, each instance once it's idle"),
    ]
}

fn own_commands() -> Vec<Row> {
    let row = |pick, description: &str, about: &str| Row { pick, description: description.into(), about: about.into() };
    let mut all = vec![
        row(Pick::Own(Own::Find), "Find a session", &keys_of(Own::Find)),
        row(Pick::Own(Own::Close), "Close this session", &keys_of(Own::Close)),
    ];
    all.extend(commands());
    all.push(row(Pick::ReloadShown, "Reload this session's plugin", "at once, from its file as it is now"));
    all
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
    /// The sessions in the window, as tau tells them: its own, and those presented.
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
            place: Place::Inline,
            optional: false,
        };
        View { title: "Tau".into(), ui: Some(self.layout()), children: self.sessions.iter().map(child).collect(), ..View::default() }
    }
}

fn text(text: impl Into<String>) -> Text {
    Text { text: text.into(), ..Text::default() }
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
                self.order.retain(|id| ours(id) || open.iter().any(|o| o.id == *id));
                for o in &open {
                    // Presented by its owner: next to the one shown.
                    if !self.order.contains(&o.id) {
                        self.order.insert(1.min(self.order.len()), o.id.clone());
                    }
                }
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
            Msg::Commands(offered) => self.offered = offered,
            Msg::Pressed(what) => {
                if what == "waiting"
                    && let Some(id) = self.order.iter().skip(1).find(|id| self.waits(id)).cloned()
                {
                    self.show(&id);
                } else if let Some(ix) = what.strip_prefix("pick:").and_then(|ix| ix.parse().ok()) {
                    self.take(ix, out);
                }
            }
            Msg::Child { id, body: Message::Close } => self.close(&id, out),
            Msg::Asked { request, .. } => match request {
                Request::Find => self.find(out),
                Request::Go(target) => self.go(target),
                Request::Relaunch => self.relaunch(out),
                Request::ReloadPlugins => reload_plugins(out),
                _ => {}
            },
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

    /// One that's gone: if it was the last, a new chat.
    fn forget(&mut self, id: &str) {
        self.sessions.retain(|session| session.id != id);
        self.order.retain(|had| had != id);
        self.open.retain(|o| o.id != id);
        if self.sessions.is_empty() {
            self.declare("chat", None, Value::Null);
        }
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
            let open = self.order.iter().find(|id| self.get(id).is_some_and(|o| o.plugin == offered.plugin && !o.presented)).cloned();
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
                    self.close(&current.id, out);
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
    /// others open, then the one shown, then what tau listed, those matching what's typed.
    fn rows(&self) -> Vec<Row> {
        let Some(list) = &self.list else { return vec![] };
        if list.commands {
            let shown = self.order.first().cloned();
            let theirs = shown.and_then(|id| Some((id.clone(), self.presence(&id)?))).into_iter().flat_map(|(id, presence)| {
                presence.actions.iter().map(move |action| Row { pick: Pick::Do(id.clone(), action.id.clone()), description: action.name.clone(), about: action.about.clone() })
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
            return self.order.iter().enumerate().filter_map(|(ix, id)| row(id, if ix == 0 { "this one" } else { state(self.get(id)?) })).collect();
        }
        let others = self.order.iter().skip(1).filter_map(|id| row(id, state(self.get(id)?)));
        let this = self.order.first().and_then(|id| row(id, "this one"));
        let saved = list.more.iter().filter(|listed| !matches!(listed.target, Target::New(_))).cloned().map(Row::from);
        let all: Vec<Row> = others.chain(this).chain(saved).chain(commands()).collect();
        let descriptions: Vec<&str> = all.iter().map(|l| l.description.as_str()).collect();
        matching(&descriptions, &list.typed).into_iter().map(|ix| all[ix].clone()).collect()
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
        if let Some(blank) = self.current().filter(|current| current.blank && !current.presented).map(|current| current.id.clone()) {
            self.sessions.retain(|session| session.id != blank);
            self.order.retain(|id| *id != blank);
        }
    }

    fn show(&mut self, id: &str) {
        self.order.retain(|had| had != id);
        self.order.insert(0, id.to_string());
        (self.list, self.confirming) = (None, false);
    }

    /// One of its own, let go; one presented, closed by its owner.
    fn close(&mut self, id: &str, out: &mut Vec<Cmd>) {
        (self.list, self.confirming) = (None, false);
        if !self.sessions.iter().any(|session| session.id == id) {
            out.push(Cmd::Send { to: To::Child(id.into()), body: Message::Close });
        }
        self.forget(id);
    }

    fn layout(&self) -> Node {
        let Some(id) = self.order.first() else { return Node::Text(Text::default()) };
        let session = Node::Column(vec![tau_sdk::child(id), self.bar(id)]);
        let Some(list) = &self.list else { return session };
        let rows = self.rows();
        let from = list.picked.saturating_sub(ROWS - 1);
        let mut children = vec![];
        if list.finding {
            children.push(Node::Field { id: "find".into(), placeholder: "Find a session…".into() });
        }
        if list.commands {
            children.push(Node::Field { id: "command".into(), placeholder: "Do…".into() });
        }
        children.extend(rows.iter().enumerate().skip(from).take(ROWS).map(|(ix, row)| {
            let line = Node::Row {
                children: vec![
                    Node::Text(Text { grow: true, ..text(row.description.clone()) }),
                    Node::Text(Text { tone: Some(Tone::Dim), ..text(row.about.clone()) }),
                ],
                gap: 12,
                center: true,
            };
            let fill = (ix == list.picked).then_some(Fill::User);
            Node::Frame(Frame { children: vec![line], fill, pad: (8, 3), round: Round::Small, press: Some(format!("pick:{ix}")), ..Frame::default() })
        }));
        if rows.is_empty() {
            let none = if list.commands { "No command matches." } else { "No session matches." };
            children.push(Node::Text(Text { tone: Some(Tone::Dim), ..text(none) }));
        }
        let over = Node::Frame(Frame { children, pad: (8, 8), gap: 2, ..Frame::default() });
        Node::Over { under: Box::new(session), over: Box::new(over) }
    }

    fn notice(&self, id: &str) -> Option<&str> {
        self.presence(id)?.notice.as_deref().filter(|notice| !notice.trim().is_empty())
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
        let mut children = self.status();
        children.push(Node::Space);
        children.extend(self.presence(id).and_then(|presence| presence.status.clone()));
        let row = Node::Row { children, gap: 12, center: true };
        Node::Frame(Frame { children: vec![row], fill: Some(Fill::Surface), pad: (16, 4), ..Frame::default() })
    }

    /// How the others are getting on: how many are open and working, and which are waiting.
    fn status(&self) -> Vec<Node> {
        let mut out = vec![];
        if self.open.len() > 1 {
            let working = self.open.iter().filter(|o| o.working).count();
            let said = if working > 0 { format!("{} sessions · {working} working", self.open.len()) } else { format!("{} sessions", self.open.len()) };
            out.push(Node::Text(Text { tone: Some(Tone::Dim), small: true, ..text(said) }));
        }
        let waiting: Vec<String> = self.order.iter().skip(1).filter(|id| self.waits(id)).filter_map(|id| self.waiting_for(id)).collect();
        if let Some(said) = waiting_said(&waiting) {
            let dot = Node::Text(Text { tone: Some(Tone::Accent), small: true, ..text("●".to_string()) });
            let said = Node::Text(Text { tone: Some(Tone::Muted), small: true, ..text(said) });
            let line = Node::Row { children: vec![dot, said], gap: 5, center: true };
            out.push(Node::Frame(Frame { children: vec![line], press: Some("waiting".into()), ..Frame::default() }));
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
        match m.view().ui {
            Some(Node::Column(shown)) => match &shown[0] {
                Node::Child { id, .. } => Some(id.clone()),
                _ => None,
            },
            Some(Node::Over { under, .. }) => match *under {
                Node::Column(shown) => match &shown[0] {
                    Node::Child { id, .. } => Some(id.clone()),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        }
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
    fn one_presented_by_its_owner_is_put_next_to_the_one_shown() {
        let mut m = with(&["a", "b"]);
        m.show("s1");
        m.update(Msg::Open(vec![open("s1", "a"), open("s2", "b"), Open { presented: true, ..open("p1", "a.typ") }]), 0);
        assert_eq!(shown(&m).as_deref(), Some("s1"), "not shown");
        assert_eq!(m.order, ["s1", "p1", "s2"], "⌥Tab once goes to it");
        let cmds = m.update(Msg::Key { field: None, key: Key::Shortcut("cmd-w".into()) }, 0);
        assert!(cmds.is_empty());
        m.show("p1");
        let cmds = key(&mut m, "cmd-w");
        assert_eq!(cmds, [Cmd::Send { to: To::Child("p1".into()), body: Message::Close }], "its owner's to close");
        assert_eq!(declared(&m), ["s2"]);
    }

    #[test]
    fn a_session_asks_by_message() {
        let mut m = with(&["a", "b"]);
        m.update(Msg::Child { id: "s2".into(), body: Message::Close }, 0);
        assert_eq!(declared(&m), ["s1"]);
        assert_eq!(shown(&m).as_deref(), Some("s1"));
        let cmds = m.update(Msg::Asked { from: "s1".into(), request: Request::Find }, 0);
        assert_eq!(cmds, [Cmd::Ask(Request::Sessions)]);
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
        let status = Node::Text(Text { text: "opus".into(), ..Text::default() });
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
    fn found_and_taken_and_a_blank_one_gives_way() {
        let mut m = with(&["New session"]);
        m.open[0].blank = true;
        let cmds = key(&mut m, "cmd-p");
        assert_eq!(cmds, [Cmd::Ask(Request::Sessions)]);
        assert!(matches!(m.view().ui, Some(Node::Over { .. })));
        let saved = Listed { target: Target::Saved(7), plugin: "chat".into(), description: "Fix the build".into(), about: "1h ago".into() };
        m.update(Msg::Sessions(vec![saved]), 0);
        m.update(Msg::Typed { field: "find".into(), text: "fix".into() }, 0);
        press(&mut m, Key::Enter);
        let children = m.view().children;
        assert_eq!(children.len(), 1, "the blank one gave way");
        assert_eq!((children[0].session, shown(&m)), (Some(7), Some(children[0].id.clone())));
        m.update(Msg::Open(vec![Open { session: Some(7), ..open(&children[0].id, "Fix the build") }]), 0);
        m.update(Msg::Asked { from: "s1".into(), request: Request::Go(Target::Saved(7)) }, 0);
        assert_eq!(m.view().children.len(), 1, "open already: gone to");
    }

    #[test]
    fn it_relaunches_once_nothing_is_working_or_when_asked_again() {
        let mut m = with(&["a", "b"]);
        m.update(Msg::Open(vec![open("s1", "a"), Open { busy: true, ..open("s2", "b") }]), 0);
        let relaunch = Msg::Asked { from: "s2".into(), request: Request::Relaunch };
        let relaunched = |cmds: &[Cmd]| cmds.iter().find_map(|cmd| if let Cmd::Ask(Request::Restart(open)) = cmd { Some(open.clone()) } else { None });
        let cmds = m.update(relaunch.clone(), 0);
        assert_eq!(relaunched(&cmds), None);
        assert!(matches!(&cmds[0], Cmd::Send { to: To::Child(to), body: Message::Text(said) } if to == "s2" && said.contains("(b)")));
        let cmds = m.update(Msg::Open(vec![open("s1", "a"), open("s2", "b")]), 0);
        assert_eq!(relaunched(&cmds), Some(vec!["s2".into(), "s1".into()]), "the one shown first");
        m.update(Msg::Open(vec![open("s1", "a"), Open { busy: true, ..open("s2", "b") }]), 0);
        m.update(relaunch.clone(), 0);
        assert!(relaunched(&m.update(relaunch, 0)).is_some(), "asked again: now");
    }

    fn offered(plugin: &str, id: &str, name: &str, keys: Option<&str>) -> Offered {
        Offered { plugin: plugin.into(), id: id.into(), name: name.into(), about: String::new(), keys: keys.map(Into::into), one: false, saved: None }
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
    fn taus_commands_are_found_too() {
        let mut m = with(&["a"]);
        key(&mut m, "cmd-p");
        m.update(Msg::Typed { field: "find".into(), text: "reload".into() }, 0);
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
