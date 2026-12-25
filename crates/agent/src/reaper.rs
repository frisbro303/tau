//! What tau starts dies with it, however it ends, killed too. A shell of its own, out of tau's
//! process group, is told the process groups tau starts and those that are gone; when tau
//! ends, its end of the pipe closes, and the shell kills every group it still has.

use std::io::Write as _;
use std::os::unix::process::CommandExt as _;
use std::process::{ChildStdin, Command, Stdio};
use std::sync::Mutex;

const SCRIPT: &str = r#"trap '' HUP INT TERM
live=' '
while IFS= read -r line; do
  case $line in
    +*) live="$live${line#+} " ;;
    -*) live=$(printf '%s' "$live" | sed "s/ ${line#-} / /") ;;
  esac
done
for group in $live; do kill -9 -- "-$group" 2>/dev/null; done
"#;

static REAPER: Mutex<Option<ChildStdin>> = Mutex::new(None);

fn tell(line: String) {
    let mut reaper = REAPER.lock().unwrap_or_else(|e| e.into_inner());
    if reaper.is_none() {
        let started = Command::new("/bin/sh")
            .arg("-c")
            .arg(SCRIPT)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn();
        match started {
            Ok(mut child) => *reaper = child.stdin.take(),
            Err(e) => eprintln!("tau: couldn't start what kills tau's processes when it ends: {e}"),
        }
    }
    if let Some(stdin) = reaper.as_mut()
        && writeln!(stdin, "{line}").is_err()
    {
        *reaper = None;
    }
}

/// Process group `pgid` is killed when tau ends.
pub fn watch(pgid: i32) {
    tell(format!("+{pgid}"));
}

/// Process group `pgid` is gone: its id may be another's.
pub fn forget(pgid: i32) {
    tell(format!("-{pgid}"));
}
