//! Whether a course's Typst typesets: each slide, and each card's question, steps, answer and
//! points, checked in the background one at a time (a newer check takes the place of one not
//! yet begun, so they're never sent together), what's found kept by the text, so only what's
//! changed is checked again. What fails is shown on the desk and written to the course's
//! `problems.txt`, for whoever writes the course to read and fix.

use std::collections::{BTreeMap, VecDeque};
use std::hash::{Hash, Hasher};

use tau_protocol::{Cmd, Problem};

use crate::course::Course;
use crate::view::located;

/// The tags of background checks: apart from the sheet's, which count up from 1.
const TAG: u64 = 1 << 62;
/// How long a check may take before it's taken to be lost, and sent again.
const PATIENCE: u64 = 20_000;

#[derive(Default)]
pub struct Checks {
    /// What each text's check found: its errors, by the text's hash.
    found: BTreeMap<u64, Vec<String>>,
    waiting: VecDeque<(u64, String)>,
    /// The check sent and not yet answered: its tag, and the text's hash and source.
    sent: Option<(u64, u64, String)>,
    tags: u64,
    /// What was last written to each course's problems.txt.
    written: BTreeMap<String, String>,
}

fn hash(source: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hasher);
    hasher.finish()
}

/// A course's Typst, each piece with what to call it: its slides once each, its cards' parts.
fn pieces(course: &Course) -> Vec<(String, String)> {
    let mut pieces = vec![];
    for (at, concept) in course.concepts.iter().enumerate() {
        if at == 0 || course.concepts[at - 1].lesson != concept.lesson {
            pieces.push((format!("{}.typ", concept.lesson), located(&course.folder, &concept.slide)));
        }
        for card in &concept.cards {
            let whose = format!("{}.json, concept {}", concept.lesson, concept.id);
            pieces.push((format!("{whose}, q"), card.q.clone()));
            pieces.push((format!("{whose}, a"), card.a.clone()));
            pieces.extend(card.steps.iter().enumerate().map(|(at, step)| (format!("{whose}, step {}", at + 1), step.clone())));
            pieces.extend(card.points.iter().enumerate().map(|(at, point)| (format!("{whose}, point {}", at + 1), point.clone())));
        }
    }
    pieces.retain(|(_, source)| !source.trim().is_empty());
    pieces
}

/// The line `at` is on, from 1.
fn line(source: &str, at: usize) -> usize {
    source.get(..at).map_or(1, |before| before.matches('\n').count() + 1)
}

pub fn is_ours(tag: u64) -> bool {
    tag & TAG != 0
}

impl Checks {
    /// The courses' pieces not checked yet, put in line.
    pub fn look(&mut self, courses: &[Course], out: &mut Vec<Cmd>) {
        for course in courses {
            for (_, source) in pieces(course) {
                let key = hash(&source);
                let queued = self.waiting.iter().any(|(k, _)| *k == key) || self.sent.as_ref().is_some_and(|(_, k, _)| *k == key);
                if !self.found.contains_key(&key) && !queued {
                    self.waiting.push_back((key, source));
                }
            }
        }
        self.next(out);
    }

    fn next(&mut self, out: &mut Vec<Cmd>) {
        if self.sent.is_some() {
            return;
        }
        let Some((key, source)) = self.waiting.pop_front() else { return };
        self.send(key, source, out);
    }

    fn send(&mut self, key: u64, source: String, out: &mut Vec<Cmd>) {
        self.tags += 1;
        let tag = TAG | self.tags;
        out.extend([Cmd::Check { tag, source: source.clone(), root: None }, Cmd::Wake { after: PATIENCE, tag: format!("check:{tag}") }]);
        self.sent = Some((tag, key, source));
    }

    /// Typst's answer to a check of ours.
    pub fn checked(&mut self, tag: u64, problems: Vec<Problem>, out: &mut Vec<Cmd>) -> bool {
        let Some((sent, key, source)) = self.sent.take() else { return false };
        if sent != tag {
            self.sent = Some((sent, key, source));
            return false;
        }
        let errors = problems.iter().filter(|problem| problem.error).map(|problem| format!("line {}: {}", line(&source, problem.from), problem.message)).collect();
        self.found.insert(key, errors);
        self.next(out);
        true
    }

    /// The sheet's check may have taken the place of ours: ours is sent again.
    pub fn bumped(&mut self, out: &mut Vec<Cmd>) {
        if let Some((_, key, source)) = self.sent.take() {
            self.send(key, source, out);
        }
    }

    /// A check that's taken too long, sent again.
    pub fn woke(&mut self, tag: &str, out: &mut Vec<Cmd>) {
        if self.sent.as_ref().is_some_and(|(sent, ..)| format!("check:{sent}") == tag) {
            self.bumped(out);
        }
    }

    /// What doesn't typeset in `course`, as far as it's been checked, and whether all of it has.
    pub fn problems(&self, course: &Course) -> (Vec<String>, bool) {
        let mut problems = vec![];
        let mut done = true;
        for (whose, source) in pieces(course) {
            match self.found.get(&hash(&source)) {
                Some(errors) => problems.extend(errors.iter().map(|error| format!("{whose} doesn't typeset: {error}"))),
                None => done = false,
            }
        }
        (problems, done)
    }

    /// Each course checked through, its problems written to its problems.txt, if they've
    /// changed since last written.
    pub fn report(&mut self, courses: &[Course], out: &mut Vec<Cmd>) {
        for course in courses {
            let (typeset, done) = self.problems(course);
            if !done {
                continue;
            }
            let all: Vec<&String> = course.problems.iter().chain(&typeset).collect();
            let text = match all.is_empty() {
                true => "No problems: every file reads, every quote is found and all the Typst typesets.\n".to_string(),
                false => all.iter().map(|problem| format!("- {problem}\n")).collect(),
            };
            if self.written.get(&course.folder) != Some(&text) {
                self.written.insert(course.folder.clone(), text.clone());
                out.push(Cmd::Write { path: format!("{}/problems.txt", course.folder), text });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::course::{Card, Concept};

    fn sent(out: &[Cmd]) -> Option<(u64, String)> {
        out.iter().find_map(|cmd| if let Cmd::Check { tag, source, .. } = cmd { Some((*tag, source.clone())) } else { None })
    }

    #[test]
    fn a_courses_typst_is_checked_one_piece_at_a_time_and_what_fails_is_written_down() {
        let card = Card { id: "first".into(), q: "What's $1 + 1$?".into(), a: "$2$".into(), ..Card::default() };
        let concept = Concept { id: "c".into(), title: "C".into(), cards: vec![card], lesson: "s".into(), slide: "#bad(".into(), ..Concept::default() };
        let courses = vec![Course { folder: "~/f".into(), concepts: vec![concept], ..Course::default() }];
        let mut checks = Checks::default();
        let mut out = vec![];
        checks.look(&courses, &mut out);
        let mut seen = 0;
        while let Some((tag, source)) = sent(&out) {
            assert!(is_ours(tag));
            seen += 1;
            out.clear();
            checks.report(&courses, &mut out);
            assert!(!out.iter().any(|cmd| matches!(cmd, Cmd::Write { .. })), "not till it's all checked");
            out.clear();
            let problems = if source.starts_with("#bad") { vec![Problem { from: 0, to: 4, message: "unknown variable: bad".into(), error: true }] } else { vec![] };
            assert!(checks.checked(tag, problems, &mut out));
        }
        assert_eq!(seen, 3, "the slide, the question, the answer");
        checks.report(&courses, &mut out);
        let written = out.iter().find_map(|cmd| if let Cmd::Write { path, text } = cmd { Some((path.clone(), text.clone())) } else { None }).unwrap();
        assert_eq!(written, ("~/f/problems.txt".into(), "- s.typ doesn't typeset: line 1: unknown variable: bad\n".into()));
        out.clear();
        checks.look(&courses, &mut out);
        checks.report(&courses, &mut out);
        assert!(out.is_empty(), "nothing checked or written again");
    }

    #[test]
    fn a_check_the_sheets_took_the_place_of_is_sent_again() {
        let concept = Concept { id: "c".into(), title: "C".into(), lesson: "s".into(), slide: "x".into(), ..Concept::default() };
        let courses = vec![Course { concepts: vec![concept], ..Course::default() }];
        let mut checks = Checks::default();
        let mut out = vec![];
        checks.look(&courses, &mut out);
        let (first, _) = sent(&out).unwrap();
        out.clear();
        checks.bumped(&mut out);
        let (again, source) = sent(&out).unwrap();
        assert!(again != first && source == "x");
        assert!(!checks.checked(first, vec![], &mut out), "the old answer's ignored");
        assert!(checks.checked(again, vec![], &mut out));
    }
}
