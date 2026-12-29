//! The processes tau's native plugins start.
//!
//! - [`reaper`]: what tau starts dies with it
//! - [`login_path`]: the `PATH` the user's login shell has

pub mod reaper;

use std::process::{Command, Stdio};

/// The `PATH` the user's login shell has, then tau's own: an app started from the Dock has
/// next to none.
pub fn login_path() -> String {
    static PATH: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        let asked = Command::new(shell).args(["-l", "-c", "printf %s \"$PATH\""]).stdin(Stdio::null()).stderr(Stdio::null()).output();
        let path = asked.ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
        let ours = std::env::var("PATH").unwrap_or_default();
        [path, ours].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(":")
    })
    .clone()
}
