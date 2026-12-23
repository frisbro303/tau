use serde_json::json;
use tau_protocol::{Cmd, Command, Flags, Grant, Heard, Key, Model, Msg, When};
use tau_sdk::App;

use super::*;

const PLAN: &str = r#"Here.
```json
{"title": "Hex meshes", "overview": "How the mesh is *numbered*.", "ideas": [
  {"part": "Numbering", "title": "Vertices by level", "file": "mesh.jl", "from": 2, "to": 3, "teach": "Coarse first.", "question": "Where do level-1 vertices start?", "answer": "At 8."},
  {"part": "Numbering", "title": "Edges become vertices", "needs": [1], "teach": "One per edge.", "question": "Which vertex is edge 3?", "answer": "npoints + 3"},
  {"part": "Faces", "title": "Four blocks", "teach": "Children in blocks.", "question": "", "answer": ""}
]}
```"#;

fn opus() -> Vec<Model> {
    let model = |id: &str| Model { provider: "claude".into(), id: id.into(), name: id.into(), about: String::new() };
    vec![model("claude-sonnet-4"), model("claude-opus-5")]
}

fn run(cmds: &[Cmd]) -> Option<String> {
    cmds.iter().find_map(|cmd| if let Cmd::Agent(GUIDE, Command::Run(prompt)) = cmd { Some(prompt.clone()) } else { None })
}

fn started() -> (Learn, Vec<Cmd>) {
    Learn::init(Flags { grants: Grant::all(), props: json!({ "path": "~/proj", "what": "the mesh numbering" }), ..Flags::default() })
}

fn say(learn: &mut Learn, text: &str, when: When) -> Vec<Cmd> {
    learn.update(Msg::Entered { field: SAY.into(), text: text.into(), when }, 0)
}

fn reply(learn: &mut Learn, said: &str) -> Vec<Cmd> {
    learn.update(Msg::Agent(GUIDE, Heard::Text(said.into())), 0);
    learn.update(Msg::Agent(GUIDE, Heard::Done { left: vec![] }), 0)
}

fn planned() -> Learn {
    let (mut learn, _) = started();
    let set = learn.update(Msg::Agent(GUIDE, Heard::Models { models: opus(), current: "claude/claude-opus-5".into() }), 0);
    assert!(run(&set).unwrap().contains("the mesh numbering"));
    reply(&mut learn, PLAN);
    learn
}

#[test]
fn the_teacher_plans_on_opus_once_its_model_is_set() {
    let (mut learn, first) = started();
    assert!(run(&first).is_none());
    let models = learn.update(Msg::Agent(GUIDE, Heard::Models { models: opus(), current: "claude/claude-sonnet-4".into() }), 0);
    assert!(models.contains(&Cmd::Agent(GUIDE, Command::SetModel("claude/claude-opus-5".into()))));
    let set = learn.update(Msg::Agent(GUIDE, Heard::ModelSet(Ok("claude/claude-opus-5".into()))), 0);
    let prompt = run(&set).unwrap();
    assert!(prompt.contains("lesson plan") && prompt.contains("~/proj"), "{prompt}");
}

#[test]
fn an_idea_asks_its_question_and_holds_the_learner_until_it_is_answered() {
    let mut learn = planned();
    assert_eq!(learn.count(), 3);
    say(&mut learn, "", When::Next);
    assert_eq!(learn.at, 1);
    assert_eq!(learn.open_question(1), Some(0));
    learn.update(Msg::Key { field: Some(SAY.into()), key: Key::Tab }, 0);
    assert_eq!(learn.at, 1);
    learn.update(Msg::Pressed("go:3".into()), 0);
    assert_eq!(learn.at, 1);
}

#[test]
fn a_wrong_answer_is_explained_and_asked_again_until_it_is_right() {
    let mut learn = planned();
    say(&mut learn, "", When::Next);
    let marking = say(&mut learn, "At 7", When::Next);
    let prompt = run(&marking).unwrap();
    assert!(prompt.contains("Where do level-1 vertices start?") && prompt.contains("At 8.") && prompt.contains("At 7"), "{prompt}");
    reply(&mut learn, r#"```json
{"verdict": "wrong", "feedback": "Count the *centre*.", "question": "How many vertices has level 0?", "answer": "7"}
```"#);
    assert_eq!(learn.turns[1].verdict, Some(Verdict::Wrong));
    assert_eq!(learn.open_question(1), Some(2));
    assert_eq!(learn.standing(1), Standing::Open);
    let again = say(&mut learn, "7, so 8", When::Next);
    assert!(run(&again).unwrap().contains("How many vertices has level 0?"));
    reply(&mut learn, r#"{"verdict": "right", "feedback": "Yes."}"#);
    assert_eq!(learn.standing(1), Standing::Retried);
    assert_eq!(learn.open_question(1), None);
    say(&mut learn, "", When::Next);
    assert_eq!(learn.at, 2);
}

#[test]
fn asking_with_cmd_enter_or_a_leading_question_mark_is_not_an_answer() {
    let mut learn = planned();
    say(&mut learn, "", When::Next);
    let asked = say(&mut learn, "why coarse first", When::Now);
    let prompt = run(&asked).unwrap();
    assert!(prompt.contains("They ask") && prompt.contains("idea 1 of 3") && prompt.contains("mesh.jl:2–3"), "{prompt}");
    reply(&mut learn, "So prefixes are *levels*.");
    assert_eq!(learn.turns[1].kind, Kind::Ask);
    assert!(learn.turns[1].reply.contains("levels"));
    say(&mut learn, "?and the edges", When::Next);
    assert_eq!(learn.turns[2].kind, Kind::Ask);
    assert_eq!(learn.open_question(1), Some(0));
}

#[test]
fn showing_the_answer_lets_the_learner_go_on_and_marks_the_idea_shaky() {
    let mut learn = planned();
    say(&mut learn, "", When::Next);
    learn.update(Msg::Pressed("show".into()), 0);
    assert_eq!(learn.standing(1), Standing::Shown);
    assert!(learn.turns.iter().any(|turn| turn.kind == Kind::Shown && turn.text == "At 8."));
    say(&mut learn, "", When::Next);
    assert_eq!(learn.at, 2);
}

#[test]
fn an_idea_without_a_question_does_not_hold_and_the_end_mixes_ideas() {
    let mut learn = planned();
    say(&mut learn, "", When::Next);
    learn.update(Msg::Pressed("show".into()), 0);
    say(&mut learn, "", When::Next);
    learn.update(Msg::Pressed("show".into()), 0);
    say(&mut learn, "", When::Next);
    assert_eq!(learn.at, 3);
    say(&mut learn, "", When::Next);
    assert_eq!(learn.at, learn.end());
    let mixing = learn.update(Msg::Pressed("mix".into()), 0);
    let prompt = run(&mixing).unwrap();
    assert!(prompt.contains("1. Vertices by level") && prompt.contains("2. Edges become vertices"), "{prompt}");
    reply(&mut learn, r#"{"question": "Trace edge 3 of level 1.", "answer": "vertex 22"}"#);
    assert_eq!(learn.open_question(learn.end()).map(|ix| learn.turns[ix].text.clone()), Some("Trace edge 3 of level 1.".into()));
    let marking = say(&mut learn, "22", When::Next);
    assert!(run(&marking).unwrap().contains("vertex 22"));
}

#[test]
fn a_lesson_is_kept_with_its_answers_and_what_waits_for_marking() {
    let mut learn = planned();
    say(&mut learn, "", When::Next);
    say(&mut learn, "At 8", When::Next);
    let (again, cmds) = Learn::init(Flags { grants: Grant::all(), saved: learn.save(), ..Flags::default() });
    assert_eq!((again.at, again.turns.len(), again.waiting.len()), (1, 2, 1));
    assert!(cmds.contains(&Cmd::Read("~/proj/mesh.jl".into())), "{cmds:?}");
}

#[test]
fn the_plan_is_read_in_parts() {
    let plan = plan::plan(PLAN).unwrap();
    let parts = plan::parts(&plan.ideas);
    assert_eq!(parts, vec![("Numbering".to_string(), 0..2), ("Faces".to_string(), 2..3)]);
    assert_eq!(plan::plan("no plan"), None);
    assert_eq!(plan.ideas[0].place(), "mesh.jl:2–3");
}

#[test]
fn the_tool_opens_a_session_of_it() {
    let (mut learn, _) = Learn::init(Flags::default());
    let cmds = learn.update(Msg::Call { tool: "learn".into(), input: json!({ "path": "~/p", "what": "the parser" }) }, 0);
    assert!(matches!(&cmds[0], Cmd::Start { plugin, props } if plugin == "learn" && props["what"] == "the parser"));
    let refused = learn.update(Msg::Call { tool: "learn".into(), input: json!({}) }, 0);
    assert!(matches!(&refused[0], Cmd::Answer(Err(_))));
}

#[test]
fn the_teacher_only_reads() {
    assert!(allow::reads_only("cd ~/p && git log --oneline | head") && !allow::reads_only("rm -rf x"));
    assert!(allow::allowed("write", "{}").is_err());
}
