//! What the inspector sees (`Grant::Inspect`): the tree of instances from the root, and the last
//! messages said in it, kept as they're sent.

use tau_protocol::{Instance as Listed, Message};

use super::*;

/// How many messages are kept.
const KEPT: usize = 300;

impl Tree {
    /// A message from instance `from` to `to`, kept.
    pub(super) fn said(&mut self, from: Id, to: Id, body: &Message) {
        let what = format!("{body:?}");
        let what = match what.char_indices().nth(160) {
            Some((cut, _)) => format!("{}…", &what[..cut]),
            None => what,
        };
        self.keep(Said { at: crate::now(), from, to, what });
    }

    pub(super) fn note(&mut self, at: Id, what: &str) {
        self.keep(Said { at: crate::now(), from: at, to: at, what: what.to_string() });
    }

    fn keep(&mut self, said: Said) {
        self.said.push_back(said);
        while self.said.len() > KEPT {
            self.said.pop_front();
        }
    }

    /// The tree, from the root, and what's been said in it.
    pub(super) fn inspected(&self) -> Msg {
        let mut tree = vec![];
        self.listed_in(self.root, 0, &mut tree);
        Msg::Inspected { tree, said: self.said.iter().cloned().collect() }
    }

    fn listed_in(&self, at: Id, depth: u8, tree: &mut Vec<Listed>) {
        let Some(instance) = self.instances.get(&at) else { return };
        tree.push(Listed {
            id: at,
            depth,
            plugin: instance.plugin().to_string(),
            description: instance.description(),
            grants: self.grants(at),
            working: instance.agents.working(),
            present: false,
        });
        for child in instance.children.values().filter(|child| child.presented.is_none()) {
            let there = tree.len();
            self.listed_in(child.id, depth + 1, tree);
            if let Some(listed) = tree.get_mut(there) {
                listed.present = child.present() || at == self.root;
            }
        }
    }
}
