use std::cell::RefCell;
use std::path::PathBuf;

use crate::plugins::Resident;
use serde_json::{Value, json};
use tau_protocol::{Command, Effect, Event, Fill, Frame, Heard, Key, MAIN, Node, Plugin, Text, Tone};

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
        Sandboxed { name: self.name.clone(), file: self.file.clone(), check, instance: RefCell::default(), told: false, skipped: vec![] }
    }
}

fn always(file: &std::path::Path) -> String {
    format!("always:{}", file.display())
}

/// Tau's own, always allowed: those in `plugins/core`, which `Tau.app` ships (chat, and what it
/// owns: its agent, and the sezais its agent opens), and those in
/// `plugins/extended` it doesn't, found only where they're built.
pub const SHIPPED: [&str; 5] = ["chat", "agent", "mistakes", "sezai", "inspector"];
/// Tau's own that other instances start (chat does), not the user.
pub const GIVEN: [&str; 3] = ["agent", "mistakes", "sezai"];

/// The session plugins there are, as their files are now: the user's, in `~/.tau/plugins/`, and
/// those tau ships, where the user has none of their own.
pub fn available() -> Vec<Available> {
    let mut all: Vec<Available> = crate::plugins::sessions();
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

pub fn openers() -> Vec<tau_protocol::Opener> {
    static KNOWN: std::sync::Mutex<Vec<(String, Vec<tau_protocol::Opener>)>> = std::sync::Mutex::new(Vec::new());
    let mut all = vec![];
    for plugin in available().into_iter().filter(Available::allowed) {
        let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        if !known.iter().any(|(fingerprint, _)| *fingerprint == plugin.fingerprint) {
            let openers = crate::plugins::openers(&plugin.file)
                .into_iter()
                .filter(|opener| serde_json::from_str::<Value>(&opener.input_schema).is_ok_and(|schema| schema["type"] == "object"))
                .map(|opener| tau_protocol::Opener {
                    plugin: plugin.name.clone(),
                    tool: tau_protocol::Tool { name: opener.name, description: opener.description, schema: opener.input_schema },
                    file: opener.file,
                    models: opener.models,
                })
                .collect();
            known.push((plugin.fingerprint.clone(), openers));
        }
        all.extend(known.iter().find(|(fingerprint, _)| *fingerprint == plugin.fingerprint).map(|(_, openers)| openers.clone()).unwrap_or_default());
    }
    all
}

pub fn commands() -> Vec<tau_protocol::Offered> {
    static KNOWN: std::sync::Mutex<Vec<(String, Option<Vec<crate::plugins::Command>>)>> = std::sync::Mutex::new(Vec::new());
    let mut all = vec![];
    for plugin in available().into_iter().filter(|plugin| !GIVEN.contains(&plugin.name.as_str())) {
        let declared = if plugin.allowed() {
            let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
            if !known.iter().any(|(fingerprint, _)| *fingerprint == plugin.fingerprint) {
                known.push((plugin.fingerprint.clone(), crate::plugins::commands(&plugin.file)));
            }
            known.iter().find(|(fingerprint, _)| *fingerprint == plugin.fingerprint).and_then(|(_, commands)| commands.clone())
        } else {
            None
        };
        match declared {
            Some(commands) => all.extend(commands.into_iter().map(|command| tau_protocol::Offered {
                plugin: plugin.name.clone(),
                id: command.id,
                name: command.name,
                about: command.about,
                keys: command.keys,
            })),
            None => all.push(tau_protocol::Offered {
                plugin: plugin.name.clone(),
                id: String::new(),
                name: format!("New {}", plugin.name),
                about: if plugin.allowed() { String::new() } else { "not run before".into() },
                keys: None,
            }),
        }
    }
    all
}

pub fn command(plugin: &str, id: &str, sessions: &[tau_protocol::Listed]) -> Result<Vec<tau_protocol::Message>, String> {
    let new = || vec![tau_protocol::Message::Go(tau_protocol::Target::New(plugin.into()))];
    let Some(available) = named(plugin) else { return Err(format!("there's no plugin {plugin}")) };
    if id.is_empty() || !available.allowed() {
        return Ok(new());
    }
    let sessions = serde_json::to_string(sessions).map_err(|e| e.to_string())?;
    match crate::plugins::command(&available.file, id, &sessions)? {
        Some(said) => serde_json::from_str(&said).map_err(|e| format!("{plugin} said what tau can't read: {e}")),
        None => Ok(new()),
    }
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

pub fn named(name: &str) -> Option<Available> {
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
        let mut instance = self.instance.borrow_mut();
        let instance = instance.get_or_insert_with(|| self.start());
        let result = call(instance.as_mut().ok()?);
        match result {
            Ok(result) => Some(result),
            Err(why) => {
                eprintln!("tau: plugin {}: {why}", self.name);
                *instance = Err(why);
                None
            }
        }
    }

    fn broken(&mut self, event: &Event) -> Vec<Effect> {
        let mut out = vec![];
        if !std::mem::replace(&mut self.told, true) {
            let why = self.instance.borrow().as_ref().and_then(|i| i.as_ref().err()).cloned().unwrap_or_default();
            let text = format!("The {} plugin failed: {why}. What was saved before is untouched.", self.name);
            let said = Node::Text(Text { text, tone: Some(Tone::Danger), ..Text::default() });
            let node = Node::Frame(Frame { children: vec![said], fill: Some(Fill::Failure), pad: (12, 8), ..Frame::default() });
            out.push(Effect::Layout(Node::Column(vec![Node::Blocks { empty: None }])));
            out.push(Effect::Show { block: u64::MAX, node, growing: false });
            out.push(Effect::Agent(MAIN, Command::Cancel));
        }
        match event {
            Event::Key { key: Key::Escape, .. } => out.push(Effect::Agent(MAIN, Command::Cancel)),
            Event::Closing => out.extend([Effect::Agent(MAIN, Command::KillJobs), Effect::Agent(MAIN, Command::Cancel)]),
            Event::Agent(_, Heard::Done { .. }) => out.push(Effect::YourTurn),
            _ => {}
        }
        out
    }
}

impl Plugin for Sandboxed {
    fn name(&self) -> &str {
        &self.name
    }

    fn handle(&mut self, event: Event, now: u64) -> Vec<Effect> {
        let asked = self.call(|instance| {
            let sent = serde_json::to_string(&event).map_err(|e| e.to_string())?;
            serde_json::from_str::<Vec<Value>>(&instance.handle(&sent, now)?).map_err(|e| format!("what it asked for can't be read: {e}"))
        });
        let Some(asked) = asked else { return self.broken(&event) };
        let mut effects = vec![];
        for effect in asked {
            match serde_json::from_value::<Effect>(effect.clone()) {
                Ok(effect) => effects.push(effect),
                Err(why) => {
                    let mut what = effect.to_string();
                    if let Some((cut, _)) = what.char_indices().nth(160) {
                        what.truncate(cut);
                        what.push('…');
                    }
                    self.skipped.push(format!("skipped, tau can't read it ({why}): {what}"));
                }
            }
        }
        effects
    }

    fn skipped(&mut self) -> Vec<String> {
        std::mem::take(&mut self.skipped)
    }

    fn save(&self) -> Option<String> {
        self.call(Resident::save).flatten()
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
    fn a_session_plugin_registers_its_openers() {
        let sezai = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/core/sezai/target/wasm32-unknown-unknown/release/sezai.wasm");
        assert!(sezai.is_file(), "build sezai first: script/plugin sezai");
        let openers = crate::plugins::openers(&sezai);
        assert_eq!(openers.iter().map(|opener| opener.name.as_str()).collect::<Vec<_>>(), ["open_sezai"]);
        assert_eq!((openers[0].file.as_deref(), openers[0].models), (Some("path"), true));
        assert!(crate::plugins::openers(&chat_file()).is_empty(), "chat has none");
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

    #[test]
    fn a_plugin_built_for_another_tau_says_so_where_it_is_seen() {
        let (dir, plugin) = scratch("another", b"\0asm\x01\0\0\0");
        let mut inside = plugin.open();
        let out = inside.handle(Event::Opened { saved: None }, 0);
        assert!(matches!(&out[0], Effect::Layout(Node::Column(laid)) if laid == &[Node::Blocks { empty: None }]), "{out:?}");
        assert!(format!("{out:?}").contains("built for another version of tau: relaunch tau"));
        assert!(!fits(&plugin.file));
        assert!(fits(&dir.join("chat.wasm")) == fits(&plugin.file));
        std::fs::write(&plugin.file, chat()).unwrap();
        assert!(fits(&plugin.file), "known again once it's changed");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn chat_in_the_sandbox_goes_on_with_what_was_saved() {
        let (dir, plugin) = scratch("chat", &chat());
        let mut inside = plugin.open();
        let saved = json!({ "usage": [10, 5], "items": [{ "user": "hi" }, { "assistant": "*ho*" }] });
        let opened = inside.handle(Event::Opened { saved: Some(saved.to_string()) }, 7);
        assert!(opened.contains(&Effect::Start(tau_protocol::Target::New("agent".into()))));
        inside.handle(Event::Open(vec![tau_protocol::Open { key: 0, plugin: "agent".into(), ..Default::default() }]), 7);
        inside.handle(Event::Started(0), 7);
        let sent = inside.handle(Event::Entered { field: "prompt".into(), text: "go".into(), when: When::Next }, 7);
        let run = tau_protocol::Message::Command(Command::Run("go".into()));
        assert!(sent.contains(&Effect::Send { to: tau_protocol::Peer::Child(0), body: run }), "{sent:?}");
        let again: serde_json::Value = serde_json::from_str(&inside.save().unwrap()).unwrap();
        assert_eq!(again["items"].as_array().unwrap().len(), 3);
        assert_eq!(inside.name(), "chat");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_plugin_that_fails_says_so_and_saves_nothing() {
        let (dir, plugin) = scratch("broken", b"not wasm");
        let mut broken = plugin.open();
        let first = broken.handle(Event::Opened { saved: None }, 0);
        assert!(matches!(first[..2], [Effect::Layout(_), Effect::Show { .. }]), "laid out, so it's seen: {first:?}");
        assert_eq!(broken.save(), None);
        assert_eq!(broken.handle(Event::Key { field: None, key: Key::Escape }, 0), [Effect::Agent(MAIN, Command::Cancel)]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_plugin_runs_nothing_until_it_is_used_and_not_if_its_file_changed() {
        let (dir, mut plugin) = scratch("changed", &chat());
        plugin.name = "p".into();
        let mut opened = plugin.open();
        assert!(opened.instance.borrow().is_none(), "not started by being opened");
        std::fs::write(&plugin.file, b"something else").unwrap();
        let said = format!("{:?}", opened.handle(Event::Opened { saved: None }, 0));
        assert!(said.contains("has changed since"), "{said}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_session_plugin_on_disk_is_known_as_one() {
        let (dir, plugin) = scratch("sessions", &chat());
        std::fs::copy(&plugin.file, dir.join("notes.wasm")).unwrap();
        let loaded = crate::plugins::load(std::slice::from_ref(&dir));
        let names: Vec<&str> = loaded.sessions.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["chat", "notes"]);
        assert!(loaded.plugins.is_empty() && loaded.problems.is_empty(), "{:?}", loaded.problems);
        assert_eq!(loaded.sessions[0].fingerprint, plugin.fingerprint);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
