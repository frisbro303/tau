//! What the inspector sees (`Grant::Inspect`): the tree of instances from the root, and the last
//! messages said in it, kept as they're sent.

use std::collections::VecDeque;
use std::sync::Mutex;

use tau_protocol::{Instance, Said};

use super::*;

/// How many messages are kept.
const KEPT: usize = 300;

static SAID: Mutex<VecDeque<Said>> = Mutex::new(VecDeque::new());

/// A message from instance `from` to `to`, kept.
pub(super) fn said(from: u64, to: u64, body: &Message) {
    let what = format!("{body:?}");
    let what = match what.char_indices().nth(160) {
        Some((cut, _)) => format!("{}…", &what[..cut]),
        None => what,
    };
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    said.push_back(Said { at: crate::nodes::now(), from, to, what });
    while said.len() > KEPT {
        said.pop_front();
    }
}

pub(super) fn noted(slot: u64, what: &str) {
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    said.push_back(Said { at: crate::nodes::now(), from: slot, to: slot, what: what.to_string() });
    while said.len() > KEPT {
        said.pop_front();
    }
}

impl Surface {
    /// The tree, from the root, and what's been said in it: `me`, which asked, is being changed,
    /// so it's read as it is, not looked up.
    pub(super) fn inspected(&self, me: gpui::EntityId, cx: &App) -> Event {
        let mut tree = vec![];
        match self.root_view(cx) {
            Some(root) => root.read(cx).listed_in(0, me, self, &mut tree, cx),
            None => self.listed_in(0, me, self, &mut tree, cx),
        }
        let said = SAID.lock().unwrap_or_else(|e| e.into_inner()).iter().cloned().collect();
        Event::Inspected { tree, said }
    }

    fn root_view(&self, cx: &App) -> Option<Entity<Surface>> {
        let mut up = self.owner.upgrade()?;
        while let Some(next) = up.read(cx).owner.upgrade() {
            up = next;
        }
        Some(up)
    }

    fn listed_in(&self, depth: u8, me: gpui::EntityId, mine: &Surface, tree: &mut Vec<Instance>, cx: &App) {
        tree.push(Instance {
            id: self.slot,
            depth,
            plugin: self.plugin.name().to_string(),
            description: self.description(),
            grants: self.grants.clone(),
            working: self.agents.working(),
            present: false,
        });
        for child in self.children.values().filter(|child| child.presented.is_none()) {
            let at = tree.len();
            match me == child.view.entity_id() {
                true => mine.listed_in(depth + 1, me, mine, tree, cx),
                false => child.view.read(cx).listed_in(depth + 1, me, mine, tree, cx),
            }
            tree[at].present = child.present || self.root;
        }
    }
}
