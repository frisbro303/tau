//! Making the world match how its plugin says it is: its title, what it shows, what it offers,
//! the instances it owns, its agents, and what it's subscribed to.

use std::sync::atomic::Ordering;

use tau_protocol::{Command, Shown, Sub};

use super::*;

impl Tree {
    pub(super) fn apply(&mut self, at: Id, view: tau_protocol::View) {
        let tau_protocol::View { title, listed, ui, blocks, presence, offers, children, agents, subs } = view;
        let Some(instance) = self.instances.get_mut(&at) else { return };
        (instance.title, instance.listed, instance.presence) = (title, listed, presence);
        if instance.offers != offers {
            instance.offers = offers.clone();
            if let Some((owner, name)) = instance.owner.clone() {
                self.queue.push_back((owner, Msg::Offered { child: name, tools: offers }));
            }
        }
        self.show_blocks(at, blocks);
        self.own(at, children);
        self.set_up(at, agents);
        self.subscribe(at, subs);
        let ui = ui.unwrap_or(Node::Column(vec![]));
        let Some(instance) = self.instances.get_mut(&at) else { return };
        if instance.ui.as_ref() != Some(&ui) {
            instance.ui = Some(ui);
            self.out.push(Out::Laid(at));
        }
        if at == self.root {
            let shown = self.instances[&at].ui.as_ref().and_then(shown_child).and_then(|name| self.child(at, &name));
            if let Some(shown) = shown.filter(|shown| self.shown != Some(*shown)) {
                self.shown = Some(shown);
                if let Some(session) = self.instances.get_mut(&shown) {
                    session.unseen = false;
                }
                self.out.push(Out::Shown(shown));
            }
        }
    }

    /// Its blocks, in order: each as it's told, or as it was if it isn't. Any taken away or
    /// moved, what's known of how tall they were goes.
    fn show_blocks(&mut self, at: Id, shown: Vec<Shown>) {
        let Some(instance) = self.instances.get_mut(&at) else { return };
        let before: Vec<BlockId> = instance.blocks.iter().map(|block| block.id).collect();
        let mut had: HashMap<BlockId, Block> = instance.blocks.drain(..).map(|block| (block.id, block)).collect();
        for Shown { id, growing, node } in shown {
            let block = match (had.remove(&id), node) {
                (_, Some(node)) => Block { id, node, growing },
                (Some(block), None) => Block { growing, ..block },
                (None, None) => continue,
            };
            instance.blocks.push(block);
        }
        let now: Vec<BlockId> = instance.blocks.iter().map(|block| block.id).collect();
        if !now.starts_with(&before) {
            self.out.push(Out::Reset(at));
        }
    }

    /// Its agents, each set up as it's declared: anew when that changes. One it no longer has
    /// is stopped.
    fn set_up(&mut self, at: Id, agents: Vec<Agent>) {
        let (models, tools) = (self.has(at, &Grant::Models), self.has(at, &Grant::Tools));
        let Some(instance) = self.instances.get_mut(&at) else { return };
        for agent in &agents {
            if instance.set_up.contains(agent) {
                continue;
            }
            let heard = match (models, tools || agent.setup.tools == Some(vec![])) {
                (true, true) => instance.agents.create(agent.id, agent.setup.clone()),
                (models, _) => Heard::Error(format!("It hasn't been given {}.", if models { "tau's tools" } else { "your models" })),
            };
            self.queue.push_back((at, Msg::Agent(agent.id, heard)));
        }
        for gone in instance.set_up.iter().filter(|had| !agents.iter().any(|agent| agent.id == had.id)) {
            instance.agents.command(gone.id, Command::Cancel);
        }
        instance.set_up = agents;
    }

    /// What it's subscribed to: the paths it watches, and how often it's told the time.
    fn subscribe(&mut self, at: Id, subs: Vec<Sub>) {
        let watched: Vec<String> = subs.iter().filter_map(|sub| if let Sub::Watch(path) = sub { Some(path.clone()) } else { None }).collect();
        let Some(instance) = self.instances.get_mut(&at) else { return };
        instance.watches.retain(|watch| watched.contains(&watch.path));
        let new: Vec<String> = watched.into_iter().filter(|path| !instance.watches.iter().any(|watch| watch.path == *path)).collect();
        for path in new {
            if let Some(failed) = self.watch(at, path) {
                self.queue.push_back((at, failed));
            }
        }
        let every = subs.iter().find_map(|sub| if let Sub::Clock { every } = sub { Some((*every).max(100)) } else { None });
        let Some(instance) = self.instances.get_mut(&at) else { return };
        if every == instance.clock {
            return;
        }
        instance.clock = every;
        let run = instance.clock_run.fetch_add(1, Ordering::Relaxed) + 1;
        let Some(every) = every else { return };
        self.queue.push_back((at, clock()));
        let (inbox, going) = (self.inbox.clone(), instance.clock_run.clone());
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(std::time::Duration::from_millis(every));
                if going.load(Ordering::Relaxed) != run || !inbox.send(Event::Tick(at, run)) {
                    break;
                }
            }
        });
    }
}

/// The child a layout shows: in the window's, the session shown.
pub fn shown_child(node: &Node) -> Option<String> {
    match node {
        Node::Child { id, .. } => Some(id.clone()),
        Node::Row { children, .. } | Node::Column(children) | Node::Split(children) => children.iter().find_map(shown_child),
        Node::Frame(frame) => frame.children.iter().find_map(shown_child),
        Node::Over { under, .. } => shown_child(under),
        _ => None,
    }
}
