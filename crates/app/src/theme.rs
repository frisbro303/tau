//! Pi's themes, dark and light, following the system's appearance as it changes.
//! Pi gives them in OKHSL (`dist/modes/interactive/theme/{dark,light}.json`); these
//! are the same colors in sRGB.

use gpui::{App, Global, Hsla, SharedString, Window, WindowAppearance, rgb};

#[derive(Clone, Debug)]
pub struct Theme {
    /// Pi's `pageBg`.
    pub background: Hsla,
    /// Behind the prompt and the status bar: pi's `cardBg`.
    pub surface: Hsla,
    pub user_message: Hsla,
    pub tool_pending: Hsla,
    pub tool_success: Hsla,
    pub tool_error: Hsla,
    pub foreground: Hsla,
    pub muted_foreground: Hsla,
    pub dim: Hsla,
    pub border: Hsla,
    /// Pi's violet.
    pub accent: Hsla,
    pub danger: Hsla,
    pub cursor_insert: Hsla,
    pub selection: Hsla,
    pub ui_font: SharedString,
    pub mono_font: SharedString,
}

impl Global for Theme {}

pub fn theme(cx: &App) -> &Theme {
    cx.global::<Theme>()
}

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

fn dark() -> Theme {
    Theme {
        background: c(0x21252c),
        surface: c(0x282c34),
        user_message: c(0x213b49),
        tool_pending: c(0x34383a),
        tool_success: c(0x224230),
        tool_error: c(0x5d2629),
        foreground: c(0xdee0e1),
        muted_foreground: c(0x9da5a9),
        dim: c(0x7e888e),
        border: c(0x768186),
        accent: c(0xa798d7),
        danger: c(0xeb7f80),
        cursor_insert: c(0xa798d7),
        selection: c(0x213b49),
        ui_font: ".SystemUIFont".into(),
        mono_font: "Menlo".into(),
    }
}

fn light() -> Theme {
    Theme {
        background: c(0xefeeee),
        surface: c(0xf7f6f6),
        user_message: c(0xdfe7ec),
        tool_pending: c(0xe4e5e6),
        tool_success: c(0xdee9e1),
        tool_error: c(0xeee2e1),
        foreground: c(0x3b3f41),
        muted_foreground: c(0x677176),
        dim: c(0x879095),
        border: c(0x9aa2a7),
        accent: c(0x7556bb),
        danger: c(0xcd1338),
        cursor_insert: c(0x7556bb),
        selection: c(0xdfe7ec),
        ui_font: ".SystemUIFont".into(),
        mono_font: "Menlo".into(),
    }
}

/// The half for `appearance`.
pub fn install(appearance: WindowAppearance, cx: &mut App) {
    let dark_now = matches!(appearance, WindowAppearance::Dark | WindowAppearance::VibrantDark);
    cx.set_global(if dark_now { dark() } else { light() });
}

/// Switch halves when the system's appearance does.
pub fn observe(window: &mut Window) {
    window
        .observe_window_appearance(|window, cx| {
            install(window.appearance(), cx);
            window.refresh();
        })
        .detach();
}
