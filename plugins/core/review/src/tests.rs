use serde_json::json;
use tau_protocol::{Cmd, Command, Flags, Grant, Heard, Key, Model, Msg, Scroll, When};
use tau_sdk::App;

use super::*;

const TOUR: &str = r#"Here it is.
```json
{"title": "Parser fix", "overview": "It *fixes* the parser.", "steps": [
  {"title": "The token", "file": "src/token.rs", "from": 2, "to": 3, "focus": [3], "note": "Tokens.", "check": ["Possible bug: none?"]},
  {"title": "The parse", "file": "src/parse.rs", "diff": "@@ -1,2 +1,2 @@\n-old\n+new\n same", "note": "Parsing."}
]}
```"#;

fn opus() -> Vec<Model> {
    let model = |id: &str| Model { provider: "claude".into(), id: id.into(), name: id.into(), about: String::new() };
    vec![model("claude-sonnet-4"), model("claude-opus-5")]
}

fn started() -> (Review, Vec<Cmd>) {
    Review::init(Flags { grants: Grant::all(), props: json!({ "path": "~/proj", "what": "the uncommitted changes" }), ..Flags::default() })
}

fn run(cmds: &[Cmd]) -> Option<String> {
    cmds.iter().find_map(|cmd| if let Cmd::Agent(GUIDE, Command::Run(prompt)) = cmd { Some(prompt.clone()) } else { None })
}

fn toured() -> Review {
    let (mut review, _) = started();
    review.update(Msg::Agent(GUIDE, Heard::Models { models: opus(), current: "claude/claude-opus-5".into() }), 0);
    review.update(Msg::Agent(GUIDE, Heard::Text(TOUR.into())), 0);
    review.update(Msg::Agent(GUIDE, Heard::Done { left: vec![] }), 0);
    review
}

#[test]
fn the_guide_tours_on_opus_once_its_model_is_set() {
    let (mut review, first) = started();
    assert!(run(&first).is_none());
    let models = review.update(Msg::Agent(GUIDE, Heard::Models { models: opus(), current: "claude/claude-sonnet-4".into() }), 0);
    assert!(models.contains(&Cmd::Agent(GUIDE, Command::SetModel("claude/claude-opus-5".into()))) && run(&models).is_none());
    let set = review.update(Msg::Agent(GUIDE, Heard::ModelSet(Ok("claude/claude-opus-5".into()))), 0);
    let prompt = run(&set).unwrap();
    assert!(prompt.contains("the uncommitted changes") && prompt.contains("~/proj"), "{prompt}");
}

#[test]
fn a_tour_reads_the_files_its_steps_show_but_not_those_given_as_diffs() {
    let mut review = toured();
    let cmds = review.update(Msg::Pressed("next".into()), 0);
    assert_eq!(review.tour.as_ref().unwrap().steps.len(), 2);
    let (_, again) = Review::init(Flags { grants: Grant::all(), saved: review.save(), ..Flags::default() });
    assert!(again.contains(&Cmd::Read("~/proj/src/token.rs".into())), "{again:?}");
    assert!(!again.iter().any(|cmd| matches!(cmd, Cmd::Read(path) if path.ends_with("parse.rs"))));
    assert!(cmds.contains(&Cmd::Scroll(Scroll::Top)) && review.at == 1);
}

#[test]
fn enter_comments_cmd_enter_asks_and_an_empty_enter_goes_on() {
    let mut review = toured();
    review.update(Msg::Entered { field: SAY.into(), text: String::new(), when: When::Next }, 0);
    assert_eq!(review.at, 1);
    review.update(Msg::Entered { field: SAY.into(), text: "Name this better".into(), when: When::Next }, 0);
    let asked = review.update(Msg::Entered { field: SAY.into(), text: "Why a Vec here?".into(), when: When::Now }, 5);
    let prompt = run(&asked).unwrap();
    assert!(prompt.contains("step 1 of 2") && prompt.contains("src/token.rs:2–3") && prompt.contains("Why a Vec here?"), "{prompt}");
    review.update(Msg::Agent(GUIDE, Heard::Text("Because *order* matters.".into())), 6);
    review.update(Msg::Agent(GUIDE, Heard::Done { left: vec![] }), 7);
    assert!(review.notes[1].answered && review.notes[1].answer.contains("order"));
    let markdown = review.markdown();
    assert!(markdown.contains("## 1. The token (src/token.rs:2–3)") && markdown.contains("- Name this better") && !markdown.contains("Why a Vec"), "{markdown}");
}

#[test]
fn questions_wait_their_turn_and_a_question_mark_asks_too() {
    let mut review = toured();
    let first = review.update(Msg::Entered { field: SAY.into(), text: "?what's this".into(), when: When::Next }, 0);
    assert!(run(&first).unwrap().contains("what's this"));
    let second = review.update(Msg::Entered { field: SAY.into(), text: "and that?".into(), when: When::Now }, 0);
    assert!(run(&second).is_none());
    let next = review.update(Msg::Agent(GUIDE, Heard::Done { left: vec![] }), 0);
    assert!(run(&next).unwrap().contains("and that?"));
}

#[test]
fn tab_steps_and_stays_within_the_tour() {
    let mut review = toured();
    for _ in 0..10 {
        review.update(Msg::Key { field: Some(SAY.into()), key: Key::Tab }, 0);
    }
    assert_eq!(review.at, 3);
    review.update(Msg::Key { field: Some(SAY.into()), key: Key::BackTab }, 0);
    assert_eq!(review.at, 2);
}

#[test]
fn a_comment_dropped_keeps_the_waiting_questions_straight() {
    let mut review = toured();
    review.update(Msg::Entered { field: SAY.into(), text: "one".into(), when: When::Next }, 0);
    review.update(Msg::Entered { field: SAY.into(), text: "first?".into(), when: When::Now }, 0);
    review.update(Msg::Entered { field: SAY.into(), text: "second?".into(), when: When::Now }, 0);
    review.update(Msg::Pressed("drop:0".into()), 0);
    let next = review.update(Msg::Agent(GUIDE, Heard::Done { left: vec![] }), 0);
    assert!(run(&next).unwrap().contains("second?"));
    assert_eq!(review.notes.len(), 2);
}

#[test]
fn the_tour_is_read_from_its_json_and_code_is_shown_by_line() {
    assert_eq!(tour::answer("no tour"), None);
    let tour = tour::answer(TOUR).unwrap();
    assert_eq!((tour.steps[0].place(), tour.steps[0].lang()), ("src/token.rs:2–3".to_string(), Some("rs")));
    assert_eq!(tour::excerpt("a\nb\nc\nd", Some(2), Some(3)), (2, "b\nc".to_string(), false));
    assert_eq!(tour::excerpt("", Some(5), None), (1, String::new(), false));
    let typst = code::numbered("x \"y\"", 7, &[7], Some("rs"), Some("/p/a.rs"));
    assert!(typst.contains("#let first = 7") && typst.contains("#let focus = (7, )") && typst.ends_with(r#"#raw(block: true, lang: "rs", "x \"y\"")"#));
    assert!(typst.contains(r#"#let file = "/p/a.rs""#) && typst.contains("link("));
    let diff = code::diff("--- a/a.rs\n+++ b/a.rs\n@@ -3,2 +10,3 @@ fn f\n a\n-b\n+c\n d", Some("rs"), Some("/p/a.rs"));
    assert!(diff.contains("#let numbers = (none, 10, none, 11, 12, )"), "{diff}");
}

#[test]
fn the_guide_only_reads() {
    for ok in ["git -C ~/p diff main...HEAD", "cd ~/p && git log --oneline | head -20", "rg -n foo src 2>/dev/null", "sed -n '10,40p' a.rs", "git branch -a"] {
        assert!(allow::reads_only(ok), "{ok}");
    }
    for bad in ["rm -rf x", "git checkout main", "echo hi > f", "sed -i 's/a/b/' f", "find . -delete", "cat $(which x)", "git diff --output=f", "git branch -D x", "git stash"] {
        assert!(!allow::reads_only(bad), "{bad}");
    }
    assert!(allow::allowed("read", r#"{"path": "/etc/hosts"}"#).is_ok() && allow::allowed("write", "{}").is_err());
}

#[test]
fn the_tool_opens_a_session_of_it() {
    let (mut review, _) = Review::init(Flags::default());
    let cmds = review.update(Msg::Call { tool: "review".into(), input: json!({ "path": "~/p", "what": "commit abc" }) }, 0);
    assert!(matches!(&cmds[0], Cmd::Start { plugin, props } if plugin == "review" && props["what"] == "commit abc"));
    assert!(matches!(&cmds[1], Cmd::Answer(Ok(_))));
    let refused = review.update(Msg::Call { tool: "review".into(), input: json!({}) }, 0);
    assert!(matches!(&refused[0], Cmd::Answer(Err(_))));
}

#[test]
fn a_line_ending_in_a_question_mark_is_asked_and_a_comment_can_be_asked_later() {
    let mut review = toured();
    let asked = review.update(Msg::Entered { field: SAY.into(), text: "What kind of map is this?".into(), when: When::Next }, 0);
    assert!(run(&asked).unwrap().contains("What kind of map"));
    review.update(Msg::Agent(GUIDE, Heard::Done { left: vec![] }), 0);
    review.update(Msg::Entered { field: SAY.into(), text: "Rename it".into(), when: When::Next }, 0);
    assert!(!review.notes[1].asked);
    let later = review.update(Msg::Pressed("ask:1".into()), 0);
    assert!(review.notes[1].asked && run(&later).unwrap().contains("Rename it"));
}

#[test]
fn steps_are_grouped_into_their_parts_in_order() {
    let step = |part: &str| Step { part: part.into(), ..Step::default() };
    let steps = [step("Data"), step("Data"), step(""), step(""), step("Flow"), step("Data")];
    let names: Vec<(String, std::ops::Range<usize>)> = tour::parts(&steps);
    assert_eq!(
        names,
        vec![("Data".into(), 0..2), ("".into(), 2..3), ("".into(), 3..4), ("Flow".into(), 4..5), ("Data".into(), 5..6)]
    );
}
