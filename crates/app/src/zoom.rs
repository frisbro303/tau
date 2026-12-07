//! Zoom: everything bigger or smaller, ⌘+ / ⌘− / ⌘0, each session at its own, and remembered
//! for a saved one (`~/.tau/settings.json`, `zooms` by session). After joel's. Sizes in the
//! views go through [`px`], and the rem (which the spacing and `text_xs` and the like are
//! measured in) follows along: see [`apply`]. Replies are typeset at the size they're shown,
//! so they stay sharp.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use gpui::{App, KeyBinding, Pixels, Window, actions};

actions!(zoom, [ZoomIn, ZoomOut, ActualSize]);

const DEFAULT: f32 = 1.0;
const STEP: f32 = 0.1;
const RANGE: (f32, f32) = (0.5, 3.0);

static ZOOM: AtomicU32 = AtomicU32::new(0);

struct Zooms {
    shown: Option<(u64, Option<u64>)>,
    live: Option<HashMap<u64, f32>>,
    saved: BTreeMap<u64, f32>,
}

static ZOOMS: Mutex<Zooms> = Mutex::new(Zooms { shown: None, live: None, saved: BTreeMap::new() });

fn zooms() -> std::sync::MutexGuard<'static, Zooms> {
    ZOOMS.lock().unwrap_or_else(|e| e.into_inner())
}

/// How far the window is zoomed, for the session shown: 1 is 100%.
pub fn get() -> f32 {
    match ZOOM.load(Ordering::Relaxed) {
        0 => DEFAULT,
        bits => f32::from_bits(bits),
    }
}

/// `v` pixels, zoomed.
pub fn px(v: f32) -> Pixels {
    gpui::px(v * get())
}

pub fn show(instance: u64, session: Option<u64>) {
    let mut zooms = zooms();
    if zooms.shown == Some((instance, session)) {
        return;
    }
    zooms.shown = Some((instance, session));
    let live = zooms.live.as_ref().and_then(|live| live.get(&instance)).copied();
    let z = match (live, session) {
        (Some(z), Some(session)) => {
            if keep(&mut zooms.saved, session, z) {
                save(&zooms.saved);
            }
            z
        }
        (Some(z), None) => z,
        (None, session) => session.and_then(|session| zooms.saved.get(&session)).copied().unwrap_or(DEFAULT),
    };
    zooms.live.get_or_insert_default().insert(instance, z);
    ZOOM.store(z.to_bits(), Ordering::Relaxed);
}

/// The window's rem, zoomed: call at the top of a window's render.
pub fn apply(window: &mut Window) {
    let rem = gpui::px(16. * get());
    if window.rem_size() != rem {
        window.set_rem_size(rem);
    }
}

fn settings_file() -> Option<std::path::PathBuf> {
    Some(std::env::home_dir()?.join(".tau/settings.json"))
}

/// What was set last time.
pub fn load() {
    let read = settings_file().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());
    let Some(saved) = read.as_ref().and_then(|read| read.get("zooms")?.as_object()) else { return };
    zooms().saved = saved
        .iter()
        .filter_map(|(session, z)| Some((session.parse().ok()?, (z.as_f64()? as f32).clamp(RANGE.0, RANGE.1))))
        .collect();
}

fn keep(saved: &mut BTreeMap<u64, f32>, session: u64, z: f32) -> bool {
    let was = match z == DEFAULT {
        true => saved.remove(&session),
        false => saved.insert(session, z),
    };
    was.unwrap_or(DEFAULT) != z
}

fn save(saved: &BTreeMap<u64, f32>) {
    let Some(file) = settings_file() else { return };
    let mut settings =
        std::fs::read_to_string(&file).ok().and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()).unwrap_or_else(|| serde_json::json!({}));
    let round = |z: f32| serde_json::json!((z as f64 * 100.).round() / 100.);
    settings["zooms"] = serde_json::Value::Object(saved.iter().map(|(session, &z)| (session.to_string(), round(z))).collect());
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    std::fs::write(&file, serde_json::to_string_pretty(&settings).unwrap_or_default()).ok();
}

fn set(z: f32, cx: &mut App) {
    // Rounded to the step, so in and out come back to where they were.
    let z = ((z / STEP).round() * STEP).clamp(RANGE.0, RANGE.1);
    ZOOM.store(z.to_bits(), Ordering::Relaxed);
    let mut zooms = zooms();
    let Some((instance, session)) = zooms.shown else { return cx.refresh_windows() };
    zooms.live.get_or_insert_default().insert(instance, z);
    if let Some(session) = session
        && keep(&mut zooms.saved, session, z)
    {
        save(&zooms.saved);
    }
    drop(zooms);
    cx.refresh_windows();
}

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-=", ZoomIn, None),
        KeyBinding::new("cmd-+", ZoomIn, None),
        KeyBinding::new("cmd-shift-=", ZoomIn, None),
        KeyBinding::new("cmd--", ZoomOut, None),
        KeyBinding::new("cmd-0", ActualSize, None),
    ]);
    cx.on_action(|_: &ZoomIn, cx| set(get() + STEP, cx));
    cx.on_action(|_: &ZoomOut, cx| set(get() - STEP, cx));
    cx.on_action(|_: &ActualSize, cx| set(DEFAULT, cx));
}
