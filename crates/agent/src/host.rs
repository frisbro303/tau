//! A session's agents, run for its plugin: each turn on a thread of its own, what it says
//! sent back as [`Incoming`], for the host's loop to hand to [`Host::receive`].

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use tau_protocol::{AgentId, Command, Heard, MAIN, Setup};

use crate::inbox::Inbox;
use crate::{Agent, Event, Verdict, jobs};

pub struct Incoming(AgentId, From);

enum From {
    Said(Event),
    Asks { call: String, name: String, input: String, answer: mpsc::Sender<Verdict> },
    Models { models: Vec<crate::Model>, current: String, wanted: Option<Result<String, String>> },
}

struct Hosted {
    agent: Arc<Mutex<Agent>>,
    model: String,
    inbox: Inbox,
    cancel: Option<Arc<AtomicBool>>,
    asking: HashMap<String, mpsc::Sender<Verdict>>,
    jobs: usize,
}

type Out = Arc<dyn Fn(Incoming) + Send + Sync>;

pub struct Host {
    agents: BTreeMap<AgentId, Hosted>,
    wanted: Option<String>,
    restoring: Option<Value>,
    send: Out,
}

fn lock(agent: &Mutex<Agent>) -> std::sync::MutexGuard<'_, Agent> {
    agent.lock().unwrap_or_else(|e| e.into_inner())
}

impl Host {
    /// Agents whose news goes to `send`; the main one on `wanted`, or restored from `restoring`.
    pub fn new(wanted: Option<String>, restoring: Option<Value>, send: impl Fn(Incoming) + Send + Sync + 'static) -> Self {
        Self { agents: BTreeMap::new(), wanted, restoring, send: Arc::new(send) }
    }

    /// What its main agent was to start with, if it hasn't been: the model wanted, and the
    /// conversation to go on with. They're no longer its.
    pub fn hand_over(&mut self) -> (Option<String>, Option<Value>) {
        match self.agents.contains_key(&MAIN) {
            true => (None, None),
            false => (self.wanted.take(), self.restoring.take().filter(|saved| !saved.is_null())),
        }
    }

    /// The conversation its main agent's to go on with, once it's created.
    pub fn restore_later(&mut self, saved: Value) {
        if !self.agents.contains_key(&MAIN) {
            self.restoring = Some(saved);
        }
    }

    pub fn model(&self) -> &str {
        self.agents.get(&MAIN).map_or("", |hosted| &hosted.model)
    }

    pub fn working(&self) -> bool {
        self.agents.values().any(|hosted| hosted.cancel.is_some())
    }

    pub fn jobs(&self) -> usize {
        self.agents.values().map(|hosted| jobs::running(&hosted.inbox)).sum()
    }

    pub fn owns(&self, job: &jobs::Job) -> bool {
        self.agents.values().any(|hosted| job.owner == hosted.inbox)
    }

    /// The main agent's conversation, to save: as it was saved, till it's taken up.
    pub fn save(&self) -> Value {
        match self.agents.get(&MAIN) {
            Some(hosted) => lock(&hosted.agent).save(),
            None => self.restoring.clone().unwrap_or_default(),
        }
    }

    pub fn command(&mut self, id: AgentId, command: Command) -> Option<Heard> {
        if let Command::Create(setup) = command {
            return Some(self.create(id, setup));
        }
        let hosted = self.agents.get_mut(&id)?;
        let idle = hosted.cancel.is_none();
        let busy = || Heard::Error("the agent is working".into());
        match command {
            Command::Create(_) => {}
            Command::Run(prompt) if idle => self.start_turn(id, prompt),
            Command::Run(_) => return Some(busy()),
            Command::Cancel => {
                if let Some(cancel) = &hosted.cancel {
                    cancel.store(true, Ordering::SeqCst);
                }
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
            Command::Jobs => return Some(Heard::Jobs(jobs::list(&hosted.inbox))),
            Command::KillJobs => {
                jobs::kill_of(&hosted.inbox);
                hosted.jobs = jobs::running(&hosted.inbox);
                return Some(Heard::Running(hosted.jobs));
            }
            Command::Allow { call } => drop(hosted.asking.remove(&call).map(|answer| answer.send(Verdict::Run))),
            Command::Refuse { call, why } => drop(hosted.asking.remove(&call).map(|answer| answer.send(Verdict::Refuse(why)))),
            Command::Return { call, result } => drop(hosted.asking.remove(&call).map(|answer| answer.send(Verdict::Answer(result)))),
        }
        None
    }

    fn create(&mut self, id: AgentId, setup: Setup) -> Heard {
        // Asked for again, by a plugin reloaded: it's the same agent, set up anew.
        if let Some(hosted) = self.agents.get(&id) {
            let agent = hosted.agent.clone();
            lock(&agent).set_up(setup);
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
        let inbox = agent.inbox();
        let agent = Arc::new(Mutex::new(agent));
        self.agents.insert(id, Hosted { agent: agent.clone(), model: model.clone(), inbox, cancel: None, asking: HashMap::new(), jobs: 0 });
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
        let agent = hosted.agent.clone();
        if id == MAIN {
            remember_model(&hosted.model);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        hosted.cancel = Some(cancel.clone());
        let send = self.send.clone();
        std::thread::spawn(move || {
            let mut agent = lock(&agent);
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
                heard.push(Heard::Asks { call, name, input });
            }
            From::Models { models, current, wanted } => {
                hosted.model = current.clone();
                if let Some(Err(why)) = wanted {
                    heard.push(Heard::Error(format!("Couldn't use the model asked for: {why}")));
                }
                let models = models.into_iter().map(|m| tau_protocol::Model { provider: m.provider, id: m.id, name: m.name, about: m.about }).collect();
                heard.push(Heard::Models { models, current });
            }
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
        let running = jobs::running(&hosted.inbox);
        (running != hosted.jobs).then(|| {
            hosted.jobs = running;
            Heard::Running(running)
        })
    }

    pub fn job_finished(&mut self, job: jobs::Job) -> Vec<(AgentId, Heard)> {
        let Some(&id) = self.agents.iter().find(|(_, hosted)| job.owner == hosted.inbox).map(|(id, _)| id) else { return vec![] };
        let ended = job.ended.map(|ended| ended.to_string()).unwrap_or_default();
        let mut heard: Vec<_> = self.count_jobs(id).into_iter().collect();
        heard.push(Heard::JobFinished { id: job.id, ended, command: job.command });
        heard.into_iter().map(|heard| (id, heard)).collect()
    }
}

fn last_model_file() -> Option<PathBuf> {
    std::env::home_dir().map(|home| home.join(".tau/model"))
}

fn remember_model(model: &str) {
    if let Some(file) = last_model_file() {
        drop(std::fs::write(file, model));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_asked_for_again_is_the_same_one() {
        let mut host = Host::new(None, None, |_| {});
        let setup = Setup { tools: Some(vec![]), ..Default::default() };
        host.command(MAIN, Command::Create(setup.clone()));
        let first = host.agents[&MAIN].agent.clone();
        host.command(MAIN, Command::Create(setup));
        assert!(Arc::ptr_eq(&first, &host.agents[&MAIN].agent));
        assert_eq!(host.agents.len(), 1);
    }
}
