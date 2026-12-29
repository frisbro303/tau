//! `typst`: what Typst makes of a source: what's wrong in it, and what would finish what's typed.
//! A newer use of one by the same instance takes the place of one not yet begun.

use serde_json::{Value, json};
use tau_protocol::Command;

use crate::{Call, Native, command, string};

pub struct Typst;

impl Native for Typst {
    fn name(&self) -> &'static str {
        "typst"
    }

    fn can(&self) -> &'static str {
        "read your files from the folder a source is in, and fetch Typst's packages"
    }

    fn provides(&self) -> Vec<Command> {
        let root = json!({ "type": "string", "description": "The folder the source is in: what it imports and reads is from there" });
        vec![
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
        ]
    }

    fn call(&self, call: Call) -> Result<Value, String> {
        let source = string(&call.input, "source")?.to_string();
        let root = call.input["root"].as_str().map(|root| tau_config::home(root));
        let (send, found) = std::sync::mpsc::channel();
        match call.command {
            "check" => tau_typeset::check(call.caller, source, root, move |problems| drop(send.send(json!(problems)))),
            "complete" => {
                let at = call.input["at"].as_u64().ok_or("missing `at`")? as usize;
                tau_typeset::complete(call.caller, source, at, root, move |offered| {
                    let offered = offered.map(|(from, choices)| json!({ "from": from, "choices": choices }));
                    drop(send.send(offered.unwrap_or(Value::Null)));
                });
            }
            other => return Err(format!("there's no command `typst.{other}`")),
        }
        found.recv().map_err(|_| "a newer one took its place".to_string())
    }
}
