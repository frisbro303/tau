//! Zoom: everything bigger or smaller, ⌘+ / ⌘− / ⌘0, the same in every session, and remembered
//! (`~/.tau/settings.json`, `zoom`). After joel's. Sizes in the
//! views go through [`px`], and the rem (which the spacing and `text_xs` and the like are
//! measured in) follows along: see [`apply`]. Replies are typeset at the size they're shown,
//! so they stay sharp.

use std::sync::atomic::{AtomicU32, Ordering};

use gpui::{App, KeyBinding, Pixels, Window, actions};

actions!(zoom, [ZoomIn, ZoomOut, ActualSize]);

const DEFAULT: f32 = 1.0;
const STEP: f32 = 0.1;
const RANGE: (f32, f32) = (0.5, 3.0);

static ZOOM: AtomicU32 = AtomicU32::new(0);

/// How far tau is zoomed: 1 is 100%.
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

/// The window's rem, zoomed: call at the top of a window's render.
pub fn apply(window: &mut Window) {
    let rem = gpui::px(16. * get());
    if window.rem_size() != rem {
        window.set_rem_size(rem);
    }
}

/// What was set last time.
pub fn load() {
    if let Some(z) = tau_config::settings().zoom {
        ZOOM.store(z.clamp(RANGE.0, RANGE.1).to_bits(), Ordering::Relaxed);
    }
}

fn save(z: f32) {
    tau_config::change(|all| {
        all.remove("zooms");
        all.insert("zoom".into(), serde_json::json!((z as f64 * 100.).round() / 100.));
    });
}

fn set(z: f32, cx: &mut App) {
    // Rounded to the step, so in and out come back to where they were.
    let z = ((z / STEP).round() * STEP).clamp(RANGE.0, RANGE.1);
    ZOOM.store(z.to_bits(), Ordering::Relaxed);
    save(z);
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
