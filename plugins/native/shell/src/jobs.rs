//! Background jobs: commands that run on after the call that started them, their output going
//! to a log. Each instance has its own ([`Jobs`]); who waits for one is told when it ends.

use std::fs::File;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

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

/// An instance's jobs: a handle, its clones all the same ones.
#[derive(Clone, Default)]
pub struct Jobs {
    all: Arc<(Mutex<Vec<Job>>, Condvar)>,
}

impl Jobs {
    pub fn all(&self) -> Vec<Job> {
        self.all.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn running(&self) -> usize {
        self.all().iter().filter(|job| job.ended.is_none()).count()
    }

    /// Start `command` in the background: its id, and what's said of it.
    pub fn start(&self, command: &str, cwd: &Path) -> Result<(u64, String), String> {
        let id = self.all().iter().map(|job| job.id).max().unwrap_or(0) + 1;
        let dir = std::env::temp_dir().join(format!("tau-jobs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let log = dir.join(format!("{:x}-{id}.log", Arc::as_ptr(&self.all) as *const () as usize));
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
        tau_process::reaper::watch(job.pgid);
        self.all.0.lock().unwrap_or_else(|e| e.into_inner()).push(job);
        let jobs = self.clone();
        std::thread::spawn(move || {
            let how = match child.wait() {
                Ok(status) => match status.code() {
                    Some(code) => format!("exit code {code}"),
                    None => "killed".to_string(),
                },
                Err(e) => e.to_string(),
            };
            {
                let mut all = jobs.all.0.lock().unwrap_or_else(|e| e.into_inner());
                let Some(job) = all.iter_mut().find(|job| job.id == id) else { return };
                job.ended = Some(how);
                // What it left running in the background stays watched.
                job.left = unsafe { libc::kill(-job.pgid, 0) } == 0;
                if !job.left {
                    tau_process::reaper::forget(job.pgid);
                }
            }
            jobs.all.1.notify_all();
        });
        Ok((
            id,
            format!("Started background job {id}. Its output goes to {}; read it with shell_jobs (output {id}). You're told when it finishes.", log.display()),
        ))
    }

    /// Once job `id` has ended: what's said of it.
    pub fn wait(&self, id: u64, stop: &std::sync::atomic::AtomicBool) -> Result<String, String> {
        let (all, ended) = &*self.all;
        let mut jobs = all.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let job = jobs.iter().find(|job| job.id == id).ok_or(format!("there's no job {id}"))?;
            if let Some(how) = &job.ended {
                let took = job.started.elapsed().as_secs();
                return Ok(format!("Background job {id} (`{}`) finished after {took}s: {how}. Its output: shell_jobs output {id}.", first_line(&job.command)));
            }
            if stop.load(std::sync::atomic::Ordering::SeqCst) {
                return Err("stopped".into());
            }
            jobs = ended.wait_timeout(jobs, std::time::Duration::from_millis(200)).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// The `shell.jobs` command.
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
                tau_process::reaper::forget(job.pgid);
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
        let mut all = self.all.0.lock().unwrap_or_else(|e| e.into_inner());
        for job in all.iter_mut().filter(|job| job.ended.is_none() || job.left) {
            unsafe { libc::kill(-job.pgid, libc::SIGKILL) };
            tau_process::reaper::forget(job.pgid);
            job.left = false;
        }
    }
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_job_left_running_goes_with_its_conversation() {
        let jobs = Jobs::default();
        let dir = std::env::temp_dir();
        let pid = dir.join(format!("tau-left-{}", std::process::id()));
        let command = format!("sleep 30 & echo $! > {}", pid.display());
        jobs.start(&command, &dir).unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while jobs.running() > 0 && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let left: i32 = std::fs::read_to_string(&pid).unwrap().trim().parse().unwrap();
        assert_eq!(unsafe { libc::kill(left, 0) }, 0, "still running after its job ended");
        jobs.kill();
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(
            std::process::Command::new("ps")
                .args(["-p", &left.to_string(), "-o", "stat="])
                .output()
                .unwrap()
                .stdout
                .trim_ascii()
                .first()
                .is_none_or(|&s| s == b'Z'),
            "killed"
        );
        std::fs::remove_file(pid).ok();
    }
}
