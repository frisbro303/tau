//! What tau offers the window and plugins of its own, beside the agent.
//!
//! - [`lsp`]: language servers, for what a word in code is
//! - [`listen`]: what's said, heard by Whisper
//! - [`secretary`]: a draft revised by what's said

pub mod ghost;
pub mod listen;
pub mod lsp;
pub mod secretary;

use tau_agent::{Event, Setup, claude, now, provider, reaper};
