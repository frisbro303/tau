use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tau_protocol::{AgentId, BlockId, Effect, Event, Grant, Message, Node, Peer, Plugin, Presence, Setup, Target};

pub use tau_protocol as protocol;

const TAG: &str = "tau-sdk:";

#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Flags {}

pub trait App {
    type Model: Serialize + DeserializeOwned + Default;
    const NAME: &'static str;

    fn init(flags: Flags, saved: Option<Self::Model>) -> (Self::Model, Vec<Cmd>);
    fn update(model: Self::Model, msg: Msg, now: u64) -> (Self::Model, Vec<Cmd>);
    fn view(model: &Self::Model) -> View;

    fn subscriptions(_model: &Self::Model) -> Vec<Sub> {
        Vec::new()
    }

    fn migrate(_old: Value) -> Option<Self::Model> {
        None
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Event(Event),
    Child { id: String, body: Message },
    Started(String),
    Ended(String),
    Woke(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum To {
    Owner,
    Child(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Effect(Effect),
    Send { to: To, body: Message },
    Go(String),
}

impl From<Effect> for Cmd {
    fn from(effect: Effect) -> Self {
        Cmd::Effect(effect)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub title: String,
    pub listed: bool,
    pub ui: Option<Node>,
    pub blocks: Vec<Block>,
    pub presence: Option<Presence>,
    pub agents: Vec<Agent>,
    pub children: Vec<Child>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub id: BlockId,
    pub node: Node,
    pub growing: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Agent {
    pub id: AgentId,
    pub setup: Setup,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Child {
    pub id: String,
    pub plugin: String,
    pub place: Place,
    pub grants: Vec<Grant>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Place {
    #[default]
    None,
    Inline,
    Window,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Sub {
    Timer { tag: String, at: u64 },
    Watch(String),
    Clock { every: u64 },
}

pub fn child(id: &str) -> Node {
    child_beside(id, vec![])
}

pub fn child_beside(id: &str, beside: Vec<Node>) -> Node {
    Node::Session { key: local_key(id), beside }
}

fn local_key(id: &str) -> u64 {
    let hash = id.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3));
    hash | 1 << 63
}

pub struct Runtime<A: App> {
    model: Option<A::Model>,
    now: u64,
    title: String,
    listed: bool,
    ui: Option<Node>,
    blocks: Vec<Block>,
    presence: Option<Presence>,
    agents: BTreeSet<AgentId>,
    children: BTreeMap<String, u64>,
    granted: BTreeMap<String, Vec<Grant>>,
    presented: BTreeSet<String>,
    starting: VecDeque<Option<String>>,
    waiting: BTreeMap<String, Vec<Message>>,
    going: BTreeSet<String>,
    timers: BTreeMap<String, u64>,
    watching: BTreeSet<String>,
    clock: Option<(u64, u64)>,
    saved: Option<String>,
}

impl<A: App> Default for Runtime<A> {
    fn default() -> Self {
        Self {
            model: None,
            now: 0,
            title: String::new(),
            listed: false,
            ui: None,
            blocks: Vec::new(),
            presence: None,
            agents: BTreeSet::new(),
            children: BTreeMap::new(),
            granted: BTreeMap::new(),
            presented: BTreeSet::new(),
            starting: VecDeque::new(),
            waiting: BTreeMap::new(),
            going: BTreeSet::new(),
            timers: BTreeMap::new(),
            watching: BTreeSet::new(),
            clock: None,
            saved: None,
        }
    }
}

impl<A: App> Runtime<A> {
    pub fn model(&self) -> Option<&A::Model> {
        self.model.as_ref()
    }

    fn id_of(&self, key: u64) -> Option<String> {
        self.children.iter().find(|(_, had)| **had == key).map(|(id, _)| id.clone())
    }

    fn opened(&mut self, saved: Option<String>) -> Vec<Cmd> {
        let saved: Option<Value> = saved.and_then(|saved| serde_json::from_str(&saved).ok());
        let model = match saved {
            Some(mut saved) if saved.get("tau-sdk").is_some() => {
                if let Ok(children) = serde_json::from_value::<BTreeMap<String, u64>>(saved["children"].take()) {
                    self.children = children;
                }
                serde_json::from_value(saved["model"].take()).ok().or_else(|| A::migrate(saved["model"].take()))
            }
            Some(saved) => A::migrate(saved),
            None => None,
        };
        let (model, cmds) = A::init(Flags::default(), model);
        self.model = Some(model);
        cmds
    }

    fn translate(&mut self, event: Event, out: &mut Vec<Effect>) -> Option<Msg> {
        Some(match event {
            Event::Started(key) => match self.starting.pop_front().flatten() {
                Some(id) => {
                    self.children.insert(id.clone(), key);
                    for body in self.waiting.remove(&id).unwrap_or_default() {
                        out.push(Effect::Send { to: Peer::Child(key), body });
                    }
                    if self.going.remove(&id) {
                        self.go(&id, out);
                    }
                    Msg::Started(id)
                }
                None => Msg::Event(Event::Started(key)),
            },
            Event::Ended(key) => match self.id_of(key) {
                Some(id) => {
                    self.children.remove(&id);
                    self.granted.remove(&id);
                    self.presented.remove(&id);
                    Msg::Ended(id)
                }
                None => Msg::Event(Event::Ended(key)),
            },
            Event::Message { from: Peer::Child(key), body } => match self.id_of(key) {
                Some(id) => Msg::Child { id, body },
                None => Msg::Event(Event::Message { from: Peer::Child(key), body }),
            },
            Event::Woke(tag) if tag.starts_with(TAG) => return self.woke(&tag[TAG.len()..], out),
            event => Msg::Event(event),
        })
    }

    fn woke(&mut self, tag: &str, out: &mut Vec<Effect>) -> Option<Msg> {
        if let Some(rest) = tag.strip_prefix("timer:") {
            let (at, tag) = rest.split_once(':')?;
            let at: u64 = at.parse().ok()?;
            if self.timers.get(tag) == Some(&at) {
                self.timers.remove(tag);
                return Some(Msg::Woke(tag.to_string()));
            }
        } else if let Some(at) = tag.strip_prefix("clock:").and_then(|at| at.parse::<u64>().ok())
            && let Some((every, next)) = self.clock
            && next == at
        {
            out.push(Effect::Clock);
            let next = self.now + every;
            self.clock = Some((every, next));
            out.push(Effect::Wake { after: every, tag: format!("{TAG}clock:{next}") });
        }
        None
    }

    fn go(&mut self, id: &str, out: &mut Vec<Effect>) {
        match self.children.get(id) {
            Some(&key) => {
                out.push(Effect::Present(key));
                out.push(Effect::Send { to: Peer::Owner, body: Message::Go(Target::Open(key)) });
            }
            None => {
                self.going.insert(id.to_string());
            }
        }
    }

    fn apply(&mut self, cmds: Vec<Cmd>, out: &mut Vec<Effect>) {
        for cmd in cmds {
            match cmd {
                Cmd::Effect(effect) => {
                    if matches!(effect, Effect::Start(_)) {
                        self.starting.push_back(None);
                    }
                    out.push(effect);
                }
                Cmd::Send { to: To::Owner, body } => out.push(Effect::Send { to: Peer::Owner, body }),
                Cmd::Send { to: To::Child(id), body } => match self.children.get(&id) {
                    Some(&key) => out.push(Effect::Send { to: Peer::Child(key), body }),
                    None => self.waiting.entry(id).or_default().push(body),
                },
                Cmd::Go(id) => self.go(&id, out),
            }
        }
    }

    fn placed(&self, node: &Node) -> Node {
        let mut node = node.clone();
        self.place(&mut node);
        node
    }

    fn place(&self, node: &mut Node) {
        match node {
            Node::Session { key, beside } => {
                if let Some((_, &tau)) = self.children.iter().find(|(id, _)| local_key(id) == *key) {
                    *key = tau;
                }
                beside.iter_mut().for_each(|node| self.place(node));
            }
            Node::Row { children, .. } | Node::Column(children) | Node::Split(children) => children.iter_mut().for_each(|node| self.place(node)),
            Node::Frame(frame) => frame.children.iter_mut().for_each(|node| self.place(node)),
            Node::Over { under, over } => {
                self.place(under);
                self.place(over);
            }
            Node::Blocks { empty: Some(empty) } => self.place(empty),
            _ => {}
        }
    }

    fn reconcile(&mut self, out: &mut Vec<Effect>) {
        let Some(model) = &self.model else { return };
        let view = A::view(model);
        let subs = A::subscriptions(model);

        if !view.title.is_empty() && view.title != self.title {
            out.push(Effect::Describe(view.title.clone()));
            self.title = view.title.clone();
        }
        if view.listed && !self.listed {
            out.push(Effect::Listed);
            self.listed = true;
        }

        self.blocks(view.blocks, out);

        if let Some(ui) = &view.ui {
            let ui = self.placed(ui);
            if self.ui.as_ref() != Some(&ui) {
                out.push(Effect::Layout(ui.clone()));
                self.ui = Some(ui);
            }
        }

        if view.presence.is_some() && view.presence != self.presence {
            if let Some(presence) = &view.presence {
                out.push(Effect::Send { to: Peer::Owner, body: Message::Presence(presence.clone()) });
            }
            self.presence = view.presence.clone();
        }

        for agent in view.agents {
            if self.agents.insert(agent.id) {
                out.push(Effect::Agent(agent.id, tau_protocol::Command::Create(agent.setup)));
            }
        }

        self.children(view.children, out);
        self.subs(subs, out);

        if let Some(model) = &self.model {
            let saved = json!({ "tau-sdk": 1, "model": model, "children": self.children }).to_string();
            if self.saved.as_ref() != Some(&saved) {
                self.saved = Some(saved);
                out.push(Effect::Save);
            }
        }
    }

    fn blocks(&mut self, blocks: Vec<Block>, out: &mut Vec<Effect>) {
        let gone = self.blocks.iter().any(|old| !blocks.iter().any(|new| new.id == old.id));
        if gone {
            out.push(Effect::Clear);
            self.blocks.clear();
        }
        for block in &blocks {
            match self.blocks.iter().find(|old| old.id == block.id) {
                Some(old) if old == block => {}
                Some(Block { node: Node::Typst(was), growing, .. }) if *growing == block.growing && matches!(&block.node, Node::Typst(now) if now.len() > was.len() && now.starts_with(was.as_str())) => {
                    if let Node::Typst(now) = &block.node {
                        out.push(Effect::Append { block: block.id, text: now[was.len()..].to_string() });
                    }
                }
                _ => out.push(Effect::Show { block: block.id, node: block.node.clone(), growing: block.growing }),
            }
        }
        self.blocks = blocks;
    }

    fn children(&mut self, children: Vec<Child>, out: &mut Vec<Effect>) {
        let declared: BTreeSet<&str> = children.iter().map(|child| child.id.as_str()).collect();
        let gone: Vec<(String, u64)> = self.children.iter().filter(|(id, _)| !declared.contains(id.as_str())).map(|(id, key)| (id.clone(), *key)).collect();
        for (id, key) in gone {
            out.push(Effect::CloseSession(key));
            self.children.remove(&id);
            self.granted.remove(&id);
            self.presented.remove(&id);
        }
        for child in children {
            let Some(&key) = self.children.get(&child.id) else {
                if !self.starting.iter().any(|starting| starting.as_deref() == Some(child.id.as_str())) {
                    out.push(Effect::Start(Target::New(child.plugin.clone())));
                    self.starting.push_back(Some(child.id.clone()));
                }
                continue;
            };
            let had = self.granted.entry(child.id.clone()).or_default();
            for grant in child.grants.iter().filter(|grant| !had.contains(grant)) {
                out.push(Effect::Grant { to: key, grant: grant.clone() });
            }
            for grant in had.iter().filter(|grant| !child.grants.contains(grant)) {
                out.push(Effect::Revoke { to: key, grant: grant.clone() });
            }
            *had = child.grants.clone();
            if child.place == Place::Window && self.presented.insert(child.id.clone()) {
                out.push(Effect::Present(key));
            }
        }
    }

    fn subs(&mut self, subs: Vec<Sub>, out: &mut Vec<Effect>) {
        let mut timers = BTreeMap::new();
        let mut watching = BTreeSet::new();
        let mut clock = None;
        for sub in subs {
            match sub {
                Sub::Timer { tag, at } => {
                    timers.insert(tag, at);
                }
                Sub::Watch(path) => {
                    watching.insert(path);
                }
                Sub::Clock { every } => clock = Some(every.max(1)),
            }
        }
        for (tag, at) in &timers {
            if self.timers.get(tag) != Some(at) {
                out.push(Effect::Wake { after: at.saturating_sub(self.now), tag: format!("{TAG}timer:{at}:{tag}") });
            }
        }
        self.timers = timers;
        for path in watching.difference(&self.watching) {
            out.push(Effect::Watch(path.clone()));
        }
        for path in self.watching.difference(&watching) {
            out.push(Effect::Unwatch(path.clone()));
        }
        self.watching = watching;
        match (clock, self.clock) {
            (Some(every), Some((had, _))) if every == had => {}
            (Some(every), _) => {
                out.push(Effect::Clock);
                let next = self.now + every;
                self.clock = Some((every, next));
                out.push(Effect::Wake { after: every, tag: format!("{TAG}clock:{next}") });
            }
            (None, _) => self.clock = None,
        }
    }
}

impl<A: App> Plugin for Runtime<A> {
    fn name(&self) -> &str {
        A::NAME
    }

    fn handle(&mut self, event: Event, now: u64) -> Vec<Effect> {
        self.now = now;
        let mut out = vec![];
        let cmds = match event {
            Event::Opened { saved } => self.opened(saved),
            event => {
                let Some(msg) = self.translate(event, &mut out) else {
                    self.reconcile(&mut out);
                    return out;
                };
                let model = self.model.take().unwrap_or_default();
                let (model, cmds) = A::update(model, msg, now);
                self.model = Some(model);
                cmds
            }
        };
        self.apply(cmds, &mut out);
        self.reconcile(&mut out);
        out
    }

    fn save(&self) -> Option<String> {
        self.saved.clone()
    }
}

#[cfg(test)]
mod tests;
