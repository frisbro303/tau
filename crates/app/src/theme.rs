//! Pi's themes, dark and light, following the system's appearance as it changes.
//! Pi gives them in OKHSL (`dist/modes/interactive/theme/{dark,light}.json`); these
//! are the same colors in sRGB.

use gpui::{App, Global, Hsla, Pixels, SharedString, Window, WindowAppearance, px, rgb};

use crate::syntax::Kind;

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
    pub mono_size: Pixels,
    /// Quieter than muted: list marks, notes.
    pub faint: Hsla,
    /// Behind code blocks and inline code.
    pub code_bg: Hsla,
    pub heading: Hsla,
    pub link: Hsla,
    pub inline_code: Hsla,
    /// Code's colors: comment, keyword, function, string, number (constant), type.
    pub syntax: [Hsla; 6],
}

impl Theme {
    /// The color of code of `kind`.
    pub fn code(&self, kind: Kind) -> Hsla {
        self.syntax[match kind {
            Kind::Comment => 0,
            Kind::Keyword => 1,
            Kind::Function => 2,
            Kind::String => 3,
            Kind::Constant => 4,
            Kind::Type => 5,
        }]
    }
}

impl Global for Theme {}

pub fn theme(cx: &App) -> &Theme {
    cx.global::<Theme>()
}

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// What both halves share.
fn fonts() -> (SharedString, SharedString, Pixels) {
    (".SystemUIFont".into(), "Menlo".into(), px(12.5))
}

pub fn dark() -> Theme {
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
        faint: c(0x7e888e),
        code_bg: c(0x282c34),
        heading: c(0xcd9a1f),
        link: c(0x6aadd0),
        inline_code: c(0xa798d7),
        syntax: [c(0x9da5a9), c(0x6aadd0), c(0xcd9a1f), c(0xde8d59), c(0x62b88b), c(0xa798d7)],
        ui_font: fonts().0,
        mono_font: fonts().1,
        mono_size: fonts().2,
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
        faint: c(0x879095),
        code_bg: c(0xf7f6f6),
        heading: c(0x8f6801),
        link: c(0x2f7899),
        inline_code: c(0x7556bb),
        syntax: [c(0x677176), c(0x2f7899), c(0x8f6801), c(0xa55416), c(0x277f56), c(0x7556bb)],
        ui_font: fonts().0,
        mono_font: fonts().1,
        mono_size: fonts().2,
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
