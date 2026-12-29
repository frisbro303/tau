//! `typst`, a plugin built into tau: what Typst makes of a source: what's wrong in it, and what
//! would finish what's typed. A newer use by the same caller takes the place of one not yet
//! begun.

use serde_json::{Value, json};
use tau_protocol::calls::typst::{Check, Complete};
use tau_protocol::{Cmd, Error, ErrorKind, Flags, Manifest, Msg, View};
use tau_sdk::tasks::answer_call_blocking;
use tau_sdk::{App, command};

#[derive(Default)]
pub struct Typst;

impl App for Typst {
    fn manifest() -> Manifest {
        let provides = vec![command::<Check>(), command::<Complete>()];
        Manifest { about: "read your files from the folder a source is in, and fetch Typst's packages".into(), provides, ..tau_sdk::manifest("typst") }
    }

    fn init(_: Flags) -> (Self, Vec<Cmd>) {
        (Typst, vec![])
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        let Msg::Used { call, command, input, caller } = msg else { return vec![] };
        match command.as_str() {
            "check" => answer_call_blocking(call, input, move |check: Check, _| {
                let (send, found) = std::sync::mpsc::channel();
                tau_typeset::check(caller, check.source, root(&check.root), move |problems| drop(send.send(problems)));
                found.recv().map_err(|_| superseded())
            }),
            "complete" => answer_call_blocking(call, input, move |complete: Complete, _| {
                let (send, found) = std::sync::mpsc::channel();
                tau_typeset::complete(caller, complete.source, complete.at, root(&complete.root), move |offered| {
                    drop(send.send(offered.map_or(Value::Null, |(from, choices)| json!({ "from": from, "choices": choices }))));
                });
                found.recv().map_err(|_| superseded())
            }),
            other => return vec![tau_sdk::done(call, Err(Error::no_command("typst", other)))],
        }
        vec![]
    }

    fn view(&self) -> View {
        View::default()
    }
}

/// The folder a source is in, from home.
fn root(root: &Option<String>) -> Option<std::path::PathBuf> {
    root.as_deref().map(tau_config::home)
}

/// Why a use was given up on: a newer one by the same caller took its place before it began.
fn superseded() -> Error {
    Error::new(ErrorKind::Stopped, "a newer one took its place")
}
