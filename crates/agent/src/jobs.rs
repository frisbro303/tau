//! Background jobs: commands that run on after the tool call that started them,
//! their output going to a log. When one finishes, the model hears of it at its
//! next step (through the [inbox](crate::inbox)), and whoever's listening is told.

use std::fs::File;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Instant;

use crate::inbox::{self, Inbox};

/// What the end of a job's output shows at most, in lines.
const TAIL_LINES: usize = 200;

#[derive(Clone, Debug)]
pub struct Job {
    pub id: u64,
    pub command: String,
    pub log: PathBuf,
    pub started: Instant,
    /// Its process group.
    pgid: i32,
    /// How it ended, once it has.
    pub ended: Option<String>,
    /// The conversation that started it: it hears of its end.
    pub owner: Inbox,
}

static JOBS: Mutex<Vec<Job>> = Mutex::new(Vec::new());
type Listener = Box<dyn Fn(&Job) + Send + Sync>;
static LISTENER: Mutex<Option<Listener>> = Mutex::new(None);

/// Be told when a job finishes (one listener: the app's).
pub fn on_finished(listener: impl Fn(&Job) + Send + Sync + 'static) {
    *LISTENER.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(listener));
}

/// The jobs there are, running or not.
pub fn all() -> Vec<Job> {
    JOBS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The jobs `owner`'s conversation started.
pub fn of(owner: &Inbox) -> Vec<Job> {
    all().into_iter().filter(|job| job.owner == *owner).collect()
}

pub fn running(owner: &Inbox) -> usize {
    of(owner).iter().filter(|job| job.ended.is_none()).count()
}

/// Start `command` in the background: its id, and where its output goes.
pub fn start(command: &str, cwd: &Path) -> Result<String, String> {
    let id = JOBS.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|job| job.id).max().unwrap_or(0) + 1;
    let dir = std::env::temp_dir().join(format!("tau-jobs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let log = dir.join(format!("{id}.log"));
    let file = File::create(&log).map_err(|e| e.to_string())?;
    let err = file.try_clone().map_err(|e| e.to_string())?;
    // Its own process group: killing it kills what it started.
    let mut child = Command::new("/bin/bash")
        .arg("-c")
        .arg(command)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(file)
        .stderr(err)
        .process_group(0)
        .spawn()
        .map_err(|e| format!("couldn't start bash: {e}"))?;
    let job =
        Job { id, command: command.to_string(), log: log.clone(), started: Instant::now(), pgid: child.id() as i32, ended: None, owner: inbox::current() };
    JOBS.lock().unwrap_or_else(|e| e.into_inner()).push(job);
    std::thread::spawn(move || {
        let how = match child.wait() {
            Ok(status) => match status.code() {
                Some(code) => format!("exit code {code}"),
                None => "killed".to_string(),
            },
            Err(e) => e.to_string(),
        };
        let finished = {
            let mut jobs = JOBS.lock().unwrap_or_else(|e| e.into_inner());
            let Some(job) = jobs.iter_mut().find(|job| job.id == id) else { return };
            job.ended = Some(how.clone());
            job.clone()
        };
        let took = finished.started.elapsed().as_secs();
        finished.owner.note(format!("Background job {id} (`{}`) finished after {took}s: {how}. Its output: jobs output {id}.", first_line(&finished.command)));
        if let Some(listener) = LISTENER.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            listener(&finished);
        }
    });
    Ok(format!("Started background job {id}. Its output goes to {}; read it with the jobs tool (output {id}).", log.display()))
}

/// The `jobs` tool: on the current conversation's jobs.
pub fn act(action: &str, id: Option<u64>) -> Result<String, String> {
    let find = |id: Option<u64>| -> Result<Job, String> {
        let id = id.ok_or("which job? give its `id`")?;
        of(&inbox::current()).into_iter().find(|job| job.id == id).ok_or(format!("there's no job {id}"))
    };
    match action {
        "list" => Ok(list(&inbox::current())),
        "output" => {
            let job = find(id)?;
            let text = std::fs::read_to_string(&job.log).unwrap_or_default();
            let lines: Vec<&str> = text.lines().collect();
            let shown = crate::tools::tail(&lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n"));
            let state = job.ended.as_deref().unwrap_or("running");
            Ok(format!("[job {} {state}]\n{}", job.id, if shown.is_empty() { "(no output yet)" } else { &shown }))
        }
        "kill" => {
            let job = find(id)?;
            if job.ended.is_some() {
                return Ok(format!("Job {} had already finished.", job.id));
            }
            unsafe { libc::kill(-job.pgid, libc::SIGKILL) };
            Ok(format!("Killed job {}.", job.id))
        }
        other => Err(format!("no action `{other}`: list, output or kill")),
    }
}

/// `owner`'s jobs, a line each.
pub fn list(owner: &Inbox) -> String {
    let jobs = of(owner);
    if jobs.is_empty() {
        return "No background jobs.".into();
    }
    jobs.iter()
        .map(|job| format!("{} [{}] {}s  {}", job.id, job.ended.as_deref().unwrap_or("running"), job.started.elapsed().as_secs(), job.command))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Kill `owner`'s jobs still running: when its conversation's closed.
pub fn kill_of(owner: &Inbox) {
    kill(&of(owner));
}

/// Kill every job still running: when tau quits.
pub fn kill_all() {
    kill(&all());
}

fn kill(jobs: &[Job]) {
    for job in jobs.iter().filter(|job| job.ended.is_none()) {
        unsafe { libc::kill(-job.pgid, libc::SIGKILL) };
    }
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or_default()
}
