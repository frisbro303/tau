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

struct Shows(std::sync::Arc<std::sync::Mutex<Vec<Event>>>);

impl Plugin for Shows {
    fn name(&self) -> &str {
        "shows"
    }

    fn save(&self) -> Option<String> {
        None
    }

    fn handle(&mut self, event: Event, _: u64) -> Vec<Effect> {
        self.0.lock().unwrap().push(event.clone());
        if !matches!(event, Event::Opened { .. }) {
            return vec![];
        }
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
        let layout = Node::Column(vec![
            Node::Blocks { empty: Some(Box::new(text("τ"))) },
            Node::Frame(Frame {
                children: vec![all.clone(), Node::Field { id: "say".into(), placeholder: "Say…".into() }],
                rule: Some(Tone::Border),
                ..Default::default()
            }),
            Node::Row { children: vec![Node::Beside, all], gap: 8, center: true },
        ]);
        vec![
            Effect::Show { block: 7, node: framed, growing: true },
            Effect::Show { block: 8, node: Node::Typst("b".into()), growing: true },
            Effect::Append { block: 8, text: "c".into() },
            Effect::Layout(layout),
        ]
    }
}

#[gpui::test]
fn what_a_plugin_lays_out_is_drawn_and_what_happens_in_it_is_told(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
    let told = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    let plugin = Box::new(Shows(told.clone()));
    let (surface, cx) = cx.add_window_view(|window, cx| Surface::new(plugin, None, vec![], None, None, window, cx));
    cx.run_until_parked();
    surface.update_in(cx, |surface, window, cx| {
        assert!(matches!(&surface.blocks[1].node, Node::Typst(source) if source == "bc"));
        assert!(surface.blank(cx), "nothing to save");
        Host::press(surface, "open".into(), false, window, cx);
        let View::Line(say) = &surface.fields["say"].view else { panic!() };
        say.update(cx, |field, cx| field.insert("hi", cx));
    });
    cx.run_until_parked();
    let told = told.lock().unwrap();
    assert!(told.contains(&Event::Pressed("open".into())));
    assert!(told.contains(&Event::Typed { field: "say".into(), text: "hi".into() }));
}

#[gpui::test]
fn a_plugin_not_yet_allowed_is_told_nothing(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
    let told = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    let plugin = Box::new(Shows(told.clone()));
    let ask = Some(Available { name: "shows".into(), file: "/nowhere/shows.wasm".into(), fingerprint: "x".into() });
    let (surface, cx) = cx.add_window_view(|window, cx| Surface::new(plugin, ask, vec![], None, None, window, cx));
    cx.run_until_parked();
    surface.update_in(cx, |surface, window, cx| {
        surface.say("hello".into(), window, cx);
        Host::press(surface, "open".into(), false, window, cx);
        surface.close(window, cx);
        assert!(surface.blank(cx) && surface.blocks.is_empty());
    });
    assert!(told.lock().unwrap().is_empty());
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

type Told = std::sync::Arc<std::sync::Mutex<Vec<Event>>>;
type Asks = std::sync::Arc<std::sync::Mutex<Vec<Effect>>>;

/// Tells what it's told; pressed "go", asks for what's been put in `asks`.
struct Scripted(Told, Asks);

impl Plugin for Scripted {
    fn name(&self) -> &str {
        "scripted"
    }

    fn save(&self) -> Option<String> {
        None
    }

    fn handle(&mut self, event: Event, _: u64) -> Vec<Effect> {
        let go = event == Event::Pressed("go".into());
        self.0.lock().unwrap().push(event);
        if go { std::mem::take(&mut *self.1.lock().unwrap()) } else { vec![] }
    }
}

fn scripted(grants: Vec<Grant>, window: &mut Window, cx: &mut Context<Surface>) -> (Entity<Surface>, Told, Asks) {
    let (told, asks) = (Told::default(), Asks::default());
    let plugin = Box::new(Scripted(told.clone(), asks.clone()));
    (cx.new(|cx| Surface::new(plugin, None, grants, None, None, window, cx)), told, asks)
}

fn ask(surface: &Entity<Surface>, asks: &Asks, effects: Vec<Effect>, cx: &mut gpui::VisualTestContext) {
    asks.lock().unwrap().extend(effects);
    surface.update_in(cx, |surface, window, cx| Host::press(surface, "go".into(), false, window, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn messages_and_grants_go_only_along_the_tree(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
    let (owner_told, owner_asks) = (Told::default(), Asks::default());
    let plugin = Box::new(Scripted(owner_told.clone(), owner_asks.clone()));
    let (owner, cx) = cx.add_window_view(|window, cx| Surface::new(plugin, None, vec![Grant::Models, Grant::Files("/tmp".into())], None, None, window, cx));
    let ((child, child_told, child_asks), (grandchild, grandchild_told, _)) = owner.update_in(cx, |owner, window, cx| {
        let child = scripted(vec![], window, cx);
        let grandchild = scripted(vec![], window, cx);
        owner.adopt(child.0.clone(), Some(4), None, window, cx);
        child.0.update(cx, |child, cx| child.adopt(grandchild.0.clone(), Some(0), None, window, cx));
        (child, grandchild)
    });
    ask(&owner, &owner_asks, vec![Effect::Send { to: Peer::Child(4), body: Message::Text("hi".into()) }], cx);
    assert!(child_told.lock().unwrap().contains(&Event::Message { from: Peer::Owner, body: Message::Text("hi".into()) }));
    ask(&child, &child_asks, vec![Effect::Send { to: Peer::Owner, body: Message::Text("back".into()) }], cx);
    assert!(owner_told.lock().unwrap().contains(&Event::Message { from: Peer::Child(4), body: Message::Text("back".into()) }));
    assert!(!grandchild_told.lock().unwrap().iter().any(|e| matches!(e, Event::Message { .. })), "not past its owner");

    ask(&owner, &owner_asks, vec![Effect::Grant { to: 4, grant: Grant::Models }, Effect::Grant { to: 4, grant: Grant::Tools }], cx);
    assert!(child_told.lock().unwrap().contains(&Event::Granted(Grant::Models)));
    assert!(!child_told.lock().unwrap().contains(&Event::Granted(Grant::Tools)), "what the owner hasn't, it can't give");
    assert!(owner_told.lock().unwrap().iter().any(|e| matches!(e, Event::Failed(_))));
    ask(&child, &child_asks, vec![Effect::Grant { to: 0, grant: Grant::Models }, Effect::Copy("x".into())], cx);
    assert!(grandchild_told.lock().unwrap().contains(&Event::Granted(Grant::Models)));
    assert!(child_told.lock().unwrap().iter().any(|e| matches!(e, Event::Failed(_))), "no clipboard");

    ask(&owner, &owner_asks, vec![Effect::Revoke { to: 4, grant: Grant::Models }], cx);
    assert!(grandchild.read_with(cx, |grandchild, _| !grandchild.has(&Grant::Models)), "taken from all it owns");
    assert!(grandchild_told.lock().unwrap().contains(&Event::Revoked(Grant::Models)));

    ask(&owner, &owner_asks, vec![Effect::CloseSession(4)], cx);
    assert!(child_told.lock().unwrap().contains(&Event::Closing));
    assert!(grandchild_told.lock().unwrap().contains(&Event::Closing), "closed with its owner");
    assert!(owner_told.lock().unwrap().contains(&Event::Ended(4)));
}

#[gpui::test]
fn one_presented_is_shown_in_the_window_and_closed_by_its_owner(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
    let (window, cx) = cx.add_window_view(Surface::window);
    cx.run_until_parked();
    let ((owner, owner_told, owner_asks), (editor, editor_told, _)) = window.update_in(cx, |root, window, cx| {
        let owner = scripted(Grant::all(), window, cx);
        let editor = scripted(vec![], window, cx);
        root.adopt(owner.0.clone(), None, None, window, cx);
        owner.0.update(cx, |owner, cx| owner.adopt(editor.0.clone(), Some(0), None, window, cx));
        (owner, editor)
    });
    ask(&owner, &owner_asks, vec![Effect::Present(0)], cx);
    let shown_as =
        window.read_with(cx, |root, _| root.children.iter().find(|(_, child)| child.view == editor).map(|(&key, child)| (key, child.presented.is_some())));
    let Some((key, true)) = shown_as else { panic!("not presented: {shown_as:?}") };
    window.update_in(cx, |root, window, cx| root.close_child(key, window, cx));
    cx.run_until_parked();
    assert!(editor_told.lock().unwrap().contains(&Event::Closing), "closed by its owner");
    assert!(owner_told.lock().unwrap().contains(&Event::Ended(0)));
    assert!(window.read_with(cx, |root, _| !root.children.values().any(|child| child.view == editor)));
}

#[gpui::test]
fn a_field_floating_over_a_session_has_its_own_enter_and_escape(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        crate::theme::install(gpui::WindowAppearance::Dark, cx);
        crate::ui::text_field::bind_keys(cx);
        bind_keys(cx, &[]);
    });
    let told = Told::default();
    let plugin = Box::new(Scripted(told.clone(), Asks::default()));
    let (surface, cx) = cx.add_window_view(|window, cx| Surface::new(plugin, None, vec![], None, None, window, cx));
    surface.update_in(cx, |surface, window, cx| {
        let field = Node::Field { id: "ask".into(), placeholder: String::new() };
        surface.lay_out(Node::Over { under: Box::new(Node::Blocks { empty: None }), over: Box::new(field) }, window, cx);
        surface.fields["ask"].view.focus(window, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("x enter escape");
    let told = told.lock().unwrap();
    assert!(told.iter().any(|e| matches!(e, Event::Entered { field, .. } if field == "ask")), "{told:?}");
    assert!(told.contains(&Event::Key { field: Some("ask".into()), key: Key::Escape }), "{told:?}");
}

#[gpui::test]
fn a_surface_with_no_field_is_told_its_keys_but_not_those_with_cmd(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        crate::theme::install(gpui::WindowAppearance::Dark, cx);
        crate::ui::text_field::bind_keys(cx);
        bind_keys(cx, &[]);
    });
    let told = Told::default();
    let plugin = Box::new(Scripted(told.clone(), Asks::default()));
    let (surface, cx) = cx.add_window_view(|window, cx| Surface::new(plugin, None, vec![], None, None, window, cx));
    surface.update_in(cx, |surface, window, cx| {
        surface.lay_out(Node::Blocks { empty: None }, window, cx);
        surface.show(window, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("g space shift-a enter tab up left cmd-g");
    let told = told.lock().unwrap();
    let keys: Vec<Key> = told.iter().filter_map(|e| if let Event::Key { field: None, key } = e { Some(key.clone()) } else { None }).collect();
    assert_eq!(keys, [Key::Char('g'), Key::Char(' '), Key::Char('A'), Key::Enter, Key::Tab, Key::Up, Key::Left], "{told:?}");
}

#[gpui::test]
fn a_line_set_by_a_plugin_behind_what_was_typed_keeps_what_was_typed(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
    let (told, asks) = (Told::default(), Asks::default());
    let plugin = Box::new(Scripted(told.clone(), asks.clone()));
    let (surface, cx) = cx.add_window_view(|window, cx| Surface::new(plugin, None, vec![], None, None, window, cx));
    surface.update_in(cx, |surface, window, cx| {
        surface.lay_out(Node::Field { id: "say".into(), placeholder: String::new() }, window, cx);
        surface.tell(Event::Pressed("ignored".into()), window, cx);
        surface.unanswered.push((surface.plugin.tell(Event::Pressed("later".into())).0 + 5, "say".into(), None));
        let answer = Answer { effects: vec![(0, Effect::SetField { id: "say".into(), text: "stale".into() })], saved: None, told: 0, swaps: 0, skipped: vec![] };
        surface.answered(answer, window, cx);
        assert_eq!(surface.fields["say"].view.text(cx), "", "typed since: not set");
        surface.unanswered.clear();
        let answer = Answer { effects: vec![(9, Effect::SetField { id: "say".into(), text: "now".into() })], saved: None, told: 9, swaps: 0, skipped: vec![] };
        surface.answered(answer, window, cx);
        assert_eq!(surface.fields["say"].view.text(cx), "now");
    });
}

#[gpui::test]
fn the_window_is_the_managers(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
    let (window, cx) = cx.add_window_view(Surface::window);
    cx.run_until_parked();
    window.update_in(cx, |this, window, cx| {
        assert!(matches!(&this.layout, Some(Node::Column(shown)) if matches!(shown[0], Node::Session { key: 0, .. })), "{:?}", this.layout);
        let chat = this.children[&0].view.read(cx);
        let owned: Vec<String> = chat.children.values().map(|child| child.view.read(cx).plugin.name().to_string()).collect();
        assert_eq!(owned, ["mistakes"], "a chat's helpers are its own");
        assert!(chat.has(&Grant::Tools) && !chat.children.values().next().unwrap().view.read(cx).has(&Grant::Models), "each given its part");
        this.key(Key::Shortcut("cmd-p".into()), window, cx);
        assert!(this.overlaid() && this.fields.contains_key("find"));
        this.key(Key::Escape, window, cx);
        assert!(!this.overlaid());
        this.key(Key::Shortcut("cmd-w".into()), window, cx);
    });
    cx.run_until_parked();
    window.update(cx, |this, _| {
        assert_eq!(this.children.keys().copied().collect::<Vec<_>>(), [1], "the last closed, a new one's started");
        assert!(matches!(&this.layout, Some(Node::Column(shown)) if matches!(shown[0], Node::Session { key: 1, .. })));
        assert_eq!(this.focused, Some(1));
    });
}

/// Tells what it's told; pressed "late", it waits, then appends "!" to the editor's text as it
/// had it.
struct Late(Told, std::sync::Arc<std::sync::Mutex<String>>);

impl Plugin for Late {
    fn name(&self) -> &str {
        "late"
    }

    fn save(&self) -> Option<String> {
        None
    }

    fn handle(&mut self, event: Event, _: u64) -> Vec<Effect> {
        self.0.lock().unwrap().push(event.clone());
        let mut text = self.1.lock().unwrap();
        match event {
            Event::Edited { from, to, text: typed, .. } => {
                text.replace_range(from..to, &typed);
                vec![]
            }
            Event::Pressed(what) if what == "late" => {
                std::thread::sleep(std::time::Duration::from_millis(150));
                let end = text.len();
                text.push('!');
                vec![Effect::Edit { id: "text".into(), from: end, to: end, text: "!".into() }]
            }
            _ => vec![],
        }
    }
}

#[gpui::test]
fn a_plugin_answering_late_on_its_thread_has_its_edit_moved_past_what_was_typed(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
    let (told, copy) = (Told::default(), std::sync::Arc::new(std::sync::Mutex::new(String::new())));
    let plugin = Box::new(Late(told.clone(), copy.clone()));
    let (surface, cx) = cx.add_window_view(|window, cx| {
        let mut surface = Surface::new(Box::new(Scripted(Told::default(), Asks::default())), None, vec![], None, None, window, cx);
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
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.text().to_string()),
        "123abc!",
        "its \"end\" was before what was typed since: {:?}",
        told.lock().unwrap()
    );
    while copy.lock().unwrap().as_str() != "123abc!" {
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "its copy is {:?}", copy.lock().unwrap());
        std::thread::sleep(std::time::Duration::from_millis(10));
        cx.run_until_parked();
    }
}

#[gpui::test]
fn a_conversation_saved_when_its_agent_was_a_session_it_owned_is_its_own_again(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
    let store = store().unwrap();
    let agent = store.create().unwrap();
    store.save(agent, &serde_json::json!({ "plugin": "agent", "agent": { "said": "hi" } })).unwrap();
    let opened = |saved: Value, cx: &mut gpui::TestAppContext| {
        let plugin = Box::new(Scripted(Told::default(), Asks::default()));
        let (owner, cx) = cx.add_window_view(|window, cx| Surface::new(plugin, None, vec![Grant::Models], None, Some((u64::MAX, saved)), window, cx));
        cx.run_until_parked();
        owner.update(cx, |owner, _| owner.agents.save())
    };
    let children = serde_json::json!([{ "key": 0, "session": agent }]);
    assert_eq!(opened(serde_json::json!({ "agent": null, "children": children }), cx), serde_json::json!({ "said": "hi" }));
    let own = serde_json::json!({ "agent": { "said": "mine" }, "children": children });
    assert_eq!(opened(own, cx), serde_json::json!({ "said": "mine" }), "one of its own is kept");
}

#[gpui::test]
fn what_is_typed_goes_to_the_field_last_asked_for_or_come_and_back_when_it_goes(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
    let (told, asks) = (Told::default(), Asks::default());
    let plugin = Box::new(Scripted(told.clone(), asks.clone()));
    let (surface, cx) = cx.add_window_view(|window, cx| Surface::new(plugin, None, vec![], None, None, window, cx));
    let field = |id: &str| Node::Field { id: id.into(), placeholder: String::new() };
    let column = |ids: &[&str]| Effect::Layout(Node::Column(ids.iter().map(|id| field(id)).collect()));
    let typing_in = |surface: &Entity<Surface>, cx: &mut gpui::VisualTestContext| {
        surface.update_in(cx, |surface, window, cx| {
            let focused: Vec<&String> = surface.fields.iter().filter(|(_, f)| matches!(&f.view, View::Line(l) if gpui::Focusable::focus_handle(l.read(cx), cx).is_focused(window))).map(|(id, _)| id).collect();
            assert_eq!(focused.len(), 1, "one field takes what's typed");
            (surface.focus_order.last().cloned(), focused[0].clone())
        })
    };
    surface.update_in(cx, |surface, window, cx| surface.show(window, cx));
    ask(&surface, &asks, vec![column(&["prompt"])], cx);
    assert_eq!(typing_in(&surface, cx), (Some("prompt".into()), "prompt".into()));
    ask(&surface, &asks, vec![column(&["prompt", "box"])], cx);
    assert_eq!(typing_in(&surface, cx).1, "box", "the one that came");
    ask(&surface, &asks, vec![Effect::FocusField("prompt".into())], cx);
    assert_eq!(typing_in(&surface, cx).1, "prompt", "the one asked for");
    ask(&surface, &asks, vec![Effect::FocusField("box".into()), column(&["prompt"])], cx);
    assert_eq!(typing_in(&surface, cx), (Some("prompt".into()), "prompt".into()), "gone, the one before takes it back");
}

#[gpui::test]
fn the_tree_and_what_is_said_in_it_are_seen_only_if_given(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
    let (told, asks) = (Told::default(), Asks::default());
    let plugin = Box::new(Scripted(told.clone(), asks.clone()));
    let (owner, cx) = cx.add_window_view(|window, cx| Surface::new(plugin, None, vec![Grant::Models], None, None, window, cx));
    let (child, child_told, child_asks) = owner.update_in(cx, |owner, window, cx| {
        let child = scripted(vec![], window, cx);
        owner.adopt(child.0.clone(), Some(3), None, window, cx);
        child
    });
    ask(&child, &child_asks, vec![Effect::Send { to: Peer::Owner, body: Message::Text("seen".into()) }], cx);
    ask(&child, &child_asks, vec![Effect::Inspect], cx);
    assert!(child_told.lock().unwrap().iter().any(|e| matches!(e, Event::Failed(why) if why.contains("see the tree"))));
    ask(&owner, &asks, vec![Effect::Grant { to: 3, grant: Grant::Inspect }], cx);
    assert!(!child_told.lock().unwrap().contains(&Event::Granted(Grant::Inspect)), "not the owner's to give");
    child.update(cx, |child, _| child.grants.push(Grant::Inspect));
    ask(&child, &child_asks, vec![Effect::Inspect], cx);
    let (slots, inspected) = (owner.update(cx, |owner, cx| (owner.slot, child.read(cx).slot)), child_told.lock().unwrap().last().cloned());
    let Some(Event::Inspected { tree, said }) = inspected else { panic!("{inspected:?}") };
    let seen: Vec<(u64, u8)> = tree.iter().map(|instance| (instance.id, instance.depth)).collect();
    assert_eq!(seen, [(slots.0, 0), (slots.1, 1)], "from the root, itself in it");
    assert!(said.iter().any(|said| (said.from, said.to) == (slots.1, slots.0) && said.what.contains("seen")));
}

#[gpui::test]
fn a_new_session_is_shown_laid_out(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| crate::theme::install(gpui::WindowAppearance::Dark, cx));
    let (window, cx) = cx.add_window_view(Surface::window);
    cx.run_until_parked();
    window.update_in(cx, |this, window, cx| {
        this.children[&0].view.update(cx, |chat, cx| chat.tell(Event::Entered { field: "prompt".into(), text: "hi".into(), when: tau_protocol::When::Next }, window, cx));
    });
    cx.run_until_parked();
    window.update_in(cx, |this, window, cx| this.key(Key::Shortcut("cmd-t".into()), window, cx));
    cx.run_until_parked();
    window.update(cx, |this, cx| {
        let keys: Vec<u64> = this.children.keys().copied().collect();
        let new = *keys.last().unwrap();
        let child = this.children[&new].view.read(cx);
        assert!(child.shown && child.layout.is_some());
        assert_eq!(this.focused, Some(new));
    });
}
