//! Zoom: everything bigger or smaller, ⌘+ / ⌘− / ⌘0, each view (the kind of session shown:
//! chat, editor, tutor…) at its own, and remembered (`~/.tau/settings.json`, `zooms` by view;
//! `zoom` for a view not zoomed yet). After joel's. Sizes in the views go through [`px`], and
//! the rem (which the spacing and `text_xs` and the like are measured in) follows along: see
//! [`apply`]. Replies are typeset at the size they're shown, so they stay sharp.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use gpui::{App, KeyBinding, Pixels, Window, actions};

actions!(zoom, [ZoomIn, ZoomOut, ActualSize]);

const DEFAULT: f32 = 1.0;
const STEP: f32 = 0.1;
const RANGE: (f32, f32) = (0.5, 3.0);

static ZOOM: AtomicU32 = AtomicU32::new(0);

#[derive(Default)]
struct Zooms {
    view: String,
    fallback: Option<f32>,
    by_view: BTreeMap<String, f32>,
}

impl Zooms {
    fn of(&self, view: &str) -> f32 {
        self.by_view.get(view).copied().or(self.fallback).unwrap_or(DEFAULT)
    }
}

static ZOOMS: Mutex<Zooms> = Mutex::new(Zooms { view: String::new(), fallback: None, by_view: BTreeMap::new() });

fn zooms() -> std::sync::MutexGuard<'static, Zooms> {
    ZOOMS.lock().unwrap_or_else(|e| e.into_inner())
}

/// How far the window is zoomed, for the view shown: 1 is 100%.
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

pub fn view(view: &str) {
    let mut zooms = zooms();
    if zooms.view != view {
        zooms.view = view.to_string();
        ZOOM.store(zooms.of(view).to_bits(), Ordering::Relaxed);
    }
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

fn clamp(z: f64) -> f32 {
    (z as f32).clamp(RANGE.0, RANGE.1)
}

/// What was set last time.
pub fn load() {
    let read = settings_file().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());
    let Some(read) = read else { return };
    let mut zooms = zooms();
    zooms.fallback = read.get("zoom").and_then(|z| z.as_f64()).map(clamp);
    if let Some(by_view) = read.get("zooms").and_then(|z| z.as_object()) {
        zooms.by_view = by_view.iter().filter_map(|(view, z)| Some((view.clone(), clamp(z.as_f64()?)))).collect();
    }
    let now = zooms.of(&zooms.view);
    ZOOM.store(now.to_bits(), Ordering::Relaxed);
}

fn set(z: f32, cx: &mut App) {
    // Rounded to the step, so in and out come back to where they were.
    let z = ((z / STEP).round() * STEP).clamp(RANGE.0, RANGE.1);
    let by_view = {
        let mut zooms = zooms();
        let view = zooms.view.clone();
        zooms.by_view.insert(view, z);
        zooms.by_view.clone()
    };
    ZOOM.store(z.to_bits(), Ordering::Relaxed);
    if let Some(file) = settings_file() {
        let mut settings =
            std::fs::read_to_string(&file).ok().and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()).unwrap_or_else(|| serde_json::json!({}));
        let round = |z: f32| serde_json::json!((z as f64 * 100.).round() / 100.);
        settings["zooms"] = serde_json::Value::Object(by_view.into_iter().map(|(view, z)| (view, round(z))).collect());
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).ok();
        }
        std::fs::write(&file, serde_json::to_string_pretty(&settings).unwrap_or_default()).ok();
    }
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
