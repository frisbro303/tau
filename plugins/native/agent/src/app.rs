//! `agent`, the plugin built into tau that runs agents on the user's models: each instance that
//! uses it has its own. They're set up as it declares them (`setup`, given the commands it may
//! use and the skills there are), and worked with the rest; what they say is told it
//! (`Cmd::Tell`, as `Msg::Agent`). A turn goes on within its `run` call, done when the turn
//! is: its tools are the commands its instance may use, used as the instance within that call
//! (`Cmd::UseWithin`), so it can do no more than its instance can. Whether a turn runs shows on
//! the instance's session (`Cmd::Doing`), and the main agent's conversation is saved with it
//! (`Cmd::Keep`, given back as `Msg::Kept`).

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock, mpsc};

use serde_json::{Value, json};
use tau_protocol::calls::agent;
use tau_protocol::{AgentId, Cmd, Command as Listed, Doing, Error, ErrorKind, Flags, Heard, Manifest, Msg, Setup, Skill, View};
use tau_sdk::tasks::{self, Sender, Task};
use tau_sdk::{command, done};

use crate::agents::{self, Command, Incoming};
use crate::inbox::Inbox;
use crate::tools::{Picture, Said, Tools, head};

pub struct App {
    /// Each instance's agents, by the instance.
    callers: HashMap<u64, Caller>,
    /// What the agents say, from their threads.
    heard: Sender<(u64, Incoming)>,
    /// The commands their tools use, from their threads.
    tools: Sender<ToolUse>,
}

/// A command one of an instance's agents uses as a tool, and where its answer goes.
struct ToolUse {
    caller: u64,
    agent: AgentId,
    command: String,
    input: Value,
    answer: mpsc::Sender<Result<Value, Error>>,
}

struct Caller {
    agents: agents::Agents,
    given: Arc<RwLock<Given>>,
    /// The call each agent's turn goes on within, while it does.
    runs: HashMap<AgentId, u64>,
    /// The commands its agents' tools are using, by number: dropped, they're stopped.
    using: HashMap<u64, (AgentId, Task)>,
    used: u64,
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
        let (heard, said) = tasks::channel();
        tasks::each(said, App::heard).detach();
        let (tools, used) = tasks::channel();
        tasks::each(used, App::tool_used).detach();
        (App { callers: HashMap::new(), heard, tools }, vec![])
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        match msg {
            Msg::Used { call, command, input, .. } if command == "ask" => {
                tasks::answer_call(call, input, |ask: agent::Ask| async move { tasks::blocking(move |stop| crate::api::once(&ask, stop)).await? });
                vec![]
            }
            Msg::Used { call, command, input, caller } => self.used(call, &command, &input, caller),
            Msg::Stopped(call) => {
                let run = self.callers.iter().find_map(|(&caller, theirs)| theirs.runs.iter().find(|(_, run)| **run == call).map(|(&agent, _)| (caller, agent)));
                if let Some((caller, agent)) = run {
                    self.cancel(caller, Some(agent));
                }
                vec![]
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
                self.cancel(caller, None);
                self.news(caller)
            }
            Msg::Closing => {
                let callers: Vec<u64> = self.callers.keys().copied().collect();
                for caller in callers {
                    self.cancel(caller, None);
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

impl App {
    fn used(&mut self, call: u64, command: &str, input: &Value, caller: u64) -> Vec<Cmd> {
        let Some(agent) = input["agent"].as_u64().map(|agent| agent as AgentId) else { return vec![done(call, Err("missing `agent`".into()))] };
        if !self.callers.contains_key(&caller) {
            self.open(caller, None);
        }
        let mut cmds = match command {
            "setup" => self.set_up(caller, agent, input),
            "cancel" => {
                self.cancel(caller, Some(agent));
                vec![]
            }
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
        let (theirs, uses) = (given.clone(), self.tools.clone());
        let tools = move |agent| -> Arc<dyn Tools> { Arc::new(Host { caller, agent, uses: uses.clone(), given: theirs.clone() }) };
        let heard = self.heard.clone();
        let send = move |incoming| {
            heard.send((caller, incoming));
        };
        let wanted = std::env::var("TAU_MODEL").ok();
        let agents = agents::Agents::new(wanted, restoring, tools, send);
        let using = HashMap::new();
        self.callers.insert(caller, Caller { agents, given, runs: HashMap::new(), using, used: 0, doing: Doing::Nothing, leaving: false });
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
    fn worked(&mut self, caller: u64, agent: AgentId, call: u64, command: &str, input: &Value, cmds: &mut Vec<Cmd>) -> Result<(), Error> {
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
            other => return Err(Error::no_command("agent", other)),
        };
        let run = matches!(command, Command::Run(_));
        if run {
            theirs.runs.insert(agent, call);
        }
        match theirs.agents.command(agent, command) {
            Some(Heard::Error(why)) if run => {
                theirs.runs.remove(&agent);
                cmds.push(tell(caller, agent, Heard::Error(why.clone())));
                Err(why.into())
            }
            Some(heard) => {
                cmds.push(tell(caller, agent, heard));
                Ok(())
            }
            None => Ok(()),
        }
    }

    /// The turns of `caller`'s agent (or all its agents) stopped, and the commands they're using.
    fn cancel(&mut self, caller: u64, agent: Option<AgentId>) {
        let Some(theirs) = self.callers.get_mut(&caller) else { return };
        match agent {
            Some(agent) => drop(theirs.agents.command(agent, Command::Cancel)),
            None => theirs.agents.stop(),
        }
        theirs.using.retain(|_, (theirs, _)| agent.is_some_and(|agent| *theirs != agent));
    }

    /// What one of `caller`'s agents said, told it: a turn's end ends the call it was within.
    fn heard(&mut self, (caller, incoming): (u64, Incoming)) -> Vec<Cmd> {
        let Some(theirs) = self.callers.get_mut(&caller) else { return vec![] };
        let mut cmds = vec![];
        for (agent, heard) in theirs.agents.receive(incoming) {
            if matches!(heard, Heard::Done { .. })
                && let Some(run) = theirs.runs.remove(&agent)
            {
                cmds.push(done(run, Ok(Value::Null)));
            }
            cmds.push(tell(caller, agent, heard));
        }
        cmds.extend(self.news(caller));
        cmds
    }

    /// A command one of the agents' tools uses, used as its instance within the call its turn
    /// goes on within: stopped with its turn.
    fn tool_used(&mut self, used: ToolUse) -> Vec<Cmd> {
        let ToolUse { caller, agent, command, input, answer } = used;
        let Some(theirs) = self.callers.get_mut(&caller) else { return vec![] };
        let Some(&within) = theirs.runs.get(&agent) else {
            drop(answer.send(Err(Error::new(ErrorKind::Stopped, "its turn is over"))));
            return vec![];
        };
        theirs.used += 1;
        let number = theirs.used;
        let said = move |app: &mut App, said| {
            drop(answer.send(said));
            if let Some(theirs) = app.callers.get_mut(&caller) {
                theirs.using.remove(&number);
            }
            vec![]
        };
        let task = tasks::spawn(tasks::uses_within(within, &command, input), said);
        theirs.using.insert(number, (agent, task));
        vec![]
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
    uses: Sender<ToolUse>,
    given: Arc<RwLock<Given>>,
}

impl Host {
    fn given(&self) -> std::sync::RwLockReadGuard<'_, Given> {
        self.given.read().unwrap_or_else(|e| e.into_inner())
    }

    /// The command a model knows as `tool`.
    fn command(&self, tool: &str) -> Option<Listed> {
        self.given().tools.iter().find(|listed| tau_protocol::tool_name(&listed.name) == tool).cloned()
    }

    /// `command` used, its answer waited for.
    fn used(&self, command: &str, input: Value) -> Result<Value, Error> {
        let (answer, said) = mpsc::channel();
        let used = ToolUse { caller: self.caller, agent: self.agent, command: command.into(), input, answer };
        if !self.uses.send(used) {
            return Err(Error::new(ErrorKind::Stopped, "tau is quitting"));
        }
        said.recv().unwrap_or_else(|_| Err(Error::new(ErrorKind::Stopped, "stopped by the user")))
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
            Err(why) => Said::error(head(&why.message)),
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
    use tau_protocol::Plugin as _;
    use tau_sdk::Runtime;

    use super::*;

    fn used(call: u64, command: &str, input: Value, caller: u64) -> Msg {
        Msg::Used { call, command: command.into(), input, caller }
    }

    fn started() -> Runtime<App> {
        let mut app = Runtime::default();
        app.init(Flags::default(), 0);
        app
    }

    #[test]
    fn an_instances_agents_are_its_own_told_it_and_kept_for_it() {
        let mut app = started();
        let setup = json!({ "agent": 0, "setup": Setup { tools: Some(vec![]), ..Setup::default() } });
        let set = app.update(used(1, "setup", setup, 7), 0).cmds;
        let told = |cmds: &[Cmd]| cmds.iter().any(|cmd| matches!(cmd, Cmd::Tell { caller: 7, msg } if matches!(**msg, Msg::Agent(0, Heard::Created { .. }))));
        assert!(told(&set), "{set:?}");
        assert!(set.iter().any(|cmd| matches!(cmd, Cmd::Keep { caller: 7, .. })));
        assert!(set.contains(&done(1, Ok(Value::Null))));
        let other = app.update(used(2, "clear", json!({ "agent": 0 }), 8), 0).cmds;
        assert!(other.contains(&done(2, Ok(Value::Null))), "another's are its own: {other:?}");
        app.update(Msg::Left(7), 0);
        assert!(!app.app().unwrap().callers.contains_key(&7), "idle, they go when it does");
    }

    #[test]
    fn a_tool_is_used_as_its_instance_within_its_turn_and_stopped_with_it() {
        let (send, sent) = mpsc::channel();
        let outbox = tau_sdk::outbox::Outbox::new(move |cmds| drop(send.send(cmds)));
        let mut app = Runtime::<App>::default();
        tau_sdk::outbox::with(&outbox, || app.init(Flags::default(), 0));
        let setup = json!({ "agent": 0, "setup": Setup { tools: Some(vec![]), ..Setup::default() } });
        app.update(used(1, "setup", setup, 7), 0);
        let theirs = app.app_mut().unwrap().callers.get_mut(&7).unwrap();
        theirs.runs.insert(0, 5);
        let given = theirs.given.clone();
        let uses = app.app().unwrap().tools.clone();
        let using = |command: &'static str| {
            let host = Host { caller: 7, agent: 0, uses: uses.clone(), given: given.clone() };
            std::thread::spawn(move || host.used(command, json!({})))
        };
        let asked = |app: &mut Runtime<App>| -> u64 {
            let woken = sent.recv_timeout(std::time::Duration::from_secs(5)).expect("woken");
            let cmds: Vec<Cmd> = woken.into_iter().flat_map(|cmd| if let Cmd::Wake { tag, .. } = cmd { app.update(Msg::Woke(tag), 0).cmds } else { vec![] }).collect();
            cmds.iter().find_map(|cmd| if let Cmd::UseWithin { within: 5, call, .. } = cmd { Some(*call) } else { None }).expect("used within its turn")
        };
        let read = using("files.read");
        let call = asked(&mut app);
        app.update(Msg::Reply { call, part: tau_protocol::Part::Done(Ok(json!("hi"))) }, 0);
        assert_eq!(read.join().unwrap(), Ok(json!("hi")));
        let waiting = using("shell.bash");
        let call = asked(&mut app);
        let cancelled = app.update(used(9, "cancel", json!({ "agent": 0 }), 7), 0).cmds;
        assert!(cancelled.contains(&Cmd::Stop(call)), "{cancelled:?}");
        assert_eq!(waiting.join().unwrap().unwrap_err().kind, ErrorKind::Stopped);
    }

    #[test]
    fn what_was_kept_is_where_they_start_from() {
        let mut app = started();
        app.update(Msg::Kept { caller: 3, value: json!({ "transcript": [] }) }, 0);
        assert!(app.app().unwrap().callers.contains_key(&3));
    }
}
