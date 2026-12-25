//! The model's tools: read, write, edit, and bash, as pi has them, and the plugins'
//! ([`crate::plugins`]). Each takes its JSON input and gives back text, or an error
//! the model is shown.

use std::io::Read as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{Value, json};

/// What a tool says back at most: more is cut, with a note.
const MAX_LINES: usize = 2000;
const MAX_BYTES: usize = 50 * 1024;
const BASH_TIMEOUT: u64 = 120;
const MAX_DIFFED: u64 = 1 << 20;
/// The tool the model keeps its session's description with: no one's to run but tau's own.
pub const DESCRIBE: &str = "describe";
pub const SKILL: &str = "skill";
/// An image goes as it is up to this many pixels a side and this many bytes (the API
/// takes 5MB of base64); a bigger one is made smaller.
const MAX_SIDE: u32 = 2000;
const MAX_IMAGE: usize = 3_700_000;

/// An image a tool shows the model: its type, and its bytes in base64.
pub struct Picture {
    pub mime: &'static str,
    pub data: String,
}

/// The tools as the API wants them described: tau's own, then the plugins'.
pub fn schema() -> Value {
    let mut all = builtin();
    if let Some(all) = all.as_array_mut() {
        all.extend(crate::mac::schema());
        let skills = crate::extensions::skill_names();
        if !skills.is_empty() {
            all.push(json!({
                "name": SKILL,
                "description": "Read a skill: instructions a plugin gives for a kind of task. Read it before doing that task.",
                "input_schema": { "type": "object", "properties": {
                    "name": { "type": "string", "enum": skills }
                }, "required": ["name"] }
            }));
        }
        all.extend(crate::extensions::schema());
    }
    all
}

/// The names of tau's own tools.
pub fn builtin_names() -> Vec<&'static str> {
    let [mail, calendar] = crate::mac::names();
    vec!["read", "write", "edit", "bash", "jobs", mail, calendar, DESCRIBE, SKILL]
}

/// Tau's own tools, described.
fn builtin() -> Value {
    json!([
        {
            "name": "read",
            "description": format!("Read a text file, or look at an image (PNG, JPEG, GIF, WebP). Text is cut at {MAX_LINES} lines or {}KB; use offset/limit for more.", MAX_BYTES / 1024),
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
        },
        {
            "name": DESCRIBE,
            "description": "Set this session's description: what the user sees when looking for it among their sessions.",
            "input_schema": { "type": "object", "properties": {
                "description": { "type": "string", "description": "What the session is about, in a few words (under 60 characters)" }
            }, "required": ["description"] }
        }
    ])
}

/// Run tool `name` in `cwd`. `Err` is shown to the model as an error result.
pub fn run(name: &str, input: &Value, cwd: &Path, jobs: &crate::jobs::Jobs, cancel: &AtomicBool) -> Result<String, String> {
    let path = || input["path"].as_str().map(|p| resolve(cwd, p)).ok_or("missing `path`".to_string());
    match name {
        "read" => read(&path()?, input["offset"].as_u64(), input["limit"].as_u64()),
        "write" => write(&path()?, input["content"].as_str().ok_or("missing `content`")?),
        "edit" => edit(&path()?, input["edits"].as_array().ok_or("missing `edits`")?),
        "bash" if input["background"] == true => jobs.start(input["command"].as_str().ok_or("missing `command`")?, cwd),
        "bash" => bash(input["command"].as_str().ok_or("missing `command`")?, cwd, input["timeout"].as_u64().unwrap_or(BASH_TIMEOUT), cancel),
        "jobs" => jobs.act(input["action"].as_str().unwrap_or("list"), input["id"].as_u64()),
        SKILL => {
            let name = input["name"].as_str().ok_or("missing `name`")?;
            crate::extensions::skill(name).ok_or_else(|| format!("there's no skill `{name}`"))
        }
        _ => crate::mac::run(name, input, cancel).unwrap_or_else(|| Err(format!("there's no tool `{name}`"))),
    }
}

/// If the call is a `read` of an image: what's said of it, and the image itself, which
/// [`run`] can't give.
pub fn look(name: &str, input: &Value, cwd: &Path) -> Option<Result<(String, Picture), String>> {
    if name != "read" {
        return None;
    }
    let path = resolve(cwd, input["path"].as_str()?);
    // Anything unreadable is `run`'s to report.
    let mut start = [0; 12];
    std::fs::File::open(&path).and_then(|mut f| f.read_exact(&mut start)).ok()?;
    let mime = image_type(&start)?;
    Some(picture(&path, mime).map(|picture| {
        let size = picture.data.len() * 3 / 4 / 1024;
        (format!("{}: an image ({}, {}KB), shown to you.", path.display(), picture.mime, size.max(1)), picture)
    }))
}

/// What kind of image a file starting with `start` is, if one.
fn image_type(start: &[u8]) -> Option<&'static str> {
    match start {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

/// The image at `path`, within the limits.
fn picture(path: &Path, mime: &'static str) -> Result<Picture, String> {
    let mut bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut mime = mime;
    let too_wide = sides(path).is_some_and(|(w, h)| w.max(h) > MAX_SIDE);
    if too_wide || bytes.len() > MAX_IMAGE {
        // As PNG, which keeps text sharp; as JPEG if that's still too much.
        (bytes, mime) = (shrunk(path, "png")?, "image/png");
        if bytes.len() > MAX_IMAGE {
            (bytes, mime) = (shrunk(path, "jpeg")?, "image/jpeg");
        }
        if bytes.len() > MAX_IMAGE {
            return Err(format!("{} is too big an image, even made smaller", path.display()));
        }
    }
    Ok(Picture { mime, data: base64::engine::general_purpose::STANDARD.encode(bytes) })
}

/// An image's width and height, as macOS's `sips` has them.
fn sides(path: &Path) -> Option<(u32, u32)> {
    let out = Command::new("/usr/bin/sips").args(["-g", "pixelWidth", "-g", "pixelHeight"]).arg(path).output().ok()?;
    let out = String::from_utf8_lossy(&out.stdout);
    let side = |key: &str| out.lines().find_map(|l| l.trim().strip_prefix(key)?.trim().parse().ok());
    Some((side("pixelWidth:")?, side("pixelHeight:")?))
}

/// The image at `path` as `format`, no side longer than [`MAX_SIDE`].
fn shrunk(path: &Path, format: &str) -> Result<Vec<u8>, String> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let out = std::env::temp_dir().join(format!("tau-image-{}-{}.{format}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let mut sips = Command::new("/usr/bin/sips");
    // `-Z` would enlarge a small one.
    if sides(path).is_none_or(|(w, h)| w.max(h) > MAX_SIDE) {
        sips.arg("-Z").arg(MAX_SIDE.to_string());
    }
    let done = sips.args(["-s", "format", format]).arg(path).arg("--out").arg(&out).output();
    let bytes = std::fs::read(&out);
    std::fs::remove_file(&out).ok();
    match (done, bytes) {
        (Ok(done), Ok(bytes)) if done.status.success() => Ok(bytes),
        _ => Err(format!("{} is too big an image, and couldn't be made smaller", path.display())),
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
        "WebSearch" => s("query"),
        "WebFetch" => s("url"),
        SKILL => s("name"),
        "bash" if input["background"] == true => format!("{} &", s("command")),
        "bash" => s("command"),
        "jobs" => match input["id"].as_u64() {
            Some(id) => format!("{} {id}", s("action")),
            None => s("action"),
        },
        _ => crate::mac::describe(name, input).or_else(|| crate::extensions::describe(name, input)).unwrap_or_else(|| input.to_string()),
    }
}

pub fn changes(name: &str, input: &Value, cwd: &Path) -> Option<(PathBuf, String)> {
    if !matches!(name, "edit" | "write") {
        return None;
    }
    let path = resolve(cwd, input["path"].as_str()?);
    let before = match std::fs::metadata(&path) {
        Ok(file) if file.len() > MAX_DIFFED => return None,
        Ok(_) => std::fs::read_to_string(&path).ok()?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return None,
    };
    Some((path, before))
}

pub fn diff(path: &Path, before: &str) -> Option<String> {
    let after = std::fs::read_to_string(path).ok().filter(|after| after.len() as u64 <= MAX_DIFFED)?;
    unified(before, &after)
}

pub fn proposed(name: &str, input: &Value, cwd: &Path) -> Option<String> {
    let (_, before) = changes(name, input, cwd)?;
    let after = match name {
        "write" => input["content"].as_str()?.to_string(),
        _ => edited(&before, input["edits"].as_array()?).ok()?.0,
    };
    (after.len() as u64 <= MAX_DIFFED).then(|| unified(&before, &after)).flatten()
}

fn unified(before: &str, after: &str) -> Option<String> {
    let lines = similar::TextDiff::from_lines(before, after);
    let diff = lines.unified_diff().context_radius(3).missing_newline_hint(false).to_string();
    (!diff.is_empty()).then(|| head(&diff))
}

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
            let escaped: String = option.chars().flat_map(|c| (c.is_whitespace() || "'\"\\$`!&;|()<>*?[]{}".contains(c)).then_some('\\').into_iter().chain([c])).collect();
            if dir { format!("{escaped}/") } else { escaped }
        })
        .collect();
    options.dedup();
    (from, options)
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
    let (out, made) = edited(&text, edits)?;
    std::fs::write(path, &out).map_err(|e| e.to_string())?;
    Ok(format!("Made {made} edit{} to {}", if made == 1 { "" } else { "s" }, path.display()))
}

fn edited(text: &str, edits: &[Value]) -> Result<(String, usize), String> {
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
    let mut out = text.to_string();
    for (from, to, new) in spans.iter().rev() {
        out.replace_range(from..to, new);
    }
    Ok((out, spans.len()))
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
    crate::reaper::watch(pgid);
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
    crate::reaper::forget(pgid);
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
pub fn head(text: &str) -> String {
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
pub(crate) mod tests {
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
    fn edits_replace_unique_text_and_refuse_ambiguous() {
        let dir = scratch("edit");
        let file = dir.join("a.txt");
        std::fs::write(&file, "one two three two").unwrap();
        let no = AtomicBool::new(false);
        assert!(run("edit", &json!({"path": "a.txt", "edits": [{"oldText": "two", "newText": "2"}]}), &dir, &Default::default(), &no).is_err());
        run("edit", &json!({"path": "a.txt", "edits": [{"oldText": "one", "newText": "1"}, {"oldText": "three", "newText": "3"}]}), &dir, &Default::default(), &no).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "1 two 3 two");
    }

    #[test]
    fn an_edit_or_write_shows_its_diff_before_it_is_made() {
        let dir = scratch("proposed");
        std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
        let diff = proposed("edit", &json!({"path": "a.txt", "edits": [{"oldText": "two", "newText": "2"}]}), &dir).unwrap();
        assert!(diff.contains("-two") && diff.contains("+2"));
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "one\ntwo\n");
        assert!(proposed("write", &json!({"path": "new.txt", "content": "hi\n"}), &dir).unwrap().contains("+hi"));
        assert!(!dir.join("new.txt").exists());
        assert_eq!(proposed("bash", &json!({"command": "ls"}), &dir), None);
    }

    #[test]
    fn bash_gives_output_and_exit_codes() {
        let dir = scratch("bash");
        let no = AtomicBool::new(false);
        assert_eq!(run("bash", &json!({"command": "echo hi; echo err >&2"}), &dir, &Default::default(), &no).unwrap(), "hi\nerr");
        assert!(run("bash", &json!({"command": "exit 3"}), &dir, &Default::default(), &no).unwrap_err().contains("exit code 3"));
        assert!(run("bash", &json!({"command": "sleep 5", "timeout": 1}), &dir, &Default::default(), &no).unwrap_err().contains("timed out"));
    }

    #[test]
    fn an_image_is_looked_at_and_a_big_one_made_smaller() {
        let dir = scratch("image");
        let side = |data: &str| {
            let out = dir.join("out.png");
            std::fs::write(&out, base64::engine::general_purpose::STANDARD.decode(data).unwrap()).unwrap();
            sides(&out).unwrap()
        };
        for (name, wide, expected) in [("small", 40, (40, 20)), ("big", 3000, (2000, 20 * 2000 / 3000))] {
            std::fs::write(dir.join(name), red_bmp(wide, 20)).unwrap();
            let png = shrunk(&dir.join(name), "png").unwrap();
            // Whatever its name: it's known by how it starts.
            std::fs::write(dir.join(name), &png).unwrap();
            let (said, picture) = look("read", &json!({ "path": name }), &dir).unwrap().unwrap();
            assert!(said.contains("image/png"), "{said}");
            let got = side(&picture.data);
            assert!(got.0 == expected.0 && got.1.abs_diff(expected.1) <= 1, "{name}: {got:?}");
        }
        std::fs::write(dir.join("text"), "only words, no picture").unwrap();
        assert!(look("read", &json!({ "path": "text" }), &dir).is_none());
        assert!(look("read", &json!({ "path": "absent" }), &dir).is_none());
    }

    /// A red rectangle, as a BMP.
    pub(crate) fn red_bmp(w: u32, h: u32) -> Vec<u8> {
        let row = (w * 3).next_multiple_of(4);
        let mut bmp = b"BM".to_vec();
        for n in [54 + row * h, 0, 54, 40, w, h] {
            bmp.extend(n.to_le_bytes());
        }
        bmp.extend([1, 0, 24, 0]);
        bmp.extend([0; 24]);
        for _ in 0..h {
            let mut line: Vec<u8> = [0, 0, 255].repeat(w as usize);
            line.resize(row as usize, 0);
            bmp.extend(line);
        }
        bmp
    }

    #[test]
    fn read_pages() {
        let dir = scratch("read");
        std::fs::write(dir.join("f"), "a\nb\nc\n").unwrap();
        let no = AtomicBool::new(false);
        let out = run("read", &json!({"path": "f", "offset": 2, "limit": 1}), &dir, &Default::default(), &no).unwrap();
        assert!(out.starts_with("b\n") && out.contains("offset=3"));
    }
}
