use std::sync::{Arc, Mutex};

use tau_protocol::{Flags, Key, Message, Shown, Step, To, View as Shape, text};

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
    tree.tell(at, Msg::Pressed("go".into()));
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

/// The sessions in sight: not those of the plugins installed that work in the background.
fn sessions(tree: &Tree, root: Id) -> Vec<String> {
    let background: Vec<String> = crate::plugins::commands().into_iter().filter(|offered| offered.background).map(|offered| offered.plugin).collect();
    let instance = |name: &String| tree.child(root, name).and_then(|id| tree.get(id));
    names(tree, root).into_iter().filter(|name| instance(name).is_none_or(|instance| !background.iter().any(|plugin| plugin == instance.plugin()))).collect()
}

#[test]
fn what_a_plugin_shows_is_kept_and_what_the_screen_does_handed_out() {
    let script = Script::default();
    let typst = |source: &str| Node::Typst { source: source.into(), whole: false };
    let ui: Node = tau_protocol::div()
        .child(Node::Blocks { empty: Some(Box::new(text("τ").into())) })
        .child(Node::Field { id: "say".into(), placeholder: "Say…".into() })
        .into();
    let blocks = vec![tau_sdk::block(7, text("a").into(), true), tau_sdk::block(8, typst("bc"), true)];
    *script.shape.lock().unwrap() = Shape { ui: Some(ui.clone()), blocks, ..Shape::default() };
    let (mut tree, root) = rooted(&script, vec![]);
    let instance = tree.get(root).unwrap();
    assert_eq!(instance.ui(), Some(&ui));
    assert!(matches!(&instance.blocks()[1].node, Node::Typst { source, .. } if source == "bc"));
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
    *script.shape.lock().unwrap() = Shape { blocks: vec![tau_sdk::block(1, Node::Typst { source: "a".into(), whole: false }, false)], ..Shape::default() };
    let (mut tree, root) = rooted(&script, vec![]);
    tree.take_out();
    let kept = Shown { id: 1, growing: false, node: None };
    go(
        &mut tree,
        root,
        &script,
        vec![],
        Some(Shape { blocks: vec![kept, tau_sdk::block(2, Node::Typst { source: "b".into(), whole: false }, true)], ..Shape::default() }),
    );
    let blocks = tree.get(root).unwrap().blocks();
    assert!(matches!(&blocks[0].node, Node::Typst { source, .. } if source == "a"));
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
    tree.tell(root, Msg::Pressed("open".into()));
    assert!(tree.blank(root) && tree.get(root).unwrap().blocks().is_empty());
    assert!(script.told().is_empty() && script.flags.lock().unwrap().is_none());
}

#[test]
fn those_declared_are_owned_and_messages_and_grants_go_only_along_the_tree() {
    let (owner, kid, grandkid) = (Script::default(), Script::default(), Script::default());
    let (mut tree, root) = rooted(&owner, vec![Grant::Models]);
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
    let new = sessions(&tree, root);
    assert!(tree.get(s1).is_none() && new.len() == 1 && new[0] != "s1", "the last closed, a new one's started");
    assert_eq!(tree.shown(), tree.child(root, &new[0]));
}

#[test]
fn a_new_session_is_not_opened_over_a_blank_one() {
    let mut tree = tree();
    chat(&mut tree);
    let root = tree.open_manager();
    key(&mut tree, "cmd-t");
    assert_eq!(sessions(&tree, root), ["s1"], "not over a blank one");
    let s1 = tree.child(root, "s1").unwrap();
    tree.tell(s1, Msg::Typed { field: "prompt".into(), text: "hi".into() });
    key(&mut tree, "cmd-t");
    let new = sessions(&tree, root).into_iter().find(|name| name != "s1").expect("a new one");
    let new = tree.child(root, &new).unwrap();
    assert_eq!(tree.shown(), Some(new));
    assert!(tree.get(new).unwrap().ui().is_some());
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
    assert_eq!(saved["children"], serde_json::json!([{ "id": "k", "session": kid_session }]));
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

#[test]
fn files_are_read_and_written_only_with_the_grant_and_a_wake_comes() {
    let path = std::env::temp_dir().join(format!("tau-test-file-{}.typ", std::process::id()));
    let file = path.display().to_string();
    let script = Script::default();
    let (mut tree, root) = rooted(&script, vec![]);
    go(&mut tree, root, &script, vec![Cmd::Read(file.clone())], None);
    assert!(script.told().iter().any(|msg| matches!(msg, Msg::Failed(why) if why.contains("files"))));
    let (mut tree, root) = rooted(&script, vec![Grant::Files]);
    go(&mut tree, root, &script, vec![Cmd::Write { path: file.clone(), text: "= Hi".into() }, Cmd::Read(file.clone())], None);
    assert!(script.was_told(&Msg::Wrote { path: file.clone(), done: Ok(()) }));
    assert!(script.was_told(&Msg::Read { path: file.clone(), text: Ok("= Hi".into()) }));
    go(&mut tree, root, &script, vec![Cmd::Append { path: file.clone(), text: "!".into() }, Cmd::Read(file.clone())], None);
    assert!(script.was_told(&Msg::Read { path: file.clone(), text: Ok("= Hi!".into()) }));
    let folder = std::env::temp_dir().display().to_string();
    go(&mut tree, root, &script, vec![Cmd::List(folder.clone())], None);
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    let listed = script.told().into_iter().any(|msg| matches!(msg, Msg::Listed { files: Ok(files), .. } if files.iter().any(|f| f.name == name && !f.folder)));
    assert!(listed, "the folder's files, by name");
    go(&mut tree, root, &script, vec![Cmd::Wake { after: 10, tag: "later".into() }], None);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !script.was_told(&Msg::Woke("later".into())) && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(5));
        tree.pump();
    }
    assert!(script.was_told(&Msg::Woke("later".into())));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_session_asked_for_is_opened_by_the_manager_beside_the_one_shown() {
    let mut tree = tree();
    let made = Script::default();
    made.as_plugin(&mut tree, "made");
    let chat = chat(&mut tree);
    let root = tree.open_manager();
    let s1 = tree.child(root, "s1").unwrap();
    go(&mut tree, s1, &chat, vec![Cmd::Start { plugin: "made".into(), props: serde_json::json!({ "path": "/a" }) }], None);
    let started = tree.get(root).unwrap().children.values().map(|child| child.id).find(|&id| tree.get(id).unwrap().plugin() == "made");
    assert!(started.is_some(), "{:?}", names(&tree, root));
    assert_eq!(made.flags.lock().unwrap().clone().unwrap().props, serde_json::json!({ "path": "/a" }));
    assert_eq!(tree.shown(), Some(s1), "beside the one shown");
}
