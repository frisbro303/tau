use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tau_protocol::{Flags, Key, Message, Shown, Step, Text, To, View as Shape};

use super::powers::{real, write};
use super::*;

/// A plugin for the tests: it keeps what it's told and started with, is as `shape` says, and
/// pressed "go", asks for what's in `asks`. It saves what's in `saves`.
#[derive(Clone, Default)]
struct Script {
    told: Arc<Mutex<Vec<Msg>>>,
    flags: Arc<Mutex<Option<Flags>>>,
    asks: Arc<Mutex<Vec<Cmd>>>,
    shape: Arc<Mutex<Shape>>,
    saves: Arc<Mutex<Option<String>>>,
}

impl Script {
    fn told(&self) -> Vec<Msg> {
        self.told.lock().unwrap().clone()
    }

    fn was_told(&self, msg: &Msg) -> bool {
        self.told.lock().unwrap().contains(msg)
    }

    fn plugin(&self) -> Box<dyn Plugin + Send> {
        Box::new(Scripted(self.clone(), "scripted".into()))
    }

    /// Plugin `name`, for those that declare it.
    fn as_plugin(&self, tree: &mut Tree, name: &str) -> &Self {
        let (made, name) = (self.clone(), name.to_string());
        tree.provide(&name.clone(), move || Box::new(Scripted(made.clone(), name.clone())));
        self
    }
}

struct Scripted(Script, String);

impl Plugin for Scripted {
    fn name(&self) -> &str {
        &self.1
    }

    fn init(&mut self, flags: Flags, _: u64) -> Step {
        *self.0.flags.lock().unwrap() = Some(flags);
        Step { cmds: vec![], view: Some(self.0.shape.lock().unwrap().clone()) }
    }

    fn update(&mut self, msg: Msg, _: u64) -> Step {
        let go = msg == Msg::Pressed("go".into());
        self.0.told.lock().unwrap().push(msg);
        match go {
            true => Step { cmds: std::mem::take(&mut *self.0.asks.lock().unwrap()), view: Some(self.0.shape.lock().unwrap().clone()) },
            false => Step::default(),
        }
    }

    fn save(&self) -> Option<String> {
        self.0.saves.lock().unwrap().clone()
    }
}

fn store() -> Store {
    Store::under(std::env::temp_dir().join(format!("tau-test-sessions-{}", std::process::id())))
}

fn tree() -> Tree {
    Tree::new(Some(store()), false, || {})
}

/// A tree with `script` at its root, given `given`.
fn rooted(script: &Script, given: Vec<Grant>) -> (Tree, Id) {
    let mut tree = tree();
    let root = tree.open_root(Opening { given, ..Opening::of(script.plugin()) });
    (tree, root)
}

/// It's pressed "go": it asks for `cmds`, and is as `shape` says, if it says.
fn go(tree: &mut Tree, at: Id, script: &Script, cmds: Vec<Cmd>, shape: Option<Shape>) {
    script.asks.lock().unwrap().extend(cmds);
    if let Some(shape) = shape {
        *script.shape.lock().unwrap() = shape;
    }
    tree.press(at, "go".into(), false);
}

fn owning(children: Vec<Declared>) -> Shape {
    Shape { children, ..Shape::default() }
}

fn declared(id: &str, plugin: &str, grants: Vec<Grant>) -> Declared {
    Declared { id: id.into(), plugin: plugin.into(), grants, ..Declared::default() }
}

fn names(tree: &Tree, at: Id) -> Vec<String> {
    tree.get(at).unwrap().children.keys().cloned().collect()
}

#[test]
fn what_a_plugin_shows_is_kept_and_what_the_screen_does_handed_out() {
    let script = Script::default();
    let text = |text: &str| Node::Text(Text { text: text.into(), ..Text::default() });
    let ui = Node::Column(vec![Node::Blocks { empty: Some(Box::new(text("τ"))) }, Node::Field { id: "say".into(), placeholder: "Say…".into() }]);
    let blocks = vec![tau_sdk::block(7, text("a"), true), tau_sdk::block(8, Node::Typst("bc".into()), true)];
    *script.shape.lock().unwrap() = Shape { ui: Some(ui.clone()), blocks, ..Shape::default() };
    let (mut tree, root) = rooted(&script, vec![]);
    let instance = tree.get(root).unwrap();
    assert_eq!(instance.ui(), Some(&ui));
    assert!(matches!(&instance.blocks()[1].node, Node::Typst(source) if source == "bc"));
    assert!(tree.blank(root), "nothing to save");
    assert!(tree.take_out().contains(&Out::Laid(root)));
    tree.tell(root, Msg::Typed { field: "say".into(), text: "hi".into() });
    assert!(!tree.blank(root), "something typed");
    go(&mut tree, root, &script, vec![Cmd::SetField { id: "say".into(), text: String::new() }, Cmd::Scroll(tau_protocol::Scroll::End)], None);
    let out = tree.take_out();
    assert!(out.iter().any(|out| matches!(out, Out::Screen { at, cmd: Cmd::Scroll(_), .. } if *at == root)), "{out:?}");
    assert!(tree.blank(root), "set empty again");
}

#[test]
fn a_block_told_as_it_was_stays_as_it_was() {
    let script = Script::default();
    *script.shape.lock().unwrap() = Shape { blocks: vec![tau_sdk::block(1, Node::Typst("a".into()), false)], ..Shape::default() };
    let (mut tree, root) = rooted(&script, vec![]);
    tree.take_out();
    let kept = Shown { id: 1, growing: false, node: None };
    go(&mut tree, root, &script, vec![], Some(Shape { blocks: vec![kept, tau_sdk::block(2, Node::Typst("b".into()), true)], ..Shape::default() }));
    let blocks = tree.get(root).unwrap().blocks();
    assert!(matches!(&blocks[0].node, Node::Typst(source) if source == "a"));
    assert_eq!(blocks.len(), 2);
    assert!(!tree.take_out().contains(&Out::Reset(root)), "added to");
    go(&mut tree, root, &script, vec![], Some(Shape::default()));
    assert!(tree.get(root).unwrap().blocks().is_empty());
    assert!(tree.take_out().contains(&Out::Reset(root)), "taken away");
}

#[test]
fn a_plugin_not_yet_allowed_is_told_nothing() {
    let script = Script::default();
    let from = Some(Available { name: "shows".into(), file: "/nowhere/shows.wasm".into(), fingerprint: "x".into() });
    let mut tree = tree();
    let root = tree.open_root(Opening { from, ..Opening::of(script.plugin()) });
    assert!(tree.get(root).unwrap().asking().is_some());
    tree.say("hello".into());
    tree.press(root, "open".into(), false);
    assert!(tree.blank(root) && tree.get(root).unwrap().blocks().is_empty());
    assert!(script.told().is_empty() && script.flags.lock().unwrap().is_none());
}

#[test]
fn only_files_given_can_be_used() {
    let dir = std::env::temp_dir().join(format!("tau-granted-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("in/deeper")).unwrap();
    std::fs::write(dir.join("in/a.typ"), "a").unwrap();
    std::fs::write(dir.join("out.typ"), "b").unwrap();
    let picked = [real(Grant::Files(dir.join("in").display().to_string())).unwrap(), Grant::Models];
    let path = |rest: &str| dir.join(rest).display().to_string();
    assert!(usable(&picked, &path("in/a.typ")).is_ok());
    assert!(usable(&picked, &path("in/new.typ")).is_ok(), "a new file in a given folder");
    assert!(usable(&picked, &path("in/deeper/../a.typ")).is_ok());
    assert!(usable(&picked, &path("out.typ")).is_err());
    assert!(usable(&picked, &path("in/../out.typ")).is_err(), "out by going up");
    assert!(usable(&picked, &path("in/..")).is_err());
    assert!(usable(&picked, &path("in/new/newer/b.json")).is_ok(), "in folders not made yet");
    assert!(usable(&picked, &path("in/new/../../out.typ")).is_err(), "nor up out of those");
    assert!(usable(&picked, "in/a.typ").is_err(), "not a full path");
    let home = std::env::home_dir().unwrap();
    assert_eq!(from_home("~/.tau/tutor"), home.join(".tau/tutor"));
    assert_eq!(from_home("~"), home);
    assert_eq!(from_home("~other/x"), PathBuf::from("~other/x"));
    assert!(usable(&Grant::all(), &path("out.typ")).is_ok(), "the manager's has all");
    write(&dir.join("in/a.typ"), "new").unwrap();
    assert_eq!(std::fs::read_to_string(dir.join("in/a.typ")).unwrap(), "new");
    write(&usable(&picked, &path("in/new/newer/b.json")).unwrap(), "{}").unwrap();
    assert_eq!(std::fs::read_to_string(dir.join("in/new/newer/b.json")).unwrap(), "{}");
    assert_eq!(files(&dir.join("in")).unwrap(), ["a.typ", "deeper/", "new/"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn those_declared_are_owned_and_messages_and_grants_go_only_along_the_tree() {
    let (owner, kid, grandkid) = (Script::default(), Script::default(), Script::default());
    let (mut tree, root) = rooted(&owner, vec![Grant::Models, Grant::Files("/tmp".into())]);
    kid.as_plugin(&mut tree, "kid");
    grandkid.as_plugin(&mut tree, "grandkid");
    *kid.shape.lock().unwrap() = owning(vec![declared("g", "grandkid", vec![Grant::Models])]);
    let props = serde_json::json!({ "title": "x" });
    let wanted = Declared { props: props.clone(), ..declared("k", "kid", vec![Grant::Models, Grant::Tools]) };
    go(&mut tree, root, &owner, vec![], Some(owning(vec![wanted.clone()])));
    let flags = kid.flags.lock().unwrap().clone().unwrap();
    assert_eq!((flags.props, flags.grants), (props, vec![Grant::Models]), "what the owner hasn't, it can't give");
    assert_eq!(grandkid.flags.lock().unwrap().as_ref().unwrap().grants, [Grant::Models]);

    go(&mut tree, root, &owner, vec![Cmd::Send { to: To::Child("k".into()), body: Message::Text("hi".into()) }], None);
    assert!(kid.was_told(&Msg::Owner(Message::Text("hi".into()))));
    let child = tree.child(root, "k").unwrap();
    go(&mut tree, child, &kid, vec![Cmd::Send { to: To::Owner, body: Message::Text("back".into()) }], None);
    assert!(owner.was_told(&Msg::Child { id: "k".into(), body: Message::Text("back".into()) }));
    assert!(!grandkid.told().iter().any(|msg| matches!(msg, Msg::Owner(_) | Msg::Child { .. })), "not past its owner");
    go(&mut tree, child, &kid, vec![Cmd::Copy("x".into())], None);
    assert!(kid.told().iter().any(|msg| matches!(msg, Msg::Failed(why) if why.contains("clipboard"))));

    let props = serde_json::json!({ "title": "y" });
    go(&mut tree, root, &owner, vec![], Some(owning(vec![Declared { props: props.clone(), grants: vec![], ..wanted }])));
    assert!(kid.was_told(&Msg::Props(props)));
    assert!(kid.was_told(&Msg::Grants(vec![])));
    let grandchild = tree.child(child, "g").unwrap();
    assert!(!tree.has(grandchild, &Grant::Models), "taken from all it owns");
    assert!(grandkid.was_told(&Msg::Grants(vec![])));

    go(&mut tree, root, &owner, vec![], Some(Shape::default()));
    assert!(kid.was_told(&Msg::Closing));
    assert!(grandkid.was_told(&Msg::Closing), "closed with its owner");
    assert!(names(&tree, root).is_empty());
    assert!(tree.get(child).is_none() && tree.get(grandchild).is_none(), "let go of, once done");
    assert!(tree.take_out().contains(&Out::Gone(child)));
}

#[test]
fn one_that_cant_be_started_is_told_gone_unless_its_optional() {
    let owner = Script::default();
    let (mut tree, root) = rooted(&owner, vec![]);
    let maybe = Declared { optional: true, ..declared("m", "nowhere-optional", vec![]) };
    go(&mut tree, root, &owner, vec![], Some(owning(vec![declared("n", "nowhere", vec![]), maybe])));
    assert!(owner.was_told(&Msg::Ended("n".into())));
    assert!(!owner.was_told(&Msg::Ended("m".into())));
    let told = owner.told().len();
    go(&mut tree, root, &owner, vec![], None);
    assert_eq!(owner.told().len(), told + 1, "not tried again while it's declared");
}

fn chat(tree: &mut Tree) -> Script {
    let chat = Script::default();
    chat.as_plugin(tree, "chat");
    *chat.shape.lock().unwrap() = Shape { ui: Some(Node::Field { id: "prompt".into(), placeholder: String::new() }), ..Shape::default() };
    chat
}

fn key(tree: &mut Tree, keys: &str) {
    let root = tree.root();
    tree.tell(root, Msg::Key { field: None, key: Key::Shortcut(keys.into()) });
}

#[test]
fn the_window_is_the_managers() {
    let mut tree = tree();
    chat(&mut tree);
    let root = tree.open_manager();
    let s1 = tree.child(root, "s1").expect("a chat to start with");
    assert_eq!(tree.shown(), Some(s1));
    assert!(tree.take_out().contains(&Out::Shown(s1)));
    assert!(tree.has(s1, &Grant::Tools), "the manager's have all");
    key(&mut tree, "cmd-w");
    assert_eq!(names(&tree, root), ["s2"], "the last closed, a new one's started");
    assert!(tree.get(s1).is_none());
    assert_eq!(tree.shown(), tree.child(root, "s2"));
}

#[test]
fn a_new_session_is_not_opened_over_a_blank_one() {
    let mut tree = tree();
    chat(&mut tree);
    let root = tree.open_manager();
    key(&mut tree, "cmd-t");
    assert_eq!(names(&tree, root), ["s1"], "not over a blank one");
    let s1 = tree.child(root, "s1").unwrap();
    tree.tell(s1, Msg::Typed { field: "prompt".into(), text: "hi".into() });
    key(&mut tree, "cmd-t");
    let s2 = tree.child(root, "s2").expect("a new one");
    assert_eq!(tree.shown(), Some(s2));
    assert!(tree.get(s2).unwrap().ui().is_some());
}

#[test]
fn one_put_in_the_window_is_shown_there_and_closed_by_its_owner() {
    let mut tree = tree();
    let (chat, editor) = (chat(&mut tree), Script::default());
    editor.as_plugin(&mut tree, "editor");
    let placed = Declared { place: tau_protocol::Place::Window, ..declared("ed", "editor", vec![]) };
    *chat.shape.lock().unwrap() = owning(vec![placed]);
    let root = tree.open_manager();
    let presented = tree.get(root).unwrap().children.iter().find(|(_, child)| child.presented.is_some()).map(|(id, _)| id.clone());
    let presented = presented.expect("in the window");
    assert!(tree.told.iter().any(|o| o.id == presented && o.presented), "the manager's told: {:?}", tree.told);
    let msg = tree.perform(root, 0, Cmd::Send { to: To::Child(presented.clone()), body: Message::Close });
    assert!(msg.is_none());
    tree.settle();
    assert!(editor.was_told(&Msg::Closing), "closed by its owner");
    assert!(chat.was_told(&Msg::Ended("ed".into())));
    assert!(!names(&tree, root).contains(&presented));
    let s1 = tree.child(root, "s1").unwrap();
    assert!(names(&tree, s1).is_empty(), "not started again while it's declared");
}

#[test]
fn a_session_is_saved_with_those_it_owns_and_resumed_with_them() {
    let (owner, kid) = (Script::default(), Script::default());
    *owner.saves.lock().unwrap() = Some(r#"{"mine":1}"#.into());
    *kid.saves.lock().unwrap() = Some("kid's own".into());
    let (mut tree, root) = rooted(&owner, vec![]);
    kid.as_plugin(&mut tree, "kid");
    go(&mut tree, root, &owner, vec![], Some(owning(vec![declared("k", "kid", vec![])])));
    let child = tree.child(root, "k").unwrap();
    go(&mut tree, child, &kid, vec![Cmd::Save], None);
    go(&mut tree, root, &owner, vec![Cmd::Save], None);
    let id = tree.get(root).unwrap().session().expect("saved");
    let saved = store().load(id).unwrap();
    let kid_session = tree.get(child).unwrap().session().unwrap();
    assert_eq!(saved["model"], serde_json::json!({ "mine": 1 }));
    assert_eq!(saved["children"], serde_json::json!([{ "id": "k", "session": kid_session, "present": false }]));
    assert_eq!(store().load(kid_session).unwrap()["model"], "kid's own");

    let (again, again_kid) = (Script::default(), Script::default());
    let mut tree = self::tree();
    again_kid.as_plugin(&mut tree, "kid");
    *again.shape.lock().unwrap() = owning(vec![declared("k", "kid", vec![])]);
    tree.open_root(Opening { saved: Some((id, saved)), ..Opening::of(again.plugin()) });
    assert_eq!(again.flags.lock().unwrap().as_ref().unwrap().saved.as_deref(), Some(r#"{"mine":1}"#));
    assert_eq!(again_kid.flags.lock().unwrap().as_ref().unwrap().saved.as_deref(), Some("kid's own"), "what it owned, resumed");
}

#[test]
fn the_tree_and_what_is_said_in_it_are_seen_only_if_given() {
    let (owner, kid) = (Script::default(), Script::default());
    let (mut tree, root) = rooted(&owner, vec![Grant::Models]);
    kid.as_plugin(&mut tree, "kid");
    go(&mut tree, root, &owner, vec![], Some(owning(vec![declared("k", "kid", vec![Grant::Inspect])])));
    let child = tree.child(root, "k").unwrap();
    go(&mut tree, child, &kid, vec![Cmd::Send { to: To::Owner, body: Message::Text("seen".into()) }], None);
    go(&mut tree, child, &kid, vec![Cmd::Inspect], None);
    assert!(kid.told().iter().any(|msg| matches!(msg, Msg::Failed(why) if why.contains("see the tree"))), "not the owner's to give");
    tree.instances.get_mut(&child).unwrap().given.push(Grant::Inspect);
    go(&mut tree, child, &kid, vec![Cmd::Inspect], None);
    let inspected = kid.told().into_iter().rev().find(|msg| matches!(msg, Msg::Inspected { .. }));
    let Some(Msg::Inspected { tree: listed, said }) = inspected else { panic!("{inspected:?}") };
    let seen: Vec<(u64, u8)> = listed.iter().map(|instance| (instance.id, instance.depth)).collect();
    assert_eq!(seen, [(root, 0), (child, 1)], "from the root, itself in it");
    assert!(said.iter().any(|said| (said.from, said.to) == (child, root) && said.what.contains("seen")));
}

#[test]
fn a_plugin_on_its_thread_answers_through_the_inbox() {
    let script = Script::default();
    *script.shape.lock().unwrap() = Shape { title: "hello".into(), ..Shape::default() };
    let (woke, woken) = std::sync::mpsc::channel();
    let mut tree = Tree::new(None, true, move || woke.send(()).unwrap_or(()));
    let root = tree.open_root(Opening { thread: true, ..Opening::of(script.plugin()) });
    let started = std::time::Instant::now();
    while tree.get(root).unwrap().description() != "hello" {
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "it never answered");
        woken.recv_timeout(std::time::Duration::from_secs(5)).ok();
        tree.pump();
    }
}
