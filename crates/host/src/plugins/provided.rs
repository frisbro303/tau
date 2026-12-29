//! The commands plugins give: each used in a fresh instance of its plugin, told `Used`, which
//! answers with `Reply`s; what it uses meanwhile is the commands its own manifest lists.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use serde_json::Value;
use tau_protocol::{Cmd, Flags, Msg, Part, Skill};

use super::found::{Available, available, found, valid};
use super::wasm::{Resident, TICK, TIMEOUT, fingerprint};

/// One of a plugin's commands.
pub struct Provided {
    /// What it's known as: `<plugin>.<own>`.
    pub name: String,
    /// What the plugin knows it as.
    pub own: String,
    pub plugin: Available,
    pub description: String,
    /// Its input's JSON Schema.
    pub schema: Value,
    /// An agent's call waits for the user, always.
    pub asks: bool,
    /// What its plugin may use.
    pub uses: Vec<String>,
}

/// The plugins' commands and skills, and what's wrong with those that can't be had.
#[derive(Default)]
pub struct Loaded {
    pub commands: Vec<Provided>,
    pub skills: Vec<Skill>,
    pub problems: Vec<String>,
}

/// A session a call asked for: of a plugin, given props.
pub type Start = (String, Value);

/// What a command a plugin's instance uses is to tau: `run(command, input)`, what it says.
pub type Run<'a> = dyn Fn(&str, Value) -> Result<Value, String> + Sync + 'a;

/// How many times a call may use commands before it answers.
const ROUNDS: usize = 16;

impl Provided {
    /// Used with `input`: what it says last (what it says before goes to `data`), and the
    /// sessions it asked for. What it uses is `run`.
    pub fn call(&self, input: &Value, cancel: &AtomicBool, run: &Run, data: &(dyn Fn(Value) + Sync)) -> (Result<Value, String>, Vec<Start>) {
        let mut starts = vec![];
        let said = self.answer(input, cancel, run, data, &mut starts);
        (said, starts)
    }

    fn answer(&self, input: &Value, cancel: &AtomicBool, run: &Run, data: &(dyn Fn(Value) + Sync), starts: &mut Vec<Start>) -> Result<Value, String> {
        let wasm = std::fs::read(&self.plugin.file).map_err(|e| format!("can't read {}: {e}", self.plugin.file.display()))?;
        if fingerprint(&wasm) != self.plugin.fingerprint && !self.plugin.allowed() {
            return Err(format!("{} has changed since it was allowed", self.plugin.file.display()));
        }
        let mut resident = Resident::open(&wasm)?;
        resident.patience = TIMEOUT;
        let stop = resident.store.data().stop.clone();
        let done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let watcher = scope.spawn(|| {
                while !done.load(Ordering::SeqCst) {
                    if cancel.load(Ordering::SeqCst) {
                        stop.store(true, Ordering::SeqCst);
                        break;
                    }
                    std::thread::park_timeout(TICK);
                }
            });
            let now = crate::now();
            let flags = serde_json::to_string(&Flags::default()).unwrap_or_default();
            let used = Msg::Used { call: 0, command: self.own.clone(), input: input.clone() };
            let answered = (|| {
                let first = resident.init(&flags, now)?;
                let mut steps = vec![first, resident.update(&serde_json::to_string(&used).unwrap_or_default(), now)?];
                for _ in 0..ROUNDS {
                    let mut told = vec![];
                    for cmd in steps.iter().flat_map(|step| cmds_of(step)) {
                        match cmd {
                            Cmd::Reply { call: 0, part: Part::Data(said) } => data(said),
                            Cmd::Reply { call: 0, part: Part::Done(said) } => return said,
                            Cmd::Use { call, command, input } => told.push(Msg::Reply { call, part: Part::Done(run(&command, input)) }),
                            Cmd::Start { plugin, props } => starts.push((plugin, props)),
                            _ => {}
                        }
                    }
                    if told.is_empty() {
                        break;
                    }
                    steps = told.iter().map(|msg| resident.update(&serde_json::to_string(msg).unwrap_or_default(), now)).collect::<Result<_, _>>()?;
                }
                Err(format!("{} didn't answer", self.plugin.name))
            })();
            done.store(true, Ordering::SeqCst);
            watcher.thread().unpark();
            answered
        })
    }
}

fn cmds_of(step: &str) -> Vec<Cmd> {
    let step: Value = serde_json::from_str(step).unwrap_or_default();
    step["cmds"].as_array().into_iter().flatten().filter_map(|cmd| serde_json::from_value(cmd.clone()).ok()).collect()
}

/// The names of tau's own plugins, built in: no other's commands are taken under them.
pub const NATIVE: &[&str] = &["agent", "files", "shell", "web", "typst"];

static STARTED: AtomicBool = AtomicBool::new(false);

static LOADED: RwLock<Option<Arc<Loaded>>> = RwLock::new(None);

static LOADING: Mutex<()> = Mutex::new(());

/// Read their commands and skills, in the background. Only the first call counts.
pub fn start() {
    if !STARTED.swap(true, Ordering::SeqCst) {
        let _ = std::thread::Builder::new().name("tau-plugins".into()).spawn(|| {
            loaded();
        });
    }
}

/// Read them again, in the background: what's read now is used till they are.
pub fn reload() {
    if STARTED.load(Ordering::SeqCst) {
        let _ = std::thread::Builder::new().name("tau-plugins".into()).spawn(|| {
            let _loading = LOADING.lock().unwrap_or_else(|e| e.into_inner());
            let fresh = Arc::new(load_home());
            *LOADED.write().unwrap_or_else(|e| e.into_inner()) = Some(fresh);
        });
    }
}

fn load_home() -> Loaded {
    let mut loaded = load(&available(), NATIVE);
    if let Some(dir) = tau_config::file("plugins") {
        loaded.problems.extend(found(&dir).1);
    }
    for problem in &loaded.problems {
        eprintln!("tau: plugin {problem}");
    }
    loaded
}

/// What's read, waiting for it if it's still being read; nothing if not [`start`]ed.
pub fn loaded() -> Arc<Loaded> {
    if !STARTED.load(Ordering::SeqCst) {
        return Arc::default();
    }
    if let Some(loaded) = ready() {
        return loaded;
    }
    let _loading = LOADING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(loaded) = ready() {
        return loaded;
    }
    let fresh = Arc::new(load_home());
    *LOADED.write().unwrap_or_else(|e| e.into_inner()) = Some(fresh.clone());
    fresh
}

/// What's read, if it has been (nothing if not [`start`]ed): without waiting.
pub fn ready() -> Option<Arc<Loaded>> {
    if !STARTED.load(Ordering::SeqCst) {
        return Some(Arc::default());
    }
    LOADED.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The plugins, what each gives, and what's wrong, for the user.
pub fn report(loaded: &Loaded) -> String {
    let mut out: Vec<String> = available()
        .iter()
        .map(|plugin| {
            let commands: Vec<&str> =
                loaded.commands.iter().filter(|command| command.plugin.name == plugin.name).map(|command| command.name.as_str()).collect();
            let gives = if commands.is_empty() { String::new() } else { format!(", commands {}", commands.join(", ")) };
            let allowed = if plugin.allowed() { "" } else { ", not installed" };
            format!("{}{gives}{allowed} ({})", plugin.name, plugin.file.display())
        })
        .collect();
    out.extend(loaded.problems.iter().map(|p| format!("Not loaded: {p}")));
    if out.is_empty() { "There are no plugins: they're the .wasm files in ~/.tau/plugins/.".into() } else { out.join("\n") }
}

/// The commands and skills of `plugins`, those allowed, as their manifests say: none named as
/// one of tau's own plugins (`taken`) is.
pub fn load(plugins: &[Available], taken: &[&str]) -> Loaded {
    let mut loaded = Loaded::default();
    for plugin in plugins {
        let Some(manifest) = plugin.manifest() else { continue };
        let file = plugin.file.display();
        if taken.contains(&plugin.name.as_str()) && !manifest.provides.is_empty() {
            loaded.problems.push(format!("{file}: `{}` is one of tau's own plugins: its commands are tau's", plugin.name));
            continue;
        }
        for command in manifest.provides.iter() {
            let name = format!("{}.{}", plugin.name, command.name);
            if !valid(&command.name) || name.len() > 64 {
                loaded
                    .problems
                    .push(format!("{file}: command `{}`: a command's name is letters, digits, `_` and `-`, and (with the plugin's) 64 at most", command.name));
            } else if loaded.commands.iter().any(|had| had.name == name) {
                loaded.problems.push(format!("{file}: there's a command `{name}` already"));
            } else if command.input["type"] != "object" {
                loaded.problems.push(format!("{file}: command `{}`: its input schema is of an object", command.name));
            } else {
                loaded.commands.push(Provided {
                    name,
                    own: command.name.clone(),
                    plugin: plugin.clone(),
                    description: command.description.clone(),
                    schema: command.input.clone(),
                    asks: command.asks,
                    uses: manifest.uses.clone(),
                });
            }
        }
        for skill in manifest.skills {
            if !valid(&skill.name) || skill.description.trim().is_empty() {
                loaded.problems.push(format!("{file}: skill `{}` needs a name of letters, digits, `_` and `-`, and a description", skill.name));
            } else if loaded.skills.iter().any(|had| had.name == skill.name) {
                loaded.problems.push(format!("{file}: there's a skill `{}` already", skill.name));
            } else {
                loaded.skills.push(skill);
            }
        }
    }
    loaded
}
