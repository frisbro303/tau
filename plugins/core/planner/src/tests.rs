use serde_json::json;
use tau_protocol::{Cmd, Command, Flags, Grant, Heard, Key, Msg};
use tau_sdk::App;

use super::*;

/// 2026-12-07, a Monday.
const MONDAY: i64 = 20_794;

/// That Monday at `hour`, in UTC+01:00.
fn at(hour: i64) -> Msg {
    Msg::Clock { utc: MONDAY * DAY + hour * 3600 - 3600, offset: 60 }
}

fn started() -> Today {
    Today::init(Flags { grants: Grant::all(), ..Flags::default() }).0
}

fn path(day: i64) -> String {
    format!("~/.tau/planner/{}.json", iso(day))
}

/// Day `day`'s plan read: `text`, or none.
fn read(today: &mut Today, day: i64, text: Option<&str>) -> Vec<Cmd> {
    match text {
        Some(text) => today.update(Msg::Read { path: path(day), text: Ok(text.into()) }, 0),
        None => {
            today.update(Msg::Read { path: path(day), text: Err("No such file".into()) }, 0);
            today.update(Msg::Read { path: format!("~/.tau/today/{}.json", iso(day)), text: Err("No such file".into()) }, 0)
        }
    }
}

/// The week's plans read, none there: what comes of the last.
fn read_week(today: &mut Today) -> Vec<Cmd> {
    (MONDAY - BACK..MONDAY + AHEAD).map(|day| read(today, day, None)).last().unwrap()
}

fn asked(cmds: &[Cmd]) -> Option<String> {
    cmds.iter().find_map(|cmd| if let Cmd::Agent(PLANNER, Command::Run(prompt)) = cmd { Some(prompt.clone()) } else { None })
}

fn answer(today: &mut Today, said: &str) -> Vec<Cmd> {
    today.update(Msg::Agent(PLANNER, Heard::Text(said.into())), 0);
    today.update(Msg::Agent(PLANNER, Heard::Done { left: vec![] }), 0)
}

fn written(cmds: &[Cmd], day: i64) -> Option<String> {
    cmds.iter().find_map(|cmd| if let Cmd::Write { path: to, text } = cmd { (*to == path(day)).then(|| text.clone()) } else { None })
}

#[test]
fn it_plans_the_week_by_itself_from_six_in_the_morning() {
    let mut early = started();
    let reading = early.update(at(5), 0);
    assert!((MONDAY..MONDAY + AHEAD).all(|day| reading.contains(&Cmd::Read(path(day)))), "today and the six days after");
    assert!(asked(&read_week(&mut early)).is_none(), "before six");
    let morning = asked(&early.update(at(6), 0)).unwrap();
    assert!(morning.contains("Run: morning. Now: Mon 2026-12-07 06:00, UTC+01:00.") && morning.contains("\"date\": \"2026-12-13\""));
    let mut late = started();
    late.update(at(14), 0);
    assert!(asked(&read_week(&mut late)).unwrap().contains("Run: morning."), "started later in the day, at once");
}

#[test]
fn the_planners_answer_is_each_days_plan_and_it_looks_again_later() {
    let mut today = started();
    today.update(at(8), 0);
    read_week(&mut today);
    let said = r#"```json
{"summary": "Busy", "days": [
  {"date": "2026-12-07", "fixed": [{"start": "10:00", "end": "10:30", "title": "Standup"}], "todos": [{"id": "anna", "title": "Reply to Anna"}]},
  {"date": "2026-12-09", "fixed": [{"start": "15:00", "title": "Dentist"}]},
  {"date": "2027-01-01", "todos": [{"title": "Too far ahead"}]}
]}
```"#;
    let wrote = answer(&mut today, said);
    assert!(written(&wrote, MONDAY).unwrap().contains("Reply to Anna") && written(&wrote, MONDAY).unwrap().contains("\"summary\": \"Busy\""));
    assert!(written(&wrote, MONDAY + 2).unwrap().contains("Dentist"));
    assert!(!wrote.iter().any(|cmd| matches!(cmd, Cmd::Write { text, .. } if text.contains("Too far"))), "only the week it plans");
    today.update(Msg::Pressed("toggle:anna".into()), 0);
    assert_eq!(today.plans[&MONDAY].left(), 0);
    assert!(asked(&today.update(at(9), 0)).is_none(), "an hour on: not yet");
    let again = asked(&today.update(at(10), 0)).unwrap();
    assert!(again.contains("Run: check.") && again.contains("\"done\": true"));
    assert!(asked(&today.update(at(22), 0)).is_none(), "nor at night");
}

#[test]
fn the_user_goes_from_day_to_day() {
    let mut today = started();
    today.update(at(22), 0);
    read_week(&mut today);
    today.update(Msg::Key { field: None, key: Key::Right }, 0);
    assert_eq!(today.showing(), Some(MONDAY + 1));
    assert!(format!("{:?}", today.head()).contains("Tomorrow"));
    let mut back = vec![];
    for _ in 0..BACK + 1 {
        back = today.update(Msg::Pressed("earlier".into()), 0);
    }
    assert!(back.contains(&Cmd::Read(path(MONDAY - BACK - 1))), "the day before the one shown, read");
    today.update(Msg::Pressed("today".into()), 0);
    today.update(Msg::Pressed("earlier".into()), 0);
    today.plans.insert(MONDAY - 1, serde_json::from_str(r#"{"date": "2026-12-06", "fixed": [{"start": "09:00", "title": "Brunch"}]}"#).unwrap());
    assert!(format!("{:?}", today.fixed()).contains("Brunch"));
    today.update(Msg::Key { field: None, key: Key::Char('t') }, 0);
    assert_eq!((today.shown, today.showing()), (None, Some(MONDAY)));
}

#[test]
fn the_keyboard_goes_through_the_todos_and_checks_them_off() {
    let mut today = started();
    today.update(at(22), 0);
    read(&mut today, MONDAY, Some(r#"{"date": "2026-12-07", "todos": [{"id": "a", "title": "A"}, {"id": "b", "title": "B"}, {"id": "c", "title": "C"}]}"#));
    let key = |today: &mut Today, key| today.update(Msg::Key { field: None, key }, 0);
    key(&mut today, Key::Up);
    assert_eq!(today.picked.as_deref(), Some("c"), "from none, up picks the last");
    key(&mut today, Key::Char('g'));
    key(&mut today, Key::Char('k'));
    assert_eq!(today.picked.as_deref(), Some("a"), "held at the top");
    key(&mut today, Key::Down);
    let wrote = key(&mut today, Key::Char(' '));
    assert!(written(&wrote, MONDAY).is_some() && today.plans[&MONDAY].todos[1].done);
    key(&mut today, Key::Enter);
    assert!(!today.plans[&MONDAY].todos[1].done, "and back");
    key(&mut today, Key::Escape);
    assert!(key(&mut today, Key::Enter).is_empty() && today.picked.is_none());
    key(&mut today, Key::Char('j'));
    key(&mut today, Key::Right);
    assert!(today.picked.is_none(), "another day, nothing picked");
}

#[test]
fn what_a_chat_tells_the_planner_has_it_plan_again() {
    let called = Today::default().update(Msg::Call { tool: "tell".into(), input: json!({ "said": "I read mail in Gmail" }) }, 3);
    let Cmd::Start { props, .. } = &called[0] else { panic!("{called:?}") };
    let mut today = started();
    today.update(at(22), 0);
    assert!(asked(&read_week(&mut today)).is_some(), "the day's first plan");
    answer(&mut today, "```json\n{}\n```");
    let told = today.update(Msg::Props(props.clone()), 0);
    assert!(asked(&told).unwrap().ends_with("The user says:\nI read mail in Gmail\n"));
}

#[test]
fn whats_next_is_in_the_status_and_about_to_start_is_a_notice() {
    let mut today = started();
    today.update(at(22), 0);
    read(&mut today, MONDAY, Some(r#"{"date": "2026-12-07", "fixed": [{"start": "22:05", "end": "22:30", "title": "Call Mum"}]}"#));
    assert_eq!(today.presence().notice.as_deref(), Some("Call Mum in 5 min"));
}

#[test]
fn a_chat_adds_to_the_plan_of_today_or_another_day() {
    let called = Today::default().update(Msg::Call { tool: "add".into(), input: json!({ "title": "Dentist", "start": "15:00", "end": "15:30" }) }, 7);
    let Cmd::Start { plugin, props } = &called[0] else { panic!("{called:?}") };
    assert!(plugin == "planner" && matches!(&called[1], Cmd::Answer(Ok(said)) if said.contains("the event \"Dentist\" in the plan today")));
    assert!(matches!(&Today::default().update(Msg::Call { tool: "add".into(), input: json!({ "title": "x", "start": "3pm" }) }, 0)[0], Cmd::Answer(Err(_))));
    let mut today = started();
    today.update(Msg::Props(props.clone()), 0);
    today.update(at(22), 0);
    let wrote = read(&mut today, MONDAY, None);
    assert!(written(&wrote, MONDAY).unwrap().contains("Dentist"), "once today's plan is read");
    assert!(today.plans[&MONDAY].fixed[0].mine);
    let later = today.update(Msg::Props(json!({ "add": { "title": "Pay rent", "date": "2027-01-20" } })), 0);
    assert!(later.contains(&Cmd::Read("~/.tau/planner/2027-01-20.json".into())));
    let older = today.update(Msg::Read { path: "~/.tau/planner/2027-01-20.json".into(), text: Err("No such file".into()) }, 0);
    assert!(older.contains(&Cmd::Read("~/.tau/today/2027-01-20.json".into())), "not moved yet: read where it was");
    let wrote = today.update(Msg::Read { path: "~/.tau/today/2027-01-20.json".into(), text: Err("No such file".into()) }, 0);
    assert!(wrote.iter().any(|cmd| matches!(cmd, Cmd::Write { path, text } if path.ends_with("2027-01-20.json") && text.contains("Pay rent") && text.contains("\"mine\": true"))));
    let planned = plan::Day { fixed: vec![plan::Fixed { title: "Standup".into(), start: Some("09:00".into()), ..plan::Fixed::default() }], ..plan::Day::default() };
    today.plans.get_mut(&MONDAY).unwrap().merge(planned, 2);
    let titles: Vec<&str> = today.plans[&MONDAY].fixed.iter().map(|event| event.title.as_str()).collect();
    assert_eq!(titles, ["Standup", "Dentist"], "the user's own stays when the planner plans again");
    assert_eq!(day_of("2026-12-07"), Some(MONDAY));
}

#[test]
fn a_chat_moves_something_to_another_day_or_takes_it_off() {
    let called = Today::default().update(Msg::Call { tool: "move".into(), input: json!({ "title": "transcripts", "to": "2026-12-09" }) }, 1);
    let Cmd::Start { props, .. } = &called[0] else { panic!("{called:?}") };
    assert!(matches!(&Today::default().update(Msg::Call { tool: "move".into(), input: json!({ "title": "x", "to": "Tuesday" }) }, 0)[0], Cmd::Answer(Err(_))));
    let mut today = started();
    today.update(at(22), 0);
    read_week(&mut today);
    today.update(Msg::Props(json!({ "add": { "title": "Send my transcripts to MIT", "why": "Grad application" } })), 0);
    today.update(Msg::Props(json!({ "add": { "title": "Message Maja" } })), 0);
    let wrote = today.update(Msg::Props(props.clone()), 0);
    assert!(!written(&wrote, MONDAY).unwrap().contains("MIT"));
    assert!(written(&wrote, MONDAY + 2).unwrap().contains("Grad application"));
    let gone = today.update(Msg::Props(json!({ "move": { "title": "message maja" } })), 0);
    assert!(!written(&gone, MONDAY).unwrap().contains("Maja") && !gone.iter().any(|cmd| matches!(cmd, Cmd::Write { path: to, .. } if *to != path(MONDAY))));
    today.update(Msg::Props(json!({ "move": { "title": "Dentist" } })), 0);
    assert!(today.failed.as_deref().is_some_and(|why| why.contains("Dentist")));
    assert!(today.told.iter().any(|said| said.contains("moved \"Send my transcripts to MIT\" from 2026-12-07 to 2026-12-09")));
}

#[test]
fn events_are_kept_in_utc_and_shown_in_the_computers_zone() {
    let mut today = started();
    today.update(Msg::Zone(Some("America/New_York".into())), 0);
    today.update(Msg::Clock { utc: MONDAY * DAY + 13 * 3600, offset: -300 }, 0);
    read_week(&mut today);
    let dinner = json!({ "title": "Dinner at ARO", "kind": "fixed", "start": "2026-12-08T19:00+01:00", "end": "2026-12-08T22:00+01:00" });
    let wrote = today.update(Msg::Props(json!({ "add": dinner })), 0);
    let kept = written(&wrote, MONDAY + 1).unwrap();
    assert!(kept.contains("\"start\": \"2026-12-08T18:00:00Z\"") && kept.contains("\"end\": \"2026-12-08T21:00:00Z\""), "{kept}");
    today.shown = Some(MONDAY + 1);
    assert!(format!("{:?}", today.fixed()).contains("13:00–16:00"), "in New York");
    today.update(Msg::Zone(Some("Europe/Copenhagen".into())), 0);
    assert!(format!("{:?}", today.fixed()).contains("19:00–22:00"), "in Copenhagen, the computer's zone changed");
    let late = json!({ "title": "Late call", "kind": "fixed", "date": "2026-12-08", "start": "23:30" });
    let wrote = today.update(Msg::Props(json!({ "add": late })), 0);
    assert!(written(&wrote, MONDAY + 1).unwrap().contains("2026-12-08T22:30:00Z"), "HH:MM is the computer's zone");
    today.update(Msg::Zone(Some("America/New_York".into())), 0);
    assert!(format!("{:?}", today.fixed()).contains("17:30"));
    let old = read(&mut today, MONDAY + 7, Some(r#"{"date": "2026-12-14", "fixed": [{"start": "09:00", "end": "10:00", "title": "Old"}]}"#));
    assert!(written(&old, MONDAY + 7).unwrap().contains("2026-12-14T14:00:00Z"), "a plan from before, in the computer's zone");
}

#[test]
fn whats_not_done_is_brought_on_to_today_before_the_morning_plan() {
    let mut today = started();
    today.update(at(8), 0);
    read(&mut today, MONDAY - 3, Some(r#"{"date": "2026-12-04", "todos": [{"id": "rent", "title": "Pay rent"}]}"#));
    read(&mut today, MONDAY - 1, Some(r#"{"date": "2026-12-06", "todos": [{"id": "anna", "title": "Reply to Anna", "at": "10:00"}, {"id": "bank", "title": "Call the bank", "done": true}]}"#));
    for day in (MONDAY - BACK..MONDAY - 3).chain([MONDAY - 2]) {
        read(&mut today, day, None);
    }
    let mut wrote = read(&mut today, MONDAY, Some(r#"{"date": "2026-12-07", "todos": [{"id": "form", "title": "Send the form"}]}"#));
    assert!(asked(&wrote).is_none(), "not before the week's read");
    for day in MONDAY + 1..MONDAY + AHEAD {
        wrote.extend(read(&mut today, day, None));
    }
    let morning = asked(&wrote).unwrap();
    assert!(morning.contains("Pay rent") && morning.contains("\"since\": \"2026-12-04\""), "{morning}");
    let titles: Vec<&str> = today.plans[&MONDAY].todos.iter().map(|todo| todo.title.as_str()).collect();
    assert_eq!(titles, ["Pay rent", "Reply to Anna", "Send the form"]);
    assert!(today.plans[&MONDAY].todos[1].mine && today.plans[&MONDAY].todos[1].at.is_none());
    assert!(written(&wrote, MONDAY - 1).unwrap().contains("Call the bank") && !written(&wrote, MONDAY - 1).unwrap().contains("Anna"), "what was done stays on its day");
    answer(&mut today, r#"```json
{"days": [{"date": "2026-12-07", "todos": [{"id": "form", "title": "Send the form"}]}]}
```"#);
    assert_eq!(today.plans[&MONDAY].left(), 3, "planning again keeps them");
    assert!(format!("{:?}", today.todos()).contains("since Fri 4 Dec"));
}

#[test]
fn the_planner_only_reads_and_writes_its_notes() {
    let asks = |name: &str, input: serde_json::Value| allowed(name, &input.to_string());
    for name in ["mail", "calendar", "WebSearch", "WebFetch"] {
        assert!(asks(name, json!({})).is_ok());
    }
    assert!(asks("read", json!({ "path": "~/.tau/planner/notes.md" })).is_ok());
    assert!(asks("read", json!({ "path": "/Users/someone/.tau/today/2026-12-07.json" })).is_ok());
    assert!(asks("read", json!({ "path": "~/.ssh/id_ed25519" })).is_err());
    assert!(asks("read", json!({ "path": "~/.tau/planner/../../.ssh/id_ed25519" })).is_err());
    assert!(asks("write", json!({ "path": "~/.tau/planner/notes.md" })).is_ok());
    assert!(asks("edit", json!({ "path": "/Users/someone/.tau/planner/notes.md" })).is_ok());
    assert!(asks("write", json!({ "path": "~/.tau/planner/2026-12-07.json" })).is_err());
    assert!(asks("write", json!({ "path": "~/.zshrc" })).is_err());
    assert!(asks("bash", json!({ "command": "ls" })).is_err());
}
