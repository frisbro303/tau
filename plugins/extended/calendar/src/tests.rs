use tau_protocol::{Effect, Event, Key, Message, Peer, Plugin};

use crate::Calendar;
use crate::ics::Status;
use crate::time::{DAY, days_from_civil};

const ROOT: &str = "/cal";

fn event(uid: &str, start: &str, end: &str, status: &str) -> String {
    format!("BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:{uid}\nSUMMARY:{uid}\nDTSTART:{start}\nDTEND:{end}\nSTATUS:{status}\nEND:VEVENT\nEND:VCALENDAR\n")
}

fn opened(files: &[(&str, String)]) -> Calendar {
    let mut calendar = Calendar::default();
    calendar.handle(Event::Opened { saved: None }, 0);
    let utc = (days_from_civil(2026, 12, 7) * DAY + 8 * 3600) as u64 * 1000;
    calendar.handle(Event::Clock { utc, offset: 60 }, 0);
    let listing = calendar.handle(Event::Recalled(Some(ROOT.into())), 0);
    assert!(listing.contains(&Effect::Watch(ROOT.into())));
    let names = files.iter().map(|(name, _)| name.to_string()).chain([".x.ics.tau-new".into(), "organizer.md".into()]).collect();
    let reads = calendar.handle(Event::Files { path: ROOT.into(), files: Ok(names) }, 0);
    assert_eq!(reads.iter().filter(|e| matches!(e, Effect::Read(_))).count(), files.len(), "only the calendar's .ics files are read");
    for (name, text) in files {
        calendar.handle(Event::Read { path: format!("{ROOT}/{name}"), text: Ok(text.clone()) }, 0);
    }
    calendar
}

fn presence(effects: &[Effect]) -> tau_protocol::Presence {
    effects
        .iter()
        .rev()
        .find_map(|e| match e {
            Effect::Send { to: Peer::Owner, body: Message::Presence(presence) } => Some(presence.clone()),
            _ => None,
        })
        .unwrap()
}

#[test]
fn the_next_event_is_in_the_status_bar_and_proposals_wait() {
    let mut calendar = opened(&[
        ("standup.ics", event("standup", "20261207T091000", "20261207T093000", "CONFIRMED")),
        ("dentist.ics", event("dentist", "20261208T100000", "20261208T103000", "TENTATIVE")),
    ]);
    let effects = calendar.handle(Event::Woke("tick".into()), 0);
    let soon = presence(&effects);
    assert_eq!(soon.notice.as_deref(), Some("standup in 10 min"));
    let effects = calendar.handle(Event::Woke("tick".into()), 15 * 60 * 1000);
    let presence = presence(&effects);
    assert_eq!(presence.notice.as_deref(), Some("1 proposed event"));
    assert!(format!("{:?}", presence.status).contains("Now: standup, till 09:30"));
}

#[test]
fn accepting_a_proposal_writes_its_file() {
    let mut calendar = opened(&[("dentist.ics", event("dentist", "20261208T100000", "20261208T103000", "TENTATIVE"))]);
    calendar.handle(Event::Key { field: None, key: Key::Char('n') }, 0);
    let effects = calendar.handle(Event::Key { field: None, key: Key::Char('y') }, 0);
    let written = effects.iter().find_map(|e| match e {
        Effect::Write { path, text } => Some((path.clone(), text.clone())),
        _ => None,
    });
    let (path, text) = written.expect("the file is written");
    assert_eq!(path, "/cal/dentist.ics");
    assert!(text.contains("STATUS:CONFIRMED") && !text.contains("TENTATIVE"));
    assert!(calendar.events.iter().all(|e| e.status == Status::Confirmed));
}

#[test]
fn removing_an_accepted_event_asks_twice() {
    let mut calendar = opened(&[("lunch.ics", event("lunch", "20261207T120000", "20261207T130000", "CONFIRMED"))]);
    calendar.handle(Event::Key { field: None, key: Key::Char('j') }, 0);
    let first = calendar.handle(Event::Key { field: None, key: Key::Char('x') }, 0);
    assert!(!first.iter().any(|e| matches!(e, Effect::Write { .. })));
    let second = calendar.handle(Event::Key { field: None, key: Key::Char('x') }, 0);
    assert!(second.iter().any(|e| matches!(e, Effect::Write { text, .. } if text.contains("STATUS:CANCELLED"))));
    assert!(calendar.occurrences(0, 100_000).is_empty(), "cancelled events are hidden");
}

#[test]
fn organizing_starts_a_chat_told_of_the_calendar() {
    let mut calendar = opened(&[("lunch.ics", event("lunch", "20261207T120000", "20261207T130000", "CONFIRMED"))]);
    let started = calendar.handle(Event::Key { field: None, key: Key::Char('o') }, 0);
    assert!(started.iter().any(|e| matches!(e, Effect::Start(_))));
    let effects = calendar.handle(Event::Started(7), 0);
    let sent: Vec<&Message> = effects
        .iter()
        .filter_map(|e| match e {
            Effect::Send { to: Peer::Child(7), body } => Some(body),
            _ => None,
        })
        .collect();
    assert!(effects.iter().any(|e| matches!(e, Effect::Present(7))));
    let context = sent.iter().position(|m| matches!(m, Message::Context { text, .. } if text.contains("lunch") && text.contains("UTC+1:00")));
    let asked = sent.iter().position(|m| matches!(m, Message::Text(said) if said == crate::ORGANIZE));
    assert!(context.is_some() && asked.is_some() && context < asked, "{sent:?}");
}
