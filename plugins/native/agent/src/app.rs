//! `agent`, the plugin built into tau that runs agents on the user's models: each instance that
//! uses it has its own. They're set up as it declares them (`setup`, given the commands it may
//! use and the skills there are), and worked with the rest; what they say is told it
//! (`Cmd::Tell`, as `Msg::Agent`). A turn goes on within its `run` call, done when the turn
//! is: its tools are the commands its instance may use, used as the instance within that call
//! (`Cmd::UseWithin`), so it can do no more than its instance can. Whether a turn runs shows on
//! the instance's session (`Cmd::Doing`), and the main agent's conversation is saved with it
//! (`Cmd::Keep`, given back as `Msg::Kept`).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, mpsc};

use serde_json::{Value, json};
use tau_protocol::{AgentId, Cmd, Command as Listed, Doing, Flags, Heard, Manifest, Msg, Part, Setup, Skill, View};
use tau_sdk::outbox::{self, Outbox};
use tau_sdk::{command, done};

use crate::agents::{self, Command, Incoming};
use crate::inbox::Inbox;
use crate::tools::{Picture, Said, Tools, head};

/// The tag of the wake that hands over what the agents said.
const HEARD: &str = "heard";
/// How long a tool's call is waited for once it's been stopped, in milliseconds.
const STOPPING: u64 = 5000;

type Waiting = Arc<Mutex<HashMap<u64, ToolCall>>>;

/// A tool's call, waiting for its answer.
struct ToolCall {
    caller: u64,
    agent: AgentId,
    answer: mpsc::Sender<Result<Value, String>>,
}

#[derive(Default)]
pub struct App {
    /// Each instance's agents, by the instance.
    callers: HashMap<u64, Caller>,
    /// What they said, from their threads, till it's handed over.
    heard: Arc<Mutex<Vec<(u64, Incoming)>>>,
    waiting: Waiting,
    next: Arc<AtomicU64>,
    outbox: Option<Outbox>,
    /// Models asked once, each from a thread of its own.
    asking: tau_sdk::outbox::Working,
}

struct Caller {
    agents: agents::Agents,
    given: Arc<RwLock<Given>>,
    /// The call each agent's turn goes on within, while it does.
    runs: Arc<Mutex<HashMap<AgentId, u64>>>,
    doing: Doing,
    /// It's closing: its agents go once their turns have stopped.
    leaving: bool,
}

/// What the host gave an instance's agents: the commands it may use, and the skills.
#[derive(Default)]
struct Given {
    tools: Vec<Listed>,
    skills: Vec<Skill>,
}

impl tau_sdk::App for App {
    fn manifest() -> Manifest {
        let agent = json!({ "type": "integer", "description": "Which of its agents" });
        let only = |what: &str, about: &str| command(what, about, json!({ "type": "object", "properties": { "agent": agent }, "required": ["agent"] }));
        let with = |what: &str, about: &str, key: &str| {
            command(what, about, json!({ "type": "object", "properties": { "agent": agent, key: { "type": "string" } }, "required": ["agent", key] }))
        };
        let setup = Listed {
            given: true,
            ..command(
                "setup",
                "One of its agents set up as it's declared, anew if it was before: what it may use is what its instance may.",
                json!({ "type": "object", "properties": { "agent": agent, "setup": {} }, "required": ["agent", "setup"] }),
            )
        };
        let provides = vec![
            setup,
            with(
                "run",
                "A turn of one of its agents: `prompt`, then as many rounds of tools as the model wants. What it says comes as `Msg::Agent`; \
                 the call's done when the turn is.",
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
            Listed {
                hidden: true,
                ..command(
                    "ask",
                    "A model asked once, with no agent: `model` (an Anthropic model's id) given `instructions` and `prompt`, its \
                     reply's text; with `line`, only its first line.",
                    json!({ "type": "object", "properties": {
                        "model": { "type": "string" }, "instructions": { "type": "string" }, "prompt": { "type": "string" }, "line": { "type": "boolean" }
                    }, "required": ["model", "prompt"] }),
                )
            },
        ];
        Manifest { about: "run agents on your models, which can use the commands its plugin uses".into(), provides, ..tau_sdk::manifest("agent") }
    }

    fn init(flags: Flags) -> (Self, Vec<Cmd>) {
        if flags.resident {
            crate::remote::start();
        }
        (App::default(), vec![])
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        if let Some(outbox) = outbox::current() {
            self.outbox = Some(outbox);
        }
        match msg {
            Msg::Used { call, command, input, .. } if command == "ask" => {
                self.asking.start(call, move |stop, _| crate::api::once(&input, stop).map(Value::String));
                vec![]
            }
            Msg::Used { call, command, input, caller } => self.used(call, &command, &input, caller),
            Msg::Woke(tag) if tag == HEARD => self.hand_over(),
            Msg::Woke(tag) => {
                if let Some(call) = tag.strip_prefix("give up:").and_then(|call| call.parse().ok()) {
                    self.answer(call, Err("stopped by the user".into()));
                }
                vec![]
            }
            Msg::Reply { call, part: Part::Done(said) } => {
                self.answer(call, said);
                vec![]
            }
            Msg::Stopped(call) => {
                self.asking.stop(call);
                let run = self.callers.iter().find_map(|(&caller, theirs)| {
                    let runs = theirs.runs.lock().unwrap_or_else(|e| e.into_inner());
                    runs.iter().find(|(_, run)| **run == call).map(|(&agent, _)| (caller, agent))
                });
                match run {
                    Some((caller, agent)) => self.cancel(caller, Some(agent)),
                    None => vec![],
                }
            }
            Msg::Kept { caller, value } => {
                match self.callers.get_mut(&caller) {
                    Some(theirs) => theirs.leaving = false,
                    None => self.open(caller, Some(value)),
                }
                vec![]
            }
            Msg::Left(caller) => {
                let Some(theirs) = self.callers.get_mut(&caller) else { return vec![] };
                theirs.leaving = true;
                let mut cmds = self.cancel(caller, None);
                cmds.extend(self.news(caller));
                cmds
            }
            Msg::Closing => {
                let callers: Vec<u64> = self.callers.keys().copied().collect();
                callers.into_iter().flat_map(|caller| self.cancel(caller, None)).collect()
            }
            _ => vec![],
        }
    }

    fn view(&self) -> View {
        View::default()
    }
}

impl App {
    fn used(&mut self, call: u64, command: &str, input: &Value, caller: u64) -> Vec<Cmd> {
        let Some(agent) = input["agent"].as_u64().map(|agent| agent as AgentId) else { return vec![done(call, Err("missing `agent`".into()))] };
        if !self.callers.contains_key(&caller) {
            self.open(caller, None);
        }
        let mut cmds = match command {
            "setup" => self.set_up(caller, agent, input),
            "cancel" => self.cancel(caller, Some(agent)),
            _ => vec![],
        };
        let said = match command {
            "setup" | "cancel" => Ok(()),
            _ => self.worked(caller, agent, call, command, input, &mut cmds),
        };
        let running = command == "run" && said.is_ok();
        cmds.extend(self.news(caller));
        if !running {
            cmds.push(done(call, said.map(|()| Value::Null)));
        }
        cmds
    }

    /// `caller`'s agents, to be: the main one restored from `restoring`.
    fn open(&mut self, caller: u64, restoring: Option<Value>) {
        let given = Arc::new(RwLock::new(Given::default()));
        let runs = Arc::new(Mutex::new(HashMap::new()));
        let (outbox, waiting, next) = (self.outbox.clone(), self.waiting.clone(), self.next.clone());
        let (theirs, running) = (given.clone(), runs.clone());
        let tools = move |agent| -> Arc<dyn Tools> {
            let (outbox, waiting, next, given, runs) = (outbox.clone(), waiting.clone(), next.clone(), theirs.clone(), running.clone());
            Arc::new(Host { caller, agent, outbox, waiting, next, given, runs })
        };
        let (heard, outbox) = (self.heard.clone(), self.outbox.clone());
        let send = move |incoming| {
            let mut waiting = heard.lock().unwrap_or_else(|e| e.into_inner());
            let first = waiting.is_empty();
            waiting.push((caller, incoming));
            drop(waiting);
            if first && let Some(outbox) = &outbox {
                outbox.send(vec![Cmd::Wake { after: 0, tag: HEARD.into() }]);
            }
        };
        let wanted = std::env::var("TAU_MODEL").ok();
        let agents = agents::Agents::new(wanted, restoring, tools, send);
        self.callers.insert(caller, Caller { agents, given, runs, doing: Doing::Nothing, leaving: false });
    }

    /// One of its agents set up, with what tau gives it.
    fn set_up(&mut self, caller: u64, agent: AgentId, input: &Value) -> Vec<Cmd> {
        let Some(theirs) = self.callers.get_mut(&caller) else { return vec![] };
        let setup: Setup = match serde_json::from_value(input["setup"].clone()) {
            Ok(setup) => setup,
            Err(why) => return vec![tell(caller, agent, Heard::Error(format!("Its setup couldn't be read: {why}")))],
        };
        let tools = serde_json::from_value(input["commands"].clone()).unwrap_or_default();
        let skills = serde_json::from_value(input["skills"].clone()).unwrap_or_default();
        *theirs.given.write().unwrap_or_else(|e| e.into_inner()) = Given { tools, skills };
        vec![tell(caller, agent, theirs.agents.create(agent, setup))]
    }

    /// One of its agents worked: what it says of it is told it. A turn goes on within `call`.
    fn worked(&mut self, caller: u64, agent: AgentId, call: u64, command: &str, input: &Value, cmds: &mut Vec<Cmd>) -> Result<(), String> {
        let theirs = self.callers.get_mut(&caller).ok_or("it has no agents")?;
        let text = |key: &str| input[key].as_str().map(str::to_string).ok_or(format!("missing `{key}`"));
        let command = match command {
            "run" => Command::Run(text("prompt")?),
            "steer" => Command::Steer(text("text")?),
            "withdraw" => Command::Withdraw(text("text")?),
            "model" => Command::SetModel(text("model")?),
            "clear" => Command::Clear,
            "allow" => Command::Allow { call: text("call")? },
            "refuse" => Command::Refuse { call: text("call")?, why: input["why"].as_str().unwrap_or("refused").to_string() },
            other => return Err(format!("there's no command `agent.{other}`")),
        };
        let run = matches!(command, Command::Run(_));
        if run {
            theirs.runs.lock().unwrap_or_else(|e| e.into_inner()).insert(agent, call);
        }
        match theirs.agents.command(agent, command) {
            Some(Heard::Error(why)) if run => {
                theirs.runs.lock().unwrap_or_else(|e| e.into_inner()).remove(&agent);
                cmds.push(tell(caller, agent, Heard::Error(why.clone())));
                Err(why)
            }
            Some(heard) => {
                cmds.push(tell(caller, agent, heard));
                Ok(())
            }
            None => Ok(()),
        }
    }

    /// The turns of `caller`'s agent (or all its agents) stopped, and the commands they're
    /// using: given up on a while after, if they're not answered.
    fn cancel(&mut self, caller: u64, agent: Option<AgentId>) -> Vec<Cmd> {
        let Some(theirs) = self.callers.get_mut(&caller) else { return vec![] };
        match agent {
            Some(agent) => drop(theirs.agents.command(agent, Command::Cancel)),
            None => theirs.agents.stop(),
        }
        let waiting = self.waiting.lock().unwrap_or_else(|e| e.into_inner());
        let using = waiting.iter().filter(|(_, call)| call.caller == caller && agent.is_none_or(|agent| call.agent == agent)).map(|(&call, _)| call);
        using.flat_map(|call| [Cmd::Stop(call), Cmd::Wake { after: STOPPING, tag: format!("give up:{call}") }]).collect()
    }

    fn answer(&mut self, call: u64, said: Result<Value, String>) {
        if let Some(waiting) = self.waiting.lock().unwrap_or_else(|e| e.into_inner()).remove(&call) {
            drop(waiting.answer.send(said));
        }
    }

    /// What the agents said since, told their instances: a turn's end ends the call it was within.
    fn hand_over(&mut self) -> Vec<Cmd> {
        let heard = std::mem::take(&mut *self.heard.lock().unwrap_or_else(|e| e.into_inner()));
        let mut cmds = vec![];
        let mut touched = vec![];
        for (caller, incoming) in heard {
            let Some(theirs) = self.callers.get_mut(&caller) else { continue };
            for (agent, heard) in theirs.agents.receive(incoming) {
                if matches!(heard, Heard::Done { .. })
                    && let Some(run) = theirs.runs.lock().unwrap_or_else(|e| e.into_inner()).remove(&agent)
                {
                    cmds.push(done(run, Ok(Value::Null)));
                }
                cmds.push(tell(caller, agent, heard));
            }
            if !touched.contains(&caller) {
                touched.push(caller);
            }
        }
        for caller in touched {
            cmds.extend(self.news(caller));
        }
        cmds
    }

    /// How `caller`'s agents are, if that's changed: whether a turn runs, and, idle, the main
    /// one's conversation to keep. Closing, and idle, they go.
    fn news(&mut self, caller: u64) -> Vec<Cmd> {
        let Some(theirs) = self.callers.get_mut(&caller) else { return vec![] };
        let doing = if theirs.agents.working() { Doing::Working } else { Doing::Nothing };
        let mut cmds = vec![];
        if doing != theirs.doing {
            theirs.doing = doing;
            cmds.push(Cmd::Doing { caller, doing });
        }
        if doing == Doing::Nothing {
            match theirs.leaving {
                true => drop(self.callers.remove(&caller)),
                false => cmds.push(Cmd::Keep { caller, value: theirs.agents.save() }),
            }
        }
        cmds
    }
}

/// What one of `caller`'s agents said, told it.
fn tell(caller: u64, agent: AgentId, heard: Heard) -> Cmd {
    Cmd::Tell { caller, msg: Box::new(Msg::Agent(agent, heard)) }
}

/// The commands an instance may use, as one of its agents' tools: each used as the instance,
/// within the call its turn goes on within.
struct Host {
    caller: u64,
    agent: AgentId,
    outbox: Option<Outbox>,
    waiting: Waiting,
    next: Arc<AtomicU64>,
    given: Arc<RwLock<Given>>,
    runs: Arc<Mutex<HashMap<AgentId, u64>>>,
}

impl Host {
    fn given(&self) -> std::sync::RwLockReadGuard<'_, Given> {
        self.given.read().unwrap_or_else(|e| e.into_inner())
    }

    /// The command a model knows as `tool`.
    fn command(&self, tool: &str) -> Option<Listed> {
        self.given().tools.iter().find(|listed| tau_protocol::tool_name(&listed.name) == tool).cloned()
    }

    /// `command` used, its answer waited for: stopped, it's given up on a while after.
    fn used(&self, command: &str, input: Value) -> Result<Value, String> {
        let outbox = self.outbox.as_ref().ok_or("there's no tau to use it in")?;
        let within = *self.runs.lock().unwrap_or_else(|e| e.into_inner()).get(&self.agent).ok_or("its turn is over")?;
        let call = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        let (answer, said) = mpsc::channel();
        self.waiting.lock().unwrap_or_else(|e| e.into_inner()).insert(call, ToolCall { caller: self.caller, agent: self.agent, answer });
        outbox.send(vec![Cmd::UseWithin { within, call, command: command.into(), input }]);
        said.recv().unwrap_or_else(|_| Err("tau is quitting".into()))
    }
}

impl Tools for Host {
    fn schema(&self, allowed: Option<&[String]>) -> Vec<Value> {
        self.given()
            .tools
            .iter()
            .filter(|listed| allowed.is_none_or(|allowed| allowed.contains(&listed.name)))
            .map(|listed| json!({ "name": tau_protocol::tool_name(&listed.name), "description": listed.description, "input_schema": listed.input }))
            .collect()
    }

    fn call(&self, tool: &str, input: &Value, _: &AtomicBool, _: &Inbox) -> Said {
        let Some(listed) = self.command(tool) else { return Said::error(format!("there's no tool `{tool}`")) };
        match self.used(&listed.name, input.clone()) {
            Err(why) => Said::error(head(&why)),
            Ok(Value::String(text)) => Said { text: head(&text), ..Said::default() },
            Ok(said @ Value::Object(_)) => {
                let picture = said["image"]["data"]
                    .as_str()
                    .map(|data| Picture { mime: mime(said["image"]["mime"].as_str().unwrap_or_default()), data: data.to_string() });
                let text = said["text"].as_str().map_or_else(|| said.to_string(), str::to_string);
                Said { text: head(&text), picture, diff: said["diff"].as_str().map(str::to_string), error: false }
            }
            Ok(Value::Null) => Said { text: "done".into(), ..Said::default() },
            Ok(said) => Said { text: head(&said.to_string()), ..Said::default() },
        }
    }

    fn proposed(&self, tool: &str, input: &Value) -> Option<String> {
        let listed = self.command(tool).filter(|listed| listed.dry)?;
        let mut dry = input.clone();
        dry["dry"] = json!(true);
        let said = self.used(&listed.name, dry).ok()?;
        said["diff"].as_str().map(str::to_string)
    }

    fn summary(&self, _: &str, input: &Value) -> String {
        first_string(input)
    }

    fn asks(&self, tool: &str) -> bool {
        self.command(tool).is_some_and(|listed| listed.asks)
    }

    fn skill(&self, name: &str) -> Option<String> {
        self.given().skills.iter().find(|skill| skill.name == name).map(|skill| skill.text.clone())
    }

    fn skills(&self) -> Vec<(String, String)> {
        self.given().skills.iter().map(|skill| (skill.name.clone(), skill.description.clone())).collect()
    }
}

/// A call, in a line, for the user: its input's first string.
fn first_string(input: &Value) -> String {
    let first = input.as_object().and_then(|o| o.values().find_map(|v| v.as_str())).map(|s| s.lines().next().unwrap_or_default().to_string());
    let text = first.unwrap_or_else(|| if input.as_object().is_some_and(|o| o.is_empty()) { String::new() } else { input.to_string() });
    match text.char_indices().nth(80) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text,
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

#[cfg(test)]
mod tests {
    use super::*;
    use tau_sdk::App as _;

    fn used(call: u64, command: &str, input: Value, caller: u64) -> Msg {
        Msg::Used { call, command: command.into(), input, caller }
    }

    #[test]
    fn an_instances_agents_are_its_own_told_it_and_kept_for_it() {
        let mut app = App::default();
        let setup = json!({ "agent": 0, "setup": Setup { tools: Some(vec![]), ..Setup::default() } });
        let set = app.update(used(1, "setup", setup, 7), 0);
        let told = |cmds: &[Cmd]| cmds.iter().any(|cmd| matches!(cmd, Cmd::Tell { caller: 7, msg } if matches!(**msg, Msg::Agent(0, Heard::Created { .. }))));
        assert!(told(&set), "{set:?}");
        assert!(set.iter().any(|cmd| matches!(cmd, Cmd::Keep { caller: 7, .. })));
        assert!(set.contains(&done(1, Ok(Value::Null))));
        let other = app.update(used(2, "clear", json!({ "agent": 0 }), 8), 0);
        assert!(other.contains(&done(2, Ok(Value::Null))), "another's are its own: {other:?}");
        app.update(Msg::Left(7), 0);
        assert!(!app.callers.contains_key(&7), "idle, they go when it does");
    }

    #[test]
    fn what_was_kept_is_where_they_start_from() {
        let mut app = App::default();
        app.update(Msg::Kept { caller: 3, value: json!({ "transcript": [] }) }, 0);
        assert!(app.callers.contains_key(&3));
    }
}
