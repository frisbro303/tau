use std::sync::{Arc, Mutex};

use gpui::Entity;
use tau_host::tree::Opening;
use tau_protocol::{Child as Declared, Cmd, Flags, Plugin, Step, View as Shape};

use super::*;

#[test]
fn what_a_plugin_asks_of_an_editor_is_moved_past_what_was_typed_since() {
    let typed = Changed { from: 4, to: 4, len: 3 };
    assert_eq!([2, 4, 5].map(|at| typed.moved(at)), [2, 4, 8]);
    let replaced = Changed { from: 2, to: 6, len: 1 };
    assert_eq!([1, 3, 6, 9].map(|at| replaced.moved(at)), [1, 3, 3, 6]);
}

#[test]
fn a_dropped_file_is_mentioned_from_home_and_quoted_if_need_be() {
    let home = std::path::Path::new("/Users/me");
    assert_eq!(mention(std::path::Path::new("/Users/me/notes/a.md"), home), "notes/a.md");
    assert_eq!(mention(std::path::Path::new("/tmp/My Shot.png"), home), "\"/tmp/My Shot.png\"");
    assert_eq!(mention(home, home), "/Users/me");
}

/// A plugin for the tests: it keeps what it's told, is as `shape` says, and pressed "go", asks
/// for what's in `asks`.
#[derive(Clone, Default)]
struct Script {
    told: Arc<Mutex<Vec<Msg>>>,
    asks: Arc<Mutex<Vec<Cmd>>>,
    shape: Arc<Mutex<Shape>>,
}

impl Script {
    fn told(&self) -> Vec<Msg> {
        self.told.lock().unwrap().clone()
    }

    fn was_told(&self, msg: &Msg) -> bool {
        self.told.lock().unwrap().contains(msg)
    }
}

struct Scripted(Script);

impl Plugin for Scripted {
    fn name(&self) -> &str {
        "scripted"
    }

    fn init(&mut self, _: Flags, _: u64) -> Step {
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
        None
    }
}

/// The window, its root showing one session, of `make`'s plugin: and the session.
fn session(make: impl Fn() -> Box<dyn Plugin + Send> + 'static, threads: bool, cx: &mut gpui::TestAppContext) -> (Entity<Tau>, Id, &mut gpui::VisualTestContext) {
    cx.update(|cx| {
        crate::theme::install(gpui::WindowAppearance::Dark, cx);
        crate::ui::text_field::bind_keys(cx);
        bind_keys(cx, &[]);
    });
    let holder = Script::default();
    let declared = Declared { id: "s".into(), plugin: "session".into(), ..Declared::default() };
    *holder.shape.lock().unwrap() = Shape { ui: Some(Node::Child { id: "s".into(), beside: vec![] }), children: vec![declared], ..Shape::default() };
    let (tau, cx) = cx.add_window_view(|window, cx| {
        let (wake, woken) = futures::channel::mpsc::unbounded();
        let mut tree = Tree::new(None, threads, move || drop(wake.unbounded_send(())));
        tree.provide("session", make);
        tree.open_root(Opening::of(Box::new(Scripted(holder.clone()))));
        let mut tau = Tau::with(tree, woken, window, cx);
        tau.flush(window, cx);
        tau
    });
    cx.run_until_parked();
    let at = tau.read_with(cx, |tau, _| tau.tree.shown()).expect("shown");
    (tau, at, cx)
}

fn scripted<'a>(script: &Script, cx: &'a mut gpui::TestAppContext) -> (Entity<Tau>, Id, &'a mut gpui::VisualTestContext) {
    let script = script.clone();
    session(move || Box::new(Scripted(script.clone())), false, cx)
}

/// It's pressed "go": it asks for `cmds`, and is as `shape` says, if it says.
fn go(tau: &Entity<Tau>, at: Id, script: &Script, cmds: Vec<Cmd>, shape: Option<Shape>, cx: &mut gpui::VisualTestContext) {
    script.asks.lock().unwrap().extend(cmds);
    if let Some(shape) = shape {
        *script.shape.lock().unwrap() = shape;
    }
    tau.update_in(cx, |tau, window, cx| Host::press(tau, at, "go".into(), false, window, cx));
    cx.run_until_parked();
}

fn laid(ui: Node) -> Option<Shape> {
    Some(Shape { ui: Some(ui), ..Shape::default() })
}

#[gpui::test]
fn what_a_plugin_shows_is_drawn_and_what_happens_in_it_is_told(cx: &mut gpui::TestAppContext) {
    let script = Script::default();
    let text = |text: &str| Node::Text(Text { text: text.into(), ..Text::default() });
    let all = Node::Row {
        children: vec![
            text("name"),
            Node::Code { text: "ls".into(), lang: None, tone: Tone::Accent },
            Node::Since { before: "for ".into(), at: 0, tone: Tone::Dim },
            Node::Button { label: "go".into(), press: "go".into() },
        ],
        gap: 8,
        center: true,
    };
    let framed = Node::Frame(Frame {
        children: vec![all.clone(), Node::Typst("*a*".into()), Node::Diff { text: "+a".into(), lang: None }],
        press: Some("open".into()),
        ..Default::default()
    });
    let ui = Node::Column(vec![
        Node::Blocks { empty: Some(Box::new(text("τ"))) },
        Node::Frame(Frame { children: vec![all.clone(), Node::Field { id: "say".into(), placeholder: "Say…".into() }], rule: Some(Tone::Border), ..Default::default() }),
        Node::Row { children: vec![Node::Beside, all], gap: 8, center: true },
    ]);
    let blocks = vec![tau_sdk::block(7, framed, true), tau_sdk::block(8, Node::Typst("bc".into()), true)];
    *script.shape.lock().unwrap() = Shape { ui: Some(ui), blocks, ..Shape::default() };
    let (tau, at, cx) = scripted(&script, cx);
    cx.run_until_parked();
    tau.update_in(cx, |tau, window, cx| {
        assert!(tau.screens[&at].slots.contains_key(&8), "drawn");
        Host::press(tau, at, "open".into(), false, window, cx);
        let View::Line(say) = &tau.screens[&at].fields["say"].view else { panic!() };
        say.clone().update(cx, |field, cx| field.insert("hi", cx));
    });
    cx.run_until_parked();
    assert!(script.was_told(&Msg::Pressed("open".into())));
    assert!(script.was_told(&Msg::Typed { field: "say".into(), text: "hi".into() }));
}

#[gpui::test]
fn a_field_floating_over_a_session_has_its_own_enter_and_escape(cx: &mut gpui::TestAppContext) {
    let script = Script::default();
    let field = Node::Field { id: "ask".into(), placeholder: String::new() };
    *script.shape.lock().unwrap() = laid(Node::Over { under: Box::new(Node::Blocks { empty: None }), over: Box::new(field) }).unwrap();
    let (_, _, cx) = scripted(&script, cx);
    cx.simulate_keystrokes("x enter escape");
    let told = script.told();
    assert!(told.iter().any(|msg| matches!(msg, Msg::Entered { field, .. } if field == "ask")), "{told:?}");
    assert!(told.contains(&Msg::Key { field: Some("ask".into()), key: Key::Escape }), "{told:?}");
}

#[gpui::test]
fn one_with_no_field_is_told_its_keys_but_not_those_with_cmd(cx: &mut gpui::TestAppContext) {
    let script = Script::default();
    *script.shape.lock().unwrap() = laid(Node::Blocks { empty: None }).unwrap();
    let (_, _, cx) = scripted(&script, cx);
    cx.simulate_keystrokes("g space shift-a enter tab up left cmd-g");
    let keys: Vec<Key> = script.told().into_iter().filter_map(|msg| if let Msg::Key { field: None, key } = msg { Some(key) } else { None }).collect();
    assert_eq!(keys, [Key::Char('g'), Key::Char(' '), Key::Char('A'), Key::Enter, Key::Tab, Key::Up, Key::Left]);
}

#[gpui::test]
fn a_line_set_by_a_plugin_behind_what_was_typed_keeps_what_was_typed(cx: &mut gpui::TestAppContext) {
    let script = Script::default();
    *script.shape.lock().unwrap() = laid(Node::Field { id: "say".into(), placeholder: String::new() }).unwrap();
    let (tau, at, cx) = scripted(&script, cx);
    tau.update_in(cx, |tau, window, cx| {
        let sent = tau.tree.tell(at, Msg::Pressed("later".into()));
        tau.screen(at, cx).unanswered.push((sent + 5, "say".into(), None));
        let set = |text: &str| Cmd::SetField { id: "say".into(), text: text.into() };
        tau.apply(Out::Screen { at, since: 0, cmd: set("stale") }, &mut vec![], window, cx);
        assert_eq!(tau.screens[&at].fields["say"].view.text(cx), "", "typed since: not set");
        tau.screen(at, cx).unanswered.clear();
        tau.apply(Out::Screen { at, since: 9, cmd: set("now") }, &mut vec![], window, cx);
        assert_eq!(tau.screens[&at].fields["say"].view.text(cx), "now");
    });
}

/// Keeps what it's told; pressed "late", it waits, then appends "!" to the editor's text as it
/// had it.
struct Late(Arc<Mutex<Vec<Msg>>>, Arc<Mutex<String>>);

impl Plugin for Late {
    fn name(&self) -> &str {
        "late"
    }

    fn init(&mut self, _: Flags, _: u64) -> Step {
        let editor = Node::Editor(tau_protocol::Editor { id: "text".into(), ..Default::default() });
        Step { cmds: vec![], view: laid(editor) }
    }

    fn update(&mut self, msg: Msg, _: u64) -> Step {
        self.0.lock().unwrap().push(msg.clone());
        let mut text = self.1.lock().unwrap();
        let cmds = match msg {
            Msg::Edited { from, to, text: typed, .. } => {
                text.replace_range(from..to, &typed);
                vec![]
            }
            Msg::Pressed(what) if what == "late" => {
                std::thread::sleep(std::time::Duration::from_millis(150));
                let end = text.len();
                text.push('!');
                vec![Cmd::Edit { id: "text".into(), from: end, to: end, text: "!".into() }]
            }
            _ => vec![],
        };
        Step { cmds, view: None }
    }

    fn save(&self) -> Option<String> {
        None
    }
}

#[gpui::test]
fn a_plugin_answering_late_on_its_thread_has_its_edit_moved_past_what_was_typed(cx: &mut gpui::TestAppContext) {
    let (told, copy) = (Arc::new(Mutex::new(vec![])), Arc::new(Mutex::new(String::new())));
    let (made_told, made_copy) = (told.clone(), copy.clone());
    let (tau, at, cx) = session(move || Box::new(Late(made_told.clone(), made_copy.clone())), true, cx);
    let started = std::time::Instant::now();
    let editor = loop {
        let editor = tau.read_with(cx, |tau, _| match tau.screens.get(&at).and_then(|screen| screen.fields.get("text")) {
            Some(Field { view: View::Text(editor), .. }) => Some(editor.clone()),
            _ => None,
        });
        if let Some(editor) = editor {
            break editor;
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "never laid out");
        std::thread::sleep(std::time::Duration::from_millis(10));
        cx.run_until_parked();
    };
    editor.update(cx, |editor, cx| editor.typed_at(0, "abc", cx));
    cx.run_until_parked();
    tau.update_in(cx, |tau, window, cx| {
        Host::press(tau, at, "late".into(), false, window, cx);
        editor.update(cx, |editor, cx| editor.typed_at(0, "123", cx));
    });
    while !editor.read_with(cx, |editor, _| editor.text().contains('!')) {
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "it never answered");
        std::thread::sleep(std::time::Duration::from_millis(10));
        cx.run_until_parked();
    }
    assert_eq!(editor.read_with(cx, |editor, _| editor.text().to_string()), "123abc!", "its \"end\" was before what was typed since: {:?}", told.lock().unwrap());
    while copy.lock().unwrap().as_str() != "123abc!" {
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "its copy is {:?}", copy.lock().unwrap());
        std::thread::sleep(std::time::Duration::from_millis(10));
        cx.run_until_parked();
    }
}

#[gpui::test]
fn what_is_typed_goes_to_the_field_last_asked_for_or_come_and_back_when_it_goes(cx: &mut gpui::TestAppContext) {
    let script = Script::default();
    let field = |id: &str| Node::Field { id: id.into(), placeholder: String::new() };
    let column = |ids: &[&str]| laid(Node::Column(ids.iter().map(|id| field(id)).collect()));
    *script.shape.lock().unwrap() = column(&["prompt"]).unwrap();
    let (tau, at, cx) = scripted(&script, cx);
    let typing_in = |tau: &Entity<Tau>, cx: &mut gpui::VisualTestContext| {
        tau.update_in(cx, |tau, window, cx| {
            let screen = &tau.screens[&at];
            let focused: Vec<&String> = screen
                .fields
                .iter()
                .filter(|(_, f)| matches!(&f.view, View::Line(l) if gpui::Focusable::focus_handle(l.read(cx), cx).is_focused(window)))
                .map(|(id, _)| id)
                .collect();
            assert_eq!(focused.len(), 1, "one field takes what's typed");
            (screen.focus_order.last().cloned(), focused[0].clone())
        })
    };
    assert_eq!(typing_in(&tau, cx), (Some("prompt".into()), "prompt".into()));
    go(&tau, at, &script, vec![], column(&["prompt", "box"]), cx);
    assert_eq!(typing_in(&tau, cx).1, "box", "the one that came");
    go(&tau, at, &script, vec![Cmd::FocusField("prompt".into())], None, cx);
    assert_eq!(typing_in(&tau, cx).1, "prompt", "the one asked for");
    go(&tau, at, &script, vec![Cmd::FocusField("box".into())], None, cx);
    go(&tau, at, &script, vec![], column(&["prompt"]), cx);
    assert_eq!(typing_in(&tau, cx), (Some("prompt".into()), "prompt".into()), "gone, the one before takes it back");
}

#[gpui::test]
fn the_managers_finder_floats_over_the_window_and_goes_with_escape(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        crate::theme::install(gpui::WindowAppearance::Dark, cx);
        crate::ui::text_field::bind_keys(cx);
        bind_keys(cx, &[]);
    });
    let chat = Script::default();
    *chat.shape.lock().unwrap() = laid(Node::Field { id: "prompt".into(), placeholder: String::new() }).unwrap();
    let (tau, cx) = cx.add_window_view(|window, cx| {
        let (wake, woken) = futures::channel::mpsc::unbounded();
        let mut tree = Tree::new(None, false, move || drop(wake.unbounded_send(())));
        let made = chat.clone();
        tree.provide("chat", move || Box::new(Scripted(made.clone())));
        tree.open_manager();
        let mut tau = Tau::with(tree, woken, window, cx);
        tau.flush(window, cx);
        tau
    });
    cx.run_until_parked();
    tau.update_in(cx, |tau, window, cx| {
        let root = tau.tree.root();
        let s1 = tau.tree.child(root, "s1").expect("a chat");
        assert_eq!(tau.tree.shown(), Some(s1));
        assert!(tau.screens[&s1].fields.contains_key("prompt"));
        tau.key(root, Key::Shortcut("cmd-p".into()), window, cx);
        assert!(tau.overlaid(root) && tau.screens[&root].fields.contains_key("find"));
        tau.key(root, Key::Escape, window, cx);
        assert!(!tau.overlaid(root));
    });
}
