#[cfg(target_arch = "wasm32")]
mod guest;

pub mod complete;
pub mod course;
pub mod edit;
pub mod exercise;
pub mod fsrs;
pub mod grader;
pub mod guide;
pub mod look;
pub mod page;

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use course::{Card, Cite, Concept, Course, Kind, Outline, Review, Source, card_key, day, normalized, parse_attempts, parse_reviews, reviews_text};
use fsrs::Grade;
use grader::{Asker, GRADER, VARIER, Verdict};
use tau_protocol::{Action, Effect, Event, Fill, Frame, Grant, Key, Message, Node, Peer, Pick, Plugin, Presence, Round, Shortcut, Target, Text, Tone};

pub const NEW_PER_DAY: usize = 3;
pub const HOME: &str = "~/.tau/tutor";
pub const SHORTCUT: &str = "cmd-l";

#[derive(Clone, Debug, PartialEq)]
enum Item {
    Slide(String, String),
    Card(String, String),
}

#[derive(Clone, Debug, PartialEq)]
enum Removing {
    Concept(String, String),
    Course(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
enum Answering {
    #[default]
    Not,
    Varying,
    Writing,
    Checking(String),
    Checked(Verdict),
    Failed(String),
}

#[derive(Debug, Default)]
struct Study {
    course: Option<String>,
    queue: VecDeque<Item>,
    current: Option<Item>,
    revealed: bool,
    quote: bool,
    step: usize,
    answering: Answering,
    answer: String,
    checks: usize,
    original: bool,
    back: usize,
    history: Vec<(Item, Option<Grade>)>,
    reviewed: usize,
    more: bool,
}

#[derive(Default)]
pub struct Tutor {
    root: Option<String>,
    clock: Option<(i64, u64, i32)>,
    courses: Vec<Course>,
    files: BTreeMap<String, Result<String, String>>,
    pending: BTreeSet<String>,
    loading: bool,
    picked: usize,
    study: Option<Study>,
    failed: Option<String>,
    shown: Vec<Node>,
    bar: Option<Node>,
    texts: BTreeMap<String, String>,
    reading: bool,
    stale: bool,
    editing: Option<edit::Editing>,
    answer: Option<edit::Editing>,
    answer_open: bool,
    drafts: BTreeMap<String, String>,
    grader: Asker<GRADER>,
    varier: Asker<VARIER>,
    variants: BTreeMap<exercise::Id, exercise::Variant>,
    varying: Option<exercise::Id>,
    to_vary: VecDeque<exercise::Id>,
    chat: Option<u64>,
    starting_chat: bool,
    told: Option<String>,
    later: Vec<Effect>,
    removing: Option<Removing>,
}

impl Plugin for Tutor {
    fn name(&self) -> &str {
        "tutor"
    }

    fn save(&self) -> Option<String> {
        Some("{}".into())
    }

    fn handle(&mut self, event: Event, now: u64) -> Vec<Effect> {
        let mut out = vec![];
        match event {
            Event::Opened { .. } => {
                out.extend([Effect::Describe("Tutor".into()), Effect::Save]);
                Asker::<GRADER>::create(grader::GRADING, &mut out);
                Asker::<VARIER>::create(grader::VARYING, &mut out);
            }
            Event::Agent(GRADER, heard) => self.heard_grader(heard, now, &mut out),
            Event::Agent(VARIER, heard) => self.heard_varier(heard),
            Event::Open(owned) => {
                self.chat = owned.iter().find(|owned| owned.plugin == "chat").map(|owned| owned.key);
                self.told = None;
            }
            Event::Started(key) if self.starting_chat => {
                self.starting_chat = false;
                self.chat = Some(key);
                self.told = None;
                let grants = [Grant::Models, Grant::Tools, Grant::Files("/".into()), Grant::Pick, Grant::Clipboard, Grant::Window];
                out.extend(grants.into_iter().map(|grant| Effect::Grant { to: key, grant }));
                out.push(Effect::Send { to: Peer::Child(key), body: Message::Do(format!("title {}", self.chat_title())) });
                out.extend([Effect::Present(key), Effect::Send { to: Peer::Owner, body: Message::Go(Target::Open(key)) }]);
            }
            Event::Ended(key) if self.chat == Some(key) => self.chat = None,
            Event::Clock { utc, offset } => self.clock = Some((utc as i64, now, offset)),
            Event::Recalled(root) => self.open_root(root.filter(|root| !root.trim().is_empty()).unwrap_or_else(|| HOME.into()), &mut out),
            Event::Picked(Some(root)) => {
                out.push(Effect::Remember(root.clone()));
                self.open_root(root, &mut out);
            }
            Event::Files { path, files } if Some(&path) == self.root.as_ref() => self.listed(files, &mut out),
            Event::Read { path, text } if self.pending.contains(&path) => self.read(path, text, &mut out),
            Event::Checked { id, tag, problems } => {
                if let Some(editing) = self.fields_of(&id) {
                    editing.checked(&id, tag, problems, &mut out);
                }
            }
            Event::Changed(path) if Some(&path) == self.root.as_ref() => self.stale = true,
            Event::Woke(tag) if tag.starts_with("save:") => {
                if self.editing.as_ref().is_some_and(|editing| tag == format!("save:{}", editing.version)) {
                    self.save_edit(&mut out);
                }
            }
            Event::Edited { field, from, to, text } => {
                if let Some(editing) = self.fields_of(&field) {
                    editing.edited(&field, from, to, &text, &mut out);
                }
                self.keep_draft();
            }
            Event::Selected { field, from, to } => {
                if let Some(editing) = self.fields_of(&field) {
                    editing.selected(&field, from, to, &mut out);
                }
            }
            Event::Keystroke { field, keystroke } => self.keystroke(&field, &keystroke, &mut out),
            Event::Wrote { path, done: Err(why) } => self.failed = Some(format!("Couldn't save {path}: {why}")),
            Event::Pressed(what) => self.pressed(&what, now, &mut out),
            Event::Message { from: Peer::Owner, body: Message::Do(what) } => self.pressed(&what, now, &mut out),
            Event::Key { field: None, key } => self.key(key, now, &mut out),
            Event::Failed(why) => self.failed = Some(why),
            _ => {}
        }
        if self.stale && self.editing.is_none() && !self.reading {
            self.stale = false;
            self.refresh(&mut out);
        }
        self.render(now, &mut out);
        out.append(&mut self.later);
        out
    }
}

impl Tutor {
    fn wall(&self, now: u64) -> (i64, i32) {
        match self.clock {
            Some((utc, at, offset)) => (utc + now.saturating_sub(at) as i64, offset),
            None => (0, 0),
        }
    }

    fn today(&self, now: u64) -> i64 {
        let (at, offset) = self.wall(now);
        day(at, offset)
    }

    fn path(&self, rest: &str) -> String {
        format!("{}/{rest}", self.root.as_deref().unwrap_or("").trim_end_matches('/'))
    }

    fn open_root(&mut self, root: String, out: &mut Vec<Effect>) {
        if let Some(old) = self.root.replace(root.clone()) {
            out.push(Effect::Unwatch(old));
        }
        out.push(Effect::Watch(root));
        self.reload(out);
    }

    fn reload(&mut self, out: &mut Vec<Effect>) {
        self.loading = true;
        self.texts.clear();
        self.refresh(out);
    }

    fn refresh(&mut self, out: &mut Vec<Effect>) {
        let Some(root) = self.root.clone() else { return };
        self.reading = true;
        self.files.clear();
        self.pending.clear();
        out.extend([Effect::List(root), Effect::Clock]);
    }

    fn ask(&mut self, path: String, out: &mut Vec<Effect>) {
        if self.pending.insert(path.clone()) {
            out.push(Effect::Read(path));
        }
    }

    fn listed(&mut self, files: Result<Vec<String>, String>, out: &mut Vec<Effect>) {
        let folders: Vec<String> = match files {
            Ok(files) => files.into_iter().filter_map(|name| name.strip_suffix('/').map(str::to_string)).filter(|name| !name.starts_with('.')).collect(),
            Err(_) => vec![],
        };
        for folder in &folders {
            for file in ["course.json", "sources.json", "reviews.jsonl", "answers.jsonl"] {
                self.ask(self.path(&format!("{folder}/{file}")), out);
            }
        }
        if folders.is_empty() {
            self.assemble();
        }
    }

    fn read(&mut self, path: String, text: Result<String, String>, out: &mut Vec<Effect>) {
        self.pending.remove(&path);
        if let (Some(folder), Ok(text)) = (path.strip_suffix("/course.json"), &text)
            && let Ok(outline) = serde_json::from_str::<Outline>(text)
        {
            for id in &outline.concepts {
                self.ask(format!("{folder}/{id}.json"), out);
                self.ask(format!("{folder}/{id}.typ"), out);
            }
        }
        if let (Some(folder), Ok(text)) = (path.strip_suffix("/sources.json"), &text)
            && let Ok(sources) = serde_json::from_str::<BTreeMap<String, Source>>(text)
        {
            for file in sources.values().filter_map(|source| source.file.as_ref()) {
                let path = format!("{folder}/{file}");
                if !self.texts.contains_key(&path) && !file.contains("..") {
                    self.ask(path, out);
                }
            }
        }
        if path.contains("/sources/") {
            self.texts.insert(path, text.map(|text| normalized(&text)).unwrap_or_default());
        } else {
            self.files.insert(path, text);
        }
        if self.pending.is_empty() {
            self.assemble();
        }
    }

    fn assemble(&mut self) {
        self.reading = false;
        let offset = self.clock.map_or(0, |(_, _, offset)| offset);
        let folders: Vec<String> = self.files.keys().filter_map(|path| path.strip_suffix("/course.json")).map(str::to_string).collect();
        let mut courses = vec![];
        for folder in folders {
            let text = |name: &str| self.files.get(&format!("{folder}/{name}")).and_then(|read| read.as_ref().ok()).cloned();
            let mut course = Course { folder: folder.clone(), ..Course::default() };
            let mut problems = vec![];
            match text("course.json").map(|t| serde_json::from_str::<Outline>(&t)) {
                Some(Ok(outline)) if outline.removed => continue,
                Some(Ok(outline)) => course.outline = outline,
                Some(Err(why)) => problems.push(format!("course.json: {why}")),
                None => continue,
            }
            match text("sources.json").map(|t| serde_json::from_str::<BTreeMap<String, Source>>(&t)) {
                Some(Ok(sources)) => course.sources = sources,
                Some(Err(why)) => problems.push(format!("sources.json: {why}")),
                None => problems.push("there's no sources.json".into()),
            }
            for id in course.outline.concepts.clone() {
                match text(&format!("{id}.json")).map(|t| serde_json::from_str::<Concept>(&t)) {
                    Some(Ok(mut concept)) => {
                        concept.id = id.clone();
                        concept.slide = text(&format!("{id}.typ")).unwrap_or_default();
                        if concept.slide.trim().is_empty() {
                            problems.push(format!("{id} has no slide ({id}.typ)"));
                        }
                        course.concepts.push(concept);
                    }
                    Some(Err(why)) => problems.push(format!("{id}.json: {why}")),
                    None => problems.push(format!("there's no {id}.json")),
                }
            }
            course.reviews = text("reviews.jsonl").map(|t| parse_reviews(&t)).unwrap_or_default();
            course.attempts = text("answers.jsonl").map(|t| parse_attempts(&t)).unwrap_or_default();
            if let Some(had) = self.courses.iter().find(|had| had.folder == folder) {
                course.reviews = merged(&had.reviews, &course.reviews);
                for attempt in &had.attempts {
                    if !course.attempts.iter().any(|kept| kept.card == attempt.card && kept.at == attempt.at) {
                        course.attempts.push(attempt.clone());
                    }
                }
                course.attempts.sort_by_key(|attempt| attempt.at);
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
        courses.sort_by(|a, b| a.outline.title.cmp(&b.outline.title));
        self.courses = courses;
        self.picked = self.picked.min(self.courses.len().saturating_sub(1));
        self.loading = false;
    }

    fn pressed(&mut self, what: &str, now: u64, out: &mut Vec<Effect>) {
        match what {
            "pick" => out.push(Effect::Pick(Pick::Folder)),
            "reload" => self.reload(out),
            "home" => self.home(out),
            "edit" => self.begin_edit(None),
            "edit:slide" | "edit:q" | "edit:a" => self.begin_edit(what.strip_prefix("edit:")),
            "done" => self.finish_edit(out),
            "review" => self.review(now, out),
            "reveal" => self.reveal(),
            "check" => self.check(out),
            "ask" => self.ask_in_chat(out),
            "revise" => self.revise(),
            "step" => self.next_step(),
            "original" => self.use_original(),
            "next" => self.next(now),
            "back" => self.back(),
            "present" => self.back_to_now(),
            "quote" => self.toggle_quote(),
            "more" => self.more(now),
            "remove" => self.ask_remove(),
            "remove:yes" => self.remove(now, out),
            "remove:no" => self.removing = None,
            _ => {
                if let Some(at) = what.strip_prefix("course:").and_then(|at| at.parse().ok()) {
                    self.start(at, now, out);
                } else if let Some(grade) = what.strip_prefix("grade:").and_then(|g| g.parse().ok()).and_then(Grade::from_number) {
                    self.grade(grade, now, out);
                }
            }
        }
    }

    fn key(&mut self, key: Key, now: u64, out: &mut Vec<Effect>) {
        if key == Key::Char('?') {
            return self.ask_in_chat(out);
        }
        if self.removing.is_some() {
            match key {
                Key::Char('x') | Key::Enter => self.remove(now, out),
                _ => self.removing = None,
            }
            return;
        }
        if key == Key::Char('x') {
            return self.ask_remove();
        }
        let Some(study) = &self.study else {
            match key {
                Key::Up | Key::Char('k') => self.picked = self.picked.saturating_sub(1),
                Key::Down | Key::Char('j') => self.picked = (self.picked + 1).min(self.courses.len()),
                Key::Enter | Key::Char(' ') if self.picked == 0 => self.review(now, out),
                Key::Enter | Key::Char(' ') => self.start(self.picked - 1, now, out),
                Key::Char('r') => self.review(now, out),
                _ => {}
            }
            return;
        };
        let (revealed, back) = (study.revealed, study.back > 0);
        let forward = matches!(key, Key::Right | Key::Char('l') | Key::Enter | Key::Char(' '));
        match (&study.current, key) {
            (_, Key::Escape) if back => self.back_to_now(),
            (_, Key::Escape | Key::Char('q')) => self.home(out),
            (_, Key::Up | Key::Char('k')) => out.push(Effect::Scroll(tau_protocol::Scroll::Up)),
            (_, Key::Down | Key::Char('j')) => out.push(Effect::Scroll(tau_protocol::Scroll::Down)),
            (_, Key::Left | Key::Char('h')) => self.back(),
            (_, Key::Char('s')) if back || revealed => self.toggle_quote(),
            (_, Key::Char('e')) => self.begin_edit(None),
            _ if back && forward => self.forward(),
            _ if back => {}
            (Some(Item::Slide(..)), _) if forward => self.advance(now),
            (Some(Item::Card(..)), Key::Char('t')) if matches!(study.answering, Answering::Checked(_) | Answering::Failed(_)) => self.revise(),
            (Some(Item::Card(..)), Key::Char('o')) if study.answering == Answering::Varying => self.use_original(),
            (Some(Item::Card(..)), _) if forward && !revealed => self.reveal(),
            (Some(Item::Card(..)), Key::Enter | Key::Char(' ')) => {
                let suggested = match &study.answering {
                    Answering::Checked(verdict) => verdict.grade,
                    _ => None,
                };
                self.grade(suggested.unwrap_or(Grade::Good), now, out)
            }
            (Some(Item::Card(..)), Key::Char(c @ '1'..='4')) if revealed => {
                if let Some(grade) = Grade::from_number(c as u8 - b'0') {
                    self.grade(grade, now, out);
                }
            }
            (None, Key::Char('n')) if study.course.is_some() => self.more(now),
            (None, Key::Enter | Key::Char(' ')) => self.home(out),
            _ => {}
        }
    }

    fn shown_concept(&self) -> Option<(String, String)> {
        match self.shown_item()?.0 {
            Item::Slide(folder, id) => Some((folder, id)),
            Item::Card(folder, key) => Some((folder, key.split('/').next()?.to_string())),
        }
    }

    fn ask_remove(&mut self) {
        self.removing = match &self.study {
            Some(_) => self.shown_concept().map(|(folder, id)| Removing::Concept(folder, id)),
            None => self.picked.checked_sub(1).and_then(|at| self.courses.get(at)).map(|course| Removing::Course(course.folder.clone())),
        };
    }

    /// A concept taken out of its course's list, or a course marked removed: hidden, its files and
    /// reviews kept.
    fn remove(&mut self, now: u64, out: &mut Vec<Effect>) {
        let Some(removing) = self.removing.take() else { return };
        let folder = match &removing {
            Removing::Concept(folder, _) | Removing::Course(folder) => folder.clone(),
        };
        let path = format!("{folder}/course.json");
        let read = self.files.get(&path).and_then(|read| read.as_ref().ok()).and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok());
        let known = || self.course(&folder).and_then(|course| serde_json::to_value(&course.outline).ok());
        let Some(mut outline) = read.or_else(known) else {
            self.failed = Some(format!("Couldn't read {path} to remove it."));
            return;
        };
        match &removing {
            Removing::Concept(_, id) => {
                if let Some(list) = outline.get_mut("concepts").and_then(serde_json::Value::as_array_mut) {
                    list.retain(|concept| concept.as_str() != Some(id.as_str()));
                }
            }
            Removing::Course(_) => outline["removed"] = serde_json::Value::Bool(true),
        }
        let text = serde_json::to_string_pretty(&outline).unwrap_or_default() + "\n";
        self.files.insert(path.clone(), Ok(text.clone()));
        out.push(Effect::Write { path, text });
        match removing {
            Removing::Concept(folder, id) => {
                if let Some(course) = self.courses.iter_mut().find(|course| course.folder == folder) {
                    course.outline.concepts.retain(|concept| *concept != id);
                    course.concepts.retain(|concept| concept.id != id);
                }
                let of = |item: &Item| match item {
                    Item::Slide(f, c) => *f == folder && *c == id,
                    Item::Card(f, key) => *f == folder && key.split('/').next() == Some(id.as_str()),
                };
                let Some(study) = &mut self.study else { return };
                study.queue.retain(|item| !of(item));
                study.history.retain(|(item, _)| !of(item));
                study.back = 0;
                if study.current.as_ref().is_some_and(of) {
                    study.current = None;
                    self.grader.stop(out);
                    self.advance(now);
                }
            }
            Removing::Course(folder) => {
                self.courses.retain(|course| course.folder != folder);
                self.picked = self.picked.min(self.courses.len());
            }
        }
    }

    fn removing_view(&self, removing: &Removing) -> Node {
        let (asked, said) = match removing {
            Removing::Concept(folder, id) => {
                let course = self.course(folder);
                let title = course.and_then(|course| course.concept(id)).map(|(_, concept)| concept.title.clone()).unwrap_or_else(|| id.clone());
                let of = course.map(|course| course.outline.title.clone()).unwrap_or_default();
                (
                    format!("Remove “{title}” from {of}?"),
                    format!("It won't be taught or reviewed any more. Its slide, cards and your reviews stay in the folder: to bring it back, ask in chat, or put \"{id}\" back in course.json's concepts."),
                )
            }
            Removing::Course(folder) => {
                let title = self.course(folder).map(|course| course.outline.title.clone()).unwrap_or_default();
                (
                    format!("Remove the course “{title}”?"),
                    format!("It leaves the list and review. Its folder, with your reviews, stays in {folder}: to bring it back, ask in chat, or take \"removed\": true out of its course.json."),
                )
            }
        };
        framed(vec![bold(&asked), plain(&said)])
    }

    fn home(&mut self, out: &mut Vec<Effect>) {
        self.keep_draft();
        self.grader.stop(out);
        self.answer = None;
        self.study = None;
        out.push(Effect::Describe("Tutor".into()));
        self.reload(out);
    }

    fn start(&mut self, at: usize, now: u64, out: &mut Vec<Effect>) {
        let Some(course) = self.courses.get(at) else { return };
        self.picked = at + 1;
        out.push(Effect::Describe(format!("Tutor: {}", course.outline.title)));
        self.study = Some(Study { course: Some(course.folder.clone()), ..Study::default() });
        self.advance(now);
    }

    fn review(&mut self, now: u64, out: &mut Vec<Effect>) {
        self.picked = 0;
        out.push(Effect::Describe("Tutor: review".into()));
        self.study = Some(Study::default());
        self.advance(now);
    }

    fn chat_title(&self) -> String {
        match self.study.as_ref().map(|study| study.course.as_deref().and_then(|folder| self.course(folder))) {
            Some(Some(course)) => format!("Tutor: questions on {}", course.outline.title),
            Some(None) => "Tutor: questions in review".into(),
            None => "Tutor: questions".into(),
        }
    }

    fn course(&self, folder: &str) -> Option<&Course> {
        self.courses.iter().find(|course| course.folder == folder)
    }

    fn review_due(&self, today: i64) -> usize {
        self.courses.iter().map(|course| course.due(today).len()).sum()
    }

    fn new_today(&self, today: i64) -> usize {
        self.courses.iter().map(|course| course.new_today(today)).sum()
    }

    fn more(&mut self, now: u64) {
        let Some(study) = &mut self.study else { return };
        study.more = true;
        if study.current.is_none() {
            self.advance(now);
        }
    }

    fn refill(&mut self, now: u64) {
        let today = self.today(now);
        let new_today = self.new_today(today);
        let Some(study) = &mut self.study else { return };
        let Some(folder) = study.course.clone() else {
            let mut due: Vec<(f64, String, String)> =
                self.courses.iter().flat_map(|course| course.due(today).into_iter().map(|(r, key)| (r, course.folder.clone(), key))).collect();
            due.sort_by(|a, b| a.0.total_cmp(&b.0));
            study.queue.extend(due.into_iter().map(|(_, folder, key)| Item::Card(folder, key)));
            return;
        };
        let Some(course) = self.courses.iter().find(|course| course.folder == folder) else { return };
        let card = |key: String| Item::Card(folder.clone(), key);
        let learning = course.learning(today);
        if !learning.is_empty() {
            study.queue.extend(learning.into_iter().map(card));
            return;
        }
        let added = course.added();
        if !added.is_empty() {
            study.queue.extend(added.into_iter().map(card));
            return;
        }
        if (new_today < NEW_PER_DAY || study.more)
            && let Some(at) = course.next_new()
        {
            study.more = false;
            let concept = &course.concepts[at];
            study.queue.push_back(Item::Slide(folder.clone(), concept.id.clone()));
            study.queue.extend(concept.cards.iter().map(|c| card(card_key(&concept.id, &c.id))));
        }
    }

    fn advance(&mut self, now: u64) {
        if self.study.as_ref().is_some_and(|study| study.queue.is_empty()) {
            self.refill(now);
        }
        self.step(None);
    }

    fn step(&mut self, graded: Option<Grade>) {
        let Some(study) = &mut self.study else { return };
        if let Some(shown) = study.current.take() {
            study.history.push((shown, graded));
        }
        study.current = study.queue.pop_front();
        (study.revealed, study.quote, study.back, study.step, study.checks, study.original) = (false, false, 0, 0, 0, false);
        study.answering = Answering::Not;
        study.answer.clear();
        self.answer = None;
        if self.kind().is_some_and(|kind| kind != Kind::Recall) {
            self.begin_exercise();
        }
    }

    fn ask_in_chat(&mut self, out: &mut Vec<Effect>) {
        match self.chat {
            Some(key) => out.extend([Effect::Present(key), Effect::Send { to: Peer::Owner, body: Message::Go(Target::Open(key)) }]),
            None if self.starting_chat => {}
            None => {
                self.starting_chat = true;
                out.push(Effect::Start(Target::New("chat".into())));
            }
        }
    }

    fn shown_item(&self) -> Option<(Item, bool)> {
        let study = self.study.as_ref()?;
        match study.back {
            0 => Some((study.current.clone()?, study.revealed)),
            back => study.history.get(study.history.len().checked_sub(back)?).map(|(item, _)| (item.clone(), true)),
        }
    }

    fn context(&self) -> String {
        let Some((item, revealed)) = self.shown_item() else {
            let titles: Vec<String> = self.courses.iter().map(|course| format!("- {} ({})", course.outline.title, course.folder)).collect();
            return format!("The user is on Tutor's home page. Their courses:\n{}", titles.join("\n"));
        };
        let (folder, concept_id) = match &item {
            Item::Slide(folder, id) => (folder, id.clone()),
            Item::Card(folder, key) => (folder, key.split('/').next().unwrap_or_default().to_string()),
        };
        let Some(course) = self.course(folder) else { return String::new() };
        let Some((at, concept)) = course.concept(&concept_id) else { return String::new() };
        let mut said = format!(
            "Course: {} (its files are in {folder}: a slide is <concept>.typ, its cards <concept>.json; if the user asks to change the slide or a card, do it there, by the tutor-courses skill).\nConcept {} of {}: {} ({}.typ, {}.json).\n\nThe concept's slide (Typst):\n{}\n",
            course.outline.title,
            at + 1,
            course.concepts.len(),
            concept.title,
            concept.id,
            concept.id,
            concept.slide.trim()
        );
        let Item::Card(_, key) = &item else {
            said.push_str("\nThe user is reading this slide.");
            return said;
        };
        let Some((_, card)) = course.card(key) else { return said };
        let card = &self.as_asked(folder, key, card);
        let kind = match card.kind {
            Kind::Recall => "a recall card",
            Kind::Problem => "a problem they work out in writing (with steps they may show as hints), graded by an AI",
            Kind::Write => "an exercise they answer in writing, graded by an AI",
        };
        said.push_str(&format!("\nThe user is on {kind} (id {}) of this concept.\nQuestion: {}\n", card.id, card.q.trim()));
        let study = self.study.as_ref();
        let shown = if revealed { card.steps.len() } else { study.map_or(0, |study| study.step) };
        for (at, step) in card.steps.iter().take(shown).enumerate() {
            said.push_str(&format!("Step {} (shown): {}\n", at + 1, step.trim()));
        }
        said.push_str(&format!("Answer: {}\n", card.a.trim()));
        if !card.points.is_empty() {
            said.push_str(&format!("What a full answer makes: {}\n", card.points.join("; ")));
        }
        if let Some(cite) = &card.cite {
            said.push_str(&format!("Its source: {}: \"{}\"\n", reference(course, cite), cite.quote));
        }
        if let Some(study) = study.filter(|study| study.back == 0) {
            if !study.answer.is_empty() {
                said.push_str(&format!("\nWhat the user wrote:\n{}\n", study.answer));
            }
            if let Answering::Checked(verdict) = &study.answering {
                said.push_str(&format!("The grader's verdict: {}\n{}\n", verdict.verdict, verdict.feedback));
            }
        }
        if !revealed {
            said.push_str("\nThe answer isn't shown to them yet: help them think it through, but don't give it away unless they ask for it.");
        }
        said
    }

    fn next(&mut self, now: u64) {
        match self.study.as_ref().is_some_and(|study| study.back > 0) {
            true => self.forward(),
            false => self.advance(now),
        }
    }

    fn back(&mut self) {
        let Some(study) = &mut self.study else { return };
        if study.back < study.history.len() {
            study.back += 1;
            study.quote = false;
        }
    }

    fn forward(&mut self) {
        let Some(study) = &mut self.study else { return };
        study.back = study.back.saturating_sub(1);
        study.quote = false;
    }

    fn back_to_now(&mut self) {
        if let Some(study) = &mut self.study {
            (study.back, study.quote) = (0, false);
        }
    }

    fn reveal(&mut self) {
        if self.kind().is_some_and(|kind| kind != Kind::Recall) {
            return self.give_up();
        }
        if let Some(study) = &mut self.study {
            study.revealed = true;
        }
    }

    fn toggle_quote(&mut self) {
        if let Some(study) = &mut self.study {
            study.quote = !study.quote;
        }
    }

    fn grade(&mut self, grade: Grade, now: u64, out: &mut Vec<Effect>) {
        let (at, offset) = self.wall(now);
        if !self.study.as_ref().is_some_and(|study| study.revealed) {
            return;
        }
        self.used();
        let Some(study) = &mut self.study else { return };
        let (Some(Item::Card(folder, key)), true) = (study.current.clone(), study.revealed) else { return };
        let Some(course) = self.courses.iter_mut().find(|course| course.folder == folder) else { return };
        self.drafts.remove(&key);
        course.review(key, at, grade, offset);
        study.reviewed += 1;
        let path = format!("{}/reviews.jsonl", course.folder);
        out.push(Effect::Write { path, text: reviews_text(&course.reviews) });
        if self.study.as_ref().is_some_and(|study| study.queue.is_empty()) {
            self.refill(now);
        }
        self.step(Some(grade));
    }

    fn actions(&self) -> Vec<Action> {
        let action = |id: &str, name: &str, about: &str| Action { id: id.into(), name: name.into(), about: about.into() };
        let mut all = vec![];
        match (&self.editing, self.editable()) {
            (Some(_), _) => all.push(action("done", "Done editing", "Esc")),
            (None, Some(Item::Slide(..))) => all.push(action("edit", "Edit this slide", "e")),
            (None, Some(Item::Card(..))) => all.push(action("edit", "Edit this card", "e")),
            (None, None) => {}
        }
        all.push(action("ask", "Ask about this in chat", "?"));
        match &self.study {
            Some(_) if self.shown_concept().is_some() => all.push(action("remove", "Remove this concept from its course", "x")),
            None if self.picked > 0 && self.picked <= self.courses.len() => all.push(action("remove", "Remove this course", "x")),
            _ => {}
        }
        if self.study.is_some() {
            all.push(action("home", "Back to the courses", "Esc"));
        }
        if let Some(study) = &self.study
            && study.current.is_none()
            && study.course.as_deref().and_then(|folder| self.course(folder)).is_some_and(|course| course.next_new().is_some())
        {
            all.push(action("more", "Another concept", "n"));
        }
        if self.study.as_ref().is_none_or(|study| study.course.is_some()) {
            all.push(action("review", "Review", "r"));
        }
        for (at, course) in self.courses.iter().enumerate() {
            all.push(action(&format!("course:{at}"), &format!("Study {}", course.outline.title), ""));
        }
        all.push(action("reload", "Reread the courses", ""));
        all.push(action("pick", "Keep the courses in another folder", self.root.as_deref().unwrap_or("")));
        all
    }

    fn unquoted(&self, course: &Course) -> Vec<String> {
        let mut problems = vec![];
        for (key, source) in &course.sources {
            let Some(text) = source.file.as_ref().and_then(|file| self.texts.get(&format!("{}/{file}", course.folder))) else { continue };
            if text.is_empty() {
                problems.push(format!("{key}'s text ({}) is missing", source.file.as_deref().unwrap_or_default()));
                continue;
            }
            for concept in &course.concepts {
                let cites = concept.cites.iter().map(|cite| (format!("{}'s slide", concept.id), cite));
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

    fn editable(&self) -> Option<Item> {
        let study = self.study.as_ref()?;
        match study.back {
            0 => study.current.clone(),
            back => study.history.get(study.history.len().checked_sub(back)?).map(|(item, _)| item.clone()),
        }
    }

    fn begin_edit(&mut self, at: Option<&str>) {
        if self.editing.is_some() {
            return;
        }
        let Some(item) = self.editable() else { return };
        let editing = match &item {
            Item::Slide(folder, id) => {
                let Some((_, concept)) = self.course(folder).and_then(|course| course.concept(id)) else { return };
                edit::Editing::new(folder.clone(), concept.id.clone(), edit::Part::Slide, vec![("slide", concept.slide.clone())])
            }
            Item::Card(folder, key) => {
                let Some((concept, card)) = self.course(folder).and_then(|course| course.card(key)) else { return };
                let texts = vec![("q", card.q.clone()), ("a", card.a.clone())];
                edit::Editing::new(folder.clone(), concept.id.clone(), edit::Part::Card(card.id.clone()), texts)
            }
        };
        let mut editing = editing;
        editing.opened(at, &mut self.later);
        self.editing = Some(editing);
    }

    fn save_edit(&mut self, out: &mut Vec<Effect>) {
        let Some(editing) = &mut self.editing else { return };
        if editing.saved == editing.version {
            return;
        }
        editing.saved = editing.version;
        let Some(course) = self.courses.iter_mut().find(|course| course.folder == editing.folder) else { return };
        let Some(concept) = course.concepts.iter_mut().find(|concept| concept.id == editing.concept) else { return };
        match &editing.part {
            edit::Part::Slide => {
                concept.slide = editing.text("slide");
                out.push(Effect::Write { path: format!("{}/{}.typ", editing.folder, concept.id), text: concept.slide.clone() });
            }
            edit::Part::Card(id) => {
                let Some(card) = concept.cards.iter_mut().find(|card| card.id == *id) else { return };
                (card.q, card.a) = (editing.text("q"), editing.text("a"));
                let json = serde_json::to_string_pretty(&*concept).unwrap_or_default();
                out.push(Effect::Write { path: format!("{}/{}.json", editing.folder, concept.id), text: json });
            }
            edit::Part::Answer => {}
        }
    }

    fn finish_edit(&mut self, out: &mut Vec<Effect>) {
        self.save_edit(out);
        self.editing = None;
    }

    fn keystroke(&mut self, field: &str, keystroke: &str, out: &mut Vec<Effect>) {
        if field == "answer" {
            let Some(answer) = &mut self.answer else { return };
            match keystroke {
                "tab" => {
                    if !answer.accept(field, out) {
                        answer.insert(field, "  ", out);
                    }
                }
                "ctrl-n" => _ = answer.cycle(field, 1, out),
                "ctrl-p" => _ = answer.cycle(field, -1, out),
                "escape" if answer.dismiss(field, out) => {}
                "cmd-enter" => self.check(out),
                "cmd-." => self.next_step(),
                "escape" => self.home(out),
                _ => {}
            }
            return;
        }
        let Some(editing) = &mut self.editing else { return };
        match keystroke {
            "tab" if editing.accept(field, out) => {}
            "ctrl-n" => _ = editing.cycle(field, 1, out),
            "ctrl-p" => _ = editing.cycle(field, -1, out),
            "escape" if editing.dismiss(field, out) => {}
            "escape" => self.finish_edit(out),
            "cmd-s" => self.save_edit(out),
            "tab" | "shift-tab" => {
                let ids: Vec<&str> = editing.fields.iter().map(|field| field.id.as_str()).collect();
                if let Some(at) = ids.iter().position(|id| *id == field) {
                    let by = if keystroke == "tab" { 1 } else { ids.len() - 1 };
                    out.push(Effect::FocusField(ids[(at + by) % ids.len()].to_string()));
                }
            }
            _ => {}
        }
    }

    fn render(&mut self, now: u64, out: &mut Vec<Effect>) {
        let mut presence = Presence { actions: self.actions(), shortcut: Some(Shortcut { keys: SHORTCUT.into(), name: "Tutor".into() }), ..Presence::default() };
        if self.clock.is_some() && (!self.loading || !self.courses.is_empty()) {
            let due = self.review_due(self.today(now));
            let said = if due > 0 { format!("{due} due for review") } else { "nothing due".into() };
            presence.notice = (due > 0).then(|| format!("{due} {} due", if due == 1 { "card" } else { "cards" }));
            presence.status = Some(text(&said, if due > 0 { Tone::Accent } else { Tone::Dim }, true));
        }
        out.push(Effect::Send { to: Peer::Owner, body: Message::Presence(presence) });
        if let Some(chat) = self.chat {
            let context = self.context();
            if self.told.as_ref() != Some(&context) {
                let about = "What the user has in front of them in Tutor, their spaced-repetition session: what they ask is likely about it.".to_string();
                out.push(Effect::Send { to: Peer::Child(chat), body: Message::Context { tag: "tutor".into(), about, text: context.clone(), alone: true } });
                self.told = Some(context);
            }
        }
        let (blocks, bar) = self.view(now);
        let writing = self.editing.is_none() && self.answer.is_some() && self.study.as_ref().is_some_and(|study| study.back == 0 && study.answering == Answering::Writing);
        let laid = match &self.editing {
            Some(editing) => edit_layout(editing),
            None if writing => writing_layout(bar, self.answer.as_ref().and_then(|answer| answer.completion("answer"))),
            None => layout(bar),
        };
        if self.bar.as_ref() != Some(&laid) {
            out.push(Effect::Layout(laid.clone()));
            self.bar = Some(laid);
        }
        if writing
            && !self.answer_open
            && let Some(answer) = &mut self.answer
        {
            answer.opened(Some("answer"), out);
        }
        self.answer_open = writing;
        if blocks.len() < self.shown.len() {
            out.push(Effect::Clear);
            self.shown.clear();
        }
        for (at, node) in blocks.into_iter().enumerate() {
            if self.shown.get(at) != Some(&node) {
                out.push(Effect::Show { block: at as u64, node: node.clone(), growing: false });
                match self.shown.get_mut(at) {
                    Some(shown) => *shown = node,
                    None => self.shown.push(node),
                }
            }
        }
    }

    fn view(&self, now: u64) -> (Vec<Node>, Node) {
        let mut blocks = vec![];
        if let Some(why) = &self.failed {
            blocks.push(text(why, Tone::Danger, true));
        }
        let Some(root) = &self.root else {
            blocks.push(text("Reading courses…", Tone::Dim, true));
            return (blocks, bar(vec![], vec![]));
        };
        if let Some(removing) = &self.removing {
            blocks.push(self.removing_view(removing));
            return (blocks, bar(vec![keys_hint("x remove · Esc keep")], vec![button("Remove", "remove:yes"), button("Keep", "remove:no")]));
        }
        match &self.study {
            None => {
                let today = self.today(now);
                if self.loading && self.courses.is_empty() {
                    blocks.push(text("Reading courses…", Tone::Dim, true));
                }
                if !self.loading && self.courses.is_empty() {
                    blocks.push(framed(vec![
                        bold("No courses yet"),
                        plain(&format!("Ask in chat for one: \"a course on …\". Courses are kept in {root}, and appear here as they're written.")),
                        Node::Row { children: vec![button("Pick another folder", "pick")], gap: 8, center: true },
                    ]));
                }
                if !self.courses.is_empty() {
                    blocks.push(review_row(self.review_due(today), self.picked == 0));
                }
                for (at, course) in self.courses.iter().enumerate() {
                    blocks.push(course_row(course, at, at + 1 == self.picked, today));
                }
                let keys = vec![keys_hint(&format!("↑↓ choose · Space open · r review · x remove · ? ask in chat · {}", new_today(self.new_today(today))))];
                (blocks, bar(keys, vec![button("Review", "review")]))
            }
            Some(study) => {
                let today = self.today(now);
                let left = study.queue.iter().filter(|item| matches!(item, Item::Card(..))).count() + usize::from(matches!(study.current, Some(Item::Card(..))));
                let status = match study.course.as_deref().and_then(|folder| self.course(folder)) {
                    None => format!("Review · {left} left · {} reviewed", study.reviewed),
                    Some(_) => new_today(self.new_today(today)),
                };
                let gone = || plain("This is gone from its course.");
                let looked = study.history.len().checked_sub(study.back).filter(|_| study.back > 0).and_then(|at| study.history.get(at));
                let (node, keys, buttons) = match (looked, &study.current) {
                    (Some((item, graded)), _) => {
                        let node = match item {
                            Item::Slide(folder, id) => match self.course(folder).and_then(|course| Some((course, course.concept(id)?))) {
                                Some((course, (at, concept))) => slide(course, concept, &format!("Looking back · {}", place(course, at))),
                                None => gone(),
                            },
                            Item::Card(folder, key) => match self.course(folder).and_then(|course| Some((course, course.card(key)?))) {
                                Some((course, (concept, card))) => {
                                    let said = graded.map(|grade| format!("Looking back · you said {}", grade_name(grade))).unwrap_or_else(|| "Looking back".into());
                                    card_node(course, concept, &self.as_asked(folder, key, card), Shown::All, study.quote, Some(&said))
                                }
                                None => gone(),
                            },
                        };
                        let buttons = vec![button("←", "back"), button("→", "next"), button("Back to now", "present")];
                        (node, "← further back · → forward · Esc back to now", buttons)
                    }
                    (None, None) => match study.course.as_deref().and_then(|folder| self.course(folder)) {
                        None => {
                            let said = vec![bold("Nothing left to review"), plain(&format!("{} reviewed. What's next falls due on a later day.", study.reviewed))];
                            (framed(said), "Space home", vec![button("Home", "home")])
                        }
                        Some(course) => {
                            let more = course.next_new().is_some();
                            let mut said = vec![bold("Done for today")];
                            said.push(plain(match more {
                                true => "That's today's new material. n for another concept anyway.",
                                false => "That's the whole course: what's left is review.",
                            }));
                            let due = self.review_due(today);
                            if due > 0 {
                                said.push(plain(&format!("{due} cards are due for review: r.")));
                            }
                            let mut buttons = vec![button("Review", "review"), button("Home", "home")];
                            if more {
                                buttons.insert(0, button("Another concept", "more"));
                            }
                            (framed(said), "n another concept · r review · Space home", buttons)
                        }
                    },
                    (None, Some(Item::Slide(folder, id))) => match self.course(folder).and_then(|course| Some((course, course.concept(id)?))) {
                        Some((course, (at, concept))) => {
                            let keys = if study.history.is_empty() { "→ or Space on · x remove · Esc home" } else { "← back · → or Space on · x remove · Esc home" };
                            (slide(course, concept, &place(course, at)), keys, vec![button("←", "back"), button("On →", "next")])
                        }
                        None => (gone(), "Space on", vec![button("On", "next")]),
                    },
                    (None, Some(Item::Card(folder, key))) => match self.course(folder).and_then(|course| Some((course, course.card(key)?))) {
                        Some((course, (concept, card))) if card.kind != Kind::Recall => self.exercise_view(course, concept, &self.as_asked(folder, key, card), study),
                        Some((course, (concept, card))) if study.revealed => {
                            let buttons = grade_buttons(None);
                            (card_node(course, concept, card, Shown::All, study.quote, None), "Space good · s source · ← back", buttons)
                        }
                        Some((course, (concept, card))) => {
                            (card_node(course, concept, card, Shown::Question, false, None), "→ or Space show · ← back · Esc home", vec![button("←", "back"), button("Show", "reveal")])
                        }
                        None => (gone(), "Space on", vec![button("On", "next")]),
                    },
                };
                blocks.push(node);
                (blocks, study_bar(&status, keys, buttons))
            }
        }
    }
}

fn question(card: &Card) -> Node {
    Node::Frame(Frame { children: vec![Node::Typst(card.q.clone())], fill: Some(Fill::User), pad: (16, 12), round: Round::Medium, press: Some("edit:q".into()), ..Frame::default() })
}

fn feedback(verdict: &Verdict, checking: bool) -> Node {
    let mut children = vec![];
    let label = match (checking, verdict.grade) {
        (true, _) => "Checking…".to_string(),
        (false, Some(grade)) => format!("Checked · suggests {}", grade_name(grade)),
        (false, None) => "Checked".to_string(),
    };
    children.push(hint(&label));
    if !verdict.verdict.is_empty() {
        children.push(Node::Typst(format!("*{}*", verdict.verdict.trim_matches('*'))));
    }
    if !verdict.feedback.is_empty() {
        children.push(Node::Typst(verdict.feedback.clone()));
    }
    Node::Frame(Frame { children, fill: Some(Fill::Surface), pad: (16, 10), gap: 6, round: Round::Medium, ..Frame::default() })
}

fn reference_answer(course: &Course, card: &Card, quote: bool) -> Vec<Node> {
    let mut children = vec![];
    if !card.steps.is_empty() {
        children.extend(steps(card, card.steps.len()));
    }
    if !card.a.trim().is_empty() {
        children.push(hint("A full answer"));
        children.push(Node::Frame(Frame { children: vec![Node::Typst(card.a.clone())], pad: (16, 8), rule: Some(Tone::Border), top: 4, press: Some("edit:a".into()), ..Frame::default() }));
    }
    if !card.points.is_empty() {
        children.push(hint("What it makes"));
        let points: Vec<String> = card.points.iter().map(|point| format!("- {}", point.trim())).collect();
        children.push(Node::Frame(Frame { children: vec![Node::Typst(points.join("\n"))], pad: (16, 4), ..Frame::default() }));
    }
    children.extend(cited(course, card, quote));
    children
}

fn steps(card: &Card, shown: usize) -> Vec<Node> {
    let total = card.steps.len();
    card.steps.iter().take(shown).enumerate().map(|(at, step)| {
        Node::Frame(Frame { children: vec![hint(&format!("Step {} of {total}", at + 1)), Node::Typst(step.clone())], pad: (16, 6), gap: 4, rule: Some(Tone::Border), ..Frame::default() })
    }).collect()
}

fn cited(course: &Course, card: &Card, quote: bool) -> Vec<Node> {
    let Some(cite) = &card.cite else { return vec![] };
    let mut children = vec![text(&reference(course, cite), Tone::Muted, true)];
    if quote {
        let passage = if cite.quote.is_empty() { "No passage is quoted.".to_string() } else { format!("“{}”", cite.quote) };
        children.push(Node::Frame(Frame { children: vec![text(&passage, Tone::Foreground, true)], fill: Some(Fill::Surface), pad: (12, 8), round: Round::Small, ..Frame::default() }));
    }
    children
}

fn grade_buttons(suggested: Option<Grade>) -> Vec<Node> {
    [(Grade::Again, "1 Again"), (Grade::Hard, "2 Hard"), (Grade::Good, "3 Good"), (Grade::Easy, "4 Easy")]
        .into_iter()
        .map(|(grade, label)| match suggested == Some(grade) {
            true => button(&format!("{label} ✓"), &format!("grade:{}", grade as u8)),
            false => button(label, &format!("grade:{}", grade as u8)),
        })
        .collect()
}

#[derive(Clone, Copy)]
enum Shown {
    Question,
    All,
}

fn merged(had: &[Review], read: &[Review]) -> Vec<Review> {
    let mut all = read.to_vec();
    for review in had {
        if !all.iter().any(|kept| kept.card == review.card && kept.at == review.at) {
            all.push(review.clone());
        }
    }
    all.sort_by_key(|review| review.at);
    all
}

fn edit_layout(editing: &edit::Editing) -> Node {
    let label = |said: &str| Node::Frame(Frame { children: vec![text(said, Tone::Muted, true)], pad: (16, 6), ..Frame::default() });
    let mut children = vec![];
    match &editing.part {
        edit::Part::Slide => {
            children.push(label("The slide"));
            children.push(Node::Editor(edit::editor("slide")));
        }
        edit::Part::Card(_) | edit::Part::Answer => {
            children.push(label("Question"));
            children.push(Node::Editor(edit::editor("q")));
            children.push(label("Answer"));
            children.push(Node::Editor(edit::editor("a")));
        }
    }
    let saved = if editing.saved == editing.version { "Saved" } else { "Saving…" };
    let mut left = vec![hint(saved)];
    if let Some(completion) = editing.fields.iter().find_map(|field| field.completion.as_ref()) {
        left.push(hint(&completing(completion)));
    }
    let errors = editing.errors();
    if errors > 0 {
        left.push(text(&format!("{errors} {}", if errors == 1 { "error" } else { "errors" }), Tone::Danger, true));
    }
    let keys = match editing.part {
        edit::Part::Slide => "Esc done",
        edit::Part::Card(_) | edit::Part::Answer => "Tab question/answer · Esc done",
    };
    left.push(hint(keys));
    children.push(bar(left, vec![button("Done", "done")]));
    Node::Column(children)
}

fn layout(bar: Node) -> Node {
    Node::Column(vec![Node::Blocks { empty: None }, bar])
}

fn completing(completion: &complete::Completion) -> String {
    let choice = completion.choice();
    let others: Vec<String> = completion.choices.iter().enumerate().filter(|(at, _)| *at != completion.chosen).map(|(_, other)| format!("{} {}", other.glyph, other.name)).collect();
    match others.is_empty() {
        true => format!("Tab {} {}", choice.glyph, choice.name),
        false => format!("Tab {} {} · ⌃N ⌃P {}", choice.glyph, choice.name, others.join(" · ")),
    }
}

fn writing_layout(bar: Node, completion: Option<&complete::Completion>) -> Node {
    let said = completion.map_or_else(|| "Your answer, in Typst: math as $x^2$, names completed with Tab · ⌘↵ check it".to_string(), completing);
    let label = Node::Frame(Frame {
        children: vec![text(&said, Tone::Muted, true)],
        pad: (16, 6),
        rule: Some(Tone::Border),
        ..Frame::default()
    });
    Node::Column(vec![Node::Blocks { empty: None }, label, Node::Editor(edit::answer_editor("answer")), bar])
}

fn new_today(new: usize) -> String {
    match new {
        0..NEW_PER_DAY => format!("new {new} of {NEW_PER_DAY} today"),
        _ => format!("{new} new today"),
    }
}

fn keys_hint(said: &str) -> Node {
    Node::Text(Text { text: said.into(), tone: Some(Tone::Dim), small: true, grow: true, ..Text::default() })
}

fn bar(left: Vec<Node>, buttons: Vec<Node>) -> Node {
    let mut children = left;
    if !children.iter().any(Node::grows) {
        children.push(Node::Space);
    }
    children.extend(buttons);
    Node::Frame(Frame { children: vec![Node::Row { children, gap: 12, center: true }], fill: Some(Fill::Surface), pad: (16, 6), ..Frame::default() })
}

fn study_bar(status: &str, keys: &str, buttons: Vec<Node>) -> Node {
    let mut row = vec![hint(status), Node::Space];
    row.extend(buttons);
    let children = vec![Node::Row { children: row, gap: 12, center: true }, hint(keys)];
    Node::Frame(Frame { children, fill: Some(Fill::Surface), pad: (16, 6), gap: 2, ..Frame::default() })
}

fn text(said: &str, tone: Tone, small: bool) -> Node {
    Node::Text(Text { text: said.into(), tone: Some(tone), small, ..Text::default() })
}

fn plain(said: &str) -> Node {
    Node::Text(Text { text: said.into(), ..Text::default() })
}

fn bold(said: &str) -> Node {
    Node::Text(Text { text: said.into(), bold: true, ..Text::default() })
}

fn hint(said: &str) -> Node {
    text(said, Tone::Dim, true)
}

fn button(label: &str, press: &str) -> Node {
    Node::Button { label: label.into(), press: press.into() }
}

fn framed(children: Vec<Node>) -> Node {
    Node::Frame(Frame { children, pad: (16, 12), gap: 8, ..Frame::default() })
}

fn review_row(due: usize, picked: bool) -> Node {
    let title = Node::Text(Text { text: "Review".into(), bold: true, grow: true, ..Text::default() });
    let said = if due > 0 { format!("{due} due") } else { "nothing due".into() };
    let due = text(&said, if due > 0 { Tone::Accent } else { Tone::Dim }, true);
    let about = text("Everything learned, from every course, as it falls due.", Tone::Muted, true);
    Node::Frame(Frame {
        children: vec![Node::Row { children: vec![title, due], gap: 12, center: true }, about],
        fill: Some(if picked { Fill::User } else { Fill::Surface }),
        pad: (14, 10),
        gap: 4,
        round: Round::Medium,
        press: Some("review".into()),
        ..Frame::default()
    })
}

fn course_row(course: &Course, at: usize, picked: bool, today: i64) -> Node {
    let title = Node::Text(Text { text: course.outline.title.clone(), bold: true, grow: true, ..Text::default() });
    let seen = text(&format!("{}/{} concepts", course.concepts_seen(), course.concepts.len()), Tone::Muted, true);
    let waiting = course.learning(today).len() + course.added().len() + usize::from(course.next_new().is_some());
    let next = text(if waiting > 0 { "more to learn" } else { "all learned" }, if waiting > 0 { Tone::Accent } else { Tone::Dim }, true);
    let mut children = vec![Node::Row { children: vec![title, seen, next], gap: 12, center: true }];
    if !course.outline.about.is_empty() {
        children.push(text(&course.outline.about, Tone::Muted, true));
    }
    if !course.problems.is_empty() {
        let shown: Vec<&str> = course.problems.iter().take(3).map(String::as_str).collect();
        let more = course.problems.len().saturating_sub(3);
        let said = if more > 0 { format!("{} (and {more} more)", shown.join("; ")) } else { shown.join("; ") };
        children.push(text(&said, Tone::Warning, true));
    }
    Node::Frame(Frame {
        children,
        fill: Some(if picked { Fill::User } else { Fill::Surface }),
        pad: (14, 10),
        gap: 4,
        round: Round::Medium,
        press: Some(format!("course:{at}")),
        ..Frame::default()
    })
}

pub fn reference(course: &Course, cite: &Cite) -> String {
    let Some(source) = course.sources.get(&cite.source) else { return format!("{}, {} (unknown source)", cite.source, cite.at) };
    let mut said = String::new();
    if !source.authors.is_empty() {
        said.push_str(&source.authors.join(", "));
        said.push_str(", ");
    }
    said.push_str(&source.title);
    if let Some(year) = source.year {
        said.push_str(&format!(" ({year})"));
    }
    if !cite.at.is_empty() {
        said.push_str(&format!(", {}", cite.at));
    }
    said
}

fn place(course: &Course, at: usize) -> String {
    format!("Concept {} of {}", at + 1, course.concepts.len())
}

fn grade_name(grade: Grade) -> &'static str {
    match grade {
        Grade::Again => "again",
        Grade::Hard => "hard",
        Grade::Good => "good",
        Grade::Easy => "easy",
    }
}

fn slide(course: &Course, concept: &Concept, label: &str) -> Node {
    let mut children = vec![hint(label)];
    children.push(Node::Text(Text { text: concept.title.clone(), bold: true, size: Some(20), ..Text::default() }));
    children.push(Node::Frame(Frame { children: vec![Node::Typst(concept.slide.clone())], press: Some("edit:slide".into()), ..Frame::default() }));
    if !concept.cites.is_empty() {
        let refs = concept.cites.iter().map(|cite| text(&reference(course, cite), Tone::Muted, true));
        children.push(Node::Frame(Frame { children: refs.collect(), gap: 2, rule: Some(Tone::Border), top: 8, ..Frame::default() }));
    }
    Node::Frame(Frame { children, pad: (24, 16), gap: 12, ..Frame::default() })
}

fn card_node(course: &Course, concept: &Concept, card: &Card, shown: Shown, quote: bool, label: Option<&str>) -> Node {
    let topic = hint(&match label {
        Some(label) => format!("{label} · {}", concept.title),
        None => concept.title.clone(),
    });
    let mut children = vec![topic, question(card)];
    match shown {
        Shown::Question => {}
        Shown::All => {
            children.extend(steps(card, card.steps.len()));
            children.push(Node::Frame(Frame { children: vec![Node::Typst(card.a.clone())], pad: (16, 8), rule: Some(Tone::Border), top: 8, press: Some("edit:a".into()), ..Frame::default() }));
            if !card.points.is_empty() {
                let points: Vec<String> = card.points.iter().map(|point| format!("- {}", point.trim())).collect();
                children.push(Node::Frame(Frame { children: vec![Node::Typst(points.join("\n"))], pad: (16, 4), ..Frame::default() }));
            }
            children.extend(cited(course, card, quote));
        }
    }
    Node::Frame(Frame { children, pad: (24, 16), gap: 12, ..Frame::default() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tau_protocol::Command;

    const DAY_MS: u64 = 86_400_000;

    fn opened(tutor: &mut Tutor) {
        let out = tutor.handle(Event::Opened { saved: None }, 0);
        let presence = out.iter().find_map(|e| match e {
            Effect::Send { to: Peer::Owner, body: Message::Presence(presence) } => Some(presence.clone()),
            _ => None,
        });
        assert_eq!(presence.and_then(|presence| presence.shortcut).map(|shortcut| shortcut.keys), Some("cmd-l".into()));
        tutor.handle(Event::Clock { utc: 20_000 * DAY_MS + 12 * 3_600_000, offset: 60 }, 0);
    }

    fn with_course(tutor: &mut Tutor) -> Vec<Effect> {
        tutor.handle(Event::Recalled(Some("/c".into())), 0);
        let mut out = tutor.handle(Event::Files { path: "/c".into(), files: Ok(vec!["groups/".into(), "notes.txt".into()]) }, 0);
        let read = |path: &str, text: &str| Event::Read { path: path.into(), text: Ok(text.into()) };
        let missing = |path: &str| Event::Read { path: path.into(), text: Err("no such file".into()) };
        out.extend(tutor.handle(read("/c/groups/course.json", r#"{"title":"Groups","concepts":["group","order"]}"#), 0));
        out.extend(tutor.handle(read("/c/groups/sources.json", r#"{"df":{"title":"Abstract Algebra","authors":["Dummit","Foote"],"year":2004}}"#), 0));
        out.extend(tutor.handle(missing("/c/groups/reviews.jsonl"), 0));
        out.extend(tutor.handle(missing("/c/groups/answers.jsonl"), 0));
        let cite = r#"{"source":"df","at":"p. 16","quote":"A group is an ordered pair"}"#;
        out.extend(tutor.handle(read("/c/groups/group.json", &format!(r#"{{"title":"Group","cites":[{cite}],"cards":[{{"id":"def","q":"What is a group?","a":"A set with an associative operation, identity and inverses.","cite":{cite}}}]}}"#)), 0));
        out.extend(tutor.handle(read("/c/groups/group.typ", "A *group* is a set with an operation."), 0));
        out.extend(tutor.handle(read("/c/groups/order.json", r#"{"title":"Order","cites":[],"cards":[{"id":"o","q":"Order?","a":"Its size.","cite":null}]}"#), 0));
        out.extend(tutor.handle(read("/c/groups/order.typ", "The *order* of a group."), 0));
        out
    }

    #[test]
    fn courses_are_read_from_the_folder_remembered() {
        let mut tutor = Tutor::default();
        opened(&mut tutor);
        let out = tutor.handle(Event::Recalled(Some("/c".into())), 0);
        assert!(out.contains(&Effect::List("/c".into())) && out.contains(&Effect::Watch("/c".into())));
        let mut tutor = Tutor::default();
        opened(&mut tutor);
        let out = with_course(&mut tutor);
        assert!(out.contains(&Effect::Read("/c/groups/group.typ".into())));
        assert!(!out.iter().any(|e| matches!(e, Effect::Read(p) if p.contains("notes"))));
        assert_eq!(tutor.courses.len(), 1);
        let course = &tutor.courses[0];
        assert_eq!(course.concepts.len(), 2);
        assert!(course.problems.contains(&"order's slide cites nothing".to_string()), "{:?}", course.problems);
        assert_eq!(reference(course, &course.concepts[0].cites[0]), "Dummit, Foote, Abstract Algebra (2004), p. 16");
    }

    #[test]
    fn a_concept_or_a_course_is_removed_once_confirmed_and_its_files_are_kept() {
        let mut tutor = Tutor::default();
        opened(&mut tutor);
        with_course(&mut tutor);
        let key = |tutor: &mut Tutor, key| tutor.handle(Event::Key { field: None, key }, 1000);
        key(&mut tutor, Key::Down);
        key(&mut tutor, Key::Char(' '));
        assert_eq!(tutor.study.as_ref().unwrap().current, Some(Item::Slide("/c/groups".into(), "group".into())));
        assert!(key(&mut tutor, Key::Char('x')).iter().all(|e| !matches!(e, Effect::Write { .. })), "not before it's confirmed");
        assert!(key(&mut tutor, Key::Escape).iter().all(|e| !matches!(e, Effect::Write { .. })));
        assert!(tutor.removing.is_none() && tutor.study.is_some(), "Esc keeps it, and stays");
        key(&mut tutor, Key::Char('x'));
        let out = key(&mut tutor, Key::Char('x'));
        let written = out.iter().find_map(|e| match e {
            Effect::Write { path, text } => Some((path.clone(), text.clone())),
            _ => None,
        });
        let (path, text) = written.expect("course.json is written");
        assert_eq!(path, "/c/groups/course.json");
        let outline: Outline = serde_json::from_str(&text).unwrap();
        assert_eq!((outline.title.as_str(), outline.concepts.clone()), ("Groups", vec!["order".to_string()]));
        assert_eq!(tutor.study.as_ref().unwrap().current, Some(Item::Slide("/c/groups".into(), "order".into())), "on to what's left");
        key(&mut tutor, Key::Escape);
        tutor.picked = 1;
        key(&mut tutor, Key::Char('x'));
        let out = key(&mut tutor, Key::Enter);
        let text = out.iter().find_map(|e| match e {
            Effect::Write { text, .. } => Some(text.clone()),
            _ => None,
        });
        let outline: Outline = serde_json::from_str(&text.expect("course.json is written")).unwrap();
        assert!(outline.removed && outline.concepts == ["order"]);
        assert!(tutor.courses.is_empty());
    }

    #[test]
    fn courses_are_kept_with_tau_till_another_folder_is_picked() {
        let mut tutor = Tutor::default();
        opened(&mut tutor);
        assert!(tutor.handle(Event::Recalled(None), 0).contains(&Effect::List("~/.tau/tutor".into())));
        tutor.handle(Event::Files { path: "~/.tau/tutor".into(), files: Err("No such file or directory".into()) }, 0);
        assert!(tutor.failed.is_none() && tutor.courses.is_empty() && !tutor.loading);
        assert_eq!(tutor.handle(Event::Pressed("pick".into()), 0)[0], Effect::Pick(Pick::Folder));
        assert_eq!(tutor.handle(Event::Message { from: Peer::Owner, body: Message::Do("pick".into()) }, 0)[0], Effect::Pick(Pick::Folder));
        let out = tutor.handle(Event::Picked(Some("/c".into())), 0);
        assert!(out.contains(&Effect::Remember("/c".into())) && out.contains(&Effect::List("/c".into())));
    }

    #[test]
    fn a_new_concept_is_its_slide_then_its_cards_and_reviews_are_written() {
        let mut tutor = Tutor::default();
        opened(&mut tutor);
        with_course(&mut tutor);
        let key = |tutor: &mut Tutor, key| tutor.handle(Event::Key { field: None, key }, 1000);
        tutor.handle(Event::Key { field: None, key: Key::Down }, 1000);
        key(&mut tutor, Key::Char(' '));
        assert_eq!(tutor.study.as_ref().unwrap().current, Some(Item::Slide("/c/groups".into(), "group".into())));
        key(&mut tutor, Key::Char(' '));
        assert_eq!(tutor.study.as_ref().unwrap().current, Some(Item::Card("/c/groups".into(), "group/def".into())));
        assert!(key(&mut tutor, Key::Char('3')).iter().all(|e| !matches!(e, Effect::Write { .. })), "not before it's shown");
        key(&mut tutor, Key::Char(' '));
        let out = key(&mut tutor, Key::Char('1'));
        let written = out.iter().find_map(|e| match e {
            Effect::Write { path, text } => Some((path.clone(), text.clone())),
            _ => None,
        });
        let (path, text) = written.expect("the review is written");
        assert_eq!(path, "/c/groups/reviews.jsonl");
        assert!(text.contains(r#""card":"group/def""#) && text.contains(r#""grade":1"#));
        assert_eq!(tutor.study.as_ref().unwrap().current, Some(Item::Card("/c/groups".into(), "group/def".into())), "failed, it comes back");
        key(&mut tutor, Key::Char(' '));
        key(&mut tutor, Key::Char(' '));
        assert_eq!(tutor.study.as_ref().unwrap().current, Some(Item::Slide("/c/groups".into(), "order".into())), "then the next concept");
        let study = |tutor: &Tutor| (tutor.study.as_ref().unwrap().back, tutor.study.as_ref().unwrap().history.len());
        assert_eq!(study(&tutor), (0, 3), "the slide, the card failed, and good");
        assert!(key(&mut tutor, Key::Down).contains(&Effect::Scroll(tau_protocol::Scroll::Down)), "↓ scrolls");
        key(&mut tutor, Key::Left);
        key(&mut tutor, Key::Left);
        assert_eq!(study(&tutor).0, 2);
        assert!(key(&mut tutor, Key::Char('1')).iter().all(|e| !matches!(e, Effect::Write { .. })), "looking back, nothing's graded");
        key(&mut tutor, Key::Right);
        assert_eq!(study(&tutor).0, 1);
        key(&mut tutor, Key::Escape);
        assert_eq!(study(&tutor).0, 0, "Esc comes back to now");
        assert_eq!(tutor.study.as_ref().unwrap().current, Some(Item::Slide("/c/groups".into(), "order".into())));
        for _ in 0..9 {
            key(&mut tutor, Key::Left);
        }
        assert_eq!(study(&tutor).0, 3, "as far back as the session goes");
        key(&mut tutor, Key::Escape);
        key(&mut tutor, Key::Right);
        assert_eq!(tutor.study.as_ref().unwrap().current, Some(Item::Card("/c/groups".into(), "order/o".into())));
        key(&mut tutor, Key::Escape);
        assert!(tutor.study.is_none());
    }

    #[test]
    fn after_the_new_concepts_of_the_day_it_is_done_till_asked_for_more() {
        let mut tutor = Tutor::default();
        opened(&mut tutor);
        with_course(&mut tutor);
        let course = &mut tutor.courses[0];
        let at = 20_000 * 86_400_000 + 11 * 3_600_000;
        for (n, concept) in ["a", "b", "c"].iter().enumerate() {
            course.concepts.push(Concept { id: concept.to_string(), title: concept.to_string(), cards: vec![Card { id: "x".into(), ..Card::default() }], ..Concept::default() });
            course.review(format!("{concept}/x"), at + n as i64, Grade::Good, 60);
        }
        tutor.handle(Event::Pressed("course:0".into()), 1000);
        assert_eq!(tutor.study.as_ref().unwrap().current, None);
        tutor.handle(Event::Key { field: None, key: Key::Char('n') }, 1000);
        assert_eq!(tutor.study.as_ref().unwrap().current, Some(Item::Slide("/c/groups".into(), "group".into())));
    }

    #[test]
    fn review_is_of_every_course_from_the_day_after_a_card_is_learned() {
        let mut tutor = Tutor::default();
        opened(&mut tutor);
        with_course(&mut tutor);
        let mut other = tutor.courses[0].clone();
        other.folder = "/c/other".into();
        tutor.courses.push(other);
        let day = 86_400_000;
        for course in &mut tutor.courses {
            course.review("group/def".into(), (20_000 * day + 11 * 3_600_000) as i64, Grade::Good, 60);
        }
        tutor.handle(Event::Pressed("review".into()), 1000);
        assert_eq!(tutor.study.as_ref().unwrap().current, None, "learned today: nothing to review");
        tutor.handle(Event::Key { field: None, key: Key::Escape }, 1000);
        let later = 5 * day;
        let out = tutor.handle(Event::Key { field: None, key: Key::Char('r') }, later);
        let notice = out.iter().find_map(|e| match e {
            Effect::Send { to: Peer::Owner, body: Message::Presence(presence) } => presence.notice.clone(),
            _ => None,
        });
        assert_eq!(notice.as_deref(), Some("2 cards due"), "tau's told, to show it from anywhere");
        let study = tutor.study.as_ref().unwrap();
        let mut shown: Vec<Item> = study.current.iter().cloned().chain(study.queue.iter().cloned()).collect();
        shown.sort_by_key(|item| format!("{item:?}"));
        assert_eq!(shown, [Item::Card("/c/groups".into(), "group/def".into()), Item::Card("/c/other".into(), "group/def".into())]);
        tutor.handle(Event::Key { field: None, key: Key::Escape }, later);
        tutor.handle(Event::Pressed("course:0".into()), later);
        assert!(matches!(&tutor.study.as_ref().unwrap().current, Some(Item::Slide(_, id)) if id == "order"), "a course only brings what's new");
    }

    #[test]
    fn a_card_is_edited_in_place_and_saved_as_it_is_typed() {
        let mut tutor = Tutor::default();
        opened(&mut tutor);
        with_course(&mut tutor);
        tutor.handle(Event::Pressed("course:0".into()), 1000);
        tutor.handle(Event::Key { field: None, key: Key::Char(' ') }, 1000);
        tutor.handle(Event::Pressed("reveal".into()), 1000);
        let out = tutor.handle(Event::Pressed("edit:a".into()), 1000);
        assert!(out.contains(&Effect::FocusField("a".into())), "the cursor is where it was clicked");
        tutor.handle(Event::Keystroke { field: "a".into(), keystroke: "escape".into() }, 1000);
        let out = tutor.handle(Event::Pressed("edit:q".into()), 1000);
        let at = |e: &Effect| out.iter().position(|o| o == e);
        let laid = out.iter().position(|e| matches!(e, Effect::Layout(Node::Column(c)) if c.iter().any(|n| matches!(n, Node::Editor(_)))));
        let set = at(&Effect::SetField { id: "q".into(), text: "What is a group?".into() });
        assert!(laid.is_some() && set.is_some() && laid < set, "the editors are there before they're filled: {out:?}");
        assert!(out.contains(&Effect::FocusField("q".into())));
        let out = tutor.handle(Event::Edited { field: "q".into(), from: 15, to: 15, text: ", in short".into() }, 1100);
        assert!(out.iter().any(|e| matches!(e, Effect::Check { .. })), "{out:?}");
        assert!(!out.iter().any(|e| matches!(e, Effect::Write { .. })), "not at once");
        let out = tutor.handle(Event::Woke("save:1".into()), 1600);
        let written = out.iter().find_map(|e| match e {
            Effect::Write { path, text } => Some((path.clone(), text.clone())),
            _ => None,
        });
        let (path, text) = written.expect("saved once typing pauses");
        assert_eq!(path, "/c/groups/group.json");
        assert!(text.contains("What is a group, in short?") && text.contains(r#""id": "def""#), "{text}");
        tutor.handle(Event::Keystroke { field: "q".into(), keystroke: "escape".into() }, 1700);
        assert!(tutor.editing.is_none());
        assert_eq!(tutor.courses[0].card("group/def").unwrap().1.q, "What is a group, in short?");
    }

    #[test]
    fn courses_changed_in_chat_are_reread_and_reviews_made_meanwhile_kept() {
        let mut tutor = Tutor::default();
        opened(&mut tutor);
        with_course(&mut tutor);
        tutor.handle(Event::Pressed("course:0".into()), 1000);
        for key in [' ', ' ', '3'] {
            tutor.handle(Event::Key { field: None, key: Key::Char(key) }, 1000);
        }
        assert_eq!(tutor.courses[0].reviews.len(), 1);
        let out = tutor.handle(Event::Changed("/c".into()), 4000);
        assert!(out.contains(&Effect::List("/c".into())), "reread as soon as it changes");
        assert!(!tutor.handle(Event::Changed("/c".into()), 4000).contains(&Effect::List("/c".into())), "but not again while it's being read");
        tutor.handle(Event::Files { path: "/c".into(), files: Ok(vec!["groups/".into()]) }, 4000);
        let read = |path: &str, text: &str| Event::Read { path: path.into(), text: Ok(text.into()) };
        tutor.handle(read("/c/groups/course.json", r#"{"title":"Groups","concepts":["group"]}"#), 4000);
        let out = tutor.handle(read("/c/groups/sources.json", r#"{"df":{"title":"Abstract Algebra","file":"sources/df.txt"}}"#), 4000);
        assert!(out.contains(&Effect::Read("/c/groups/sources/df.txt".into())));
        tutor.handle(Event::Read { path: "/c/groups/reviews.jsonl".into(), text: Err("not yet written".into()) }, 4000);
        tutor.handle(Event::Read { path: "/c/groups/answers.jsonl".into(), text: Err("not yet written".into()) }, 4000);
        let cite = r#"{"source":"df","at":"p. 16","quote":"A group is an ordered pair"}"#;
        tutor.handle(read("/c/groups/group.json", &format!(r#"{{"title":"Group","cites":[{cite}],"cards":[{{"id":"def","q":"What is a group, really?","a":"A set with an operation.","cite":{cite}}}]}}"#)), 4000);
        tutor.handle(read("/c/groups/group.typ", "A *group*."), 4000);
        tutor.handle(read("/c/groups/sources/df.txt", "A group is an ORDERED  pair (G, ⋆)."), 4000);
        let course = &tutor.courses[0];
        assert_eq!(course.concepts.len(), 1);
        assert_eq!(course.card("group/def").unwrap().1.q, "What is a group, really?");
        assert_eq!(course.reviews.len(), 1, "a review not yet on disk isn't lost");
        assert!(course.problems.is_empty(), "{:?}", course.problems);
        tutor.handle(Event::Changed("/c".into()), 8000);
        tutor.handle(Event::Files { path: "/c".into(), files: Ok(vec!["groups/".into()]) }, 8000);
        tutor.handle(read("/c/groups/course.json", r#"{"title":"Groups","concepts":["group"]}"#), 8000);
        let out = tutor.handle(read("/c/groups/sources.json", r#"{"df":{"title":"Abstract Algebra","file":"sources/df.txt"}}"#), 8000);
        assert!(!out.contains(&Effect::Read("/c/groups/sources/df.txt".into())), "sources are read once");
        tutor.handle(read("/c/groups/reviews.jsonl", ""), 8000);
        tutor.handle(read("/c/groups/answers.jsonl", ""), 8000);
        let unquoted = r#"{"source":"df","at":"p. 16","quote":"A ring is"}"#;
        tutor.handle(read("/c/groups/group.json", &format!(r#"{{"title":"Group","cites":[{cite}],"cards":[{{"id":"def","q":"Q","a":"A","cite":{unquoted}}}]}}"#)), 8000);
        tutor.handle(read("/c/groups/group.typ", "A *group*."), 8000);
        assert_eq!(tutor.courses[0].problems, ["card group/def quotes what isn't in df"]);
    }

    fn with_exercises(tutor: &mut Tutor) {
        with_course(tutor);
        let problem = Card { id: "p".into(), kind: Kind::Problem, q: "Order of $ZZ_6$?".into(), steps: vec!["List it.".into(), "Count.".into()], a: "$6$".into(), ..Card::default() };
        let write = Card { id: "w".into(), kind: Kind::Write, q: "Why is the identity unique?".into(), a: "$e = e e' = e'$".into(), points: vec!["uses both identities".into()], ..Card::default() };
        tutor.courses[0].concepts[0].cards = vec![problem, write];
    }

    fn current(tutor: &Tutor) -> Option<String> {
        match &tutor.study.as_ref()?.current {
            Some(Item::Card(_, key)) => Some(key.clone()),
            _ => None,
        }
    }

    #[test]
    fn a_problem_is_worked_in_writing_its_steps_shown_as_hints_the_grader_told() {
        let mut tutor = Tutor::default();
        opened(&mut tutor);
        with_exercises(&mut tutor);
        tutor.handle(Event::Pressed("course:0".into()), 1000);
        tutor.handle(Event::Key { field: None, key: Key::Char(' ') }, 1000);
        assert_eq!(current(&tutor).as_deref(), Some("group/p"));
        assert_eq!(tutor.study.as_ref().unwrap().answering, Answering::Writing, "the first time, it's the problem as written");
        let step = |tutor: &mut Tutor| tutor.handle(Event::Keystroke { field: "answer".into(), keystroke: "cmd-.".into() }, 1000);
        for _ in 0..3 {
            step(&mut tutor);
        }
        assert_eq!(tutor.study.as_ref().unwrap().step, 2, "both steps, and no more");
        tutor.handle(Event::Edited { field: "answer".into(), from: 0, to: 0, text: "Six.".into() }, 1000);
        let out = tutor.handle(Event::Keystroke { field: "answer".into(), keystroke: "cmd-enter".into() }, 1000);
        let asked = out.iter().find_map(|e| match e {
            Effect::Agent(GRADER, Command::Run(prompt)) => Some(prompt.clone()),
            _ => None,
        });
        assert!(asked.expect("checked").contains("looked at 2 of the 2 reference steps"));
        tutor.handle(Event::Key { field: None, key: Key::Escape }, 1000);
        tutor.handle(Event::Pressed("course:0".into()), 1000);
        tutor.handle(Event::Key { field: None, key: Key::Char(' ') }, 1000);
        tutor.handle(Event::Pressed("reveal".into()), 1000);
        assert!(tutor.study.as_ref().unwrap().revealed, "or the answer, given up on");
        let out = tutor.handle(Event::Key { field: None, key: Key::Char('2') }, 1000);
        assert!(out.iter().any(|e| matches!(e, Effect::Write { path, .. } if path.ends_with("reviews.jsonl"))));
    }

    #[test]
    fn an_exercise_seen_before_comes_back_as_written() {
        let mut tutor = Tutor::default();
        opened(&mut tutor);
        with_exercises(&mut tutor);
        let day = 86_400_000;
        let at = (20_000 * day + 11 * 3_600_000) as i64;
        tutor.courses[0].review("group/p".into(), at, Grade::Good, 60);
        tutor.courses[0].review("group/w".into(), at, Grade::Good, 60);
        let later = 30 * day;
        let out = tutor.handle(Event::Pressed("review".into()), later);
        assert!(!out.iter().any(|e| matches!(e, Effect::Agent(VARIER, _))), "nothing's rewritten");
        assert_eq!(tutor.study.as_ref().unwrap().answering, Answering::Writing);
        let (_, _, card, _) = tutor.current_card().unwrap();
        assert_eq!(tutor.exercise().unwrap().q, card.q);
    }

    #[test]
    fn a_written_answer_is_checked_by_the_grader_which_suggests_a_grade() {
        let mut tutor = Tutor::default();
        opened(&mut tutor);
        with_exercises(&mut tutor);
        tutor.courses[0].concepts[0].cards.remove(0);
        tutor.handle(Event::Pressed("course:0".into()), 1000);
        let out = tutor.handle(Event::Key { field: None, key: Key::Char(' ') }, 1000);
        assert_eq!(current(&tutor).as_deref(), Some("group/w"));
        let laid = out.iter().position(|e| matches!(e, Effect::Layout(Node::Column(c)) if c.iter().any(|n| matches!(n, Node::Editor(e) if e.id == "answer"))));
        let focused = out.iter().position(|e| *e == Effect::FocusField("answer".into()));
        assert!(laid.is_some() && focused.is_some() && laid < focused, "an editor to write in, typing in it: {out:?}");
        let out = tutor.handle(Event::Keystroke { field: "answer".into(), keystroke: "cmd-enter".into() }, 1000);
        assert!(!out.iter().any(|e| matches!(e, Effect::Agent(GRADER, Command::Run(_)))), "nothing written, nothing checked");
        tutor.handle(Event::Edited { field: "answer".into(), from: 0, to: 0, text: "Two identities are equal.".into() }, 1000);
        assert_eq!(tutor.drafts.get("group/w").map(String::as_str), Some("Two identities are equal."), "a draft is kept");
        let out = tutor.handle(Event::Keystroke { field: "answer".into(), keystroke: "cmd-enter".into() }, 1000);
        let asked = out.iter().find_map(|e| match e {
            Effect::Agent(GRADER, Command::Run(prompt)) => Some(prompt.clone()),
            _ => None,
        });
        let asked = asked.expect("it's sent to be checked");
        assert!(asked.contains("A *group* is a set") && asked.contains("uses both identities") && asked.contains("Two identities are equal."), "{asked}");
        assert!(out.contains(&Effect::Agent(GRADER, Command::Clear)), "each exercise checked afresh");
        assert!(out.iter().any(|e| matches!(e, Effect::Layout(Node::Column(c)) if !c.iter().any(|n| matches!(n, Node::Editor(_))))), "the editor's gone while it's checked");
        assert!(tutor.handle(Event::Key { field: None, key: Key::Char(' ') }, 1000).iter().all(|e| !matches!(e, Effect::Write { .. })), "no grading while checking");
        let heard = |tutor: &mut Tutor, heard| tutor.handle(Event::Agent(GRADER, heard), 2000);
        heard(&mut tutor, tau_protocol::Heard::Text("VERDICT: Half right.\nYou don't say *why*.\n".into()));
        assert!(matches!(&tutor.study.as_ref().unwrap().answering, Answering::Checking(said) if said.contains("Half right")));
        heard(&mut tutor, tau_protocol::Heard::Text("GRADE: 2".into()));
        let out = heard(&mut tutor, tau_protocol::Heard::Done { left: vec![] });
        let attempts = out.iter().find_map(|e| match e {
            Effect::Write { path, text } if path.ends_with("answers.jsonl") => Some(text.clone()),
            _ => None,
        });
        assert!(attempts.expect("what was written is kept").contains("Two identities are equal."));
        let study = tutor.study.as_ref().unwrap();
        assert!(matches!(&study.answering, Answering::Checked(v) if v.grade == Some(Grade::Hard)) && study.revealed);
        tutor.handle(Event::Key { field: None, key: Key::Char('t') }, 3000);
        assert_eq!(tutor.study.as_ref().unwrap().answering, Answering::Writing, "t revises");
        assert_eq!(tutor.answer.as_ref().unwrap().text("answer"), "Two identities are equal.");
        tutor.handle(Event::Edited { field: "answer".into(), from: 25, to: 25, text: " Since e = ee' = e'.".into() }, 3000);
        let out = tutor.handle(Event::Pressed("check".into()), 3000);
        assert!(!out.contains(&Effect::Agent(GRADER, Command::Clear)), "a revision goes on the conversation");
        assert!(out.iter().any(|e| matches!(e, Effect::Agent(GRADER, Command::Run(p)) if p.contains("revised"))));
        heard(&mut tutor, tau_protocol::Heard::Text("VERDICT: Now complete.\nGRADE: 4".into()));
        heard(&mut tutor, tau_protocol::Heard::Done { left: vec![] });
        let out = tutor.handle(Event::Key { field: None, key: Key::Char(' ') }, 4000);
        let reviews = out.iter().find_map(|e| match e {
            Effect::Write { path, text } if path.ends_with("reviews.jsonl") => Some(text.clone()),
            _ => None,
        });
        assert!(reviews.expect("Space takes the grade suggested").contains(r#""grade":4"#));
        assert!(tutor.drafts.is_empty());
    }

    #[test]
    fn leaving_while_it_is_checked_stops_the_grader_and_keeps_the_draft() {
        let mut tutor = Tutor::default();
        opened(&mut tutor);
        with_exercises(&mut tutor);
        tutor.courses[0].concepts[0].cards.remove(0);
        tutor.handle(Event::Pressed("course:0".into()), 1000);
        tutor.handle(Event::Key { field: None, key: Key::Char(' ') }, 1000);
        tutor.handle(Event::Edited { field: "answer".into(), from: 0, to: 0, text: "Because.".into() }, 1000);
        tutor.handle(Event::Pressed("check".into()), 1000);
        let out = tutor.handle(Event::Key { field: None, key: Key::Escape }, 1000);
        assert!(out.contains(&Effect::Agent(GRADER, Command::Cancel)));
        assert_eq!(tutor.drafts.get("group/w").map(String::as_str), Some("Because."));
        tutor.handle(Event::Agent(GRADER, tau_protocol::Heard::Done { left: vec![] }), 1000);
        tutor.handle(Event::Pressed("course:0".into()), 1000);
        tutor.handle(Event::Key { field: None, key: Key::Char(' ') }, 1000);
        assert_eq!(tutor.answer.as_ref().unwrap().text("answer"), "Because.", "the draft comes back");
    }

    #[test]
    fn without_a_grader_an_answer_is_still_written_and_graded_by_hand() {
        let mut tutor = Tutor::default();
        opened(&mut tutor);
        tutor.handle(Event::Agent(GRADER, tau_protocol::Heard::Error("It hasn't been given your models.".into())), 0);
        with_exercises(&mut tutor);
        tutor.courses[0].concepts[0].cards.remove(0);
        tutor.handle(Event::Pressed("course:0".into()), 1000);
        tutor.handle(Event::Key { field: None, key: Key::Char(' ') }, 1000);
        tutor.handle(Event::Edited { field: "answer".into(), from: 0, to: 0, text: "Because.".into() }, 1000);
        let out = tutor.handle(Event::Pressed("check".into()), 1000);
        assert!(!out.iter().any(|e| matches!(e, Effect::Agent(_, Command::Run(_)))));
        assert!(matches!(tutor.study.as_ref().unwrap().answering, Answering::Failed(_)));
        tutor.handle(Event::Key { field: None, key: Key::Char(' ') }, 1000);
        assert!(tutor.study.as_ref().unwrap().revealed, "Space shows the answer");
        let out = tutor.handle(Event::Key { field: None, key: Key::Char('3') }, 1000);
        assert!(out.iter().any(|e| matches!(e, Effect::Write { path, .. } if path.ends_with("reviews.jsonl"))));
    }

    #[test]
    fn questions_are_asked_in_a_chat_of_its_own_told_what_is_studied() {
        let mut tutor = Tutor::default();
        opened(&mut tutor);
        with_course(&mut tutor);
        tutor.handle(Event::Pressed("course:0".into()), 1000);
        let out = tutor.handle(Event::Key { field: None, key: Key::Char('?') }, 1000);
        assert!(out.contains(&Effect::Start(Target::New("chat".into()))));
        assert!(!tutor.handle(Event::Key { field: None, key: Key::Char('?') }, 1000).iter().any(|e| matches!(e, Effect::Start(_))), "one at a time");
        let out = tutor.handle(Event::Started(9), 1000);
        assert!(out.contains(&Effect::Grant { to: 9, grant: Grant::Models }) && out.contains(&Effect::Present(9)));
        assert!(out.contains(&Effect::Send { to: Peer::Owner, body: Message::Go(Target::Open(9)) }), "shown");
        assert!(out.contains(&Effect::Send { to: Peer::Child(9), body: Message::Do("title Tutor: questions on Groups".into()) }), "named for what's studied");
        let told = |out: &[Effect]| {
            out.iter().find_map(|e| match e {
                Effect::Send { to: Peer::Child(9), body: Message::Context { tag, text, alone: true, .. } } if tag == "tutor" => Some(text.clone()),
                _ => None,
            })
        };
        let said = told(&out).expect("its agent is told what's studied");
        assert!(said.contains("A *group* is a set") && said.contains("/c/groups") && said.contains("reading this slide"), "{said}");
        assert!(told(&tutor.handle(Event::Key { field: None, key: Key::Down }, 1000)).is_none(), "told again only when it changes");
        let said = told(&tutor.handle(Event::Key { field: None, key: Key::Char(' ') }, 1000)).expect("the card, once it's on it");
        assert!(said.contains("What is a group?") && said.contains("don't give it away"), "{said}");
        let out = tutor.handle(Event::Key { field: None, key: Key::Char('?') }, 1000);
        assert!(out.contains(&Effect::Send { to: Peer::Owner, body: Message::Go(Target::Open(9)) }) && !out.iter().any(|e| matches!(e, Effect::Start(_))));
        tutor.handle(Event::Ended(9), 1000);
        assert!(tutor.handle(Event::Pressed("ask".into()), 1000).contains(&Effect::Start(Target::New("chat".into()))), "closed, it's started anew");
    }
}
