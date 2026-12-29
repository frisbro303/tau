//! Making the world match how its plugin says it is: its title, what it shows, the instances it
//! owns, and its agents.

use tau_protocol::Shown;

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

    /// Its agents, each set up as it's declared: anew when that changes, with the commands it
    /// may use and the skills there are. One it no longer has is stopped. Only a plugin that uses
    /// `agent.run` has agents.
    fn set_up(&mut self, at: Id, agents: Vec<Agent>) {
        let Some(instance) = self.instances.get_mut(&at) else { return };
        let had = std::mem::replace(&mut instance.set_up, agents.clone());
        if agents == had {
            return;
        }
        if !agents.is_empty() && !self.may(at, "agent.run") {
            let why = "It may not run agents: its plugin's manifest doesn't list `agent.run` in `uses`.";
            self.queue.extend(agents.iter().map(|agent| (at, Msg::Agent(agent.id, Heard::Error(why.into())))));
            return;
        }
        if !agents.is_empty() {
            self.open_agents(at);
        }
        for agent in agents.iter().filter(|agent| !had.contains(agent)) {
            let input = self.agent_setup(at, agent);
            self.tell_agents(at, "agent.setup", input);
        }
        for gone in had.iter().filter(|had| !agents.iter().any(|agent| agent.id == had.id)) {
            self.tell_agents(at, "agent.cancel", serde_json::json!({ "agent": gone.id }));
        }
    }

    /// How `agent` is set up: as it's declared, with the commands `at` may use (of those it
    /// names), but no agent's, and every skill there is.
    fn agent_setup(&self, at: Id, agent: &Agent) -> Value {
        let named = agent.setup.tools.as_deref();
        let tools: Vec<Value> = crate::commands::listed()
            .into_iter()
            .filter(|listed| !listed.name.starts_with("agent.") && self.may(at, &listed.name) && named.is_none_or(|named| named.contains(&listed.name)))
            .map(|listed| serde_json::json!({ "name": listed.name, "description": listed.command.description, "input": listed.command.input, "asks": listed.command.asks }))
            .collect();
        let skills = crate::plugins::loaded().skills.clone();
        serde_json::json!({ "agent": agent.id, "setup": agent.setup, "tools": tools, "skills": skills })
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
