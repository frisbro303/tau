//! The plugins built into tau: written in Rust, and trusted, as tau itself is. Each is an app
//! like any other, run as one instance that its commands are told to; only it isn't installed,
//! and nothing else is known by its name.

use tau_protocol::{Manifest, Plugin};
use tau_sdk::{App, Runtime};

/// Their names: no installed plugin's commands are taken under them.
pub const NAMES: &[&str] = &["agent", "files", "shell", "web", "typst", "ghost", "lsp"];

/// Plugin `name`, if it's built in.
pub fn open(name: &str) -> Option<Box<dyn Plugin + Send>> {
    Some(match name {
        "agent" => Box::new(Runtime::<tau_agent::app::App>::default()),
        "files" => Box::new(Runtime::<tau_files::Files>::default()),
        "shell" => Box::new(Runtime::<tau_shell::Shell>::default()),
        "web" => Box::new(Runtime::<tau_web::Web>::default()),
        "typst" => Box::new(Runtime::<tau_typst::Typst>::default()),
        "ghost" => Box::new(Runtime::<tau_ghost::Ghost>::default()),
        "lsp" => Box::new(Runtime::<tau_lsp::Lsp>::default()),
        _ => return None,
    })
}

/// Each one's manifest.
pub fn manifests() -> Vec<Manifest> {
    vec![
        tau_agent::app::App::manifest(),
        tau_files::Files::manifest(),
        tau_shell::Shell::manifest(),
        tau_web::Web::manifest(),
        tau_typst::Typst::manifest(),
        tau_ghost::Ghost::manifest(),
        tau_lsp::Lsp::manifest(),
    ]
}
