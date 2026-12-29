//! `agent`: tau's own plugin that runs agents on the user's models. An instance declares its
//! agents in its view, and uses `agent.run` and the rest to work them; what they say comes to it
//! as `Msg::Agent`. An agent's tools are the commands its instance may use (of those its setup
//! names): it can do no more than its instance can.

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, Weak};

use serde_json::{Value, json};
use tau_agent::agents::{self, Command, Incoming};
use tau_agent::inbox::Inbox as Waiting;
use tau_agent::tools::{Picture, Said, Tools};
use tau_natives::{Call, Caller, Native, command, string};
use tau_protocol::{Agent, AgentId, Heard, Msg};

use crate::commands::Router;
use crate::tree::{Event, Id, Inbox};

/// Every instance's agents.
pub struct Agents {
    router: Weak<Router>,
    inbox: Inbox,
    instances: Mutex<HashMap<Id, agents::Agents>>,
}

impl Agents {
    pub fn new(router: Weak<Router>, inbox: Inbox) -> Self {
        Self { router, inbox, instances: Mutex::default() }
    }

    fn instances(&self) -> std::sync::MutexGuard<'_, HashMap<Id, agents::Agents>> {
        self.instances.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Instance `at`'s agents, to be: the main one on `wanted`, or restored from `restoring`.
    pub fn open(&self, at: Id, wanted: Option<String>, restoring: Option<Value>) {
        let inbox = self.inbox.clone();
        let tools = std::sync::Arc::new(Commands { router: self.router.clone(), caller: at });
        let agents = agents::Agents::new(wanted, restoring, tools, move |incoming| {
            inbox.send(Event::Agent(at, incoming));
        });
        self.instances().insert(at, agents);
    }

    /// Its agents as it declares them: each set up, and anew when its setup changes; one it no
    /// longer declares is stopped. What they say of it.
    pub fn set_up(&self, at: Id, agents: &[Agent], had: &[Agent]) -> Vec<(AgentId, Heard)> {
        let mut instances = self.instances();
        let Some(theirs) = instances.get_mut(&at) else { return vec![] };
        let mut heard = vec![];
        for agent in agents.iter().filter(|agent| !had.contains(agent)) {
            heard.push((agent.id, theirs.create(agent.id, agent.setup.clone())));
        }
        for gone in had.iter().filter(|had| !agents.iter().any(|agent| agent.id == had.id)) {
            theirs.command(gone.id, Command::Cancel);
        }
        heard
    }

    /// Its agents' turns stopped: it's closing.
    pub fn cancel(&self, at: Id) {
        if let Some(agents) = self.instances().get_mut(&at) {
            agents.stop();
        }
    }

    /// What came in from one of `at`'s agents, as it's told it.
    pub fn receive(&self, at: Id, incoming: Incoming) -> Vec<(AgentId, Heard)> {
        self.instances().get_mut(&at).map(|agents| agents.receive(incoming)).unwrap_or_default()
    }

    pub fn working(&self, at: Id) -> bool {
        self.instances().get(&at).is_some_and(agents::Agents::working)
    }

    /// Whether a turn runs anywhere.
    pub fn any_working(&self) -> bool {
        self.instances().values().any(agents::Agents::working)
    }

    /// The model its main agent's on.
    pub fn model(&self, at: Id) -> String {
        self.instances().get(&at).map(|agents| agents.model().to_string()).unwrap_or_default()
    }

    /// Its main agent's conversation, to save.
    pub fn save(&self, at: Id) -> Value {
        self.instances().get(&at).map(agents::Agents::save).unwrap_or_default()
    }

    fn command(&self, at: Id, agent: AgentId, command: Command) -> Result<Value, String> {
        let heard = self.instances().get_mut(&at).ok_or("it has no agents")?.command(agent, command);
        if let Some(heard) = heard {
            self.inbox.send(Event::Told(at, Msg::Agent(agent, heard)));
        }
        Ok(Value::Null)
    }
}

impl Native for Agents {
    fn name(&self) -> &'static str {
        "agent"
    }

    fn can(&self) -> &'static str {
        "run agents on your models, which can use the commands its plugin uses"
    }

    fn provides(&self) -> Vec<tau_protocol::Command> {
        let agent = json!({ "type": "integer", "description": "Which of its agents" });
        let only = |what: &str, about: &str| command(what, about, json!({ "type": "object", "properties": { "agent": agent }, "required": ["agent"] }));
        let with = |what: &str, about: &str, key: &str| {
            command(what, about, json!({ "type": "object", "properties": { "agent": agent, key: { "type": "string" } }, "required": ["agent", key] }))
        };
        vec![
            with(
                "run",
                "A turn of one of its agents: `prompt`, then as many rounds of tools as the model wants. What it says comes as `Msg::Agent`.",
                "prompt",
            ),
            only("cancel", "Its turn stopped."),
            with("steer", "Words for it while it works, handed over at its next step.", "text"),
            with("withdraw", "Words given with `steer`, taken back if they're not yet handed over.", "text"),
            with("model", "The model it goes on with: `provider/model`, or a model's id.", "model"),
            only("clear", "Its conversation forgotten."),
            with("allow", "A call it asked about (`Heard::Asks`), let run.", "call"),
            command(
                "refuse",
                "A call it asked about, refused: the model's told why.",
                json!({ "type": "object", "properties": { "agent": agent, "call": { "type": "string" }, "why": { "type": "string" } }, "required": ["agent", "call"] }),
            ),
        ]
    }

    fn quick(&self, _: &str) -> bool {
        true
    }

    fn call(&self, call: Call) -> Result<Value, String> {
        let input = &call.input;
        let agent = input["agent"].as_u64().ok_or("missing `agent`")? as AgentId;
        let text = |key: &str| string(input, key).map(str::to_string);
        let command = match call.command {
            "run" => Command::Run(text("prompt")?),
            "cancel" => Command::Cancel,
            "steer" => Command::Steer(text("text")?),
            "withdraw" => Command::Withdraw(text("text")?),
            "model" => Command::SetModel(text("model")?),
            "clear" => Command::Clear,
            "allow" => Command::Allow { call: text("call")? },
            "refuse" => Command::Refuse { call: text("call")?, why: input["why"].as_str().unwrap_or("refused").to_string() },
            other => return Err(format!("there's no command `agent.{other}`")),
        };
        self.command(call.caller, agent, command)
    }

    fn closed(&self, caller: Caller) {
        if let Some(mut agents) = self.instances().remove(&caller) {
            agents.stop();
        }
    }

    fn stop(&self) {
        for agents in self.instances().values_mut() {
            agents.stop();
        }
    }
}

/// An instance's commands, as its agents' tools.
struct Commands {
    router: Weak<Router>,
    caller: Id,
}

impl Commands {
    /// The command a model knows as `tool`, if its instance may use it.
    fn command(&self, router: &Router, tool: &str) -> Option<crate::commands::Listed> {
        router.listed().into_iter().find(|listed| tau_protocol::tool_name(&listed.name) == tool && self.usable(router, &listed.name))
    }

    fn usable(&self, router: &Router, command: &str) -> bool {
        !command.starts_with("agent.") && router.may(self.caller, command)
    }
}

impl Tools for Commands {
    fn schema(&self, allowed: Option<&[String]>) -> Vec<Value> {
        let Some(router) = self.router.upgrade() else { return vec![] };
        router
            .listed()
            .into_iter()
            .filter(|listed| self.usable(&router, &listed.name) && allowed.is_none_or(|allowed| allowed.contains(&listed.name)))
            .map(|listed| json!({ "name": tau_protocol::tool_name(&listed.name), "description": listed.command.description, "input_schema": listed.command.input }))
            .collect()
    }

    fn call(&self, tool: &str, input: &Value, cancel: &AtomicBool, waiting: &Waiting) -> Said {
        let Some(router) = self.router.upgrade() else { return Said::error("tau is quitting") };
        let Some(listed) = self.command(&router, tool) else { return Said::error(format!("there's no tool `{tool}`")) };
        match router.use_as(self.caller, &listed.name, input.clone(), cancel, &|_| {}) {
            Err(why) => Said::error(tau_agent::tools::head(&why)),
            Ok(Value::String(text)) => Said { text: tau_agent::tools::head(&text), ..Said::default() },
            Ok(said @ Value::Object(_)) => {
                if let Some(job) = said["job"].as_u64() {
                    let (router, caller, waiting) = (self.router.clone(), self.caller, waiting.clone());
                    std::thread::spawn(move || {
                        let Some(router) = router.upgrade() else { return };
                        let ended = router.use_as(caller, "shell.jobs", json!({ "action": "wait", "id": job }), &AtomicBool::new(false), &|_| {});
                        if let Ok(Value::String(ended)) = ended {
                            waiting.note(ended);
                        }
                    });
                }
                let picture = said["image"]["data"]
                    .as_str()
                    .map(|data| Picture { mime: mime(said["image"]["mime"].as_str().unwrap_or_default()), data: data.to_string() });
                let text = said["text"].as_str().map_or_else(|| said.to_string(), str::to_string);
                Said { text: tau_agent::tools::head(&text), picture, diff: said["diff"].as_str().map(str::to_string), error: false }
            }
            Ok(Value::Null) => Said { text: "done".into(), ..Said::default() },
            Ok(said) => Said { text: tau_agent::tools::head(&said.to_string()), ..Said::default() },
        }
    }

    fn proposed(&self, tool: &str, input: &Value) -> Option<String> {
        let router = self.router.upgrade()?;
        let listed = self.command(&router, tool)?;
        if !matches!(listed.name.as_str(), "files.write" | "files.edit") {
            return None;
        }
        let mut dry = input.clone();
        dry["dry"] = json!(true);
        let said = router.use_as(self.caller, &listed.name, dry, &AtomicBool::new(false), &|_| {}).ok()?;
        said["diff"].as_str().map(str::to_string)
    }

    fn summary(&self, tool: &str, input: &Value) -> String {
        let Some(router) = self.router.upgrade() else { return String::new() };
        match self.command(&router, tool) {
            Some(listed) => router.summary(&listed.name, input),
            None => tau_natives::first_string(input),
        }
    }

    fn asks(&self, tool: &str) -> bool {
        self.router.upgrade().and_then(|router| self.command(&router, tool)).is_some_and(|listed| listed.command.asks)
    }

    fn skill(&self, name: &str) -> Option<String> {
        crate::plugins::loaded().skills.iter().find(|skill| skill.name == name).map(|skill| skill.text.clone())
    }

    fn skills(&self) -> Vec<(String, String)> {
        crate::plugins::loaded().skills.iter().map(|skill| (skill.name.clone(), skill.description.clone())).collect()
    }
}

/// An image's type, as the APIs know it.
fn mime(kind: &str) -> &'static str {
    match kind {
        "image/jpeg" => "image/jpeg",
        "image/gif" => "image/gif",
        "image/webp" => "image/webp",
        _ => "image/png",
    }
}
