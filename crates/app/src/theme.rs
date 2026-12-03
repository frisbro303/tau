//! Gruvbox, light or dark as the system is at launch: just the colors the UI draws with.

use gpui::{App, Global, Hsla, SharedString, WindowAppearance, rgb};

#[derive(Clone, Debug)]
pub struct Theme {
    pub background: Hsla,
    /// Behind the prompt and the status bar.
    pub surface: Hsla,
    /// Behind what the user said, and tools' output.
    pub raised: Hsla,
    pub foreground: Hsla,
    pub muted_foreground: Hsla,
    pub border: Hsla,
    pub accent: Hsla,
    pub danger: Hsla,
    pub success: Hsla,
    pub cursor_insert: Hsla,
    pub selection: Hsla,
    pub ui_font: SharedString,
    pub mono_font: SharedString,
}

impl Global for Theme {}

pub fn theme(cx: &App) -> &Theme {
    cx.global::<Theme>()
}

pub fn install(appearance: WindowAppearance, cx: &mut App) {
    let dark = matches!(appearance, WindowAppearance::Dark | WindowAppearance::VibrantDark);
    let c = |hex: u32| -> Hsla { rgb(hex).into() };
    let theme = if dark {
        Theme {
            background: c(0x282828),
            surface: c(0x1d2021),
            raised: c(0x3c3836),
            foreground: c(0xebdbb2),
            muted_foreground: c(0x928374),
            border: c(0x504945),
            accent: c(0x83a598),
            danger: c(0xfb4934),
            success: c(0xb8bb26),
            cursor_insert: c(0xebdbb2),
            selection: c(0x504945),
            ui_font: ".SystemUIFont".into(),
            mono_font: "Menlo".into(),
        }
    } else {
        Theme {
            background: c(0xfbf1c7),
            surface: c(0xf2e5bc),
            raised: c(0xebdbb2),
            foreground: c(0x3c3836),
            muted_foreground: c(0x928374),
            border: c(0xd5c4a1),
            accent: c(0x076678),
            danger: c(0x9d0006),
            success: c(0x79740e),
            cursor_insert: c(0x3c3836),
            selection: c(0xd5c4a1),
            ui_font: ".SystemUIFont".into(),
            mono_font: "Menlo".into(),
        }
    };
    cx.set_global(theme);
}
