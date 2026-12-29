use std::cell::RefCell;
use std::path::PathBuf;

use serde_json::Value;
use tau_protocol::{Cmd, Color, Flags, Msg, Node, Plugin, Step, View, div, text};

use super::wasm::{Resident, TIMED_OUT, fingerprint};

pub struct Sandboxed {
    name: String,
    file: PathBuf,
    check: Option<String>,
    instance: RefCell<Option<Result<Resident, String>>>,
    told: bool,
    skipped: Vec<String>,
    /// What it was started with, what it saved last in place of what it was given: to start it
    /// again from, if a call takes too long.
    flags: RefCell<Option<Flags>>,
    /// The calls to its commands it hasn't answered yet: started again, or failed, it can't.
    open: Vec<u64>,
}

impl Sandboxed {
    pub(super) fn new(name: String, file: PathBuf, check: Option<String>) -> Self {
        Self { name, file, check, instance: RefCell::default(), told: false, skipped: vec![], flags: RefCell::default(), open: vec![] }
    }

    fn start(&self) -> Result<Resident, String> {
        let wasm = std::fs::read(&self.file).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => format!("there's no {} (`script/plugin {}` builds it)", self.file.display(), self.name),
            _ => format!("can't read {}: {e}", self.file.display()),
        })?;
        if let Some(allowed) = &self.check
            && fingerprint(&wasm) != *allowed
        {
            return Err(format!(
                "{} has changed since it was allowed: reload it (⌘⇧P, Reload this session's plugin) to be asked about it",
                self.file.display()
            ));
        }
        Resident::open(&wasm)
    }

    fn call<R>(&self, call: impl FnOnce(&mut Resident) -> Result<R, String>) -> Option<R> {
        self.try_call(call).ok()
    }

    /// The call's answer; or, if it failed, whether it took too long.
    fn try_call<R>(&self, call: impl FnOnce(&mut Resident) -> Result<R, String>) -> Result<R, bool> {
        let mut instance = self.instance.borrow_mut();
        let instance = instance.get_or_insert_with(|| self.start());
        let result = call(instance.as_mut().map_err(|_| false)?);
        result.map_err(|why| {
            eprintln!("tau: plugin {}: {why}", self.name);
            let timed_out = why == TIMED_OUT;
            *instance = Err(why);
            timed_out
        })
    }

    /// It took too long: started anew from what it saved last, what's happened since lost.
    fn restart(&mut self, now: u64) -> Option<String> {
        let flags = serde_json::to_string(self.flags.borrow().as_ref()?).ok()?;
        eprintln!("tau: plugin {}: started again from what it saved last", self.name);
        *self.instance.borrow_mut() = None;
        self.call(|instance| instance.init(&flags, now))
    }

    /// Why it failed, if it has.
    fn why(&self) -> String {
        self.instance.borrow().as_ref().and_then(|i| i.as_ref().err()).cloned().unwrap_or_default()
    }

    /// What it is while it's failed: why, told once.
    fn broken(&mut self) -> Step {
        if std::mem::replace(&mut self.told, true) {
            return Step::default();
        }
        let why = self.why();
        let said = text(format!("The {} plugin failed: {why}. What was saved before is untouched.", self.name)).color(Color::Danger);
        let node = div().child(said).fill(Color::Failed).pad(12, 8).into();
        let view = View {
            ui: Some(div().grow().child(Node::Blocks { empty: None }).into()),
            blocks: vec![tau_protocol::Shown { id: 0, growing: false, node: Some(node) }],
            ..View::default()
        };
        Step { cmds: vec![], view: Some(view) }
    }

    /// What it answered: what of it tau can't read is skipped, and said so.
    fn read(&mut self, answered: &str) -> Step {
        let Ok(answer) = serde_json::from_str::<Answer>(answered) else {
            self.skipped.push(format!("skipped, tau can't read it: {}", cut(answered)));
            return Step::default();
        };
        let mut cmds = vec![];
        for cmd in answer.cmds {
            match serde_json::from_value::<Cmd>(cmd.clone()) {
                Ok(cmd) => cmds.push(cmd),
                Err(why) => self.skipped.push(format!("skipped, tau can't read it ({why}): {}", cut(&cmd.to_string()))),
            }
        }
        let view = match serde_json::from_value::<Option<View>>(answer.view) {
            Ok(view) => view,
            Err(why) => {
                self.skipped.push(format!("its view skipped, tau can't read it ({why})"));
                None
            }
        };
        Step { cmds, view }
    }
}

/// A [`Step`] as a plugin answers it, read a part at a time: what can be read of it is kept.
#[derive(serde::Deserialize)]
struct Answer {
    #[serde(default)]
    cmds: Vec<Value>,
    #[serde(default)]
    view: Value,
}

/// The call `cmd` answers last, if it does.
fn done_of(cmd: &Cmd) -> Option<u64> {
    match cmd {
        Cmd::Reply { call, part: tau_protocol::Part::Done(_) } => Some(*call),
        _ => None,
    }
}

fn cut(what: &str) -> String {
    match what.char_indices().nth(160) {
        Some((at, _)) => format!("{}…", &what[..at]),
        None => what.to_string(),
    }
}

impl Plugin for Sandboxed {
    fn name(&self) -> &str {
        &self.name
    }

    fn init(&mut self, flags: Flags, now: u64) -> Step {
        *self.flags.get_mut() = Some(flags.clone());
        let flags = serde_json::to_string(&flags).unwrap_or_default();
        match self.call(|instance| instance.init(&flags, now)) {
            Some(answered) => self.read(&answered),
            None => self.broken(),
        }
    }

    /// Started again (a call took too long) or failed, the calls to its commands it hadn't
    /// answered are answered with why.
    fn update(&mut self, msg: Msg, now: u64) -> Step {
        if let Msg::Used { call, .. } = msg {
            self.open.push(call);
        }
        let msg = serde_json::to_string(&msg).unwrap_or_default();
        let (answered, why) = match self.try_call(|instance| instance.update(&msg, now)) {
            Ok(answered) => (Some(answered), None),
            Err(true) => (self.restart(now), Some("it took too long, and was stopped".to_string())),
            Err(false) => (None, Some(format!("it crashed: {}", self.why()))),
        };
        let mut step = match answered {
            Some(answered) => self.read(&answered),
            None => self.broken(),
        };
        let answered: Vec<u64> = step.cmds.iter().filter_map(done_of).collect();
        self.open.retain(|call| !answered.contains(call));
        if let Some(why) = why {
            let unanswered = std::mem::take(&mut self.open);
            step.cmds.extend(unanswered.into_iter().map(|call| Cmd::Reply { call, part: tau_protocol::Part::Done(Err(why.as_str().into())) }));
        }
        step
    }

    fn skipped(&mut self) -> Vec<String> {
        std::mem::take(&mut self.skipped)
    }

    fn save(&self) -> Option<serde_json::Value> {
        let saved = self.call(Resident::save).flatten().and_then(|saved| serde_json::from_str(&saved).ok());
        if let Some(flags) = self.flags.borrow_mut().as_mut()
            && saved.is_some()
        {
            flags.saved = saved.clone();
        }
        saved
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tau_protocol::When;

    use super::*;
    use crate::plugins::Available;
    use crate::plugins::found::fits;

    /// Chat, as `script/plugin` builds it; the tests that need it say so if it isn't.
    fn chat() -> Vec<u8> {
        let built = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/wasm/chat/target/wasm32-unknown-unknown/release/chat.wasm");
        std::fs::read(&built).unwrap_or_else(|_| panic!("build chat first: script/plugin (it's {})", built.display()))
    }

    #[test]
    fn a_plugin_says_what_it_is_in_its_manifest() {
        let manifest = crate::plugins::manifest(&chat_file()).unwrap();
        assert_eq!((manifest.name.as_str(), manifest.protocol.as_str()), ("chat", tau_protocol::PROTOCOL));
        assert_eq!(manifest.entries.iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>(), ["New chat"]);
    }

    fn chat_file() -> PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/wasm/chat/target/wasm32-unknown-unknown/release/chat.wasm")
    }

    fn scratch(name: &str, wasm: &[u8]) -> (PathBuf, Available) {
        let dir = std::env::temp_dir().join(format!("tau-plugin-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("chat.wasm");
        std::fs::write(&file, wasm).unwrap();
        (dir, Available { name: "chat".into(), file, fingerprint: fingerprint(wasm) })
    }

    fn said(step: &Step) -> String {
        format!("{:?}", step.view)
    }

    #[test]
    fn a_plugin_built_for_another_tau_says_so_where_it_is_seen() {
        let (dir, plugin) = scratch("another", b"\0asm\x01\0\0\0");
        let mut inside = plugin.open();
        let first = inside.init(Flags::default(), 0);
        assert!(matches!(&first.view.as_ref().unwrap().ui, Some(Node::Div(laid)) if laid.children == [Node::Blocks { empty: None }]), "{first:?}");
        assert!(said(&first).contains("built for another version of tau: relaunch tau"));
        assert_eq!(inside.update(Msg::Closing, 0), Step::default(), "said once");
        assert!(!fits(&plugin.file));
        std::fs::write(&plugin.file, chat()).unwrap();
        assert!(fits(&plugin.file), "known again once it's changed");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn chat_in_the_sandbox_goes_on_with_what_was_saved() {
        let (dir, plugin) = scratch("chat", &chat());
        let mut inside = plugin.open();
        let saved =
            json!({ "usage": [10, 5], "items": [{ "user": "hi" }, { "reply": "*ho*" }], "title": null, "context": null, "mode": "auto", "reads_pass": false });
        let first = inside.init(Flags { saved: Some(saved), ..Flags::default() }, 7);
        let set_up = first.cmds.iter().filter(|cmd| matches!(cmd, Cmd::Use { command, .. } if command == "agent.setup")).count();
        let view = first.view.unwrap();
        assert_eq!((view.blocks.len(), set_up), (2, 1));
        let sent = inside.update(Msg::Entered { field: "prompt".into(), text: "go".into(), when: When::Next }, 7);
        let run = sent.cmds.iter().any(|cmd| matches!(cmd, Cmd::Use { command, input, .. } if command == "agent.run" && input["prompt"] == "go"));
        assert!(run, "{sent:?}");
        let blocks = sent.view.unwrap().blocks;
        assert_eq!(blocks.iter().map(|b| b.node.is_some()).collect::<Vec<_>>(), [false, false, true], "only what's new");
        let again = inside.save().unwrap();
        assert_eq!(again["items"].as_array().unwrap().len(), 3);
        assert_eq!(inside.name(), "chat");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn one_that_took_too_long_starts_again_from_what_it_saved_last() {
        let (dir, plugin) = scratch("restart", &chat());
        let mut inside = plugin.open();
        let saved =
            json!({ "usage": null, "items": [{ "user": "hi" }, { "reply": "ho" }], "title": null, "context": null, "mode": "auto", "reads_pass": false });
        inside.init(Flags { saved: Some(saved), ..Flags::default() }, 0);
        inside.update(Msg::Entered { field: "prompt".into(), text: "go".into(), when: When::Next }, 0);
        inside.save().unwrap();
        inside.update(Msg::Entered { field: "prompt".into(), text: "lost".into(), when: When::Next }, 0);
        let restarted = inside.restart(0).unwrap();
        let again = inside.read(&restarted);
        assert_eq!(again.view.unwrap().blocks.len(), 3, "as it was saved, what came after lost");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_plugin_that_fails_says_so_and_saves_nothing() {
        let (dir, plugin) = scratch("broken", b"not wasm");
        let mut broken = plugin.open();
        assert!(said(&broken.init(Flags::default(), 0)).contains("failed"));
        assert_eq!(broken.save(), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_plugin_runs_nothing_until_it_is_used_and_not_if_its_file_changed() {
        let (dir, mut plugin) = scratch("changed", &chat());
        plugin.name = "p".into();
        let mut opened = plugin.open();
        assert!(opened.instance.borrow().is_none(), "not started by being opened");
        std::fs::write(&plugin.file, b"something else").unwrap();
        assert!(said(&opened.init(Flags::default(), 0)).contains("has changed since"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_plugin_on_disk_is_known_as_one() {
        let (dir, plugin) = scratch("sessions", &chat());
        std::fs::copy(&plugin.file, dir.join("notes.wasm")).unwrap();
        let (found, problems) = crate::plugins::found(&dir);
        assert_eq!(found.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["chat", "notes"]);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(found[0].fingerprint, plugin.fingerprint);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
