//! What the shell plugin does, as pi's tools have it: commands with their output cut to fit.

use std::io::Read as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tau_protocol::{Error, ErrorKind};

/// What a tool says back at most: more is cut, with a note.
pub const MAX_LINES: usize = 2000;
pub const MAX_BYTES: usize = 50 * 1024;
pub const BASH_TIMEOUT: u64 = 120;

const MAX_COMPLETIONS: usize = 200;

pub fn complete_shell(line: &str, cwd: &Path) -> (usize, Vec<String>) {
    let mut from = 0;
    let mut escaped = false;
    for (at, c) in line.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            c if c.is_whitespace() || "|;&()<>".contains(c) => from = at + c.len_utf8(),
            _ => {}
        }
    }
    let word = &line[from..];
    let before = line[..from].trim_end();
    let command = (before.is_empty() || before.ends_with(['|', ';', '&', '('])) && !word.contains('/');
    let unescaped = word.replace("\\", "");
    let script = if command { "compgen -c -- \"$1\" | sort -u" } else { "compgen -f -- \"$1\" | sort" };
    let out = Command::new("/bin/bash").arg("-c").arg(script).arg("_").arg(&unescaped).current_dir(cwd).stdin(Stdio::null()).stderr(Stdio::null()).output();
    let listed = out.map(|out| String::from_utf8_lossy(&out.stdout).into_owned()).unwrap_or_default();
    let mut options: Vec<String> = listed
        .lines()
        .filter(|option| !option.is_empty())
        .take(MAX_COMPLETIONS)
        .map(|option| {
            let dir = !command && resolve(cwd, option).is_dir();
            let escaped: String =
                option.chars().flat_map(|c| (c.is_whitespace() || "'\"\\$`!&;|()<>*?[]{}".contains(c)).then_some('\\').into_iter().chain([c])).collect();
            if dir { format!("{escaped}/") } else { escaped }
        })
        .collect();
    options.dedup();
    (from, options)
}

pub fn resolve(cwd: &Path, path: &str) -> PathBuf {
    let path = match path.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(rest),
        None => PathBuf::from(path),
    };
    if path.is_absolute() { path } else { cwd.join(path) }
}

pub fn bash(command: &str, cwd: &Path, timeout: u64, cancel: &AtomicBool) -> Result<String, Error> {
    // Its own process group, so that stopping it stops what it started.
    let mut child = Command::new("/bin/bash")
        .arg("-c")
        .arg(format!("exec 2>&1\n{command}"))
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("couldn't start bash: {e}"))?;
    let mut stdout = child.stdout.take().expect("piped");
    // Read as it comes, into what's kept even if something it started holds the pipe open.
    let out = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let (read_all, all_read) = std::sync::mpsc::channel::<()>();
    let sink = out.clone();
    std::thread::spawn(move || {
        let mut chunk = [0; 8192];
        while let Ok(n @ 1..) = stdout.read(&mut chunk) {
            sink.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(&chunk[..n]);
        }
        read_all.send(()).ok();
    });
    let start = Instant::now();
    // While the group has members, its id is still its.
    let pgid = child.id() as i32;
    tau_process::reaper::watch(pgid);
    let kill = || unsafe {
        libc::kill(-pgid, libc::SIGKILL);
    };
    let (status, why) = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break (Some(status), None);
        }
        if cancel.load(Ordering::SeqCst) {
            kill();
            break (child.wait().ok(), Some((ErrorKind::Stopped, "stopped".to_string())));
        }
        if start.elapsed() > Duration::from_secs(timeout) {
            kill();
            break (child.wait().ok(), Some((ErrorKind::Failed, format!("timed out after {timeout}s"))));
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    // What it left running in the background may hold the pipe open: it goes, and isn't waited for long.
    kill();
    tau_process::reaper::forget(pgid);
    all_read.recv_timeout(Duration::from_millis(300)).ok();
    let out = String::from_utf8_lossy(&out.lock().unwrap_or_else(|e| e.into_inner())).into_owned();
    let mut out = tail(&out);
    if out.is_empty() {
        out = "(no output)".into();
    }
    match (why, status.and_then(|s| s.code())) {
        (Some((kind, why)), _) => Err(Error::new(kind, format!("{out}\n[{why}]"))),
        (None, Some(0)) => Ok(out),
        (None, code) => Err(Error::from(format!("{out}\n[exit code {}]", code.map_or("signal".into(), |c| c.to_string())))),
    }
}

/// The end of `text`, within the limits.
pub fn tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut kept = 0;
    let mut bytes = 0;
    for line in lines.iter().rev() {
        if kept == MAX_LINES || bytes + line.len() > MAX_BYTES {
            break;
        }
        bytes += line.len() + 1;
        kept += 1;
    }
    let shown = lines[lines.len() - kept..].join("\n");
    if kept < lines.len() { format!("[{} earlier lines cut]\n{shown}", lines.len() - kept) } else { shown }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tau-test-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_shell_line_completes_commands_first_then_files() {
        let dir = scratch("complete");
        std::fs::create_dir_all(dir.join("some dir")).unwrap();
        std::fs::write(dir.join("some.txt"), "").unwrap();
        assert_eq!(complete_shell("cat so", &dir), (4, vec!["some\\ dir/".to_string(), "some.txt".to_string()]));
        assert_eq!(complete_shell("cat some\\ d", &dir).1, ["some\\ dir/"]);
        let (from, commands) = complete_shell("ls | gre", &dir);
        assert_eq!(from, 5);
        assert!(commands.iter().any(|c| c == "grep"), "{commands:?}");
        assert!(complete_shell("ech", &dir).1.contains(&"echo".to_string()));
    }

    #[test]
    fn bash_gives_output_and_exit_codes() {
        let dir = scratch("bash");
        let no = AtomicBool::new(false);
        assert_eq!(bash("echo hi; echo err >&2", &dir, 120, &no).unwrap(), "hi\nerr");
        assert!(bash("exit 3", &dir, 120, &no).unwrap_err().message.contains("exit code 3"));
        assert!(bash("sleep 5", &dir, 1, &no).unwrap_err().message.contains("timed out"));
    }
}
