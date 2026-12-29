//! The plugins tau has built in, in Rust: what does what plugins can't do themselves. A plugin
//! of WebAssembly can do nothing but use commands; these are where those commands end, and so
//! all a plugin may do comes down to them.
//!
//! - [`files`]: read, write, edit and list files
//! - [`shell`]: run commands, and the background jobs they start
//! - [`web`]: fetch what's at a URL
//! - [`typst`]: what Typst makes of a source: its problems, and what finishes what's typed
//!
//! Each is a [`Native`]: what it gives, and a call of it, on a thread of its own.

pub mod files;
mod jobs;
mod reaper;
pub mod shell;
pub mod tools;
pub mod typst;
pub mod web;

use std::sync::atomic::AtomicBool;

use serde_json::Value;
use tau_protocol::Command;

/// Who uses a command: the instance, by the host's number for it. Tau's own is 0.
pub type Caller = u64;

/// A use of one of a native plugin's commands.
pub struct Call<'a> {
    pub caller: Caller,
    /// Its own name for the command: `bash`, of `shell.bash`.
    pub command: &'a str,
    pub input: Value,
    /// Set when the caller gives up on it: it's to stop what it's doing.
    pub stop: &'a AtomicBool,
    /// What it has to say before it's done, as it has it.
    pub data: &'a (dyn Fn(Value) + Sync),
}

/// A plugin built into tau.
pub trait Native: Send + Sync {
    fn name(&self) -> &'static str;

    /// What it can do, whichever of its commands is used: what the user's told when a plugin
    /// that uses one asks to be installed.
    fn can(&self) -> &'static str;

    fn provides(&self) -> Vec<Command>;

    /// A call of one of its commands, on a thread of its own: what it says last.
    fn call(&self, call: Call) -> Result<Value, String>;

    /// Whether a use of `command` is answered at once: it's called on the caller's thread then,
    /// in the order they're used.
    fn quick(&self, _command: &str) -> bool {
        false
    }

    /// A summary of a use of `command`, in a line, for the user.
    fn summary(&self, _command: &str, input: &Value) -> String {
        first_string(input)
    }

    /// The instance `caller` is gone: what it started goes too.
    fn closed(&self, _caller: Caller) {}

    /// Tau quits.
    fn stop(&self) {}
}

/// The commands tau has built in.
pub fn all() -> Vec<std::sync::Arc<dyn Native>> {
    vec![std::sync::Arc::new(files::Files), std::sync::Arc::new(shell::Shell::default()), std::sync::Arc::new(web::Web), std::sync::Arc::new(typst::Typst)]
}

/// A command, described.
pub fn command(name: &str, description: &str, input: Value) -> Command {
    Command { name: name.into(), description: description.into(), input, asks: false }
}

/// The first string in `input`, its first line, cut to 80 characters.
pub fn first_string(input: &Value) -> String {
    let first = input.as_object().and_then(|o| o.values().find_map(|v| v.as_str())).map(|s| s.lines().next().unwrap_or_default().to_string());
    let text = first.unwrap_or_else(|| if input.as_object().is_some_and(|o| o.is_empty()) { String::new() } else { input.to_string() });
    match text.char_indices().nth(80) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text,
    }
}

/// Input `key`, a string.
pub fn string<'a>(input: &'a Value, key: &str) -> Result<&'a str, String> {
    input[key].as_str().ok_or(format!("missing `{key}`"))
}
