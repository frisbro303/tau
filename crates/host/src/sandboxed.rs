use std::cell::RefCell;
use std::path::PathBuf;

use crate::plugins::Resident;
use serde_json::{Value, json};
use tau_protocol::{Cmd, Color, Flags, Manifest, Msg, Node, Plugin, Step, View, div, text};

#[derive(Clone, Debug, PartialEq)]
pub struct Available {
    pub name: String,
    pub file: PathBuf,
    pub fingerprint: String,
}

impl Available {
    /// Tau's own are always allowed.
    pub fn allowed(&self) -> bool {
        let allowed = &allowed()[&self.name];
        self.ours() || *allowed == *self.fingerprint || allowed.as_str() == Some(&always(&self.file))
    }

    /// Whatever its file holds runs, not only the build that was allowed.
    fn trusted(&self) -> bool {
        self.ours() || allowed()[&self.name].as_str() == Some(&always(&self.file))
    }

    /// Let it run: this build of it, or (`always_`) whatever its file holds.
    pub fn allow(&self, always_: bool) -> Result<(), String> {
        if self.ours() {
            return Ok(());
        }
        let file = allowed_file().ok_or("there's no home to keep it in")?;
        let mut all = allowed();
        all[&self.name] = if always_ { json!(always(&self.file)) } else { json!(self.fingerprint) };
        let new = file.with_extension("new");
        std::fs::write(&new, all.to_string()).and_then(|()| std::fs::rename(&new, &file)).map_err(|e| e.to_string())
    }

    fn ours(&self) -> bool {
        SHIPPED.contains(&self.name.as_str())
    }

    pub fn open(&self) -> Sandboxed {
        let check = (!self.trusted()).then(|| self.fingerprint.clone());
        Sandboxed { name: self.name.clone(), file: self.file.clone(), check, instance: RefCell::default(), told: false, skipped: vec![], flags: RefCell::default() }
    }

    /// What it says it is: read once from each build, and only once it's allowed.
    pub fn manifest(&self) -> Option<Manifest> {
        static KNOWN: std::sync::Mutex<Vec<(String, Option<Manifest>)>> = std::sync::Mutex::new(Vec::new());
        if !self.allowed() {
            return None;
        }
        let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        if !known.iter().any(|(fingerprint, _)| *fingerprint == self.fingerprint) {
            known.push((self.fingerprint.clone(), crate::plugins::manifest(&self.file)));
        }
        known.iter().find(|(fingerprint, _)| *fingerprint == self.fingerprint).and_then(|(_, manifest)| manifest.clone())
    }
}

fn always(file: &std::path::Path) -> String {
    format!("always:{}", file.display())
}

/// Tau's own, always allowed: those in `plugins/core`, which `Tau.app` ships.
pub const SHIPPED: [&str; 5] = ["chat", "editor", "learn", "planner", "review"];

/// Plugins tau ships under another name now: their saved sessions open in it.
const RENAMED: [(&str, &str); 2] = [("sezai", "editor"), ("today", "planner")];

/// The plugins there are, as their files are now: the user's, in `~/.tau/plugins/`, and
/// those tau ships, where the user has none of their own.
pub fn available() -> Vec<Available> {
    let home = std::env::home_dir().map(|home| home.join(".tau/plugins"));
    let mut all: Vec<Available> = home.map(|dir| crate::plugins::found(&dir).0).unwrap_or_default();
    for name in SHIPPED {
        if !all.iter().any(|plugin| plugin.name == name)
            && let Some(file) = shipped(name)
        {
            let fingerprint = std::fs::read(&file).map(|wasm| crate::plugins::fingerprint(&wasm)).unwrap_or_default();
            all.push(Available { name: name.into(), file, fingerprint });
        }
    }
    all
}

/// A plugin as tau ships it: in the app, or as it's built where tau was (`plugins/*/<name>`),
/// whichever's newer, so a plugin rebuilt is taken up without bundling tau again.
fn shipped(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().and_then(|e| e.canonicalize()).ok()?;
    let bundled = exe.parent()?.parent()?.join(format!("Resources/plugins/{name}.wasm"));
    let plugins = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
    let built = ["core", "extended"].map(|kind| plugins.join(format!("{kind}/{name}/target/wasm32-unknown-unknown/release/{name}.wasm")));
    let made = |file: &PathBuf| std::fs::metadata(file).and_then(|m| m.modified()).ok();
    let mut both: Vec<PathBuf> = std::iter::once(bundled).chain(built).filter(|file| file.is_file()).collect();
    both.sort_by_key(|file| std::cmp::Reverse(made(file)));
    both.iter().find(|file| fits(file)).or(both.first()).cloned()
}

fn fits(file: &PathBuf) -> bool {
    static FITS: std::sync::Mutex<Vec<(PathBuf, Option<std::time::SystemTime>, bool)>> = std::sync::Mutex::new(Vec::new());
    let made = std::fs::metadata(file).and_then(|m| m.modified()).ok();
    let mut known = FITS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((.., fits)) = known.iter().find(|(had, when, _)| had == file && *when == made) {
        return *fits;
    }
    let fits = std::fs::read(file).is_ok_and(|wasm| crate::plugins::Resident::fits(&wasm));
    known.retain(|(had, ..)| had != file);
    known.push((file.clone(), made, fits));
    fits
}

/// The plugins' commands; one not run before, to start, so it's asked about.
pub fn commands() -> Vec<tau_protocol::Offered> {
    let mut all = vec![];
    for plugin in available() {
        match plugin.manifest() {
            Some(manifest) => all.extend(manifest.commands.into_iter().map(|entry| tau_protocol::Offered {
                plugin: plugin.name.clone(),
                id: entry.id,
                name: entry.name,
                about: entry.about,
                keys: entry.keys,
                one: entry.one || entry.background,
                saved: None,
                background: entry.background,
            })),
            None if !plugin.allowed() => all.push(tau_protocol::Offered {
                plugin: plugin.name.clone(),
                id: String::new(),
                name: format!("New {}", plugin.name),
                about: "not run before".into(),
                keys: None,
                one: false,
                saved: None,
                background: false,
            }),
            None => {}
        }
    }
    all
}

/// One of tau's own, `name`. If there's none, opening it says so.
pub fn ours(name: &str) -> Available {
    named(name).unwrap_or_else(|| Available {
        name: name.into(),
        file: std::env::home_dir().unwrap_or_default().join(format!(".tau/plugins/{name}.wasm")),
        fingerprint: String::new(),
    })
}

/// Chat, the session new sessions are.
pub fn chat() -> Available {
    ours("chat")
}

/// What plugin `name` is called now.
pub fn renamed(name: &str) -> &str {
    RENAMED.iter().find(|(old, _)| *old == name).map_or(name, |(_, new)| *new)
}

pub fn named(name: &str) -> Option<Available> {
    let name = renamed(name);
    available().into_iter().find(|plugin| plugin.name == name)
}

fn allowed_file() -> Option<PathBuf> {
    std::env::home_dir().map(|home| home.join(".tau/allowed.json"))
}

fn allowed() -> Value {
    let read = allowed_file().and_then(|file| std::fs::read_to_string(file).ok()).and_then(|text| serde_json::from_str(&text).ok());
    read.filter(Value::is_object).unwrap_or_else(|| json!({}))
}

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
}

impl Sandboxed {
    fn start(&self) -> Result<Resident, String> {
        let wasm = std::fs::read(&self.file).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => format!("there's no {} (`script/plugin {}` builds it)", self.file.display(), self.name),
            _ => format!("can't read {}: {e}", self.file.display()),
        })?;
        if let Some(fingerprint) = &self.check
            && crate::plugins::fingerprint(&wasm) != *fingerprint
        {
            return Err(format!("{} has changed since it was allowed: reload it (⌘⇧P, Reload this session's plugin) to be asked about it", self.file.display()));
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
            let timed_out = why == crate::plugins::TIMED_OUT;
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

    /// What it is while it's failed: why, told once.
    fn broken(&mut self) -> Step {
        if std::mem::replace(&mut self.told, true) {
            return Step::default();
        }
        let why = self.instance.borrow().as_ref().and_then(|i| i.as_ref().err()).cloned().unwrap_or_default();
        let said = text(format!("The {} plugin failed: {why}. What was saved before is untouched.", self.name)).color(Color::Danger);
        let node = div().child(said).fill(Color::Failed).pad(12, 8).into();
        let view = View { ui: Some(div().grow().child(Node::Blocks { empty: None }).into()), blocks: vec![tau_protocol::Shown { id: 0, growing: false, node: Some(node) }], ..View::default() };
        Step { cmds: vec![], view: Some(view) }
    }

    /// What it answered: what of it tau can't read is skipped, and said so.
    fn read(&mut self, answered: &str) -> Step {
        let Ok(answer) = serde_json::from_str::<Value>(answered) else {
            self.skipped.push(format!("skipped, tau can't read it: {}", cut(answered)));
            return Step::default();
        };
        let mut cmds = vec![];
        for cmd in answer["cmds"].as_array().into_iter().flatten() {
            match serde_json::from_value::<Cmd>(cmd.clone()) {
                Ok(cmd) => cmds.push(cmd),
                Err(why) => self.skipped.push(format!("skipped, tau can't read it ({why}): {}", cut(&cmd.to_string()))),
            }
        }
        let view = match serde_json::from_value::<Option<View>>(answer["view"].clone()) {
            Ok(view) => view,
            Err(why) => {
                self.skipped.push(format!("its view skipped, tau can't read it ({why})"));
                None
            }
        };
        Step { cmds, view }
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

    fn update(&mut self, msg: Msg, now: u64) -> Step {
        let msg = serde_json::to_string(&msg).unwrap_or_default();
        let answered = match self.try_call(|instance| instance.update(&msg, now)) {
            Ok(answered) => Some(answered),
            Err(true) => self.restart(now),
            Err(false) => None,
        };
        match answered {
            Some(answered) => self.read(&answered),
            None => self.broken(),
        }
    }

    fn skipped(&mut self) -> Vec<String> {
        std::mem::take(&mut self.skipped)
    }

    fn save(&self) -> Option<String> {
        let saved = self.call(Resident::save).flatten();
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

    /// Chat, as `script/plugin` builds it; the tests that need it say so if it isn't.
    fn chat() -> Vec<u8> {
        let built = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/core/chat/target/wasm32-unknown-unknown/release/chat.wasm");
        std::fs::read(&built).unwrap_or_else(|_| panic!("build chat first: script/plugin (it's {})", built.display()))
    }

    #[test]
    fn a_plugin_says_what_it_is_in_its_manifest() {
        let manifest = crate::plugins::manifest(&chat_file()).unwrap();
        assert_eq!((manifest.name.as_str(), manifest.protocol.as_str()), ("chat", tau_protocol::PROTOCOL));
        assert_eq!(manifest.commands.iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>(), ["New chat"]);
    }

    fn chat_file() -> PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/core/chat/target/wasm32-unknown-unknown/release/chat.wasm")
    }

    fn scratch(name: &str, wasm: &[u8]) -> (PathBuf, Available) {
        let dir = std::env::temp_dir().join(format!("tau-plugin-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("chat.wasm");
        std::fs::write(&file, wasm).unwrap();
        (dir, Available { name: "chat".into(), file, fingerprint: crate::plugins::fingerprint(wasm) })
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
        let saved = json!({ "usage": [10, 5], "items": [{ "user": "hi" }, { "assistant": "*ho*" }] });
        let grants = vec![tau_protocol::Grant::Models, tau_protocol::Grant::Tools];
        let first = inside.init(Flags { saved: Some(saved.to_string()), grants, ..Flags::default() }, 7);
        let view = first.view.unwrap();
        assert_eq!((view.blocks.len(), view.agents.len()), (2, 1));
        let sent = inside.update(Msg::Entered { field: "prompt".into(), text: "go".into(), when: When::Next }, 7);
        assert!(sent.cmds.contains(&Cmd::Agent(tau_protocol::MAIN, tau_protocol::Command::Run("go".into()))), "{sent:?}");
        let blocks = sent.view.unwrap().blocks;
        assert_eq!(blocks.iter().map(|b| b.node.is_some()).collect::<Vec<_>>(), [false, false, true], "only what's new");
        let again: serde_json::Value = serde_json::from_str(&inside.save().unwrap()).unwrap();
        assert_eq!(again["items"].as_array().unwrap().len(), 3);
        assert_eq!(inside.name(), "chat");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn one_that_took_too_long_starts_again_from_what_it_saved_last() {
        let (dir, plugin) = scratch("restart", &chat());
        let mut inside = plugin.open();
        let saved = json!({ "items": [{ "user": "hi" }, { "assistant": "ho" }] });
        inside.init(Flags { saved: Some(saved.to_string()), ..Flags::default() }, 0);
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
