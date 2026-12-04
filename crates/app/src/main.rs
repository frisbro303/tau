//! Tau: a small coding agent, in a window. τ = 2π: pi, twice over.
//!
//! - [`workspace`]: the window: the open sessions, and switching between them
//! - [`session`]: a session: hosts its plugin, and draws the conversation, the prompt and
//!   the status bar. What passes between is `tau-protocol`.
//! - `tau_agent::sandboxed`: session plugins, in WebAssembly, chat (`plugins/chat`) among them
//! - [`typeset`]: the agent's replies, written in Typst, typeset as they come
//! - [`pick`]: selecting text in them, and following their links
//! - [`ui`]: shared widgets
//! - [`theme`]: colors and fonts
//! - [`zoom`]: everything bigger or smaller

mod nodes;
mod pick;
mod session;
mod theme;
mod transcript;
mod typeset;
mod ui;
mod workspace;
mod zoom;

use gpui::{AppContext as _, Application, Bounds, KeyBinding, Menu, MenuItem, TitlebarOptions, WindowBounds, WindowOptions, actions, px, size};

actions!(tau, [Quit]);

fn main() {
    if let Some(store) = tau_agent::session::Store::new() {
        store.adopt();
    }
    // Compiled ahead, so the first session needn't wait for it.
    std::thread::spawn(|| {
        for name in tau_agent::sandboxed::SHIPPED {
            if let Ok(wasm) = std::fs::read(tau_agent::sandboxed::ours(name).file) {
                drop(tau_agent::plugins::Resident::open(&wasm));
            }
        }
    });

    Application::new().run(move |cx| {
        dock_icon();
        theme::install(cx.window_appearance(), cx);
        ui::text_field::bind_keys(cx);
        zoom::load();
        zoom::bind_keys(cx);
        session::bind_keys(cx);
        workspace::bind_keys(cx);
        cx.on_action(|_: &Quit, cx| {
            tau_agent::jobs::kill_all();
            cx.quit();
        });
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.set_menus(vec![
            Menu { name: "Tau".into(), items: vec![MenuItem::action("Quit Tau", Quit)] },
            Menu {
                name: "Session".into(),
                items: vec![
                    MenuItem::action("New Session", workspace::NewSession),
                    MenuItem::action("Open Session…", workspace::FindSession),
                    MenuItem::action("Close Session", workspace::CloseSession),
                ],
            },
            Menu {
                name: "View".into(),
                items: vec![
                    MenuItem::action("Zoom In", zoom::ZoomIn),
                    MenuItem::action("Zoom Out", zoom::ZoomOut),
                    MenuItem::action("Actual Size", zoom::ActualSize),
                ],
            },
        ]);
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                tau_agent::jobs::kill_all();
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(860.), px(780.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some("tau".into()), ..Default::default() }),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            theme::observe(window);
            cx.new(|cx| workspace::Workspace::new(window, cx))
        })
        .expect("the window opens");
        // Replies are typeset in the background: when one is ready, the windows redraw to show it.
        let mut ready = typeset::ready();
        cx.spawn(async move |cx| {
            use futures::StreamExt as _;
            while ready.next().await.is_some() {
                if typeset::take_dirty() && cx.update(|cx| cx.refresh_windows()).is_err() {
                    break;
                }
                cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
            }
        })
        .detach();
        cx.activate(true);
    });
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
