use serde::{Deserialize, Serialize};
use tau_protocol::{Command, Heard, Text};

use super::*;

#[derive(Default, Serialize, Deserialize)]
struct Model {
    said: Vec<String>,
    answer: String,
    asking: bool,
    helper: bool,
    nap: Option<u64>,
}

struct Toy;

impl App for Toy {
    type Model = Model;
    const NAME: &'static str = "toy";

    fn init(_: Flags, saved: Option<Model>) -> (Model, Vec<Cmd>) {
        (saved.unwrap_or_default(), vec![])
    }

    fn update(mut model: Model, msg: Msg, now: u64) -> (Model, Vec<Cmd>) {
        let mut cmds = vec![];
        match msg {
            Msg::Event(Event::Entered { text, .. }) => {
                model.said.push(text.clone());
                model.answer.clear();
                model.asking = true;
                cmds.push(Effect::Agent(0, Command::Run(text)).into());
            }
            Msg::Event(Event::Agent(0, Heard::Text(text))) => model.answer.push_str(&text),
            Msg::Event(Event::Agent(0, Heard::Done { .. })) => model.asking = false,
            Msg::Event(Event::Pressed(what)) if what == "helper" => {
                model.helper = true;
                cmds.push(Cmd::Send { to: To::Child("helper".into()), body: Message::Text("hello".into()) });
                cmds.push(Cmd::Go("helper".into()));
            }
            Msg::Event(Event::Pressed(what)) if what == "drop" => model.helper = false,
            Msg::Event(Event::Pressed(what)) if what == "nap" => model.nap = Some(now + 1000),
            Msg::Woke(tag) if tag == "nap" => {
                model.nap = None;
                model.said.push("woke".into());
            }
            Msg::Child { id, body: Message::Text(text) } => model.said.push(format!("{id}: {text}")),
            _ => {}
        }
        (model, cmds)
    }

    fn view(model: &Model) -> View {
        let blocks = model
            .said
            .iter()
            .enumerate()
            .map(|(at, said)| Block { id: at as u64 * 2, node: Node::Text(Text { text: said.clone(), ..Text::default() }), growing: false })
            .chain((!model.answer.is_empty()).then(|| Block { id: 1, node: Node::Typst(model.answer.clone()), growing: model.asking }))
            .collect();
        let ui = Node::Column(if model.helper { vec![Node::Blocks { empty: None }, child("helper")] } else { vec![Node::Blocks { empty: None }] });
        View {
            title: model.said.first().map(|first| format!("Toy: {first}")).unwrap_or_default(),
            listed: true,
            ui: Some(ui),
            blocks,
            agents: vec![Agent { id: 0, setup: Setup::default() }],
            children: model.helper.then(|| Child::new("helper", "chat").place(Place::Inline).grants(vec![Grant::Clipboard])).into_iter().collect(),
            ..View::default()
        }
    }

    fn subscriptions(model: &Model) -> Vec<Sub> {
        model.nap.map(|at| Sub::Timer { tag: "nap".into(), at }).into_iter().collect()
    }

    fn migrate(old: Value) -> Option<Model> {
        let said = old["said"].as_array()?.iter().filter_map(|said| said.as_str().map(String::from)).collect();
        Some(Model { said, ..Model::default() })
    }
}

fn opened(saved: Option<&str>) -> (Runtime<Toy>, Vec<Effect>) {
    let mut runtime = Runtime::<Toy>::default();
    let out = runtime.handle(Event::Opened { saved: saved.map(String::from) }, 0);
    (runtime, out)
}

fn entered(text: &str) -> Event {
    Event::Entered { field: "ask".into(), text: text.into(), when: tau_protocol::When::Next }
}

#[test]
fn what_it_declares_is_told_once_and_again_only_when_it_changes() {
    let (mut runtime, out) = opened(None);
    assert!(out.contains(&Effect::Listed));
    assert!(out.contains(&Effect::Agent(0, Command::Create(Setup::default()))));
    assert!(out.iter().any(|effect| matches!(effect, Effect::Layout(_))));
    assert!(!out.iter().any(|effect| matches!(effect, Effect::Describe(_))), "no title yet");

    let out = runtime.handle(entered("hi"), 1);
    assert!(out.contains(&Effect::Describe("Toy: hi".into())));
    assert!(out.contains(&Effect::Agent(0, Command::Run("hi".into()))));
    assert!(!out.iter().any(|effect| matches!(effect, Effect::Layout(_) | Effect::Listed | Effect::Agent(_, Command::Create(_)))), "nothing else changed: {out:?}");
    assert!(out.contains(&Effect::Save), "the model changed");

    let out = runtime.handle(Event::Pressed("nothing".into()), 2);
    assert!(out.is_empty(), "nothing changed, nothing's said: {out:?}");
}

#[test]
fn a_growing_answer_is_appended() {
    let (mut runtime, _) = opened(None);
    runtime.handle(entered("hi"), 1);
    let out = runtime.handle(Event::Agent(0, Heard::Text("Hel".into())), 2);
    assert!(out.contains(&Effect::Show { block: 1, node: Node::Typst("Hel".into()), growing: true }));
    let out = runtime.handle(Event::Agent(0, Heard::Text("lo".into())), 3);
    assert!(out.contains(&Effect::Append { block: 1, text: "lo".into() }), "{out:?}");
    let out = runtime.handle(Event::Agent(0, Heard::Done { left: vec![] }), 4);
    assert!(out.contains(&Effect::Show { block: 1, node: Node::Typst("Hello".into()), growing: false }), "done: shown whole");
}

#[test]
fn a_child_is_started_granted_placed_and_told_by_its_name() {
    let (mut runtime, _) = opened(None);
    let out = runtime.handle(Event::Pressed("helper".into()), 1);
    assert!(out.contains(&Effect::Start(Target::New("chat".into()))));
    assert!(!out.iter().any(|effect| matches!(effect, Effect::Send { to: Peer::Child(_), .. })), "not before it's started");

    let out = runtime.handle(Event::Started(7), 2);
    assert!(out.contains(&Effect::Send { to: Peer::Child(7), body: Message::Text("hello".into()) }), "what waited is sent");
    assert!(out.contains(&Effect::Present(7)), "gone to, as asked");
    assert!(out.contains(&Effect::Grant { to: 7, grant: Grant::Clipboard }));
    let laid = out.iter().find_map(|effect| if let Effect::Layout(ui) = effect { Some(ui.clone()) } else { None });
    assert_eq!(laid, Some(Node::Column(vec![Node::Blocks { empty: None }, Node::Session { key: 7, beside: vec![] }])), "placed by its key");

    runtime.handle(Event::Message { from: Peer::Child(7), body: Message::Text("hey".into()) }, 3);
    assert_eq!(runtime.model().unwrap().said, ["helper: hey"]);

    let out = runtime.handle(Event::Pressed("drop".into()), 4);
    assert!(out.contains(&Effect::CloseSession(7)), "no longer declared: closed");
}

#[test]
fn a_timer_fires_once_and_only_if_still_wanted() {
    let (mut runtime, _) = opened(None);
    let out = runtime.handle(Event::Pressed("nap".into()), 100);
    let tag = out.iter().find_map(|effect| if let Effect::Wake { after, tag } = effect { Some((*after, tag.clone())) } else { None });
    let (after, tag) = tag.expect("asked to be woken");
    assert_eq!(after, 1000);
    runtime.handle(Event::Woke(tag.clone()), 1100);
    assert_eq!(runtime.model().unwrap().said, ["woke"]);
    runtime.handle(Event::Woke(tag), 1200);
    assert_eq!(runtime.model().unwrap().said, ["woke"], "once");
}

#[test]
fn it_goes_on_from_what_was_saved_and_takes_up_what_was_saved_before() {
    let (mut runtime, _) = opened(None);
    runtime.handle(entered("hi"), 1);
    runtime.handle(Event::Pressed("helper".into()), 2);
    runtime.handle(Event::Started(7), 3);
    let saved = runtime.save().unwrap();

    let (mut again, out) = opened(Some(&saved));
    assert_eq!(again.model().unwrap().said, ["hi"]);
    assert!(out.contains(&Effect::Describe("Toy: hi".into())));
    assert!(!out.contains(&Effect::Start(Target::New("chat".into()))), "its child is restored, not started again");
    again.handle(Event::Message { from: Peer::Child(7), body: Message::Text("back".into()) }, 4);
    assert_eq!(again.model().unwrap().said, ["hi", "helper: back"]);

    let (old, _) = opened(Some(r#"{"said": ["from before"]}"#));
    assert_eq!(old.model().unwrap().said, ["from before"], "migrated");
}

#[derive(Default, Serialize, Deserialize)]
struct Helped {
    items: Vec<String>,
}

struct Helpers;

impl App for Helpers {
    type Model = Helped;
    const NAME: &'static str = "helpers";

    fn init(_: Flags, saved: Option<Helped>) -> (Helped, Vec<Cmd>) {
        (saved.unwrap_or_default(), vec![Cmd::Send { to: To::Child("agent".into()), body: Message::Text("first".into()) }])
    }

    fn update(mut model: Helped, msg: Msg, _: u64) -> (Helped, Vec<Cmd>) {
        if let Msg::Event(Event::Entered { text, .. }) = msg {
            model.items.push(text);
        }
        (model, vec![Cmd::Send { to: To::Child("mistakes".into()), body: Message::Text("told".into()) }])
    }

    fn view(model: &Helped) -> View {
        let reply = |text: &str| Node::Frame(tau_protocol::Frame { children: vec![Node::Typst(text.into())], pad: (4, 0), ..tau_protocol::Frame::default() });
        View {
            blocks: model.items.iter().enumerate().map(|(at, text)| Block { id: at as u64, node: reply(text), growing: true }).collect(),
            children: vec![Child::new("agent", "agent").grants(vec![Grant::Models]), Child::new("mistakes", "mistakes").optional()],
            ..View::default()
        }
    }

    fn keep(model: &Helped) -> bool {
        !model.items.is_empty()
    }
}

fn open(key: u64, plugin: &str) -> tau_protocol::Open {
    tau_protocol::Open { key, plugin: plugin.into(), ..tau_protocol::Open::default() }
}

#[test]
fn children_saved_before_are_taken_up_by_their_plugin_and_an_optional_one_may_never_come() {
    let mut runtime = Runtime::<Helpers>::default();
    runtime.handle(Event::Open(vec![open(4, "agent")]), 0);
    let out = runtime.handle(Event::Opened { saved: Some(r#"{"items": []}"#.into()) }, 0);
    assert!(!out.contains(&Effect::Start(Target::New("agent".into()))), "the agent it had is its agent: {out:?}");
    assert!(out.contains(&Effect::Send { to: Peer::Child(4), body: Message::Text("first".into()) }));
    assert!(out.contains(&Effect::Grant { to: 4, grant: Grant::Models }));
    assert!(out.contains(&Effect::StartIfThere("mistakes".into())));
    assert!(!out.contains(&Effect::Save), "nothing to keep");

    let out = runtime.handle(entered("a"), 1);
    assert!(!out.iter().any(|effect| matches!(effect, Effect::Send { to: Peer::Child(_), .. })), "what's for one that isn't there is dropped");
    assert!(out.contains(&Effect::Save));
    let saved: Value = serde_json::from_str(&runtime.save().unwrap()).unwrap();
    assert_eq!(saved["items"], json!(["a"]), "the model's own, as it saves it");
    assert_eq!(saved[CHILDREN], json!({ "agent": 4 }));

    runtime.handle(Event::Open(vec![open(4, "agent"), open(9, "mistakes")]), 2);
    runtime.handle(Event::Started(9), 2);
    let out = runtime.handle(entered("b"), 3);
    assert!(out.contains(&Effect::Send { to: Peer::Child(9), body: Message::Text("told".into()) }), "there after all");
}

#[test]
fn text_growing_inside_a_frame_is_appended() {
    let mut runtime = Runtime::<Helpers>::default();
    runtime.handle(Event::Opened { saved: Some(r#"{"items": ["Hel"]}"#.into()) }, 0);
    let more = runtime.handle(Event::Opened { saved: Some(r#"{"items": ["Hel"]}"#.into()) }, 0);
    assert!(!more.iter().any(|effect| matches!(effect, Effect::Show { .. })));
    runtime.model = Some(Helped { items: vec!["Hello".into()] });
    let mut out = vec![];
    let view = Helpers::view(runtime.model.as_ref().unwrap());
    runtime.reconcile(view, &mut out);
    assert!(out.contains(&Effect::Append { block: 0, text: "lo".into() }), "{out:?}");
}

#[derive(Default, Serialize, Deserialize)]
struct Asker {
    ready: bool,
    setup: String,
}

struct Asking;

impl App for Asking {
    type Model = Asker;
    const NAME: &'static str = "asking";

    fn init(_: Flags, saved: Option<Asker>) -> (Asker, Vec<Cmd>) {
        (saved.unwrap_or_default(), vec![])
    }

    fn update(mut model: Asker, msg: Msg, _: u64) -> (Asker, Vec<Cmd>) {
        let mut cmds = vec![];
        match msg {
            Msg::Event(Event::Granted(_)) => model.ready = true,
            Msg::Event(Event::Entered { text, field, .. }) => {
                if field == "setup" {
                    model.setup = text.clone();
                }
                cmds.push(Effect::Agent(0, Command::Run(text)).into());
            }
            _ => {}
        }
        (model, cmds)
    }

    fn keep(_: &Asker) -> bool {
        false
    }

    fn view(model: &Asker) -> View {
        let setup = Setup { instructions: model.setup.clone(), ..Setup::default() };
        View { agents: model.ready.then_some(Agent { id: 0, setup }).into_iter().collect(), ..View::default() }
    }
}

#[test]
fn an_agent_is_set_up_before_what_it_is_told_and_anew_when_its_setup_changes() {
    let mut runtime = Runtime::<Asking>::default();
    runtime.handle(Event::Opened { saved: None }, 0);
    let entered = |field: &str, text: &str| Event::Entered { field: field.into(), text: text.into(), when: tau_protocol::When::Next };
    assert!(runtime.handle(entered("prompt", "early"), 0).is_empty(), "no agent yet: it waits");
    let created = runtime.handle(Event::Granted(Grant::Models), 0);
    assert_eq!(created, [Effect::Agent(0, Command::Create(Setup::default())), Effect::Agent(0, Command::Run("early".into()))]);
    assert_eq!(runtime.handle(entered("prompt", "again"), 0), [Effect::Agent(0, Command::Run("again".into()))], "set up once");
    let anew = runtime.handle(entered("setup", "be brief"), 0);
    let setup = Setup { instructions: "be brief".into(), ..Setup::default() };
    assert_eq!(anew, [Effect::Agent(0, Command::Create(setup)), Effect::Agent(0, Command::Run("be brief".into()))], "set up anew, first");
}
