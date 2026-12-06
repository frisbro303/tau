//! Plugins: WebAssembly (`wit/plugin.wit`) that gives the model more tools, whichever
//! provider runs it.
//!
//! They're the `.wasm` files in `~/.tau/plugins/` (a plugin's name is its file's), loaded in
//! the background as the first agent starts ([`start`]). Each is compiled once: the machine
//! code's kept in `~/.tau/cache/plugins/`, keyed by the file and the engine, so later starts
//! only map it in.
//!
//! A plugin can do nothing but what that interface of ours has: tau links nothing else into
//! it, not even WASI. So it's built for `wasm32-unknown-unknown`, and tau makes a component
//! of it; one that wants anything more isn't loaded.
//!
//! Each call gets a fresh instance, with a gigabyte of memory at most, and is stopped
//! when the user stops the turn or after [`TIMEOUT`].

use crate::sandboxed::Available;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use wasmtime::component::{Component, Linker};
use wasmtime::{Config, Engine, Store, StoreLimits, StoreLimitsBuilder, UpdateDeadline};
use wit_component::ComponentEncoder;

mod wit {
    wasmtime::component::bindgen!({ path: "../../wit", world: "plugin" });
}

mod session_wit {
    wasmtime::component::bindgen!({ path: "../../wit", world: "session" });
}

/// How long a call may run.
pub const TIMEOUT: Duration = Duration::from_secs(120);
/// The most memory a call may have.
const MEMORY: usize = 1 << 30;
/// How often a running plugin's checked on: how soon it's stopped.
const TICK: Duration = Duration::from_millis(50);

const ANSWER: Duration = Duration::from_secs(10);

const ANOTHER_TAU: &str = "it was built for another version of tau: relaunch tau, or build it again";

pub struct Resident {
    store: Store<State>,
    session: session_wit::Session,
}

impl Resident {
    pub fn open(wasm: &[u8]) -> Result<Self, String> {
        let component = compiled_bytes(wasm.to_vec())?;
        let mut store = store(Arc::new(AtomicBool::new(false)));
        store.data_mut().deadline = Instant::now() + ANSWER;
        let session = session_wit::Session::instantiate(&mut store, &component, &Linker::new(engine())).map_err(|_| ANOTHER_TAU.to_string())?;
        if !tau_protocol::compatible(&session.call_protocol(&mut store).map_err(|e| e.to_string())?) {
            return Err(ANOTHER_TAU.to_string());
        }
        Ok(Self { store, session })
    }

    pub fn fits(wasm: &[u8]) -> bool {
        Self::open(wasm).is_ok()
    }

    pub fn name(&mut self) -> Result<String, String> {
        self.ask(|session, store| session.call_name(store))
    }

    pub fn handle(&mut self, event: &str, now: u64) -> Result<String, String> {
        self.ask(|session, store| session.call_handle(store, event, now))
    }

    pub fn save(&mut self) -> Result<Option<String>, String> {
        self.ask(|session, store| session.call_save(store))
    }

    fn ask<R>(&mut self, call: impl FnOnce(&session_wit::Session, &mut Store<State>) -> wasmtime::Result<R>) -> Result<R, String> {
        self.store.data_mut().deadline = Instant::now() + ANSWER;
        self.store.set_epoch_deadline(1);
        call(&self.session, &mut self.store).map_err(|e| match (self.store.data().why, e.downcast_ref::<wasmtime::Trap>()) {
            (Some(why), _) => why.to_string(),
            (None, Some(trap)) => format!("it crashed: {trap}"),
            (None, None) => e.to_string(),
        })
    }
}

/// A plugin, loaded.
pub struct Plugin {
    pub name: String,
    pub file: PathBuf,
    pub tools: Vec<Tool>,
    pre: wit::PluginPre<State>,
}

/// One of a plugin's tools.
pub struct Tool {
    /// What the model knows it as: `<plugin>_<own>`, or the plugin's name if they're the same.
    pub name: String,
    /// What the plugin knows it as.
    pub own: String,
    pub description: String,
    /// Its input's JSON Schema.
    pub schema: Value,
}

/// The plugins there are, and what went wrong with the ones that aren't.
#[derive(Default)]
pub struct Loaded {
    pub plugins: Vec<Plugin>,
    pub sessions: Vec<Available>,
    pub skills: Vec<Skill>,
    pub problems: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, wasmtime::component::ComponentType, wasmtime::component::Lift)]
#[component(record)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, wasmtime::component::ComponentType, wasmtime::component::Lift)]
#[component(record)]
pub struct Opener {
    pub name: String,
    pub description: String,
    #[component(name = "input-schema")]
    pub input_schema: String,
    pub file: Option<String>,
    pub models: bool,
}

pub fn openers(file: &Path) -> Vec<Opener> {
    let Ok(component) = compiled(file) else { return vec![] };
    let mut store = store(Arc::new(AtomicBool::new(false)));
    let Ok(instance) = Linker::new(engine()).instantiate(&mut store, &component) else { return vec![] };
    let Ok(openers) = instance.get_typed_func::<(), (Vec<Opener>,)>(&mut store, "openers") else { return vec![] };
    openers.call(&mut store, ()).map(|(openers,)| openers).unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq, wasmtime::component::ComponentType, wasmtime::component::Lift)]
#[component(record)]
pub struct Command {
    pub id: String,
    pub name: String,
    pub about: String,
    pub keys: Option<String>,
}

pub fn commands(file: &Path) -> Option<Vec<Command>> {
    let component = compiled(file).ok()?;
    let mut store = store(Arc::new(AtomicBool::new(false)));
    store.data_mut().deadline = Instant::now() + ANSWER;
    store.set_epoch_deadline(1);
    let instance = Linker::new(engine()).instantiate(&mut store, &component).ok()?;
    let commands = instance.get_typed_func::<(), (Vec<Command>,)>(&mut store, "commands").ok()?;
    commands.call(&mut store, ()).ok().map(|(commands,)| commands)
}

pub fn command(file: &Path, id: &str, sessions: &str) -> Result<Option<String>, String> {
    let component = compiled(file)?;
    let mut store = store(Arc::new(AtomicBool::new(false)));
    store.data_mut().deadline = Instant::now() + ANSWER;
    store.set_epoch_deadline(1);
    let instance = Linker::new(engine()).instantiate(&mut store, &component).map_err(|_| ANOTHER_TAU.to_string())?;
    let protocol = instance.get_typed_func::<(), (String,)>(&mut store, "protocol").map_err(|_| ANOTHER_TAU.to_string())?;
    if !tau_protocol::compatible(&protocol.call(&mut store, ()).map_err(|e| e.to_string())?.0) {
        return Err(ANOTHER_TAU.to_string());
    }
    let Ok(command) = instance.get_typed_func::<(&str, &str), (String,)>(&mut store, "command") else { return Ok(None) };
    let said = command.call(&mut store, (id, sessions)).map_err(|e| match (store.data().why, e.downcast_ref::<wasmtime::Trap>()) {
        (Some(why), _) => why.to_string(),
        (None, Some(trap)) => format!("it crashed: {trap}"),
        (None, None) => e.to_string(),
    })?;
    Ok(Some(said.0))
}

pub fn fingerprint(bytes: &[u8]) -> String {
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3));
    format!("{hash:016x}-{}", bytes.len())
}

pub fn sessions() -> Vec<Available> {
    let Some(dir) = home().map(|home| home.join("plugins")) else { return vec![] };
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![] };
    let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "wasm")).collect();
    files.sort();
    files
        .into_iter()
        .filter_map(|file| {
            let name = file.file_stem()?.to_string_lossy().to_string();
            let fingerprint = session_plugin(&file).ok().flatten().filter(|_| valid(&name))?;
            Some(Available { name, file, fingerprint })
        })
        .collect()
}

fn session_plugin(file: &Path) -> Result<Option<String>, String> {
    let bytes = std::fs::read(file).map_err(|e| format!("can't read it: {e}"))?;
    let component = compiled_bytes(bytes.clone())?;
    let exports = component.component_type();
    let session = exports.exports(engine()).any(|(name, _)| name == "handle");
    Ok(session.then(|| fingerprint(&bytes)))
}

static STARTED: AtomicBool = AtomicBool::new(false);
static LOADED: RwLock<Option<Arc<Loaded>>> = RwLock::new(None);
static LOADING: Mutex<()> = Mutex::new(());

/// Load the plugins, in the background. Only the first call counts.
pub fn start() {
    if !STARTED.swap(true, Ordering::SeqCst) {
        let _ = std::thread::Builder::new().name("tau-plugins".into()).spawn(|| {
            loaded();
        });
    }
}

/// Load them again, in the background: what's loaded now is used till they are.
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
    load(&home().map(|h| h.join("plugins")).into_iter().collect::<Vec<_>>())
}

/// The plugins, waiting for them if they're still loading; none if not [`start`]ed.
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

/// The plugins, if they've loaded (none if not [`start`]ed): without waiting.
pub fn ready() -> Option<Arc<Loaded>> {
    if !STARTED.load(Ordering::SeqCst) {
        return Some(Arc::default());
    }
    LOADED.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// What's loaded, and what isn't and why, for the user.
pub fn report(loaded: &Loaded) -> String {
    let mut out: Vec<String> = loaded
        .plugins
        .iter()
        .map(|p| {
            let tools: Vec<&str> = p.tools.iter().map(|t| t.name.as_str()).collect();
            format!("{}: {} ({})", p.name, tools.join(", "), p.file.display())
        })
        .collect();
    out.extend(loaded.sessions.iter().map(|s| format!("{}: sessions ({})", s.name, s.file.display())));
    out.extend(loaded.problems.iter().map(|p| format!("Not loaded: {p}")));
    if out.is_empty() { "There are no plugins: they're the .wasm files in ~/.tau/plugins/.".into() } else { out.join("\n") }
}

/// Their tools, as the API wants them described.
pub fn schema() -> Vec<Value> {
    loaded().plugins.iter().flat_map(|p| &p.tools).map(|t| json!({ "name": t.name, "description": t.description, "input_schema": t.schema })).collect()
}

/// Run plugin tool `name`, if there's one: what it says, or the error the model's shown.
pub fn call(name: &str, input: &Value, cancel: &AtomicBool) -> Option<Result<String, String>> {
    let loaded = loaded();
    let (plugin, tool) = find(&loaded.plugins, name)?;
    Some(plugin.call(&tool.own, input, cancel))
}

/// A one-line summary of a call to plugin tool `name`, if there's one: its input's first string.
pub fn describe(name: &str, input: &Value) -> Option<String> {
    find(&loaded().plugins, name)?;
    let first = input.as_object().and_then(|o| o.values().find_map(|v| v.as_str())).map(|s| s.lines().next().unwrap_or_default().to_string());
    let text = first.unwrap_or_else(|| if input.as_object().is_some_and(|o| o.is_empty()) { String::new() } else { input.to_string() });
    Some(match text.char_indices().nth(80) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text,
    })
}

fn find<'a>(plugins: &'a [Plugin], name: &str) -> Option<(&'a Plugin, &'a Tool)> {
    plugins.iter().find_map(|p| p.tools.iter().find(|t| t.name == name).map(|t| (p, t)))
}

impl Plugin {
    /// Run its tool `own` on `input`.
    pub fn call(&self, own: &str, input: &Value, cancel: &AtomicBool) -> Result<String, String> {
        let input = input.to_string();
        match self.run(cancel, |plugin, store| plugin.call_call(store, own, &input))? {
            Ok(out) => Ok(crate::tools::head(&out)),
            Err(out) => Err(crate::tools::head(&out)),
        }
    }

    /// Do `f` with a fresh instance, in a store of its own; stopped if `cancel` is set or
    /// it runs out of time. Why it failed, if it did.
    fn run<R>(&self, cancel: &AtomicBool, f: impl FnOnce(&wit::Plugin, &mut Store<State>) -> wasmtime::Result<R>) -> Result<R, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let mut store = store(stop.clone());
        let done = AtomicBool::new(false);
        let result = std::thread::scope(|scope| {
            // The flag's the caller's, and borrowed: the store's checks see it through `stop`.
            let watcher = scope.spawn(|| {
                while !done.load(Ordering::SeqCst) {
                    if cancel.load(Ordering::SeqCst) {
                        stop.store(true, Ordering::SeqCst);
                        break;
                    }
                    std::thread::park_timeout(TICK);
                }
            });
            let result = self.pre.instantiate(&mut store).and_then(|plugin| f(&plugin, &mut store));
            done.store(true, Ordering::SeqCst);
            watcher.thread().unpark();
            result
        });
        result.map_err(|e| match (store.data().why, e.downcast_ref::<wasmtime::Trap>()) {
            (Some(why), _) => why.to_string(),
            (None, Some(trap)) => format!("it crashed: {trap}"),
            (None, None) => e.to_string(),
        })
    }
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
            state.why = Some("timed out");
        } else {
            return Ok(UpdateDeadline::Continue(1));
        }
        Ok(UpdateDeadline::Interrupt)
    });
    store
}

/// `~/.tau`.
fn home() -> Option<PathBuf> {
    std::env::home_dir().map(|h| h.join(".tau"))
}

/// Every plugin in `dirs`, in order, the first of a name winning.
pub fn load(dirs: &[PathBuf]) -> Loaded {
    let mut loaded = Loaded::default();
    let mut seen: Vec<PathBuf> = vec![];
    for dir in dirs {
        let canonical = dir.canonicalize().unwrap_or(dir.clone());
        if seen.contains(&canonical) {
            continue;
        }
        seen.push(canonical);
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "wasm")).collect();
        files.sort();
        for file in files {
            let name = file.file_stem().unwrap_or_default().to_string_lossy().to_string();
            let taken: Vec<String> = crate::tools::builtin_names()
                .into_iter()
                .map(String::from)
                .chain(loaded.plugins.iter().flat_map(|p| p.tools.iter().map(|t| t.name.clone())))
                .collect();
            if loaded.plugins.iter().any(|p| p.name == name) || loaded.sessions.iter().any(|s| s.name == name) {
                loaded.problems.push(format!("{}: there's a plugin `{name}` already", file.display()));
                continue;
            }
            match session_plugin(&file) {
                Ok(Some(fingerprint)) if valid(&name) => {
                    if let Ok(component) = compiled(&file) {
                        add_skills(&mut loaded, &file, &component);
                    }
                    loaded.sessions.push(Available { name, file, fingerprint });
                    continue;
                }
                Ok(Some(_)) => {
                    loaded.problems.push(format!("{}: a plugin's name (its file's) is letters, digits, `_` and `-`", file.display()));
                    continue;
                }
                Ok(None) => {}
                Err(why) => {
                    loaded.problems.push(format!("{}: {why}", file.display()));
                    continue;
                }
            }
            let opened = if name == "chat" { Err("`chat` is the name of tau's own session plugin".to_string()) } else { open(&file, &name, &taken) };
            match opened {
                Ok(plugin) => {
                    if let Ok(component) = compiled(&file) {
                        add_skills(&mut loaded, &file, &component);
                    }
                    loaded.plugins.push(plugin)
                }
                Err(why) => loaded.problems.push(format!("{}: {why}", file.display())),
            }
        }
    }
    for problem in &loaded.problems {
        eprintln!("tau: plugin {problem}");
    }
    loaded
}

/// Load the plugin in `file`, asking it for its tools; none may be called as one in `taken`.
fn open(file: &Path, name: &str, taken: &[String]) -> Result<Plugin, String> {
    if !valid(name) {
        return Err("a plugin's name (its file's) is letters, digits, `_` and `-`".into());
    }
    let component = compiled(file)?;
    // Linked against nothing: our interface is all there is.
    let pre = Linker::new(engine()).instantiate_pre(&component).and_then(wit::PluginPre::new).map_err(|e| format!("not a tau plugin: {e}"))?;
    let mut plugin = Plugin { name: name.to_string(), file: file.to_path_buf(), tools: vec![], pre };
    let tools = plugin.run(&AtomicBool::new(false), |plugin, store| plugin.call_tools(store))?;
    for tool in tools {
        let full = if tool.name == name { tool.name.clone() } else { format!("{name}_{}", tool.name) };
        if !valid(&tool.name) || full.len() > 64 {
            return Err(format!("tool `{}`: a tool's name is letters, digits, `_` and `-`, and (with the plugin's) 64 at most", tool.name));
        }
        if taken.contains(&full) || plugin.tools.iter().any(|t| t.name == full) {
            return Err(format!("there's a tool `{full}` already"));
        }
        let schema: Value = serde_json::from_str(&tool.input_schema).map_err(|e| format!("tool `{}`: its input schema isn't JSON: {e}", tool.name))?;
        if schema["type"] != "object" {
            return Err(format!("tool `{}`: its input schema is of an object", tool.name));
        }
        plugin.tools.push(Tool { name: full, own: tool.name, description: tool.description, schema });
    }
    Ok(plugin)
}

fn add_skills(loaded: &mut Loaded, file: &Path, component: &Component) {
    for skill in skills(component) {
        if !valid(&skill.name) || skill.description.trim().is_empty() {
            loaded.problems.push(format!("{}: skill `{}` needs a name of letters, digits, `_` and `-`, and a description", file.display(), skill.name));
        } else if loaded.skills.iter().any(|had| had.name == skill.name) {
            loaded.problems.push(format!("{}: there's a skill `{}` already", file.display(), skill.name));
        } else {
            loaded.skills.push(skill);
        }
    }
}

fn skills(component: &Component) -> Vec<Skill> {
    let mut store = store(Arc::new(AtomicBool::new(false)));
    let Ok(instance) = Linker::new(engine()).instantiate(&mut store, component) else { return vec![] };
    let Ok(skills) = instance.get_typed_func::<(), (Vec<Skill>,)>(&mut store, "skills") else { return vec![] };
    skills.call(&mut store, ()).map(|(skills,)| skills).unwrap_or_default()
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

fn valid(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// The component in `file`, compiled: from the cache if it's been before, and into it if not.
fn compiled(file: &Path) -> Result<Component, String> {
    compiled_bytes(std::fs::read(file).map_err(|e| format!("can't read it: {e}"))?)
}

fn compiled_bytes(bytes: Vec<u8>) -> Result<Component, String> {
    let mut hash = DefaultHasher::new();
    bytes.hash(&mut hash);
    engine().precompile_compatibility_hash().hash(&mut hash);
    let cached = home().map(|h| h.join("cache/plugins").join(format!("{:016x}.cwasm", hash.finish())));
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

