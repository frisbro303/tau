//! The tests' plugin: a session that shows nothing, and commands: `echo` says back its input,
//! `spin` never ends, `fail` panics, `open` opens a session of it.

use serde_json::json;
use tau_protocol::{Cmd, Command, Flags, Manifest, Msg, Skill, View};
use tau_sdk::{App, Started};

struct Probe;

fn tool(name: &str, description: &str, input: serde_json::Value) -> Command {
    Command { name: name.into(), description: description.into(), input, ..Command::default() }
}

impl App for Probe {
    type Saved = ();

    fn manifest() -> Manifest {
        Manifest {
            provides: vec![
                tool("echo", "Say the input back.", json!({ "type": "object", "properties": { "text": { "type": "string" } }, "required": ["text"] })),
                tool("spin", "Never end.", json!({ "type": "object" })),
                tool("fail", "Panic.", json!({ "type": "object" })),
                tool("open", "Open a session of it.", json!({ "type": "object" })),
            ],
            skills: vec![Skill { name: "probing".into(), description: "how to probe".into(), text: "Probe gently.".into() }],
            ..tau_sdk::manifest("probe")
        }
    }

    fn init(_: Started<()>) -> (Self, Vec<Cmd>) {
        (Probe, vec![])
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        let Msg::Used { call, command, input, .. } = msg else { return vec![] };
        match command.as_str() {
            "echo" => vec![tau_sdk::done(call, Ok(input["text"].clone()))],
            "spin" => {
                let mut n: u64 = 0;
                loop {
                    n = std::hint::black_box(n.wrapping_add(1));
                }
            }
            "fail" => panic!("the probe was asked to fail"),
            "open" => vec![Cmd::Start { plugin: "probe".into(), props: input, show: false }, tau_sdk::done(call, Ok("opened".into()))],
            _ => vec![],
        }
    }

    fn view(&self) -> View {
        View { title: "Probe".into(), ..View::default() }
    }
}

tau_sdk::app!(Probe);
