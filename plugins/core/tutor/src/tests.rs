use serde_json::json;
use tau_protocol::{Cmd, Command, File, Flags, Grant, Heard, Key, Look, Msg};
use tau_sdk::App;

use crate::fsrs::Grade;
use crate::grader::GRADER;
use crate::sheet::Item;
use crate::{HOME, SHEET, Tutor};

const FOLDER: &str = "~/.tau/tutor/groups";
/// The time, in seconds since 1970.
const NOON: i64 = 1_796_558_400;

fn file(name: &str, modified: u64) -> File {
    File { name: name.into(), folder: false, modified }
}

fn concept() -> String {
    json!({
        "title": "Group",
        "cites": [{ "source": "wiki", "at": "§1", "quote": "A group is a set" }],
        "concepts": [
            { "id": "assoc", "title": "Associativity", "q": "A group's operation is …", "a": "associative", "cite": { "source": "wiki", "at": "§1", "quote": "A group is a set" } },
            {
                "id": "unique", "title": "The identity is unique", "kind": "problem", "q": "Show the identity is unique.",
                "steps": ["Take two identities $e, f$.", "Then $e = e f = f$."], "a": "$e = e f = f$",
                "points": ["uses both identities"], "cite": { "source": "wiki", "at": "§2", "quote": "A group is a set" }
            }
        ]
    })
    .to_string()
}

fn files() -> Vec<(&'static str, String)> {
    vec![
        ("course.json", json!({ "title": "Groups", "about": "Groups, for a start.", "slides": ["group"] }).to_string()),
        ("sources.json", json!({ "wiki": { "title": "Group", "authors": ["Wikipedia"] } }).to_string()),
        ("group.json", concept()),
        ("group.typ", "A *group* is a set with an associative operation, an identity and inverses.".into()),
    ]
}

fn opened(grants: Vec<Grant>) -> Tutor {
    let (mut tutor, out) = Tutor::init(Flags { grants, ..Flags::default() });
    assert!(out.contains(&Cmd::List(HOME.into())) && out.contains(&Cmd::Clock));
    tutor.update(Msg::Clock { utc: NOON, offset: 60 }, 0);
    let folders = Ok(vec![File { name: "groups".into(), folder: true, modified: 0 }, File { name: ".git".into(), folder: true, modified: 0 }]);
    let listed = tutor.update(Msg::Listed { path: HOME.into(), files: folders }, 0);
    assert_eq!(listed, [Cmd::List(FOLDER.into())], "only the courses' folders");
    read_folder(&mut tutor, 1, &files());
    tutor
}

fn read_folder(tutor: &mut Tutor, modified: u64, files: &[(&str, String)]) -> Vec<Cmd> {
    let listing = files.iter().map(|(name, _)| file(name, modified)).collect();
    let asked = tutor.update(Msg::Listed { path: FOLDER.into(), files: Ok(listing) }, 0);
    for (name, text) in files {
        let path = format!("{FOLDER}/{name}");
        assert!(asked.contains(&Cmd::Read(path.clone())), "{name} is read");
        tutor.update(Msg::Read { path, text: Ok(text.clone()) }, 0);
    }
    asked
}

fn shortcut(tutor: &mut Tutor, keys: &str) -> Vec<Cmd> {
    tutor.update(Msg::Key { field: Some(SHEET.into()), key: Key::Shortcut(keys.into()) }, 0)
}

fn write(tutor: &mut Tutor, said: &str) -> Vec<Cmd> {
    let at = tutor.text.len();
    let out = tutor.update(Msg::Edited { field: SHEET.into(), from: at, to: at, text: said.into() }, 0);
    let end = tutor.text.len();
    tutor.update(Msg::Selected { field: SHEET.into(), from: end, to: end }, 0);
    out
}

fn current(tutor: &Tutor) -> Option<Item> {
    tutor.sheet.as_ref().and_then(|sheet| sheet.current.clone())
}

fn appended(out: &[Cmd], name: &str) -> Option<serde_json::Value> {
    out.iter().find_map(|cmd| match cmd {
        Cmd::Append { path, text } if path == &format!("{FOLDER}/{name}") => serde_json::from_str(text.trim()).ok(),
        _ => None,
    })
}

#[test]
fn courses_are_read_from_their_folders_and_shown_on_the_desk() {
    let tutor = opened(vec![]);
    assert!(tutor.loaded);
    let course = &tutor.courses[0];
    assert_eq!((course.outline.title.as_str(), course.concepts.len(), course.concepts[0].cards.len()), ("Groups", 2, 1));
    assert!(course.problems.is_empty(), "{:?}", course.problems);
    assert!(format!("{:?}", tutor.view().ui).contains("Next: Group"));
}

#[test]
fn a_group_of_courses_is_shown_together() {
    let (mut tutor, _) = Tutor::init(Flags::default());
    tutor.update(Msg::Clock { utc: NOON, offset: 60 }, 0);
    let names = ["first", "second", "alone"];
    let folders = Ok(names.iter().map(|name| File { name: (*name).into(), folder: true, modified: 0 }).collect());
    tutor.update(Msg::Listed { path: HOME.into(), files: folders }, 0);
    for (name, title, group) in [("first", "1 · Basics", "A book"), ("second", "2 · Further", "A book"), ("alone", "Zebras", "")] {
        let folder = format!("{HOME}/{name}");
        let mut course = files();
        course[0].1 = json!({ "title": title, "group": group, "slides": ["group"] }).to_string();
        tutor.update(Msg::Listed { path: folder.clone(), files: Ok(course.iter().map(|(name, _)| file(name, 1)).collect()) }, 0);
        for (name, text) in &course {
            tutor.update(Msg::Read { path: format!("{folder}/{name}"), text: Ok(text.clone()) }, 0);
        }
    }
    let titles: Vec<&str> = tutor.courses.iter().map(|course| course.outline.title.as_str()).collect();
    assert_eq!(titles, ["1 · Basics", "2 · Further", "Zebras"], "the group's courses together, where its name sorts");
    let graph = format!("{:?}", tutor.view().ui);
    assert!(graph.contains("A book") && graph.contains("1 · Basics") && graph.contains("2 · Further") && graph.contains("Zebras"), "all on the corpus");
}

#[test]
fn a_groups_map_shows_its_concepts_and_what_they_need_and_opens_their_slides() {
    let (mut tutor, _) = Tutor::init(Flags::default());
    tutor.update(Msg::Clock { utc: NOON, offset: 60 }, 0);
    let names = ["first", "second"];
    let folders = Ok(names.iter().map(|name| File { name: (*name).into(), folder: true, modified: 0 }).collect());
    tutor.update(Msg::Listed { path: HOME.into(), files: folders }, 0);
    for (name, title) in [("first", "1 · Basics"), ("second", "2 · Further")] {
        let folder = format!("{HOME}/{name}");
        let mut course = files();
        course[0].1 = json!({ "title": title, "group": "A book", "slides": ["group"] }).to_string();
        if name == "second" {
            let mut slide: serde_json::Value = serde_json::from_str(&concept()).unwrap();
            slide["concepts"][1]["needs"] = json!(["assoc", "first/assoc"]);
            slide["concepts"][0]["needs"] = json!(["nowhere"]);
            course[2].1 = slide.to_string();
        }
        tutor.update(Msg::Listed { path: folder.clone(), files: Ok(course.iter().map(|(name, _)| file(name, 1)).collect()) }, 0);
        for (name, text) in &course {
            tutor.update(Msg::Read { path: format!("{folder}/{name}"), text: Ok(text.clone()) }, 0);
        }
    }
    assert!(tutor.courses[1].problems.iter().any(|problem| problem.contains("nowhere")), "a need that isn't a concept is a problem");
    let view = tutor.view();
    let Some(tau_protocol::Node::Div(page)) = view.ui else { panic!() };
    let found = page.children.iter().find_map(|node| match node {
        tau_protocol::Node::Graph(graph) => Some(graph.clone()),
        _ => None,
    });
    let graph = found.expect("the corpus, first thing");
    assert_eq!(graph.dots.len(), 4);
    assert!(graph.lines.is_empty(), "a cloud, no edges");
    assert!(graph.dots.iter().all(|a| graph.dots.iter().filter(|b| ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt() < 2. * a.r).count() == 1), "apart");
    assert!(graph.areas.iter().any(|area| area.level == 0 && area.name == "A book"), "the group around its courses");
    assert_eq!(graph.areas.iter().filter(|area| area.level == 1).count(), 2, "a circle a course");
    let press = graph.dots.iter().find(|dot| dot.name == "The identity is unique" && dot.press.as_deref().is_some_and(|p| p.contains("second"))).and_then(|dot| dot.press.clone()).unwrap();
    tutor.update(Msg::Pressed(press), 0);
    let shown = format!("{:?}", tutor.view().ui);
    assert!(shown.contains("Back to the corpus") && shown.contains("Learn this slide"), "its slide, to read, and to learn");
    tutor.update(Msg::Key { field: None, key: Key::Escape }, 0);
    assert!(tutor.sheet.is_none() && tutor.corpus().graph.selected.is_some(), "back to the corpus, where it was");
    tutor.update(Msg::Pressed(format!("learn:{HOME}/second|unique")), 0);
    assert_eq!(current(&tutor), Some(Item::Card(format!("{HOME}/second"), "assoc/first".into())), "its exercises at once, the slide read");
    tutor.update(Msg::Key { field: None, key: Key::Escape }, 0);
    tutor.cursor = Some(format!("spot:{HOME}/first|unique"));
    tutor.update(Msg::Key { field: None, key: Key::Char('s') }, 0);
    let mut pile = vec![current(&tutor).unwrap()];
    pile.extend(tutor.sheet.as_ref().unwrap().queue.iter().cloned());
    assert_eq!(pile, [Item::Slide(format!("{HOME}/first"), "unique".into()), Item::Card(format!("{HOME}/first"), "unique/first".into())], "s studies only what's picked");
    tutor.update(Msg::Key { field: None, key: Key::Escape }, 0);
    tutor.cursor = Some(format!("c:{HOME}/second"));
    tutor.update(Msg::Key { field: None, key: Key::Char('s') }, 0);
    assert_eq!(current(&tutor), Some(Item::Slide(format!("{HOME}/second"), "assoc".into())), "a course picked: its own next lesson");
}

#[test]
fn the_corpus_is_walked_a_level_at_a_time() {
    let mut tutor = opened(vec![]);
    let key = |tutor: &mut Tutor, key: Key| tutor.update(Msg::Key { field: None, key }, 0);
    let at = |tutor: &Tutor| {
        let corpus = tutor.corpus();
        let graph = corpus.graph;
        (graph.area.map(|i| graph.areas[i].name.clone()), graph.selected.map(|i| graph.dots[i].name.clone()), graph.frame.map(|i| graph.areas[i].name.clone()))
    };
    assert_eq!(at(&tutor), (None, None, None));
    key(&mut tutor, Key::Char('j'));
    assert_eq!(at(&tutor), (Some("Groups".into()), None, None), "the course, at the top");
    key(&mut tutor, Key::Enter);
    assert_eq!(at(&tutor), (Some("Group".into()), None, Some("Groups".into())), "in it: its slide, the course framed");
    key(&mut tutor, Key::Enter);
    assert_eq!(at(&tutor), (None, Some("Associativity".into()), Some("Group".into())), "in the slide: the concept next to learn");
    let moved: Vec<Option<String>> = [Key::Right, Key::Left, Key::Down, Key::Up, Key::Char('l'), Key::Char('h')]
        .into_iter()
        .map(|way| {
            key(&mut tutor, way);
            at(&tutor).1
        })
        .collect();
    assert!(moved.iter().all(Option::is_some) && moved.iter().any(|name| name.as_deref() == Some("The identity is unique")), "{moved:?}");
    key(&mut tutor, Key::Tab);
    let after = at(&tutor).1;
    key(&mut tutor, Key::Tab);
    let again = at(&tutor).1;
    key(&mut tutor, Key::BackTab);
    assert!(after != again && at(&tutor).1 == after, "Tab on in order, round again, ⇧Tab back");
    key(&mut tutor, Key::Char('='));
    key(&mut tutor, Key::Char('0'));
    assert_eq!((tutor.corpus().graph.zooms, tutor.corpus().graph.fits), (1, 1));
    key(&mut tutor, Key::Enter);
    assert!(tutor.sheet.as_ref().is_some_and(|sheet| sheet.browsing), "↵ on a concept opens its slide");
    key(&mut tutor, Key::Escape);
    key(&mut tutor, Key::Escape);
    assert_eq!(at(&tutor).0, Some("Group".into()), "out a level");
    key(&mut tutor, Key::Escape);
    key(&mut tutor, Key::Escape);
    assert_eq!(at(&tutor), (None, None, None), "out of it all");
    key(&mut tutor, Key::Enter);
    assert_eq!(current(&tutor), Some(Item::Slide(FOLDER.into(), "assoc".into())), "and ↵ studies");
}

#[test]
fn studying_is_one_go_a_slide_then_its_exercises_then_reviews_mixed_in() {
    let (mut tutor, _) = Tutor::init(Flags::default());
    tutor.update(Msg::Clock { utc: NOON, offset: 60 }, 0);
    let folders = Ok(["first", "second"].iter().map(|name| File { name: (*name).into(), folder: true, modified: 0 }).collect());
    tutor.update(Msg::Listed { path: HOME.into(), files: folders }, 0);
    let long_ago = (NOON - 20 * 86_400) * 1000;
    for name in ["first", "second"] {
        let folder = format!("{HOME}/{name}");
        let mut course = files();
        if name == "first" {
            let reviews = ["assoc/first", "unique/first"].map(|card| json!({ "card": card, "at": long_ago, "grade": 3 }).to_string()).join("\n");
            course.push(("reviews.jsonl", reviews));
        }
        tutor.update(Msg::Listed { path: folder.clone(), files: Ok(course.iter().map(|(name, _)| file(name, 1)).collect()) }, 0);
        for (name, text) in &course {
            tutor.update(Msg::Read { path: format!("{folder}/{name}"), text: Ok(text.clone()) }, 0);
        }
    }
    assert!(format!("{:?}", tutor.view().ui).contains("with 2 reviews mixed in"));
    tutor.update(Msg::Key { field: None, key: Key::Enter }, 0);
    let (second, first) = (format!("{HOME}/second"), format!("{HOME}/first"));
    let mut pile = vec![current(&tutor).unwrap()];
    pile.extend(tutor.sheet.as_ref().unwrap().queue.iter().cloned());
    assert_eq!(
        pile,
        [
            Item::Slide(second.clone(), "assoc".into()),
            Item::Card(second.clone(), "assoc/first".into()),
            Item::Card(second, "unique/first".into()),
            Item::Card(first.clone(), "assoc/first".into()),
            Item::Card(first, "unique/first".into()),
        ],
        "the new slide's exercises straight after it, then what's due"
    );
}

#[test]
fn a_course_changed_on_disk_is_read_again_and_reviews_made_meanwhile_are_kept() {
    let mut tutor = opened(vec![]);
    tutor.update(Msg::Pressed(format!("study:{FOLDER}")), 0);
    tutor.update(Msg::Pressed("on".into()), 0);
    shortcut(&mut tutor, "cmd-enter");
    shortcut(&mut tutor, "3");
    assert!(tutor.update(Msg::Listed { path: FOLDER.into(), files: Ok(files().iter().map(|(name, _)| file(name, 1)).collect()) }, 0).is_empty(), "unchanged");
    let mut changed = files();
    changed[0].1 = json!({ "title": "Groups, renamed", "slides": ["group"] }).to_string();
    read_folder(&mut tutor, 2, &changed);
    assert_eq!(tutor.courses[0].outline.title, "Groups, renamed");
    assert_eq!(tutor.courses[0].reviews.len(), 1, "the review not yet read back");
}

#[test]
fn a_new_concept_is_its_slide_then_its_cards_a_recall_card_turned_and_graded() {
    let mut tutor = opened(vec![]);
    let started = tutor.update(Msg::Key { field: None, key: Key::Enter }, 0);
    assert!(started.is_empty() || !started.iter().any(|cmd| matches!(cmd, Cmd::FocusField(_))), "a slide has nothing to write in");
    assert_eq!(current(&tutor), Some(Item::Slide(FOLDER.into(), "assoc".into())));
    let on = tutor.update(Msg::Key { field: None, key: Key::Enter }, 0);
    assert_eq!(current(&tutor), Some(Item::Card(FOLDER.into(), "assoc/first".into())));
    assert!(on.contains(&Cmd::FocusField(SHEET.into())), "the sheet's to write on");
    assert!(!tutor.keys().contains(&"3".to_string()), "digits are written till the card's turned");
    shortcut(&mut tutor, "cmd-enter");
    assert!(tutor.sheet.as_ref().unwrap().turned);
    assert!(tutor.keys().contains(&"3".to_string()));
    let graded = shortcut(&mut tutor, "2");
    let review = appended(&graded, "reviews.jsonl").expect("the review's appended");
    assert_eq!((review["card"].as_str(), review["grade"].as_u64()), (Some("assoc/first"), Some(2)));
    assert_eq!(review["at"].as_i64(), Some(NOON * 1000));
    assert_eq!(current(&tutor), Some(Item::Card(FOLDER.into(), "unique/first".into())));
}

fn asked(out: &[Cmd]) -> Option<String> {
    out.iter().find_map(|cmd| if let Cmd::Agent(GRADER, Command::Run(prompt)) = cmd { Some(prompt.clone()) } else { None })
}

fn marks(tutor: &mut Tutor, reply: &str) -> Vec<Cmd> {
    tutor.update(Msg::Agent(GRADER, Heard::Text(reply.into())), 0);
    tutor.update(Msg::Agent(GRADER, Heard::Done { left: vec![] }), 0)
}

#[test]
fn answers_are_handed_in_and_marked_in_the_background_while_the_next_card_is_taken() {
    let mut tutor = opened(vec![Grant::Models]);
    tutor.update(Msg::Pressed(format!("study:{FOLDER}")), 0);
    tutor.update(Msg::Pressed("on".into()), 0);
    write(&mut tutor, "associative");
    let handed = shortcut(&mut tutor, "cmd-enter");
    let prompt = asked(&handed).expect("a recall card's answer goes to the grader");
    assert!(prompt.contains("<recall/>") && prompt.contains("<learner_work>\nassociative"));
    assert_eq!(current(&tutor), Some(Item::Card(FOLDER.into(), "unique/first".into())), "on to the next at once");
    assert!(!tutor.keys().contains(&"3".to_string()), "no grading by hand");
    write(&mut tutor, "Let $e, f$ be identities. Then $e = f e = e$.");
    let second = tutor.update(Msg::Key { field: Some(SHEET.into()), key: Key::Shortcut("cmd-enter".into()) }, 5000);
    assert!(asked(&second).is_none(), "it waits for the first to be marked");
    assert_eq!(current(&tutor), None, "the pile's done");
    let first = marks(&mut tutor, r#"{"marks": [{"quote": "associative", "ok": true, "note": "yes"}], "verdict": "Right.", "score": 92}"#);
    let review = appended(&first, "reviews.jsonl").expect("the grader's score is the review");
    assert_eq!((review["card"].as_str(), review["score"].as_f64(), review["grade"].as_u64()), (Some("assoc/first"), Some(92.), Some(4)));
    assert_eq!(review["at"].as_i64(), Some(NOON * 1000), "when it was handed in");
    let prompt = asked(&first).expect("then the next is marked");
    assert!(prompt.contains("<learner_work>\nLet $e, f$"));
    let second = marks(&mut tutor, r#"{"marks": [{"quote": "$e = f e = e$", "ok": false, "note": "should end in $f$"}], "verdict": "Nearly.", "feedback": "", "score": 58}"#);
    assert_eq!(appended(&second, "answers.jsonl").unwrap()["score"].as_f64(), Some(58.));
    assert_eq!(tutor.courses[0].reviews.len(), 2);
    assert_eq!(current(&tutor), Some(Item::Feedback(NOON * 1000)), "the first handed back as soon as it's marked");
    assert!(format!("{:?}", tutor.view().blocks).contains("Right."));
    tutor.update(Msg::Pressed("on".into()), 0);
    let shown = format!("{:?}", tutor.view().blocks);
    assert!(shown.contains("Nearly.") && shown.contains("58 · Hard") && shown.contains("should end in"), "then the second");
    assert_eq!(tutor.unread().len(), 1, "the first read");
}

#[test]
fn marked_work_comes_back_a_while_after_its_handed_in_or_when_the_pile_is_done() {
    let mut tutor = opened(vec![Grant::Models]);
    tutor.update(Msg::Pressed(format!("study:{FOLDER}")), 0);
    tutor.update(Msg::Pressed("on".into()), 0);
    write(&mut tutor, "associative");
    shortcut(&mut tutor, "cmd-enter");
    marks(&mut tutor, r#"{"marks": [], "verdict": "Right.", "score": 92}"#);
    assert_eq!(current(&tutor), Some(Item::Card(FOLDER.into(), "unique/first".into())), "not at once");
    assert!(!tutor.sheet.as_ref().unwrap().queue.iter().any(|item| matches!(item, Item::Feedback(_))));
    let extra = Item::Card(FOLDER.into(), "assoc/first".into());
    tutor.sheet.as_mut().unwrap().queue.extend([extra.clone(), extra.clone()]);
    write(&mut tutor, "$e = f$");
    tutor.update(Msg::Key { field: Some(SHEET.into()), key: Key::Shortcut("cmd-enter".into()) }, 60_000);
    assert_eq!(current(&tutor), Some(extra.clone()), "a minute on, it isn't back yet");
    write(&mut tutor, "associative");
    tutor.update(Msg::Key { field: Some(SHEET.into()), key: Key::Shortcut("cmd-enter".into()) }, crate::sheet::RETURN_AFTER as u64 + 1);
    assert_eq!(current(&tutor), Some(Item::Feedback(NOON * 1000)), "ten minutes on, it's a second look");
    tutor.update(Msg::Pressed("on".into()), crate::sheet::RETURN_AFTER as u64 + 2);
    assert_eq!(current(&tutor), Some(extra));
    shortcut(&mut tutor, "escape");
    let (mut again, _) = Tutor::init(Flags { saved: tutor.save(), grants: vec![Grant::Models], ..Flags::default() });
    again.update(Msg::Clock { utc: NOON, offset: 60 }, 0);
    again.courses = tutor.courses.clone();
    assert!(again.unread().is_empty(), "read, and kept read");
}

#[test]
fn marked_work_not_yet_back_is_kept_till_read() {
    let mut tutor = opened(vec![Grant::Models]);
    tutor.update(Msg::Pressed(format!("study:{FOLDER}")), 0);
    tutor.update(Msg::Pressed("on".into()), 0);
    write(&mut tutor, "associative");
    shortcut(&mut tutor, "cmd-enter");
    marks(&mut tutor, r#"{"marks": [], "verdict": "Right.", "score": 92}"#);
    shortcut(&mut tutor, "escape");
    let (mut again, _) = Tutor::init(Flags { saved: tutor.save(), grants: vec![Grant::Models], ..Flags::default() });
    again.update(Msg::Clock { utc: NOON, offset: 60 }, 0);
    again.courses = tutor.courses.clone();
    assert_eq!(again.unread().len(), 1, "unread, kept: it's in the answers, newer than what's been read");
}

#[test]
fn an_answer_that_uses_what_its_concept_builds_on_counts_for_that_too() {
    let mut tutor = opened(vec![Grant::Models]);
    let mut slide: serde_json::Value = serde_json::from_str(&concept()).unwrap();
    slide["concepts"][1]["needs"] = json!(["assoc"]);
    let mut course = files();
    course[2].1 = slide.to_string();
    read_folder(&mut tutor, 2, &course);
    tutor.update(Msg::Pressed(format!("study:{FOLDER}")), 0);
    tutor.update(Msg::Pressed("on".into()), 0);
    write(&mut tutor, "associative");
    shortcut(&mut tutor, "cmd-enter");
    marks(&mut tutor, r#"{"marks": [], "verdict": "Right.", "score": 92}"#);
    write(&mut tutor, "$e = e f = f$, by associativity");
    let handed = shortcut(&mut tutor, "cmd-enter");
    let prompt = asked(&handed).expect("marked");
    assert!(prompt.contains("<prerequisite id=\"p1\" title=\"Associativity\">"), "told what it builds on, met already");
    let before = tutor.courses[0].states["assoc"];
    let marked = marks(&mut tutor, r#"{"marks": [], "verdict": "Right.", "score": 90, "uses": [{"id": "p1", "score": 30}, {"id": "p9", "score": 90}]}"#);
    let implied: Vec<serde_json::Value> = marked
        .iter()
        .filter_map(|cmd| match cmd {
            Cmd::Append { path, text } if path.ends_with("reviews.jsonl") => serde_json::from_str::<serde_json::Value>(text.trim()).ok(),
            _ => None,
        })
        .filter(|review| review["via"].is_string())
        .collect();
    assert_eq!(implied.len(), 1, "only what it was told of");
    assert_eq!((implied[0]["card"].as_str(), implied[0]["via"].as_str(), implied[0]["score"].as_f64()), (Some("assoc/first"), Some("groups/unique/first"), Some(30.)));
    let after = tutor.courses[0].states["assoc"];
    assert!(after.memory.stability < before.memory.stability, "a wrong use counts against it");
    assert!(appended(&marked, "answers.jsonl").unwrap()["feedback"].as_str().unwrap().contains("Also used: ✗ Associativity"));
}

#[test]
fn feedback_is_shown_where_its_studied_and_the_rest_kept() {
    let mut tutor = opened(vec![Grant::Models]);
    tutor.courses[0].attempts.push(crate::course::Attempt { card: "assoc/first".into(), at: NOON * 1000 - 1000, q: None, a: None, answer: "a".into(), feedback: "Old.".into(), grade: Some(3), score: Some(80.) });
    tutor.courses[0].attempts.push(crate::course::Attempt { card: "unique/first".into(), at: NOON * 1000 - 500, q: None, a: None, answer: "b".into(), feedback: "Newer.".into(), grade: Some(3), score: Some(80.) });
    tutor.update(Msg::Pressed(format!("spot:{FOLDER}|unique")), 0);
    tutor.update(Msg::Key { field: None, key: Key::Escape }, 0);
    tutor.update(Msg::Key { field: None, key: Key::Char('s') }, 0);
    assert_eq!(current(&tutor), Some(Item::Feedback(NOON * 1000 - 500)), "only what's picked");
    tutor.update(Msg::Pressed("on".into()), 0);
    assert_eq!(tutor.unread(), [Item::Feedback(NOON * 1000 - 1000)], "the older, unseen, kept");
}

#[test]
fn an_answer_that_cant_be_marked_is_asked_again_and_what_is_marking_survives_closing() {
    let mut tutor = opened(vec![Grant::Models]);
    tutor.update(Msg::Pressed(format!("study:{FOLDER}")), 0);
    tutor.update(Msg::Pressed("on".into()), 0);
    write(&mut tutor, "associative");
    shortcut(&mut tutor, "cmd-enter");
    let saved = tutor.save().unwrap();
    assert!(saved.contains("\"marking\"") && saved.contains("associative"), "kept to mark later");
    let (mut again, _) = Tutor::init(Flags { grants: vec![Grant::Models], saved: Some(saved), ..Flags::default() });
    assert_eq!(again.grader.jobs().len(), 1);
    again.update(Msg::Agent(GRADER, Heard::Error("overloaded".into())), 0);
    tutor.update(Msg::Agent(GRADER, Heard::Error("overloaded".into())), 0);
    let failed = tutor.update(Msg::Agent(GRADER, Heard::Done { left: vec![] }), 0);
    assert!(appended(&failed, "reviews.jsonl").is_none(), "not reviewed");
    assert!(tutor.courses[0].states.is_empty(), "so the concept is still new");
    assert!(format!("{:?}", tutor.view().blocks).contains("asked again") || tutor.sheet.as_ref().is_some_and(|sheet| sheet.current.is_some()));
}

#[test]
fn without_models_the_solution_is_shown_to_mark_by_hand() {
    let mut tutor = opened(vec![]);
    tutor.update(Msg::Pressed(format!("study:{FOLDER}")), 0);
    tutor.update(Msg::Pressed("on".into()), 0);
    shortcut(&mut tutor, "cmd-enter");
    shortcut(&mut tutor, "3");
    let empty = shortcut(&mut tutor, "cmd-enter");
    assert!(empty.is_empty() || tutor.failed.is_some(), "nothing written, nothing handed in");
    write(&mut tutor, "$e = e f = f$");
    let handed = shortcut(&mut tutor, "cmd-enter");
    assert!(!handed.iter().any(|cmd| matches!(cmd, Cmd::Agent(..))));
    assert!(tutor.grading() && format!("{:?}", tutor.view().blocks).contains("uses both identities"));
}

#[test]
fn what_is_written_is_kept_till_it_is_graded() {
    let mut tutor = opened(vec![]);
    tutor.update(Msg::Pressed(format!("study:{FOLDER}")), 0);
    tutor.update(Msg::Pressed("on".into()), 0);
    write(&mut tutor, "associative");
    let (_, again) = Tutor::init(Flags { saved: tutor.save(), ..Flags::default() });
    assert!(again.contains(&Cmd::List(HOME.into())));
    let mut tutor = Tutor::init(Flags { saved: tutor.save(), ..Flags::default() }).0;
    tutor.update(Msg::Clock { utc: NOON, offset: 60 }, 0);
    tutor.update(Msg::Listed { path: HOME.into(), files: Ok(vec![File { name: "groups".into(), folder: true, modified: 0 }]) }, 0);
    read_folder(&mut tutor, 1, &files());
    tutor.update(Msg::Pressed(format!("study:{FOLDER}")), 0);
    let card = tutor.update(Msg::Pressed("on".into()), 0);
    assert!(card.contains(&Cmd::SetField { id: SHEET.into(), text: "associative".into() }));
}

#[test]
fn math_is_completed_with_tab() {
    let mut tutor = opened(vec![]);
    tutor.update(Msg::Pressed(format!("study:{FOLDER}")), 0);
    tutor.update(Msg::Pressed("on".into()), 0);
    write(&mut tutor, "$alp");
    assert!(tutor.keys().contains(&"tab".to_string()));
    let done = shortcut(&mut tutor, "tab");
    assert!(done.contains(&Cmd::Edit { id: SHEET.into(), from: 1, to: 4, text: "alpha".into() }));
    assert_eq!(tutor.text, "$alpha");
}


#[test]
fn a_dollar_opens_and_closes_math_and_steps_over_its_close() {
    let mut tutor = opened(vec![]);
    tutor.update(Msg::Pressed(format!("study:{FOLDER}")), 0);
    tutor.update(Msg::Pressed("on".into()), 0);
    let opened = tutor.update(Msg::Edited { field: SHEET.into(), from: 0, to: 0, text: "$".into() }, 0);
    assert!(opened.contains(&Cmd::Edit { id: SHEET.into(), from: 1, to: 1, text: "$".into() }));
    assert!(opened.contains(&Cmd::Select { id: SHEET.into(), from: 1, to: 1 }));
    assert_eq!(tutor.text, "$$");
    tutor.update(Msg::Edited { field: SHEET.into(), from: 1, to: 1, text: "x".into() }, 0);
    tutor.update(Msg::Edited { field: SHEET.into(), from: 2, to: 2, text: "$".into() }, 0);
    assert_eq!(tutor.text, "$x$", "stepped over");
    tutor.update(Msg::Edited { field: SHEET.into(), from: 3, to: 3, text: " ".into() }, 0);
    tutor.update(Msg::Edited { field: SHEET.into(), from: 4, to: 4, text: "$".into() }, 0);
    assert_eq!(tutor.text, "$x$ $$");
    tutor.update(Msg::Edited { field: SHEET.into(), from: 4, to: 5, text: String::new() }, 0);
    assert_eq!(tutor.text, "$x$ ", "an empty pair deleted whole");
}

#[test]
fn the_time_set_aside_decides_whether_a_new_concept_comes() {
    let mut tutor = opened(vec![]);
    assert!(tutor.room_for(&tutor.courses[0]), "twenty minutes hold a slide and two cards");
    for _ in 0..3 {
        tutor.update(Msg::Pressed("budget:-5".into()), 0);
    }
    assert_eq!(tutor.budget, 5);
    assert!(!tutor.room_for(&tutor.courses[0]), "five don't");
    let shown = format!("{:?}", tutor.view().ui);
    assert!(shown.contains("min left today") && !shown.contains("Study anyway"), "minutes left: it's offered as it is");
    tutor.update(Msg::Key { field: None, key: Key::Char('s') }, 0);
    assert_eq!(current(&tutor), Some(Item::Slide(FOLDER.into(), "assoc".into())), "unless asked for");
    let (again, _) = Tutor::init(Flags { saved: tutor.save(), ..Flags::default() });
    assert_eq!(again.budget, 5, "kept");
}

#[test]
fn a_courses_pictures_are_found_in_its_folder() {
    let shown = crate::view::located(FOLDER, "#image(\"figures/a.svg\") #image(\"/abs.png\") #image(\"~/x.png\")");
    assert_eq!(shown, format!("#image(\"{FOLDER}/figures/a.svg\") #image(\"/abs.png\") #image(\"~/x.png\")"));
}

#[test]
fn the_days_study_time_is_put_in_the_plan_once_a_day() {
    let (mut tutor, _) = Tutor::init(Flags::default());
    tutor.update(Msg::Clock { utc: NOON, offset: 60 }, 0);
    tutor.update(Msg::Listed { path: HOME.into(), files: Ok(vec![File { name: "groups".into(), folder: true, modified: 0 }]) }, 0);
    let listing = files().iter().map(|(name, _)| file(name, 1)).collect();
    tutor.update(Msg::Listed { path: FOLDER.into(), files: Ok(listing) }, 0);
    let mut told = vec![];
    for (name, text) in files() {
        told.extend(tutor.update(Msg::Read { path: format!("{FOLDER}/{name}"), text: Ok(text) }, 0));
    }
    let planned: Vec<&serde_json::Value> = told.iter().filter_map(|cmd| if let Cmd::Start { plugin, props } = cmd { (plugin == "planner").then_some(props) } else { None }).collect();
    assert_eq!(planned.len(), 1);
    assert_eq!((planned[0]["add"]["title"].as_str(), planned[0]["add"]["why"].as_str()), (Some("Study in Tutor"), Some("then Group")));
    assert_eq!(planned[0]["add"]["minutes"].as_u64(), Some(20));
    let mut again = files();
    again[0].1 = json!({ "title": "Groups!", "slides": ["group"] }).to_string();
    let reread = read_folder(&mut tutor, 2, &again);
    assert!(!reread.iter().any(|cmd| matches!(cmd, Cmd::Start { .. })), "once a day");
    let (later, _) = Tutor::init(Flags { saved: tutor.save(), ..Flags::default() });
    assert_eq!(later.planned, tutor.today());
}

#[test]
fn of_whats_due_what_builds_on_the_rest_goes_first_and_can_count_for_it() {
    let mut tutor = opened(vec![Grant::Models]);
    let mut slide: serde_json::Value = serde_json::from_str(&concept()).unwrap();
    slide["concepts"][1]["needs"] = json!(["assoc"]);
    let mut course = files();
    course[2].1 = slide.to_string();
    read_folder(&mut tutor, 2, &course);
    let long_ago = NOON * 1000 - 10 * crate::course::DAY;
    let good = |card: &str, at: i64| crate::course::Review { card: card.into(), at, grade: 3, score: None, via: None };
    tutor.courses[0].reviews = vec![good("assoc/first", long_ago), good("unique/first", long_ago + 1)];
    tutor.courses[0].replay(60);
    let (due, fit) = tutor.reviews();
    let order: Vec<&str> = due[..fit].iter().map(|(_, key, _)| key.as_str()).collect();
    assert_eq!(order, ["unique/first", "assoc/first"], "the one that uses the other first");
    tutor.update(Msg::Pressed("review".into()), 0);
    write(&mut tutor, "$e = e f = f$");
    shortcut(&mut tutor, "cmd-enter");
    assert!(tutor.may_be_shown(FOLDER, "assoc"), "while it's marked, it may count");
    marks(&mut tutor, r#"{"marks": [], "verdict": "Right.", "score": 92, "uses": [{"id": "p1", "score": 95}]}"#);
    assert!(!tutor.reviews().0.iter().any(|(_, key, _)| key == "assoc/first"), "counted, so no longer due");
}

fn planned_with(when: Option<u32>) -> serde_json::Value {
    let saved = json!({ "when": when }).to_string();
    let (mut tutor, _) = Tutor::init(Flags { saved: Some(saved), ..Flags::default() });
    tutor.update(Msg::Clock { utc: NOON, offset: 60 }, 0);
    tutor.update(Msg::Listed { path: HOME.into(), files: Ok(vec![File { name: "groups".into(), folder: true, modified: 0 }]) }, 0);
    let listing = files().iter().map(|(name, _)| file(name, 1)).collect();
    tutor.update(Msg::Listed { path: FOLDER.into(), files: Ok(listing) }, 0);
    let mut told = vec![];
    for (name, text) in files() {
        told.extend(tutor.update(Msg::Read { path: format!("{FOLDER}/{name}"), text: Ok(text) }, 0));
    }
    told.iter().find_map(|cmd| if let Cmd::Start { plugin, props } = cmd { (plugin == "planner").then(|| props["add"].clone()) } else { None }).expect("planned")
}

#[test]
fn with_a_time_of_day_set_studying_is_put_in_the_plan_at_it() {
    let at = planned_with(Some(18 * 60));
    assert_eq!((at["kind"].as_str(), at["start"].as_str(), at["end"].as_str()), (Some("fixed"), Some("18:00"), Some("18:20")));
    let passed = planned_with(Some(9 * 60));
    assert!(passed["kind"].is_null() && passed["minutes"].as_u64() == Some(20), "it's one in the afternoon: a to-do, the time gone");
    let mut tutor = opened(vec![]);
    tutor.update(Msg::Pressed("when:set".into()), 0);
    assert_eq!(tutor.when, Some(14 * 60), "the next whole hour");
    tutor.update(Msg::Pressed("when:-30".into()), 0);
    assert_eq!(tutor.when, Some(13 * 60 + 30));
    tutor.update(Msg::Pressed("when:none".into()), 0);
    assert_eq!(tutor.when, None);
}

#[test]
fn the_slides_read_can_be_gone_back_to_from_a_slide_or_a_card() {
    let mut tutor = opened(vec![]);
    let mut more = files();
    more[0].1 = json!({ "title": "Groups", "slides": ["group", "ring"] }).to_string();
    more.push(("ring.json", json!({ "title": "Ring", "cites": [], "concepts": [{ "id": "two", "title": "Two operations", "q": "A ring has how many operations?", "a": "two" }] }).to_string()));
    more.push(("ring.typ", "A *ring* has two operations.".into()));
    read_folder(&mut tutor, 2, &more);
    let book = |tutor: &Tutor| tutor.sheet.as_ref().and_then(|sheet| sheet.book.clone());
    let left = |tutor: &mut Tutor| tutor.update(Msg::Key { field: None, key: Key::Left }, 0);
    tutor.update(Msg::Pressed(format!("study:{FOLDER}")), 0);
    left(&mut tutor);
    assert_eq!(book(&tutor), None, "nothing read before the first slide");
    tutor.update(Msg::Pressed("on".into()), 0);
    shortcut(&mut tutor, "cmd-enter");
    shortcut(&mut tutor, "3");
    write(&mut tutor, "$e$");
    shortcut(&mut tutor, "cmd-enter");
    shortcut(&mut tutor, "3");
    tutor.update(Msg::Pressed("more".into()), 0);
    assert_eq!(current(&tutor), Some(Item::Slide(FOLDER.into(), "two".into())));
    left(&mut tutor);
    assert_eq!(book(&tutor).as_deref(), Some("assoc"));
    assert!(format!("{:?}", tutor.view().blocks).contains("READ · 1 OF 2"));
    tutor.update(Msg::Key { field: None, key: Key::Right }, 0);
    assert_eq!(book(&tutor), None, "forward again to the new slide");
    tutor.update(Msg::Key { field: None, key: Key::Enter }, 0);
    assert_eq!(current(&tutor), Some(Item::Card(FOLDER.into(), "two/first".into())));
    write(&mut tutor, "two");
    shortcut(&mut tutor, "cmd-[");
    assert_eq!(book(&tutor).as_deref(), Some("two"), "a card's own slide first");
    tutor.update(Msg::Key { field: None, key: Key::Shortcut("ctrl-h".into()) }, 0);
    assert_eq!(book(&tutor).as_deref(), Some("assoc"));
    let back = tutor.update(Msg::Key { field: None, key: Key::Escape }, 0);
    assert_eq!((book(&tutor), current(&tutor)), (None, Some(Item::Card(FOLDER.into(), "two/first".into()))));
    assert!(back.contains(&Cmd::SetField { id: SHEET.into(), text: "two".into() }), "the sheet as it was left");
}

#[test]
fn with_a_model_a_recall_card_needs_an_answer_written() {
    let mut tutor = opened(vec![Grant::Models]);
    tutor.update(Msg::Pressed(format!("study:{FOLDER}")), 0);
    tutor.update(Msg::Pressed("on".into()), 0);
    let empty = shortcut(&mut tutor, "cmd-enter");
    assert!(!empty.iter().any(|cmd| matches!(cmd, Cmd::Agent(GRADER, Command::Run(_)))) && tutor.failed.is_some(), "nothing written, nothing handed in");
    assert!(!tutor.sheet.as_ref().unwrap().turned);
}

#[test]
fn a_slide_left_part_way_goes_on_where_it_was_left() {
    let mut tutor = opened(vec![]);
    tutor.update(Msg::Pressed(format!("study:{FOLDER}")), 0);
    tutor.update(Msg::Pressed("on".into()), 0);
    shortcut(&mut tutor, "cmd-enter");
    shortcut(&mut tutor, "3");
    assert_eq!(current(&tutor), Some(Item::Card(FOLDER.into(), "unique/first".into())));
    write(&mut tutor, "Take two identities");
    shortcut(&mut tutor, "escape");
    assert!(tutor.sheet.is_none());
    assert!(format!("{:?}", tutor.view().ui).contains("Go on"), "{:?}", tutor.view().ui);
    let back = tutor.update(Msg::Pressed(format!("study:{FOLDER}")), 0);
    assert_eq!(current(&tutor), Some(Item::Card(FOLDER.into(), "unique/first".into())), "the slide's read: on to its next concept");
    assert!(back.contains(&Cmd::SetField { id: SHEET.into(), text: "Take two identities".into() }), "with what was written");
}

#[test]
fn a_question_is_written_ahead_for_a_concepts_next_review_and_asked_then() {
    let mut tutor = opened(vec![Grant::Models]);
    tutor.update(Msg::Pressed(format!("study:{FOLDER}")), 0);
    tutor.update(Msg::Pressed("on".into()), 0);
    write(&mut tutor, "commutative");
    shortcut(&mut tutor, "cmd-enter");
    shortcut(&mut tutor, "escape");
    let marked = marks(&mut tutor, r#"{"marks": [], "verdict": "No.", "score": 10}"#);
    let prompt = marked
        .iter()
        .find_map(|cmd| if let Cmd::Agent(crate::writer::WRITER, Command::Run(prompt)) = cmd { Some(prompt.clone()) } else { None })
        .expect("once it's marked, its next question is written");
    assert!(prompt.contains("score=\"10/100\"") && prompt.contains("A group's operation is"));
    assert!(prompt.contains("<learner_wrote>\ncommutative") && prompt.contains("<grader_said>\nNo."), "what was written, and what was said of it");
    tutor.update(Msg::Agent(crate::writer::WRITER, Heard::Text(r#"{"q": "Group operations satisfy $(a b) c = …$", "steps": [], "a": "$a (b c)$", "points": []}"#.into())), 0);
    tutor.update(Msg::Agent(crate::writer::WRITER, Heard::Done { left: vec![] }), 0);
    assert!(tutor.save().unwrap().contains("(a b) c"), "kept till it's due");
    assert!(tutor.save().unwrap().contains("unread"), "its feedback kept till it's read");
    tutor.update(Msg::Pressed(format!("study:{FOLDER}")), 0);
    assert!(matches!(current(&tutor), Some(Item::Feedback(_))), "the feedback first");
    tutor.update(Msg::Pressed("on".into()), 0);
    let (.., card) = tutor.card().expect("a weak answer comes back today");
    assert_eq!(card.q, "Group operations satisfy $(a b) c = …$");
    write(&mut tutor, "$a (b c)$");
    let handed = shortcut(&mut tutor, "cmd-enter");
    let prompt = asked(&handed).expect("marked against the question asked");
    assert!(prompt.contains("<reference_answer>\n$a (b c)$"));
    assert!(tutor.prepared.is_empty(), "used up");
}

#[test]
fn a_question_written_before_its_card_was_changed_is_written_again() {
    let mut tutor = opened(vec![Grant::Models]);
    tutor.update(Msg::Pressed(format!("study:{FOLDER}")), 0);
    tutor.update(Msg::Pressed("on".into()), 0);
    write(&mut tutor, "commutative");
    shortcut(&mut tutor, "cmd-enter");
    shortcut(&mut tutor, "escape");
    marks(&mut tutor, r#"{"marks": [], "verdict": "No.", "score": 10}"#);
    tutor.update(Msg::Agent(crate::writer::WRITER, Heard::Text(r#"{"q": "Group operations satisfy $(a b) c = …$", "steps": [], "a": "$a (b c)$", "points": []}"#.into())), 0);
    tutor.update(Msg::Agent(crate::writer::WRITER, Heard::Done { left: vec![] }), 0);
    assert_eq!(tutor.prepared.len(), 1);
    let written = NOON as u64 * 1000;
    let mut listing: Vec<File> = files().iter().map(|(name, _)| file(name, 1)).collect();
    listing.iter_mut().filter(|file| file.name == "group.json").for_each(|file| file.modified = written - 60_000);
    let same = tutor.update(Msg::Listed { path: FOLDER.into(), files: Ok(listing.clone()) }, 0);
    for cmd in same.into_iter().filter_map(|cmd| if let Cmd::Read(path) = cmd { Some(path) } else { None }) {
        let name = cmd.rsplit('/').next().unwrap().to_string();
        let text = files().into_iter().find(|(n, _)| *n == name).unwrap().1;
        tutor.update(Msg::Read { path: cmd, text: Ok(text) }, 0);
    }
    assert_eq!(tutor.prepared.len(), 1, "the card unchanged since: kept");
    listing.iter_mut().filter(|file| file.name == "group.json").for_each(|file| file.modified = written + 60_000);
    let changed = tutor.update(Msg::Listed { path: FOLDER.into(), files: Ok(listing) }, 0);
    let mut out = vec![];
    for cmd in changed.into_iter().filter_map(|cmd| if let Cmd::Read(path) = cmd { Some(path) } else { None }) {
        let name = cmd.rsplit('/').next().unwrap().to_string();
        let text = files().into_iter().find(|(n, _)| *n == name).unwrap().1;
        out.extend(tutor.update(Msg::Read { path: cmd, text: Ok(text) }, 0));
    }
    assert!(!tutor.save().unwrap().contains("(a b) c"), "written before the card changed: dropped");
    assert!(out.iter().any(|cmd| matches!(cmd, Cmd::Agent(crate::writer::WRITER, Command::Run(_)))), "and written again");
}

/// Every course in `TUTOR` (`~/.tau/tutor` say), read as the tutor reads it: what's wrong, said.
#[test]
#[ignore = "it reads the user's courses"]
fn the_users_courses_read() {
    let Ok(root) = std::env::var("TUTOR") else { return };
    let mut failed = vec![];
    for entry in std::fs::read_dir(&root).unwrap().flatten().filter(|entry| entry.path().is_dir()) {
        let (mut tutor, _) = Tutor::init(Flags::default());
        tutor.update(Msg::Clock { utc: NOON, offset: 60 }, 0);
        let name = entry.file_name().to_string_lossy().to_string();
        tutor.update(Msg::Listed { path: HOME.into(), files: Ok(vec![File { name: name.clone(), folder: true, modified: 0 }]) }, 0);
        let folder = format!("{HOME}/{name}");
        let files: Vec<File> = std::fs::read_dir(entry.path()).unwrap().flatten().map(|f| File { name: f.file_name().to_string_lossy().into(), folder: f.path().is_dir(), modified: 1 }).collect();
        let mut asked = tutor.update(Msg::Listed { path: folder.clone(), files: Ok(files) }, 0);
        while let Some(path) = asked.iter().find_map(|cmd| if let Cmd::Read(path) = cmd { Some(path.clone()) } else { None }) {
            asked.retain(|cmd| *cmd != Cmd::Read(path.clone()));
            let file = path.replacen(HOME, &root, 1);
            asked.extend(tutor.update(Msg::Read { path, text: std::fs::read_to_string(file).map_err(|e| e.to_string()) }, 0));
        }
        let removed = std::fs::read_to_string(entry.path().join("course.json")).unwrap_or_default().contains("\"removed\": true");
        match tutor.courses.first() {
            Some(course) if course.concepts.is_empty() => failed.push(format!("{name}: no concepts read")),
            Some(course) => failed.extend(course.problems.iter().map(|problem| format!("{name}: {problem}"))),
            None if removed => {}
            None => failed.push(format!("{name}: not read")),
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

#[test]
fn a_line_broken_between_dollars_opens_display_math() {
    let mut tutor = opened(vec![]);
    tutor.update(Msg::Pressed(format!("study:{FOLDER}")), 0);
    tutor.update(Msg::Pressed("on".into()), 0);
    write(&mut tutor, "  So ");
    write(&mut tutor, "$");
    assert_eq!(tutor.text, "  So $$");
    let at = tutor.text.len() - 1;
    tutor.update(Msg::Selected { field: SHEET.into(), from: at, to: at }, 0);
    let out = tutor.update(Msg::Edited { field: SHEET.into(), from: at, to: at, text: "\n".into() }, 0);
    assert_eq!(tutor.text, "  So $\n    \n  $");
    assert_eq!(tutor.selected, (at + 5, at + 5), "on the line between, indented");
    assert!(out.contains(&Cmd::Select { id: SHEET.into(), from: at + 5, to: at + 5 }));
    let plain = tutor.text.len();
    tutor.update(Msg::Edited { field: SHEET.into(), from: plain, to: plain, text: "\n".into() }, 0);
    assert!(tutor.text.ends_with("$\n"), "a line broken elsewhere is just broken");
}

#[test]
fn ctrl_w_b_and_e_move_by_words_as_helix_does() {
    use crate::sheet::{next_word, previous_word, word_end};
    let text = "Let $f(x) = x^2$ here";
    assert_eq!(next_word(text, 0), 4, "past Let and the space, to $");
    assert_eq!(next_word(text, 4), 5, "$ is a word of its own kind");
    assert_eq!(word_end(text, 0), 3);
    assert_eq!(word_end(text, 3), 5, "the next word's end, a mark");
    assert_eq!(previous_word(text, text.len()), 17);
    assert_eq!(previous_word(text, 17), 15);
    assert_eq!((next_word(text, text.len()), previous_word(text, 0)), (text.len(), 0));
    let mut tutor = opened(vec![]);
    tutor.update(Msg::Pressed(format!("study:{FOLDER}")), 0);
    tutor.update(Msg::Pressed("on".into()), 0);
    write(&mut tutor, "one two");
    tutor.update(Msg::Selected { field: SHEET.into(), from: 0, to: 0 }, 0);
    assert!(tutor.keys().contains(&"ctrl-w".to_string()));
    let moved = shortcut(&mut tutor, "ctrl-w");
    assert!(moved.contains(&Cmd::Select { id: SHEET.into(), from: 4, to: 4 }));
    shortcut(&mut tutor, "ctrl-h");
    assert_eq!(tutor.selected, (3, 3));
    shortcut(&mut tutor, "ctrl-l");
    shortcut(&mut tutor, "ctrl-l");
    assert_eq!(tutor.selected, (5, 5));
    assert!(tutor.sheet.as_ref().unwrap().book.is_none(), "ctrl-h on the sheet moves, it doesn't page back");
}
