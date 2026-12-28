//! What tau offers the window and plugins of its own, beside the agent.
//!
//! - [`lsp`]: language servers, for what a word in code is
//! - [`ghost`]: what's likely typed next in code

pub mod ghost;
pub mod lsp;

use tau_agent::{claude, reaper};
