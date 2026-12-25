use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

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
pub(super) const TICK: Duration = Duration::from_millis(50);

const ANSWER: Duration = Duration::from_secs(10);

/// Why a call that took too long was stopped.
pub const TIMED_OUT: &str = "timed out";

const ANOTHER_TAU: &str = "it was built for another version of tau: relaunch tau, or build it again";

pub struct Resident {
    pub(super) store: Store<State>,
    app: app_wit::App,
    /// How long it may take to answer.
    pub(super) patience: Duration,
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

/// What a call's store holds.
pub(super) struct State {
    limits: StoreLimits,
    /// Set when the user stops the turn.
    pub(super) stop: Arc<AtomicBool>,
    deadline: Instant,
    /// Why it was interrupted, if it was.
    why: Option<&'static str>,
}

/// The engine every plugin runs on, its clock ticking on a thread of its own.
pub(super) fn engine() -> &'static Engine {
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

pub(super) fn compiled_bytes(bytes: Vec<u8>) -> Result<Component, String> {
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
