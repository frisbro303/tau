use tau_protocol::{Text, View};

use super::*;

#[derive(Default)]
struct Notes {
    said: Vec<String>,
}

impl App for Notes {
    fn manifest() -> Manifest {
        manifest("notes")
    }

    fn init(flags: Flags) -> (Self, Vec<Cmd>) {
        let said = flags.saved.map(|saved| saved.lines().map(String::from).collect()).unwrap_or_default();
        (Notes { said }, vec![])
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        if let Msg::Entered { text, .. } = msg {
            self.said.push(text);
            return vec![Cmd::Save];
        }
        vec![]
    }

    fn view(&self) -> View {
        let text = |said: &String| Node::Text(Text { text: said.clone(), ..Text::default() });
        View {
            title: format!("{} notes", self.said.len()),
            blocks: self.said.iter().enumerate().map(|(at, said)| block(at as u64, text(said), false)).collect(),
            ..View::default()
        }
    }

    fn save(&self) -> Option<String> {
        (!self.said.is_empty()).then(|| self.said.join("\n"))
    }
}

fn entered(text: &str) -> Msg {
    Msg::Entered { field: "note".into(), text: text.into(), when: tau_protocol::When::Next }
}

fn told(step: &Step) -> Vec<(u64, bool)> {
    step.view.as_ref().unwrap().blocks.iter().map(|shown| (shown.id, shown.node.is_some())).collect()
}

#[test]
fn blocks_are_told_whole_only_when_they_change() {
    let mut runtime = Runtime::<Notes>::default();
    assert_eq!(runtime.name(), "notes");
    let first = runtime.init(Flags { saved: Some("a\nb".into()), ..Flags::default() }, 0);
    assert_eq!(told(&first), [(0, true), (1, true)]);
    let more = runtime.update(entered("c"), 0);
    assert_eq!(more.cmds, [Cmd::Save]);
    assert_eq!(told(&more), [(0, false), (1, false), (2, true)], "only the new one's node");
    assert_eq!(more.view.unwrap().title, "3 notes");
    assert_eq!(runtime.save().as_deref(), Some("a\nb\nc"));
    let again = runtime.init(Flags { saved: runtime.save(), ..Flags::default() }, 0);
    assert_eq!(told(&again), [(0, true), (1, true), (2, true)], "started anew, all of it");
}
