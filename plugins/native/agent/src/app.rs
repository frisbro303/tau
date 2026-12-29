//! `agent`, the plugin built into tau that runs agents on the user's models. The host opens an
//! instance's agents (`open`), once, and hears on that call what they say; it sets each up as
//! the instance declares it (`setup`), with the commands it may use and the skills there are.
//! The instance works them with the rest. An agent's tools are those commands, used as the
//! instance that runs it (`Cmd::UseWithin`): it can do no more than its instance can.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, mpsc};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tau_protocol::{AgentId, Cmd, Command as Listed, Flags, Manifest, Msg, Part, Setup, Skill, View};
use tau_sdk::outbox::{self, Outbox};
use tau_sdk::{command, done};

use crate::agents::{self, Command, Incoming};
use crate::inbox::Inbox;
use crate::tools::{Picture, Said, Tools, head};

/// The tag of the wake that hands over what the agents said.
const HEARD: &str = "heard";
/// How long a tool's call is waited for once it's been stopped.
const STOPPING: Duration = Duration::from_secs(5);

type Replies = Arc<Mutex<HashMap<u64, mpsc::Sender<Result<Value, String>>>>>;

#[derive(Default)]
pub struct App {
    /// Each instance's agents, by the instance.
    callers: HashMap<u64, Caller>,
    /// What they said, from their threads, till it's handed over.
    heard: Arc<Mutex<Vec<(u64, Incoming)>>>,
    /// The tools' calls waiting for their answers, by their numbers.
    replies: Replies,
    next: Arc<AtomicU64>,
}

struct Caller {
    /// The call that opened them: what they say is said on it.
    open: u64,
    agents: agents::Agents,
    given: Arc<RwLock<Given>>,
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
        let provides = vec![
            command(
                "open",
                "The host's: its agents, to be, the main one on `wanted` or restored from `restoring`. What they say is said on this call.",
                json!({ "type": "object", "properties": { "wanted": { "type": "string" }, "restoring": {} } }),
            ),
            command(
                "setup",
                "The host's: one of its agents set up, with the commands it may use and the skills there are.",
                json!({ "type": "object", "properties": {
                    "agent": agent, "setup": {}, "tools": { "type": "array" }, "skills": { "type": "array" }
                }, "required": ["agent", "setup"] }),
            ),
            command("stop", "Every turn of its agents stopped.", json!({ "type": "object", "properties": {} })),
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
        ];
        Manifest { about: "run agents on your models, which can use the commands its plugin uses".into(), provides, ..tau_sdk::manifest("agent") }
    }

    fn init(_: Flags) -> (Self, Vec<Cmd>) {
        (App::default(), vec![])
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        match msg {
            Msg::Used { call, command, input, caller } => self.used(call, &command, input, caller),
            Msg::Woke(tag) if tag == HEARD => self.hand_over(),
            Msg::Reply { call, part: Part::Done(said) } => {
                if let Some(waiting) = self.replies.lock().unwrap_or_else(|e| e.into_inner()).remove(&call) {
                    drop(waiting.send(said));
                }
                vec![]
            }
            Msg::Left(caller) => {
                if let Some(mut gone) = self.callers.remove(&caller) {
                    gone.agents.stop();
                }
                vec![]
            }
            Msg::Closing => {
                for caller in self.callers.values_mut() {
                    caller.agents.stop();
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
    fn used(&mut self, call: u64, command: &str, input: Value, caller: u64) -> Vec<Cmd> {
        if command == "open" {
            return self.open(call, &input, caller);
        }
        let Some(theirs) = self.callers.get_mut(&caller) else { return vec![done(call, Err("it has no agents".into()))] };
        let mut cmds = vec![];
        let said = match command {
            "setup" => set_up(theirs, &input, &mut cmds),
            "stop" => {
                theirs.agents.stop();
                Ok(())
            }
            _ => worked(theirs, command, &input, &mut cmds),
        };
        cmds.extend(news(theirs));
        cmds.push(done(call, said.map(|()| Value::Null)));
        cmds
    }

    /// The instance's agents, to be: any it had before are stopped.
    fn open(&mut self, call: u64, input: &Value, caller: u64) -> Vec<Cmd> {
        let mut cmds = vec![];
        if let Some(mut had) = self.callers.remove(&caller) {
            had.agents.stop();
            cmds.push(done(had.open, Ok(Value::Null)));
        }
        let outbox = outbox::current();
        let given = Arc::new(RwLock::new(Given::default()));
        let host = Host { within: call, outbox: outbox.clone(), replies: self.replies.clone(), next: self.next.clone(), given: given.clone() };
        let heard = self.heard.clone();
        let send = move |incoming| {
            let mut waiting = heard.lock().unwrap_or_else(|e| e.into_inner());
            let first = waiting.is_empty();
            waiting.push((caller, incoming));
            drop(waiting);
            if first && let Some(outbox) = &outbox {
                outbox.send(vec![Cmd::Wake { after: 0, tag: HEARD.into() }]);
            }
        };
        let wanted = input["wanted"].as_str().map(str::to_string);
        let restoring = Some(input["restoring"].clone()).filter(|saved| !saved.is_null());
        let agents = agents::Agents::new(wanted, restoring, Arc::new(host), send);
        self.callers.insert(caller, Caller { open: call, agents, given });
        cmds
    }

    /// What the agents said since, each on its instance's call.
    fn hand_over(&mut self) -> Vec<Cmd> {
        let heard = std::mem::take(&mut *self.heard.lock().unwrap_or_else(|e| e.into_inner()));
        let mut cmds = vec![];
        let mut touched = vec![];
        for (caller, incoming) in heard {
            let Some(theirs) = self.callers.get_mut(&caller) else { continue };
            for (agent, heard) in theirs.agents.receive(incoming) {
                cmds.push(said(theirs.open, agent, heard));
            }
            if !touched.contains(&caller) {
                touched.push(caller);
            }
        }
        for caller in touched {
            if let Some(theirs) = self.callers.get(&caller) {
                cmds.extend(news(theirs));
            }
        }
        cmds
    }
}

/// One of its agents set up, with what the host gives it.
fn set_up(theirs: &mut Caller, input: &Value, cmds: &mut Vec<Cmd>) -> Result<(), String> {
    let agent = input["agent"].as_u64().ok_or("missing `agent`")? as AgentId;
    let setup: Setup = serde_json::from_value(input["setup"].clone()).map_err(|e| format!("its setup: {e}"))?;
    let tools = serde_json::from_value(input["tools"].clone()).unwrap_or_default();
    let skills = serde_json::from_value(input["skills"].clone()).unwrap_or_default();
    *theirs.given.write().unwrap_or_else(|e| e.into_inner()) = Given { tools, skills };
    let heard = theirs.agents.create(agent, setup);
    cmds.push(said(theirs.open, agent, heard));
    Ok(())
}

/// One of its agents worked: what it says of it comes on its instance's call.
fn worked(theirs: &mut Caller, command: &str, input: &Value, cmds: &mut Vec<Cmd>) -> Result<(), String> {
    let agent = input["agent"].as_u64().ok_or("missing `agent`")? as AgentId;
    let text = |key: &str| input[key].as_str().map(str::to_string).ok_or(format!("missing `{key}`"));
    let command = match command {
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
    if let Some(heard) = theirs.agents.command(agent, command) {
        cmds.push(said(theirs.open, agent, heard));
    }
    Ok(())
}

/// What one of its agents said, on its instance's call.
fn said(open: u64, agent: AgentId, heard: tau_protocol::Heard) -> Cmd {
    Cmd::Reply { call: open, part: Part::Data(json!({ "agent": agent, "heard": heard })) }
}

/// How its agents are, for the host: whether a turn runs, the main one's model, and, idle, its
/// conversation to save.
fn news(theirs: &Caller) -> Vec<Cmd> {
    let working = theirs.agents.working();
    let mut news = json!({ "working": working, "model": theirs.agents.model() });
    if !working {
        news["saved"] = theirs.agents.save();
    }
    vec![Cmd::Reply { call: theirs.open, part: Part::Data(news) }]
}

/// The commands an instance may use, as its agents' tools: each used as the instance, within the
/// call that opened its agents.
struct Host {
    within: u64,
    outbox: Option<Outbox>,
    replies: Replies,
    next: Arc<AtomicU64>,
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

    /// `command` used, waited for: given up on a while after it's stopped.
    fn used(&self, command: &str, input: Value, cancel: &AtomicBool) -> Result<Value, String> {
        let outbox = self.outbox.as_ref().ok_or("there's no tau to use it in")?;
        let call = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        let (send, said) = mpsc::channel();
        self.replies.lock().unwrap_or_else(|e| e.into_inner()).insert(call, send);
        outbox.send(vec![Cmd::UseWithin { within: self.within, call, command: command.into(), input }]);
        let mut stopped: Option<Instant> = None;
        loop {
            match said.recv_timeout(Duration::from_millis(50)) {
                Ok(said) => return said,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err("tau is quitting".into()),
                Err(mpsc::RecvTimeoutError::Timeout) if cancel.load(Ordering::SeqCst) => match stopped {
                    None => {
                        outbox.send(vec![Cmd::Stop(call)]);
                        stopped = Some(Instant::now());
                    }
                    Some(at) if at.elapsed() > STOPPING => {
                        self.replies.lock().unwrap_or_else(|e| e.into_inner()).remove(&call);
                        return Err("stopped by the user".into());
                    }
                    Some(_) => {}
                },
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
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

    fn call(&self, tool: &str, input: &Value, cancel: &AtomicBool, _: &Inbox) -> Said {
        let Some(listed) = self.command(tool) else { return Said::error(format!("there's no tool `{tool}`")) };
        match self.used(&listed.name, input.clone(), cancel) {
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
        let listed = self.command(tool)?;
        if !matches!(listed.name.as_str(), "files.write" | "files.edit") {
            return None;
        }
        let mut dry = input.clone();
        dry["dry"] = json!(true);
        let said = self.used(&listed.name, dry, &AtomicBool::new(false)).ok()?;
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

    #[test]
    fn an_instances_agents_are_its_own_and_go_when_it_does() {
        let mut app = App::default();
        let used = |call, command: &str, input, caller| Msg::Used { call, command: command.into(), input, caller };
        assert!(app.update(used(1, "open", json!({}), 7), 0).is_empty(), "it answers as its agents say");
        let set = app.update(used(2, "setup", json!({ "agent": 0, "setup": Setup { tools: Some(vec![]), ..Setup::default() } }), 7), 0);
        assert!(set.iter().any(|cmd| matches!(cmd, Cmd::Reply { call: 1, part: Part::Data(said) } if said["heard"]["Created"].is_object())), "{set:?}");
        assert!(set.contains(&done(2, Ok(Value::Null))));
        let other = app.update(used(3, "run", json!({ "agent": 0, "prompt": "hi" }), 8), 0);
        assert_eq!(other, vec![done(3, Err("it has no agents".into()))]);
        app.update(Msg::Left(7), 0);
        assert!(app.callers.is_empty());
    }
}
