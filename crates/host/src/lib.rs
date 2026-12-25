//! The host: the plugins' runtime. The tree of plugin instances, kept as their plugins say
//! they are, the plugins themselves, and the sessions they save.
//!
//! - [`tree`]: the tree of plugin instances, kept as their plugins say they are
//! - [`plugins`]: WebAssembly plugins: those there are and allowed, their instances, and the
//!   tools and skills they lend every agent
//! - [`session`]: saved conversations
//!
//! It blocks: run it on a thread of its own, and hear what happens through [`Event`]s.

pub mod plugins;
pub mod session;
pub mod tree;

pub use tau_agent::{Agent, Event, Gate, Model, Provider, Setup, Turn, Verdict, agents, jobs, now, tools};
