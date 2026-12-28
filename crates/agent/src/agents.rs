//! A session's agents, run for its plugin: each turn on a thread of its own, what it says
//! sent back as [`Incoming`], for the host's loop to hand to [`Agents::receive`].

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use tau_protocol::{AgentId, Command, Heard, MAIN, Setup};

use crate::inbox::Inbox;
use crate::jobs::{Job, Jobs};
use crate::{Agent, Event, Verdict};

pub struct Incoming(AgentId, From);

enum From {
    Said(Event),
    Asks { call: String, name: String, input: String, answer: mpsc::Sender<Verdict> },
    Models { models: Vec<crate::Model>, current: String, wanted: Option<Result<String, String>> },
    Finished(Job),
}

struct Hosted {
    agent: Arc<Mutex<Agent>>,
    model: String,
    inbox: Inbox,
    jobs_of: Jobs,
    cancel: Option<Arc<AtomicBool>>,
    asking: HashMap<String, mpsc::Sender<Verdict>>,
    jobs: usize,
    cwd: PathBuf,
    bash: bool,
    shells: Vec<Arc<AtomicBool>>,
    shelled: u64,
    saved: Mutex<Value>,
    held: Arc<Mutex<Option<Setup>>>,
}

type Out = Arc<dyn Fn(Incoming) + Send + Sync>;

pub struct Agents {
    agents: BTreeMap<AgentId, Hosted>,
    wanted: Option<String>,
    restoring: Option<Value>,
    send: Out,
}

fn lock(agent: &Mutex<Agent>) -> std::sync::MutexGuard<'_, Agent> {
    agent.lock().unwrap_or_else(|e| e.into_inner())
}

impl Agents {
    /// Agents whose news goes to `send`; the main one on `wanted`, or restored from `restoring`.
    pub fn new(wanted: Option<String>, restoring: Option<Value>, send: impl Fn(Incoming) + Send + Sync + 'static) -> Self {
        Self { agents: BTreeMap::new(), wanted, restoring, send: Arc::new(send) }
    }

    pub fn model(&self) -> &str {
        self.agents.get(&MAIN).map_or("", |hosted| &hosted.model)
    }

    pub fn working(&self) -> bool {
        self.agents.values().any(|hosted| hosted.cancel.is_some())
    }

    pub fn jobs(&self) -> usize {
        self.agents.values().map(|hosted| hosted.jobs_of.running()).sum()
    }

    /// Every job of its agents', ended or not.
    pub fn all_jobs(&self) -> Vec<Job> {
        self.agents.values().flat_map(|hosted| hosted.jobs_of.all()).collect()
    }

    /// The main agent's conversation, to save: as it was saved, till it's taken up.
    pub fn save(&self) -> Value {
        match self.agents.get(&MAIN) {
            Some(hosted) => match hosted.agent.try_lock() {
                Ok(agent) => {
                    let saved = agent.save();
                    *hosted.saved.lock().unwrap_or_else(|e| e.into_inner()) = saved.clone();
                    saved
                }
                Err(std::sync::TryLockError::Poisoned(agent)) => agent.into_inner().save(),
                Err(std::sync::TryLockError::WouldBlock) => hosted.saved.lock().unwrap_or_else(|e| e.into_inner()).clone(),
            },
            None => self.restoring.clone().unwrap_or_default(),
        }
    }

    pub fn command(&mut self, id: AgentId, command: Command) -> Option<Heard> {
        let hosted = self.agents.get_mut(&id)?;
        let idle = hosted.cancel.is_none();
        let busy = || Heard::Error("the agent is working".into());
        match command {
            Command::Run(prompt) if idle => self.start_turn(id, prompt),
            Command::Run(_) => return Some(busy()),
            Command::Cancel => {
                if let Some(cancel) = &hosted.cancel {
                    cancel.store(true, Ordering::SeqCst);
                }
                for shell in hosted.shells.drain(..) {
                    shell.store(true, Ordering::SeqCst);
                }
            }
            Command::Shell(_) if !hosted.bash => return Some(Heard::Error("this agent may not run bash".into())),
            Command::CompleteShell(_) if !hosted.bash => {}
            Command::CompleteShell(line) => {
                let (cwd, send) = (hosted.cwd.clone(), self.send.clone());
                std::thread::spawn(move || {
                    let (from, options) = crate::tools::complete_shell(&line, &cwd);
                    send(Incoming(id, From::Said(Event::ShellCompleted { line, from, options })));
                });
            }
            Command::Shell(command) => {
                hosted.shelled += 1;
                let call = format!("shell-{}", hosted.shelled);
                let cancel = Arc::new(AtomicBool::new(false));
                hosted.shells.retain(|shell| Arc::strong_count(shell) > 1);
                hosted.shells.push(cancel.clone());
                let (cwd, jobs, send) = (hosted.cwd.clone(), hosted.jobs_of.clone(), self.send.clone());
                std::thread::spawn(move || {
                    send(Incoming(id, From::Said(Event::ToolCall { id: call.clone(), name: "bash".into(), summary: command.clone() })));
                    let ran = crate::tools::run("bash", &serde_json::json!({ "command": command }), &cwd, &jobs, &cancel);
                    let (output, error) = ran.map_or_else(|why| (why, true), |out| (out, false));
                    send(Incoming(id, From::Said(Event::ToolResult { id: call, output, error })));
                });
            }
            Command::Steer(text) => hosted.inbox.steer(text),
            Command::Withdraw(text) => return hosted.inbox.withdraw(&text).then_some(Heard::Withdrawn(text)),
            Command::SetModel(wanted) if idle => {
                let set = lock(&hosted.agent).set_model(&wanted);
                if let Ok(model) = &set {
                    hosted.model = model.clone();
                    if id == MAIN {
                        remember_model(model);
                    }
                }
                return Some(Heard::ModelSet(set));
            }
            Command::SetModel(_) => return Some(Heard::ModelSet(Err("it's working".into()))),
            Command::Clear if idle => lock(&hosted.agent).clear(),
            Command::Clear => return Some(busy()),
            Command::Jobs => return Some(Heard::Jobs(hosted.jobs_of.list())),
            Command::ListJobs => return Some(Heard::JobList(hosted.jobs_of.shown())),
            Command::KillJob(job) => {
                hosted.jobs_of.act("kill", Some(job)).ok();
                return Some(Heard::JobList(hosted.jobs_of.shown()));
            }
            Command::JobOutput(job) => {
                let text = hosted.jobs_of.act("output", Some(job)).unwrap_or_else(|why| why);
                let text = text.split_once('\n').map_or(String::new(), |(_, rest)| rest.to_string());
                return Some(Heard::JobOutput { id: job, text });
            }
            Command::KillJobs => {
                hosted.jobs_of.kill();
                hosted.jobs = hosted.jobs_of.running();
                return Some(Heard::Running(hosted.jobs));
            }
            Command::Allow { call } => drop(hosted.asking.remove(&call).map(|answer| answer.send(Verdict::Run))),
            Command::Refuse { call, why } => drop(hosted.asking.remove(&call).map(|answer| answer.send(Verdict::Refuse(why)))),
        }
        None
    }

    /// Every turn stopped, and every background job of theirs: it's closing.
    pub fn stop(&mut self) {
        for hosted in self.agents.values_mut() {
            hosted.jobs_of.kill();
            if let Some(cancel) = &hosted.cancel {
                cancel.store(true, Ordering::SeqCst);
            }
        }
    }

    /// Agent `id`, set up: made, or (declared again, changed) set up anew.
    pub fn create(&mut self, id: AgentId, setup: Setup) -> Heard {
        // Asked for again, by a plugin reloaded: it's the same agent, set up anew.
        let bash = setup.tools.as_ref().is_none_or(|tools| tools.iter().any(|tool| tool == "bash"));
        if let Some(hosted) = self.agents.get_mut(&id) {
            hosted.bash = bash;
            let agent = hosted.agent.clone();
            match agent.try_lock() {
                Ok(mut agent) => agent.set_up(setup),
                Err(std::sync::TryLockError::Poisoned(agent)) => agent.into_inner().set_up(setup),
                Err(std::sync::TryLockError::WouldBlock) => *hosted.held.lock().unwrap_or_else(|e| e.into_inner()) = Some(setup),
            }
            let model = hosted.model.clone();
            self.list_models(id, agent, None);
            return Heard::Created { model };
        }
        let mut agent = Agent::new();
        let restoring = (id == MAIN).then(|| self.restoring.take()).flatten();
        if let Some(saved) = &restoring {
            agent.restore(saved);
        }
        agent.set_up(setup);
        let wanted = self.wanted.clone().filter(|_| restoring.is_none());
        if restoring.is_none()
            && wanted.is_none()
            && let Some(last) = last_model_file().and_then(|file| std::fs::read_to_string(file).ok())
        {
            agent.start_on(&last);
        }
        let model = wanted.clone().unwrap_or_else(|| agent.model());
        let send = self.send.clone();
        agent.on_job_finished(move |job| send(Incoming(id, From::Finished(job.clone()))));
        let (inbox, jobs_of, cwd, saved) = (agent.inbox(), agent.jobs(), agent.cwd.clone(), Mutex::new(agent.save()));
        let agent = Arc::new(Mutex::new(agent));
        let hosted = Hosted {
            agent: agent.clone(),
            model: model.clone(),
            inbox,
            jobs_of,
            cancel: None,
            asking: HashMap::new(),
            jobs: 0,
            cwd,
            bash,
            shells: vec![],
            shelled: 0,
            saved,
            held: Arc::default(),
        };
        self.agents.insert(id, hosted);
        self.list_models(id, agent, wanted);
        Heard::Created { model }
    }

    /// The models every provider has, asked for in the background.
    fn list_models(&self, id: AgentId, agent: Arc<Mutex<Agent>>, wanted: Option<String>) {
        let send = self.send.clone();
        std::thread::spawn(move || {
            let mut agent = lock(&agent);
            let models = agent.models();
            let wanted = wanted.map(|m| agent.set_model(&m));
            let current = agent.model();
            drop(agent);
            send(Incoming(id, From::Models { models, current, wanted }));
        });
    }

    fn start_turn(&mut self, id: AgentId, prompt: String) {
        let Some(hosted) = self.agents.get_mut(&id) else { return };
        let (agent, held) = (hosted.agent.clone(), hosted.held.clone());
        if id == MAIN {
            remember_model(&hosted.model);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        hosted.cancel = Some(cancel.clone());
        let send = self.send.clone();
        std::thread::spawn(move || {
            let mut agent = lock(&agent);
            if let Some(setup) = held.lock().unwrap_or_else(|e| e.into_inner()).take() {
                agent.set_up(setup);
            }
            let asking = send.clone();
            let stopped = cancel.clone();
            let gate = move |call: &str, name: &str, input: &Value| {
                let (answer, answered) = mpsc::channel();
                asking(Incoming(id, From::Asks { call: call.into(), name: name.into(), input: input.to_string(), answer }));
                loop {
                    match answered.recv_timeout(Duration::from_millis(50)) {
                        Ok(verdict) => return verdict,
                        Err(mpsc::RecvTimeoutError::Timeout) if !stopped.load(Ordering::SeqCst) => {}
                        Err(_) => return Verdict::Refuse("stopped by the user".into()),
                    }
                }
            };
            agent.run_gated(&prompt, &cancel, &gate, &mut |event| send(Incoming(id, From::Said(event))));
        });
    }

    /// What came in, as the plugin's told it.
    pub fn receive(&mut self, Incoming(id, from): Incoming) -> Vec<(AgentId, Heard)> {
        let Some(hosted) = self.agents.get_mut(&id) else { return vec![] };
        let mut heard = vec![];
        match from {
            From::Asks { call, name, input, answer } => {
                hosted.asking.insert(call.clone(), answer);
                let always = crate::extensions::asks(&name);
                heard.push(Heard::Asks { call, name, input, always });
            }
            From::Models { models, current, wanted } => {
                hosted.model = current.clone();
                if let Some(Err(why)) = wanted {
                    heard.push(Heard::Error(format!("Couldn't use the model asked for: {why}")));
                }
                let models = models.into_iter().map(|m| tau_protocol::Model { provider: m.provider, id: m.id, name: m.name, about: m.about }).collect();
                heard.push(Heard::Models { models, current });
            }
            From::Finished(job) => heard.push(Heard::JobFinished { id: job.id, ended: job.ended.unwrap_or_default(), command: job.command }),
            From::Said(event) => {
                if matches!(event, Event::Done { .. }) {
                    hosted.cancel = None;
                    hosted.asking.clear();
                }
                heard.push(event);
            }
        }
        heard.extend(self.count_jobs(id));
        heard.into_iter().map(|heard| (id, heard)).collect()
    }

    fn count_jobs(&mut self, id: AgentId) -> Option<Heard> {
        let hosted = self.agents.get_mut(&id)?;
        let running = hosted.jobs_of.running();
        (running != hosted.jobs).then(|| {
            hosted.jobs = running;
            Heard::Running(running)
        })
    }
}

fn last_model_file() -> Option<PathBuf> {
    tau_config::file("model")
}

fn remember_model(model: &str) {
    if let Some(file) = last_model_file() {
        drop(tau_config::keep(&file, model));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_asked_for_again_is_the_same_one() {
        let mut agents = Agents::new(None, None, |_| {});
        let setup = Setup { tools: Some(vec![]), ..Default::default() };
        agents.create(MAIN, setup.clone());
        let first = agents.agents[&MAIN].agent.clone();
        agents.create(MAIN, setup);
        assert!(Arc::ptr_eq(&first, &agents.agents[&MAIN].agent));
        assert_eq!(agents.agents.len(), 1);
    }

    #[test]
    fn set_up_again_while_a_turn_holds_it_waits_for_the_next_turn_not_the_window() {
        let mut agents = Agents::new(None, None, |_| {});
        agents.create(MAIN, Setup { tools: Some(vec![]), ..Default::default() });
        let agent = agents.agents[&MAIN].agent.clone();
        let turn = lock(&agent);
        let started = std::time::Instant::now();
        agents.create(MAIN, Setup { tools: Some(vec![]), approve: true, ..Default::default() });
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(agents.agents[&MAIN].held.lock().unwrap().as_ref().map(|setup| setup.approve), Some(true));
        drop(turn);
    }
}
