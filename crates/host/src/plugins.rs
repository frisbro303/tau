//! Plugins: WebAssembly of one kind (`wit/app.wit`), run as instances. What one shows, if
//! anything, is up to it; its manifest can give every agent tools and skills too.
//!
//! They're the `.wasm` files in `~/.tau/plugins/` (a plugin's name is its file's), and those tau
//! ships. Their tools and skills are read in the background as the first agent starts
//! ([`start`]), of those the user's allowed. Each is compiled once: the machine code's kept in
//! `~/.tau/cache/plugins/`, keyed by the file and the engine, so later starts only map it in.
//!
//! A plugin can do nothing but what that interface of ours has: tau links nothing else into
//! it, not even WASI. So it's built for `wasm32-unknown-unknown`, and tau makes a component
//! of it; one that wants anything more isn't loaded.
//!
//! A tool call is told a fresh instance (`Msg::Call`), with a gigabyte of memory at most,
//! stopped when the user stops the turn or after [`TIMEOUT`]; it answers then (`Cmd::Answer`).

use crate::sandboxed::Available;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tau_protocol::{Cmd, Flags, Msg, Skill};
use wasmtime::component::{Component, Linker};
use wasmtime::{Config, Engine, Store, StoreLimits, StoreLimitsBuilder, UpdateDeadline};
use wit_component::ComponentEncoder;

mod app_wit {
    wasmtime::component::bindgen!({ path: "../../wit", world: "app" });
}

/// How long a call may run.
pub const TIMEOUT: Duration = Duration::from_secs(120);
/// The most memory a call may have.
const MEMORY: usize = 1 << 30;
/// How often a running plugin's checked on: how soon it's stopped.
const TICK: Duration = Duration::from_millis(50);

const ANSWER: Duration = Duration::from_secs(10);
/// Why a call that took too long was stopped.
pub const TIMED_OUT: &str = "timed out";

const ANOTHER_TAU: &str = "it was built for another version of tau: relaunch tau, or build it again";

pub struct Resident {
    store: Store<State>,
    app: app_wit::App,
    /// How long it may take to answer.
    patience: Duration,
}

impl Resident {
    pub fn open(wasm: &[u8]) -> Result<Self, String> {
        let component = compiled_bytes(wasm.to_vec())?;
        let mut store = store(Arc::new(AtomicBool::new(false)));
        store.data_mut().deadline = Instant::now() + ANSWER;
        let app = app_wit::App::instantiate(&mut store, &component, &Linker::new(engine())).map_err(|_| ANOTHER_TAU.to_string())?;
        let mut resident = Self { store, app, patience: ANSWER };
        let manifest: tau_protocol::Manifest = serde_json::from_str(&resident.manifest()?).map_err(|_| ANOTHER_TAU.to_string())?;
        if !tau_protocol::compatible(&manifest.protocol) {
            return Err(ANOTHER_TAU.to_string());
        }
        Ok(resident)
    }

    pub fn fits(wasm: &[u8]) -> bool {
        Self::open(wasm).is_ok()
    }

    pub fn manifest(&mut self) -> Result<String, String> {
        self.ask(|app, store| app.call_manifest(store))
    }

    pub fn init(&mut self, flags: &str, now: u64) -> Result<String, String> {
        self.ask(|app, store| app.call_init(store, flags, now))
    }

    pub fn update(&mut self, msg: &str, now: u64) -> Result<String, String> {
        self.ask(|app, store| app.call_update(store, msg, now))
    }

    pub fn save(&mut self) -> Result<Option<String>, String> {
        self.ask(|app, store| app.call_save(store))
    }

    fn ask<R>(&mut self, call: impl FnOnce(&app_wit::App, &mut Store<State>) -> wasmtime::Result<R>) -> Result<R, String> {
        self.store.data_mut().deadline = Instant::now() + self.patience;
        self.store.set_epoch_deadline(1);
        call(&self.app, &mut self.store).map_err(|e| match (self.store.data().why, e.downcast_ref::<wasmtime::Trap>()) {
            (Some(why), _) => why.to_string(),
            (None, Some(trap)) => format!("it crashed: {trap}"),
            (None, None) => e.to_string(),
        })
    }
}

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
            let answered = resident.init(&flags, now).and_then(|first| Ok([first, resident.update(&call, now)?]));
            done.store(true, Ordering::SeqCst);
            watcher.thread().unpark();
            answered
        })?;
        let cmds: Vec<Cmd> = answered
            .iter()
            .filter_map(|step| serde_json::from_str::<Value>(step).ok())
            .flat_map(|step| step["cmds"].as_array().cloned().unwrap_or_default())
            .filter_map(|cmd| serde_json::from_value(cmd).ok())
            .collect();
        let starts = cmds.iter().filter_map(|cmd| if let Cmd::Start { plugin, props } = cmd { Some((plugin.clone(), props.clone())) } else { None }).collect();
        let said = cmds.into_iter().find_map(|cmd| if let Cmd::Answer(said) = cmd { Some(said) } else { None });
        Ok((said.unwrap_or_else(|| Err(format!("{} didn't answer", self.plugin.name))), starts))
    }
}

/// What a plugin with instances says it is, from its build: none if it isn't one, or isn't of this tau.
pub fn manifest(file: &Path) -> Option<tau_protocol::Manifest> {
    let wasm = std::fs::read(file).ok()?;
    let said = Resident::open(&wasm).and_then(|mut resident| resident.manifest()).ok()?;
    serde_json::from_str(&said).ok()
}

pub fn fingerprint(bytes: &[u8]) -> String {
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3));
    format!("{hash:016x}-{}", bytes.len())
}

/// The plugins in `dir`, as their files are now: and what's wrong with the files that aren't.
pub fn found(dir: &Path) -> (Vec<Available>, Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return (vec![], vec![]) };
    let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "wasm")).collect();
    files.sort();
    let (mut plugins, mut problems) = (vec![], vec![]);
    for file in files {
        let name = file.file_stem().unwrap_or_default().to_string_lossy().to_string();
        match ours(&file) {
            Ok(_) if !valid(&name) => problems.push(format!("{}: a plugin's name (its file's) is letters, digits, `_` and `-`", file.display())),
            Ok(fingerprint) => plugins.push(Available { name, file, fingerprint }),
            Err(why) => problems.push(format!("{}: {why}", file.display())),
        }
    }
    (plugins, problems)
}

/// Whether `file` is one of our plugins: its fingerprint, if it is.
fn ours(file: &Path) -> Result<String, String> {
    let bytes = std::fs::read(file).map_err(|e| format!("can't read it: {e}"))?;
    let component = compiled_bytes(bytes.clone())?;
    let exports = component.component_type();
    match exports.exports(engine()).any(|(name, _)| name == "update") {
        true => Ok(fingerprint(&bytes)),
        false => Err("it's a plugin of an earlier tau: build it again".into()),
    }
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

/// Their tools and skills lent to every agent.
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
    let mut loaded = load(&crate::sandboxed::available());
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
    let mut out: Vec<String> = crate::sandboxed::available()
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
                loaded.problems.push(format!("{file}: tool `{}`: a tool's name is letters, digits, `_` and `-`, and (with the plugin's) 64 at most", tool.name));
            } else if taken {
                loaded.problems.push(format!("{file}: there's a tool `{name}` already"));
            } else if tool.input["type"] != "object" {
                loaded.problems.push(format!("{file}: tool `{}`: its input schema is of an object", tool.name));
            } else {
                loaded.tools.push(Tool { name, own: tool.name, plugin: plugin.clone(), description: tool.description, schema: tool.input });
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

/// What a call's store holds.
struct State {
    limits: StoreLimits,
    /// Set when the user stops the turn.
    stop: Arc<AtomicBool>,
    deadline: Instant,
    /// Why it was interrupted, if it was.
    why: Option<&'static str>,
}

/// The engine every plugin runs on, its clock ticking on a thread of its own.
fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut config = Config::new();
        config.epoch_interruption(true);
        // Wasm's function numbers tell the user nothing.
        config.wasm_backtrace_max_frames(None);
        let engine = Engine::new(&config).expect("the plugins' engine is configured as Wasmtime allows");
        let ticking = engine.clone();
        let _ = std::thread::Builder::new().name("tau-plugin-clock".into()).spawn(move || {
            loop {
                std::thread::sleep(TICK);
                ticking.increment_epoch();
            }
        });
        engine
    })
}

/// A store for one call, with the checks that stop it.
fn store(stop: Arc<AtomicBool>) -> Store<State> {
    let state = State { limits: StoreLimitsBuilder::new().memory_size(MEMORY).build(), stop, deadline: Instant::now() + TIMEOUT, why: None };
    let mut store = Store::new(engine(), state);
    store.limiter(|state| &mut state.limits);
    store.set_epoch_deadline(1);
    store.epoch_deadline_callback(|mut cx| {
        let state = cx.data_mut();
        if state.stop.load(Ordering::SeqCst) {
            state.why = Some("stopped by the user");
        } else if Instant::now() > state.deadline {
            state.why = Some(TIMED_OUT);
        } else {
            return Ok(UpdateDeadline::Continue(1));
        }
        Ok(UpdateDeadline::Interrupt)
    });
    store
}

fn valid(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn compiled_bytes(bytes: Vec<u8>) -> Result<Component, String> {
    let mut hash = DefaultHasher::new();
    bytes.hash(&mut hash);
    engine().precompile_compatibility_hash().hash(&mut hash);
    let cached = tau_config::file("cache/plugins").map(|dir| dir.join(format!("{:016x}.cwasm", hash.finish())));
    if let Some(cached) = &cached
        && cached.exists()
    {
        // SAFETY: tau wrote it, compiling these very bytes on an engine like this one (both
        // are in its name); a file that isn't what it should be is refused, and compiled anew.
        if let Ok(component) = unsafe { Component::deserialize_file(engine(), cached) } {
            return Ok(component);
        }
    }
    // A module, as the compiler leaves it, is made a component first.
    let bytes = match bytes.get(4..8) {
        Some([1, 0, 0, 0]) => {
            ComponentEncoder::default().module(&bytes).and_then(|encoder| encoder.validate(true).encode()).map_err(|e| format!("not a tau plugin: {e:#}"))?
        }
        _ => bytes,
    };
    let component = Component::from_binary(engine(), &bytes).map_err(|e| format!("can't compile it: {e}"))?;
    if let Some(cached) = cached
        && let Ok(code) = component.serialize()
        && let Some(dir) = cached.parent()
        && std::fs::create_dir_all(dir).is_ok()
    {
        // Written whole, then put in place: a half-written file is never read.
        let partial = cached.with_extension(format!("{}.partial", std::process::id()));
        if std::fs::write(&partial, code).is_ok() {
            let _ = std::fs::rename(&partial, &cached);
        }
    }
    Ok(component)
}

