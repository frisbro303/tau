use std::sync::{Arc, Mutex};

use tau_protocol::{Flags, Shown, Step, View as Shape};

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
    fn as_plugin(&self, name: &str) -> &Self {
        let (made, name) = (self.clone(), name.to_string());
        tree::MADE.with_borrow_mut(|all| all.insert(name.clone(), Box::new(move || Box::new(Scripted(made.clone(), name.clone())))));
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

fn opened(script: &Script, given: Vec<Grant>) -> Opening {
    Opening { given, ..Opening::of(script.plugin()) }
}

/// It's pressed "go": it asks for `cmds`, and is as `shape` says, if it says.
fn go(surface: &Entity<Surface>, script: &Script, cmds: Vec<Cmd>, shape: Option<Shape>, cx: &mut gpui::VisualTestContext) {
    script.asks.lock().unwrap().extend(cmds);
    if let Some(shape) = shape {
        *script.shape.lock().unwrap() = shape;
    }
    surface.update_in(cx, |surface, window, cx| Host::press(surface, "go".into(), false, window, cx));
    cx.run_until_parked();
}

fn owning(children: Vec<Declared>) -> Shape {
    Shape { children, ..Shape::default() }
}

fn declared(id: &str, plugin: &str, grants: Vec<Grant>) -> Declared {
    Declared { id: id.into(), plugin: plugin.into(), grants, ..Declared::default() }
}

fn child_of(surface: &Entity<Surface>, id: &str, cx: &mut gpui::VisualTestContext) -> Entity<Surface> {
    surface.read_with(cx, |surface, _| surface.children[id].view.clone())
}

fn themed(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
}

#[gpui::test]
fn what_a_plugin_shows_is_drawn_and_what_happens_in_it_is_told(cx: &mut gpui::TestAppContext) {
    themed(cx);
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
    let (surface, cx) = cx.add_window_view(|window, cx| Surface::new(opened(&script, vec![]), window, cx));
    cx.run_until_parked();
    surface.update_in(cx, |surface, window, cx| {
        assert!(matches!(&surface.blocks[1].node, Node::Typst(source) if source == "bc"));
        assert!(surface.blank(cx), "nothing to save");
        Host::press(surface, "open".into(), false, window, cx);
        let View::Line(say) = &surface.fields["say"].view else { panic!() };
        say.update(cx, |field, cx| field.insert("hi", cx));
    });
    cx.run_until_parked();
    assert!(script.was_told(&Msg::Pressed("open".into())));
    assert!(script.was_told(&Msg::Typed { field: "say".into(), text: "hi".into() }));
}

#[gpui::test]
fn a_block_told_as_it_was_stays_as_it_was(cx: &mut gpui::TestAppContext) {
    themed(cx);
    let script = Script::default();
    *script.shape.lock().unwrap() = Shape { blocks: vec![tau_sdk::block(1, Node::Typst("a".into()), false)], ..Shape::default() };
    let (surface, cx) = cx.add_window_view(|window, cx| Surface::new(opened(&script, vec![]), window, cx));
    let slot = surface.read_with(cx, |surface, _| surface.blocks[0].slot);
    let kept = Shown { id: 1, growing: false, node: None };
    go(&surface, &script, vec![], Some(Shape { blocks: vec![kept, tau_sdk::block(2, Node::Typst("b".into()), true)], ..Shape::default() }), cx);
    surface.read_with(cx, |surface, _| {
        assert!(matches!(&surface.blocks[0].node, Node::Typst(source) if source == "a"));
        assert_eq!((surface.blocks[0].slot, surface.blocks.len()), (slot, 2), "the same block");
    });
    go(&surface, &script, vec![], Some(Shape::default()), cx);
    assert!(surface.read_with(cx, |surface, _| surface.blocks.is_empty()));
}

#[gpui::test]
fn a_plugin_not_yet_allowed_is_told_nothing(cx: &mut gpui::TestAppContext) {
    themed(cx);
    let script = Script::default();
    let from = Some(Available { name: "shows".into(), file: "/nowhere/shows.wasm".into(), fingerprint: "x".into() });
    let (surface, cx) = cx.add_window_view(|window, cx| Surface::new(Opening { from, ..opened(&script, vec![]) }, window, cx));
    cx.run_until_parked();
    surface.update_in(cx, |surface, window, cx| {
        surface.say("hello".into(), window, cx);
        Host::press(surface, "open".into(), false, window, cx);
        surface.close(window, cx);
        assert!(surface.blank(cx) && surface.blocks.is_empty());
    });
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


#[gpui::test]
fn those_declared_are_owned_and_messages_and_grants_go_only_along_the_tree(cx: &mut gpui::TestAppContext) {
    themed(cx);
    let (owner, kid, grandkid) = (Script::default(), Script::default(), Script::default());
    kid.as_plugin("kid");
    grandkid.as_plugin("grandkid");
    *kid.shape.lock().unwrap() = owning(vec![declared("g", "grandkid", vec![Grant::Models])]);
    let (surface, cx) = cx.add_window_view(|window, cx| Surface::new(opened(&owner, vec![Grant::Models, Grant::Files("/tmp".into())]), window, cx));
    let props = serde_json::json!({ "title": "x" });
    let wanted = Declared { props: props.clone(), ..declared("k", "kid", vec![Grant::Models, Grant::Tools]) };
    go(&surface, &owner, vec![], Some(owning(vec![wanted.clone()])), cx);
    let flags = kid.flags.lock().unwrap().clone().unwrap();
    assert_eq!((flags.props, flags.grants), (props, vec![Grant::Models]), "what the owner hasn't, it can't give");
    assert_eq!(grandkid.flags.lock().unwrap().as_ref().unwrap().grants, [Grant::Models]);

    go(&surface, &owner, vec![Cmd::Send { to: To::Child("k".into()), body: Message::Text("hi".into()) }], None, cx);
    assert!(kid.was_told(&Msg::Owner(Message::Text("hi".into()))));
    let child = child_of(&surface, "k", cx);
    go(&child, &kid, vec![Cmd::Send { to: To::Owner, body: Message::Text("back".into()) }], None, cx);
    assert!(owner.was_told(&Msg::Child { id: "k".into(), body: Message::Text("back".into()) }));
    assert!(!grandkid.told().iter().any(|msg| matches!(msg, Msg::Owner(_) | Msg::Child { .. })), "not past its owner");
    go(&child, &kid, vec![Cmd::Copy("x".into())], None, cx);
    assert!(kid.told().iter().any(|msg| matches!(msg, Msg::Failed(why) if why.contains("clipboard"))));

    let props = serde_json::json!({ "title": "y" });
    go(&surface, &owner, vec![], Some(owning(vec![Declared { props: props.clone(), grants: vec![], ..wanted }])), cx);
    assert!(kid.was_told(&Msg::Props(props)));
    assert!(kid.was_told(&Msg::Grants(vec![])));
    let grandchild = child_of(&child, "g", cx);
    assert!(grandchild.read_with(cx, |grandchild, _| !grandchild.has(&Grant::Models)), "taken from all it owns");
    assert!(grandkid.was_told(&Msg::Grants(vec![])));

    go(&surface, &owner, vec![], Some(Shape::default()), cx);
    assert!(kid.was_told(&Msg::Closing));
    assert!(grandkid.was_told(&Msg::Closing), "closed with its owner");
    assert!(surface.read_with(cx, |surface, _| surface.children.is_empty()));
}

#[gpui::test]
fn one_that_cant_be_started_is_told_gone_unless_its_optional(cx: &mut gpui::TestAppContext) {
    themed(cx);
    let owner = Script::default();
    let (surface, cx) = cx.add_window_view(|window, cx| Surface::new(opened(&owner, vec![]), window, cx));
    let maybe = Declared { optional: true, ..declared("m", "nowhere-optional", vec![]) };
    go(&surface, &owner, vec![], Some(owning(vec![declared("n", "nowhere", vec![]), maybe])), cx);
    assert!(owner.was_told(&Msg::Ended("n".into())));
    assert!(!owner.was_told(&Msg::Ended("m".into())));
    let told = owner.told().len();
    go(&surface, &owner, vec![], None, cx);
    assert_eq!(owner.told().len(), told + 1, "not tried again while it's declared");
}

#[gpui::test]
fn the_window_is_the_managers(cx: &mut gpui::TestAppContext) {
    themed(cx);
    let chat = Script::default();
    chat.as_plugin("chat");
    *chat.shape.lock().unwrap() = Shape { ui: Some(Node::Field { id: "prompt".into(), placeholder: String::new() }), ..Shape::default() };
    let (window, cx) = cx.add_window_view(Surface::window);
    cx.run_until_parked();
    window.update_in(cx, |this, window, cx| {
        assert_eq!(this.layout.as_ref().and_then(view::shown_child).as_deref(), Some("s1"), "{:?}", this.layout);
        assert_eq!(this.focused.as_deref(), Some("s1"));
        let chat = this.children["s1"].view.read(cx);
        assert!(chat.has(&Grant::Tools) && chat.shown, "the manager's have all");
        this.key(Key::Shortcut("cmd-p".into()), window, cx);
        assert!(this.overlaid() && this.fields.contains_key("find"));
        this.key(Key::Escape, window, cx);
        assert!(!this.overlaid());
        this.key(Key::Shortcut("cmd-w".into()), window, cx);
    });
    cx.run_until_parked();
    window.update(cx, |this, _| {
        assert_eq!(this.children.keys().cloned().collect::<Vec<_>>(), ["s2"], "the last closed, a new one's started");
        assert_eq!(this.focused.as_deref(), Some("s2"));
    });
}

#[gpui::test]
fn a_new_session_is_shown_laid_out(cx: &mut gpui::TestAppContext) {
    themed(cx);
    let chat = Script::default();
    chat.as_plugin("chat");
    *chat.shape.lock().unwrap() = Shape { ui: Some(Node::Field { id: "prompt".into(), placeholder: String::new() }), ..Shape::default() };
    let (window, cx) = cx.add_window_view(Surface::window);
    cx.run_until_parked();
    window.update_in(cx, |this, window, cx| {
        this.key(Key::Shortcut("cmd-t".into()), window, cx);
        assert_eq!(this.children.len(), 1, "not over a blank one");
        let chat = this.children["s1"].view.read(cx);
        let View::Line(prompt) = &chat.fields["prompt"].view else { panic!() };
        prompt.clone().update(cx, |prompt, cx| prompt.insert("hi", cx));
    });
    cx.run_until_parked();
    window.update_in(cx, |this, window, cx| this.key(Key::Shortcut("cmd-t".into()), window, cx));
    cx.run_until_parked();
    window.update(cx, |this, cx| {
        let new = this.children["s2"].view.read(cx);
        assert!(new.shown && new.layout.is_some() && !this.children["s1"].view.read(cx).shown);
        assert_eq!(this.focused.as_deref(), Some("s2"));
    });
}

#[gpui::test]
fn one_put_in_the_window_is_shown_there_and_closed_by_its_owner(cx: &mut gpui::TestAppContext) {
    themed(cx);
    let (chat, editor) = (Script::default(), Script::default());
    chat.as_plugin("chat");
    editor.as_plugin("editor");
    let placed = Declared { place: tau_protocol::Place::Window, ..declared("ed", "editor", vec![]) };
    *chat.shape.lock().unwrap() = owning(vec![placed]);
    let (window, cx) = cx.add_window_view(Surface::window);
    cx.run_until_parked();
    let shown = window.read_with(cx, |root, _| root.children.iter().find(|(_, child)| child.presented.is_some()).map(|(id, _)| id.clone()));
    let presented = shown.expect("in the window");
    let open = window.read_with(cx, |root, _| root.told.clone());
    assert!(open.iter().any(|o| o.id == presented && o.presented), "the manager's told: {open:?}");
    window.update_in(cx, |root, window, cx| {
        root.perform(Cmd::Send { to: To::Child(presented.clone()), body: Message::Close }, window, cx);
    });
    cx.run_until_parked();
    assert!(editor.was_told(&Msg::Closing), "closed by its owner");
    assert!(chat.was_told(&Msg::Ended("ed".into())));
    assert!(window.read_with(cx, |root, _| !root.children.contains_key(&presented)));
    let chat_view = child_of(&window, "s1", cx);
    assert!(chat_view.read_with(cx, |chat, _| chat.children.is_empty()), "not started again while it's declared");
}

#[gpui::test]
fn a_session_is_saved_with_those_it_owns_and_resumed_with_them(cx: &mut gpui::TestAppContext) {
    themed(cx);
    let (owner, kid) = (Script::default(), Script::default());
    kid.as_plugin("kid");
    *owner.saves.lock().unwrap() = Some(r#"{"mine":1}"#.into());
    *kid.saves.lock().unwrap() = Some("kid's own".into());
    let (surface, cx) = cx.add_window_view(|window, cx| Surface::new(opened(&owner, vec![]), window, cx));
    go(&surface, &owner, vec![], Some(owning(vec![declared("k", "kid", vec![])])), cx);
    let child = child_of(&surface, "k", cx);
    go(&child, &kid, vec![Cmd::Save], None, cx);
    go(&surface, &owner, vec![Cmd::Save], None, cx);
    let id = surface.read_with(cx, |surface, _| surface.session).expect("saved");
    let saved = store().unwrap().load(id).unwrap();
    let kid_session = child.read_with(cx, |child, _| child.session).unwrap();
    assert_eq!(saved["model"], serde_json::json!({ "mine": 1 }));
    assert_eq!(saved["children"], serde_json::json!([{ "id": "k", "session": kid_session, "present": false }]));
    assert_eq!(store().unwrap().load(kid_session).unwrap()["model"], "kid's own");

    let (again, again_kid) = (Script::default(), Script::default());
    again_kid.as_plugin("kid");
    *again.shape.lock().unwrap() = owning(vec![declared("k", "kid", vec![])]);
    let opening = Opening { saved: Some((id, saved)), ..opened(&again, vec![]) };
    cx.update(|window, cx| drop(cx.new(|cx| Surface::new(opening, window, cx))));
    assert_eq!(again.flags.lock().unwrap().as_ref().unwrap().saved.as_deref(), Some(r#"{"mine":1}"#));
    assert_eq!(again_kid.flags.lock().unwrap().as_ref().unwrap().saved.as_deref(), Some("kid's own"), "what it owned, resumed");
}

#[gpui::test]
fn a_field_floating_over_a_session_has_its_own_enter_and_escape(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        crate::theme::install(gpui::WindowAppearance::Dark, cx);
        crate::ui::text_field::bind_keys(cx);
        bind_keys(cx, &[]);
    });
    let script = Script::default();
    let (surface, cx) = cx.add_window_view(|window, cx| Surface::new(opened(&script, vec![]), window, cx));
    surface.update_in(cx, |surface, window, cx| {
        let field = Node::Field { id: "ask".into(), placeholder: String::new() };
        surface.lay_out(Node::Over { under: Box::new(Node::Blocks { empty: None }), over: Box::new(field) }, window, cx);
        surface.fields["ask"].view.focus(window, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("x enter escape");
    let told = script.told();
    assert!(told.iter().any(|msg| matches!(msg, Msg::Entered { field, .. } if field == "ask")), "{told:?}");
    assert!(told.contains(&Msg::Key { field: Some("ask".into()), key: Key::Escape }), "{told:?}");
}

#[gpui::test]
fn a_surface_with_no_field_is_told_its_keys_but_not_those_with_cmd(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        crate::theme::install(gpui::WindowAppearance::Dark, cx);
        crate::ui::text_field::bind_keys(cx);
        bind_keys(cx, &[]);
    });
    let script = Script::default();
    let (surface, cx) = cx.add_window_view(|window, cx| Surface::new(opened(&script, vec![]), window, cx));
    surface.update_in(cx, |surface, window, cx| {
        surface.lay_out(Node::Blocks { empty: None }, window, cx);
        surface.show(window, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("g space shift-a enter tab up left cmd-g");
    let keys: Vec<Key> = script.told().into_iter().filter_map(|msg| if let Msg::Key { field: None, key } = msg { Some(key) } else { None }).collect();
    assert_eq!(keys, [Key::Char('g'), Key::Char(' '), Key::Char('A'), Key::Enter, Key::Tab, Key::Up, Key::Left]);
}

#[gpui::test]
fn a_line_set_by_a_plugin_behind_what_was_typed_keeps_what_was_typed(cx: &mut gpui::TestAppContext) {
    themed(cx);
    let script = Script::default();
    let (surface, cx) = cx.add_window_view(|window, cx| Surface::new(opened(&script, vec![]), window, cx));
    surface.update_in(cx, |surface, window, cx| {
        surface.lay_out(Node::Field { id: "say".into(), placeholder: String::new() }, window, cx);
        surface.tell(Msg::Pressed("ignored".into()), window, cx);
        surface.unanswered.push((surface.plugin.tell(Input::Update(Msg::Pressed("later".into()))).0 + 5, "say".into(), None));
        let set = |text: &str| Step { cmds: vec![Cmd::SetField { id: "say".into(), text: text.into() }], view: None };
        let answer = Answer { steps: vec![(0, set("stale"))], saved: None, told: 0, swaps: 0, skipped: vec![] };
        surface.answered(answer, window, cx);
        assert_eq!(surface.fields["say"].view.text(cx), "", "typed since: not set");
        surface.unanswered.clear();
        let answer = Answer { steps: vec![(9, set("now"))], saved: None, told: 9, swaps: 0, skipped: vec![] };
        surface.answered(answer, window, cx);
        assert_eq!(surface.fields["say"].view.text(cx), "now");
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
        Step::default()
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
    themed(cx);
    let (told, copy) = (Arc::new(Mutex::new(vec![])), Arc::new(Mutex::new(String::new())));
    let plugin = Box::new(Late(told.clone(), copy.clone()));
    let (surface, cx) = cx.add_window_view(|window, cx| {
        let mut surface = Surface::new(opened(&Script::default(), vec![]), window, cx);
        surface.plugin = Surface::threaded(plugin, window, cx);
        surface
    });
    let editor = surface.update_in(cx, |surface, window, cx| {
        surface.lay_out(Node::Editor(tau_protocol::Editor { id: "text".into(), ..Default::default() }), window, cx);
        let Some(Field { view: View::Text(editor), .. }) = surface.fields.get("text") else { panic!("no editor") };
        let editor = editor.clone();
        editor.update(cx, |editor, cx| editor.typed_at(0, "abc", cx));
        editor
    });
    cx.run_until_parked();
    surface.update_in(cx, |surface, window, cx| {
        Host::press(surface, "late".into(), false, window, cx);
        editor.update(cx, |editor, cx| editor.typed_at(0, "123", cx));
    });
    let started = std::time::Instant::now();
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
    themed(cx);
    let script = Script::default();
    let (surface, cx) = cx.add_window_view(|window, cx| Surface::new(opened(&script, vec![]), window, cx));
    let field = |id: &str| Node::Field { id: id.into(), placeholder: String::new() };
    let column = |ids: &[&str]| Some(Shape { ui: Some(Node::Column(ids.iter().map(|id| field(id)).collect())), ..Shape::default() });
    let typing_in = |surface: &Entity<Surface>, cx: &mut gpui::VisualTestContext| {
        surface.update_in(cx, |surface, window, cx| {
            let focused: Vec<&String> = surface
                .fields
                .iter()
                .filter(|(_, f)| matches!(&f.view, View::Line(l) if gpui::Focusable::focus_handle(l.read(cx), cx).is_focused(window)))
                .map(|(id, _)| id)
                .collect();
            assert_eq!(focused.len(), 1, "one field takes what's typed");
            (surface.focus_order.last().cloned(), focused[0].clone())
        })
    };
    surface.update_in(cx, |surface, window, cx| surface.show(window, cx));
    go(&surface, &script, vec![], column(&["prompt"]), cx);
    assert_eq!(typing_in(&surface, cx), (Some("prompt".into()), "prompt".into()));
    go(&surface, &script, vec![], column(&["prompt", "box"]), cx);
    assert_eq!(typing_in(&surface, cx).1, "box", "the one that came");
    go(&surface, &script, vec![Cmd::FocusField("prompt".into())], None, cx);
    assert_eq!(typing_in(&surface, cx).1, "prompt", "the one asked for");
    go(&surface, &script, vec![Cmd::FocusField("box".into())], None, cx);
    go(&surface, &script, vec![], column(&["prompt"]), cx);
    assert_eq!(typing_in(&surface, cx), (Some("prompt".into()), "prompt".into()), "gone, the one before takes it back");
}

#[gpui::test]
fn the_tree_and_what_is_said_in_it_are_seen_only_if_given(cx: &mut gpui::TestAppContext) {
    themed(cx);
    let (owner, kid) = (Script::default(), Script::default());
    kid.as_plugin("kid");
    let (surface, cx) = cx.add_window_view(|window, cx| Surface::new(opened(&owner, vec![Grant::Models]), window, cx));
    go(&surface, &owner, vec![], Some(owning(vec![declared("k", "kid", vec![Grant::Inspect])])), cx);
    let child = child_of(&surface, "k", cx);
    go(&child, &kid, vec![Cmd::Send { to: To::Owner, body: Message::Text("seen".into()) }], None, cx);
    go(&child, &kid, vec![Cmd::Inspect], None, cx);
    assert!(kid.told().iter().any(|msg| matches!(msg, Msg::Failed(why) if why.contains("see the tree"))), "not the owner's to give");
    child.update(cx, |child, _| child.given.push(Grant::Inspect));
    go(&child, &kid, vec![Cmd::Inspect], None, cx);
    let slots = surface.update(cx, |owner, cx| (owner.slot, child.read(cx).slot));
    let inspected = kid.told().into_iter().rev().find(|msg| matches!(msg, Msg::Inspected { .. }));
    let Some(Msg::Inspected { tree, said }) = inspected else { panic!("{inspected:?}") };
    let seen: Vec<(u64, u8)> = tree.iter().map(|instance| (instance.id, instance.depth)).collect();
    assert_eq!(seen, [(slots.0, 0), (slots.1, 1)], "from the root, itself in it");
    assert!(said.iter().any(|said| (said.from, said.to) == (slots.1, slots.0) && said.what.contains("seen")));
}
