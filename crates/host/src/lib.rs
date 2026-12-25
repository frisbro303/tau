//! The host: the plugins' runtime. The tree of plugin instances, kept as their plugins say
//! they are, the plugins themselves, and the sessions they save.
//!
//! - [`tree`]: the tree of plugin instances, kept as their plugins say they are
//! - [`plugins`]: WebAssembly plugins, with tools of their own, lent to every agent
//! - [`sandboxed`]: the plugins there are, and which the user has allowed
//! - [`session`]: saved conversations
//!
//! It blocks: run it on a thread of its own, and hear what happens through [`Event`]s.

pub mod plugins;
pub mod sandboxed;
pub mod session;
pub mod tree;

pub use tau_agent::{Agent, Event, Gate, Model, Provider, Setup, Turn, Verdict, agents, jobs, now, tools};
