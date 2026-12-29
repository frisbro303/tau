//! `typst`, a plugin built into tau: what Typst makes of a source: what's wrong in it, and what
//! would finish what's typed. A newer use by the same caller takes the place of one not yet
//! begun.

use serde_json::{Value, json};
use tau_protocol::{Cmd, Flags, Manifest, Msg, View};
use tau_sdk::outbox::Working;
use tau_sdk::{App, command};

#[derive(Default)]
pub struct Typst {
    working: Working,
}

impl App for Typst {
    fn manifest() -> Manifest {
        let root = json!({ "type": "string", "description": "The folder the source is in: what it imports and reads is from there" });
        let provides = vec![
            command(
                "check",
                "What's wrong in a Typst source: each problem's byte range, what it is, and whether it's an error.",
                json!({ "type": "object", "properties": { "source": { "type": "string" }, "root": root }, "required": ["source"] }),
            ),
            command(
                "complete",
                "What Typst offers to finish what's typed at the byte offset `at` in a source: each replaces `from` up to `at`. \
                 None, if it offers nothing there.",
                json!({ "type": "object", "properties": {
                    "source": { "type": "string" },
                    "at": { "type": "integer" },
                    "root": root
                }, "required": ["source", "at"] }),
            ),
        ];
        Manifest { about: "read your files from the folder a source is in, and fetch Typst's packages".into(), provides, ..tau_sdk::manifest("typst") }
    }

    fn init(_: Flags) -> (Self, Vec<Cmd>) {
        (Typst::default(), vec![])
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        match msg {
            Msg::Used { call, command, input, caller } => {
                self.working.start(call, move |_, _| made(caller, &command, &input));
                vec![]
            }
            Msg::Stopped(call) => {
                self.working.stop(call);
                vec![]
            }
            _ => vec![],
        }
    }

    fn view(&self) -> View {
        View::default()
    }
}

/// What Typst makes of the source a use of `command` gives, for `caller`.
fn made(caller: u64, command: &str, input: &Value) -> Result<Value, String> {
    let source = input["source"].as_str().ok_or("missing `source`")?.to_string();
    let root = input["root"].as_str().map(tau_config::home);
    let (send, found) = std::sync::mpsc::channel();
    match command {
        "check" => tau_typeset::check(caller, source, root, move |problems| drop(send.send(json!(problems)))),
        "complete" => {
            let at = input["at"].as_u64().ok_or("missing `at`")? as usize;
            tau_typeset::complete(caller, source, at, root, move |offered| {
                let offered = offered.map(|(from, choices)| json!({ "from": from, "choices": choices }));
                drop(send.send(offered.unwrap_or(Value::Null)));
            });
        }
        other => return Err(format!("there's no command `typst.{other}`")),
    }
    found.recv().map_err(|_| "a newer one took its place".to_string())
}
