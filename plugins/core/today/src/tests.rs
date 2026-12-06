use serde_json::json;
use tau_protocol::{Cmd, Command, Flags, Grant, Heard, Msg, When};
use tau_sdk::App;

use super::*;

/// 2026-12-07, a Monday, at `hour` in UTC+01:00.
fn at(hour: i64) -> Msg {
    Msg::Clock { utc: 20_794 * DAY + hour * 3600 - 3600, offset: 60 }
}

fn started(set_up: bool) -> Today {
    let flags = Flags { saved: Some(json!({ "set_up": set_up }).to_string()), grants: Grant::all(), ..Flags::default() };
    Today::init(flags).0
}

fn read(today: &mut Today, text: Result<&str, &str>) -> Vec<Cmd> {
    today.update(Msg::Read { path: "~/.tau/today/2026-12-07.json".into(), text: text.map(Into::into).map_err(Into::into) }, 0)
}

fn asked(cmds: &[Cmd]) -> Option<String> {
    cmds.iter().find_map(|cmd| if let Cmd::Agent(PLANNER, Command::Run(prompt)) = cmd { Some(prompt.clone()) } else { None })
}

fn answer(today: &mut Today, said: &str) -> Vec<Cmd> {
    today.update(Msg::Agent(PLANNER, Heard::Text(said.into())), 0);
    today.update(Msg::Agent(PLANNER, Heard::Done { left: vec![] }), 0)
}

#[test]
fn it_plans_by_itself_only_once_the_user_has_had_it_plan() {
    let mut new = started(false);
    assert!(new.update(at(9), 0).contains(&Cmd::Read("~/.tau/today/2026-12-07.json".into())));
    assert!(asked(&read(&mut new, Err("No such file"))).is_none(), "not set up: it waits for the user");
    let planned = new.update(Msg::Pressed("plan".into()), 0);
    assert!(asked(&planned).unwrap().contains("Run: asked. Now: Mon 2026-12-07 09:00, UTC+01:00."));
    assert!(planned.contains(&Cmd::Save) && new.save().unwrap().contains("true"));
    let mut early = started(true);
    early.update(at(5), 0);
    assert!(asked(&read(&mut early, Err("No such file"))).is_none(), "before six");
    assert!(asked(&early.update(at(6), 0)).unwrap().contains("Run: morning."), "the morning's plan, by itself");
}

#[test]
fn the_planners_answer_is_the_plan_and_it_looks_again_later() {
    let mut today = started(true);
    today.update(at(8), 0);
    read(&mut today, Err("No such file"));
    today.update(Msg::Agent(PLANNER, Heard::ToolCall { id: "1".into(), name: "bash".into(), summary: "reading Mail".into() }), 0);
    assert_eq!(today.doing.as_deref(), Some("reading Mail"));
    let said = "```json\n{\"summary\": \"Busy\", \"fixed\": [{\"start\": \"10:00\", \"end\": \"10:30\", \"title\": \"Standup\"}], \"todos\": [{\"id\": \"anna\", \"title\": \"Reply to Anna\"}]}\n```";
    let written = answer(&mut today, said);
    assert!(written.iter().any(|cmd| matches!(cmd, Cmd::Write { path, text } if path == "~/.tau/today/2026-12-07.json" && text.contains("Reply to Anna"))));
    today.update(Msg::Pressed("toggle:anna".into()), 0);
    assert_eq!(today.plan.as_ref().unwrap().left(), 0);
    assert!(asked(&today.update(at(9), 0)).is_none(), "an hour on: not yet");
    let again = today.update(at(10), 0);
    assert!(asked(&again).unwrap().contains("Run: check.") && asked(&again).unwrap().contains("\"done\": true"));
    assert!(asked(&today.update(at(22), 0)).is_none(), "nor at night, still checking");
}

#[test]
fn what_is_typed_is_a_to_do_or_said_to_the_planner() {
    let mut today = started(true);
    today.update(at(22), 0);
    read(&mut today, Ok(r#"{"date": "2026-12-07", "checked": 1, "todos": []}"#));
    today.update(Msg::Entered { field: ADD.into(), text: "Buy milk".into(), when: When::Next }, 0);
    assert_eq!(today.plan.as_ref().unwrap().todos[0].title, "Buy milk");
    let told = today.update(Msg::Entered { field: ADD.into(), text: "I read mail in Gmail".into(), when: When::Now }, 0);
    assert!(asked(&told).unwrap().ends_with("The user says:\nI read mail in Gmail\n"));
}

#[test]
fn whats_next_is_in_the_status_and_about_to_start_is_a_notice() {
    let mut today = started(true);
    today.update(at(22), 0);
    let plan = r#"{"date": "2026-12-07", "checked": 1, "fixed": [{"start": "22:05", "end": "22:30", "title": "Call Mum"}]}"#;
    read(&mut today, Ok(plan));
    assert_eq!(today.presence().notice.as_deref(), Some("Call Mum in 5 min"));
}

#[test]
fn a_chat_adds_to_the_plan_of_today_or_another_day() {
    let called = Today::default().update(Msg::Call { tool: "add".into(), input: json!({ "title": "Dentist", "start": "15:00", "end": "15:30" }) }, 7);
    let Cmd::Start { plugin, props } = &called[0] else { panic!("{called:?}") };
    assert!(plugin == "today" && matches!(&called[1], Cmd::Answer(Ok(said)) if said.contains("the event \"Dentist\" in the plan today")));
    assert!(matches!(&Today::default().update(Msg::Call { tool: "add".into(), input: json!({ "title": "x", "start": "3pm" }) }, 0)[0], Cmd::Answer(Err(_))));
    let mut today = started(true);
    today.update(Msg::Props(props.clone()), 0);
    today.update(at(22), 0);
    let written = read(&mut today, Ok(r#"{"date": "2026-12-07", "checked": 1}"#));
    assert!(written.iter().any(|cmd| matches!(cmd, Cmd::Write { text, .. } if text.contains("Dentist"))), "once today's plan is read");
    assert!(today.plan.as_ref().unwrap().fixed[0].mine);
    let later = today.update(Msg::Props(json!({ "add": { "title": "Pay rent", "date": "2026-12-09" } })), 0);
    assert!(later.contains(&Cmd::Read("~/.tau/today/2026-12-09.json".into())));
    let wrote = today.update(Msg::Read { path: "~/.tau/today/2026-12-09.json".into(), text: Err("No such file".into()) }, 0);
    assert!(wrote.iter().any(|cmd| matches!(cmd, Cmd::Write { path, text } if path.ends_with("2026-12-09.json") && text.contains("Pay rent") && text.contains("\"mine\": true"))));
    let answer = plan::Answer { fixed: vec![plan::Fixed { title: "Standup".into(), start: Some("09:00".into()), ..plan::Fixed::default() }], ..plan::Answer::default() };
    today.plan.as_mut().unwrap().merge(answer, 2);
    let titles: Vec<&str> = today.plan.as_ref().unwrap().fixed.iter().map(|event| event.title.as_str()).collect();
    assert_eq!(titles, ["Standup", "Dentist"], "the user's own stays when the planner plans again");
}
