//! Tau: a small coding agent, in a window. τ = 2π: pi, twice over.
//!
//! - [`chat`]: the window: the conversation, the prompt, and the status bar
//! - [`commands`]: the prompt's commands, and completing them
//! - [`typeset`]: the agent's replies, written in Typst, typeset as they come
//! - [`pick`]: selecting text in them, and following their links
//! - [`ui`]: shared widgets
//! - [`theme`]: colors and fonts
//! - [`zoom`]: everything bigger or smaller

mod chat;
mod commands;
mod pick;
mod theme;
mod typeset;
mod ui;
mod zoom;

use std::path::PathBuf;

use gpui::{AppContext as _, Application, Bounds, KeyBinding, Menu, MenuItem, TitlebarOptions, WindowBounds, WindowOptions, actions, px, size};

actions!(tau, [Quit]);

fn main() {
    // The project: the folder given, else where it's started from.
    let cwd = std::env::args_os().nth(1).map(PathBuf::from).filter(|p| p.is_dir()).or_else(|| std::env::current_dir().ok()).unwrap_or_else(|| "/".into());
    let cwd = cwd.canonicalize().unwrap_or(cwd);

    Application::new().run(move |cx| {
        theme::install(cx.window_appearance(), cx);
        ui::text_field::bind_keys(cx);
        zoom::load();
        zoom::bind_keys(cx);
        chat::bind_keys(cx);
        cx.on_action(|_: &Quit, cx| {
            tau_agent::jobs::kill_all();
            cx.quit();
        });
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.set_menus(vec![
            Menu { name: "Tau".into(), items: vec![MenuItem::action("Quit Tau", Quit)] },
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
        let title = format!("tau — {}", cwd.display());
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some(title.into()), ..Default::default() }),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            theme::observe(window);
            cx.new(|cx| chat::Chat::new(cwd.clone(), window, cx))
        })
        .expect("the window opens");
        // Replies are typeset in the background: when one is ready, the windows redraw to show it.
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(150)).await;
                if typeset::take_dirty() && cx.update(|cx| cx.refresh_windows()).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.activate(true);
    });
}
