//! `shell`, a plugin built into tau: run any command, in bash, from home; and the background
//! jobs commands start, each caller's its own (busy while they run), killed when it closes. What's long (a command
//! run, a job waited for, the jobs watched) is answered from a thread of its own.

mod jobs;
mod tools;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use tau_protocol::calls::Call;
use tau_protocol::calls::shell::{self, Action, Completed};
use tau_protocol::{Cmd, Command, Doing, Error, Flags, Manifest, Msg, View};
use tau_sdk::tasks::{self, answer_blocking, blocking};
use tau_sdk::{App, command};

use jobs::Jobs;
use tools::BASH_TIMEOUT;

#[derive(Default)]
pub struct Shell {
    /// Each caller's jobs.
    jobs: HashMap<u64, Jobs>,
}

fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_else(|| "/".into())
}

impl App for Shell {
    fn manifest() -> Manifest {
        let provides =
            vec![Command { changes: true, ..command::<shell::Bash>() }, command::<shell::Jobs>(), Command { hidden: true, ..command::<shell::Complete>() }];
        Manifest { about: "run any command: which can do anything you can".into(), provides, ..tau_sdk::manifest("shell") }
    }

    fn init(_: Flags) -> (Self, Vec<Cmd>) {
        (Shell::default(), vec![])
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        match msg {
            Msg::Used { call, command, input, caller } => {
                let mut busy = vec![];
                let said = self.used(call, &command, input, caller, &mut busy).transpose();
                busy.extend(said.map(|said| tau_sdk::done(call, said)));
                busy
            }
            Msg::Left(caller) => {
                if let Some(jobs) = self.jobs.remove(&caller) {
                    jobs.kill();
                }
                vec![]
            }
            Msg::Closing => {
                for jobs in self.jobs.values() {
                    jobs.kill();
                }
                vec![]
            }
            _ => vec![],
        }
    }

    fn view(&self) -> View {
        View::default()
    }
}

/// The jobs, once they're not as they were (`was`): how they are, and shown; none if it's stopped first.
type JobsNow = Vec<(u64, Option<String>)>;

fn changed(jobs: &Jobs, was: Option<JobsNow>, stop: &AtomicBool) -> Option<(JobsNow, Vec<tau_protocol::JobShown>)> {
    while !stop.load(Ordering::SeqCst) {
        let shown = jobs.shown();
        let now: JobsNow = shown.iter().map(|job| (job.id, job.ended.clone())).collect();
        if was.as_ref() != Some(&now) {
            return Some((now, shown));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    None
}

/// `caller`'s busy while its job `id` runs, or any other of its: tau's told so.
fn busy_till_done(caller: u64, id: u64, jobs: Jobs) -> Cmd {
    let waited = blocking(move |stop| jobs.wait(id, stop).is_ok() && jobs.running() == 0);
    let done = move |_: &mut Shell, idle: Result<bool, Error>| match idle {
        Ok(true) => vec![Cmd::Doing { caller, doing: Doing::Nothing }],
        _ => vec![],
    };
    tasks::spawn(waited, done).detach();
    Cmd::Doing { caller, doing: Doing::Busy }
}

impl Shell {
    /// A use of `command`: what it says now, or none if it's answered later, from a thread.
    fn used(&mut self, call: u64, command: &str, input: Value, caller: u64, busy: &mut Vec<Cmd>) -> Result<Option<Value>, Error> {
        let jobs = self.jobs.entry(caller).or_default().clone();
        match command {
            "bash" => {
                let bash = shell::Bash::read(input)?;
                if bash.background {
                    let (id, said) = jobs.start(&bash.command, &home())?;
                    busy.push(busy_till_done(caller, id, jobs));
                    return Ok(Some(json!({ "text": said, "job": id })));
                }
                let timeout = bash.timeout.unwrap_or(BASH_TIMEOUT);
                answer_blocking(call, move |stop| Ok(Value::String(tools::bash(&bash.command, &home(), timeout, stop)?)));
                Ok(None)
            }
            "jobs" => {
                let asked = shell::Jobs::read(input)?;
                let id = || asked.id.ok_or("which job? give its `id`");
                match asked.action {
                    Action::List => Ok(Some(Value::String(jobs.list()))),
                    Action::Output => Ok(Some(Value::String(jobs.output(id()?)?))),
                    Action::Kill => Ok(Some(Value::String(jobs.kill_one(id()?)?))),
                    Action::Shown => Ok(Some(json!(jobs.shown()))),
                    Action::Wait => {
                        let id = id()?;
                        answer_blocking(call, move |stop| Ok(Value::String(jobs.wait(id, stop)?)));
                        Ok(None)
                    }
                    Action::Watch => {
                        watch(call, jobs);
                        Ok(None)
                    }
                }
            }
            "complete" => {
                let (from, options) = tools::complete_shell(&shell::Complete::read(input)?.line, &home());
                Ok(Some(json!(Completed { from, options })))
            }
            other => Err(Error::no_command("shell", other)),
        }
    }
}

/// `call` answered with the jobs as a list shows them, and again each time they change, till
/// it's stopped.
fn watch(call: u64, jobs: Jobs) {
    tasks::answer(call, async move {
        let mut told = None;
        loop {
            let (jobs, was) = (jobs.clone(), told.clone());
            let (now, shown) = blocking(move |stop| changed(&jobs, was, stop)).await?.ok_or_else(Error::stopped)?;
            tasks::data(json!(shown));
            told = Some(now);
        }
    });
}

#[cfg(test)]
mod tests {
    use tau_protocol::{Part, Plugin};
    use tau_sdk::Runtime;

    use super::*;

    fn used(shell: &mut Runtime<Shell>, caller: u64, command: &str, input: Value) -> Result<Value, Error> {
        let said = shell.update(Msg::Used { call: 1, command: command.into(), input, caller }, 0).cmds;
        said.into_iter().find_map(|cmd| if let Cmd::Reply { call: 1, part: Part::Done(said) } = cmd { Some(said) } else { None }).expect("answered at once")
    }

    fn started() -> Runtime<Shell> {
        let mut shell = Runtime::default();
        shell.init(Flags::default(), 0);
        shell
    }

    #[test]
    fn a_background_job_is_waited_for_and_its_output_read_by_its_own_caller_only() {
        let mut shell = started();
        let started = used(&mut shell, 1, "bash", json!({ "command": "echo one; sleep 0.3; echo two", "background": true })).unwrap();
        let id = started["job"].as_u64().unwrap();
        assert!(used(&mut shell, 1, "jobs", json!({ "action": "list" })).unwrap().as_str().unwrap().contains("running"));
        let jobs = shell.app().unwrap().jobs[&1].clone();
        assert!(jobs.wait(id, &std::sync::atomic::AtomicBool::new(false)).unwrap().contains("exit code 0"));
        let out = used(&mut shell, 1, "jobs", json!({ "action": "output", "id": id })).unwrap();
        assert!(out.as_str().unwrap().contains("one\ntwo"), "{out}");
        assert_eq!(used(&mut shell, 2, "jobs", json!({ "action": "list" })).unwrap(), "No background jobs.");
        assert!(used(&mut shell, 2, "jobs", json!({ "action": "output", "id": id })).is_err());
    }

    #[test]
    fn a_callers_jobs_are_killed_when_it_leaves() {
        let mut shell = started();
        used(&mut shell, 3, "bash", json!({ "command": "sleep 30", "background": true })).unwrap();
        let jobs = shell.app().unwrap().jobs[&3].clone();
        assert_eq!(jobs.running(), 1);
        shell.update(Msg::Left(3), 0);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(jobs.running(), 0);
    }

    #[test]
    fn running_says_how_long_it_waits() {
        assert!(command::<shell::Bash>().description.contains(&format!("Timeout {BASH_TIMEOUT}s")));
    }
}
