//! The host: the plugins' runtime. The tree of plugin instances, kept as their plugins say
//! they are, the plugins themselves, and the sessions they save.
//!
//! - [`tree`]: the tree of plugin instances, kept as their plugins say they are
//! - [`commands`]: what plugins give, used by instances and their agents
//! - [`agent`]: tau's own plugin that runs agents
//! - [`plugins`]: WebAssembly plugins: those there are and installed, their instances, and the
//!   commands and skills they give
//! - [`session`]: saved conversations
//!
//! It blocks: run it on a thread of its own, and hear what happens through [`Event`]s.

pub mod agent;
pub mod commands;
pub mod plugins;
pub mod session;
pub mod tree;

pub use tau_agent::{Agent, Event, Gate, Model, Provider, Setup, Turn, Verdict, agents, now, tools};
