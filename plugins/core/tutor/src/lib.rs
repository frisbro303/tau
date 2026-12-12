//! The tutor: courses (`course`), each a slide at a time, the slide teaching a few concepts and
//! each concept asked by its card; the concepts reviewed for years after with FSRS (`fsrs`), each
//! review asking a question the writer (`writer`) prepared for it once its last answer was
//! marked. It opens on the desk: what's due across every course, and each course with what's
//! next in it.
//!
//! Studying is a sheet of paper (`sheet`): the question at the top, typeset, and under it room
//! to write, in Typst, the math typeset as it's written (`look`, `page`, `complete`).
//! - Write the answer, worked out or recalled. ⌘↵ hands it
//!   in and the next card comes at once: the grader (`grader`) marks it in the background, ticks
//!   and crosses with notes and a score out of 100, which is the review, and which of the
//!   concepts it builds on the work used, each then counted as part of a review. What it said
//!   is handed back ten minutes on, or when the pile's done: a second look, spaced.
//! - With no model, a card is turned over to show its answer, and graded 1–4 by hand.
//! - A slide is a page of the book: ⌘↵, ↵ or → goes on. ⌃H or ← (⌘[ from a card) goes back
//!   through the slides read in the course, ⌃L or → forward again, ↵ or Esc back to what's in
//!   front.
//! - On the sheet, ⌃H and ⌃L move a character, ⌃W, ⌃B and ⌃E a word, as in Helix.
//!
//! Courses are written in chat (the skill `tutor-courses`, `guide`): the tutor looks at its
//! folder every few seconds and reads again what's changed, and checks that its Typst typesets
//! (`checks`), writing what's wrong to the course's problems.txt. What's written on a sheet is kept
//! till it's handed in, and what's handed in till it's marked.

mod checks;
pub mod complete;
pub mod course;
pub mod fsrs;
mod grader;
mod guide;
pub mod corpus;
pub mod look;
pub mod page;
mod pace;
mod sheet;
pub mod view;
mod writer;

use std::collections::{BTreeMap, BTreeSet};

use course::{Concept, Course, Lesson, Outline, Source, card_key, normalized, parse_attempts, parse_reviews};
use serde_json::{Value, json};
use tau_protocol::{Cmd, Entry, File, Flags, Grant, Key, Manifest, Mark, Message, Msg, Problem, Skill, View};
use tau_sdk::App;

pub use sheet::{Item, Returned, Sheet};

/// Where the courses are: a folder each.
pub const HOME: &str = "~/.tau/tutor";
/// The minutes a day set aside, till the user says, and how far they go.
const BUDGET: u32 = 20;
const BUDGETS: std::ops::RangeInclusive<u32> = 5..=180;
/// How far down what a concept builds on the grader looks for what an answer used, and how
/// many it's told of at most.
const NEEDS_DEPTH: usize = 2;
const NEEDS_SHOWN: usize = 8;
/// The minutes in a day, and the steps the time of day to study at moves by.
const DAY_MINUTES: u32 = 24 * 60;
pub(crate) const WHEN_STEP: u32 = 30;
/// How often the folder's looked at.
const LOOK_EVERY: u64 = 3000;
/// The sheet's field.
pub const SHEET: &str = "sheet";

#[derive(Default)]
pub struct Tutor {
    /// It's been given the user's models: there's a grader.
    able: bool,
    /// The time as last told (seconds, UTC), when (`now`), and the zone's minutes ahead of UTC.
    clock: Option<(i64, u64, i32)>,
    now: u64,
    courses: Vec<Course>,
    /// Each course folder's files as last listed, and what's been read of them.
    listed: BTreeMap<String, Vec<(String, u64)>>,
    files: BTreeMap<String, Result<String, String>>,
    /// The sources' saved texts, normalized, for finding the passages cited.
    texts: BTreeMap<String, String>,
    pending: BTreeSet<String>,
    /// Every course has been read once.
    loaded: bool,
    /// None: the desk.
    sheet: Option<Sheet>,
    /// What's been written on each card's sheet and not yet graded.
    drafts: BTreeMap<String, String>,
    /// The sheet's text, as the field has it; where the cursor is, and what Typst found wrong.
    text: String,
    selected: (usize, usize),
    version: u64,
    problems: Vec<Problem>,
    marked: Vec<Mark>,
    completion: Option<complete::Completion>,
    grader: grader::Grader,
    /// The writer, and the questions it's written for concepts' next reviews, by
    /// `prepared_key`.
    writer: grader::Grader,
    prepared: BTreeMap<String, course::Card>,
    checks: checks::Checks,
    /// What the grader's marked since studying began, to hand back.
    returned: Vec<Returned>,
    failed: Option<String>,
    /// The minutes a day set aside for studying, and the slides read today (they aren't logged).
    budget: u32,
    slides: (i64, usize),
    /// The day the study time was last put in the user's plan, in Today, and the time of day
    /// it's at (minutes from midnight), if the user's set one.
    planned: i64,
    pub(crate) when: Option<u32>,
    /// The groups of courses shown whole on the desk; the others show only the course under way.
    cursor: Option<String>,
    read: Option<i64>,
    seen: BTreeSet<i64>,
    laid: std::cell::RefCell<Option<(u64, corpus::Corpus)>>,
    zooms: i32,
    fits: u32,
}

impl App for Tutor {
    fn manifest() -> Manifest {
        let tutor = Entry {
            id: "tutor".into(),
            name: "Tutor".into(),
            about: "your courses: what's due, and what's next".into(),
            keys: Some("cmd-l".into()),
            one: true,
            ..Entry::default()
        };
        let skill = Skill { name: guide::NAME.into(), description: guide::DESCRIPTION.into(), text: guide::GUIDE.into() };
        Manifest { commands: vec![tutor], skills: vec![skill], ..tau_sdk::manifest("tutor") }
    }

    fn init(flags: Flags) -> (Self, Vec<Cmd>) {
        let saved: Value = flags.saved.and_then(|saved| serde_json::from_str(&saved).ok()).unwrap_or_default();
        let drafts = serde_json::from_value(saved["drafts"].clone()).unwrap_or_default();
        let budget = saved["minutes"].as_u64().map_or(BUDGET, |minutes| (minutes as u32).clamp(*BUDGETS.start(), *BUDGETS.end()));
        let slides = serde_json::from_value(saved["slides"].clone()).unwrap_or_default();
        let planned = saved["planned"].as_i64().unwrap_or_default();
        let when = saved["when"].as_u64().map(|at| (at as u32).min(DAY_MINUTES - WHEN_STEP));
        let prepared = serde_json::from_value(saved["prepared"].clone()).unwrap_or_default();
        let returned = serde_json::from_value(saved["unread"].clone()).unwrap_or_default();
        let read = saved["read"].as_i64();
        let seen = serde_json::from_value(saved["seen"].clone()).unwrap_or_default();
        let mut tutor = Tutor { able: flags.grants.contains(&Grant::Models), drafts, budget, slides, planned, when, prepared, returned, read, seen, writer: grader::Grader::new(writer::WRITER), ..Tutor::default() };
        tutor.grader.restore(serde_json::from_value(saved["marking"].clone()).unwrap_or_default());
        tutor.writer.restore(serde_json::from_value(saved["writing"].clone()).unwrap_or_default());
        (tutor, vec![Cmd::Clock, Cmd::List(HOME.into()), Cmd::Wake { after: LOOK_EVERY, tag: "look".into() }])
    }

    fn update(&mut self, msg: Msg, now: u64) -> Vec<Cmd> {
        self.now = now;
        let mut out = vec![];
        match msg {
            Msg::Clock { utc, offset } => {
                let moved = self.clock.is_some_and(|(.., had)| had != offset);
                self.clock = Some((utc, now, offset));
                if moved {
                    self.courses.iter_mut().for_each(|course| course.replay(offset));
                }
            }
            Msg::Listed { path, files } => self.listed(path, files, &mut out),
            Msg::Read { path, text } if self.pending.remove(&path) => self.read(path, text, &mut out),
            Msg::Wrote { path, done: Err(why) } => self.failed = Some(format!("Couldn't write {path}: {why}")),
            Msg::Woke(tag) if tag == "look" => {
                out.extend([Cmd::List(HOME.into()), Cmd::Clock, Cmd::Wake { after: LOOK_EVERY, tag: "look".into() }]);
            }
            Msg::Woke(tag) if tag == format!("draft:{}", self.version) => out.push(Cmd::Save),
            Msg::Edited { field, from, to, text } if field == SHEET => self.typed(from, to.min(self.text.len()), &text, &mut out),
            Msg::Selected { field, from, to } if field == SHEET => self.select(from, to),
            Msg::Checked { tag, problems } if checks::is_ours(tag) => {
                if self.checks.checked(tag, problems, &mut out) {
                    self.checks.report(&self.courses, &mut out);
                }
            }
            Msg::Checked { tag, problems } => {
                self.checks.bumped(&mut out);
                if tag == self.version {
                    self.problems = problems;
                }
            }
            Msg::Woke(tag) if tag.starts_with("check:") => self.checks.woke(&tag, &mut out),
            Msg::Key { field: Some(field), key: Key::Shortcut(keys) } if field == SHEET => self.shortcut(&keys, &mut out),
            Msg::Key { field: None, key } => self.key(key, &mut out),
            Msg::Pressed(what) | Msg::Owner(Message::Do(what)) => self.pressed(&what, &mut out),
            Msg::Agent(grader::GRADER, heard) => {
                if let Some((job, reply)) = self.grader.heard(heard, &mut out) {
                    self.marked_by_grader(job, reply, &mut out);
                }
            }
            Msg::Agent(writer::WRITER, heard) => {
                if let Some((job, reply)) = self.writer.heard(heard, &mut out) {
                    self.written(job, reply, &mut out);
                }
            }
            Msg::Grants(grants) => {
                self.able = grants.contains(&Grant::Models);
                if self.able && self.loaded {
                    self.grader.resume(&mut out);
                    self.prepare(&mut out);
                }
            }
            Msg::Failed(why) => self.failed = Some(why),
            Msg::Closing => out.push(Cmd::Save),
            _ => {}
        }
        self.mark(&mut out);
        out
    }

    fn view(&self) -> View {
        view::view(self)
    }

    /// What's written on sheets not yet handed in, and what's handed in and not yet marked.
    fn save(&self) -> Option<String> {
        let marking: Vec<&grader::Job> = self.grader.jobs().iter().collect();
        let writing: Vec<&grader::Job> = self.writer.jobs().iter().collect();
        Some(
            json!({ "drafts": self.drafts, "minutes": self.budget, "slides": self.slides, "planned": self.planned, "when": self.when, "marking": marking, "writing": writing, "prepared": self.prepared, "unread": self.returned, "read": self.read, "seen": self.seen })
                .to_string(),
        )
    }
}

impl Tutor {
    /// The time now, in milliseconds since 1970, and the zone's minutes ahead of UTC.
    fn wall(&self) -> (i64, i32) {
        match self.clock {
            Some((utc, at, offset)) => (utc * 1000 + self.now.saturating_sub(at) as i64, offset),
            None => (0, 0),
        }
    }

    /// Today, as the tutor counts days: from four in the morning.
    fn today(&self) -> i64 {
        let (at, offset) = self.wall();
        course::day(at, offset)
    }

    fn course(&self, folder: &str) -> Option<&Course> {
        self.courses.iter().find(|course| course.folder == folder)
    }

    fn pace(&self) -> pace::Pace {
        pace::Pace::learned(&self.courses)
    }

    /// The seconds left of today's time.
    fn left(&self) -> f64 {
        let (today, offset) = (self.today(), self.wall().1);
        let slides = if self.slides.0 == today { self.slides.1 } else { 0 };
        f64::from(self.budget) * 60. - pace::spent(&self.courses, &self.pace(), today, offset, slides)
    }

    /// What's due, likeliest forgotten first, with how long each takes; and how many fit today.
    /// Of those that fit, a concept that builds on others due goes before them, so that its
    /// answer, using them, may count for them too.
    fn reviews(&self) -> (Vec<(String, String, f64)>, usize) {
        let marking = self.marking();
        let concept_of = |key: &str| key.split_once('/').map_or(key, |(concept, _)| concept).to_string();
        let mut due = pace::due(&self.courses, &self.pace(), self.today());
        due.retain(|(folder, key, _)| !marking.contains(&(folder.clone(), concept_of(key))));
        let fit = pace::fitting(&due, self.left());
        let fitting: BTreeSet<(String, String)> = due[..fit].iter().map(|(folder, key, _)| (folder.clone(), concept_of(key))).collect();
        let covers = |(folder, key, _): &(String, String, f64)| self.needs(folder, &concept_of(key)).iter().any(|need| fitting.contains(need));
        due[..fit].sort_by_key(|item| !covers(item));
        (due, fit)
    }

    /// The concepts `concept` builds on, met already: those it needs, and those they need in
    /// turn, nearest first, as (course folder, concept id).
    pub(crate) fn needs(&self, folder: &str, concept: &str) -> Vec<(String, String)> {
        let Some(course) = self.course(folder) else { return vec![] };
        let map = if course.outline.group.is_empty() { course.folder.as_str() } else { course.outline.group.as_str() };
        let members = corpus::members(&self.courses, map);
        let Some(from) = members.iter().position(|member| member.folder == folder) else { return vec![] };
        let mut found: Vec<(usize, usize)> = vec![];
        let mut ring: Vec<(usize, usize)> = members[from].concepts.iter().position(|c| c.id == concept).map(|at| vec![(from, at)]).unwrap_or_default();
        let start = ring.clone();
        for _ in 0..NEEDS_DEPTH {
            let mut next = vec![];
            for (c, i) in ring {
                for need in &members[c].concepts[i].needs {
                    if let Some(at) = corpus::resolve(&members, c, need)
                        && !found.contains(&at)
                        && !start.contains(&at)
                    {
                        found.push(at);
                        next.push(at);
                    }
                }
            }
            ring = next;
        }
        found
            .into_iter()
            .filter(|&(c, i)| members[c].seen(&members[c].concepts[i]))
            .take(NEEDS_SHOWN)
            .map(|(c, i)| (members[c].folder.clone(), members[c].concepts[i].id.clone()))
            .collect()
    }

    /// The concept may yet be counted as reviewed by an answer being marked, which can use it.
    pub(crate) fn may_be_shown(&self, folder: &str, concept: &str) -> bool {
        self.grader.jobs().iter().any(|job| job.needs.iter().any(|(f, c)| f == folder && c == concept))
    }

    /// How many of what's due fit in today's time.
    fn due(&self) -> usize {
        self.reviews().1
    }

    /// The course's next new concept: not yet answered, nor being marked.
    pub(crate) fn next_new(&self, course: &Course) -> Option<usize> {
        let marking = self.marking();
        course.concepts.iter().position(|concept| !course.seen(concept) && !concept.cards.is_empty() && !marking.contains(&(course.folder.clone(), concept.id.clone())))
    }

    /// The concepts of `at`'s slide still to be met, from `at` on, and whether its slide is yet
    /// to be read: none of them answered or being marked.
    pub(crate) fn lesson(&self, course: &Course, at: usize) -> (Vec<usize>, bool) {
        let marking = self.marking();
        let lesson = &course.concepts[at].lesson;
        let begun = |concept: &Concept| course.seen(concept) || marking.contains(&(course.folder.clone(), concept.id.clone()));
        let fresh = course.concepts.iter().enumerate().filter(|(_, concept)| concept.lesson == *lesson && !begun(concept) && !concept.cards.is_empty()).map(|(at, _)| at).collect();
        (fresh, !course.lesson(lesson).any(begun))
    }

    /// Whether `course`'s next concept fits in today's time, after the reviews that do.
    pub(crate) fn anyway(&self) -> Option<String> {
        let (due, fit) = self.reviews();
        let (course, _) = self.next_up()?;
        (fit == 0 && due.is_empty() && !self.room_for(course)).then(|| course.folder.clone())
    }

    fn room_for(&self, course: &Course) -> bool {
        let Some(at) = self.next_new(course) else { return false };
        let pace = self.pace();
        let (due, fit) = self.reviews();
        let reviewing: f64 = due.iter().take(fit).map(|(.., seconds)| seconds).sum();
        let ahead = pace::ahead(&self.courses, &pace, self.today());
        let (rest, slide) = self.lesson(course, at);
        pace::room(self.left() - reviewing, pace.lesson(course, &rest, slide), ahead, f64::from(self.budget) * 60.)
    }

    /// Once a day, once the courses are read: the day's study time put in the user's plan, in
    /// Today, with what it's for, if there's anything to study.
    fn plan(&mut self, out: &mut Vec<Cmd>) {
        let today = self.today();
        if self.clock.is_none() || self.planned == today {
            return;
        }
        let (due, fit) = self.reviews();
        let new = self.courses.iter().find(|course| self.room_for(course)).and_then(|course| Some(course.concepts.get(self.next_new(course)?)?.heading.clone()));
        let mut parts = vec![];
        if fit > 0 {
            parts.push(format!("{fit} {}", if fit == 1 { "review" } else { "reviews" }));
        }
        if let Some(title) = &new {
            parts.push(format!("then {title}"));
        }
        if parts.is_empty() {
            return;
        }
        let minutes = self.budget.min((due.iter().take(fit).map(|(.., seconds)| seconds).sum::<f64>() / 60.).ceil() as u32 + if new.is_some() { self.budget } else { 0 }).max(5);
        self.planned = today;
        let (at, offset) = self.wall();
        let now = (at / 60_000 + i64::from(offset)).rem_euclid(i64::from(DAY_MINUTES)) as u32;
        let clock = |minutes: u32| format!("{:02}:{:02}", minutes / 60, minutes % 60);
        let add = match self.when.filter(|&when| when > now) {
            Some(when) => json!({ "title": "Study in Tutor", "why": parts.join(", "), "kind": "fixed", "start": clock(when), "end": clock((when + minutes).min(DAY_MINUTES - 1)) }),
            None => json!({ "title": "Study in Tutor", "why": parts.join(", "), "minutes": minutes }),
        };
        out.extend([Cmd::Start { plugin: "planner".into(), props: json!({ "add": add, "asked": self.now }) }, Cmd::Save]);
    }

    /// The time of day to study at: set (at the next whole hour), moved by `by` minutes, or
    /// cleared.
    fn when(&mut self, how: &str, out: &mut Vec<Cmd>) {
        self.when = match (how, self.when) {
            ("none", _) => None,
            ("set", _) => {
                let (at, offset) = self.wall();
                let now = (at / 60_000 + i64::from(offset)).rem_euclid(i64::from(DAY_MINUTES)) as u32;
                Some((now / 60 + 1) * 60 % DAY_MINUTES)
            }
            (by, Some(when)) => Some((when as i32 + by.parse::<i32>().unwrap_or(0)).rem_euclid(DAY_MINUTES as i32) as u32),
            (_, None) => None,
        };
        out.push(Cmd::Save);
    }

    /// The time a day set aside, `by` minutes more.
    fn budget(&mut self, by: i32, out: &mut Vec<Cmd>) {
        self.budget = (self.budget as i32 + by).clamp(*BUDGETS.start() as i32, *BUDGETS.end() as i32) as u32;
        out.push(Cmd::Save);
    }

    /// The folder listed: the courses in it, or a course's files, read again where they've
    /// changed.
    fn listed(&mut self, path: String, files: Result<Vec<File>, String>, out: &mut Vec<Cmd>) {
        if path == HOME {
            let folders: Vec<String> = files
                .unwrap_or_default()
                .into_iter()
                .filter(|file| file.folder && !file.name.starts_with('.'))
                .map(|file| format!("{HOME}/{}", file.name))
                .collect();
            let gone: Vec<String> = self.listed.keys().filter(|folder| !folders.contains(folder)).cloned().collect();
            for folder in &gone {
                self.listed.remove(folder);
                self.files.retain(|path, _| !path.starts_with(&format!("{folder}/")));
            }
            out.extend(folders.into_iter().map(Cmd::List));
            if !gone.is_empty() || (self.listed.is_empty() && self.pending.is_empty()) {
                self.assemble(out);
            }
            return;
        }
        let Ok(files) = files else { return };
        let stamp: Vec<(String, u64)> = files.iter().filter(|file| !file.folder).map(|file| (file.name.clone(), file.modified)).collect();
        if self.listed.get(&path) == Some(&stamp) {
            return;
        }
        let read = |name: &str| name.ends_with(".json") || name.ends_with(".jsonl") || name.ends_with(".typ");
        self.files.retain(|file, _| !file.starts_with(&format!("{path}/")));
        for (name, _) in stamp.iter().filter(|(name, _)| read(name)) {
            let file = format!("{path}/{name}");
            if self.pending.insert(file.clone()) {
                out.push(Cmd::Read(file));
            }
        }
        self.listed.insert(path, stamp);
        if self.pending.is_empty() {
            self.assemble(out);
        }
    }

    fn read(&mut self, path: String, text: Result<String, String>, out: &mut Vec<Cmd>) {
        if let (Some(folder), Ok(text)) = (path.strip_suffix("/sources.json"), &text)
            && let Ok(sources) = serde_json::from_str::<BTreeMap<String, Source>>(text)
        {
            for file in sources.values().filter_map(|source| source.file.as_ref()).filter(|file| !file.contains("..")) {
                let path = format!("{folder}/{file}");
                if self.pending.insert(path.clone()) {
                    out.push(Cmd::Read(path));
                }
            }
        }
        if path.contains("/sources/") {
            self.texts.insert(path, text.map(|text| normalized(&text)).unwrap_or_default());
        } else {
            self.files.insert(path, text);
        }
        if self.pending.is_empty() {
            self.assemble(out);
        }
    }

    /// The courses, from their files: reviews made meanwhile and not yet read back are kept.
    fn assemble(&mut self, out: &mut Vec<Cmd>) {
        let offset = self.clock.map_or(0, |(.., offset)| offset);
        let mut courses = vec![];
        for folder in self.listed.keys() {
            let text = |name: &str| self.files.get(&format!("{folder}/{name}")).and_then(|read| read.as_ref().ok()).cloned();
            let mut course = Course { folder: folder.clone(), ..Course::default() };
            let mut problems = vec![];
            match text("course.json").map(|text| serde_json::from_str::<Outline>(&text)) {
                Some(Ok(outline)) if outline.removed => continue,
                Some(Ok(outline)) => course.outline = outline,
                Some(Err(why)) => problems.push(format!("course.json: {why}")),
                None => continue,
            }
            match text("sources.json").map(|text| serde_json::from_str::<BTreeMap<String, Source>>(&text)) {
                Some(Ok(sources)) => course.sources = sources,
                Some(Err(why)) => problems.push(format!("sources.json: {why}")),
                None => problems.push("there's no sources.json".into()),
            }
            for id in course.outline.slides.clone() {
                let slide = text(&format!("{id}.typ")).unwrap_or_default();
                if slide.trim().is_empty() {
                    problems.push(format!("{id} has no slide ({id}.typ)"));
                }
                match text(&format!("{id}.json")).map(|text| serde_json::from_str::<Lesson>(&text)) {
                    Some(Ok(lesson)) if lesson.concepts.is_empty() => problems.push(format!("{id}.json teaches no concepts")),
                    Some(Ok(lesson)) => course.concepts.extend(Concept::taught(&id, lesson, &slide)),
                    Some(Err(why)) => problems.push(format!("{id}.json: {why}")),
                    None => problems.push(format!("there's no {id}.json")),
                }
            }
            course.reviews = text("reviews.jsonl").map(|text| parse_reviews(&text)).unwrap_or_default();
            course.attempts = text("answers.jsonl").map(|text| parse_attempts(&text)).unwrap_or_default();
            if let Some(had) = self.courses.iter().find(|had| had.folder == *folder) {
                for review in &had.reviews {
                    if !course.reviews.iter().any(|kept| kept.card == review.card && kept.at == review.at) {
                        course.reviews.push(review.clone());
                    }
                }
                course.reviews.sort_by_key(|review| review.at);
            }
            course.replay(offset);
            course.check();
            problems.append(&mut course.problems);
            problems.extend(self.unquoted(&course));
            course.problems = problems;
            if course.outline.title.is_empty() {
                course.outline.title = folder.rsplit('/').next().unwrap_or_default().to_string();
            }
            courses.push(course);
        }
        courses.sort_by(|a, b| a.shelved().cmp(&b.shelved()));
        let maps: BTreeSet<String> = courses.iter().map(|course| if course.outline.group.is_empty() { course.folder.clone() } else { course.outline.group.clone() }).collect();
        let mut missing: Vec<(String, String)> = vec![];
        for map in &maps {
            let members = corpus::members(&courses, map);
            missing.extend(corpus::unresolved(&members).into_iter().map(|(at, problem)| (members[at].folder.clone(), problem)));
        }
        for (folder, problem) in missing {
            if let Some(course) = courses.iter_mut().find(|course| course.folder == folder) {
                course.problems.push(problem);
            }
        }
        self.courses = courses;
        self.loaded = true;
        if self.read.is_none() && self.clock.is_some() {
            self.read = Some(self.wall().0 - 12 * 3_600_000);
        }
        if self.able {
            self.grader.resume(out);
        }
        self.prepare(out);
        self.checks.look(&self.courses, out);
        self.checks.report(&self.courses, out);
        self.plan(out);
    }

    /// Every concept met and not being marked, with no question written for its next review,
    /// given to the writer, so the question's ready when it's due.
    fn prepare(&mut self, out: &mut Vec<Cmd>) {
        if !self.able {
            return;
        }
        let marking = self.marking();
        let writing: BTreeSet<String> = self.writer.jobs().iter().map(|job| prepared_key(&job.folder, &job.key)).collect();
        let mut stale = vec![];
        for course in &self.courses {
            let Some(files) = self.listed.get(&course.folder) else { continue };
            for concept in &course.concepts {
                let key = prepared_key(&course.folder, &concept.id);
                let written = self.prepared.get(&key).and_then(|card| card.id.strip_prefix('w')?.parse::<u64>().ok());
                let edited = files.iter().find(|(name, _)| *name == format!("{}.json", concept.lesson)).map(|(_, modified)| *modified);
                if let (Some(written), Some(edited)) = (written, edited)
                    && edited > written
                {
                    stale.push(key);
                }
            }
        }
        for key in stale {
            self.prepared.remove(&key);
        }
        let mut asks = vec![];
        for course in &self.courses {
            for concept in course.concepts.iter().filter(|concept| course.seen(concept)) {
                let key = prepared_key(&course.folder, &concept.id);
                if self.prepared.contains_key(&key) || writing.contains(&key) || marking.contains(&(course.folder.clone(), concept.id.clone())) {
                    continue;
                }
                let asked: Vec<&course::Attempt> = course.attempts.iter().filter(|attempt| attempt.card.split('/').next() == Some(concept.id.as_str())).collect();
                let asked = &asked[asked.len().saturating_sub(6)..];
                let needs: Vec<&Concept> = self.needs(&course.folder, &concept.id).iter().filter_map(|(f, c)| Some(self.course(f)?.concept(c)?.1)).collect();
                asks.push(grader::Job { folder: course.folder.clone(), key: concept.id.clone(), card: None, answer: String::new(), at: 0, prompt: writer::prompt(concept, &needs, asked), needs: vec![] });
            }
        }
        for job in asks {
            self.writer.ask(job, out);
        }
    }

    /// The writer's done with a concept: its question kept for the next review. One it couldn't
    /// write is asked for again when the courses are next read.
    fn written(&mut self, job: grader::Job, reply: grader::Reply, out: &mut Vec<Cmd>) {
        let grader::Reply::Done(said) = reply else { return };
        let at = self.wall().0;
        let Some(card) = self.course(&job.folder).and_then(|course| course.concept(&job.key)).and_then(|(_, concept)| writer::read(&said, concept, at)) else { return };
        self.prepared.insert(prepared_key(&job.folder, &job.key), card);
        out.push(Cmd::Save);
    }

    /// Cites whose passages aren't in their source's saved text.
    fn unquoted(&self, course: &Course) -> Vec<String> {
        let mut problems = vec![];
        for (key, source) in &course.sources {
            let Some(text) = source.file.as_ref().and_then(|file| self.texts.get(&format!("{}/{file}", course.folder))) else { continue };
            if text.is_empty() {
                problems.push(format!("{key}'s text ({}) is missing", source.file.as_deref().unwrap_or_default()));
                continue;
            }
            for (at, concept) in course.concepts.iter().enumerate() {
                let first = at == 0 || course.concepts[at - 1].lesson != concept.lesson;
                let cites = concept.cites.iter().filter(|_| first).map(|cite| (format!("{}'s slide", concept.lesson), cite));
                let cards = concept.cards.iter().filter_map(|card| Some((format!("card {}", card_key(&concept.id, &card.id)), card.cite.as_ref()?)));
                for (whose, cite) in cites.chain(cards) {
                    if cite.source == *key && !cite.quote.trim().is_empty() && !text.contains(&normalized(&cite.quote)) {
                        problems.push(format!("{whose} quotes what isn't in {key}"));
                    }
                }
            }
        }
        problems
    }

    fn pressed(&mut self, what: &str, out: &mut Vec<Cmd>) {
        let (what, arg) = what.split_once(':').unwrap_or((what, ""));
        match what {
            "go" => self.study_in(self.cursor.clone(), out),
            "review" => self.study(None, vec![], false, out),
            "review-more" => {
                self.study(None, vec![], false, out);
                self.more_due(out);
            }
            "more-due" => self.more_due(out),
            "study" => self.study(Some(arg.to_string()), vec![], false, out),
            "learn" => {
                if let Some((folder, id)) = arg.split_once('|') {
                    self.learn_here(folder, id, out);
                }
            }
            "more" if arg.is_empty() => self.more(out),
            "budget" => self.budget(arg.parse().unwrap_or(0), out),
            "when" => self.when(arg, out),
            "more" => self.study(Some(arg.to_string()), vec![], true, out),
            "desk" => self.desk(out),
            "spot" => {
                self.cursor = Some(format!("spot:{arg}"));
                if let Some((folder, id)) = arg.split_once('|') {
                    self.browse(folder.to_string(), id.to_string(), out);
                }
            }
            "on" => self.on(out),
            "back" => self.page(-1, out),
            "forth" => self.page(1, out),
            "close" => self.close(out),
            "turn" => self.turn(),
            "hand-in" => self.hand_in(out),
            "grade" if self.grading() => {
                if let Some(grade) = arg.parse().ok().and_then(fsrs::Grade::from_number) {
                    self.grade(grade, out);
                }
            }
            _ => {}
        }
    }

    /// A key, with no field taking it: on the desk, or on a slide.
    fn key(&mut self, key: Key, out: &mut Vec<Cmd>) {
        match (&self.sheet, key) {
            (None, key) if self.home() => self.corpus_key(key, out),
            (Some(sheet), Key::Escape) if sheet.book.is_some() => self.close(out),
            (Some(_), Key::Escape) => self.desk(out),
            (Some(_), Key::Left) => self.page(-1, out),
            (Some(_), Key::Shortcut(keys)) if keys == "ctrl-h" || keys == "cmd-[" => self.page(-1, out),
            (Some(sheet), Key::Shortcut(keys)) if keys == "ctrl-l" && sheet.book.is_some() => self.page(1, out),
            (Some(sheet), Key::Right) if sheet.book.is_some() => self.page(1, out),
            (Some(_), Key::Enter | Key::Right | Key::Char(' ')) => self.on(out),
            (Some(_), Key::Shortcut(keys)) if keys == "cmd-enter" => self.on(out),
            (Some(_), Key::Up) => out.push(Cmd::Scroll(tau_protocol::Scroll::Up)),
            (Some(_), Key::Down) => out.push(Cmd::Scroll(tau_protocol::Scroll::Down)),
            _ => {}
        }
    }
}

impl Tutor {
    fn corpus_key(&mut self, key: Key, out: &mut Vec<Cmd>) {
        let way = match key {
            Key::Left | Key::Char('h') => Some((-1., 0.)),
            Key::Right | Key::Char('l') => Some((1., 0.)),
            Key::Up | Key::Char('k') => Some((0., -1.)),
            Key::Down | Key::Char('j') => Some((0., 1.)),
            _ => None,
        };
        let corpus = self.corpus();
        let at = self.cursor.as_deref().and_then(|id| corpus.find(id));
        let next = self.next_spot(&corpus);
        let toward = |among: Vec<usize>| among.iter().copied().find(|&i| next.is_some_and(|next| corpus.holds(i, next))).or(among.first().copied());
        let forward = key == Key::Tab;
        let to = match (key, at) {
            (Key::Tab | Key::BackTab | Key::Char('h' | 'j' | 'k' | 'l') | Key::Left | Key::Right | Key::Up | Key::Down, None) => toward(corpus.siblings(None)),
            (Key::Tab | Key::BackTab, Some(at)) => {
                let among = corpus.siblings(Some(at));
                let here = among.iter().position(|&i| i == at).unwrap_or(0) as isize;
                let by = if forward { 1 } else { -1 };
                among.get((here + by).rem_euclid(among.len().max(1) as isize) as usize).copied()
            }
            (_, Some(at)) if let Some(way) = way => corpus.step(at, way).or(Some(at)),
            (Key::Enter, Some(at)) if corpus.spots[at].children.is_empty() => {
                if let Some(press) = corpus.spots[at].dot.and_then(|dot| corpus.graph.dots[dot].press.clone()) {
                    self.pressed(&press, out);
                }
                return;
            }
            (Key::Enter, Some(at)) => toward(corpus.spots[at].children.clone()),
            (Key::Enter, None) | (Key::Char('s'), None) if let Some(folder) = self.anyway() => return self.study(Some(folder), vec![], true, out),
            (Key::Enter, None) => return self.study_in(None, out),
            (Key::Char('s'), _) => return self.study_in(self.cursor.clone(), out),
            (Key::Escape, Some(at)) => corpus.spots[at].parent,
            (Key::Char('n'), _) => next,
            (Key::Char('=' | '+'), _) => {
                self.zooms += 1;
                return;
            }
            (Key::Char('-'), _) => {
                self.zooms -= 1;
                return;
            }
            (Key::Char('0'), _) => {
                self.fits += 1;
                return;
            }
            _ => return,
        };
        self.cursor = to.map(|to| corpus.spots[to].id.clone());
    }

    fn next_spot(&self, corpus: &corpus::Corpus) -> Option<usize> {
        let (course, concept) = self.next_course(None).and_then(|course| Some((course, &course.concepts[self.next_new(course)?])))?;
        corpus.find(&corpus::press(course, concept))
    }
}

/// Where a concept's prepared question is kept.
pub(crate) fn prepared_key(folder: &str, concept: &str) -> String {
    format!("{folder}|{concept}")
}

tau_sdk::app!(Tutor);

#[cfg(test)]
mod tests;
