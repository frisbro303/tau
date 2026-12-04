//! The model's tools: read, write, edit, and bash, as pi has them, and the plugins'
//! ([`crate::plugins`]). Each takes its JSON input and gives back text, or an error
//! the model is shown.

use std::io::Read as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// What a tool says back at most: more is cut, with a note.
const MAX_LINES: usize = 2000;
const MAX_BYTES: usize = 50 * 1024;
const BASH_TIMEOUT: u64 = 120;

/// The tools as the API wants them described: tau's own, then the plugins'.
pub fn schema() -> Value {
    let mut all = builtin();
    if let Some(all) = all.as_array_mut() {
        all.extend(crate::plugins::schema());
    }
    all
}

/// The names of tau's own tools.
pub fn builtin_names() -> Vec<&'static str> {
    vec!["read", "write", "edit", "bash", "jobs"]
}

/// Tau's own tools, described.
fn builtin() -> Value {
    json!([
        {
            "name": "read",
            "description": format!("Read a text file. Output is cut at {MAX_LINES} lines or {}KB; use offset/limit for more.", MAX_BYTES / 1024),
            "input_schema": { "type": "object", "properties": {
                "path": { "type": "string", "description": "Path to the file (relative or absolute)" },
                "offset": { "type": "integer", "description": "Line to start at (1-indexed)" },
                "limit": { "type": "integer", "description": "Most lines to read" }
            }, "required": ["path"] }
        },
        {
            "name": "write",
            "description": "Write a file, creating it and its folders if need be, or replacing it.",
            "input_schema": { "type": "object", "properties": {
                "path": { "type": "string" },
                "content": { "type": "string" }
            }, "required": ["path", "content"] }
        },
        {
            "name": "edit",
            "description": "Edit a file by exact replacement. Each oldText must match exactly once in the original file; edits must not overlap.",
            "input_schema": { "type": "object", "properties": {
                "path": { "type": "string" },
                "edits": { "type": "array", "items": { "type": "object", "properties": {
                    "oldText": { "type": "string" },
                    "newText": { "type": "string" }
                }, "required": ["oldText", "newText"] } }
            }, "required": ["path", "edits"] }
        },
        {
            "name": "bash",
            "description": format!("Run a shell command in the working directory. stdout and stderr together; the end is kept if it's long. Timeout {BASH_TIMEOUT}s unless given. \
                With background: true it returns at once with a job id, its output going to a log: for servers, watchers and long builds. You're told when a background job finishes."),
            "input_schema": { "type": "object", "properties": {
                "command": { "type": "string" },
                "timeout": { "type": "integer", "description": "Seconds (not for background jobs)" },
                "background": { "type": "boolean", "description": "Run as a background job" }
            }, "required": ["command"] }
        },
        {
            "name": "jobs",
            "description": "Background jobs: list them, read the end of one's output, or kill one.",
            "input_schema": { "type": "object", "properties": {
                "action": { "type": "string", "enum": ["list", "output", "kill"] },
                "id": { "type": "integer", "description": "The job, for output and kill" }
            }, "required": ["action"] }
        }
    ])
}

/// Run tool `name` in `cwd`. `Err` is shown to the model as an error result.
pub fn run(name: &str, input: &Value, cwd: &Path, cancel: &AtomicBool) -> Result<String, String> {
    let path = || input["path"].as_str().map(|p| resolve(cwd, p)).ok_or("missing `path`".to_string());
    match name {
        "read" => read(&path()?, input["offset"].as_u64(), input["limit"].as_u64()),
        "write" => write(&path()?, input["content"].as_str().ok_or("missing `content`")?),
        "edit" => edit(&path()?, input["edits"].as_array().ok_or("missing `edits`")?),
        "bash" if input["background"] == true => crate::jobs::start(input["command"].as_str().ok_or("missing `command`")?, cwd),
        "bash" => bash(input["command"].as_str().ok_or("missing `command`")?, cwd, input["timeout"].as_u64().unwrap_or(BASH_TIMEOUT), cancel),
        "jobs" => crate::jobs::act(input["action"].as_str().unwrap_or("list"), input["id"].as_u64()),
        _ => crate::plugins::call(name, input, cwd, cancel).unwrap_or_else(|| Err(format!("there's no tool `{name}`"))),
    }
}

/// A one-line summary of a call, for the UI.
pub fn describe(name: &str, input: &Value) -> String {
    let s = |k: &str| input[k].as_str().unwrap_or_default().to_string();
    match name {
        "read" => match (input["offset"].as_u64(), input["limit"].as_u64()) {
            (None, None) => s("path"),
            (from, limit) => format!("{} :{}{}", s("path"), from.unwrap_or(1), limit.map(|l| format!("+{l}")).unwrap_or_default()),
        },
        "write" | "edit" => s("path"),
        "bash" if input["background"] == true => format!("{} &", s("command")),
        "bash" => s("command"),
        "jobs" => match input["id"].as_u64() {
            Some(id) => format!("{} {id}", s("action")),
            None => s("action"),
        },
        _ => crate::plugins::describe(name, input).unwrap_or_else(|| input.to_string()),
    }
}

fn resolve(cwd: &Path, path: &str) -> PathBuf {
    let path = match path.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(rest),
        None => PathBuf::from(path),
    };
    if path.is_absolute() { path } else { cwd.join(path) }
}

fn read(path: &Path, offset: Option<u64>, limit: Option<u64>) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = String::from_utf8(bytes).map_err(|_| format!("{} isn't UTF-8 text", path.display()))?;
    let lines: Vec<&str> = text.lines().collect();
    let from = offset.unwrap_or(1).max(1) as usize - 1;
    if from >= lines.len() && !lines.is_empty() {
        return Err(format!("offset {} is past the end ({} lines)", from + 1, lines.len()));
    }
    let wanted = limit.map_or(lines.len() - from, |l| l as usize).min(lines.len() - from);
    let mut out = String::new();
    let mut shown = 0;
    for line in &lines[from..from + wanted] {
        if shown == MAX_LINES || out.len() + line.len() > MAX_BYTES {
            break;
        }
        out.push_str(line);
        out.push('\n');
        shown += 1;
    }
    let rest = lines.len() - from - shown;
    if rest > 0 {
        out.push_str(&format!("\n[{rest} more lines. Use offset={} to continue.]", from + shown + 1));
    }
    Ok(out)
}

fn write(path: &Path, content: &str) -> Result<String, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, content).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(format!("Wrote {} bytes to {}", content.len(), path.display()))
}

fn edit(path: &Path, edits: &[Value]) -> Result<String, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut spans = vec![];
    for (i, edit) in edits.iter().enumerate() {
        let old = edit["oldText"].as_str().ok_or(format!("edit {i}: missing `oldText`"))?;
        let new = edit["newText"].as_str().ok_or(format!("edit {i}: missing `newText`"))?;
        if old.is_empty() {
            return Err(format!("edit {i}: `oldText` is empty"));
        }
        let mut found = text.match_indices(old).map(|(at, _)| at);
        let at = found.next().ok_or(format!("edit {i}: `oldText` isn't in the file"))?;
        if found.next().is_some() {
            return Err(format!("edit {i}: `oldText` is in the file more than once; include more context"));
        }
        spans.push((at, at + old.len(), new));
    }
    spans.sort_by_key(|s| s.0);
    if spans.windows(2).any(|w| w[0].1 > w[1].0) {
        return Err("edits overlap".into());
    }
    let mut out = text.clone();
    for (from, to, new) in spans.iter().rev() {
        out.replace_range(from..to, new);
    }
    std::fs::write(path, &out).map_err(|e| e.to_string())?;
    Ok(format!("Made {} edit{} to {}", spans.len(), if spans.len() == 1 { "" } else { "s" }, path.display()))
}

fn bash(command: &str, cwd: &Path, timeout: u64, cancel: &AtomicBool) -> Result<String, String> {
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
    let kill = || unsafe {
        libc::kill(-pgid, libc::SIGKILL);
    };
    let (status, why) = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break (Some(status), None);
        }
        if cancel.load(Ordering::SeqCst) {
            kill();
            break (child.wait().ok(), Some("stopped".to_string()));
        }
        if start.elapsed() > Duration::from_secs(timeout) {
            kill();
            break (child.wait().ok(), Some(format!("timed out after {timeout}s")));
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    // What it left running in the background may hold the pipe open: it goes, and isn't waited for long.
    kill();
    all_read.recv_timeout(Duration::from_millis(300)).ok();
    let out = String::from_utf8_lossy(&out.lock().unwrap_or_else(|e| e.into_inner())).into_owned();
    let mut out = tail(&out);
    if out.is_empty() {
        out = "(no output)".into();
    }
    match (why, status.and_then(|s| s.code())) {
        (Some(why), _) => Err(format!("{out}\n[{why}]")),
        (None, Some(0)) => Ok(out),
        (None, code) => Err(format!("{out}\n[exit code {}]", code.map_or("signal".into(), |c| c.to_string()))),
    }
}

/// The start of `text`, within the limits.
pub(crate) fn head(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut kept = 0;
    let mut bytes = 0;
    for line in &lines {
        if kept == MAX_LINES || bytes + line.len() > MAX_BYTES {
            break;
        }
        bytes += line.len() + 1;
        kept += 1;
    }
    let shown = lines[..kept].join("\n");
    if kept < lines.len() { format!("{shown}\n[{} more lines cut]", lines.len() - kept) } else { text.to_string() }
}

/// The end of `text`, within the limits.
pub(crate) fn tail(text: &str) -> String {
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
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tau-test-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn edits_replace_unique_text_and_refuse_ambiguous() {
        let dir = scratch("edit");
        let file = dir.join("a.txt");
        std::fs::write(&file, "one two three two").unwrap();
        let no = AtomicBool::new(false);
        assert!(run("edit", &json!({"path": "a.txt", "edits": [{"oldText": "two", "newText": "2"}]}), &dir, &no).is_err());
        run("edit", &json!({"path": "a.txt", "edits": [{"oldText": "one", "newText": "1"}, {"oldText": "three", "newText": "3"}]}), &dir, &no).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "1 two 3 two");
    }

    #[test]
    fn bash_gives_output_and_exit_codes() {
        let dir = scratch("bash");
        let no = AtomicBool::new(false);
        assert_eq!(run("bash", &json!({"command": "echo hi; echo err >&2"}), &dir, &no).unwrap(), "hi\nerr");
        assert!(run("bash", &json!({"command": "exit 3"}), &dir, &no).unwrap_err().contains("exit code 3"));
        assert!(run("bash", &json!({"command": "sleep 5", "timeout": 1}), &dir, &no).unwrap_err().contains("timed out"));
    }

    #[test]
    fn read_pages() {
        let dir = scratch("read");
        std::fs::write(dir.join("f"), "a\nb\nc\n").unwrap();
        let no = AtomicBool::new(false);
        let out = run("read", &json!({"path": "f", "offset": 2, "limit": 1}), &dir, &no).unwrap();
        assert!(out.starts_with("b\n") && out.contains("offset=3"));
    }
}
