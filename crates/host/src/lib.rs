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

pub use tau_agent::now;
