//! Inspector: the tree of instances, from tau's manager down, each with its plugin, what it's
//! about, what it's been given, and whether it's working; and under it what they've said to
//! each other, the newest first, a run of the same kind between the same two counted as one.
//! It needs `Grant::Inspect`, which only looks; it looks again every second.

#[cfg(target_arch = "wasm32")]
mod guest;

use tau_protocol::{Effect, Event, Frame, Grant, Instance, Node, Plugin, Round, Said, Text, Tone};

/// How often it looks, in milliseconds.
const EVERY: u64 = 1000;
/// How many runs of messages it shows.
const SHOWN: usize = 80;

const TREE: u64 = 0;
const SAID: u64 = 1;

#[derive(Default)]
pub struct Inspector {
    shown: Vec<Option<Node>>,
}

impl Plugin for Inspector {
    fn name(&self) -> &str {
        "inspector"
    }

    fn save(&self) -> Option<String> {
        Some("{}".into())
    }

    fn handle(&mut self, event: Event, now: u64) -> Vec<Effect> {
        let mut out = vec![];
        match event {
            Event::Opened { .. } => {
                out.extend([Effect::Describe("Inspector".into()), Effect::Layout(layout()), Effect::Save]);
                look(&mut out);
            }
            Event::Woke(_) => look(&mut out),
            Event::Inspected { tree, said } => {
                self.show(TREE, tree_node(&tree), &mut out);
                self.show(SAID, said_node(&tree, &said, now), &mut out);
            }
            Event::Failed(why) => self.show(TREE, text(why, Tone::Danger), &mut out),
            _ => {}
        }
        out
    }
}

fn look(out: &mut Vec<Effect>) {
    out.extend([Effect::Inspect, Effect::Wake { after: EVERY, tag: "look".into() }]);
}

impl Inspector {
    fn show(&mut self, block: u64, node: Node, out: &mut Vec<Effect>) {
        let at = block as usize;
        if self.shown.len() <= at {
            self.shown.resize(at + 1, None);
        }
        if self.shown[at].as_ref() != Some(&node) {
            self.shown[at] = Some(node.clone());
            out.push(Effect::Show { block, node, growing: false });
        }
    }
}

fn layout() -> Node {
    let empty = text("Looking…".into(), Tone::Dim);
    let bar = Node::Frame(Frame {
        children: vec![Node::Row { children: vec![Node::Beside, Node::Space], gap: 12, center: true }],
        fill: Some(tau_protocol::Fill::Surface),
        pad: (16, 4),
        ..Frame::default()
    });
    Node::Column(vec![Node::Blocks { empty: Some(Box::new(empty)) }, bar])
}

fn text(text: String, tone: Tone) -> Node {
    Node::Text(Text { text, tone: Some(tone), small: true, ..Text::default() })
}

fn heading(said: &str) -> Node {
    Node::Text(Text { text: said.into(), bold: true, ..Text::default() })
}

fn tree_node(tree: &[Instance]) -> Node {
    let rows = tree.iter().map(|instance| {
        let indent = Node::Text(Text { width: Some(u16::from(instance.depth) * 16), ..Text::default() });
        let name = Node::Text(Text { text: format!("{} {}", instance.plugin, instance.id), bold: instance.depth <= 1, small: true, ..Text::default() });
        let about = Node::Text(Text { text: instance.description.clone(), tone: Some(Tone::Muted), small: true, grow: true, ..Text::default() });
        let mut children = vec![indent, name, about];
        if instance.present {
            children.push(text("shown".into(), Tone::Dim));
        }
        if instance.working {
            children.push(text("working".into(), Tone::Accent));
        }
        children.push(text(grants(&instance.grants), Tone::Dim));
        Node::Row { children, gap: 10, center: true }
    });
    Node::Frame(Frame { children: std::iter::once(heading("Instances")).chain(rows).collect(), pad: (16, 8), gap: 4, ..Frame::default() })
}

/// What it's been given, in short.
fn grants(grants: &[Grant]) -> String {
    if Grant::all().iter().all(|all| grants.contains(all)) {
        return "all".into();
    }
    if grants.is_empty() {
        return "nothing".into();
    }
    let short = grants.iter().map(|grant| match grant {
        Grant::Files(path) => format!("files {path}"),
        Grant::Pick => "pick".into(),
        Grant::Models => "models".into(),
        Grant::Tools => "tools".into(),
        Grant::Clipboard => "clipboard".into(),
        Grant::Window => "window".into(),
        Grant::Inspect => "inspect".into(),
    });
    short.collect::<Vec<_>>().join(", ")
}

/// A message's kind: what it says, to its second part (`Heard(Text`).
fn kind(what: &str) -> &str {
    let mut opened = 0;
    for (at, c) in what.char_indices() {
        if matches!(c, '(' | '{' | ' ') {
            opened += 1;
            if opened == 2 {
                return &what[..at];
            }
        }
    }
    what
}

/// Runs of messages, the newest first: the last of each run, and how many it had.
fn runs(said: &[Said]) -> Vec<(&Said, usize)> {
    let mut runs: Vec<(&Said, usize)> = vec![];
    for one in said {
        match runs.last_mut() {
            Some((last, count)) if last.from == one.from && last.to == one.to && kind(&last.what) == kind(&one.what) => (*last, *count) = (one, *count + 1),
            _ => runs.push((one, 1)),
        }
    }
    runs.reverse();
    runs
}

fn said_node(tree: &[Instance], said: &[Said], now: u64) -> Node {
    let name = |id: u64| tree.iter().find(|instance| instance.id == id).map_or(format!("gone {id}"), |instance| format!("{} {id}", instance.plugin));
    let rows = runs(said).into_iter().take(SHOWN).map(|(one, count)| {
        let ago = Node::Text(Text { text: ago(now.saturating_sub(one.at)), tone: Some(Tone::Dim), small: true, width: Some(64), ..Text::default() });
        let between = text(format!("{} → {}", name(one.from), name(one.to)), Tone::Accent);
        let what = Node::Text(Text { text: one.what.clone(), tone: Some(Tone::Muted), small: true, grow: true, ..Text::default() });
        let what = Node::Frame(Frame { children: vec![what], mono: true, ..Frame::default() });
        let mut children = vec![ago, between, what];
        if count > 1 {
            children.push(text(format!("×{count}"), Tone::Dim));
        }
        Node::Row { children, gap: 10, center: true }
    });
    let mut children: Vec<Node> = std::iter::once(heading("Messages")).chain(rows).collect();
    if said.is_empty() {
        children.push(text("Nothing's been said yet.".into(), Tone::Dim));
    }
    Node::Frame(Frame { children, pad: (16, 8), gap: 4, round: Round::None, ..Frame::default() })
}

fn ago(ms: u64) -> String {
    match ms / 1000 {
        0 => "now".into(),
        s @ 1..60 => format!("{s}s ago"),
        s @ 60..3600 => format!("{}m ago", s / 60),
        s => format!("{}h ago", s / 3600),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(at: u64, from: u64, to: u64, what: &str) -> Said {
        Said { at, from, to, what: what.into() }
    }

    #[test]
    fn it_looks_every_second_and_shows_only_what_changed() {
        let mut inspector = Inspector::default();
        let opened = inspector.handle(Event::Opened { saved: None }, 0);
        assert!(opened.contains(&Effect::Inspect) && opened.iter().any(|e| matches!(e, Effect::Wake { after: EVERY, .. })));
        assert!(inspector.handle(Event::Woke("look".into()), 0).contains(&Effect::Inspect));
        let tree = vec![Instance { id: 1, depth: 0, plugin: "manager".into(), description: String::new(), grants: Grant::all(), working: false, present: false }];
        let first = inspector.handle(Event::Inspected { tree: tree.clone(), said: vec![] }, 0);
        assert_eq!(first.iter().filter(|e| matches!(e, Effect::Show { .. })).count(), 2);
        assert!(inspector.handle(Event::Inspected { tree, said: vec![] }, 0).is_empty(), "the same: nothing anew");
    }

    #[test]
    fn a_run_of_the_same_kind_between_the_same_two_is_one() {
        let all = [
            said(0, 2, 3, "Command(Run(\"hi\"))"),
            said(1, 3, 2, "Heard(Text(\"He\"))"),
            said(2, 3, 2, "Heard(Text(\"llo\"))"),
            said(3, 3, 2, "Heard(Done { left: [] })"),
        ];
        let runs = runs(&all);
        let shown: Vec<(&str, usize)> = runs.iter().map(|(one, count)| (one.what.as_str(), *count)).collect();
        assert_eq!(shown, [("Heard(Done { left: [] })", 1), ("Heard(Text(\"llo\"))", 2), ("Command(Run(\"hi\"))", 1)]);
        assert_eq!(grants(&[Grant::Models, Grant::Tools]), "models, tools");
        assert_eq!(grants(&Grant::all()), "all");
    }
}
