//! Making the world match how its plugin says it is: its title, what it shows, the instances it
//! owns, and its agents.

use tau_protocol::{Command, Shown};

use super::*;

impl Tree {
    pub(super) fn apply(&mut self, at: Id, view: tau_protocol::View) {
        let tau_protocol::View { title, listed, ui, blocks, presence, children, agents } = view;
        let Some(instance) = self.instances.get_mut(&at) else { return };
        (instance.title, instance.listed, instance.presence) = (title, listed, presence);
        self.show_blocks(at, blocks);
        self.own(at, children);
        self.set_up(at, agents);
        let ui = ui.unwrap_or_else(|| tau_protocol::div().grow().into());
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
        let fields_before = instance.blocks.iter().filter(|block| has_field(&block.node)).count();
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
        let fields_now = instance.blocks.iter().filter(|block| has_field(&block.node)).count();
        if !now.starts_with(&before) {
            self.out.push(Out::Reset(at));
        }
        if fields_before > 0 || fields_now > 0 {
            self.out.push(Out::Laid(at));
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
}

/// The child a layout shows: in the window's, the session shown.
pub fn shown_child(node: &Node) -> Option<String> {
    match node {
        Node::Child { id, .. } => Some(id.clone()),
        Node::Div(div) => div.children.iter().filter(|child| !matches!(child, Node::Div(over) if over.style.floats())).find_map(shown_child),
        _ => None,
    }
}

fn has_field(node: &Node) -> bool {
    match node {
        Node::Field { .. } | Node::Editor(_) => true,
        Node::Div(div) => div.children.iter().any(has_field),
        _ => false,
    }
}
