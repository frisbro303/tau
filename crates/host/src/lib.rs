//! The host: the plugins' runtime. The tree of plugin instances, kept as their plugins say
//! they are, the plugins themselves, and the sessions they save.
//!
//! - [`tree`]: the tree of plugin instances, kept as their plugins say they are, and the
//!   commands they use
//! - [`commands`]: what plugins give, used by instances and their agents
//! - [`bundled`]: tau's own plugins, built in
//! - [`plugins`]: WebAssembly plugins: those there are and installed, their instances, and the
//!   commands and skills they give
//! - [`session`]: saved conversations

pub mod bundled;
pub mod commands;
pub mod plugins;
pub mod session;
pub mod tree;

/// Milliseconds since tau started: the time plugins are told, and what they show times against.
pub fn now() -> u64 {
    static EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    EPOCH.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}
