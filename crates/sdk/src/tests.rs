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

/// An app with as many agents as it's been told to have.
#[derive(Default)]
struct Agents(u32);

impl App for Agents {
    fn manifest() -> Manifest {
        crate::manifest("agents")
    }

    fn init(_: Flags) -> (Self, Vec<Cmd>) {
        (Agents(1), vec![Cmd::Clock])
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        match msg {
            Msg::Pressed(n) => self.0 = n.parse().unwrap(),
            Msg::Agent(..) => self.0 = 9,
            _ => {}
        }
        vec![]
    }

    fn view(&self) -> View {
        View::default()
    }

    fn agents(&self) -> Vec<tau_protocol::Agent> {
        (0..self.0).map(|id| tau_protocol::Agent { id, setup: tau_protocol::Setup::default() }).collect()
    }
}

#[test]
fn its_agents_are_set_up_first_and_cancelled_when_gone_and_why_one_failed_is_its_error() {
    let mut runtime = Runtime::<Agents>::default();
    let first = runtime.init(Flags::default(), 0).cmds;
    let Cmd::Use { call, command, .. } = &first[0] else { panic!("{first:?}") };
    assert_eq!((command.as_str(), &first[1]), ("agent.setup", &Cmd::Clock), "before what the update asks for");
    let setting = *call;
    let fewer = runtime.update(Msg::Pressed("0".into()), 0).cmds;
    assert!(matches!(&fewer[..], [Cmd::Use { command, input, .. }] if command == "agent.cancel" && input["agent"] == 0), "{fewer:?}");
    assert!(runtime.update(Msg::Pressed("0".into()), 0).cmds.is_empty(), "as they were: nothing");
    runtime.update(Msg::Reply { call: setting, part: tau_protocol::Part::Done(Err("no".into())) }, 0);
    assert_eq!(runtime.app().unwrap().0, 9, "told why, as its agent's error");
}
