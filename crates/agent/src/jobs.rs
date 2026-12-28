//! Background jobs: commands that run on after the tool call that started them,
//! their output going to a log. Each conversation has its own ([`Jobs`]): when one finishes,
//! its model hears of it at its next step (through its [inbox](crate::inbox)), and whoever's
//! listening is told.

use std::fs::File;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::inbox::Inbox;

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
    /// It ended, leaving what it started running in its group.
    left: bool,
}

impl Job {
    /// It in a line: id, state, how long, command.
    pub fn line(&self) -> String {
        format!("{} [{}] {}s  {}", self.id, self.ended.as_deref().unwrap_or("running"), self.started.elapsed().as_secs(), self.command)
    }
}

type Finished = Arc<dyn Fn(&Job) + Send + Sync>;

/// A conversation's jobs: a handle, its clones all the same ones.
#[derive(Clone)]
pub struct Jobs {
    all: Arc<Mutex<Vec<Job>>>,
    /// Told when one ends.
    inbox: Inbox,
    finished: Finished,
}

impl Default for Jobs {
    fn default() -> Self {
        Self::new(Inbox::default(), |_| {})
    }
}

impl Jobs {
    /// Jobs whose ends `inbox` hears of, and `finished` is told.
    pub fn new(inbox: Inbox, finished: impl Fn(&Job) + Send + Sync + 'static) -> Self {
        Self { all: Arc::default(), inbox, finished: Arc::new(finished) }
    }

    /// Who's told when one ends, from now on.
    pub fn on_finished(&mut self, finished: impl Fn(&Job) + Send + Sync + 'static) {
        self.finished = Arc::new(finished);
    }

    pub fn all(&self) -> Vec<Job> {
        self.all.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn running(&self) -> usize {
        self.all().iter().filter(|job| job.ended.is_none()).count()
    }

    /// Start `command` in the background: its id, and where its output goes.
    pub fn start(&self, command: &str, cwd: &Path) -> Result<String, String> {
        let id = self.all().iter().map(|job| job.id).max().unwrap_or(0) + 1;
        let dir = std::env::temp_dir().join(format!("tau-jobs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let log = dir.join(format!("{:x}-{id}.log", Arc::as_ptr(&self.all) as usize));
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
        let job = Job { id, command: command.to_string(), log: log.clone(), started: Instant::now(), pgid: child.id() as i32, ended: None, left: false };
        crate::reaper::watch(job.pgid);
        self.all.lock().unwrap_or_else(|e| e.into_inner()).push(job);
        let jobs = self.clone();
        std::thread::spawn(move || {
            let how = match child.wait() {
                Ok(status) => match status.code() {
                    Some(code) => format!("exit code {code}"),
                    None => "killed".to_string(),
                },
                Err(e) => e.to_string(),
            };
            let finished = {
                let mut all = jobs.all.lock().unwrap_or_else(|e| e.into_inner());
                let Some(job) = all.iter_mut().find(|job| job.id == id) else { return };
                job.ended = Some(how.clone());
                // What it left running in the background stays watched.
                job.left = unsafe { libc::kill(-job.pgid, 0) } == 0;
                if !job.left {
                    crate::reaper::forget(job.pgid);
                }
                job.clone()
            };
            let took = finished.started.elapsed().as_secs();
            jobs.inbox.note(format!("Background job {id} (`{}`) finished after {took}s: {how}. Its output: jobs output {id}.", first_line(&finished.command)));
            (jobs.finished)(&finished);
        });
        Ok(format!("Started background job {id}. Its output goes to {}; read it with the jobs tool (output {id}).", log.display()))
    }

    /// The `jobs` tool.
    pub fn act(&self, action: &str, id: Option<u64>) -> Result<String, String> {
        let find = |id: Option<u64>| -> Result<Job, String> {
            let id = id.ok_or("which job? give its `id`")?;
            self.all().into_iter().find(|job| job.id == id).ok_or(format!("there's no job {id}"))
        };
        match action {
            "list" => Ok(self.list()),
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
                crate::reaper::forget(job.pgid);
                Ok(format!("Killed job {}.", job.id))
            }
            other => Err(format!("no action `{other}`: list, output or kill")),
        }
    }

    /// Each, as a list shows it.
    pub fn shown(&self) -> Vec<tau_protocol::JobShown> {
        self.all()
            .into_iter()
            .map(|job| tau_protocol::JobShown { id: job.id, command: job.command.clone(), ended: job.ended.clone(), secs: job.started.elapsed().as_secs() })
            .collect()
    }

    /// A line each.
    pub fn list(&self) -> String {
        let jobs = self.all();
        if jobs.is_empty() {
            return "No background jobs.".into();
        }
        jobs.iter().map(Job::line).collect::<Vec<_>>().join("\n")
    }

    /// Those still running, and what those that ended left running, killed: its conversation's
    /// closed, or tau quits.
    pub fn kill(&self) {
        let mut all = self.all.lock().unwrap_or_else(|e| e.into_inner());
        for job in all.iter_mut().filter(|job| job.ended.is_none() || job.left) {
            unsafe { libc::kill(-job.pgid, libc::SIGKILL) };
            crate::reaper::forget(job.pgid);
            job.left = false;
        }
    }
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or_default()
}
