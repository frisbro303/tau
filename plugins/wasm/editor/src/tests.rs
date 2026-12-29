use serde_json::json;
use tau_protocol::{Flags, Look, Part, Plugin};
use tau_sdk::Runtime;

use super::buffer::{SAVE_AFTER, merged};
use super::*;

const TEXT: &str = "text:1";

/// The editor, run as tau runs it: its tasks going on as what they wait for comes.
struct Run(Runtime<Editor>);

impl Run {
    fn start(flags: Flags) -> (Run, Vec<Cmd>) {
        let mut run = Run(Runtime::default());
        let out = run.0.init(flags, 0).cmds;
        (run, out)
    }

    fn tell(&mut self, msg: Msg) -> Vec<Cmd> {
        self.0.update(msg, 0).cmds
    }

    fn editor(&self) -> &Editor {
        self.0.app().expect("started")
    }

    fn buffer(&self) -> &Buffer {
        self.editor().buffer()
    }

    fn answer(&mut self, out: &[Cmd], command: &str, said: Result<Value, tau_protocol::Error>) -> Vec<Cmd> {
        let (call, _) = used(out, command).unwrap_or_else(|| panic!("no {command} in {out:?}"));
        self.tell(Msg::Reply { call, part: Part::Done(said) })
    }

    /// What waits `after` milliseconds, woken.
    fn wake(&mut self, out: &[Cmd], after: u64) -> Vec<Cmd> {
        let tag = woken(out, after).unwrap_or_else(|| panic!("no wait of {after} in {out:?}"));
        self.tell(Msg::Woke(tag))
    }

    fn typed(&mut self, from: usize, to: usize, text: &str) -> Vec<Cmd> {
        let mut out = self.tell(Msg::Edited { field: TEXT.into(), from, to, text: text.into() });
        let at = from + text.len();
        out.extend(self.tell(Msg::Selected { field: TEXT.into(), from: at, to: at }));
        out
    }

    fn key(&mut self, keys: &str) -> Vec<Cmd> {
        self.tell(Msg::Key { field: Some(TEXT.into()), key: Key::Shortcut(keys.into()) })
    }
}

fn woken(out: &[Cmd], after: u64) -> Option<String> {
    out.iter().find_map(|cmd| match cmd {
        Cmd::Wake { after: waits, tag } if *waits == after => Some(tag.clone()),
        _ => None,
    })
}

fn used<'a>(out: &'a [Cmd], command: &str) -> Option<(u64, &'a Value)> {
    out.iter().find_map(|cmd| match cmd {
        Cmd::Use { call, command: used, input } if used == command => Some((*call, input)),
        _ => None,
    })
}

fn reads(out: &[Cmd], path: &str) -> bool {
    out.iter().any(|cmd| matches!(cmd, Cmd::Use { command, input, .. } if command == "files.read" && input["path"] == path))
}

fn writes(out: &[Cmd], path: &str, text: &str) -> bool {
    used(out, "files.write").is_some_and(|(_, input)| input["path"] == path && input["content"] == text)
}

fn read_as(run: &mut Run, out: &[Cmd], text: Result<&str, tau_protocol::Error>) -> Vec<Cmd> {
    run.answer(out, "files.read", text.map(|text| json!({ "text": text })))
}

/// An editor with `path` open, read as `text`; what its language server's sent, left waiting.
fn given(path: &str, text: &str) -> (Run, Vec<Cmd>) {
    let (mut run, mut out) = Run::start(Flags { props: json!({ "path": path }), ..Flags::default() });
    let read = read_as(&mut run, &out, Ok(text));
    out.extend(read);
    (run, out)
}

/// An editor with `path` open, read as `text`, which its language server has.
fn served(path: &str, text: &str) -> (Run, Vec<Cmd>) {
    let (mut run, out) = given(path, text);
    let sending = run.wake(&out, 0);
    assert_eq!(used(&sending, "lsp.edit").map(|(_, input)| input["text"].clone()), Some(json!(text)));
    let watching = run.answer(&sending, "lsp.edit", Ok(Value::Null));
    (run, watching)
}

fn marks(out: &[Cmd]) -> Option<&Vec<Mark>> {
    out.iter().rev().find_map(|cmd| match cmd {
        Cmd::Mark { marks, .. } => Some(marks),
        _ => None,
    })
}

#[test]
fn a_place_it_is_given_is_where_the_cursor_goes_once_the_text_is_read() {
    let (mut run, out) = Run::start(Flags { props: json!({ "path": "/d/a.rs", "at": { "line": 1, "character": 2 } }), ..Flags::default() });
    let read = read_as(&mut run, &out, Ok("aé\nbéc\n"));
    assert!(read.contains(&Cmd::Select { id: TEXT.into(), from: 7, to: 7 }) && read.contains(&Cmd::FocusField(TEXT.into())), "{read:?}");
    let moved = run.tell(Msg::Props(json!({ "path": "/d/a.rs", "at": { "line": 0, "character": 1 } })));
    assert!(moved.contains(&Cmd::Select { id: TEXT.into(), from: 1, to: 1 }), "{moved:?}");
}

#[test]
fn an_editor_without_a_file_closes() {
    let (_, out) = Run::start(Flags::default());
    assert!(out.contains(&Cmd::Send { to: To::Owner, body: Message::Close }));
}

#[test]
fn a_call_opens_a_session_beside_the_models() {
    let opened = Editor::default().update(Msg::Used { call: 4, command: "open".into(), input: json!({ "path": "/d/a.typ" }), caller: 1, given: None }, 0);
    assert_eq!(opened[0], Cmd::Start { plugin: "editor".into(), props: json!({ "path": "/d/a.typ" }), show: false });
    assert!(matches!(&opened[1], Cmd::Reply { call: 4, part: Part::Done(Ok(_)) }));
    assert!(matches!(&called(5, json!({ "path": "a.typ" }))[..], [Cmd::Reply { call: 5, part: Part::Done(Err(_)) }]));
}

#[test]
fn what_is_typed_is_saved_once_typing_pauses_and_the_editor_colours_it_as_its_language() {
    let (mut run, opened) = given("/d/main.rs", "fn main() {}\n");
    assert!(opened.contains(&Cmd::SetField { id: TEXT.into(), text: "fn main() {}\n".into() }));
    assert!(format!("{:?}", run.editor().view().ui).contains("language: Some(\"/d/main.rs\")"));
    let first = run.typed(13, 13, "x");
    let second = run.typed(14, 14, "y");
    assert!(run.wake(&first, SAVE_AFTER).iter().all(|cmd| !matches!(cmd, Cmd::Use { .. })), "an older change's wait");
    let saved = run.wake(&second, SAVE_AFTER);
    assert!(writes(&saved, "/d/main.rs", "fn main() {}\nxy"));
    run.answer(&saved, "files.write", Ok(json!({ "text": "Wrote it" })));
    assert!(!run.buffer().edited());
    assert_eq!(run.buffer().place(), (2, 3));
}

#[test]
fn command_f_finds_and_steps_through_and_command_l_goes_to_a_line() {
    let (mut run, _) = given("/d/a.rs", "let a = 1;\nlet b = a;\nA\n");
    let opened = run.key("cmd-f");
    assert!(opened.contains(&Cmd::FocusField(find::FIND.into())));
    let typed = run.tell(Msg::Typed { field: find::FIND.into(), text: "a".into() });
    assert!(typed.contains(&Cmd::Select { id: TEXT.into(), from: 4, to: 5 }));
    assert!(typed.iter().any(|cmd| matches!(cmd, Cmd::Mark { marks, .. } if marks.len() == 3)), "{typed:?}");
    let next = run.tell(Msg::Entered { field: find::FIND.into(), text: "a".into(), when: When::Next });
    assert!(next.contains(&Cmd::Select { id: TEXT.into(), from: 19, to: 20 }));
    let back = run.tell(Msg::Key { field: Some(find::FIND.into()), key: Key::Up });
    assert!(back.contains(&Cmd::Select { id: TEXT.into(), from: 4, to: 5 }));
    let closed = run.tell(Msg::Key { field: Some(find::FIND.into()), key: Key::Escape });
    assert!(closed.contains(&Cmd::FocusField(TEXT.into())) && closed.iter().any(|cmd| matches!(cmd, Cmd::Mark { marks, .. } if marks.is_empty())));
    run.key("cmd-l");
    let gone = run.tell(Msg::Entered { field: find::LINE.into(), text: "2:5".into(), when: When::Next });
    assert!(gone.contains(&Cmd::Select { id: TEXT.into(), from: 15, to: 15 }));
}

#[test]
fn what_changes_on_disk_comes_in() {
    let (mut run, opened) = given("/d/a.typ", "one\ntwo\n");
    run.typed(0, 0, "1 ");
    let looked = run.wake(&opened, buffer::LOOK_EVERY);
    assert!(woken(&looked, buffer::LOOK_EVERY).is_some(), "and looked at again");
    let read = read_as(&mut run, &looked, Ok("one\ntwo\nthree\n"));
    assert!(read.contains(&Cmd::Edit { id: TEXT.into(), from: 10, to: 10, text: "three\n".into() }));
    assert_eq!(run.buffer().text, "1 one\ntwo\nthree\n");
    assert!(run.buffer().edited(), "what was typed is still to be saved");
}

#[test]
fn it_opens_what_it_had_again_and_makes_what_is_not_there() {
    let (run, _) = given("/d/a.typ", "x");
    let (_, again) = Run::start(Flags { saved: run.0.save(), ..Flags::default() });
    assert!(reads(&again, "/d/a.typ"));
    let (mut new, out) = Run::start(Flags { props: json!({ "path": "/d/new.typ" }), ..Flags::default() });
    let read = read_as(&mut new, &out, Err(tau_protocol::Error::new(tau_protocol::ErrorKind::NotFound, "/d/new.typ: no such file")));
    assert!(writes(&read, "/d/new.typ", ""));
}

#[test]
fn a_file_an_agent_may_have_changed_is_read_at_once() {
    let (mut run, _) = given("/tmp/a.typ", "Wings");
    let out = run.tell(Msg::FilesChanged);
    assert_eq!(out.iter().filter(|cmd| matches!(cmd, Cmd::Use { input, .. } if input["path"] == "/tmp/a.typ")).count(), 1);
    read_as(&mut run, &out, Ok("Wings, changed"));
    assert_eq!(run.buffer().text, "Wings, changed");
}

#[test]
fn changes_in_different_places_are_both_kept() {
    assert_eq!(merged("a b c", "A b c", "a b C").as_deref(), Some("A b C"));
    assert_eq!(merged("a b c", "a b c!", "a b c").as_deref(), Some("a b c!"));
    assert_eq!(merged("a b c", "a X c", "a Y c"), None);
}

#[test]
fn files_opened_join_the_editor_as_buffers_each_kept_as_it_is() {
    let (mut run, _) = given("/d/a.rs", "a\n");
    let opened = run.tell(Msg::Props(json!({ "path": "/d/b.rs", "at": { "line": 0, "character": 0 } })));
    assert!(reads(&opened, "/d/b.rs") && opened.contains(&Cmd::FocusField("text:2".into())));
    read_as(&mut run, &opened, Ok("b\n"));
    assert_eq!((run.editor().buffers.len(), run.buffer().path.as_str()), (2, "/d/b.rs"));
    run.tell(Msg::Edited { field: "text:1".into(), from: 0, to: 0, text: "x".into() });
    assert_eq!(run.editor().buffers[0].text, "xa\n", "what's typed goes to its own buffer");
    let back = run.tell(Msg::Props(json!({ "path": "/d/a.rs" })));
    assert!(back.contains(&Cmd::FocusField("text:1".into())) && !reads(&back, "/d/a.rs"), "not opened twice");
    let stepped = run.tell(Msg::Key { field: Some("text:1".into()), key: Key::Shortcut("cmd-shift-]".into()) });
    assert!(stepped.contains(&Cmd::FocusField("text:2".into())));
    let (again, out) = Run::start(Flags { saved: run.0.save(), ..Flags::default() });
    assert!(reads(&out, "/d/a.rs") && reads(&out, "/d/b.rs"));
    assert_eq!(again.editor().current, 1);
    let closed = run.tell(Msg::Pressed("close:2".into()));
    assert!(closed.contains(&Cmd::FocusField("text:1".into())));
    let last = run.tell(Msg::Pressed("close:1".into()));
    assert!(writes(&last, "/d/a.rs", "xa\n"), "saved as it closes");
    assert!(last.contains(&Cmd::Send { to: To::Owner, body: Message::Close }));
}

#[test]
fn a_call_with_a_line_puts_the_cursor_there() {
    let opened = called(1, json!({ "path": "/d/a.rs", "line": 3, "column": 5 }));
    assert_eq!(opened[0], Cmd::Start { plugin: "editor".into(), props: json!({ "path": "/d/a.rs", "at": { "line": 2, "character": 4 } }), show: false });
}

#[test]
fn command_option_f_replaces_one_at_a_time_or_all() {
    let (mut run, _) = given("/d/a.rs", "let a = a + a;\n");
    run.key("cmd-alt-f");
    run.tell(Msg::Typed { field: find::FIND.into(), text: "a".into() });
    run.tell(Msg::Typed { field: find::REPLACE.into(), text: "b".into() });
    let one = run.tell(Msg::Entered { field: find::REPLACE.into(), text: "b".into(), when: When::Next });
    assert!(one.contains(&Cmd::Edit { id: TEXT.into(), from: 4, to: 5, text: "b".into() }), "{one:?}");
    assert_eq!(run.buffer().text, "let b = a + a;\n");
    run.tell(Msg::Entered { field: find::REPLACE.into(), text: "bb".into(), when: When::Now });
    assert_eq!(run.buffer().text, "let b = bb + bb;\n");
}

#[test]
fn a_typst_file_is_shown_typeset_beside_it_when_asked() {
    let (mut run, _) = given("/d/notes/a.typ", "= Hi\n");
    let shown = |run: &Run| serde_json::to_string(&run.editor().view()).unwrap();
    assert!(!shown(&run).contains("Preview"));
    run.key("cmd-shift-v");
    assert!(shown(&run).contains(r#""Preview":{"field":"text:1","root":"/d/notes"}"#), "{}", shown(&run));
    let (again, _) = Run::start(Flags { saved: run.0.save(), ..Flags::default() });
    assert!(again.editor().previewing, "kept");
    let (mut code, _) = given("/d/a.rs", "fn main() {}\n");
    code.0.update(Msg::Key { field: Some(TEXT.into()), key: Key::Shortcut("cmd-shift-v".into()) }, 0);
    assert!(!shown(&code).contains("Preview"), "only Typst");
}

#[test]
fn what_its_server_finds_wrong_is_marked_and_said_and_watched_for() {
    let (mut run, watching) = served("/d/a.rs", "let x = ;\n");
    assert_eq!(used(&watching, "lsp.problems").map(|(_, input)| input["after"].clone()), Some(json!(0)));
    let found = json!({ "changed": 1, "problems": [{ "from": 8, "to": 9, "error": true, "message": "expected an expression" }] });
    let heard = run.answer(&watching, "lsp.problems", Ok(found));
    let note = marks(&heard).and_then(|marks| marks.iter().find(|mark| matches!(mark.look, Look::Note { .. }))).expect("a note");
    assert_eq!((note.from, note.to), (8, 9));
    assert!(matches!(&note.look, Look::Note { text, style } if text == "expected an expression" && style.wavy));
    assert_eq!(used(&heard, "lsp.problems").map(|(_, input)| input["after"].clone()), Some(json!(1)), "and watched for again");
    let typed = run.typed(0, 0, "  ");
    assert_eq!(run.buffer().problems[0].from, 10, "it moves with what's typed");
    let sent = run.wake(&typed, buffer::SEND_AFTER);
    let (_, edit) = used(&sent, "lsp.edit").expect("sent");
    assert_eq!((edit["text"].clone(), edit["changes"].clone()), (Value::Null, json!([{ "from": 0, "to": 0, "text": "  " }])), "what's changed, not the whole");
    assert_eq!(edit["base"], json!(1));
    let (call, _) = used(&sent, "lsp.edit").expect("sent");
    let stale = tau_protocol::Error::new(tau_protocol::ErrorKind::OutOfStep, "out of step");
    let resent = run.tell(Msg::Reply { call, part: Part::Done(Err(stale)) });
    assert_eq!(used(&resent, "lsp.edit").map(|(_, input)| input["text"].clone()), Some(json!("  let x = ;\n")), "out of step, the whole again");
}

#[test]
fn a_file_without_a_server_is_not_sent_again() {
    let (mut run, out) = given("/d/notes.txt", "hi");
    let sending = run.wake(&out, 0);
    let refused = run.answer(&sending, "lsp.edit", Err("no language server for this kind of file".into()));
    assert!(used(&refused, "lsp.problems").is_none());
    let typed = run.typed(2, 2, "!");
    assert!(woken(&typed, buffer::SEND_AFTER).is_none() && woken(&typed, complete::PAUSE).is_none());
}

#[test]
fn what_could_be_typed_is_asked_for_narrowed_moved_through_and_taken() {
    let (mut run, _) = served("/d/a.rs", "self.\n");
    let typed = run.typed(5, 5, "p");
    let asked = run.wake(&typed, complete::PAUSE);
    assert_eq!(used(&asked, "lsp.complete").map(|(_, input)| input["at"].clone()), Some(json!(6)));
    let items = json!([
        { "label": "push", "insert": "push", "detail": "fn(&mut self)", "filter": "push" },
        { "label": "pop", "insert": "pop", "detail": "fn(&mut self)", "filter": "pop" },
        { "label": "len", "insert": "len", "detail": "", "filter": "len" },
    ]);
    let shown = run.answer(&asked, "lsp.complete", Ok(items));
    let choices = |out: &[Cmd]| {
        marks(out).and_then(|marks| {
            marks.iter().find_map(|mark| match &mark.look {
                Look::Choices { choices, picked } => Some((mark.from, choices.iter().map(|c| c.label.clone()).collect::<Vec<_>>(), *picked)),
                _ => None,
            })
        })
    };
    assert_eq!(choices(&shown), Some((5, vec!["push".to_string(), "pop".to_string()], 0)));
    assert!(format!("{:?}", run.editor().view().ui).contains("\"down\""), "its keys are taken");
    let moved = run.key("down");
    assert_eq!(choices(&moved).map(|(_, _, picked)| picked), Some(1));
    let taken = run.key("tab");
    assert!(taken.contains(&Cmd::Edit { id: TEXT.into(), from: 5, to: 6, text: "pop".into() }), "{taken:?}");
    assert_eq!(run.buffer().text, "self.pop\n");
    assert!(marks(&taken).is_some_and(|marks| marks.iter().all(|mark| !matches!(mark.look, Look::Choices { .. }))));
}

#[test]
fn a_command_click_goes_to_where_it_is_made_and_a_word_rested_on_is_asked_about() {
    let (mut run, _) = served("/d/a.rs", "use b::f;\nf();\n");
    run.tell(Msg::Selected { field: TEXT.into(), from: 10, to: 10 });
    let asked = run.key("cmd-click");
    assert_eq!(used(&asked, "lsp.definition").map(|(_, input)| input["at"].clone()), Some(json!(10)));
    let opened = run.answer(&asked, "lsp.definition", Ok(json!({ "path": "/d/b.rs", "line": 2, "character": 3 })));
    assert!(reads(&opened, "/d/b.rs") && opened.contains(&Cmd::FocusField("text:2".into())));
    let peeked = run.tell(Msg::Peek { asked: 7, on: Peek::Field { id: TEXT.into(), at: 10, word: "f".into() } });
    assert_eq!(used(&peeked, "lsp.hover").map(|(_, input)| (input["line"].clone(), input["column"].clone())), Some((json!(2), json!(0))));
    let said = run.answer(&peeked, "lsp.hover", Ok(json!({ "typst": "#raw(\"fn f()\")", "settled": true })));
    assert!(said.contains(&Cmd::Peek { asked: 7, typst: Some("#raw(\"fn f()\")".into()) }));
}

#[test]
fn what_is_likely_typed_next_is_asked_for_once_typing_pauses_and_shown() {
    let (mut run, _) = given("/d/a.rs", "fn main() {\n    \n}\n");
    let typed = run.typed(16, 16, "l");
    let asked = run.wake(&typed, ghost::PAUSE);
    assert_eq!(used(&asked, "ghost.complete").map(|(_, input)| input["at"].clone()), Some(json!(17)));
    let shown = run.answer(&asked, "ghost.complete", Ok(json!("et x = 1;")));
    assert!(marks(&shown).is_some_and(|marks| marks.iter().any(|mark| mark.look == Look::Ghost { text: "et x = 1;".into() })));
    let taken = run.key("tab");
    assert!(taken.contains(&Cmd::Edit { id: TEXT.into(), from: 17, to: 17, text: "et x = 1;".into() }));
}
