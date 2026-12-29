//! `shell`: run any command, in bash, from home; and the background jobs commands start, each
//! instance's its own, killed when it closes.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::{Value, json};
use tau_protocol::Command;

use crate::jobs::Jobs;
use crate::tools::{self, BASH_TIMEOUT};
use crate::{Call, Caller, Native, command, string};

#[derive(Default)]
pub struct Shell {
    jobs: Mutex<HashMap<Caller, Jobs>>,
}

impl Shell {
    fn jobs(&self, caller: Caller) -> Jobs {
        self.jobs.lock().unwrap_or_else(|e| e.into_inner()).entry(caller).or_default().clone()
    }

    /// How many of `caller`'s jobs are running.
    pub fn running(&self, caller: Caller) -> usize {
        self.jobs.lock().unwrap_or_else(|e| e.into_inner()).get(&caller).map_or(0, Jobs::running)
    }
}

fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_else(|| "/".into())
}

impl Native for Shell {
    fn name(&self) -> &'static str {
        "shell"
    }

    fn can(&self) -> &'static str {
        "run any command: which can do anything you can"
    }

    fn provides(&self) -> Vec<Command> {
        vec![
            command(
                "bash",
                &format!(
                    "Run a shell command in the home folder. stdout and stderr together; the end is kept if it's long. Timeout {BASH_TIMEOUT}s unless given. \
                     With background: true it returns at once with a job id, its output going to a log: for servers, watchers and long builds. \
                     You're told when a background job finishes."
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
        ]
    }

    fn call(&self, call: Call) -> Result<Value, String> {
        let input = &call.input;
        let jobs = self.jobs(call.caller);
        match call.command {
            "bash" if input["background"] == true => {
                let (id, said) = jobs.start(string(input, "command")?, &home())?;
                Ok(json!({ "text": said, "job": id }))
            }
            "bash" => tools::bash(string(input, "command")?, &home(), input["timeout"].as_u64().unwrap_or(BASH_TIMEOUT), call.stop).map(Value::String),
            "jobs" => match input["action"].as_str().unwrap_or("list") {
                "wait" => jobs.wait(input["id"].as_u64().ok_or("which job? give its `id`")?, call.stop).map(Value::String),
                "shown" => Ok(json!(jobs.shown())),
                "watch" => {
                    let state = |jobs: &Jobs| jobs.shown().into_iter().map(|job| (job.id, job.ended)).collect::<Vec<_>>();
                    let mut told = None;
                    while !call.stop.load(Ordering::SeqCst) {
                        let now = state(&jobs);
                        if told.as_ref() != Some(&now) {
                            (call.data)(json!(jobs.shown()));
                            told = Some(now);
                        }
                        std::thread::sleep(Duration::from_millis(250));
                    }
                    Ok(Value::Null)
                }
                action => jobs.act(action, input["id"].as_u64()).map(Value::String),
            },
            "complete" => {
                let (from, options) = tools::complete_shell(string(input, "line")?, &home());
                Ok(json!({ "from": from, "options": options }))
            }
            other => Err(format!("there's no command `shell.{other}`")),
        }
    }

    fn summary(&self, command: &str, input: &Value) -> String {
        let s = |k: &str| input[k].as_str().unwrap_or_default().to_string();
        match command {
            "bash" if input["background"] == true => format!("{} &", s("command")),
            "bash" => s("command"),
            "jobs" => match input["id"].as_u64() {
                Some(id) => format!("{} {id}", s("action")),
                None => s("action"),
            },
            _ => crate::first_string(input),
        }
    }

    fn closed(&self, caller: Caller) {
        if let Some(jobs) = self.jobs.lock().unwrap_or_else(|e| e.into_inner()).remove(&caller) {
            jobs.kill();
        }
    }

    fn stop(&self) {
        for jobs in self.jobs.lock().unwrap_or_else(|e| e.into_inner()).values() {
            jobs.kill();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use super::*;

    #[test]
    fn a_background_job_is_waited_for_and_its_output_read_by_its_own_instance_only() {
        let shell = Shell::default();
        let no = AtomicBool::new(false);
        let call = |caller, command, input| shell.call(Call { caller, command, input, stop: &no, data: &|_| {} });
        let started = call(1, "bash", json!({ "command": "echo one; sleep 0.3; echo two", "background": true })).unwrap();
        let id = started["job"].as_u64().unwrap();
        assert!(call(1, "jobs", json!({ "action": "list" })).unwrap().as_str().unwrap().contains("running"));
        assert!(call(1, "jobs", json!({ "action": "wait", "id": id })).unwrap().as_str().unwrap().contains("exit code 0"));
        let out = call(1, "jobs", json!({ "action": "output", "id": id })).unwrap();
        assert!(out.as_str().unwrap().contains("one\ntwo"), "{out}");
        assert_eq!(call(2, "jobs", json!({ "action": "list" })).unwrap(), "No background jobs.");
        assert!(call(2, "jobs", json!({ "action": "output", "id": id })).is_err());
    }

    #[test]
    fn a_closed_instance_s_jobs_are_killed() {
        let shell = Shell::default();
        let no = AtomicBool::new(false);
        shell.call(Call { caller: 3, command: "bash", input: json!({ "command": "sleep 30", "background": true }), stop: &no, data: &|_| {} }).unwrap();
        assert_eq!(shell.running(3), 1);
        shell.closed(3);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(shell.running(3), 0);
    }
}
