//! The manager: tau's own, the root of the tree of instances. It owns the sessions in the
//! window, started from it, and shows those their owners present; it keeps them in the order
//! they were last used (the first shown), and has what the keys do:
//!
//! - ⌘T: a new chat session; ⌘W: close the one shown (busy, it asks for ⌘W again).
//! - ⌃Tab or ⌥Tab: the open sessions, the one before first, while the key's held; let go to
//!   take the one picked.
//! - ⌘P, or a session asking (chat's `/resume`): find one, open or saved, by its description,
//!   or start one of a plugin's.
//! - One presented by its owner (an editor chat's agent opened): next to the one shown, not
//!   shown itself, so ⌥Tab once goes to it.
//!
//! - Tau's own commands, in the finder too, or asked for by a session (chat's `/relaunch`,
//!   `/reload`): relaunch tau from its app as it is now, the sessions open reopened, once
//!   nothing's working (asked again, at once); and have every instance take up its plugin's
//!   newest build.
//!
//! The status bar of the one shown says how the others are getting on.

use serde_json::{Value, json};
use tau_protocol::{Effect, Event, Fill, Frame, Key, Listed, Message, Node, Open, Peer, Plugin, Round, Target, Text, Tone};

/// How many rows a list shows at once; ⌃U and ⌃D move half as many.
const ROWS: usize = 12;

/// What a row of a list is for: a session to go to or start, or one of tau's own commands.
#[derive(Clone, Debug, PartialEq)]
enum Pick {
    Go(Target),
    Relaunch,
    ReloadPlugins,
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
        row(Pick::Relaunch, "Relaunch tau", "from its app as it is now, the sessions open reopened"),
        row(Pick::ReloadPlugins, "Reload plugins from their builds", "each instance once it's idle"),
    ]
}

#[derive(Default)]
struct List {
    finding: bool,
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
            }
            Event::Open(open) => {
                self.order.retain(|key| open.iter().any(|o| o.key == *key));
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
                    && let Some(key) = self.order.iter().copied().find(|&key| self.get(key).is_some_and(|o| o.waiting))
                {
                    self.show(key, &mut out);
                } else if let Some(ix) = what.strip_prefix("pick:").and_then(|ix| ix.parse().ok()) {
                    self.take(ix, &mut out);
                }
            }
            Event::Message { from: Peer::Child(from), body } => match body {
                Message::Find => self.find(&mut out),
                Message::Go(target) => self.go(target, &mut out),
                Message::Close => self.close(from, &mut out),
                Message::Relaunch => self.relaunch(&mut out),
                Message::ReloadPlugins => out.push(Effect::ReloadPlugins),
                _ => {}
            },
            Event::Failed(said) | Event::Plugins(said) => self.say(said, &mut out),
            _ => {}
        }
        out.push(Effect::Layout(self.layout()));
        out
    }

    fn key(&mut self, key: Key, out: &mut Vec<Effect>) {
        if !matches!(key, Key::Close) {
            self.confirming = false;
        }
        let count = self.rows().len();
        match key {
            Key::New => {
                self.list = None;
                if !self.current().is_some_and(|current| current.blank) {
                    self.replacing = None;
                    out.push(Effect::Start(Target::New("chat".into())));
                }
            }
            Key::Close if self.list.is_some() => self.list = None,
            Key::Close => {
                let Some(current) = self.current().cloned() else { return };
                if current.busy && !self.confirming {
                    self.confirming = true;
                    out.push(Effect::Send { to: Peer::Child(current.key), body: Message::Text("Still working: ⌘W again to stop it and close.".into()) });
                } else {
                    self.close(current.key, out);
                }
            }
            Key::Find if self.list.as_ref().is_some_and(|list| list.finding) => self.list = None,
            Key::Find => self.find(out),
            Key::Earlier | Key::Later if self.order.len() < 2 => {}
            Key::Earlier | Key::Later => {
                let by = if key == Key::Earlier { 1 } else { -1 };
                let list = self.list.get_or_insert_with(List::default);
                if list.finding {
                    *list = List::default();
                }
                list.picked = (list.picked as isize + by).rem_euclid(self.order.len() as isize) as usize;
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
            Key::LetGo if self.list.as_ref().is_some_and(|list| !list.finding) => {
                let picked = self.list.as_ref().map_or(0, |list| list.picked);
                self.take(picked, out);
            }
            Key::Escape => self.list = None,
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
        let all: Vec<Row> = others.chain(this).chain(list.more.iter().cloned().map(Row::from)).chain(commands()).collect();
        let descriptions: Vec<&str> = all.iter().map(|l| l.description.as_str()).collect();
        matching(&descriptions, &list.typed).into_iter().map(|ix| all[ix].clone()).collect()
    }

    fn take(&mut self, picked: usize, out: &mut Vec<Effect>) {
        let Some(row) = self.rows().into_iter().nth(picked) else { return };
        self.list = None;
        match row.pick {
            Pick::Go(target) => self.go(target, out),
            Pick::Relaunch => self.relaunch(out),
            Pick::ReloadPlugins => out.push(Effect::ReloadPlugins),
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
        let session = Node::Session { key, beside: self.status() };
        let Some(list) = &self.list else { return session };
        let rows = self.rows();
        let from = list.picked.saturating_sub(ROWS - 1);
        let mut children = vec![];
        if list.finding {
            children.push(Node::Field { id: "find".into(), placeholder: "Find a session…".into() });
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
            children.push(Node::Text(Text { tone: Some(Tone::Dim), ..text("No session matches.") }));
        }
        let over = Node::Frame(Frame { children, pad: (8, 8), gap: 2, ..Frame::default() });
        Node::Over { under: Box::new(session), over: Box::new(over) }
    }

    /// How the others are getting on: how many are open and working, and which are waiting.
    fn status(&self) -> Vec<Node> {
        let mut out = vec![];
        if self.open.len() > 1 {
            let working = self.open.iter().filter(|o| o.working).count();
            let said = if working > 0 { format!("{} sessions · {working} working", self.open.len()) } else { format!("{} sessions", self.open.len()) };
            out.push(Node::Text(Text { tone: Some(Tone::Dim), small: true, ..text(said) }));
        }
        let waiting: Vec<String> = self.order.iter().skip(1).filter_map(|&key| self.get(key)).filter(|o| o.waiting).map(|o| o.description.clone()).collect();
        if let Some(said) = waiting_said(&waiting) {
            let dot = Node::Text(Text { tone: Some(Tone::Accent), small: true, ..text("●".to_string()) });
            let said = Node::Text(Text { tone: Some(Tone::Muted), small: true, ..text(said) });
            let line = Node::Row { children: vec![dot, said], gap: 5, center: true };
            out.push(Node::Frame(Frame { children: vec![line], press: Some("waiting".into()), ..Frame::default() }));
        }
        out
    }
}

fn waiting_said(waiting: &[String]) -> Option<String> {
    match waiting {
        [] => None,
        [one] => Some(format!("{} waiting", shortened(one, 24))),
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
    fn whats_waiting_is_named_or_counted() {
        assert_eq!(waiting_said(&[]), None);
        assert_eq!(waiting_said(&["Fix the build".into()]).as_deref(), Some("Fix the build waiting"));
        assert_eq!(waiting_said(&["Seminal diffusion model papers".into()]).as_deref(), Some("Seminal diffusion model… waiting"));
        assert_eq!(waiting_said(&["é".repeat(41)]), Some(format!("{}… waiting", "é".repeat(24))));
        assert_eq!(waiting_said(&["a".into(), "b".into()]).as_deref(), Some("2 waiting"));
    }

    #[test]
    fn switching_goes_back_to_the_one_before_and_the_order_follows() {
        let mut s = Manager::default();
        s.handle(Event::Open(vec![open(0, "a"), open(1, "b"), open(2, "c")]));
        s.handle(Event::Started(2));
        assert_eq!(s.order, [2, 0, 1]);
        s.handle(Event::Key { field: None, key: Key::Earlier });
        let out = s.handle(Event::Key { field: None, key: Key::LetGo });
        assert_eq!(focused(&out), Some(0));
        assert_eq!(s.order, [0, 2, 1]);
        assert!(matches!(out.last(), Some(Effect::Layout(Node::Session { key: 0, .. }))));
    }

    #[test]
    fn found_and_taken_and_a_blank_one_gives_way() {
        let mut s = Manager::default();
        s.handle(Event::Open(vec![Open { blank: true, ..open(0, "New session") }]));
        let out = s.handle(Event::Key { field: None, key: Key::Find });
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

    #[test]
    fn taus_commands_are_found_too() {
        let mut s = Manager::default();
        s.handle(Event::Open(vec![open(0, "a")]));
        s.handle(Event::Key { field: None, key: Key::Find });
        s.handle(Event::Typed { field: "find".into(), text: "reload".into() });
        assert!(s.handle(Event::Key { field: None, key: Key::Enter }).contains(&Effect::ReloadPlugins));
    }

    #[test]
    fn a_busy_one_closes_on_the_second_ask() {
        let mut s = Manager::default();
        s.handle(Event::Open(vec![open(0, "a"), Open { busy: true, ..open(1, "b") }]));
        s.handle(Event::Started(1));
        let out = s.handle(Event::Key { field: None, key: Key::Close });
        assert!(matches!(out[0], Effect::Send { to: Peer::Child(1), .. }));
        let out = s.handle(Event::Key { field: None, key: Key::Close });
        assert!(out.contains(&Effect::CloseSession(1)));
        assert_eq!(focused(&out), Some(0));
    }
}
