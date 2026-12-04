//! Plugins: WebAssembly components (`wit/plugin.wit`) that give the model more tools,
//! whichever provider runs it.
//!
//! They're the `.wasm` files in `~/.tau/plugins/` and in the project's `.tau/plugins/`
//! (a plugin's name is its file's), loaded in the background as the agent starts
//! ([`start`]). Each is compiled once: the machine code's kept in `~/.tau/cache/plugins/`,
//! keyed by the file and the engine, so later starts only map it in.
//!
//! A plugin runs sandboxed. It sees the project's folder, read-only, and nothing else:
//! no network, no environment, no other files. More is granted per plugin in
//! `~/.tau/settings.json`, and only there (not in the project):
//!
//! ```json
//! { "plugins": { "count": { "write": true, "network": true } } }
//! ```
//!
//! Each call gets a fresh instance, with a gigabyte of memory at most, and is stopped
//! when the user stops the turn or after [`TIMEOUT`].

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use wasmtime::component::{Component, Linker, ResourceTable};
use wasmtime::{Config, Engine, Store, StoreLimits, StoreLimitsBuilder, UpdateDeadline};
use wasmtime_wasi::p2::pipe::MemoryOutputPipe;
use wasmtime_wasi::{FsPerms, WasiCtx, WasiCtxView, WasiView};

mod wit {
    wasmtime::component::bindgen!({ path: "../../wit", world: "plugin" });
}

/// How long a call may run.
pub const TIMEOUT: Duration = Duration::from_secs(120);
/// The most memory a call may have.
const MEMORY: usize = 1 << 30;
/// How often a running plugin's checked on: how soon it's stopped.
const TICK: Duration = Duration::from_millis(50);
/// How much of what a plugin writes to stderr is kept, to show when it fails.
const STDERR: usize = 64 * 1024;

/// What a plugin may do beyond reading the project.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Grants {
    /// Write in the project's folder.
    pub write: bool,
    /// Reach the network: any address, and look names up.
    pub network: bool,
}

/// A plugin, loaded.
pub struct Plugin {
    pub name: String,
    pub file: PathBuf,
    pub grants: Grants,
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
    pub problems: Vec<String>,
}

/// The project they're loaded for, once [`start`]ed.
static PROJECT: OnceLock<PathBuf> = OnceLock::new();
static LOADED: OnceLock<Loaded> = OnceLock::new();
static NONE: Loaded = Loaded { plugins: Vec::new(), problems: Vec::new() };

/// Load the plugins for the project at `cwd`, in the background. Only the first call counts.
pub fn start(cwd: &Path) {
    if PROJECT.set(cwd.to_path_buf()).is_ok() {
        let _ = std::thread::Builder::new().name("tau-plugins".into()).spawn(|| {
            loaded();
        });
    }
}

/// The plugins, waiting for them if they're still loading; none if not [`start`]ed.
pub fn loaded() -> &'static Loaded {
    match PROJECT.get() {
        Some(cwd) => LOADED.get_or_init(|| {
            let dirs: Vec<PathBuf> = home().map(|h| h.join("plugins")).into_iter().chain([cwd.join(".tau/plugins")]).collect();
            load(&dirs, cwd, &granted())
        }),
        None => &NONE,
    }
}

/// The plugins, if they've loaded (none if not [`start`]ed): without waiting.
pub fn ready() -> Option<&'static Loaded> {
    if PROJECT.get().is_none() { Some(&NONE) } else { LOADED.get() }
}

/// What's loaded, and what isn't and why, for the user.
pub fn report(loaded: &Loaded) -> String {
    let mut out: Vec<String> = loaded
        .plugins
        .iter()
        .map(|p| {
            let tools: Vec<&str> = p.tools.iter().map(|t| t.name.as_str()).collect();
            let may = match (p.grants.write, p.grants.network) {
                (false, false) => "reads the project",
                (true, false) => "reads and writes the project",
                (false, true) => "reads the project, uses the network",
                (true, true) => "reads and writes the project, uses the network",
            };
            format!("{}: {} ({may}; {})", p.name, tools.join(", "), p.file.display())
        })
        .collect();
    out.extend(loaded.problems.iter().map(|p| format!("Not loaded: {p}")));
    if out.is_empty() { "There are no plugins: they're the .wasm files in ~/.tau/plugins/ and the project's .tau/plugins/.".into() } else { out.join("\n") }
}

/// Their tools, as the API wants them described.
pub fn schema() -> Vec<Value> {
    loaded().plugins.iter().flat_map(|p| &p.tools).map(|t| json!({ "name": t.name, "description": t.description, "input_schema": t.schema })).collect()
}

/// Run plugin tool `name`, if there's one: what it says, or the error the model's shown.
pub fn call(name: &str, input: &Value, cwd: &Path, cancel: &AtomicBool) -> Option<Result<String, String>> {
    let (plugin, tool) = find(&loaded().plugins, name)?;
    Some(plugin.call(&tool.own, input, cwd, cancel))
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
    /// Run its tool `own` on `input`, in the project at `cwd`.
    pub fn call(&self, own: &str, input: &Value, cwd: &Path, cancel: &AtomicBool) -> Result<String, String> {
        let input = input.to_string();
        match self.run(cwd, cancel, |plugin, store| plugin.call_call(store, own, &input))? {
            Ok(out) => Ok(crate::tools::head(&out)),
            Err(out) => Err(crate::tools::head(&out)),
        }
    }

    /// Do `f` with a fresh instance, in a store of its own; stopped if `cancel` is set or
    /// it runs out of time. Why it failed, with what it wrote to stderr, if it did.
    fn run<R>(&self, cwd: &Path, cancel: &AtomicBool, f: impl FnOnce(&wit::Plugin, &mut Store<State>) -> wasmtime::Result<R>) -> Result<R, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let stderr = MemoryOutputPipe::new(STDERR);
        let mut store = store(cwd, self.grants, stop.clone(), stderr.clone())?;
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
        result.map_err(|e| {
            let why = match (store.data().why, e.downcast_ref::<wasmtime::Trap>()) {
                (Some(why), _) => why.to_string(),
                (None, Some(trap)) => format!("it crashed: {trap}"),
                (None, None) => e.to_string(),
            };
            let said = String::from_utf8_lossy(&stderr.contents()).trim().to_string();
            if said.is_empty() { why } else { format!("{said}\n[{why}]") }
        })
    }
}

/// What a call's store holds.
struct State {
    ctx: WasiCtx,
    table: ResourceTable,
    limits: StoreLimits,
    /// Set when the user stops the turn.
    stop: Arc<AtomicBool>,
    deadline: Instant,
    /// Why it was interrupted, if it was.
    why: Option<&'static str>,
}

impl WasiView for State {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView { ctx: &mut self.ctx, table: &mut self.table }
    }
}

/// The engine every plugin runs on, its clock ticking on a thread of its own.
fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut config = Config::new();
        config.epoch_interruption(true);
        // What a plugin wrote to stderr says more than wasm's function numbers.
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

/// What plugins are linked against: WASI, and nothing else.
fn linker() -> &'static Linker<State> {
    static LINKER: OnceLock<Linker<State>> = OnceLock::new();
    LINKER.get_or_init(|| {
        let mut linker = Linker::new(engine());
        wasmtime_wasi::p2::add_to_linker_sync(&mut linker).expect("WASI links once");
        linker
    })
}

/// A store for one call: the project's folder (and only it, at `.` and at its own path),
/// what's granted, and the checks that stop it.
fn store(cwd: &Path, grants: Grants, stop: Arc<AtomicBool>, stderr: MemoryOutputPipe) -> Result<Store<State>, String> {
    let mut wasi = WasiCtx::builder();
    let perms = if grants.write { FsPerms::ReadWrite } else { FsPerms::ReadOnly };
    let opened = |e| format!("can't open {} for the plugin: {e}", cwd.display());
    wasi.preopened_dir(cwd, ".", perms).map_err(opened)?;
    if let Some(path) = cwd.to_str() {
        wasi.preopened_dir(cwd, path, perms).map_err(opened)?;
    }
    wasi.stderr(stderr);
    if grants.network {
        wasi.inherit_network().allow_ip_name_lookup(true);
    }
    let state = State {
        ctx: wasi.build(),
        table: ResourceTable::new(),
        limits: StoreLimitsBuilder::new().memory_size(MEMORY).build(),
        stop,
        deadline: Instant::now() + TIMEOUT,
        why: None,
    };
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
    Ok(store)
}

/// `~/.tau`.
fn home() -> Option<PathBuf> {
    std::env::home_dir().map(|h| h.join(".tau"))
}

/// What `~/.tau/settings.json` grants, by plugin.
pub fn granted() -> HashMap<String, Grants> {
    let Some(settings) = home().and_then(|h| std::fs::read_to_string(h.join("settings.json")).ok()) else { return HashMap::new() };
    let Ok(settings) = serde_json::from_str::<Value>(&settings) else { return HashMap::new() };
    let Some(plugins) = settings["plugins"].as_object() else { return HashMap::new() };
    plugins.iter().map(|(name, g)| (name.clone(), Grants { write: g["write"] == true, network: g["network"] == true })).collect()
}

/// Every plugin in `dirs`, in order, the first of a name winning, for the project at `cwd`,
/// with what's `granted` each.
pub fn load(dirs: &[PathBuf], cwd: &Path, grants: &HashMap<String, Grants>) -> Loaded {
    let mut loaded = Loaded::default();
    let mut seen: Vec<PathBuf> = vec![];
    for dir in dirs {
        // The project's own folder may be home's.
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
            let opened = if loaded.plugins.iter().any(|p| p.name == name) {
                Err(format!("there's a plugin `{name}` already"))
            } else {
                open(&file, &name, grants.get(&name).copied().unwrap_or_default(), cwd, &taken)
            };
            match opened {
                Ok(plugin) => loaded.plugins.push(plugin),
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
fn open(file: &Path, name: &str, grants: Grants, cwd: &Path, taken: &[String]) -> Result<Plugin, String> {
    if !valid(name) {
        return Err("a plugin's name (its file's) is letters, digits, `_` and `-`".into());
    }
    let component = compiled(file)?;
    let pre = linker().instantiate_pre(&component).and_then(wit::PluginPre::new).map_err(|e| format!("not a tau plugin: {e}"))?;
    let mut plugin = Plugin { name: name.to_string(), file: file.to_path_buf(), grants, tools: vec![], pre };
    let tools = plugin.run(cwd, &AtomicBool::new(false), |plugin, store| plugin.call_tools(store))?;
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

fn valid(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// The component in `file`, compiled: from the cache if it's been before, and into it if not.
fn compiled(file: &Path) -> Result<Component, String> {
    let bytes = std::fs::read(file).map_err(|e| format!("can't read it: {e}"))?;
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
