use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use serde_json::{Value, json};
use tau_protocol::{Cmd, Flags, Msg, Skill};

use super::found::{Available, available, found, valid};
use super::wasm::{Resident, TICK, TIMEOUT, fingerprint};

/// One of a plugin's tools.
pub struct Tool {
    /// What the model knows it as: `<plugin>_<own>`, or the plugin's name if they're the same.
    pub name: String,
    /// What the plugin knows it as.
    pub own: String,
    pub plugin: Available,
    pub description: String,
    /// Its input's JSON Schema.
    pub schema: Value,
    /// A call waits for the user, always.
    pub asks: bool,
}

/// The plugins' tools and skills, and what's wrong with those that can't be had.
#[derive(Default)]
pub struct Loaded {
    pub tools: Vec<Tool>,
    pub skills: Vec<Skill>,
    pub problems: Vec<String>,
}

/// A session a call asked for: of a plugin, given props.
pub type Start = (String, Value);

impl Tool {
    /// Called with `input`: what it says, or the error the model's shown; and the sessions it
    /// asked for.
    pub fn call(&self, input: &Value, cancel: &AtomicBool) -> (Result<String, String>, Vec<Start>) {
        match self.answer(input, cancel) {
            Ok((said, starts)) => (said.map(|out| crate::tools::head(&out)).map_err(|out| crate::tools::head(&out)), starts),
            Err(why) => (Err(why), vec![]),
        }
    }

    fn answer(&self, input: &Value, cancel: &AtomicBool) -> Result<(Result<String, String>, Vec<Start>), String> {
        let wasm = std::fs::read(&self.plugin.file).map_err(|e| format!("can't read {}: {e}", self.plugin.file.display()))?;
        if fingerprint(&wasm) != self.plugin.fingerprint && !self.plugin.allowed() {
            return Err(format!("{} has changed since it was allowed", self.plugin.file.display()));
        }
        let mut resident = Resident::open(&wasm)?;
        resident.patience = TIMEOUT;
        let stop = resident.store.data().stop.clone();
        let done = AtomicBool::new(false);
        let mut kept: Vec<String> = vec![];
        let answered = std::thread::scope(|scope| {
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
            let call = serde_json::to_string(&Msg::Call { tool: self.own.clone(), input: input.clone() }).unwrap_or_default();
            let shipped = super::SHIPPED.contains(&self.plugin.name.as_str());
            let answered = resident.init(&flags, now).and_then(|first| {
                let mut steps = vec![first, resident.update(&call, now)?];
                for _ in 0..READS {
                    let asked = steps.iter().flat_map(|step| cmds_of(step)).collect::<Vec<_>>();
                    let reads: Vec<String> = asked.iter().filter_map(|cmd| if let Cmd::Read(path) = cmd { Some(path.clone()) } else { None }).collect();
                    if !shipped || reads.is_empty() || asked.iter().any(|cmd| matches!(cmd, Cmd::Answer(_))) {
                        break;
                    }
                    let fresh = steps.len();
                    for path in reads {
                        let text = std::fs::read_to_string(tau_config::home(&path)).map_err(|e| e.to_string());
                        let read = serde_json::to_string(&Msg::Read { path, text }).unwrap_or_default();
                        steps.push(resident.update(&read, now)?);
                    }
                    steps.drain(..fresh).for_each(|step| kept.push(step));
                }
                kept.extend(steps);
                Ok(())
            });
            done.store(true, Ordering::SeqCst);
            watcher.thread().unpark();
            answered
        });
        answered?;
        let cmds: Vec<Cmd> = kept.iter().flat_map(|step| cmds_of(step)).filter(|cmd| !matches!(cmd, Cmd::Read(_))).collect();
        let starts = cmds.iter().filter_map(|cmd| if let Cmd::Start { plugin, props } = cmd { Some((plugin.clone(), props.clone())) } else { None }).collect();
        let wrote = match super::SHIPPED.contains(&self.plugin.name.as_str()) {
            true => cmds.iter().try_for_each(written),
            false => Ok(()),
        };
        let said = cmds.into_iter().find_map(|cmd| if let Cmd::Answer(said) = cmd { Some(said) } else { None });
        let said = said.unwrap_or_else(|| Err(format!("{} didn't answer", self.plugin.name)));
        Ok((wrote.map_err(|why| format!("couldn't save: {why}")).and(said), starts))
    }
}

/// How many times a call of one of tau's own plugins may read before it answers.
const READS: usize = 4;

fn cmds_of(step: &str) -> Vec<Cmd> {
    let step: Value = serde_json::from_str(step).unwrap_or_default();
    step["cmds"].as_array().into_iter().flatten().filter_map(|cmd| serde_json::from_value(cmd.clone()).ok()).collect()
}

/// What a call of one of tau's own plugins writes, written: theirs may, as their sessions may.
fn written(cmd: &Cmd) -> Result<(), String> {
    use std::io::Write;
    let (path, text, append) = match cmd {
        Cmd::Write { path, text } => (path, text, false),
        Cmd::Append { path, text } => (path, text, true),
        _ => return Ok(()),
    };
    let file = tau_config::home(path);
    let done = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::OpenOptions::new().create(true).write(true).append(append).truncate(!append).open(&file)?.write_all(text.as_bytes()));
    done.map_err(|e| e.to_string())
}

static STARTED: AtomicBool = AtomicBool::new(false);

static LOADED: RwLock<Option<Arc<Loaded>>> = RwLock::new(None);

static LOADING: Mutex<()> = Mutex::new(());

struct Lent;

impl tau_agent::extensions::Extensions for Lent {
    fn start(&self) {
        start();
    }

    fn schema(&self) -> Vec<Value> {
        schema()
    }

    fn describe(&self, name: &str, input: &Value) -> Option<String> {
        describe(name, input)
    }

    fn asks(&self, name: &str) -> bool {
        asks(name)
    }

    fn call(&self, name: &str, input: &Value, cancel: &AtomicBool) -> Option<(Result<String, String>, Vec<Start>)> {
        call(name, input, cancel)
    }

    fn skill(&self, name: &str) -> Option<String> {
        skill(name)
    }

    fn skill_names(&self) -> Vec<String> {
        skill_names()
    }

    fn skills_listed(&self, allowed: Option<&[String]>) -> String {
        skills_listed(allowed)
    }
}

pub fn lend() {
    tau_agent::extensions::extend(Box::new(Lent));
}

/// Read their tools and skills, in the background. Only the first call counts.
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
    let mut loaded = load(&available());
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
            let tools: Vec<&str> = loaded.tools.iter().filter(|tool| tool.plugin.name == plugin.name).map(|tool| tool.name.as_str()).collect();
            let gives = if tools.is_empty() { String::new() } else { format!(", tools {}", tools.join(", ")) };
            let allowed = if plugin.allowed() { "" } else { ", not run before" };
            format!("{}{gives}{allowed} ({})", plugin.name, plugin.file.display())
        })
        .collect();
    out.extend(loaded.problems.iter().map(|p| format!("Not loaded: {p}")));
    if out.is_empty() { "There are no plugins: they're the .wasm files in ~/.tau/plugins/.".into() } else { out.join("\n") }
}

/// Their tools, as the API wants them described.
pub fn schema() -> Vec<Value> {
    loaded().tools.iter().map(|t| json!({ "name": t.name, "description": t.description, "input_schema": t.schema })).collect()
}

/// Call plugin tool `name`, if there's one.
pub fn call(name: &str, input: &Value, cancel: &AtomicBool) -> Option<(Result<String, String>, Vec<Start>)> {
    let loaded = loaded();
    let tool = loaded.tools.iter().find(|tool| tool.name == name)?;
    Some(tool.call(input, cancel))
}

/// Whether a call to plugin tool `name` waits for the user, always.
pub fn asks(name: &str) -> bool {
    loaded().tools.iter().any(|tool| tool.name == name && tool.asks)
}

/// A one-line summary of a call to plugin tool `name`, if there's one: its input's first string.
pub fn describe(name: &str, input: &Value) -> Option<String> {
    loaded().tools.iter().find(|tool| tool.name == name)?;
    let first = input.as_object().and_then(|o| o.values().find_map(|v| v.as_str())).map(|s| s.lines().next().unwrap_or_default().to_string());
    let text = first.unwrap_or_else(|| if input.as_object().is_some_and(|o| o.is_empty()) { String::new() } else { input.to_string() });
    Some(match text.char_indices().nth(80) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text,
    })
}

/// The tools and skills of `plugins`, those allowed, as their manifests say.
pub fn load(plugins: &[Available]) -> Loaded {
    let mut loaded = Loaded::default();
    for plugin in plugins {
        let Some(manifest) = plugin.manifest() else { continue };
        let file = plugin.file.display();
        for tool in manifest.tools {
            let name = if tool.name == plugin.name { tool.name.clone() } else { format!("{}_{}", plugin.name, tool.name) };
            let taken = crate::tools::builtin_names().contains(&name.as_str()) || loaded.tools.iter().any(|had| had.name == name);
            if !valid(&tool.name) || name.len() > 64 {
                loaded
                    .problems
                    .push(format!("{file}: tool `{}`: a tool's name is letters, digits, `_` and `-`, and (with the plugin's) 64 at most", tool.name));
            } else if taken {
                loaded.problems.push(format!("{file}: there's a tool `{name}` already"));
            } else if tool.input["type"] != "object" {
                loaded.problems.push(format!("{file}: tool `{}`: its input schema is of an object", tool.name));
            } else {
                loaded.tools.push(Tool { name, own: tool.name, plugin: plugin.clone(), description: tool.description, schema: tool.input, asks: tool.asks });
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

pub fn skill(name: &str) -> Option<String> {
    loaded().skills.iter().find(|skill| skill.name == name).map(|skill| skill.text.clone())
}

pub fn skill_names() -> Vec<String> {
    loaded().skills.iter().map(|skill| skill.name.clone()).collect()
}

pub fn skills_listed(allowed: Option<&[String]>) -> String {
    let loaded = loaded();
    let mut said = String::new();
    if !loaded.skills.is_empty() && allowed.is_none_or(|allowed| allowed.iter().any(|tool| tool == crate::tools::SKILL)) {
        said.push_str("\n\nSkills: instructions for kinds of task. When a task is one of these, read its skill with the skill tool first, and follow it.");
        for skill in &loaded.skills {
            said.push_str(&format!("\n- {}: {}", skill.name, skill.description.trim()));
        }
    }
    said
}
