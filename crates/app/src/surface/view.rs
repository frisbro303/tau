//! Making the world match how its plugin says it is: its title, what it shows, what it offers,
//! the instances it owns, its agents, and what it's subscribed to.

use std::collections::HashMap;

use tau_protocol::{Agent, Command, Shown, Sub};

use super::*;

impl Surface {
    /// What comes of it is told its plugin.
    pub(super) fn apply(&mut self, view: tau_protocol::View, window: &mut Window, cx: &mut Context<Self>) -> Vec<Msg> {
        let tau_protocol::View { title, listed, ui, blocks, presence, offers, children, agents, subs } = view;
        (self.title, self.listed, self.presence) = (title, listed, presence);
        if self.offers != offers {
            self.offers = offers.clone();
            cx.emit(SurfaceEvent::Offered(offers));
        }
        self.show_blocks(blocks);
        let mut msgs = self.own(children, window, cx);
        msgs.extend(self.set_up(agents));
        msgs.extend(self.subscribe(subs, window, cx));
        let ui = ui.unwrap_or(Node::Column(vec![]));
        if self.layout.as_ref() != Some(&ui) {
            self.lay_out(ui, window, cx);
        }
        if self.root
            && let Some(shown) = self.layout.as_ref().and_then(shown_child)
            && self.focused.as_deref() != Some(shown.as_str())
        {
            self.focus(&shown, window, cx);
        }
        msgs
    }

    /// Its blocks, in order: each as it's told, or as it was if it isn't. Any taken away or
    /// moved, what's known of how tall they were goes.
    fn show_blocks(&mut self, shown: Vec<Shown>) {
        let before: Vec<u64> = self.blocks.iter().map(|block| block.id).collect();
        let mut had: HashMap<u64, Block> = self.blocks.drain(..).map(|block| (block.id, block)).collect();
        for Shown { id, growing, node } in shown {
            let block = match (had.remove(&id), node) {
                (Some(block), Some(node)) => Block { node, growing, ..block },
                (Some(block), None) => Block { growing, ..block },
                (None, Some(node)) => Block { id, node, growing, slot: crate::nodes::next_slot() },
                (None, None) => continue,
            };
            self.blocks.push(block);
        }
        let now: Vec<u64> = self.blocks.iter().map(|block| block.id).collect();
        if !now.starts_with(&before) {
            self.transcript.reset();
            crate::pick::forget();
        }
    }

    /// Its agents, each set up as it's declared: anew when that changes. One it no longer
    /// has is stopped.
    fn set_up(&mut self, agents: Vec<Agent>) -> Vec<Msg> {
        let mut msgs = vec![];
        for agent in &agents {
            if self.set_up.contains(agent) {
                continue;
            }
            let heard = match (self.has(&Grant::Models), agent.setup.tools == Some(vec![]) || self.has(&Grant::Tools)) {
                (true, true) => self.agents.create(agent.id, agent.setup.clone()),
                (models, _) => Heard::Error(format!("It hasn't been given {}.", if models { "tau's tools" } else { "your models" })),
            };
            msgs.push(Msg::Agent(agent.id, heard));
        }
        for gone in self.set_up.iter().filter(|had| !agents.iter().any(|agent| agent.id == had.id)) {
            self.agents.command(gone.id, Command::Cancel);
        }
        self.set_up = agents;
        msgs
    }

    /// What it's subscribed to: the paths it watches, and how often it's told the time.
    fn subscribe(&mut self, subs: Vec<Sub>, window: &mut Window, cx: &mut Context<Self>) -> Vec<Msg> {
        let mut msgs = vec![];
        let watched: Vec<String> = subs.iter().filter_map(|sub| if let Sub::Watch(path) = sub { Some(path.clone()) } else { None }).collect();
        self.watches.retain(|watch| watched.contains(&watch.path));
        for path in watched {
            if !self.watches.iter().any(|watch| watch.path == path) {
                msgs.extend(self.watch(path, window, cx));
            }
        }
        let every = subs.iter().find_map(|sub| if let Sub::Clock { every } = sub { Some((*every).max(100)) } else { None });
        if every != self.clock {
            (self.clock, self.clocks) = (every, self.clocks + 1);
            if let Some(every) = every {
                msgs.push(clock());
                let run = self.clocks;
                cx.spawn_in(window, async move |this, cx| {
                    loop {
                        cx.background_executor().timer(Duration::from_millis(every)).await;
                        let going = this.update_in(cx, |this, window, cx| {
                            let going = this.clocks == run;
                            if going {
                                this.tell(clock(), window, cx);
                            }
                            going
                        });
                        if !matches!(going, Ok(true)) {
                            break;
                        }
                    }
                })
                .detach();
            }
        }
        msgs
    }
}

/// The child a layout shows: in the window's, the session shown.
pub(super) fn shown_child(node: &Node) -> Option<String> {
    match node {
        Node::Child { id, .. } => Some(id.clone()),
        Node::Row { children, .. } | Node::Column(children) | Node::Split(children) => children.iter().find_map(shown_child),
        Node::Frame(frame) => frame.children.iter().find_map(shown_child),
        Node::Over { under, .. } => shown_child(under),
        _ => None,
    }
}
