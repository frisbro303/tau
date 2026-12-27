//! `claude`: Claude through the Agent SDK, under the user's Claude login: a Node process
//! of its own (`agent/sidecar.mjs`), spoken to in JSON lines. Claude Code's tools are off
//! but its web ones, each allowed here first; the model calls tau's, and the sidecar hands
//! each call back here to run.

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::Event;
use crate::provider::{Model, Provider, Turn, Verdict};

/// What Claude Code says of a session it no longer has.
pub(crate) const SESSION_GONE: &str = "No conversation found with session ID";

const WEB: [&str; 2] = ["WebSearch", "WebFetch"];

const STALL: Duration = Duration::from_secs(10 * 60);

struct Pulse {
    last: Mutex<Instant>,
    in_tool: AtomicBool,
}

impl Pulse {
    fn beat(&self) {
        *self.last.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
    }

    fn stalled(&self) -> bool {
        !self.in_tool.load(Ordering::SeqCst) && self.last.lock().unwrap_or_else(|e| e.into_inner()).elapsed() > STALL
    }

    fn in_tool<T>(&self, run: impl FnOnce() -> T) -> T {
        self.in_tool.store(true, Ordering::SeqCst);
        let out = run();
        self.beat();
        self.in_tool.store(false, Ordering::SeqCst);
        out
    }
}

/// The sidecar and what it needs, built in, for when tau runs with nothing beside it.
const SIDECAR: &str = include_str!("../../../agent/sidecar.mjs");
const PACKAGE: &str = include_str!("../../../agent/package.json");

pub struct Claude {
    model: String,
    cwd: PathBuf,
    process: Option<Sidecar>,
    session: Option<String>,
    written: u64,
}

struct Sidecar {
    child: Child,
    stdin: Arc<Mutex<ChildStdin>>,
    lines: std::io::Lines<BufReader<ChildStdout>>,
}

/// It goes with its session, and all it started.
impl Drop for Sidecar {
    fn drop(&mut self) {
        let pgid = self.child.id() as i32;
        unsafe { libc::kill(-pgid, libc::SIGKILL) };
        let _ = self.child.wait();
        crate::reaper::forget(pgid);
    }
}

impl Claude {
    pub fn new(cwd: &Path) -> Self {
        Self { model: String::new(), cwd: cwd.to_path_buf(), process: None, session: None, written: 0 }
    }

    fn start(&mut self) -> Result<&mut Sidecar, String> {
        if let Some(sidecar) = &mut self.process
            && sidecar.child.try_wait().ok().flatten().is_some()
        {
            self.process = None;
        }
        if self.process.is_none() {
            let script = prepare()?;
            let mut child = Command::new(node().ok_or("couldn't find node: install Node.js")?)
                .arg(&script)
                .current_dir(&self.cwd)
                .env("PATH", login_path())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .process_group(0)
                .spawn()
                .map_err(|e| format!("couldn't start node: {e}"))?;
            crate::reaper::watch(child.id() as i32);
            let stdin = Arc::new(Mutex::new(child.stdin.take().ok_or("no stdin")?));
            let lines = BufReader::new(child.stdout.take().ok_or("no stdout")?).lines();
            self.process = Some(Sidecar { child, stdin, lines });
        }
        Ok(self.process.as_mut().expect("started"))
    }

    /// The models the user's login can use, as Claude Code lists them.
    fn listed(&mut self) -> Result<Vec<Model>, String> {
        let cwd = self.cwd.clone();
        let sidecar = self.start()?;
        send(&sidecar.stdin, &json!({ "type": "models", "cwd": cwd })).map_err(|e| e.to_string())?;
        for line in sidecar.lines.by_ref() {
            let Ok(message) = serde_json::from_str::<Value>(&line.map_err(|e| e.to_string())?) else { continue };
            if message["type"] != "models" {
                continue;
            }
            let s = |m: &Value, k: &str| m[k].as_str().unwrap_or_default().to_string();
            return Ok(message["models"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|m| Model {
                    provider: "claude".into(),
                    id: s(m, "value"),
                    resolved: m["resolved"].as_str().map(str::to_string),
                    name: s(m, "name"),
                    about: s(m, "about"),
                })
                .collect());
        }
        self.process = None;
        Err("the agent exited".into())
    }

    fn turn(&mut self, prompt: &str, with: &Turn, cancel: &AtomicBool, emit: &mut dyn FnMut(Event)) {
        let turn = json!({
            "type": "turn",
            "prompt": prompt,
            "cwd": self.cwd,
            "model": self.model,
            "system": with.system,
            "tools": with.tools(),
            "web": WEB.iter().filter(|name| with.has(name)).collect::<Vec<_>>(),
            "resume": self.session,
        });
        let sidecar = match self.start() {
            Ok(sidecar) => sidecar,
            Err(e) => return emit(Event::Error(e)),
        };
        if let Err(e) = send(&sidecar.stdin, &turn) {
            self.process = None;
            return emit(Event::Error(format!("couldn't reach the agent: {e}")));
        }
        // Stopped: the sidecar is told at once, not when it next says something.
        let done = AtomicBool::new(false);
        let stdin = sidecar.stdin.clone();
        let pid = sidecar.child.id() as i32;
        let pulse = Pulse { last: Mutex::new(Instant::now()), in_tool: AtomicBool::new(false) };
        let stalled = AtomicBool::new(false);
        let mut heard = (None, 0);
        let finished = std::thread::scope(|scope| {
            scope.spawn(|| watch(&stdin, pid, cancel, &done, &pulse, &stalled));
            let finished = read_turn(&mut sidecar.lines, &sidecar.stdin, with, cancel, &mut heard, &pulse, emit);
            done.store(true, Ordering::SeqCst);
            finished
        });
        let (session, written) = heard;
        if session.is_some() {
            self.session = session;
        }
        self.written += written;
        if stalled.load(Ordering::SeqCst) {
            self.process = None;
            emit(Event::Error(format!("the agent stopped answering for {} minutes, so its turn was ended", STALL.as_secs() / 60)));
        } else if !finished {
            self.process = None;
            emit(Event::Error("the agent exited (its errors are on tau's stderr)".into()));
        }
    }
}

impl Provider for Claude {
    fn name(&self) -> &str {
        "claude"
    }

    fn models(&mut self) -> Result<Vec<Model>, String> {
        self.listed()
    }

    fn run(&mut self, model: &str, prompt: &str, turn: &Turn, cancel: &AtomicBool, emit: &mut dyn FnMut(Event)) {
        (self.model, self.cwd) = (model.to_string(), turn.cwd.clone());
        self.turn(prompt, turn, cancel, emit);
    }

    /// The next turn starts a new session.
    fn clear(&mut self) {
        self.session = None;
    }

    /// Claude Code keeps the conversation; this is its name there.
    fn save(&self) -> Value {
        json!(self.session)
    }

    fn restore(&mut self, saved: &Value) {
        self.session = saved.as_str().map(str::to_string);
    }
}

fn watch(stdin: &Mutex<ChildStdin>, pid: i32, cancel: &AtomicBool, done: &AtomicBool, pulse: &Pulse, stalled: &AtomicBool) {
    let mut interrupted = false;
    while !done.load(Ordering::SeqCst) {
        if cancel.load(Ordering::SeqCst) && !interrupted {
            send(stdin, &json!({ "type": "interrupt" })).ok();
            interrupted = true;
        }
        if pulse.stalled() {
            stalled.store(true, Ordering::SeqCst);
            unsafe {
                libc::kill(pid, libc::SIGKILL);
            }
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Read one turn, running the tools it calls, up to `done`. False if the sidecar went away.
fn read_turn(
    lines: &mut impl Iterator<Item = std::io::Result<String>>,
    stdin: &Mutex<ChildStdin>,
    with: &Turn,
    cancel: &AtomicBool,
    (session, written): &mut (Option<String>, u64),
    pulse: &Pulse,
    emit: &mut dyn FnMut(Event),
) -> bool {
    for line in lines {
        let Ok(line) = line else { return false };
        pulse.beat();
        let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
        let s = |k: &str| message[k].as_str().unwrap_or_default().to_string();
        match message["type"].as_str().unwrap_or_default() {
            "session" => *session = Some(s("session")),
            "text" => emit(Event::Text(s("text"))),
            "thinking" => emit(Event::Thinking(s("text"))),
            "tool_call" => {
                let answer = pulse.in_tool(|| tool_result(&s("id"), &s("name"), &message["input"], with, cancel, emit));
                if send(stdin, &answer).is_err() {
                    return false;
                }
            }
            "web_call" => {
                let (id, name, input) = (s("id"), s("name"), &message["input"]);
                emit(Event::ToolCall { id: id.clone(), name: name.clone(), summary: crate::tools::describe(&name, input) });
                let answer = pulse.in_tool(|| web_verdict(&id, &name, input, with, cancel, emit));
                if send(stdin, &answer).is_err() {
                    return false;
                }
            }
            "web_result" => emit(Event::ToolResult { id: s("id"), output: crate::tools::head(&s("output")), error: message["error"] == true }),
            "usage" => {
                *written += message["written"].as_u64().unwrap_or(0);
                emit(Event::Usage { context: message["context"].as_u64().unwrap_or(0), written: *written });
            }
            "done" => {
                if let Some(error) = message["error"].as_str().filter(|e| !e.is_empty()) {
                    emit(Event::Error(error.to_string()));
                }
                return true;
            }
            _ => {}
        }
    }
    false
}

fn tool_result(id: &str, name: &str, input: &Value, with: &Turn, cancel: &AtomicBool, emit: &mut dyn FnMut(Event)) -> Value {
    let (output, picture, error) = crate::provider::call_tool(id, name, input, with, cancel, emit);
    let image = picture.map(|p| json!({ "mimeType": p.mime, "data": p.data }));
    json!({ "type": "tool_result", "id": id, "output": output, "image": image, "error": error })
}

fn web_verdict(id: &str, name: &str, input: &Value, with: &Turn, cancel: &AtomicBool, emit: &mut dyn FnMut(Event)) -> Value {
    let verdict = match () {
        _ if cancel.load(Ordering::SeqCst) => Verdict::Refuse("stopped by the user".into()),
        _ if !WEB.contains(&name) || !with.has(name) => Verdict::Refuse(format!("there's no tool `{name}` here")),
        _ if with.setup.approve => (with.gate)(id, name, input),
        _ => Verdict::Run,
    };
    match verdict {
        Verdict::Run => json!({ "type": "web_verdict", "id": id, "allow": true }),
        Verdict::Refuse(why) => {
            emit(Event::ToolResult { id: id.to_string(), output: why.clone(), error: true });
            json!({ "type": "web_verdict", "id": id, "allow": false, "why": why })
        }
    }
}

fn send(stdin: &Mutex<ChildStdin>, message: &Value) -> std::io::Result<()> {
    let mut stdin = stdin.lock().unwrap_or_else(|e| e.into_inner());
    writeln!(stdin, "{message}").and_then(|()| stdin.flush())
}

/// The sidecar script, ready to run, from the first place that has one:
///
/// 1. `TAU_SIDECAR`, a path to it
/// 2. the app bundle: `Tau.app/Contents/Resources/agent/`, with its packages
/// 3. the source tree tau was built from, once `npm install` has been run in `agent/`
/// 4. `~/.tau/agent/`: the built-in copy, written out, its packages installed with npm
///    the first time (slow, and it blocks)
pub fn prepare() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("TAU_SIDECAR") {
        return Ok(PathBuf::from(path));
    }
    let installed = |dir: &Path| dir.join("node_modules/@anthropic-ai/claude-agent-sdk").is_dir();
    let exe = std::env::current_exe().and_then(|e| e.canonicalize()).ok();
    if let Some(bundled) = exe.as_ref().and_then(|e| Some(e.parent()?.parent()?.join("Resources/agent"))).filter(|d| installed(d)) {
        return Ok(bundled.join("sidecar.mjs"));
    }
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../agent");
    if installed(&source) {
        return Ok(source.join("sidecar.mjs"));
    }
    let dir = tau_config::file("agent").ok_or("no home folder to keep the agent in")?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for (name, text) in [("sidecar.mjs", SIDECAR), ("package.json", PACKAGE)] {
        let path = dir.join(name);
        if std::fs::read_to_string(&path).ok().as_deref() != Some(text) {
            std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    if !installed(&dir) {
        let out = Command::new("npm")
            .args(["install", "--omit=dev", "--no-audit", "--no-fund", "--loglevel=error"])
            .current_dir(&dir)
            .env("PATH", login_path())
            .output()
            .map_err(|e| format!("couldn't run npm to install the agent ({e}): install Node.js"))?;
        if !out.status.success() {
            return Err(format!("npm couldn't install the agent: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
    }
    Ok(dir.join("sidecar.mjs"))
}

/// The login shell's PATH, as a terminal would have it: an app opened from the Finder
/// has a short one, without node or claude.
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

fn node() -> Option<PathBuf> {
    std::env::split_paths(&login_path()).map(|dir| dir.join("node")).find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    //! Live, under the user's Claude login: `cargo test -p tau-host -- --ignored`.

    use super::*;

    #[test]
    #[ignore]
    fn claude_calls_taus_tools_and_remembers() {
        let dir = std::env::temp_dir().join(format!("tau-live-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut sdk = Claude::new(&dir);
        let turn = Turn::new(&crate::system("", &dir), &dir);
        let mut events = vec![];
        let ask = "Use bash to run `echo tau-ok`, then tell me in one line what it printed.";
        sdk.run("claude-haiku-5-5", ask, &turn, &AtomicBool::new(false), &mut |e| events.push(e));
        println!("{events:#?}");
        assert!(events.iter().any(|e| matches!(e, Event::ToolCall { name, .. } if name == "bash")), "it used tau's bash");
        assert!(events.iter().any(|e| matches!(e, Event::ToolResult { output, error: false, .. } if output == "tau-ok")));
        assert!(!events.iter().any(|e| matches!(e, Event::Error(_))));

        let mut again = vec![];
        let ask = "What command did you just run? Answer with the command only.";
        sdk.run("claude-haiku-5-5", ask, &turn, &AtomicBool::new(false), &mut |e| again.push(e));
        let said: String = again.iter().filter_map(|e| if let Event::Text(t) = e { Some(t.as_str()) } else { None }).collect();
        println!("{said}");
        assert!(said.contains("echo tau-ok"), "the session goes on: {said}");
    }

    #[test]
    #[ignore = "live: under the user's Claude login"]
    fn claude_sees_an_image_it_reads() {
        let dir = std::env::temp_dir().join(format!("tau-see-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.bmp"), crate::tools::tests::red_bmp(64, 64)).unwrap();
        let made = Command::new("/usr/bin/sips").args(["-s", "format", "png", "a.bmp", "--out", "a.png"]).current_dir(&dir).output().unwrap();
        assert!(made.status.success());
        let mut agent = crate::Agent::with(vec![Box::new(Claude::new(&dir))], dir.clone());
        agent.set_model("haiku").unwrap();
        let (mut said, cancel) = (String::new(), AtomicBool::new(false));
        agent.run("Use the read tool on a.png. What color is it? Answer with one word.", &cancel, &mut |event| match event {
            Event::Text(text) => said.push_str(&text),
            Event::Error(why) => panic!("{why}"),
            _ => {}
        });
        std::fs::remove_dir_all(dir).ok();
        assert!(said.to_lowercase().contains("red"), "{said}");
    }

    #[test]
    #[ignore = "live: under the user's Claude login"]
    fn a_saved_conversation_goes_on_even_if_claude_code_lost_it() {
        let agent = || crate::Agent::with(vec![Box::new(Claude::new(&std::env::temp_dir()))], std::env::temp_dir());
        let ask = |agent: &mut crate::Agent, prompt: &str| {
            let (mut said, cancel) = (String::new(), AtomicBool::new(false));
            agent.set_model("haiku").unwrap();
            agent.run(prompt, &cancel, &mut |event| match event {
                Event::Text(text) => said.push_str(&text),
                Event::Error(why) => panic!("{why}"),
                _ => {}
            });
            said.to_lowercase()
        };
        let mut first = agent();
        ask(&mut first, "Remember the word 'marzipan'. Reply with just: ok");
        let mut saved = first.save();

        let mut second = agent();
        second.restore(&saved);
        let said = ask(&mut second, "What word did I ask you to remember?");
        assert!(said.contains("marzipan"), "resumed: {said}");

        // A session Claude Code doesn't have: what was said is told again.
        saved["providers"]["claude"] = "00000000-0000-0000-0000-000000000000".into();
        let mut third = agent();
        third.restore(&saved);
        let said = ask(&mut third, "What word did I ask you to remember?");
        assert!(said.contains("marzipan"), "replayed: {said}");
    }
}
