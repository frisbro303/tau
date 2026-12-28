use serde_json::json;
use tau_protocol::{Plugin, Step};
use tau_sdk::Runtime;

use super::view::ASKING_PLACEHOLDER;
use super::*;

type Running = Runtime<Chat>;

fn opened(saved: Option<String>, grants: Vec<Grant>) -> (Running, Step) {
    let mut chat = Running::default();
    let step = chat.init(Flags { saved, grants, ..Flags::default() }, 0);
    (chat, step)
}

fn fresh() -> Running {
    opened(None, vec![Grant::Models, Grant::Tools]).0
}

fn model(chat: &Running) -> &Chat {
    chat.app().unwrap()
}

fn agent(command: Command) -> Cmd {
    Cmd::Agent(MAIN, command)
}

fn send(chat: &mut Running, text: &str, when: When) -> Step {
    chat.update(Msg::Entered { field: PROMPT.into(), text: text.into(), when }, 0)
}

fn hear(chat: &mut Running, heard: Heard, now: u64) -> Step {
    chat.update(Msg::Agent(MAIN, heard), now)
}

fn started(step: &Step) -> Option<&str> {
    step.cmds.iter().find_map(|c| if let Cmd::Agent(MAIN, Command::Run(prompt)) = c { Some(prompt.as_str()) } else { None })
}

fn done(chat: &mut Running, left: &[&str]) -> Step {
    hear(chat, Heard::Done { left: left.iter().map(|s| s.to_string()).collect() }, 0)
}

fn view(step: &Step) -> &View {
    step.view.as_ref().unwrap()
}

/// The blocks told whole, as text.
fn shown(step: &Step) -> String {
    format!("{:?}", view(step).blocks.iter().filter(|b| b.node.is_some()).collect::<Vec<_>>())
}

fn setup(step: &Step) -> Option<&Setup> {
    view(step).agents.first().map(|agent| &agent.setup)
}

#[test]
fn what_is_typed_while_working_waits_its_turn() {
    let mut chat = fresh();
    assert_eq!(started(&send(&mut chat, "go", When::Next)), Some("go"));
    assert!(send(&mut chat, "also this", When::Next).cmds.contains(&agent(Command::Steer("also this".into()))));
    send(&mut chat, "then that", When::Later);
    let ended = done(&mut chat, &["also this"]);
    assert_eq!(started(&ended), Some("also this"), "what wasn't handed over goes first");
    assert!(ended.cmds.iter().position(|c| *c == Cmd::Save) < ended.cmds.iter().position(|c| matches!(c, Cmd::Agent(_, Command::Run(_)))));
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
    let told: Vec<&Cmd> = now.cmds.iter().filter(|c| matches!(c, Cmd::Agent(..))).collect();
    assert_eq!(told, [&agent(Command::Cancel), &agent(Command::Steer("instead".into()))]);
    let ended = done(&mut chat, &["instead"]);
    assert!(shown(&ended).contains("Interrupted."));
    assert_eq!(started(&ended), Some("instead"));
}

#[test]
fn commands_are_in_its_presence_and_what_is_typed_is_a_prompt() {
    let (mut chat, first) = opened(None, vec![Grant::Models, Grant::Tools]);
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
    assert!(out.cmds.contains(&Cmd::Agent(MAIN, Command::SetModel("claude/opus".into()))));
    let again = chat.update(Msg::Agent(MAIN, Heard::Models { models, current: "claude/sonnet".into() }), 0);
    assert!(!again.cmds.iter().any(|cmd| matches!(cmd, Cmd::Agent(_, Command::SetModel(_)))), "only at the start");
}

#[test]
fn a_saved_conversation_comes_back_as_it_was() {
    let saved = json!({ "usage": [10, 5], "items": [
        { "user": "fix it\nplease" },
        { "assistant": "*done*" },
        { "tool": "bash", "id": "1", "summary": "ls", "output": ["a", true], "diff": "@@ -1 +1 @@\n-a\n+b\n", "took_ms": 1500 },
        { "error": "no" },
        { "note": "Stopped." },
    ], "title": "Fixing" });
    let (chat, first) = opened(Some(saved.to_string()), vec![]);
    assert_eq!(view(&first).blocks.len(), 5);
    assert_eq!(view(&first).title, "Fixing");
    let again: Value = serde_json::from_str(&chat.save().unwrap()).unwrap();
    assert_eq!((&again["items"], &again["usage"]), (&saved["items"], &saved["usage"]), "saved as it was");
    assert_eq!(fresh().save(), None, "nothing said: nothing to save");
}

#[test]
fn its_agent_is_there_once_it_may_use_the_models_and_the_tools() {
    let (mut chat, first) = opened(None, vec![Grant::Models]);
    assert!(view(&first).agents.is_empty() && view(&first).children.is_empty());
    let given = chat.update(Msg::Grants(vec![Grant::Models, Grant::Tools]), 0);
    assert!(setup(&given).unwrap().instructions.contains("You are tau"));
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
    assert!(model(&chat).save().unwrap().contains("\"thinking\":\"First this.\\nThen that.\""));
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
    let old = Chat::init(Flags { saved: Some(r#"{"manual":true}"#.into()), ..Flags::default() }).0;
    assert_eq!(old.mode, Mode::Manual);
    assert!(serde_json::to_string(&old).unwrap().contains(r#""mode":"manual""#));
}

#[test]
fn a_file_a_tool_changed_or_read_opens_in_the_editor_when_pressed() {
    let mut chat = fresh();
    send(&mut chat, "go", When::Next);
    let edit = hear(&mut chat, Heard::ToolCall { id: "e".into(), name: "edit".into(), summary: "/d/main.rs".into() }, 0);
    let read = hear(&mut chat, Heard::ToolCall { id: "r".into(), name: "read".into(), summary: "/d/a.txt :3+10".into() }, 0);
    let bash = hear(&mut chat, Heard::ToolCall { id: "b".into(), name: "bash".into(), summary: "ls".into() }, 0);
    assert!(shown(&edit).contains("open:1:0") && shown(&read).contains("open:2:0") && !shown(&bash).contains("open:"));
    let cat = "cd ~/p && cat src/a.rs \"b c.md\" | head -n 20; sed -n '1,40p' /x/y.rs 2>&1 && tail -f log/*.txt";
    let catted = hear(&mut chat, Heard::ToolCall { id: "c".into(), name: "bash".into(), summary: cat.into() }, 0);
    assert!(shown(&catted).contains("tau-press:open:4:2") && !shown(&catted).contains("open a.rs"));
    let opened = chat.update(Msg::Pressed("open:4:1".into()), 0);
    assert!(opened.cmds.contains(&Cmd::Start { plugin: "editor".into(), props: json!({ "path": "~/p/b c.md", "show": true }) }));
    let tool = |summary: &str| items::Tool {
        id: String::new(),
        name: "bash".into(),
        summary: summary.into(),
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
    assert!(pressed.cmds.contains(&Cmd::Start { plugin: "editor".into(), props: json!({ "path": "/d/a.txt", "show": true }) }));
}

#[test]
fn in_manual_mode_y_allows_n_refuses_and_reads_can_pass() {
    let mut chat = fresh();
    chat.update(Msg::Owner(Message::Do("mode manual".into())), 0);
    send(&mut chat, "go", When::Next);
    let asks = |call: &str, name: &str| Heard::Asks { call: call.into(), name: name.into(), input: "{}".into(), always: false };
    hear(&mut chat, asks("a", "bash"), 0);
    assert!(send(&mut chat, "y", When::Next).cmds.iter().any(|cmd| matches!(cmd, Cmd::Agent(_, Command::Allow { call }) if call == "a")));
    hear(&mut chat, asks("b", "bash"), 0);
    let no = send(&mut chat, "n", When::Next);
    assert!(no.cmds.iter().any(|cmd| matches!(cmd, Cmd::Agent(_, Command::Refuse { call, why }) if call == "b" && why == "The user refused this call.")));
    assert!(!hear(&mut chat, asks("c", "read"), 0).cmds.iter().any(|cmd| matches!(cmd, Cmd::Agent(..))), "reads wait too, at first");
    send(&mut chat, "", When::Next);
    chat.update(Msg::Owner(Message::Do("reads".into())), 0);
    assert!(hear(&mut chat, asks("d", "mcp__tau__read"), 0).cmds.iter().any(|cmd| matches!(cmd, Cmd::Agent(_, Command::Allow { call }) if call == "d")));
    assert!(!hear(&mut chat, asks("e", "edit"), 0).cmds.iter().any(|cmd| matches!(cmd, Cmd::Agent(..))), "edits still wait");
}

#[test]
fn out_of_manual_mode_every_call_is_allowed_at_once() {
    let mut chat = fresh();
    send(&mut chat, "write", When::Next);
    let asks = Heard::Asks { call: "c".into(), name: "bash".into(), input: "{}".into(), always: false };
    assert!(matches!(&hear(&mut chat, asks, 0).cmds[..], [Cmd::Agent(_, Command::Allow { .. })]));
}

#[test]
fn a_call_that_always_asks_waits_even_out_of_manual_mode() {
    let mut chat = fresh();
    send(&mut chat, "write", When::Next);
    let input = r#"{"front": "What is $x$?", "back": "A variable."}"#;
    let asks = Heard::Asks { call: "c".into(), name: "cards_add".into(), input: input.into(), always: true };
    assert!(hear(&mut chat, asks, 0).cmds.iter().all(|cmd| !matches!(cmd, Cmd::Agent(_, Command::Allow { .. }))));
    let added = send(&mut chat, "", When::Next);
    assert!(added.cmds.iter().any(|cmd| matches!(cmd, Cmd::Agent(_, Command::Allow { call }) if call == "c")));
}

#[test]
fn in_manual_mode_a_call_waits_for_enter_and_what_is_typed_refuses_it() {
    let mut chat = fresh();
    chat.update(Msg::Owner(Message::Do("mode manual".into())), 0);
    send(&mut chat, "go", When::Next);
    let asks = |call: &str| Heard::Asks { call: call.into(), name: "bash".into(), input: "{}".into(), always: false };
    hear(&mut chat, Heard::ToolCall { id: "a".into(), name: "bash".into(), summary: "rm -rf build".into() }, 0);
    let asked = hear(&mut chat, asks("a"), 0);
    assert!(!asked.cmds.iter().any(|cmd| matches!(cmd, Cmd::Agent(..))));
    let footer = format!("{:?}", view(&asked).ui);
    assert!(footer.contains("rm -rf build") && footer.contains(ASKING_PLACEHOLDER));
    let allowed = send(&mut chat, "", When::Next);
    assert!(allowed.cmds.iter().any(|cmd| matches!(cmd, Cmd::Agent(_, Command::Allow { call }) if call == "a")));
    hear(&mut chat, Heard::ToolCall { id: "b".into(), name: "edit".into(), summary: "a.rs".into() }, 0);
    let proposed = hear(&mut chat, Heard::Diff { id: "b".into(), diff: "@@ -1 +1 @@\n-old line\n+new line".into() }, 0);
    assert!(shown(&proposed).contains("new line"));
    hear(&mut chat, asks("b"), 0);
    let refused = send(&mut chat, "not that folder", When::Next);
    assert!(refused.cmds.iter().any(|cmd| matches!(cmd, Cmd::Agent(_, Command::Refuse { call, why }) if call == "b" && why.contains("not that folder"))));
    assert!(!refused.cmds.iter().any(|cmd| matches!(cmd, Cmd::Agent(_, Command::Steer(_)))));
    let undone = hear(&mut chat, Heard::ToolResult { id: "b".into(), output: "refused".into(), error: true }, 0);
    assert!(!shown(&undone).contains("new line"));
    hear(&mut chat, asks("c"), 0);
    assert!(model(&chat).save().unwrap_or_default().contains("\"mode\":\"manual\""));
    let left = chat.update(Msg::Key { field: Some(PROMPT.into()), key: Key::BackTab }, 0);
    assert!(left.cmds.iter().any(|cmd| matches!(cmd, Cmd::Agent(_, Command::Allow { call }) if call == "c")));
}

#[test]
fn a_tool_shows_its_clock_and_unfolds_when_pressed() {
    let mut chat = fresh();
    send(&mut chat, "go", When::Next);
    let call = hear(&mut chat, Heard::ToolCall { id: "t".into(), name: "bash".into(), summary: "seq 20".into() }, 1000);
    assert!(shown(&call).contains("Clock { since: 1000 }"));
    let output = (1..=20).map(|n| n.to_string()).collect::<Vec<_>>().join("\n");
    let result = hear(&mut chat, Heard::ToolResult { id: "t".into(), output, error: false }, 3500);
    assert!(shown(&result).contains("2.5s") && shown(&result).contains("12 more lines"));
    let open = chat.update(Msg::Pressed("toggle:1".into()), 4000);
    assert!(!shown(&open).contains("more lines"));
}

#[test]
fn a_bang_runs_a_command_and_the_model_hears_it_with_the_next_message() {
    let mut chat = fresh();
    let ran = send(&mut chat, "!ls -a", When::Next);
    assert!(ran.cmds.contains(&agent(Command::Shell("ls -a".into()))) && started(&ran).is_none());
    hear(&mut chat, Heard::ToolCall { id: "shell-1".into(), name: "bash".into(), summary: "ls -a".into() }, 0);
    let escaped = chat.update(Msg::Key { field: Some(PROMPT.into()), key: Key::Escape }, 0);
    assert_eq!(escaped.cmds, [agent(Command::Cancel)], "Esc stops it");
    let result = hear(&mut chat, Heard::ToolResult { id: "shell-1".into(), output: ".\n..".into(), error: false }, 0);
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
    assert!(tab(&mut chat).cmds.contains(&agent(Command::CompleteShell("ls Doc".into()))));
    let options = vec!["Documents/".to_string(), "Docs.txt".to_string()];
    let many = hear(&mut chat, Heard::ShellCompleted { line: "ls Doc".into(), from: 3, options }, 0);
    assert!(!many.cmds.iter().any(|c| matches!(c, Cmd::SetField { .. })), "nothing more in common than what's typed");
    assert!(format!("{:?}", view(&many).ui).contains("Docs.txt"));
    let first = tab(&mut chat);
    assert!(first.cmds.contains(&Cmd::SetField { id: PROMPT.into(), text: "!ls Documents/".into() }), "Tab again steps through them");
    assert!(tab(&mut chat).cmds.contains(&Cmd::SetField { id: PROMPT.into(), text: "!ls Docs.txt".into() }));
    assert!(tab(&mut chat).cmds.contains(&Cmd::SetField { id: PROMPT.into(), text: "!ls Documents/".into() }), "round again");
    let back = chat.update(Msg::Key { field: Some(PROMPT.into()), key: Key::BackTab }, 0);
    assert!(back.cmds.contains(&Cmd::SetField { id: PROMPT.into(), text: "!ls Docs.txt".into() }), "⇧Tab steps back");
    assert!(format!("{:?}", view(&back).ui).contains("Documents/"), "the list stays while stepping");
    type_in(&mut chat, "!ls Docu");
    assert!(!format!("{:?}", view(&type_in(&mut chat, "!ls Docu")).ui).contains("Docs.txt"), "typing clears the list");
    let one = hear(&mut chat, Heard::ShellCompleted { line: "ls Docu".into(), from: 3, options: vec!["Documents/".into()] }, 0);
    assert!(one.cmds.contains(&Cmd::SetField { id: PROMPT.into(), text: "!ls Documents/".into() }));
    let stale = hear(&mut chat, Heard::ShellCompleted { line: "ls Doc".into(), from: 3, options: vec!["Docs.txt".into()] }, 0);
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
    let mut chat = fresh();
    let opened = chat.update(Msg::Owner(Message::Do("jobs".into())), 0);
    assert!(opened.cmds.contains(&agent(Command::ListJobs)));
    let job = JobShown { id: 3, command: "sleep 100".into(), ended: None, secs: 4 };
    hear(&mut chat, Heard::JobList(vec![job.clone()]), 0);
    assert_eq!(model(&chat).job_list, Some(vec![job]));
    let shown = chat.update(Msg::Pressed("job-output:3".into()), 0);
    assert!(shown.cmds.contains(&agent(Command::JobOutput(3))));
    hear(&mut chat, Heard::JobOutput { id: 3, text: "tick".into() }, 0);
    assert_eq!(model(&chat).job_output, Some((3, "tick".into())));
    let killed = chat.update(Msg::Pressed("job-kill:3".into()), 0);
    assert!(killed.cmds.contains(&agent(Command::KillJob(3))));
    chat.update(Msg::Owner(Message::Do("jobs".into())), 0);
    assert_eq!(model(&chat).job_list, None, "the same again closes it");
}

#[test]
fn the_prompt_opens_to_edit_with_taus_own_written_first() {
    let mut chat = fresh();
    let asked = chat.update(Msg::Owner(Message::Do("prompt".into())), 0);
    assert!(asked.cmds.contains(&Cmd::Read(PROMPT_FILE.into())));
    let missing = chat.update(Msg::Read { path: PROMPT_FILE.into(), text: Err("no such file".into()) }, 0);
    assert!(missing.cmds.contains(&Cmd::Write { path: PROMPT_FILE.into(), text: TAU_PROMPT.into() }));
    let open = Cmd::Start { plugin: "editor".into(), props: json!({ "path": PROMPT_FILE, "show": true }) };
    assert!(chat.update(Msg::Wrote { path: PROMPT_FILE.into(), done: Ok(()) }, 0).cmds.contains(&open));
    let had = chat.update(Msg::Read { path: PROMPT_FILE.into(), text: Ok("You are terse.".into()) }, 0);
    assert!(had.cmds.contains(&open) && !had.cmds.iter().any(|cmd| matches!(cmd, Cmd::Write { .. })));
    assert!(instructions().starts_with(TAU_PROMPT));
}
