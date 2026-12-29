use std::sync::{Arc, Mutex};

use gpui::Entity;
use tau_host::tree::{Opening, Out};
use tau_protocol::{Child as Declared, Cmd, Flags, Plugin, Step, View as Shape, div};

use super::fields::View;
use super::*;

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

    fn save(&self) -> Option<serde_json::Value> {
        None
    }
}

/// The window, its root showing one session, of `make`'s plugin: and the session.
fn session(
    make: impl Fn() -> Box<dyn Plugin + Send> + 'static,
    threads: bool,
    cx: &mut gpui::TestAppContext,
) -> (Entity<Tau>, Id, &mut gpui::VisualTestContext) {
    cx.update(|cx| {
        crate::theme::install(gpui::WindowAppearance::Dark, cx);
        crate::ui::text_field::bind_keys(cx);
        bind_keys(cx, &[]);
    });
    let holder = Script::default();
    let declared = Declared { id: "s".into(), plugin: "session".into(), ..Declared::default() };
    *holder.shape.lock().unwrap() = Shape { ui: Some(Node::Child { id: "s".into() }), children: vec![declared], ..Shape::default() };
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
    tau.update_in(cx, |tau, window, cx| Host::press(tau, at, "go".into(), window, cx));
    cx.run_until_parked();
}

fn laid(ui: Node) -> Option<Shape> {
    Some(Shape { ui: Some(ui), ..Shape::default() })
}

#[gpui::test]
fn what_a_plugin_shows_is_drawn_and_what_happens_in_it_is_told(cx: &mut gpui::TestAppContext) {
    let script = Script::default();
    let all = div()
        .row()
        .gap(8)
        .center()
        .child(text("name"))
        .child(Node::Typst { source: "#raw(\"ls\")".into(), whole: true })
        .child(Node::Clock { since: 0 })
        .child(div().child(text("go")).press("go").hover(Color::User));
    let framed = div().child(all.clone()).child(Node::Typst { source: "*a*".into(), whole: false }).press("open").fill(Color::Passed);
    let ui = div()
        .grow()
        .child(Node::Blocks { empty: Some(Box::new(text("τ").size(44).into())) })
        .child(div().child(all.clone()).child(Node::Field { id: "say".into(), placeholder: "Say…".into() }).rule(Color::Border))
        .child(div().row().child(all).child(div().child(text("floating")).float(40)))
        .child(drawn())
        .into();
    let blocks = vec![tau_sdk::block(7, framed.into(), true), tau_sdk::block(8, Node::Typst { source: "bc".into(), whole: false }, true)];
    *script.shape.lock().unwrap() = Shape { ui: Some(ui), blocks, ..Shape::default() };
    let (tau, at, cx) = scripted(&script, cx);
    cx.run_until_parked();
    tau.update_in(cx, |tau, window, cx| {
        assert!(tau.screens[&at].slots.contains_key(&8), "drawn");
        Host::press(tau, at, "open".into(), window, cx);
        tau.screens[&at].fields["say"].view.line().unwrap().clone().update(cx, |field, cx| field.insert("hi", cx));
    });
    cx.run_until_parked();
    assert!(script.was_told(&Msg::Pressed("open".into())));
    assert!(script.was_told(&Msg::Typed { field: "say".into(), text: "hi".into() }));
}

#[gpui::test]
fn a_field_floating_over_a_session_has_its_own_enter_and_escape(cx: &mut gpui::TestAppContext) {
    let script = Script::default();
    let field = Node::Field { id: "ask".into(), placeholder: String::new() };
    *script.shape.lock().unwrap() = laid(div().grow().child(Node::Blocks { empty: None }).child(div().child(field).float(40)).into()).unwrap();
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
fn what_is_typed_away_from_its_field_goes_into_it(cx: &mut gpui::TestAppContext) {
    let script = Script::default();
    *script.shape.lock().unwrap() =
        laid(div().grow().child(Node::Blocks { empty: None }).child(Node::Field { id: "say".into(), placeholder: String::new() }).into()).unwrap();
    let (tau, at, cx) = scripted(&script, cx);
    tau.update_in(cx, |tau, window, cx| tau.take_keys(at, window, cx));
    cx.simulate_keystrokes("h i enter");
    tau.update_in(cx, |tau, window, cx| {
        assert!(tau.screens[&at].fields["say"].view.focused(window, cx), "it has the keys now");
    });
    let told = script.told();
    assert!(told.iter().any(|msg| matches!(msg, Msg::Entered { field, text, .. } if field == "say" && text == "hi")), "{told:?}");
    assert!(!told.iter().any(|msg| matches!(msg, Msg::Key { field: None, .. })), "{told:?}");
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

/// Pressed "late", it waits, then sets its field: as it had it, before what's typed since.
struct Late;

impl Plugin for Late {
    fn name(&self) -> &str {
        "late"
    }

    fn init(&mut self, _: Flags, _: u64) -> Step {
        Step { cmds: vec![], view: laid(Node::Field { id: "say".into(), placeholder: String::new() }) }
    }

    fn update(&mut self, msg: Msg, _: u64) -> Step {
        let cmds = match msg {
            Msg::Pressed(what) if what == "late" => {
                std::thread::sleep(std::time::Duration::from_millis(150));
                vec![Cmd::SetField { id: "say".into(), text: "late".into() }, Cmd::SetField { id: "done".into(), text: String::new() }]
            }
            _ => vec![],
        };
        Step { cmds, view: None }
    }

    fn save(&self) -> Option<serde_json::Value> {
        None
    }
}

#[gpui::test]
fn a_plugin_answering_late_on_its_thread_leaves_what_was_typed_since(cx: &mut gpui::TestAppContext) {
    cx.executor().allow_parking();
    let (tau, at, cx) = session(|| Box::new(Late), true, cx);
    let started = std::time::Instant::now();
    let line = loop {
        if let Some(field) =
            tau.read_with(cx, |tau, _| tau.screens.get(&at).and_then(|screen| screen.fields.get("say")).and_then(|field| field.view.line().cloned()))
        {
            break field;
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "never laid out");
        std::thread::sleep(std::time::Duration::from_millis(10));
        cx.run_until_parked();
    };
    tau.update_in(cx, |tau, window, cx| {
        Host::press(tau, at, "late".into(), window, cx);
        line.update(cx, |line, cx| line.insert("typed", cx));
    });
    while tau.read_with(cx, |tau, _| !tau.screens[&at].unanswered.is_empty()) {
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "it never answered");
        std::thread::sleep(std::time::Duration::from_millis(10));
        cx.run_until_parked();
    }
    assert_eq!(line.read_with(cx, |line, _| line.text().to_string()), "typed");
}

#[gpui::test]
fn what_is_typed_goes_to_the_field_last_asked_for_or_come_and_back_when_it_goes(cx: &mut gpui::TestAppContext) {
    let script = Script::default();
    let field = |id: &str| Node::Field { id: id.into(), placeholder: String::new() };
    let column = |ids: &[&str]| laid(div().grow().children(ids.iter().map(|id| field(id))).into());
    *script.shape.lock().unwrap() = column(&["prompt"]).unwrap();
    let (tau, at, cx) = scripted(&script, cx);
    let typing_in = |tau: &Entity<Tau>, cx: &mut gpui::VisualTestContext| {
        tau.update_in(cx, |tau, window, cx| {
            let screen = &tau.screens[&at];
            let focused: Vec<&String> = screen.fields.iter().filter(|(_, f)| f.view.focused(window, cx)).map(|(id, _)| id).collect();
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

#[test]
fn what_a_plugin_asks_of_an_editor_is_moved_past_what_was_typed_since() {
    let typed = Changed { from: 4, to: 4, len: 3 };
    assert_eq!([2, 4, 5].map(|at| typed.moved(at)), [2, 4, 8]);
    let replaced = Changed { from: 2, to: 6, len: 1 };
    assert_eq!([1, 3, 6, 9].map(|at| replaced.moved(at)), [1, 3, 3, 6]);
}

/// Keeps a copy of its editor's text; pressed "late", it waits, then appends "!" to the text as
/// it had it.
struct Writer(Arc<Mutex<String>>);

impl Plugin for Writer {
    fn name(&self) -> &str {
        "writer"
    }

    fn init(&mut self, _: Flags, _: u64) -> Step {
        Step { cmds: vec![], view: laid(Node::Editor(tau_protocol::Editor { id: "text".into(), ..Default::default() })) }
    }

    fn update(&mut self, msg: Msg, _: u64) -> Step {
        let mut text = self.0.lock().unwrap();
        let cmds = match msg {
            Msg::Edited { from, to, text: typed, .. } => {
                let to = to.min(text.len());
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

    fn save(&self) -> Option<serde_json::Value> {
        None
    }
}

#[gpui::test]
fn a_plugin_answering_late_on_its_thread_has_its_edit_moved_past_what_was_typed(cx: &mut gpui::TestAppContext) {
    cx.executor().allow_parking();
    let copy = Arc::new(Mutex::new(String::new()));
    let made = copy.clone();
    let (tau, at, cx) = session(move || Box::new(Writer(made.clone())), true, cx);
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
        Host::press(tau, at, "late".into(), window, cx);
        editor.update(cx, |editor, cx| editor.typed_at(0, "123", cx));
    });
    while !editor.read_with(cx, |editor, _| editor.text().contains('!')) {
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "never edited");
        std::thread::sleep(std::time::Duration::from_millis(10));
        cx.run_until_parked();
    }
    assert_eq!(editor.read_with(cx, |editor, _| editor.text().to_string()), "123abc!", "its \"end\" was before what was typed since");
    while copy.lock().unwrap().as_str() != "123abc!" {
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "its copy is {:?}", copy.lock().unwrap());
        std::thread::sleep(std::time::Duration::from_millis(10));
        cx.run_until_parked();
    }
}

struct Steady(Script);

impl Plugin for Steady {
    fn name(&self) -> &str {
        "steady"
    }

    fn init(&mut self, _: Flags, _: u64) -> Step {
        Step { cmds: vec![], view: Some(self.0.shape.lock().unwrap().clone()) }
    }

    fn update(&mut self, msg: Msg, _: u64) -> Step {
        self.0.told.lock().unwrap().push(msg);
        Step { cmds: vec![], view: Some(self.0.shape.lock().unwrap().clone()) }
    }

    fn save(&self) -> Option<serde_json::Value> {
        None
    }
}

#[gpui::test]
fn typing_in_a_long_conversation_leaves_where_it_is_scrolled(cx: &mut gpui::TestAppContext) {
    let script = Script::default();
    let ui = div().grow().child(Node::Blocks { empty: None }).child(Node::Field { id: "say".into(), placeholder: String::new() }).into();
    let blocks = (0..300u64)
        .map(|ix| {
            let words = "word ".repeat(1 + (ix as usize * 37) % 90);
            let node: Node = match ix % 3 {
                0 => div().pad(12, 8).child(text(format!("{ix} {words}"))).into(),
                1 => Node::Typst { source: format!("= Part {ix}\n\n{words}\n\n- one\n- two\n\n```rust\nfn f() {{}}\n```"), whole: false },
                _ => div().pad(4, 0).child(Node::Typst { source: format!("$ sum_(i=1)^{ix} x_i $ and {words}"), whole: true }).into(),
            };
            tau_sdk::block(ix, node, false)
        })
        .collect();
    *script.shape.lock().unwrap() = Shape { ui: Some(ui), blocks, ..Shape::default() };
    let steady = script.clone();
    let (tau, at, cx) = session(move || Box::new(Steady(steady.clone())), false, cx);
    for _ in 0..5 {
        cx.run_until_parked();
        tau.update_in(cx, |_, window, _| window.refresh());
    }
    let offset = |tau: &Entity<Tau>, cx: &mut gpui::VisualTestContext| tau.read_with(cx, |tau, _| tau.screens[&at].scroll.offset().y);
    tau.update_in(cx, |tau, window, cx| tau.take_keys(at, window, cx));
    for place in ["bottom", "middle"] {
        tau.update_in(cx, |tau, window, _| {
            let scroll = &tau.screens[&at].scroll;
            match place {
                "bottom" => scroll.scroll_to_bottom(),
                _ => scroll.set_offset(gpui::point(px(0.), -scroll.max_offset().y / 2.)),
            }
            window.refresh();
        });
        for _ in 0..40 {
            cx.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(20));
            tau.update_in(cx, |_, window, _| window.refresh());
        }
        let start = offset(&tau, cx);
        let mut seen = vec![start];
        for key in ["a", "b", "c", "d", "e", "f"] {
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
            seen.push(offset(&tau, cx));
        }
        assert!(seen.iter().all(|y| (*y - start).abs() < px(1.)), "{place}: {seen:?}");
    }
}

fn drawn() -> tau_protocol::Div {
    use tau_protocol::{Anchor, Format, Paint, Segment, Shape, Source, Stroke, ViewBox, canvas, image, rich, span};
    let line = Stroke { paint: Paint::Theme(Color::Accent), width: 2., dashed: true };
    let shapes = [
        Shape::Rect { x: 0., y: 0., width: 40., height: 20., radius: 4., fill: Some(Paint::Rgba(0xff00_00ff)), stroke: Some(line) },
        Shape::Circle { x: 60., y: 10., r: 10., fill: None, stroke: Some(line) },
        Shape::Path {
            segments: vec![
                Segment::Move { x: 0., y: 30. },
                Segment::Quad { cx: 50., cy: 0., x: 100., y: 30. },
                Segment::Cubic { c1x: 80., c1y: 40., c2x: 20., c2y: 40., x: 0., y: 30. },
            ],
            closed: true,
            fill: Some(Color::Surface.into()),
            stroke: Some(line),
        },
        Shape::Text { x: 50., y: 38., text: "τ".into(), size: 8., color: Color::Foreground.into(), anchor: Anchor::Middle, font: None, weight: Some(700) },
    ];
    let pixel = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
    div()
        .row()
        .gap(8)
        .child(rich([span("plain "), span("bold").bold(), span(" code").mono().fill(Color::Surface), span(" go").underline().press("go")]).grow())
        .child(canvas(Some(ViewBox { x: 0., y: 0., width: 100., height: 40. }), shapes).width(100))
        .child(image(Source::Bytes { format: Format::Png, base64: pixel.into() }).width(16).style(|s| s.height = Some(tau_protocol::Length::Px(16.))))
        .child(image(Source::Path("~/nowhere.png".into())).width(16))
}

#[gpui::test]
fn a_box_is_told_where_it_is_pressed_dragged_and_scrolled_and_its_keys(cx: &mut gpui::TestAppContext) {
    use gpui::{Modifiers, MouseButton, point, px};
    use tau_protocol::Pointer;
    let script = Script::default();
    let area = div()
        .grow()
        .on_drag("pen")
        .on_wheel("zoom")
        .on_secondary("menu")
        .on_double("open")
        .on_hover("near")
        .on_keys("keys")
        .on_pan("slide")
        .child(text("draw here"));
    *script.shape.lock().unwrap() = laid(div().grow().child(area).into()).unwrap();
    let (_, _, cx) = scripted(&script, cx);
    let at = point(px(300.), px(300.));
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(at + point(px(28.), px(0.)), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at + point(px(28.), px(0.)), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(14.))),
        touch_phase: gpui::TouchPhase::Started,
        ..Default::default()
    });
    cx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(point(px(-40.), px(2.))),
        touch_phase: gpui::TouchPhase::Moved,
        ..Default::default()
    });
    cx.simulate_keystrokes("k");
    cx.run_until_parked();
    let told = script.told();
    let panned: Vec<f32> = told
        .iter()
        .filter_map(|msg| match msg {
            Msg::Pointer { tag, what: Pointer::Pan { dx }, .. } if tag == "slide" => Some(*dx),
            _ => None,
        })
        .collect();
    assert!(panned.len() == 1 && panned[0] < 0. && panned[0] > -0.5, "a sideways scroll only, as a share: {panned:?}");
    let pointed = |tag: &str, what: Pointer| {
        told.iter().find_map(|msg| match msg {
            Msg::Pointer { tag: had, what: was, x, y } if had == tag && *was == what => Some((*x, *y)),
            _ => None,
        })
    };
    let down = pointed("pen", Pointer::Down).unwrap_or_else(|| panic!("{told:?}"));
    let moved = pointed("pen", Pointer::Move).unwrap_or_else(|| panic!("{told:?}"));
    assert!((moved.0 - down.0 - 2.).abs() < 1e-3 && moved.1 == down.1, "in rems: {down:?} {moved:?}");
    assert!(pointed("pen", Pointer::Up).is_some() && pointed("menu", Pointer::Secondary).is_some() && pointed("near", Pointer::Enter).is_some(), "{told:?}");
    assert_eq!(pointed("open", Pointer::Double), None);
    assert!(
        told.iter().any(|msg| matches!(msg, Msg::Pointer { tag, what: Pointer::Wheel { dy, .. }, .. } if tag == "zoom" && (*dy - 1.).abs() < 1e-3)),
        "{told:?}"
    );
    assert!(told.contains(&Msg::Key { field: Some("keys".into()), key: Key::Char('k') }), "focused by the press: {told:?}");
}

#[gpui::test]
fn a_canvas_is_told_where_it_is_pressed_in_its_own_units(cx: &mut gpui::TestAppContext) {
    use gpui::{Modifiers, MouseButton, point, px};
    use tau_protocol::{Pointer, ViewBox, canvas};
    let script = Script::default();
    let drawn =
        canvas(Some(ViewBox { x: -1., y: -1., width: 2., height: 2. }), []).press("at").grow().style(|s| s.height = Some(tau_protocol::Length::Percent(100.)));
    *script.shape.lock().unwrap() = laid(div().grow().child(drawn).into()).unwrap();
    let (_, _, cx) = scripted(&script, cx);
    let size = cx.update(|window, _| window.viewport_size());
    cx.simulate_mouse_down(point(size.width / 2., size.height - px(4.)), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    let told = script.told();
    let pressed = told.iter().find_map(|msg| match msg {
        Msg::Pointer { tag, what: Pointer::Press, x, y } if tag == "at" => Some((*x, *y)),
        _ => None,
    });
    let (x, y) = pressed.unwrap_or_else(|| panic!("{told:?}"));
    assert!(x.abs() < 0.2 && (-1.0..=1.0).contains(&y), "the view box's middle is 0: {x} {y}");
}

#[gpui::test]
fn a_box_that_scrolls_keeps_where_it_is_and_goes_where_it_is_told(cx: &mut gpui::TestAppContext) {
    use tau_protocol::{Length, Overflow, Scroll};
    let script = Script::default();
    let list = div().id("list").style(|s| {
        s.overflow_y = Some(Overflow::Scroll);
        s.height = Some(Length::Px(100.));
    });
    let list = list.children((0..60).map(|i| text(format!("line {i}"))));
    *script.shape.lock().unwrap() = laid(div().grow().child(list).child(div().child(text("go")).press("go")).into()).unwrap();
    let (tau, at, cx) = scripted(&script, cx);
    go(&tau, at, &script, vec![Cmd::ScrollIn { id: "list".into(), to: Scroll::End }], None, cx);
    let offset = tau.read_with(cx, |tau, _| tau.screens[&at].scrolls.borrow()["list"].offset().y);
    assert!(offset < gpui::px(-500.), "at its end: {offset:?}");
    go(&tau, at, &script, vec![Cmd::ScrollIn { id: "list".into(), to: Scroll::Top }], None, cx);
    assert_eq!(tau.read_with(cx, |tau, _| tau.screens[&at].scrolls.borrow()["list"].offset().y), gpui::px(0.));
}

struct Threaded {
    told: Arc<Mutex<Vec<Msg>>>,
    open: bool,
}

impl Threaded {
    fn shape(&self) -> Shape {
        let field = self.open.then(|| Node::Field { id: "ask".into(), placeholder: String::new() });
        let page = div().child(text("page")).children(field);
        let blocks = vec![tau_protocol::Shown { id: 1, growing: false, node: Some(page.into()) }];
        Shape { ui: Some(div().grow().child(div().grow().on_keys("keys").child(Node::Blocks { empty: None })).into()), blocks, ..Shape::default() }
    }
}

impl Plugin for Threaded {
    fn name(&self) -> &str {
        "threaded"
    }

    fn init(&mut self, _: Flags, _: u64) -> Step {
        Step { cmds: vec![Cmd::FocusField("keys".into())], view: Some(self.shape()) }
    }

    fn update(&mut self, msg: Msg, _: u64) -> Step {
        self.told.lock().unwrap().push(msg.clone());
        let focus = match msg {
            Msg::Key { field: Some(field), key: Key::Enter } if field == "keys" => "ask",
            Msg::Key { field: Some(field), key: Key::Escape } if field == "ask" => "keys",
            _ => return Step::default(),
        };
        self.open = focus == "ask";
        Step { cmds: vec![Cmd::FocusField(focus.into())], view: Some(self.shape()) }
    }

    fn save(&self) -> Option<serde_json::Value> {
        None
    }
}

#[gpui::test]
fn a_field_in_a_block_gone_with_escape_gives_the_keys_back_to_its_box(cx: &mut gpui::TestAppContext) {
    let told = Arc::new(Mutex::new(vec![]));
    let kept = told.clone();
    let (_, _, cx) = session(move || Box::new(Threaded { told: kept.clone(), open: false }), false, cx);
    cx.simulate_keystrokes("j enter x escape");
    cx.run_until_parked();
    cx.simulate_keystrokes("k escape");
    cx.run_until_parked();
    let told = told.lock().unwrap().clone();
    assert!(told.ends_with(&[Msg::Key { field: Some("keys".into()), key: Key::Escape }]), "{told:?}");
    assert!(told.contains(&Msg::Key { field: Some("keys".into()), key: Key::Char('j') }), "{told:?}");
    assert!(told.contains(&Msg::Typed { field: "ask".into(), text: "x".into() }), "{told:?}");
    assert!(told.contains(&Msg::Key { field: Some("keys".into()), key: Key::Char('k') }), "{told:?}");
}
