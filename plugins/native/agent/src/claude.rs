//! `claude`: Claude through the Agent SDK, under the user's Claude login: a Node process
//! of its own (`sidecar/sidecar.mjs`), spoken to in JSON lines. Claude Code's tools are off
//! but its web ones, each allowed here first; the model calls tau's, and the sidecar hands
//! each call back here to run.

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Event;
use crate::provider::{Model, Provider, Turn};
use crate::tools::Spec;

/// What Claude Code says of a session it no longer has.
pub(crate) const SESSION_GONE: &str = "No conversation found with session ID";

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

/// What the sidecar's told, a JSON line each.
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ToSidecar<'a> {
    /// A turn: Claude Code's web tools, of `web`, each allowed here first.
    Turn {
        prompt: &'a str,
        cwd: &'a Path,
        model: &'a str,
        system: &'a str,
        tools: Vec<Spec>,
        web: [&'a str; 0],
        resume: Option<&'a str>,
    },
    ToolResult {
        id: &'a str,
        output: String,
        image: Option<Picture>,
        error: bool,
    },
    Interrupt,
    /// The models the user's login can use.
    Models {
        cwd: &'a Path,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Picture {
    mime_type: String,
    data: String,
}

/// What the sidecar says, a JSON line each.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum FromSidecar {
    /// The turn's session, Claude Code's name for the conversation.
    Session {
        session: String,
    },
    Text {
        text: String,
    },
    Thinking {
        text: String,
    },
    ToolCall {
        id: String,
        name: String,
        input: Value,
    },
    Usage {
        #[serde(default)]
        context: u64,
        #[serde(default)]
        written: u64,
    },
    Done {
        #[serde(default)]
        error: Option<String>,
    },
    Models {
        models: Vec<Listed>,
    },
    /// That it's still at it, and what else it says.
    #[serde(other)]
    Other,
}

/// A model, as Claude Code lists it.
#[derive(Deserialize)]
struct Listed {
    value: String,
    #[serde(default)]
    resolved: Option<String>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    about: String,
}

/// The sidecar and what it needs, built in, for when tau runs with nothing beside it.
const SIDECAR: &str = include_str!("../sidecar/sidecar.mjs");
const PACKAGE: &str = include_str!("../sidecar/package.json");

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
        tau_process::reaper::forget(pgid);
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
                .env("PATH", tau_process::login_path())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .process_group(0)
                .spawn()
                .map_err(|e| format!("couldn't start node: {e}"))?;
            tau_process::reaper::watch(child.id() as i32);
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
        send(&sidecar.stdin, &ToSidecar::Models { cwd: &cwd }).map_err(|e| e.to_string())?;
        for line in sidecar.lines.by_ref() {
            let Ok(FromSidecar::Models { models }) = serde_json::from_str(&line.map_err(|e| e.to_string())?) else { continue };
            return Ok(models
                .into_iter()
                .map(|m| Model { provider: "claude".into(), id: m.value, resolved: m.resolved, name: m.name, about: m.about })
                .collect());
        }
        self.process = None;
        Err("the agent exited".into())
    }

    fn turn(&mut self, prompt: &str, with: &Turn, cancel: &AtomicBool, emit: &mut dyn FnMut(Event)) {
        let turn = serde_json::to_string(&ToSidecar::Turn {
            prompt,
            cwd: &self.cwd,
            model: &self.model,
            system: &with.system,
            tools: with.tools(),
            web: [],
            resume: self.session.as_deref(),
        })
        .expect("it's JSON");
        let sidecar = match self.start() {
            Ok(sidecar) => sidecar,
            Err(e) => return emit(Event::Error(e)),
        };
        if let Err(e) = send_line(&sidecar.stdin, &turn) {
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
        self.session = serde_json::from_value(saved.clone()).unwrap_or_default();
    }
}

fn watch(stdin: &Mutex<ChildStdin>, pid: i32, cancel: &AtomicBool, done: &AtomicBool, pulse: &Pulse, stalled: &AtomicBool) {
    let mut interrupted = false;
    while !done.load(Ordering::SeqCst) {
        if cancel.load(Ordering::SeqCst) && !interrupted {
            send(stdin, &ToSidecar::Interrupt).ok();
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
        let Ok(message) = serde_json::from_str::<FromSidecar>(&line) else { continue };
        match message {
            FromSidecar::Session { session: named } => *session = Some(named),
            FromSidecar::Text { text } => emit(Event::Text(text)),
            FromSidecar::Thinking { text } => emit(Event::Thinking(text)),
            FromSidecar::ToolCall { id, name, input } => {
                let (output, picture, error) = pulse.in_tool(|| crate::provider::call_tool(&id, &name, &input, with, cancel, emit));
                let image = picture.map(|p| Picture { mime_type: p.mime, data: p.data });
                if send(stdin, &ToSidecar::ToolResult { id: &id, output, image, error }).is_err() {
                    return false;
                }
            }
            FromSidecar::Usage { context, written: more } => {
                *written += more;
                emit(Event::Usage { context, written: *written });
            }
            FromSidecar::Done { error } => {
                if let Some(error) = error.filter(|e| !e.is_empty()) {
                    emit(Event::Error(error));
                }
                return true;
            }
            FromSidecar::Models { .. } | FromSidecar::Other => {}
        }
    }
    false
}

fn send(stdin: &Mutex<ChildStdin>, message: &ToSidecar) -> std::io::Result<()> {
    send_line(stdin, &serde_json::to_string(message)?)
}

fn send_line(stdin: &Mutex<ChildStdin>, line: &str) -> std::io::Result<()> {
    let mut stdin = stdin.lock().unwrap_or_else(|e| e.into_inner());
    writeln!(stdin, "{line}").and_then(|()| stdin.flush())
}

/// The sidecar script, ready to run, from the first place that has one:
///
/// 1. `TAU_SIDECAR`, a path to it
/// 2. the app bundle: `Tau.app/Contents/Resources/agent/`, with its packages
/// 3. the source tree tau was built from, once `npm install` has been run in `plugins/native/agent/sidecar/`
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
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("sidecar");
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
            .env("PATH", tau_process::login_path())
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
fn node() -> Option<PathBuf> {
    std::env::split_paths(&tau_process::login_path()).map(|dir| dir.join("node")).find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    //! Live, under the user's Claude login: `cargo test -p tau-host -- --ignored`.

    use super::*;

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
        saved.providers.insert("claude".into(), "00000000-0000-0000-0000-000000000000".into());
        let mut third = agent();
        third.restore(&saved);
        let said = ask(&mut third, "What word did I ask you to remember?");
        assert!(said.contains("marzipan"), "replayed: {said}");
    }
}
