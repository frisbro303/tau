use super::lists::matching;
use super::view::waiting_said;
use super::*;
use tau_protocol::Action;
use tau_protocol::{Listed, Node, text};

fn open(id: &str, description: &str) -> Open {
    Open { id: id.into(), description: description.into(), plugin: "chat".into(), ..Open::default() }
}

/// A manager with sessions `a`, `b`, …: its own, as tau has them, the last shown.
fn with(descriptions: &[&str]) -> Manager {
    let mut m = Manager::default();
    for _ in descriptions {
        m.declare("chat", None, Value::Null);
    }
    let open = descriptions.iter().enumerate().map(|(ix, d)| open(&format!("s{}", ix + 1), d)).collect();
    m.update(Msg::Open(open), 0);
    m
}

fn shown(m: &Manager) -> Option<String> {
    crate::tree::view::shown_child(&m.view().ui?)
}

fn listing(m: &Manager) -> bool {
    fn floats(node: &Node) -> bool {
        matches!(node, Node::Div(div) if div.style.floats() || div.children.iter().any(floats))
    }
    m.view().ui.as_ref().is_some_and(floats)
}

fn declared(m: &Manager) -> Vec<String> {
    m.view().children.into_iter().map(|child| child.id).collect()
}

fn key(m: &mut Manager, keys: &str) -> Vec<Cmd> {
    m.update(Msg::Key { field: None, key: Key::Shortcut(keys.into()) }, 0)
}

fn press(m: &mut Manager, key: Key) -> Vec<Cmd> {
    m.update(Msg::Key { field: None, key }, 0)
}

#[test]
fn a_session_asked_for_opens_beside_the_one_shown() {
    let mut m = with(&["a"]);
    m.update(Msg::Start { plugin: "editor".into(), props: json!({ "path": "/a.typ" }), show: false }, 0);
    let started = m.view().children.into_iter().find(|child| child.plugin == "editor").unwrap();
    assert_eq!(started.props, json!({ "path": "/a.typ" }));
    assert_eq!((shown(&m), m.order.clone()), (Some("s1".into()), vec!["s1".to_string(), started.id]));
}

#[test]
fn a_session_asked_to_be_shown_is_gone_to_and_one_open_on_the_same_is_not_made_again() {
    let mut m = with(&["a"]);
    m.update(Msg::Start { plugin: "editor".into(), props: json!({ "path": "/a.rs" }), show: true }, 0);
    let editor = shown(&m).unwrap();
    assert_ne!(editor, "s1");
    assert_eq!(m.view().children.iter().find(|child| child.id == editor).unwrap().props, json!({ "path": "/a.rs" }));
    m.update(Msg::Child { id: editor.clone(), body: Message::Close }, 0);
    m.update(Msg::Start { plugin: "editor".into(), props: json!({ "path": "/b.rs" }), show: false }, 0);
    m.update(Msg::Start { plugin: "editor".into(), props: json!({ "path": "/b.rs" }), show: true }, 0);
    let editors = m.view().children.iter().filter(|child| child.plugin == "editor").count();
    assert_eq!(editors, 1, "the closed one is gone, and /b.rs is opened once");
}

#[test]
fn going_to_a_place_in_a_file_already_open_tells_its_session_where() {
    let mut m = with(&["a"]);
    m.update(Msg::Start { plugin: "editor".into(), props: json!({ "path": "/a.rs" }), show: true }, 0);
    let editor = shown(&m).unwrap();
    let at = json!({ "path": "/a.rs", "at": { "line": 3, "character": 4, "n": 1 } });
    m.update(Msg::Start { plugin: "editor".into(), props: at, show: true }, 0);
    let editors: Vec<_> = m.view().children.into_iter().filter(|child| child.plugin == "editor").collect();
    assert_eq!(editors.len(), 1);
    assert_eq!((editors[0].id.clone(), editors[0].props["at"]["line"].clone()), (editor, json!(3)));
}

#[test]
fn it_starts_with_what_was_open_when_tau_relaunched_or_a_chat() {
    let (m, cmds) = Manager::init(Started::default());
    assert_eq!(m.view().children[0].plugin, "chat");
    assert_eq!(cmds, [Cmd::Manage(Request::Entries)]);
    let (m, _) = Manager::init(Started { props: json!({ "reopen": [7, 3] }), ..Started::default() });
    let saved: Vec<Option<u64>> = m.view().children.iter().map(|child| child.session).collect();
    assert_eq!(saved, [Some(3), Some(7)]);
    let first = m.view().children.into_iter().find(|child| child.session == Some(7)).unwrap();
    assert_eq!(shown(&m), Some(first.id), "the first shown");
}

#[test]
fn a_session_closes_by_message() {
    let mut m = with(&["a", "b"]);
    m.update(Msg::Child { id: "s2".into(), body: Message::Close }, 0);
    assert_eq!(declared(&m), ["s1"]);
    assert_eq!(shown(&m).as_deref(), Some("s1"));
    m.update(Msg::Child { id: "s1".into(), body: Message::Close }, 0);
    assert_eq!(m.view().children.len(), 1, "the last closed, a new chat");
    assert_eq!(m.view().children[0].plugin, "chat");
}

#[test]
fn sessions_are_found_by_their_descriptions_the_closest_first() {
    let all = ["Fix the build", "Buffers in tau", "bundle the app"];
    assert_eq!(matching(&all, ""), [0, 1, 2]);
    assert_eq!(matching(&all, "BU"), [0, 1, 2]);
    assert_eq!(matching(&all, "buf"), [1], "Buffers");
    assert_eq!(matching(&all, "bde"), [2], "letters in order");
    assert_eq!(matching(&all, "tau"), [1]);
    assert!(matching(&all, "zzz").is_empty());
}

#[test]
fn the_commands_are_the_shown_sessions_then_the_plugins_then_taus_own() {
    let mut m = with(&["a", "b"]);
    let action = |id: &str, name: &str| Action { id: id.into(), name: name.into(), about: String::new() };
    let presence = |actions| Some(Presence { actions, ..Presence::default() });
    let a = Open { presence: presence(vec![action("x", "Not this one's")]), ..open("s1", "a") };
    let b = Open { presence: presence(vec![action("new", "New course"), action("pick", "Change folder")]), ..open("s2", "b") };
    m.update(Msg::Open(vec![a, b]), 0);
    assert_eq!(key(&mut m, "cmd-shift-p"), [Cmd::Manage(Request::Entries)]);
    m.update(Msg::Entries(vec![offered("chat", "new", "New chat", None)]), 0);
    let names: Vec<String> = m.rows().into_iter().map(|row| row.description).collect();
    assert_eq!(names[..3], ["New course", "Change folder", "New chat"]);
    assert!(!names.contains(&"Not this one's".to_string()));
    let count = m.rows().len();
    press(&mut m, Key::Tab);
    assert_eq!(m.list.as_ref().unwrap().picked, 1);
    for _ in 1..count {
        press(&mut m, Key::Tab);
    }
    assert_eq!(m.list.as_ref().unwrap().picked, 0, "round again");
    press(&mut m, Key::BackTab);
    assert_eq!(m.list.as_ref().unwrap().picked, count - 1, "and back");
    m.update(Msg::Typed { field: "command".into(), text: "folder".into() }, 0);
    let cmds = press(&mut m, Key::Enter);
    assert_eq!(cmds, [Cmd::Send { to: To::Child("s2".into()), body: Message::Do("pick".into()) }]);
    assert!(m.list.is_none());
    key(&mut m, "cmd-shift-p");
    m.update(Msg::Typed { field: "command".into(), text: "relaunch".into() }, 0);
    assert!(press(&mut m, Key::Enter).iter().any(|cmd| matches!(cmd, Cmd::Manage(Request::Restart(_)))));
}

#[test]
fn whats_waiting_is_named_or_counted() {
    let mut m = with(&["Fix the build", "Seminal diffusion model papers", "Tutor", &"é".repeat(41)]);
    m.open[0].waiting = true;
    assert_eq!(m.waiting_for("s1").as_deref(), Some("Fix the build waiting"));
    m.open[1].waiting = true;
    assert_eq!(m.waiting_for("s2").as_deref(), Some("Seminal diffusion model… waiting"));
    m.open[3].waiting = true;
    assert_eq!(m.waiting_for("s4"), Some(format!("{}… waiting", "é".repeat(24))));
    assert_eq!(waiting_said(&[]), None);
    assert_eq!(waiting_said(&["a".into(), "b".into()]).as_deref(), Some("2 waiting"));
}

#[test]
fn a_session_says_what_waits_in_it_and_its_status_for_the_bar() {
    let mut m = with(&["Chat", "Tutor"]);
    m.show("s1");
    let status = text("opus").into();
    let chat = Open { presence: Some(Presence { status: Some(status), ..Presence::default() }), ..open("s1", "Chat") };
    let tutor = Open { presence: Some(Presence { notice: Some("The outline to accept".into()), ..Presence::default() }), ..open("s2", "Tutor") };
    m.update(Msg::Open(vec![chat.clone(), tutor]), 0);
    let said = format!("{:?}", m.view().ui);
    assert!(said.contains("opus") && said.contains("Tutor: The outline to accept"), "{said}");
    m.update(Msg::Pressed("waiting".into()), 0);
    assert_eq!(shown(&m).as_deref(), Some("s2"));
    let said = format!("{:?}", m.view().ui);
    assert!(!said.contains("opus") && !said.contains("outline"), "its own isn't told it, and the chat's status is the chat's: {said}");
    m.update(Msg::Open(vec![chat, open("s2", "Tutor")]), 0);
    assert!(!m.waits("s2"));
}

#[test]
fn switching_goes_back_to_the_one_before_and_the_order_follows() {
    let mut m = with(&["a", "b", "c"]);
    assert_eq!(m.order, ["s3", "s2", "s1"]);
    key(&mut m, "ctrl-tab");
    press(&mut m, Key::LetGo);
    assert_eq!(shown(&m).as_deref(), Some("s2"));
    assert_eq!(m.order, ["s2", "s3", "s1"]);
}

#[test]
fn switching_can_go_to_a_session_still_loading() {
    let mut m = with(&["a", "b"]);
    m.update(Msg::Start { plugin: "tutor".into(), props: Value::Null, show: false }, 0);
    let loading = m.order[1].clone();
    assert_eq!(m.order.len(), 3);
    key(&mut m, "ctrl-tab");
    assert_eq!(m.rows().len(), 3, "the one loading is listed");
    assert_eq!(m.rows()[1].description, "Tutor");
    press(&mut m, Key::LetGo);
    assert_eq!(m.order[0], loading);
    key(&mut m, "ctrl-tab");
    key(&mut m, "ctrl-tab");
    press(&mut m, Key::LetGo);
    assert_eq!(m.order[0], "s1", "the last of three, picked");
}

#[test]
fn found_and_taken_and_a_blank_one_gives_way() {
    let mut m = with(&["New session"]);
    m.open[0].blank = true;
    let cmds = key(&mut m, "cmd-p");
    assert_eq!(cmds, [Cmd::Manage(Request::Sessions)]);
    assert!(listing(&m));
    let saved = Listed { target: Target::Saved(7), plugin: "chat".into(), description: "Fix the build".into(), about: "1h ago".into() };
    m.update(Msg::Sessions(vec![saved]), 0);
    m.update(Msg::Typed { field: "find".into(), text: "fix".into() }, 0);
    press(&mut m, Key::Enter);
    let children = m.view().children;
    assert_eq!(children.len(), 1, "the blank one gave way");
    assert_eq!((children[0].session, shown(&m)), (Some(7), Some(children[0].id.clone())));
    m.update(Msg::Open(vec![Open { session: Some(7), ..open(&children[0].id, "Fix the build") }]), 0);
    m.go(Target::Saved(7));
    assert_eq!(m.view().children.len(), 1, "open already: gone to");
}

#[test]
fn the_finder_lists_only_sessions_the_last_ten_used() {
    let mut m = with(&["a", "b"]);
    key(&mut m, "cmd-p");
    let saved = (1..=20).map(|n| Listed { target: Target::Saved(n), plugin: "chat".into(), description: format!("saved {n}"), about: String::new() });
    m.update(Msg::Sessions(saved.collect()), 0);
    let names: Vec<String> = m.rows().into_iter().map(|row| row.description).collect();
    assert_eq!(names, ["a", "b", "saved 1", "saved 2", "saved 3", "saved 4", "saved 5", "saved 6", "saved 7", "saved 8"]);
    m.update(Msg::Typed { field: "find".into(), text: "relaunch".into() }, 0);
    assert!(m.rows().is_empty(), "no commands among the sessions");
    m.update(Msg::Typed { field: "find".into(), text: "saved 19".into() }, 0);
    assert_eq!(m.rows().len(), 1, "an older one, found by name");
}

#[test]
fn it_relaunches_once_nothing_is_working_or_when_asked_again() {
    let mut m = with(&["a", "b"]);
    m.update(Msg::Open(vec![open("s1", "a"), Open { busy: true, working: true, ..open("s2", "b") }]), 0);
    let relaunch = |m: &mut Manager| {
        let mut out = vec![];
        m.relaunch(&mut out);
        out
    };
    let relaunched = |cmds: &[Cmd]| cmds.iter().find_map(|cmd| if let Cmd::Manage(Request::Restart(open)) = cmd { Some(open.clone()) } else { None });
    let cmds = relaunch(&mut m);
    assert_eq!(relaunched(&cmds), None);
    assert!(matches!(&cmds[0], Cmd::Send { to: To::Child(to), body: Message::Text(said) } if to == "s2" && said.contains("(b)")));
    let cmds = m.update(Msg::Open(vec![open("s1", "a"), open("s2", "b")]), 0);
    assert_eq!(relaunched(&cmds), Some(vec!["s2".into(), "s1".into()]), "the one shown first");
    m.update(Msg::Open(vec![open("s1", "a"), Open { busy: true, working: true, ..open("s2", "b") }]), 0);
    relaunch(&mut m);
    assert!(relaunched(&relaunch(&mut m)).is_some(), "asked again: now");
}

#[test]
fn a_relaunch_asked_from_outside_always_waits_for_the_work() {
    let mut m = with(&["a", "b"]);
    m.update(Msg::Open(vec![open("s1", "a"), Open { busy: true, working: true, ..open("s2", "b") }]), 0);
    let restarts = |cmds: &[Cmd]| cmds.iter().any(|cmd| matches!(cmd, Cmd::Manage(Request::Restart(_))));
    assert!(!restarts(&m.update(Msg::Pressed("relaunch".into()), 0)));
    assert!(!restarts(&m.update(Msg::Pressed("relaunch".into()), 0)), "asked again from outside, it still waits");
    assert!(restarts(&m.update(Msg::Open(vec![open("s1", "a"), open("s2", "b")]), 0)));
}

fn offered(plugin: &str, id: &str, name: &str, keys: Option<&str>) -> Offered {
    Offered {
        plugin: plugin.into(),
        id: id.into(),
        name: name.into(),
        about: String::new(),
        keys: keys.map(Into::into),
        one: false,
        saved: None,
        background: false,
        passing: false,
    }
}

#[test]
fn a_plugins_command_starts_it_or_goes_to_its_one_session() {
    let mut m = with(&["a"]);
    let tutor = Offered { one: true, saved: Some(9), ..offered("tutor", "tutor", "Tutor", Some("cmd-l")) };
    m.update(Msg::Entries(vec![offered("chat", "new", "New chat", None), tutor]), 0);
    key(&mut m, "cmd-p");
    let names: Vec<String> = m.rows().into_iter().map(|row| row.description).collect();
    assert!(!names.contains(&"Tutor".to_string()) && !names.contains(&"New chat".to_string()), "not found: {names:?}");
    key(&mut m, "cmd-l");
    let started = m.view().children.into_iter().last().unwrap();
    assert_eq!((started.session, shown(&m)), (Some(9), Some(started.id.clone())), "its one session, saved");
    m.update(Msg::Open(vec![open("s1", "a"), Open { plugin: "tutor".into(), ..open(&started.id, "Courses") }]), 0);
    m.show("s1");
    key(&mut m, "cmd-l");
    assert_eq!(shown(&m), Some(started.id), "open: gone to");
    key(&mut m, "cmd-shift-p");
    m.update(Msg::Typed { field: "command".into(), text: "new chat".into() }, 0);
    press(&mut m, Key::Enter);
    let new = m.view().children.into_iter().last().unwrap();
    assert_eq!((new.plugin.as_str(), new.props), ("chat", json!({ "command": "new" })));
}

#[test]
fn a_background_plugin_runs_unseen_till_gone_to_and_closing_hides_it() {
    let mut m = with(&["a"]);
    let notes = Offered { one: true, background: true, saved: Some(4), ..offered("notes", "notes", "Notes", None) };
    m.update(Msg::Entries(vec![notes.clone()]), 0);
    let hidden = m.sessions.iter().find(|session| session.plugin == "notes").map(|session| session.id.clone()).unwrap();
    assert_eq!(m.view().children.iter().find(|child| child.id == hidden).unwrap().session, Some(4), "its saved session");
    assert_eq!(m.order, ["s1"], "out of sight");
    m.update(Msg::Entries(vec![notes.clone()]), 0);
    assert_eq!(m.sessions.len(), 2, "started once");
    m.update(Msg::Open(vec![open("s1", "a"), Open { plugin: "notes".into(), ..open(&hidden, "Notes") }]), 0);
    m.run(notes);
    assert_eq!(shown(&m), Some(hidden.clone()), "gone to, not started again");
    m.update(Msg::Child { id: hidden.clone(), body: Message::Close }, 0);
    assert_eq!((m.order.clone(), m.sessions.len()), (vec!["s1".to_string()], 2), "closed, it's only hidden");
}

#[test]
fn a_session_asked_for_of_a_plugin_with_one_is_given_the_props_where_it_is() {
    let mut m = with(&["a"]);
    m.update(Msg::Entries(vec![Offered { one: true, background: true, ..offered("notes", "notes", "Notes", None) }]), 0);
    let props = json!({ "add": { "title": "Buy milk" } });
    m.update(Msg::Start { plugin: "notes".into(), props: props.clone(), show: false }, 0);
    let notes = m.view().children.into_iter().find(|child| child.plugin == "notes").unwrap();
    assert_eq!((notes.props, m.order.clone(), m.sessions.len()), (props, vec!["s1".to_string()], 2), "not another, and not shown");
}

#[test]
fn taus_commands_are_among_the_commands() {
    let mut m = with(&["a"]);
    key(&mut m, "cmd-shift-p");
    m.update(Msg::Typed { field: "command".into(), text: "reload plugins".into() }, 0);
    assert_eq!(press(&mut m, Key::Enter), [Cmd::Manage(Request::ReloadPlugins), Cmd::Manage(Request::Entries)]);
}

#[test]
fn a_busy_one_closes_on_the_second_ask() {
    let mut m = with(&["a", "b"]);
    m.update(Msg::Open(vec![open("s1", "a"), Open { busy: true, ..open("s2", "b") }]), 0);
    let cmds = key(&mut m, "cmd-w");
    assert!(matches!(&cmds[0], Cmd::Send { to: To::Child(to), .. } if to == "s2"));
    assert_eq!(declared(&m), ["s1", "s2"]);
    key(&mut m, "cmd-w");
    assert_eq!(declared(&m), ["s1"]);
    assert_eq!(shown(&m).as_deref(), Some("s1"));
}

#[test]
fn a_new_chat_is_not_started_over_a_blank_one() {
    let mut m = with(&["a"]);
    key(&mut m, "cmd-t");
    assert_eq!(declared(&m), ["s1", "s2"]);
    m.update(Msg::Open(vec![open("s1", "a"), Open { blank: true, ..open("s2", "New session") }]), 0);
    key(&mut m, "cmd-t");
    assert_eq!(declared(&m), ["s1", "s2"]);
}

#[test]
fn a_passing_view_is_switched_to_but_not_found_among_sessions_nor_reopened() {
    let mut m = with(&["a", "b"]);
    let cards = Offered { one: true, passing: true, ..offered("cards", "review", "Review cards", Some("cmd-r")) };
    m.update(Msg::Entries(vec![cards]), 0);
    key(&mut m, "cmd-r");
    let view = shown(&m).unwrap();
    m.update(Msg::Open(vec![open("s1", "a"), open("s2", "b"), Open { plugin: "cards".into(), ..open(&view, "Cards") }]), 0);
    key(&mut m, "alt-tab");
    let rows: Vec<String> = m.rows().into_iter().map(|row| row.description).collect();
    assert_eq!(rows, ["Cards", "b", "a"], "among those to switch to");
    press(&mut m, Key::LetGo);
    assert_eq!(shown(&m), Some("s2".into()), "back to the one before");
    assert!(declared(&m).contains(&view), "still open");
    key(&mut m, "cmd-p");
    let found: Vec<String> = m.rows().into_iter().map(|row| row.description).collect();
    assert!(!found.contains(&"Cards".to_string()), "not found among sessions: {found:?}");
    assert_eq!(m.kept(), ["s2", "s1"], "not reopened after a relaunch");
}

#[test]
fn jobs_running_in_the_background_dont_hold_a_relaunch_back() {
    let mut m = with(&["a"]);
    m.update(Msg::Open(vec![Open { busy: true, ..open("s1", "a") }]), 0);
    let cmds = m.update(Msg::Pressed("relaunch".into()), 0);
    assert!(cmds.iter().any(|cmd| matches!(cmd, Cmd::Manage(Request::Restart(_)))));
}

#[test]
fn what_the_shown_ones_status_has_pressed_is_done_by_it() {
    let mut m = with(&["a", "b"]);
    let cmds = m.update(Msg::Pressed("do:jobs".into()), 0);
    assert_eq!(cmds, [Cmd::Send { to: To::Child("s2".into()), body: Message::Do("jobs".into()) }]);
}

#[test]
fn a_passing_view_with_a_session_saved_is_always_there_to_switch_to() {
    let mut m = with(&["a", "b"]);
    let cards = Offered { one: true, passing: true, saved: Some(7), ..offered("cards", "review", "Review cards", Some("cmd-r")) };
    m.update(Msg::Entries(vec![cards.clone()]), 0);
    let id = m.order.last().cloned().unwrap();
    assert_eq!(m.plugin_of(&id).as_deref(), Some("cards"));
    assert_eq!(shown(&m), Some("s2".into()), "not shown");
    m.update(Msg::Entries(vec![cards]), 0);
    assert_eq!(m.order.iter().filter(|had| m.plugin_of(had).as_deref() == Some("cards")).count(), 1, "once");
    assert!(!m.kept().contains(&id), "not reopened by a relaunch: it's there anyway");
}

#[test]
fn a_relaunch_waits_for_what_is_written_and_not_sent() {
    let mut m = with(&["a", "b"]);
    let unsent = Open { presence: Some(Presence { unsent: true, ..Presence::default() }), ..open("s2", "b") };
    m.update(Msg::Open(vec![open("s1", "a"), unsent]), 0);
    let restarts = |cmds: &[Cmd]| cmds.iter().any(|cmd| matches!(cmd, Cmd::Manage(Request::Restart(_))));
    let cmds = m.update(Msg::Pressed("relaunch".into()), 0);
    assert!(!restarts(&cmds));
    assert!(cmds.iter().any(|cmd| matches!(cmd, Cmd::Send { body: Message::Text(said), .. } if said.contains("b: not sent"))));
    assert!(restarts(&m.update(Msg::Open(vec![open("s1", "a"), open("s2", "b")]), 0)), "sent: relaunched");
}

#[test]
fn what_is_asked_of_the_user_is_between_the_session_and_its_bar() {
    let m = with(&["a"]);
    let Some(Node::Div(session)) = m.view().ui else { panic!("a session shown") };
    assert!(matches!(&session.children[..], [Node::Child { .. }, Node::Questions, Node::Div(_)]), "{:?}", session.children);
}
