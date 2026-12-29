//! Tau: a small coding agent, in a window. τ = 2π: pi, twice over.
//!
//! The window, drawn with gpui; what's in it is the host's (`tau_host`): the tree of plugin
//! instances, the manager at the root.
//!
//! - [`screen`]: the tree drawn: what each instance lays out, its blocks and fields
//! - [`nodes`], [`style`], [`draw`], [`events`]: the protocol's nodes drawn, styled, and told
//!   what happens to them; [`graph`] its graphs
//! - [`transcript`]: the blocks, laid out and scrolled
//! - [`typeset`]: the Typst in them, typeset as it comes; [`pick`] selects it and follows its
//!   links, [`hover`] says what's under the pointer in code
//! - [`ui`]: tau's own widgets: fields, the editor, scrollbars
//! - [`theme`]: colors and fonts; [`zoom`]: everything bigger or smaller

mod draw;
mod events;
mod graph;
mod hover;
mod nodes;
mod pick;
mod screen;
mod style;
mod theme;
mod transcript;
mod typeset;
mod ui;
mod zoom;

use tau_typeset::syntax;

use gpui::{AppContext as _, Bounds, KeyBinding, Menu, MenuItem, TaskExt as _, TitlebarOptions, WindowBounds, WindowOptions, actions, px, size};

actions!(tau, [Quit]);

pub fn keymap(cx: &mut gpui::App, shortcuts: &[String]) {
    cx.clear_key_bindings();
    ui::text_field::bind_keys(cx);
    zoom::bind_keys(cx);
    screen::bind_keys(cx, shortcuts);
    cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
}

fn main() {
    std::thread::spawn(compile_plugins);
    gpui_platform::application().run(move |cx| {
        dock_icon();
        option_shift_tab();
        theme::install(cx.window_appearance(), cx);
        cx.text_system().add_fonts(typst_assets::fonts().map(std::borrow::Cow::Borrowed).collect()).ok();
        zoom::load();
        typeset::init();
        keymap(cx, &[]);
        screen::intercept(cx);
        cx.on_action(|_: &Quit, cx| {
            cx.quit();
        });
        cx.set_menus(menus());
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        open_window(cx);
        redraw_when_typeset(cx);
        cx.activate(true);
    });
}

// Compiled ahead, so the first session needn't wait for it.
fn compile_plugins() {
    for name in tau_host::plugins::SHIPPED {
        if let Ok(wasm) = std::fs::read(tau_host::plugins::ours(name).file) {
            drop(tau_host::plugins::Resident::open(&wasm));
        }
    }
}

fn menus() -> Vec<Menu> {
    vec![
        Menu { name: "Tau".into(), items: vec![MenuItem::action("Quit Tau", Quit)], disabled: false },
        Menu {
            name: "Session".into(),
            items: vec![
                MenuItem::action("New Session", screen::Shortcut { keys: "cmd-t".into() }),
                MenuItem::action("Open Session…", screen::Shortcut { keys: "cmd-p".into() }),
                MenuItem::action("Commands…", screen::Shortcut { keys: "cmd-shift-p".into() }),
                MenuItem::action("Close Session", screen::Shortcut { keys: "cmd-w".into() }),
            ],
            disabled: false,
        },
        Menu {
            name: "View".into(),
            items: vec![
                MenuItem::action("Zoom In", zoom::ZoomIn),
                MenuItem::action("Zoom Out", zoom::ZoomOut),
                MenuItem::action("Actual Size", zoom::ActualSize),
            ],
            disabled: false,
        },
    ]
}

/// The window's title: `tau`, and with `TAU_LABEL`, that beside it, to tell a build being tried
/// from the one in use.
fn title() -> String {
    match std::env::var("TAU_LABEL") {
        Ok(label) if !label.trim().is_empty() => format!("tau — {}", label.trim()),
        _ => "tau".into(),
    }
}

fn open_window(cx: &mut gpui::App) {
    let bounds = Bounds::centered(None, size(px(860.), px(780.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions { title: Some(title().into()), ..Default::default() }),
        ..Default::default()
    };
    cx.open_window(options, |window, cx| {
        theme::observe(window);
        cx.new(|cx| screen::Tau::window(window, cx))
    })
    .detach_and_log_err(cx);
}

// Replies are typeset in the background: when one is ready, the windows redraw to show it.
fn redraw_when_typeset(cx: &mut gpui::App) {
    let mut ready = typeset::ready();
    cx.spawn(async move |cx| {
        use futures::StreamExt as _;
        while ready.next().await.is_some() {
            if typeset::take_dirty() {
                cx.update(|cx| cx.refresh_windows());
            }
            let unused = typeset::unused();
            if !unused.is_empty() {
                cx.update(|cx| drop_images(&unused, cx));
            }
            cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
        }
    })
    .detach();
}

fn drop_images(unused: &[std::sync::Arc<gpui::RenderImage>], cx: &mut gpui::App) {
    for handle in cx.windows() {
        handle
            .update(cx, |_, window, _| {
                for image in unused {
                    window.drop_image(image.clone()).ok();
                }
            })
            .ok();
    }
}

/// The Dock's icon: τ (`assets/icon.png`, drawn by `script/icon.swift`). In the app bundle
/// it's the bundle's; run as it is (`cargo run`), it's set here.
#[cfg(target_os = "macos")]
// objc 0.2's macros test a `cargo-clippy` feature of their own.
#[allow(unexpected_cfgs)]
fn dock_icon() {
    use objc::runtime::Object;
    use objc::{class, msg_send, sel, sel_impl};
    const ICON: &[u8] = include_bytes!("../assets/icon.png");
    // SAFETY: plain AppKit calls on the main thread, with the image's bytes alive throughout.
    unsafe {
        let data: *mut Object = msg_send![class!(NSData), dataWithBytes: ICON.as_ptr() length: ICON.len()];
        let image: *mut Object = msg_send![class!(NSImage), alloc];
        let image: *mut Object = msg_send![image, initWithData: data];
        if image.is_null() {
            return;
        }
        let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, setApplicationIconImage: image];
    }
}

#[cfg(not(target_os = "macos"))]
fn dock_icon() {}

#[cfg(target_os = "macos")]
#[allow(unexpected_cfgs)]
fn option_shift_tab() {
    use block::ConcreteBlock;
    use objc::runtime::{BOOL, Object};
    use objc::{Encode, Encoding, class, msg_send, sel, sel_impl};
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: f64,
        y: f64,
    }
    unsafe impl Encode for Point {
        fn encode() -> Encoding {
            unsafe { Encoding::from_str("{CGPoint=dd}") }
        }
    }
    const KEY_DOWN: u64 = 10;
    const TAB: u16 = 48;
    const SHIFT: u64 = 1 << 17;
    const CONTROL: u64 = 1 << 18;
    const OPTION: u64 = 1 << 19;
    const COMMAND: u64 = 1 << 20;
    let handler = ConcreteBlock::new(|event: *mut Object| -> *mut Object {
        unsafe {
            let code: u16 = msg_send![event, keyCode];
            let flags: u64 = msg_send![event, modifierFlags];
            if code != TAB || flags & (SHIFT | OPTION) != SHIFT | OPTION || flags & (CONTROL | COMMAND) != 0 {
                return event;
            }
            let tab: *mut Object = msg_send![class!(NSString), stringWithUTF8String: c"\t".as_ptr()];
            let location: Point = msg_send![event, locationInWindow];
            let timestamp: f64 = msg_send![event, timestamp];
            let window: isize = msg_send![event, windowNumber];
            let repeat: BOOL = msg_send![event, isARepeat];
            let nil: *mut Object = std::ptr::null_mut();
            let plain: *mut Object = msg_send![class!(NSEvent), keyEventWithType: KEY_DOWN location: location modifierFlags: flags timestamp: timestamp windowNumber: window context: nil characters: tab charactersIgnoringModifiers: tab isARepeat: repeat keyCode: code];
            if plain.is_null() { event } else { plain }
        }
    })
    .copy();
    unsafe {
        let _: *mut Object = msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: 1u64 << KEY_DOWN handler: &*handler];
    }
    std::mem::forget(handler);
}

#[cfg(not(target_os = "macos"))]
fn option_shift_tab() {}
