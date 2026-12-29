//! A session's agents, run for its plugin: each turn on a thread of its own, what it says
//! sent back as [`Incoming`], for the host's loop to hand to [`Agents::receive`].

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use tau_protocol::{AgentId, Heard, MAIN, Setup};

use crate::inbox::Inbox;
use crate::tools::Tools;
use crate::{Agent, Event, Saved, Verdict};

pub struct Incoming(AgentId, From);

enum From {
    Said(Event),
    Asks { call: String, name: String, input: Value, answer: mpsc::Sender<Verdict> },
    Models { models: Vec<crate::Model>, current: String, wanted: Option<Result<String, String>> },
}

/// What's asked of an agent.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Run(String),
    Cancel,
    Steer(String),
    Withdraw(String),
    SetModel(String),
    Clear,
    Allow { call: String },
    Refuse { call: String, why: String },
}

struct Hosted {
    agent: Arc<Mutex<Agent>>,
    model: String,
    inbox: Inbox,
    cancel: Option<Arc<AtomicBool>>,
    asking: HashMap<String, mpsc::Sender<Verdict>>,
    saved: Mutex<Saved>,
    held: Arc<Mutex<Option<Setup>>>,
    tools: Arc<dyn Tools>,
}

type Out = Arc<dyn Fn(Incoming) + Send + Sync>;
type MakeTools = Arc<dyn Fn(AgentId) -> Arc<dyn Tools> + Send + Sync>;

/// An instance's agents.
pub struct Agents {
    agents: BTreeMap<AgentId, Hosted>,
    wanted: Option<String>,
    restoring: Option<Saved>,
    tools: MakeTools,
    send: Out,
}

fn lock(agent: &Mutex<Agent>) -> std::sync::MutexGuard<'_, Agent> {
    agent.lock().unwrap_or_else(|e| e.into_inner())
}

impl Agents {
    /// Agents whose news goes to `send`, each with the tools `tools` makes for it; the main one
    /// on `wanted`, or restored from `restoring`.
    pub fn new(
        wanted: Option<String>,
        restoring: Option<Saved>,
        tools: impl Fn(AgentId) -> Arc<dyn Tools> + Send + Sync + 'static,
        send: impl Fn(Incoming) + Send + Sync + 'static,
    ) -> Self {
        Self { agents: BTreeMap::new(), wanted, restoring, tools: Arc::new(tools), send: Arc::new(send) }
    }

    pub fn model(&self) -> &str {
        self.agents.get(&MAIN).map_or("", |hosted| &hosted.model)
    }

    pub fn working(&self) -> bool {
        self.agents.values().any(|hosted| hosted.cancel.is_some())
    }

    /// The main agent's conversation, to save: as it was saved, till it's taken up.
    pub fn save(&self) -> Option<Saved> {
        match self.agents.get(&MAIN) {
            Some(hosted) => match hosted.agent.try_lock() {
                Ok(agent) => {
                    let saved = agent.save();
                    *hosted.saved.lock().unwrap_or_else(|e| e.into_inner()) = saved.clone();
                    Some(saved)
                }
                Err(std::sync::TryLockError::Poisoned(agent)) => Some(agent.into_inner().save()),
                Err(std::sync::TryLockError::WouldBlock) => Some(hosted.saved.lock().unwrap_or_else(|e| e.into_inner()).clone()),
            },
            None => self.restoring.clone(),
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
            Command::Allow { call } => drop(hosted.asking.remove(&call).map(|answer| answer.send(Verdict::Run))),
            Command::Refuse { call, why } => drop(hosted.asking.remove(&call).map(|answer| answer.send(Verdict::Refuse(why)))),
        }
        None
    }

    /// Every turn stopped: it's closing.
    pub fn stop(&mut self) {
        for hosted in self.agents.values_mut() {
            if let Some(cancel) = &hosted.cancel {
                cancel.store(true, Ordering::SeqCst);
            }
        }
    }

    /// Agent `id`, set up: made, or (declared again, changed) set up anew.
    pub fn create(&mut self, id: AgentId, setup: Setup) -> Heard {
        // Asked for again, by a plugin reloaded: it's the same agent, set up anew.
        if let Some(hosted) = self.agents.get_mut(&id) {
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
        let tools = (self.tools)(id);
        let mut agent = Agent::new(tools.clone());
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
        let (inbox, saved) = (agent.inbox(), Mutex::new(agent.save()));
        let agent = Arc::new(Mutex::new(agent));
        let hosted = Hosted { agent: agent.clone(), model: model.clone(), inbox, cancel: None, asking: HashMap::new(), saved, held: Arc::default(), tools };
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
                asking(Incoming(id, From::Asks { call: call.into(), name: name.into(), input: input.clone(), answer }));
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
                let (always, command) = (hosted.tools.asks(&name), hosted.tools.command(&name));
                heard.push(Heard::Asks { call, name, command, input, always });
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
        heard.into_iter().map(|heard| (id, heard)).collect()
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
        let mut agents = Agents::new(None, None, |_| Arc::new(crate::tools::NoTools), |_| {});
        let setup = Setup { tools: Some(vec![]), ..Default::default() };
        agents.create(MAIN, setup.clone());
        let first = agents.agents[&MAIN].agent.clone();
        agents.create(MAIN, setup);
        assert!(Arc::ptr_eq(&first, &agents.agents[&MAIN].agent));
        assert_eq!(agents.agents.len(), 1);
    }

    #[test]
    fn set_up_again_while_a_turn_holds_it_waits_for_the_next_turn_not_the_window() {
        let mut agents = Agents::new(None, None, |_| Arc::new(crate::tools::NoTools), |_| {});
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
