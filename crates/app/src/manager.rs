//! The manager: tau's own, the root of the tree of instances. It owns the sessions in the
//! window, started from it, and shows those their owners present; it keeps them in the order
//! they were last used (the first shown), and has what the keys do:
//!
//! - ⌘T: a new chat session; ⌘W: close the one shown (busy, it asks for ⌘W again).
//! - ⌃Tab or ⌥Tab: the open sessions, the one before first, while the key's held; let go to
//!   take the one picked.
//! - ⌘P, or a session asking: find one, open or saved, by its description.
//! - ⌘⇧P: the shown session's commands, then a new session of each plugin (⌘T: a new chat), then
//!   tau's own.
//! - A session's own key, in its `Presence`: shows it, wherever the focus is. The keys, its own
//!   and theirs, are told the window as data (`Effect::Shortcuts`), which binds them.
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
use tau_protocol::{Effect, Event, Fill, Frame, Key, Listed, Message, Node, Offered, Open, Peer, Plugin, Presence, Round, Shortcut, Target, Text, Tone};

/// How many rows a list shows at once; ⌃U and ⌃D move half as many.
const ROWS: usize = 12;

/// What a row of a list is for: a session to go to or start, or one of tau's own commands.
#[derive(Clone, Debug, PartialEq)]
enum Pick {
    Go(Target),
    Relaunch,
    ReloadPlugins,
    Do(u64, String),
    Run(String, String),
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

pub(crate) const KEYS: [(&str, Own); 8] = [
    ("cmd-t", Own::New),
    ("cmd-w", Own::Close),
    ("cmd-p", Own::Find),
    ("cmd-shift-p", Own::Commands),
    ("ctrl-tab", Own::Earlier),
    ("alt-tab", Own::Earlier),
    ("ctrl-shift-tab", Own::Later),
    ("alt-shift-tab", Own::Later),
];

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
    /// What's saved and not open, and what can be started: told by tau.
    more: Vec<Listed>,
}

#[derive(Default)]
pub struct Manager {
    open: Vec<Open>,
    /// The last used first.
    order: Vec<u64>,
    list: Option<List>,
    /// ⌘W was pressed on a busy session: pressed again, it closes.
    confirming: bool,
    /// What's started (⌘T, or taken from the finder) takes a blank one's place.
    replacing: Option<u64>,
    /// It's to relaunch once nothing's working.
    relaunching: bool,
    presences: Vec<(u64, Presence)>,
    offered: Vec<Offered>,
    told_keys: Option<Vec<String>>,
}

impl Plugin for Manager {
    fn name(&self) -> &str {
        "manager"
    }

    fn handle(&mut self, event: Event, _: u64) -> Vec<Effect> {
        Manager::handle(self, event)
    }

    fn save(&self) -> Option<String> {
        Some(json!({ "order": self.order }).to_string())
    }
}

fn text(text: impl Into<String>) -> Text {
    Text { text: text.into(), ..Text::default() }
}

impl Manager {
    fn get(&self, key: u64) -> Option<&Open> {
        self.open.iter().find(|open| open.key == key)
    }

    fn current(&self) -> Option<&Open> {
        self.order.first().and_then(|&key| self.get(key))
    }

    pub fn handle(&mut self, event: Event) -> Vec<Effect> {
        let mut out = vec![];
        match event {
            Event::Opened { saved } => {
                let saved: Value = saved.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
                self.order = saved["order"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
                out.push(Effect::ListCommands);
            }
            Event::Open(open) => {
                self.order.retain(|key| open.iter().any(|o| o.key == *key));
                self.presences.retain(|(key, _)| open.iter().any(|o| o.key == *key));
                for o in &open {
                    // Presented by its owner: next to the one shown.
                    if !self.order.contains(&o.key) {
                        self.order.insert(1.min(self.order.len()), o.key);
                    }
                }
                let shown = self.order.first().copied();
                self.open = open;
                if self.open.is_empty() {
                    out.push(Effect::Start(Target::New("chat".into())));
                    return out;
                }
                if self.order.first().copied() != shown {
                    self.focus(&mut out);
                }
                if self.relaunching && !self.open.iter().any(|o| o.busy) {
                    self.relaunch(&mut out);
                }
            }
            Event::Started(key) => {
                if let Some(blank) = self.replacing.take().filter(|&blank| blank != key) {
                    self.order.retain(|&k| k != blank);
                    out.push(Effect::CloseSession(blank));
                }
                self.show(key, &mut out);
            }
            Event::Key { key, .. } => self.key(key, &mut out),
            Event::Typed { text: typed, .. } => {
                if let Some(list) = &mut self.list {
                    (list.typed, list.picked) = (typed, 0);
                }
            }
            Event::Sessions(more) => {
                if let Some(list) = &mut self.list {
                    list.more = more;
                }
            }
            Event::Pressed(what) => {
                if what == "waiting"
                    && let Some(key) = self.order.iter().skip(1).copied().find(|&key| self.waits(key))
                {
                    self.show(key, &mut out);
                } else if let Some(ix) = what.strip_prefix("pick:").and_then(|ix| ix.parse().ok()) {
                    self.take(ix, &mut out);
                }
            }
            Event::Commands(offered) => self.offered = offered,
            Event::Commanded(said) => {
                for body in said {
                    self.told(None, body, &mut out);
                }
            }
            Event::Message { from: Peer::Child(from), body } => self.told(Some(from), body, &mut out),
            Event::Failed(said) | Event::Plugins(said) => self.say(said, &mut out),
            _ => {}
        }
        let keys = self.keys();
        if self.told_keys.as_ref() != Some(&keys) {
            out.push(Effect::Shortcuts(keys.clone()));
            self.told_keys = Some(keys);
        }
        out.push(Effect::Layout(self.layout()));
        out
    }

    fn told(&mut self, from: Option<u64>, body: Message, out: &mut Vec<Effect>) {
        match (body, from) {
            (Message::Find, _) => self.find(out),
            (Message::Go(target), _) => self.go(target, out),
            (Message::Close, Some(from)) => self.close(from, out),
            (Message::Relaunch, _) => self.relaunch(out),
            (Message::ReloadPlugins, _) => {
                out.push(Effect::ReloadPlugins);
                out.push(Effect::ListCommands);
            }
            (Message::Presence(presence), Some(from)) => {
                self.presences.retain(|(key, _)| *key != from);
                self.presences.push((from, presence));
            }
            _ => {}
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

    fn run(&mut self, plugin: String, id: String, out: &mut Vec<Effect>) {
        self.list = None;
        let open = self
            .order
            .iter()
            .filter_map(|&key| self.get(key))
            .filter(|o| o.plugin == plugin)
            .map(|o| Listed { target: Target::Open(o.key), description: o.description.clone(), about: String::new() })
            .collect();
        out.push(Effect::Run { plugin, id, open });
    }

    fn presence(&self, key: u64) -> Option<&Presence> {
        self.presences.iter().find(|(by, _)| *by == key).map(|(_, presence)| presence)
    }

    fn shortcuts(&self) -> Vec<(u64, &Shortcut)> {
        let mut all: Vec<(u64, &Shortcut)> = vec![];
        for (key, presence) in &self.presences {
            if let Some(shortcut) = &presence.shortcut
                && own_key(&shortcut.keys).is_none()
                && !self.offered_keys().iter().any(|(keys, _)| *keys == shortcut.keys)
                && !all.iter().any(|(_, had)| had.keys == shortcut.keys)
            {
                all.push((*key, shortcut));
            }
        }
        all
    }

    fn keys(&self) -> Vec<String> {
        let offered = self.offered_keys().into_iter().map(|(keys, _)| keys.to_string());
        KEYS.iter().map(|(keys, _)| keys.to_string()).chain(offered).chain(self.shortcuts().into_iter().map(|(_, shortcut)| shortcut.keys.clone())).collect()
    }

    fn own(&mut self, own: Own, out: &mut Vec<Effect>) {
        match own {
            Own::New => {
                self.list = None;
                if !self.current().is_some_and(|current| current.blank) {
                    self.replacing = None;
                    out.push(Effect::Start(Target::New("chat".into())));
                }
            }
            Own::Close if self.list.is_some() => self.list = None,
            Own::Close => {
                let Some(current) = self.current().cloned() else { return };
                if current.busy && !self.confirming {
                    self.confirming = true;
                    let said = format!("Still working: {} again to stop it and close.", keys_of(Own::Close));
                    out.push(Effect::Send { to: Peer::Child(current.key), body: Message::Text(said) });
                } else {
                    self.close(current.key, out);
                }
            }
            Own::Find if self.list.as_ref().is_some_and(|list| list.finding) => self.list = None,
            Own::Find => self.find(out),
            Own::Commands if self.list.as_ref().is_some_and(|list| list.commands) => self.list = None,
            Own::Commands => {
                self.list = Some(List { commands: true, ..List::default() });
                out.push(Effect::ListCommands);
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

    fn key(&mut self, key: Key, out: &mut Vec<Effect>) {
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
        match key {
            Key::Tab | Key::BackTab if count > 0 => {
                let by = if key == Key::Tab { 1 } else { -1 };
                if let Some(list) = &mut self.list {
                    list.picked = (list.picked as isize + by).rem_euclid(count as isize) as usize;
                }
            }
            Key::Up | Key::Down if count > 0 => {
                let by = if key == Key::Down { 1 } else { -1 };
                if let Some(list) = &mut self.list {
                    list.picked = (list.picked as isize + by).rem_euclid(count as isize) as usize;
                }
            }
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
                    let (plugin, id) = (offered.plugin.clone(), offered.id.clone());
                    self.run(plugin, id, out);
                } else if let Some((key, _)) = self.shortcuts().into_iter().find(|(_, shortcut)| shortcut.keys == keys) {
                    self.show(key, out);
                }
            }
            _ => {}
        }
    }



    /// Something for the user, in the session shown.
    fn say(&self, said: String, out: &mut Vec<Effect>) {
        if let Some(&key) = self.order.first() {
            out.push(Effect::Send { to: Peer::Child(key), body: Message::Text(said) });
        }
    }

    /// Relaunched: now, if nothing's working or it's been asked for again; else once nothing is.
    fn relaunch(&mut self, out: &mut Vec<Effect>) {
        let working: Vec<&str> = self.open.iter().filter(|o| o.busy).map(|o| o.description.as_str()).collect();
        if working.is_empty() || self.relaunching {
            self.relaunching = false;
            out.push(Effect::Relaunch { open: self.order.clone() });
            return;
        }
        self.relaunching = true;
        let said = format!("Relaunching once nothing's working ({}): ask again to relaunch now.", working.join(", "));
        self.say(said, out);
    }

    fn find(&mut self, out: &mut Vec<Effect>) {
        self.list = Some(List { finding: true, ..List::default() });
        out.push(Effect::ListSessions);
    }

    /// The rows of the list that's open: the open sessions while switching; while finding, the
    /// others open, then the one shown, then what tau listed, those matching what's typed.
    fn rows(&self) -> Vec<Row> {
        let Some(list) = &self.list else { return vec![] };
        if list.commands {
            let shown = self.order.first().copied();
            let theirs = shown.and_then(|key| Some((key, self.presence(key)?))).into_iter().flat_map(|(key, presence)| {
                presence.actions.iter().map(move |action| Row { pick: Pick::Do(key, action.id.clone()), description: action.name.clone(), about: action.about.clone() })
            });
            let goes = self.shortcuts().into_iter().map(|(key, shortcut)| Row {
                pick: Pick::Go(Target::Open(key)),
                description: format!("Go to {}", shortcut.name),
                about: pretty(&shortcut.keys),
            });
            let offered = self.offered.iter().map(|offered| Row {
                pick: Pick::Run(offered.plugin.clone(), offered.id.clone()),
                description: offered.name.clone(),
                about: offered.keys.as_deref().map(pretty).unwrap_or_else(|| offered.about.clone()),
            });
            let all: Vec<Row> = theirs.chain(offered).chain(goes).chain(own_commands()).collect();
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
        let row = |key: u64, about: &str| {
            let o = self.get(key)?;
            Some(Row { pick: Pick::Go(Target::Open(key)), description: o.description.clone(), about: about.into() })
        };
        if !list.finding {
            return self.order.iter().enumerate().filter_map(|(ix, &key)| row(key, if ix == 0 { "this one" } else { state(self.get(key)?) })).collect();
        }
        let others = self.order.iter().skip(1).filter_map(|&key| row(key, state(self.get(key)?)));
        let this = self.order.first().and_then(|&key| row(key, "this one"));
        let saved = list.more.iter().filter(|listed| !matches!(listed.target, Target::New(_))).cloned().map(Row::from);
        let all: Vec<Row> = others.chain(this).chain(saved).chain(commands()).collect();
        let descriptions: Vec<&str> = all.iter().map(|l| l.description.as_str()).collect();
        matching(&descriptions, &list.typed).into_iter().map(|ix| all[ix].clone()).collect()
    }

    fn take(&mut self, picked: usize, out: &mut Vec<Effect>) {
        let Some(row) = self.rows().into_iter().nth(picked) else { return };
        self.list = None;
        match row.pick {
            Pick::Go(target) => self.go(target, out),
            Pick::Relaunch => self.relaunch(out),
            Pick::ReloadPlugins => {
                out.push(Effect::ReloadPlugins);
                out.push(Effect::ListCommands);
            }
            Pick::Do(key, id) => out.push(Effect::Send { to: Peer::Child(key), body: Message::Do(id) }),
            Pick::Run(plugin, id) => self.run(plugin, id, out),
            Pick::ReloadShown => {
                if let Some(&key) = self.order.first() {
                    out.push(Effect::Reload(key));
                }
            }
            Pick::Own(own) => self.own(own, out),
        }
    }

    fn go(&mut self, target: Target, out: &mut Vec<Effect>) {
        match target {
            Target::Open(key) => self.show(key, out),
            target => {
                self.replacing = self.current().filter(|current| current.blank).map(|current| current.key);
                out.push(Effect::Start(target));
            }
        }
    }

    fn show(&mut self, key: u64, out: &mut Vec<Effect>) {
        self.order.retain(|&k| k != key);
        self.order.insert(0, key);
        (self.list, self.confirming) = (None, false);
        self.focus(out);
    }

    fn focus(&self, out: &mut Vec<Effect>) {
        if let Some(&key) = self.order.first() {
            out.push(Effect::Focus(key));
        }
    }

    fn close(&mut self, key: u64, out: &mut Vec<Effect>) {
        let shown = self.order.first() == Some(&key);
        self.order.retain(|&k| k != key);
        self.open.retain(|o| o.key != key);
        (self.list, self.confirming) = (None, false);
        out.push(Effect::CloseSession(key));
        if shown {
            self.focus(out);
        }
    }

    fn layout(&self) -> Node {
        let Some(&key) = self.order.first() else { return Node::Text(Text::default()) };
        let session = Node::Column(vec![Node::Session { key, beside: vec![] }, self.bar(key)]);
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

    fn notice(&self, key: u64) -> Option<&str> {
        self.presence(key)?.notice.as_deref().filter(|notice| !notice.trim().is_empty())
    }

    fn waits(&self, key: u64) -> bool {
        self.get(key).is_some_and(|o| o.waiting) || self.notice(key).is_some()
    }

    fn waiting_for(&self, key: u64) -> Option<String> {
        let o = self.get(key)?;
        Some(match self.notice(key) {
            Some(notice) => format!("{}: {}", shortened(&o.description, 24), shortened(notice, 48)),
            None => format!("{} waiting", shortened(&o.description, 24)),
        })
    }

    fn bar(&self, key: u64) -> Node {
        let mut children = self.status();
        children.push(Node::Space);
        children.extend(self.presence(key).and_then(|presence| presence.status.clone()));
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
        let waiting: Vec<String> = self.order.iter().skip(1).copied().filter(|&key| self.waits(key)).filter_map(|key| self.waiting_for(key)).collect();
        if let Some(said) = waiting_said(&waiting) {
            let dot = Node::Text(Text { tone: Some(Tone::Accent), small: true, ..text("●".to_string()) });
            let said = Node::Text(Text { tone: Some(Tone::Muted), small: true, ..text(said) });
            let line = Node::Row { children: vec![dot, said], gap: 5, center: true };
            out.push(Node::Frame(Frame { children: vec![line], press: Some("waiting".into()), ..Frame::default() }));
        }
        out
    }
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

    fn open(key: u64, description: &str) -> Open {
        Open { key, description: description.into(), plugin: "chat".into(), ..Open::default() }
    }

    fn focused(out: &[Effect]) -> Option<u64> {
        out.iter().rev().find_map(|e| if let Effect::Focus(key) = e { Some(*key) } else { None })
    }

    #[test]
    fn one_presented_by_its_owner_is_put_next_to_the_one_shown() {
        let mut s = Manager::default();
        s.handle(Event::Open(vec![open(0, "a"), open(1, "b")]));
        s.handle(Event::Started(0));
        let out = s.handle(Event::Open(vec![open(0, "a"), open(1, "b"), open(2, "a.typ")]));
        assert_eq!(focused(&out), None, "not shown");
        assert_eq!(s.order, [0, 2, 1], "⌥Tab once goes to it");
    }

    #[test]
    fn a_session_asks_by_message() {
        let mut s = Manager::default();
        s.handle(Event::Open(vec![open(0, "a"), open(1, "b")]));
        s.handle(Event::Started(1));
        let out = s.handle(Event::Message { from: Peer::Child(1), body: Message::Close });
        assert!(out.contains(&Effect::CloseSession(1)));
        assert_eq!(focused(&out), Some(0));
        let out = s.handle(Event::Message { from: Peer::Child(0), body: Message::Find });
        assert!(out.contains(&Effect::ListSessions));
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
    fn the_commands_are_the_shown_sessions_then_taus_own_and_one_picked_is_sent_back() {
        let mut s = Manager::default();
        s.handle(Event::Open(vec![open(0, "a"), open(1, "b")]));
        s.handle(Event::Started(1));
        let action = |id: &str, name: &str| Action { id: id.into(), name: name.into(), about: String::new() };
        let actions = |actions| Message::Presence(Presence { actions, ..Presence::default() });
        s.handle(Event::Message { from: Peer::Child(0), body: actions(vec![action("x", "Not this one's")]) });
        s.handle(Event::Message { from: Peer::Child(1), body: actions(vec![action("new", "New course"), action("pick", "Change folder")]) });
        s.handle(Event::Key { field: None, key: Key::Shortcut("cmd-shift-p".into()) });
        s.handle(Event::Commands(vec![offered("chat", "new", "New chat", None)]));
        let names: Vec<String> = s.rows().into_iter().map(|row| row.description).collect();
        assert_eq!(names[..3], ["New course", "Change folder", "New chat"]);
        assert!(!names.contains(&"Not this one's".to_string()));
        s.handle(Event::Key { field: Some("command".into()), key: Key::Tab });
        assert_eq!(s.list.as_ref().unwrap().picked, 1);
        let count = s.rows().len();
        for _ in 1..count {
            s.handle(Event::Key { field: Some("command".into()), key: Key::Tab });
        }
        assert_eq!(s.list.as_ref().unwrap().picked, 0, "round again");
        s.handle(Event::Key { field: Some("command".into()), key: Key::BackTab });
        assert_eq!(s.list.as_ref().unwrap().picked, count - 1, "and back");
        s.handle(Event::Key { field: Some("command".into()), key: Key::Tab });
        s.handle(Event::Typed { field: "command".into(), text: "folder".into() });
        let out = s.handle(Event::Key { field: None, key: Key::Enter });
        assert!(out.contains(&Effect::Send { to: Peer::Child(1), body: Message::Do("pick".into()) }), "{out:?}");
        assert!(s.list.is_none());
        s.handle(Event::Key { field: None, key: Key::Shortcut("cmd-shift-p".into()) });
        s.handle(Event::Typed { field: "command".into(), text: "relaunch".into() });
        assert!(s.handle(Event::Key { field: None, key: Key::Enter }).iter().any(|e| matches!(e, Effect::Relaunch { .. })));
    }

    #[test]
    fn whats_waiting_is_named_or_counted() {
        let mut s = Manager::default();
        s.handle(Event::Open(vec![open(0, "Fix the build"), open(1, "Seminal diffusion model papers"), open(2, "Tutor"), open(3, "é".repeat(41).as_str())]));
        s.handle(Event::Started(3));
        s.open[0].waiting = true;
        assert_eq!(s.waiting_for(0).as_deref(), Some("Fix the build waiting"));
        s.open[1].waiting = true;
        assert_eq!(s.waiting_for(1).as_deref(), Some("Seminal diffusion model… waiting"));
        s.open[3].waiting = true;
        assert_eq!(s.waiting_for(3), Some(format!("{}… waiting", "é".repeat(24))));
        assert_eq!(waiting_said(&[]), None);
        assert_eq!(waiting_said(&["a".into(), "b".into()]).as_deref(), Some("2 waiting"));
    }

    #[test]
    fn a_session_may_have_a_key_that_shows_it_from_anywhere() {
        let mut s = Manager::default();
        s.handle(Event::Open(vec![open(0, "Chat"), open(1, "Tutor")]));
        s.handle(Event::Started(0));
        let shortcut = Some(Shortcut { keys: "cmd-l".into(), name: "Tutor".into() });
        let out = s.handle(Event::Message { from: Peer::Child(1), body: Message::Presence(Presence { shortcut, ..Presence::default() }) });
        let keys = |out: &[Effect]| out.iter().find_map(|e| if let Effect::Shortcuts(keys) = e { Some(keys.clone()) } else { None });
        assert_eq!(keys(&out).unwrap().last().map(String::as_str), Some("cmd-l"), "the window's told which keys are bound");
        let taken = Some(Shortcut { keys: "cmd-t".into(), name: "Mine".into() });
        let out = s.handle(Event::Message { from: Peer::Child(0), body: Message::Presence(Presence { shortcut: taken, ..Presence::default() }) });
        assert_eq!(keys(&out), None, "tau's own aren't taken");
        let out = s.handle(Event::Key { field: None, key: Key::Shortcut("cmd-l".into()) });
        assert!(out.contains(&Effect::Focus(1)));
        s.handle(Event::Key { field: None, key: Key::Shortcut("cmd-shift-p".into()) });
        assert!(s.rows().iter().any(|row| row.description == "Go to Tutor" && row.about == "⌘L"));
        let out = s.handle(Event::Open(vec![open(0, "Chat")]));
        assert!(!keys(&out).unwrap().contains(&"cmd-l".to_string()), "closed, its key's free");
    }

    #[test]
    fn a_session_says_what_waits_in_it_and_its_status_for_the_bar() {
        let mut s = Manager::default();
        s.handle(Event::Open(vec![open(0, "Chat"), open(1, "Tutor")]));
        s.handle(Event::Started(0));
        let status = Node::Text(Text { text: "opus".into(), ..Text::default() });
        s.handle(Event::Message { from: Peer::Child(0), body: Message::Presence(Presence { status: Some(status), ..Presence::default() }) });
        let notice = Some("The outline to accept".into());
        let out = s.handle(Event::Message { from: Peer::Child(1), body: Message::Presence(Presence { notice, ..Presence::default() }) });
        let said = format!("{:?}", out.last());
        assert!(said.contains("opus") && said.contains("Tutor: The outline to accept"), "{said}");
        let out = s.handle(Event::Pressed("waiting".into()));
        assert_eq!(focused(&out), Some(1));
        let said = format!("{:?}", out.last());
        assert!(!said.contains("opus") && !said.contains("outline"), "its own isn't told it, and the chat's status is the chat's: {said}");
        s.handle(Event::Message { from: Peer::Child(1), body: Message::Presence(Presence::default()) });
        assert!(!s.waits(1));
    }

    #[test]
    fn switching_goes_back_to_the_one_before_and_the_order_follows() {
        let mut s = Manager::default();
        s.handle(Event::Open(vec![open(0, "a"), open(1, "b"), open(2, "c")]));
        s.handle(Event::Started(2));
        assert_eq!(s.order, [2, 0, 1]);
        s.handle(Event::Key { field: None, key: Key::Shortcut("ctrl-tab".into()) });
        let out = s.handle(Event::Key { field: None, key: Key::LetGo });
        assert_eq!(focused(&out), Some(0));
        assert_eq!(s.order, [0, 2, 1]);
        assert!(matches!(out.last(), Some(Effect::Layout(Node::Column(shown))) if matches!(shown[0], Node::Session { key: 0, .. })));
    }

    #[test]
    fn found_and_taken_and_a_blank_one_gives_way() {
        let mut s = Manager::default();
        s.handle(Event::Open(vec![Open { blank: true, ..open(0, "New session") }]));
        let out = s.handle(Event::Key { field: None, key: Key::Shortcut("cmd-p".into()) });
        assert!(out.contains(&Effect::ListSessions));
        assert!(matches!(out.last(), Some(Effect::Layout(Node::Over { .. }))));
        s.handle(Event::Sessions(vec![Listed { target: Target::Saved(7), description: "Fix the build".into(), about: "1h ago".into() }]));
        s.handle(Event::Typed { field: "find".into(), text: "fix".into() });
        let out = s.handle(Event::Key { field: None, key: Key::Enter });
        assert!(out.contains(&Effect::Start(Target::Saved(7))));
        s.handle(Event::Open(vec![Open { blank: true, ..open(0, "New session") }, open(1, "Fix the build")]));
        let out = s.handle(Event::Started(1));
        assert!(out.contains(&Effect::CloseSession(0)), "the blank one gave way");
        assert_eq!(focused(&out), Some(1));
    }

    #[test]
    fn it_relaunches_once_nothing_is_working_or_when_asked_again() {
        let mut s = Manager::default();
        s.handle(Event::Open(vec![open(0, "a"), Open { busy: true, ..open(1, "b") }]));
        s.handle(Event::Started(1));
        let relaunched = |out: &[Effect]| out.iter().find_map(|e| if let Effect::Relaunch { open } = e { Some(open.clone()) } else { None });
        let out = s.handle(Event::Message { from: Peer::Child(1), body: Message::Relaunch });
        assert_eq!(relaunched(&out), None);
        assert!(matches!(&out[0], Effect::Send { to: Peer::Child(1), body: Message::Text(said) } if said.contains("(b)")));
        let out = s.handle(Event::Open(vec![open(0, "a"), open(1, "b")]));
        assert_eq!(relaunched(&out), Some(vec![1, 0]), "the one shown first");
        s.handle(Event::Open(vec![open(0, "a"), Open { busy: true, ..open(1, "b") }]));
        s.handle(Event::Message { from: Peer::Child(1), body: Message::Relaunch });
        assert!(relaunched(&s.handle(Event::Message { from: Peer::Child(1), body: Message::Relaunch })).is_some(), "asked again: now");
    }

    fn offered(plugin: &str, id: &str, name: &str, keys: Option<&str>) -> Offered {
        Offered { plugin: plugin.into(), id: id.into(), name: name.into(), about: String::new(), keys: keys.map(Into::into) }
    }

    #[test]
    fn plugins_commands_are_theirs_and_run_by_them_not_found() {
        let mut s = Manager::default();
        s.handle(Event::Open(vec![open(0, "a"), Open { key: 3, description: "Courses".into(), plugin: "tutor".into(), ..Open::default() }]));
        let offered = vec![offered("chat", "new", "New chat", None), offered("tutor", "tutor", "Tutor", Some("cmd-l"))];
        let out = s.handle(Event::Commands(offered));
        let keys = |out: &[Effect]| out.iter().find_map(|e| if let Effect::Shortcuts(keys) = e { Some(keys.clone()) } else { None });
        assert!(keys(&out).unwrap().contains(&"cmd-l".to_string()), "a command's keys are bound");
        s.handle(Event::Key { field: None, key: Key::Shortcut("cmd-p".into()) });
        s.handle(Event::Sessions(vec![Listed { target: Target::Saved(7), description: "Fix the build".into(), about: "1h ago".into() }]));
        let names: Vec<String> = s.rows().into_iter().map(|row| row.description).collect();
        assert!(names.contains(&"Fix the build".to_string()) && !names.contains(&"Tutor".to_string()) && !names.contains(&"New chat".to_string()), "{names:?}");
        let out = s.handle(Event::Key { field: None, key: Key::Shortcut("cmd-shift-p".into()) });
        assert!(out.contains(&Effect::ListCommands));
        let names: Vec<String> = s.rows().into_iter().map(|row| row.description).collect();
        assert!(names.contains(&"New chat".to_string()) && names.contains(&"Tutor".to_string()), "{names:?}");
        s.handle(Event::Typed { field: "command".into(), text: "tutor".into() });
        let tutor = Listed { target: Target::Open(3), description: "Courses".into(), about: String::new() };
        let run = Effect::Run { plugin: "tutor".into(), id: "tutor".into(), open: vec![tutor.clone()] };
        assert!(s.handle(Event::Key { field: None, key: Key::Enter }).contains(&run));
        assert!(s.handle(Event::Key { field: None, key: Key::Shortcut("cmd-l".into()) }).contains(&run), "or on its keys");
        let out = s.handle(Event::Commanded(vec![Message::Go(Target::Open(3))]));
        assert_eq!(focused(&out), Some(3), "it says where to go");
        assert!(s.handle(Event::Commanded(vec![Message::Go(Target::New("chat".into()))])).contains(&Effect::Start(Target::New("chat".into()))));
    }

    #[test]
    fn taus_commands_are_found_too() {
        let mut s = Manager::default();
        s.handle(Event::Open(vec![open(0, "a")]));
        s.handle(Event::Key { field: None, key: Key::Shortcut("cmd-p".into()) });
        s.handle(Event::Typed { field: "find".into(), text: "reload".into() });
        assert!(s.handle(Event::Key { field: None, key: Key::Enter }).contains(&Effect::ReloadPlugins));
    }

    #[test]
    fn a_busy_one_closes_on_the_second_ask() {
        let mut s = Manager::default();
        s.handle(Event::Open(vec![open(0, "a"), Open { busy: true, ..open(1, "b") }]));
        s.handle(Event::Started(1));
        let out = s.handle(Event::Key { field: None, key: Key::Shortcut("cmd-w".into()) });
        assert!(matches!(out[0], Effect::Send { to: Peer::Child(1), .. }));
        let out = s.handle(Event::Key { field: None, key: Key::Shortcut("cmd-w".into()) });
        assert!(out.contains(&Effect::CloseSession(1)));
        assert_eq!(focused(&out), Some(0));
    }
}
