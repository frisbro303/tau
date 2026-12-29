use serde_json::json;
use tau_protocol::calls::shell::JobShown;
use tau_protocol::calls::{Call, cards, files, shell};
use tau_protocol::{Flags, Heard, Part, Plugin, Step};
use tau_sdk::Runtime;

use super::shell::{common_prefix, shown_name};
use super::turns::agent_cmd;
use super::view::ASKING_PLACEHOLDER;
use super::*;

type Running = Runtime<Chat>;

fn opened(saved: Option<Value>) -> (Running, Step) {
    let mut chat = Running::default();
    let step = chat.init(Flags { saved, ..Flags::default() }, 0);
    (chat, step)
}

/// A call of `C`, as the agent says it made it.
fn called<C: Call>(id: &str, call: C, summary: &str) -> Heard {
    let name = C::COMMAND.replace('.', "_");
    Heard::ToolCall { id: id.into(), name, command: Some(C::COMMAND.into()), input: serde_json::to_value(call).unwrap(), summary: summary.into() }
}

fn bash(command: &str) -> shell::Bash {
    shell::Bash { command: command.into(), ..shell::Bash::default() }
}

/// A call of `C` asked about.
fn asks<C: Call + Default>(call: &str, always: bool) -> Heard {
    let input = serde_json::to_value(C::default()).unwrap();
    Heard::Asks { call: call.into(), name: C::COMMAND.replace('.', "_"), command: Some(C::COMMAND.into()), input, always }
}

fn fresh() -> Running {
    opened(None).0
}

fn model(chat: &Running) -> &Chat {
    chat.app().unwrap()
}

fn agent(command: Command) -> Cmd {
    agent_cmd(command)
}

/// Its use of `command` in `step`: the call, and the input.
fn used<'a>(step: &'a Step, command: &str) -> Option<(u64, &'a Value)> {
    step.cmds.iter().find_map(|c| match c {
        Cmd::Use { call, command: used, input } if used == command => Some((*call, input)),
        _ => None,
    })
}

fn reply(chat: &mut Running, call: u64, said: Result<Value, tau_protocol::Error>) -> Step {
    chat.update(Msg::Reply { call, part: Part::Done(said) }, 0)
}

/// Whether `step` tells its agent to allow `call`; or to refuse it, why.
fn allowed(step: &Step, call: &str) -> bool {
    step.cmds.contains(&agent(Command::Allow { call: call.into() }))
}

fn refused(step: &Step, call: &str) -> Option<String> {
    used(step, "agent.refuse").filter(|(_, input)| input["call"] == call).map(|(_, input)| input["why"].as_str().unwrap_or_default().to_string())
}

fn told_agent(step: &Step) -> bool {
    step.cmds.iter().any(|c| matches!(c, Cmd::Use { command, .. } if command.starts_with("agent.")))
}

fn send(chat: &mut Running, text: &str, when: When) -> Step {
    chat.update(Msg::Entered { field: PROMPT.into(), text: text.into(), when }, 0)
}

fn hear(chat: &mut Running, heard: Heard, now: u64) -> Step {
    chat.update(Msg::Agent(MAIN, heard), now)
}

fn started(step: &Step) -> Option<&str> {
    used(step, "agent.run").and_then(|(_, input)| input["prompt"].as_str())
}

fn done(chat: &mut Running, left: &[&str]) -> Step {
    hear(chat, Heard::Done { left: left.iter().map(|s| s.to_string()).collect() }, 0)
}

fn view(step: &Step) -> &View {
    step.view.as_ref().unwrap()
}

/// Every block, as text.
fn shown_all(step: &Step) -> String {
    format!("{:?}", view(step).blocks)
}

/// The blocks told whole, as text.
fn shown(step: &Step) -> String {
    format!("{:?}", view(step).blocks.iter().filter(|b| b.node.is_some()).collect::<Vec<_>>())
}

/// How its agent was set up, if it was.
fn setup(step: &Step) -> Option<Setup> {
    step.cmds.iter().find_map(|cmd| match cmd {
        Cmd::Use { command, input, .. } if command == "agent.setup" => serde_json::from_value(input["setup"].clone()).ok(),
        _ => None,
    })
}

#[test]
fn what_is_typed_while_working_waits_its_turn() {
    let mut chat = fresh();
    assert_eq!(started(&send(&mut chat, "go", When::Next)), Some("go"));
    assert!(send(&mut chat, "also this", When::Next).cmds.contains(&agent(Command::Steer("also this".into()))));
    send(&mut chat, "then that", When::Later);
    let ended = done(&mut chat, &["also this"]);
    assert_eq!(started(&ended), Some("also this"), "what wasn't handed over goes first");
    assert!(ended.cmds.iter().position(|c| *c == Cmd::Save) < ended.cmds.iter().position(|c| matches!(c, Cmd::Use { command, .. } if command == "agent.run")));
    assert_eq!(started(&done(&mut chat, &[])), Some("then that"));
    assert_eq!(started(&done(&mut chat, &[])), None);
}

#[test]
fn stopping_gives_everything_back() {
    let mut chat = fresh();
    send(&mut chat, "go", When::Next);
    send(&mut chat, "one", When::Next);
    send(&mut chat, "two", When::Later);
    assert_eq!(chat.update(Msg::Key { field: Some(PROMPT.into()), key: Key::Escape }, 0).cmds[0], agent(Command::Cancel));
    let ended = done(&mut chat, &["one"]);
    assert!(ended.cmds.contains(&Cmd::SetField { id: PROMPT.into(), text: "one two".into() }));
    assert!(model(&chat).waiting().is_empty());
    assert_eq!(started(&ended), None);
}

#[test]
fn sending_now_interrupts_before_it_steers() {
    let mut chat = fresh();
    send(&mut chat, "go", When::Next);
    let now = send(&mut chat, "instead", When::Now);
    let told: Vec<&Cmd> = now.cmds.iter().filter(|c| matches!(c, Cmd::Use { command, .. } if command.starts_with("agent."))).collect();
    assert_eq!(told, [&agent(Command::Cancel), &agent(Command::Steer("instead".into()))]);
    let ended = done(&mut chat, &["instead"]);
    assert!(shown(&ended).contains("Interrupted."));
    assert_eq!(started(&ended), Some("instead"));
}

#[test]
fn commands_are_in_its_presence_and_what_is_typed_is_a_prompt() {
    let (mut chat, first) = opened(None);
    assert!(view(&first).presence.as_ref().unwrap().actions.iter().any(|a| a.id == "clear"));
    let done = chat.update(Msg::Owner(Message::Do("model claude/sonnet".into())), 0);
    assert!(done.cmds.contains(&agent(Command::SetModel("claude/sonnet".into()))));
    assert_eq!(started(&send(&mut chat, "/clear", When::Next)), Some("/clear"), "typed, it's said to the model");
    let mut chat = fresh();
    let named = chat.update(Msg::Props(json!({ "title": "Tutor: questions" })), 0);
    assert_eq!(view(&named).title, "Tutor: questions", "the session that started it names it");
    assert_eq!(view(&send(&mut chat, "why?", When::Next)).title, "Tutor: questions", "and what's asked doesn't rename it");
}

#[test]
fn what_its_opener_tells_it_goes_to_the_model_with_the_first_question() {
    let mut chat = fresh();
    chat.update(Msg::Props(json!({ "title": "Tutor: Group", "context": "On the card: a group's identity." })), 0);
    let first = send(&mut chat, "why unique?", When::Next);
    assert_eq!(started(&first), Some("<context>\nOn the card: a group's identity.\n</context>\n\nwhy unique?"));
    assert!(format!("{:?}", view(&first).blocks).contains("why unique?") && !format!("{:?}", view(&first).blocks).contains("<context>"));
}

#[test]
fn its_opener_can_want_it_on_a_family_of_models() {
    let mut chat = fresh();
    chat.update(Msg::Props(json!({ "model": "opus" })), 0);
    let model = |id: &str, name: &str| Model { provider: "claude".into(), id: id.into(), name: name.into(), about: String::new() };
    let models = vec![model("sonnet", "Sonnet"), model("opus", "Opus")];
    let out = chat.update(Msg::Agent(MAIN, Heard::Models { models: models.clone(), current: "claude/sonnet".into() }), 0);
    assert!(out.cmds.contains(&agent(Command::SetModel("claude/opus".into()))));
    let again = chat.update(Msg::Agent(MAIN, Heard::Models { models, current: "claude/sonnet".into() }), 0);
    assert!(used(&again, "agent.model").is_none(), "only at the start");
}

#[test]
fn a_saved_conversation_comes_back_as_it_was() {
    let saved = json!({ "usage": [10, 5], "items": [
        { "user": "fix it\nplease" },
        { "reply": "*done*" },
        { "tool": { "id": "1", "name": "!", "command": "shell.bash", "input": { "command": "ls", "background": false }, "summary": "ls", "image": false,
            "output": ["a", true], "diff": "@@ -1 +1 @@\n-a\n+b\n", "took": 1500 } },
        { "error": "no" },
        { "note": "Stopped." },
    ], "usage": [10, 5], "title": "Fixing", "context": null, "mode": "auto", "reads_pass": false });
    let (chat, first) = opened(Some(saved.clone()));
    assert_eq!(view(&first).blocks.len(), 5);
    assert_eq!(view(&first).title, "Fixing");
    assert_eq!(chat.save(), Some(saved), "saved as it was");
    assert_eq!(fresh().save(), None, "nothing said: nothing to save");
}

#[test]
fn its_agent_uses_its_tools_and_it_watches_its_jobs() {
    let (_, first) = opened(None);
    let setup = setup(&first).unwrap();
    assert!(setup.instructions.contains("You are tau"));
    assert!(setup.tools.as_ref().unwrap().contains(&"shell.bash".to_string()));
    assert!(TOOLS.iter().all(|tool| !tool.contains('.') || Chat::manifest().uses(tool)), "it uses what its agent's given");
    assert!(used(&first, "shell.watch").is_some());
}

#[test]
fn thinking_shows_in_the_status_and_folds_into_a_row_that_opens() {
    let mut chat = fresh();
    send(&mut chat, "go", When::Next);
    let started = hear(&mut chat, Heard::Thinking(String::new()), 0);
    assert!(format!("{:?}", view(&started).presence).contains("thinking… "));
    hear(&mut chat, Heard::Thinking("First this.\n".into()), 0);
    let more = hear(&mut chat, Heard::Thinking("Then that.".into()), 0);
    assert!(shown(&more).contains("First this. …") && !shown(&more).contains("Then that."));
    let open = chat.update(Msg::Pressed("toggle:1".into()), 0);
    assert!(shown(&open).contains("Then that."));
    let replied = hear(&mut chat, Heard::Text("Done.".into()), 0);
    assert!(format!("{:?}", view(&replied).presence).contains("working… "));
    assert!(chat.save().unwrap().to_string().contains(r#""thought":{"text":"First this.\nThen that."}"#));
}

#[test]
fn a_save_waits_for_the_turn_when_manual_mode_changes_mid_turn() {
    let mut chat = fresh();
    send(&mut chat, "go", When::Next);
    let toggled = chat.update(Msg::Owner(Message::Do("mode manual".into())), 0);
    assert!(!toggled.cmds.contains(&Cmd::Save));
}

#[test]
fn a_chat_is_in_one_mode_or_the_other_and_shift_tab_switches() {
    let mut chat = fresh();
    let auto = send(&mut chat, "hi", When::Next);
    assert!(format!("{:?}", view(&auto).presence).contains("\"auto\""));
    let switched = chat.update(Msg::Key { field: Some(PROMPT.into()), key: Key::BackTab }, 0);
    let shown = format!("{:?}", view(&switched).presence);
    assert!(shown.contains("\"manual\"") && !shown.contains("\"auto\""), "{shown}");
}

#[test]
fn a_file_a_tool_changed_or_read_opens_in_the_editor_when_pressed() {
    let mut chat = fresh();
    send(&mut chat, "go", When::Next);
    let edit = hear(&mut chat, called("e", files::Edit { path: "/d/main.rs".into(), ..files::Edit::default() }, "/d/main.rs"), 0);
    let read = files::Read { path: "/d/a.txt".into(), offset: Some(3), limit: Some(10), ..files::Read::default() };
    let read = hear(&mut chat, called("r", read, "/d/a.txt :3+10"), 0);
    let bash = hear(&mut chat, called("b", bash("ls"), "ls"), 0);
    assert!(shown(&edit).contains("open:1:0") && shown(&read).contains("open:2:0") && !shown(&bash).contains("open:"));
    let cat = "cd ~/p && cat src/a.rs \"b c.md\" | head -n 20; sed -n '1,40p' /x/y.rs 2>&1 && tail -f log/*.txt";
    let catted = hear(&mut chat, called("c", self::bash(cat), cat), 0);
    assert!(shown(&catted).contains("tau-press:open:4:2") && !shown(&catted).contains("open a.rs"));
    let opened = chat.update(Msg::Pressed("open:4:1".into()), 0);
    assert!(opened.cmds.contains(&Cmd::Start { plugin: "editor".into(), props: json!({ "path": "~/p/b c.md" }), show: true }));
    let tool = |summary: &str| items::Tool {
        id: String::new(),
        name: "shell_bash".into(),
        command: Some(shell::Bash::COMMAND.into()),
        input: serde_json::to_value(self::bash(summary)).unwrap(),
        summary: summary.into(),
        image: false,
        output: None,
        diff: None,
        open: false,
        started: 0,
        took: None,
    };
    assert_eq!(tool(cat).opens(), ["~/p/src/a.rs", "~/p/b c.md", "/x/y.rs"]);
    assert!(tool("cat notes.txt").opens().is_empty(), "where it is isn't known");
    assert_eq!(tool("cd /a && cd b && head -20 c.rs > /tmp/o").opens(), ["/a/b/c.rs"]);
    let pressed = chat.update(Msg::Pressed("open:2:0".into()), 0);
    assert!(pressed.cmds.contains(&Cmd::Start { plugin: "editor".into(), props: json!({ "path": "/d/a.txt" }), show: true }));
}

#[test]
fn in_manual_mode_y_allows_n_refuses_and_reads_can_pass() {
    let mut chat = fresh();
    chat.update(Msg::Owner(Message::Do("mode manual".into())), 0);
    send(&mut chat, "go", When::Next);
    hear(&mut chat, asks::<shell::Bash>("a", false), 0);
    assert!(allowed(&send(&mut chat, "y", When::Next), "a"));
    hear(&mut chat, asks::<shell::Bash>("b", false), 0);
    let no = send(&mut chat, "n", When::Next);
    assert_eq!(refused(&no, "b").as_deref(), Some("The user refused this call."));
    assert!(!told_agent(&hear(&mut chat, asks::<files::Read>("c", false), 0)), "reads wait too, at first");
    send(&mut chat, "", When::Next);
    chat.update(Msg::Owner(Message::Do("reads".into())), 0);
    assert!(allowed(&hear(&mut chat, asks::<files::Read>("d", false), 0), "d"));
    assert!(!told_agent(&hear(&mut chat, asks::<files::Edit>("e", false), 0)), "edits still wait");
}

#[test]
fn out_of_manual_mode_every_call_is_allowed_at_once() {
    let mut chat = fresh();
    send(&mut chat, "write", When::Next);
    assert_eq!(hear(&mut chat, asks::<shell::Bash>("c", false), 0).cmds, [agent(Command::Allow { call: "c".into() })]);
}

#[test]
fn a_call_that_always_asks_waits_even_out_of_manual_mode() {
    let mut chat = fresh();
    send(&mut chat, "write", When::Next);
    let input = json!({ "front": "What is $x$?", "back": "A variable." });
    let command = Some(cards::Add::COMMAND.into());
    let asks = Heard::Asks { call: "c".into(), name: "cards_add".into(), command, input, always: true };
    let asked = hear(&mut chat, asks, 0);
    assert!(!allowed(&asked, "c"));
    assert!(
        asked.cmds.iter().any(|cmd| matches!(cmd, Cmd::Ask { question, detail: Some(_), .. } if question == "Add this flashcard?")),
        "asked in tau's strip"
    );
    let added = chat.update(Msg::Answered { tag: 1, choice: Some(0) }, 0);
    assert!(allowed(&added, "c"));
}

#[test]
fn in_manual_mode_a_call_waits_for_enter_and_what_is_typed_refuses_it() {
    let mut chat = fresh();
    chat.update(Msg::Owner(Message::Do("mode manual".into())), 0);
    send(&mut chat, "go", When::Next);
    let asks = |call: &str| asks::<shell::Bash>(call, false);
    hear(&mut chat, called("a", bash("rm -rf build"), "rm -rf build"), 0);
    let asked = hear(&mut chat, asks("a"), 0);
    assert!(!told_agent(&asked));
    assert!(asked.cmds.iter().any(|cmd| matches!(cmd, Cmd::Ask { tag: 1, detail: Some(detail), .. } if format!("{detail:?}").contains("rm -rf build"))));
    assert!(format!("{:?}", view(&asked).ui).contains(ASKING_PLACEHOLDER));
    let allowed_ = send(&mut chat, "", When::Next);
    assert!(allowed_.cmds.contains(&Cmd::Unask(1)), "answered here, it's taken back from the strip");
    assert!(allowed(&allowed_, "a"));
    hear(&mut chat, called("b", files::Edit { path: "a.rs".into(), ..files::Edit::default() }, "a.rs"), 0);
    let proposed = hear(&mut chat, Heard::Diff { id: "b".into(), diff: "@@ -1 +1 @@\n-old line\n+new line".into() }, 0);
    assert!(shown(&proposed).contains("new line"));
    hear(&mut chat, asks("b"), 0);
    let refused_ = send(&mut chat, "not that folder", When::Next);
    assert!(refused(&refused_, "b").unwrap().contains("not that folder"));
    assert!(used(&refused_, "agent.steer").is_none());
    let undone = hear(&mut chat, Heard::ToolResult { id: "b".into(), output: "refused".into(), error: true, image: false }, 0);
    assert!(!shown(&undone).contains("new line"));
    hear(&mut chat, asks("c"), 0);
    assert_eq!(chat.save().unwrap()["mode"], "manual");
    let left = chat.update(Msg::Key { field: Some(PROMPT.into()), key: Key::BackTab }, 0);
    assert!(allowed(&left, "c"));
}

#[test]
fn a_tool_shows_its_clock_and_unfolds_when_pressed() {
    let mut chat = fresh();
    send(&mut chat, "go", When::Next);
    let call = hear(&mut chat, called("t", bash("seq 20"), "seq 20"), 1000);
    assert!(shown(&call).contains("Clock { since: 1000 }"));
    let output = (1..=20).map(|n| n.to_string()).collect::<Vec<_>>().join("\n");
    let result = hear(&mut chat, Heard::ToolResult { id: "t".into(), output, error: false, image: false }, 3500);
    assert!(shown(&result).contains("2.5s") && shown(&result).contains("12 more lines"));
    let open = chat.update(Msg::Pressed("toggle:1".into()), 4000);
    assert!(!shown(&open).contains("more lines"));
}

#[test]
fn a_bang_runs_a_command_and_the_model_hears_it_with_the_next_message() {
    let mut chat = fresh();
    let ran = send(&mut chat, "!ls -a", When::Next);
    let (call, input) = used(&ran, "shell.bash").unwrap();
    assert!(input["command"] == "ls -a" && started(&ran).is_none());
    let escaped = chat.update(Msg::Key { field: Some(PROMPT.into()), key: Key::Escape }, 0);
    assert_eq!(escaped.cmds, [Cmd::Stop(call)], "Esc stops it");
    send(&mut chat, "!ls -a", When::Next);
    let result = reply(&mut chat, call + 1, Ok(json!({ "text": ".\n.." })));
    assert!(shown(&result).contains("ls -a"));
    let next = send(&mut chat, "what's here?", When::Next);
    let prompt = started(&next).unwrap();
    assert!(prompt.contains("$ ls -a\n.\n..") && prompt.ends_with("what's here?"), "{prompt}");
    assert!(!started(&send(&mut chat, "again", When::Next)).unwrap_or_default().contains("ls -a"));
}

#[test]
fn tab_completes_a_command_as_a_shell_would() {
    let mut chat = fresh();
    let type_in = |chat: &mut Running, text: &str| chat.update(Msg::Typed { field: PROMPT.into(), text: text.into() }, 0);
    let tab = |chat: &mut Running| chat.update(Msg::Key { field: Some(PROMPT.into()), key: Key::Tab }, 0);
    type_in(&mut chat, "!ls Doc");
    let asked = tab(&mut chat);
    let (call, input) = used(&asked, "shell.complete").unwrap();
    assert_eq!(input["line"], "ls Doc");
    let many = reply(&mut chat, call, Ok(json!({ "from": 3, "options": ["Documents/", "Docs.txt"] })));
    assert!(!many.cmds.iter().any(|c| matches!(c, Cmd::SetField { .. })), "nothing more in common than what's typed");
    assert!(format!("{:?}", view(&many).ui).contains("Docs.txt"));
    let first = tab(&mut chat);
    assert!(first.cmds.contains(&Cmd::SetField { id: PROMPT.into(), text: "!ls Documents/".into() }), "Tab again steps through them");
    assert!(tab(&mut chat).cmds.contains(&Cmd::SetField { id: PROMPT.into(), text: "!ls Docs.txt".into() }));
    assert!(tab(&mut chat).cmds.contains(&Cmd::SetField { id: PROMPT.into(), text: "!ls Documents/".into() }), "round again");
    let back = chat.update(Msg::Key { field: Some(PROMPT.into()), key: Key::BackTab }, 0);
    assert!(back.cmds.contains(&Cmd::SetField { id: PROMPT.into(), text: "!ls Docs.txt".into() }), "⇧Tab steps back");
    assert!(format!("{:?}", view(&back).ui).contains("Documents/"), "the list stays while stepping");
    type_in(&mut chat, "!ls Do");
    let stale_call = used(&tab(&mut chat), "shell.complete").unwrap().0;
    type_in(&mut chat, "!ls Docu");
    assert!(!format!("{:?}", view(&type_in(&mut chat, "!ls Docu")).ui).contains("Docs.txt"), "typing clears the list");
    let call = used(&tab(&mut chat), "shell.complete").unwrap().0;
    let one = reply(&mut chat, call, Ok(json!({ "from": 3, "options": ["Documents/"] })));
    assert!(one.cmds.contains(&Cmd::SetField { id: PROMPT.into(), text: "!ls Documents/".into() }));
    let stale = reply(&mut chat, stale_call, Ok(json!({ "from": 3, "options": ["Docs.txt", "Downloads/"] })));
    assert!(!stale.cmds.iter().any(|c| matches!(c, Cmd::SetField { .. })), "an answer to what's no longer typed is dropped");
    assert_eq!(common_prefix(&["cargo".into(), "cargo-clippy".into(), "carl".into()]), "car");
    assert_eq!(shown_name("src/ui/"), "ui/");
}

#[test]
fn a_reply_grows_until_something_follows_it() {
    let mut chat = fresh();
    send(&mut chat, "go", When::Next);
    assert!(shown(&hear(&mut chat, Heard::Text("Hel".into()), 0)).contains("growing: true"));
    let more = hear(&mut chat, Heard::Text("lo".into()), 0);
    assert_eq!(view(&more).blocks.iter().filter(|b| b.node.is_some()).map(|b| b.id).collect::<Vec<_>>(), [1], "only what grew");
    let ended = done(&mut chat, &[]);
    assert!(view(&ended).blocks.iter().all(|b| !b.growing), "it stopped growing");
}

#[test]
fn what_hasnt_changed_isnt_built_again() {
    let mut chat = fresh();
    send(&mut chat, "go", When::Next);
    hear(&mut chat, Heard::Text("Hel".into()), 0);
    assert!(model(&chat).blocks().iter().all(|b| b.node.is_none()), "all shown already");
    hear(&mut chat, Heard::Text("lo".into()), 0);
    let blocks = model(&chat).blocks();
    assert!(blocks.iter().all(|b| b.node.is_none()));
    chat.update(Msg::Pressed("toggle:0".into()), 0);
    let cleared = chat.update(Msg::Pressed("x".into()), 0);
    assert_eq!(view(&cleared).blocks.len(), 2, "every item still a block");
}

#[test]
fn the_jobs_panel_lists_the_jobs_shows_their_output_and_kills_them() {
    let (_, first) = opened(None);
    let watch = used(&first, "shell.watch").unwrap().0;
    let mut chat = Running::default();
    chat.init(Flags::default(), 0);
    let job = JobShown { id: 3, command: "sleep 100".into(), ended: None, secs: 4 };
    chat.update(Msg::Reply { call: watch, part: Part::Data(json!([job])) }, 0);
    chat.update(Msg::Owner(Message::Do("jobs".into())), 0);
    assert_eq!(model(&chat).job_list, Some(vec![job.clone()]));
    let shown = chat.update(Msg::Pressed("job-output:3".into()), 0);
    let (call, input) = used(&shown, "shell.jobs").unwrap();
    assert_eq!(input["action"], "output");
    reply(&mut chat, call, Ok(json!({ "text": "[job 3 running]\ntick" })));
    assert_eq!(model(&chat).job_output, Some((3, "tick".into())));
    let killed = chat.update(Msg::Pressed("job-kill:3".into()), 0);
    assert_eq!(used(&killed, "shell.jobs").unwrap().1["action"], "kill");
    let ended = JobShown { ended: Some("exit code 0".into()), ..job };
    let told = chat.update(Msg::Reply { call: watch, part: Part::Data(json!([ended])) }, 0);
    assert!(shown_all(&told).contains("Background job 3 finished") && started(&told).is_some(), "the model hears of it");
    chat.update(Msg::Owner(Message::Do("jobs".into())), 0);
    assert_eq!(model(&chat).job_list, None, "the same again closes it");
}

#[test]
fn the_prompt_opens_to_edit_with_taus_own_written_first() {
    let mut chat = fresh();
    let asked = chat.update(Msg::Owner(Message::Do("prompt".into())), 0);
    let (call, input) = used(&asked, "files.read").unwrap();
    assert_eq!(input["path"], PROMPT_FILE);
    let missing = reply(&mut chat, call, Err(tau_protocol::Error::new(tau_protocol::ErrorKind::NotFound, "no such file")));
    let (call, input) = used(&missing, "files.write").unwrap();
    assert_eq!(input["content"], TAU_PROMPT);
    let open = Cmd::Start { plugin: "editor".into(), props: json!({ "path": PROMPT_FILE }), show: true };
    assert!(reply(&mut chat, call, Ok(json!({ "text": "wrote" }))).cmds.contains(&open));
    let call = used(&chat.update(Msg::Owner(Message::Do("prompt".into())), 0), "files.read").unwrap().0;
    let had = reply(&mut chat, call, Ok(json!({ "text": "You are terse." })));
    assert!(had.cmds.contains(&open) && used(&had, "files.write").is_none());
    let call = used(&chat.update(Msg::Owner(Message::Do("prompt".into())), 0), "files.read").unwrap().0;
    let unreadable = reply(&mut chat, call, Err("permission denied".into()));
    assert!(used(&unreadable, "files.write").is_none() && !unreadable.cmds.contains(&open), "what can't be read isn't written over");
    assert!(instructions().starts_with(TAU_PROMPT));
}

#[test]
fn a_word_in_code_it_shows_is_asked_about_near_the_files_it_read() {
    let mut chat = fresh();
    send(&mut chat, "go", When::Next);
    let read = files::Read { path: "/d/a.rs".into(), offset: Some(3), limit: Some(10), ..files::Read::default() };
    hear(&mut chat, called("r", read, "/d/a.rs :3+10"), 0);
    let on = Peek::Link { url: "tau-word:rust".into(), word: "push".into(), column: 4 };
    let asked = chat.update(Msg::Peek { asked: 9, on }, 0);
    let (call, input) = used(&asked, "lsp.peek").expect("asked");
    assert_eq!((input["url"].clone(), input["near"].clone()), (json!("tau-word:rust"), json!(["/d/a.rs"])));
    let said = reply(&mut chat, call, Ok(json!({ "typst": "#raw(\"fn push()\")", "settled": true })));
    assert!(said.cmds.contains(&Cmd::Peek { asked: 9, typst: Some("#raw(\"fn push()\")".into()) }));
    let again = chat.update(Msg::Peek { asked: 10, on: Peek::Link { url: "tau-word:rust".into(), word: "push".into(), column: 4 } }, 0);
    assert!(used(&again, "lsp.peek").is_none(), "kept");
    assert!(again.cmds.contains(&Cmd::Peek { asked: 10, typst: Some("#raw(\"fn push()\")".into()) }));
}
