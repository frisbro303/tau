use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tau_protocol::{AgentId, BlockId, Command, Effect, Event, Grant, Message, Node, Open, Peer, Plugin, Presence, Setup, Target};

pub use tau_protocol as protocol;

const TAG: &str = "tau-sdk:";
const MARK: &str = "tau-sdk";
const CHILDREN: &str = "tau-sdk-children";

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

    fn keep(_model: &Self::Model) -> bool {
        true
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
    Close(String),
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
    pub optional: bool,
}

impl Child {
    pub fn new(id: impl Into<String>, plugin: impl Into<String>) -> Self {
        Child { id: id.into(), plugin: plugin.into(), place: Place::None, grants: Vec::new(), optional: false }
    }

    pub fn place(mut self, place: Place) -> Self {
        self.place = place;
        self
    }

    pub fn grants(mut self, grants: Vec<Grant>) -> Self {
        self.grants = grants;
        self
    }

    pub fn optional(mut self) -> Self {
        self.optional = true;
        self
    }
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

fn grown(was: &Node, now: &Node) -> Option<String> {
    match (was, now) {
        (Node::Typst(was), Node::Typst(now)) if now.len() > was.len() && now.starts_with(was.as_str()) => Some(now[was.len()..].to_string()),
        (Node::Frame(was), Node::Frame(now)) if was.children.len() == now.children.len() => {
            let mut grew = None;
            for (a, b) in was.children.iter().zip(&now.children) {
                if a == b {
                    continue;
                }
                if grew.is_some() {
                    return None;
                }
                grew = Some(grown(a, b)?);
            }
            let same = tau_protocol::Frame { children: vec![], ..was.clone() } == tau_protocol::Frame { children: vec![], ..now.clone() };
            if same { grew } else { None }
        }
        _ => None,
    }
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
    agents: BTreeMap<AgentId, Setup>,
    early: BTreeMap<AgentId, Vec<Command>>,
    children: BTreeMap<String, u64>,
    granted: BTreeMap<String, Vec<Grant>>,
    presented: BTreeSet<String>,
    starting: VecDeque<(Option<String>, String)>,
    optional: BTreeSet<String>,
    owned: Vec<Open>,
    adopting: bool,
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
            agents: BTreeMap::new(),
            early: BTreeMap::new(),
            children: BTreeMap::new(),
            granted: BTreeMap::new(),
            presented: BTreeSet::new(),
            starting: VecDeque::new(),
            optional: BTreeSet::new(),
            owned: Vec::new(),
            adopting: false,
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

    fn key_of(&self, id: &str) -> Option<u64> {
        self.children.get(id).copied().or_else(|| id.strip_prefix('#')?.parse().ok())
    }

    fn named(&self, key: u64) -> String {
        self.id_of(key).unwrap_or_else(|| format!("#{key}"))
    }

    fn opened(&mut self, saved: Option<String>) -> Vec<Cmd> {
        let saved: Option<Value> = saved.and_then(|saved| serde_json::from_str(&saved).ok());
        let model = saved.and_then(|mut saved| {
            if let Some(fields) = saved.as_object_mut()
                && fields.remove(MARK).is_some()
            {
                let children = fields.remove(CHILDREN).unwrap_or_default();
                self.children = serde_json::from_value(children).unwrap_or_default();
            }
            serde_json::from_value(saved.clone()).ok().or_else(|| A::migrate(saved))
        });
        let (model, cmds) = A::init(Flags::default(), model);
        self.model = Some(model);
        cmds
    }

    fn translate(&mut self, event: Event, out: &mut Vec<Effect>) -> Option<Msg> {
        Some(match event {
            Event::Open(owned) => {
                self.owned = owned.clone();
                Msg::Event(Event::Open(owned))
            }
            Event::Started(key) => match self.started(key) {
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
            Event::Ended(key) => {
                let id = self.named(key);
                self.owned.retain(|owned| owned.key != key);
                self.children.remove(&id);
                self.granted.remove(&id);
                self.presented.remove(&id);
                Msg::Ended(id)
            }
            Event::Message { from: Peer::Child(key), body } => Msg::Child { id: self.named(key), body },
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

    fn started(&mut self, key: u64) -> Option<String> {
        let plugin = self.owned.iter().find(|owned| owned.key == key).map(|owned| owned.plugin.clone());
        let at = match &plugin {
            Some(plugin) => self.starting.iter().position(|(_, wanted)| wanted == plugin),
            None => self.starting.iter().position(|(_, wanted)| !self.optional.contains(wanted)),
        }?;
        self.starting.remove(at)?.0
    }

    fn snapshot(&self) -> Option<String> {
        let model = self.model.as_ref().filter(|model| A::keep(model))?;
        let mut saved = serde_json::to_value(model).ok()?;
        match saved.as_object_mut() {
            Some(fields) => {
                fields.insert(MARK.into(), json!(1));
                fields.insert(CHILDREN.into(), json!(self.children));
            }
            None => saved = json!({ MARK: 1, CHILDREN: self.children, "model": saved }),
        }
        Some(saved.to_string())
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
                Cmd::Effect(Effect::Agent(id, Command::Create(setup))) => {
                    self.agents.insert(id, setup.clone());
                    out.push(Effect::Agent(id, Command::Create(setup)));
                }
                Cmd::Effect(Effect::Agent(id, command)) if !self.agents.contains_key(&id) => self.early.entry(id).or_default().push(command),
                Cmd::Effect(Effect::Save) => {
                    self.saved = self.snapshot();
                    if self.saved.is_some() {
                        out.push(Effect::Save);
                    }
                }
                Cmd::Effect(effect) => {
                    match &effect {
                        Effect::Start(Target::New(plugin)) => self.starting.push_back((None, plugin.clone())),
                        Effect::StartIfThere(plugin) => {
                            self.optional.insert(plugin.clone());
                            self.starting.push_back((None, plugin.clone()));
                        }
                        _ => {}
                    }
                    out.push(effect);
                }
                Cmd::Send { to: To::Owner, body } => out.push(Effect::Send { to: Peer::Owner, body }),
                Cmd::Close(id) => {
                    if let Some(key) = self.key_of(&id) {
                        out.push(Effect::CloseSession(key));
                        self.children.remove(&id);
                        self.granted.remove(&id);
                        self.presented.remove(&id);
                    }
                }
                Cmd::Send { to: To::Child(id), body } => match self.key_of(&id) {
                    Some(key) => out.push(Effect::Send { to: Peer::Child(key), body }),
                    None if self.optional.contains(&id) => {}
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

    fn agents(&mut self, agents: &[Agent], out: &mut Vec<Effect>) {
        for agent in agents {
            if self.agents.get(&agent.id) != Some(&agent.setup) {
                out.push(Effect::Agent(agent.id, Command::Create(agent.setup.clone())));
                self.agents.insert(agent.id, agent.setup.clone());
            }
            for command in self.early.remove(&agent.id).unwrap_or_default() {
                out.push(Effect::Agent(agent.id, command));
            }
        }
    }

    fn reconcile(&mut self, view: View, out: &mut Vec<Effect>) {
        let Some(model) = &self.model else { return };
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

        self.children(view.children, out);
        self.subs(subs, out);

        let saved = self.snapshot();
        if saved != self.saved {
            if saved.is_some() {
                out.push(Effect::Save);
            }
            self.saved = saved;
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
                Some(old) if old.growing == block.growing && let Some(more) = grown(&old.node, &block.node) => {
                    out.push(Effect::Append { block: block.id, text: more });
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
            if self.adopting
                && !self.children.contains_key(&child.id)
                && !self.starting.iter().any(|(starting, _)| starting.as_deref() == Some(child.id.as_str()))
                && let Some(adopted) = self.owned.iter().find(|owned| owned.plugin == child.plugin && !self.children.values().any(|key| *key == owned.key)).map(|owned| owned.key)
            {
                self.children.insert(child.id.clone(), adopted);
                for body in self.waiting.remove(&child.id).unwrap_or_default() {
                    out.push(Effect::Send { to: Peer::Child(adopted), body });
                }
            }
            let Some(&key) = self.children.get(&child.id) else {
                if !self.starting.iter().any(|(starting, _)| starting.as_deref() == Some(child.id.as_str())) {
                    if child.optional {
                        self.optional.insert(child.id.clone());
                        self.optional.insert(child.plugin.clone());
                        out.push(Effect::StartIfThere(child.plugin.clone()));
                    } else {
                        out.push(Effect::Start(Target::New(child.plugin.clone())));
                    }
                    self.starting.push_back((Some(child.id.clone()), child.plugin.clone()));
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
            Event::Opened { saved } => {
                self.adopting = true;
                self.opened(saved)
            }
            Event::Open(owned) if self.model.is_none() => {
                self.owned = owned;
                return out;
            }
            _ if self.model.is_none() => return out,
            event => {
                let Some(msg) = self.translate(event, &mut out) else {
                    if let Some(model) = &self.model {
                        let view = A::view(model);
                        self.reconcile(view, &mut out);
                    }
                    return out;
                };
                let Some(model) = self.model.take() else { return out };
                let (model, cmds) = A::update(model, msg, now);
                self.model = Some(model);
                cmds
            }
        };
        let Some(view) = self.model.as_ref().map(A::view) else { return out };
        self.agents(&view.agents, &mut out);
        self.apply(cmds, &mut out);
        self.reconcile(view, &mut out);
        self.adopting = false;
        out
    }

    fn save(&self) -> Option<String> {
        self.saved.clone()
    }
}

#[cfg(test)]
mod tests;
