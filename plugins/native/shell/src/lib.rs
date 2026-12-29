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
use tau_protocol::{Cmd, Doing, Error, Flags, Manifest, Msg, View};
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

fn string<'a>(input: &'a Value, key: &str) -> Result<&'a str, String> {
    input[key].as_str().ok_or(format!("missing `{key}`"))
}

impl App for Shell {
    fn manifest() -> Manifest {
        let mut provides = vec![
            command(
                "bash",
                &format!(
                    "Run a shell command in the home folder. stdout and stderr together; the end is kept if it's long. Timeout {BASH_TIMEOUT}s unless given. \
                     With background: true it returns at once with a job id, its output going to a log: for servers, watchers and long builds."
                ),
                json!({ "type": "object", "properties": {
                    "command": { "type": "string" },
                    "timeout": { "type": "integer", "description": "Seconds (not for background jobs)" },
                    "background": { "type": "boolean", "description": "Run as a background job" }
                }, "required": ["command"] }),
            ),
            command(
                "jobs",
                "Background jobs: list them, read the end of one's output, kill one, or wait for one to end. \
                 (`shown`: each as a list shows it; `watch`: that, again each time they change, till it's stopped.)",
                json!({ "type": "object", "properties": {
                    "action": { "type": "string", "enum": ["list", "output", "kill", "wait", "shown", "watch"] },
                    "id": { "type": "integer", "description": "The job, for output, kill and wait" }
                }, "required": ["action"] }),
            ),
            command(
                "complete",
                "What finishes the last word of a command line: commands first, then files. Where the word starts, and the choices.",
                json!({ "type": "object", "properties": { "line": { "type": "string" } }, "required": ["line"] }),
            ),
        ];
        for command in &mut provides {
            command.changes = command.name == "bash";
            command.hidden = command.name == "complete";
        }
        Manifest { about: "run any command: which can do anything you can".into(), provides, ..tau_sdk::manifest("shell") }
    }

    fn init(_: Flags) -> (Self, Vec<Cmd>) {
        (Shell::default(), vec![])
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        match msg {
            Msg::Used { call, command, input, caller } => {
                let mut busy = vec![];
                let said = self.used(call, &command, input, caller, &mut busy);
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
    fn used(&mut self, call: u64, command: &str, input: Value, caller: u64, busy: &mut Vec<Cmd>) -> Option<Result<Value, Error>> {
        let jobs = self.jobs.entry(caller).or_default().clone();
        Some(match command {
            "bash" if input["background"] == true => {
                let command = string(&input, "command").map(str::to_string);
                let started = command.and_then(|command| jobs.start(&command, &home()));
                if let Ok((id, _)) = &started {
                    busy.push(busy_till_done(caller, *id, jobs.clone()));
                }
                started.map(|(id, said)| json!({ "text": said, "job": id })).map_err(Error::from)
            }
            "bash" => {
                let command = match string(&input, "command") {
                    Ok(command) => command.to_string(),
                    Err(why) => return Some(Err(why.into())),
                };
                let timeout = input["timeout"].as_u64().unwrap_or(BASH_TIMEOUT);
                answer_blocking(call, move |stop| tools::bash(&command, &home(), timeout, stop).map(Value::String).map_err(Error::from));
                return None;
            }
            "jobs" => match input["action"].as_str().unwrap_or("list") {
                "wait" => {
                    let Some(id) = input["id"].as_u64() else { return Some(Err("which job? give its `id`".into())) };
                    answer_blocking(call, move |stop| jobs.wait(id, stop).map(Value::String).map_err(Error::from));
                    return None;
                }
                "shown" => Ok(json!(jobs.shown())),
                "watch" => {
                    tasks::answer(call, async move {
                        let mut told = None;
                        loop {
                            let (jobs, was) = (jobs.clone(), told.clone());
                            let (now, shown) = blocking(move |stop| changed(&jobs, was, stop)).await?.ok_or_else(Error::stopped)?;
                            tasks::data(json!(shown));
                            told = Some(now);
                        }
                    });
                    return None;
                }
                action => jobs.act(action, input["id"].as_u64()).map(Value::String).map_err(Error::from),
            },
            "complete" => string(&input, "line").map(|line| {
                let (from, options) = tools::complete_shell(line, &home());
                json!({ "from": from, "options": options })
            }).map_err(Error::from),
            other => Err(Error::no_command("shell", other)),
        })
    }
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
}
