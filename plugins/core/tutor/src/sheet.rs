//! The sheet: what's studied, one thing at a time, and what's written on it.

use std::collections::{BTreeSet, VecDeque};

use tau_protocol::{Cmd, Color, Look, Mark, Style};

use crate::course::{Attempt, Card, Concept, Kind, Review, card_key, grade_of};
use crate::fsrs::Grade;
use crate::grader::{self, Job, Reply, Verdict};
use crate::{SHEET, Tutor, complete, look, page};

/// What's studied: a concept's slide, or a card, in a course's folder.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Slide(String, String),
    Card(String, String),
    Feedback(i64),
}

/// An answer marked in the background: what the grader made of it, or why it couldn't.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Returned {
    #[serde(default)]
    pub at: i64,
    pub folder: String,
    pub key: String,
    pub card: Option<Card>,
    pub answer: String,
    pub marked: Result<Verdict, String>,
}

#[derive(Debug, Default)]
pub struct Sheet {
    /// What's studied: what's new in a course, or (none) what's due in every one.
    pub course: Option<String>,
    pub queue: VecDeque<Item>,
    pub current: Option<Item>,
    /// The answer side's shown: with no grader, to grade by hand.
    pub turned: bool,
    pub done: usize,
    /// Another concept was asked for, past the day's.
    pub more: bool,
    /// A slide read before, gone back to: its concept, in the course of what's in front.
    pub book: Option<String>,
    /// The question on the card in front: as written, or as written for this review.
    pub asking: Option<Card>,
    pub browsing: bool,
    pub scope: Option<String>,
    pub practised: bool,
    pub all: bool,
    /// The cards on the pile because they're due: one no longer due when it comes up, counted
    /// meanwhile by an answer that used it, is passed over.
    pub reviewing: BTreeSet<(String, String)>,
}

/// How long after it's handed in an answer comes back marked, at the soonest, while there's
/// more to study: reading it then is a second look, spaced from the first.
pub const RETURN_AFTER: i64 = 10 * 60_000;

/// What a character is, for moving by words as Helix does: a word is a run of one kind.
#[derive(PartialEq)]
enum Class {
    Space,
    Word,
    Mark,
}

fn class(c: char) -> Class {
    match c {
        c if c.is_whitespace() => Class::Space,
        c if c.is_alphanumeric() || c == '_' => Class::Word,
        _ => Class::Mark,
    }
}

/// The start of the next word after `at` (ctrl-w).
pub(crate) fn next_word(text: &str, at: usize) -> usize {
    let mut chars = text[at..].char_indices().map(|(ix, c)| (at + ix, c)).peekable();
    let Some(&(_, first)) = chars.peek() else { return at };
    let kind = class(first);
    while chars.next_if(|&(_, c)| class(c) == kind && kind != Class::Space).is_some() {}
    while chars.next_if(|&(_, c)| class(c) == Class::Space).is_some() {}
    chars.peek().map_or(text.len(), |&(ix, _)| ix)
}

/// The start of this word, or of the one before if it's at a start already (ctrl-b).
pub(crate) fn previous_word(text: &str, at: usize) -> usize {
    let mut chars = text[..at].char_indices().rev().peekable();
    while chars.next_if(|&(_, c)| class(c) == Class::Space).is_some() {}
    let Some(&(_, last)) = chars.peek() else { return 0 };
    let kind = class(last);
    let mut start = at;
    while let Some((ix, _)) = chars.next_if(|&(_, c)| class(c) == kind) {
        start = ix;
    }
    start
}

/// The end of this word, or of the next if it's at an end already (ctrl-e).
pub(crate) fn word_end(text: &str, at: usize) -> usize {
    let mut chars = text[at..].char_indices().map(|(ix, c)| (at + ix, c)).peekable();
    while chars.next_if(|&(_, c)| class(c) == Class::Space).is_some() {}
    let Some(&(_, first)) = chars.peek() else { return text.len() };
    let kind = class(first);
    while chars.next_if(|&(_, c)| class(c) == kind).is_some() {}
    chars.peek().map_or(text.len(), |&(ix, _)| ix)
}

/// Where `at` is once `from..to` is `len` long.
fn moved(at: usize, from: usize, to: usize, len: usize) -> usize {
    if at <= from {
        at
    } else if at >= to {
        at + len - (to - from)
    } else {
        from + len
    }
}

impl Tutor {
    /// What's in front: its course's folder, and its concept.
    fn place(&self) -> Option<(&str, &str)> {
        match self.sheet.as_ref()?.current.as_ref()? {
            Item::Slide(folder, id) => Some((folder, id)),
            Item::Card(folder, key) => Some((folder, key.split_once('/').map_or(key.as_str(), |(concept, _)| concept))),
            Item::Feedback(_) => None,
        }
    }

    /// The concept shown: what's in front's, or the one gone back to.
    pub(crate) fn concept(&self) -> Option<(&crate::course::Course, &Concept)> {
        let (folder, id) = self.place()?;
        let id = self.sheet.as_ref()?.book.as_deref().unwrap_or(id);
        let course = self.course(folder)?;
        Some((course, course.concept(id)?.1))
    }

    /// The slides read in the course of what's in front, in its order, each by its first
    /// concept: each slide with a concept begun, and the one being learned.
    pub(crate) fn shelf(&self) -> Vec<&Concept> {
        let Some((folder, id)) = self.place() else { return vec![] };
        let Some(course) = self.course(folder) else { return vec![] };
        let Some((_, here)) = course.concept(id) else { return vec![] };
        let read: BTreeSet<&str> = course.concepts.iter().filter(|concept| concept.lesson == here.lesson || course.seen(concept)).map(|concept| concept.lesson.as_str()).collect();
        let mut shelf: Vec<&Concept> = vec![];
        for concept in course.concepts.iter().filter(|concept| read.contains(concept.lesson.as_str())) {
            if shelf.last().is_none_or(|last| last.lesson != concept.lesson) {
                shelf.push(concept);
            }
        }
        shelf
    }

    /// Where the slide shown is on the shelf, and how many there are.
    pub(crate) fn shelved(&self) -> Option<(usize, usize)> {
        let (_, concept) = self.concept()?;
        let shelf = self.shelf();
        Some((shelf.iter().position(|c| c.lesson == concept.lesson)?, shelf.len()))
    }

    /// Paging through the slides read, `by` on: from a card, back is its own concept's slide;
    /// past the last, back to what's in front.
    pub(crate) fn page(&mut self, by: isize, out: &mut Vec<Cmd>) {
        let Some((at, len)) = self.shelved() else { return };
        let Some((_, id)) = self.place() else { return };
        let id = id.to_string();
        let on_card = matches!(self.sheet.as_ref().and_then(|sheet| sheet.current.as_ref()), Some(Item::Card(..)));
        let reading = self.sheet.as_ref().is_some_and(|sheet| sheet.book.is_some());
        if on_card && !reading && by > 0 {
            return;
        }
        if on_card && !reading && by < 0 {
            if let Some(sheet) = &mut self.sheet {
                sheet.book = Some(id);
            }
            out.push(Cmd::Scroll(tau_protocol::Scroll::Up));
            return;
        }
        let to = at as isize + by;
        if to < 0 {
            return;
        }
        if to as usize >= len {
            if reading {
                self.close(out);
            }
            return;
        }
        let target = self.shelf()[to as usize].id.clone();
        let lesson = |id: &str| self.place().and_then(|(folder, _)| self.course(folder)).and_then(|course| Some(course.concept(id)?.1.lesson.clone()));
        let browsing = self.sheet.as_ref().is_some_and(|sheet| sheet.browsing);
        if !on_card && !browsing && lesson(&target) == lesson(&id) {
            return self.close(out);
        }
        if let Some(sheet) = &mut self.sheet {
            sheet.book = Some(target);
        }
        out.push(Cmd::Scroll(tau_protocol::Scroll::Up));
    }

    /// Back from the slides read to what's in front, as it was left.
    pub(crate) fn browse(&mut self, folder: String, id: String, out: &mut Vec<Cmd>) {
        if self.course(&folder).and_then(|course| course.concept(&id)).is_none() {
            return;
        }
        self.sheet = Some(Sheet { course: Some(folder.clone()), current: Some(Item::Slide(folder, id.clone())), book: Some(id), browsing: true, ..Sheet::default() });
        out.push(Cmd::Scroll(tau_protocol::Scroll::Up));
    }

    pub(crate) fn close(&mut self, out: &mut Vec<Cmd>) {
        if self.sheet.as_ref().is_some_and(|sheet| sheet.browsing) {
            self.sheet = None;
            out.push(Cmd::Scroll(tau_protocol::Scroll::Up));
            return;
        }
        let Some(sheet) = &mut self.sheet else { return };
        if sheet.book.take().is_none() {
            return;
        }
        out.push(Cmd::Scroll(tau_protocol::Scroll::Up));
        if matches!(sheet.current, Some(Item::Card(..))) {
            let (from, to) = self.selected;
            out.extend([
                Cmd::SetField { id: SHEET.into(), text: self.text.clone() },
                Cmd::Select { id: SHEET.into(), from, to },
                Cmd::FocusField(SHEET.into()),
            ]);
            self.marked.clear();
            self.mark(out);
        }
    }

    pub(crate) fn card(&self) -> Option<(&crate::course::Course, &Concept, &Card)> {
        let sheet = self.sheet.as_ref()?;
        let Item::Card(folder, key) = sheet.current.as_ref()? else { return None };
        let course = self.course(folder)?;
        let (concept, card) = course.card(key)?;
        Some((course, concept, sheet.asking.as_ref().unwrap_or(card)))
    }

    pub(crate) fn kind(&self) -> Option<Kind> {
        self.card().map(|(.., card)| card.kind)
    }

    /// It's graded by hand now: there's no grader, and the card's turned over.
    pub(crate) fn grading(&self) -> bool {
        !self.able && self.card().is_some() && self.sheet.as_ref().is_some_and(|sheet| sheet.turned)
    }

    /// The concepts with an answer still being marked, by course: they aren't asked again till
    /// it's marked.
    pub(crate) fn marking(&self) -> BTreeSet<(String, String)> {
        self.grader.jobs().iter().map(|job| (job.folder.clone(), job.key.split_once('/').map_or(job.key.as_str(), |(concept, _)| concept).to_string())).collect()
    }

    pub(crate) fn desk(&mut self, out: &mut Vec<Cmd>) {
        self.sheet = None;
        out.push(Cmd::Scroll(tau_protocol::Scroll::Up));
    }

    pub(crate) fn study(&mut self, prefer: Option<String>, first: Vec<Item>, more: bool, out: &mut Vec<Cmd>) {
        let mut queue = self.unread();
        queue.extend(first);
        self.sheet = Some(Sheet { course: prefer, more, queue: queue.into(), ..Sheet::default() });
        if self.sheet.as_ref().is_some_and(|sheet| sheet.queue.is_empty()) {
            self.refill();
        }
        self.step(out);
    }

    pub(crate) fn study_in(&mut self, scope: Option<String>, out: &mut Vec<Cmd>) {
        let unread: Vec<Item> = self.unread().into_iter().filter(|item| self.in_scope(item, scope.as_deref())).collect();
        self.sheet = Some(Sheet { scope, queue: unread.into(), ..Sheet::default() });
        if self.sheet.as_ref().is_some_and(|sheet| sheet.queue.is_empty()) {
            self.refill();
        }
        self.step(out);
    }

    pub(crate) fn unread(&self) -> Vec<Item> {
        let read = self.read.unwrap_or(i64::MAX);
        let mut ats: Vec<i64> = self
            .courses
            .iter()
            .flat_map(|course| course.attempts.iter())
            .filter(|attempt| attempt.at > read && !self.seen.contains(&attempt.at) && !attempt.feedback.trim().is_empty())
            .map(|attempt| attempt.at)
            .chain(self.returned.iter().filter(|returned| returned.marked.is_err()).map(|returned| returned.at))
            .collect();
        ats.sort();
        ats.dedup();
        ats.into_iter().map(Item::Feedback).collect()
    }

    pub(crate) fn feedback(&self, at: i64) -> Option<Returned> {
        if let Some(returned) = self.returned.iter().find(|returned| returned.at == at) {
            return Some(returned.clone());
        }
        self.courses.iter().find_map(|course| {
            let attempt = course.attempts.iter().find(|attempt| attempt.at == at)?;
            let (_, card) = course.card(&attempt.card)?;
            let varied = attempt.q.as_ref().is_some_and(|q| q.trim() != card.q.trim());
            let a = attempt.a.clone().unwrap_or_else(|| if varied { String::new() } else { card.a.clone() });
            let card = Card { q: attempt.q.clone().unwrap_or_else(|| card.q.clone()), a, ..card.clone() };
            let verdict = Verdict { feedback: attempt.feedback.clone(), score: attempt.score, ..Verdict::default() };
            Some(Returned { at, folder: course.folder.clone(), key: attempt.card.clone(), card: Some(card), answer: attempt.answer.clone(), marked: Ok(verdict) })
        })
    }

    fn in_scope(&self, item: &Item, scope: Option<&str>) -> bool {
        let Some(scope) = scope else { return true };
        let (folder, key) = match item {
            Item::Feedback(at) => match self.feedback(*at) {
                Some(returned) => (returned.folder, returned.key),
                None => return false,
            },
            Item::Card(folder, key) => (folder.clone(), key.clone()),
            Item::Slide(folder, id) => (folder.clone(), id.clone()),
        };
        let concept = key.split_once('/').map_or(key.as_str(), |(concept, _)| concept);
        self.course(&folder).and_then(|course| Some(crate::corpus::within(scope, course, course.concept(concept)?.1))).unwrap_or(false)
    }

    fn read_up_to(&mut self, at: i64) {
        self.seen.insert(at);
        self.returned.retain(|returned| returned.at != at);
        let floor = match self.unread().first() {
            Some(Item::Feedback(first)) => first - 1,
            _ => self.seen.iter().copied().max().unwrap_or(at),
        };
        self.read = Some(self.read.map_or(floor, |read| read.max(floor)));
        self.seen.retain(|&seen| seen > floor);
    }

    fn feedback_slot(&self) -> usize {
        let Some(sheet) = &self.sheet else { return 0 };
        let block = match &sheet.current {
            Some(Item::Slide(folder, id)) => self.course(folder).and_then(|course| Some((folder.clone(), course.concept(id)?.1.lesson.clone()))),
            Some(Item::Card(folder, key)) => self.course(folder).and_then(|course| {
                let (_, concept) = course.concept(key.split_once('/').map_or(key.as_str(), |(concept, _)| concept))?;
                (!course.seen(concept)).then(|| (folder.clone(), concept.lesson.clone()))
            }),
            _ => None,
        };
        sheet
            .queue
            .iter()
            .take_while(|item| match item {
                Item::Feedback(_) => true,
                Item::Card(folder, key) => block.as_ref().is_some_and(|(f, lesson)| {
                    f == folder
                        && self.course(folder).and_then(|course| course.concept(key.split_once('/').map_or(key.as_str(), |(concept, _)| concept))).is_some_and(|(_, concept)| concept.lesson == *lesson && !self.course(folder).is_some_and(|course| course.seen(concept)))
                }),
                Item::Slide(..) => false,
            })
            .count()
    }

    pub(crate) fn scoped_next(&self, scope: &str) -> Option<(&crate::course::Course, usize)> {
        let marking = self.marking();
        self.courses.iter().find_map(|course| {
            let at = course.concepts.iter().position(|concept| {
                crate::corpus::within(scope, course, concept) && !course.seen(concept) && !concept.cards.is_empty() && !marking.contains(&(course.folder.clone(), concept.id.clone()))
            })?;
            Some((course, at))
        })
    }

    pub(crate) fn learn_here(&mut self, folder: &str, id: &str, out: &mut Vec<Cmd>) {
        let Some(course) = self.course(folder) else { return };
        let Some((at, concept)) = course.concept(id) else { return };
        let marking = self.marking();
        let lesson = concept.lesson.clone();
        let first: Vec<Item> = match self.lesson(course, at).0 {
            fresh if !fresh.is_empty() => fresh.into_iter().filter_map(|at| course.concepts[at].cards.first().map(|card| Item::Card(folder.to_string(), card_key(&course.concepts[at].id, &card.id)))).collect(),
            _ => course
                .lesson(&lesson)
                .filter(|concept| course.seen(concept) && !marking.contains(&(folder.to_string(), concept.id.clone())))
                .filter_map(|concept| course.pick(concept))
                .map(|key| Item::Card(folder.to_string(), key))
                .collect(),
        };
        self.study(Some(folder.to_string()), first, false, out);
    }

    pub(crate) fn next_course(&self, prefer: Option<&str>) -> Option<&crate::course::Course> {
        let open = |course: &&crate::course::Course| self.next_new(course).is_some();
        prefer
            .and_then(|folder| self.course(folder))
            .filter(open)
            .or_else(|| self.courses.iter().filter(open).filter(|course| !course.reviews.is_empty()).max_by_key(|course| course.reviews.last().map(|review| review.at)))
            .or_else(|| self.courses.iter().find(open))
    }

    fn refill(&mut self) {
        let today = self.today();
        let marking = self.marking();
        let concept_of = |key: &str| key.split_once('/').map_or(key.to_string(), |(concept, _)| concept.to_string());
        let current = self.sheet.as_ref().and_then(|sheet| sheet.current.clone());
        let scope = self.sheet.as_ref().and_then(|sheet| sheet.scope.clone());
        let inside = |folder: &str, key: &str| {
            scope.as_deref().is_none_or(|scope| {
                self.course(folder).and_then(|course| Some(crate::corpus::within(scope, course, course.concept(&concept_of(key))?.1))).unwrap_or(false)
            })
        };
        let learning: Vec<Item> = self
            .courses
            .iter()
            .flat_map(|course| course.learning(today).into_iter().filter(|key| !marking.contains(&(course.folder.clone(), concept_of(key)))).map(|key| Item::Card(course.folder.clone(), key)))
            .filter(|item| matches!(item, Item::Card(folder, key) if inside(folder, key)))
            .filter(|item| Some(item) != current.as_ref())
            .collect();
        if !learning.is_empty() {
            if let Some(sheet) = &mut self.sheet {
                sheet.queue.extend(learning);
            }
            return;
        }
        let (prefer, more, all) = match &self.sheet {
            Some(sheet) => (sheet.course.clone(), sheet.more, sheet.all),
            None => return,
        };
        let mut lesson = vec![];
        let next = match scope.as_deref() {
            Some(scope) => self.scoped_next(scope),
            None => self.next_course(prefer.as_deref()).filter(|course| more || self.room_for(course)).and_then(|course| Some((course, self.next_new(course)?))),
        };
        if let Some((course, at)) = next {
            let (fresh, slide) = self.lesson(course, at);
            let fresh: Vec<usize> = fresh.into_iter().filter(|&i| scope.as_deref().is_none_or(|scope| crate::corpus::within(scope, course, &course.concepts[i]))).collect();
            if slide {
                lesson.push(Item::Slide(course.folder.clone(), course.concepts[at].id.clone()));
            }
            lesson.extend(fresh.into_iter().filter_map(|at| course.concepts[at].cards.first().map(|card| Item::Card(course.folder.clone(), card_key(&course.concepts[at].id, &card.id)))));
        }
        let (due, fit) = self.reviews();
        let due: Vec<(String, String, f64)> = due.into_iter().filter(|(folder, key, _)| inside(folder, key)).collect();
        let take = if all || scope.is_some() { due.len() } else { fit };
        let take = if lesson.is_empty() { take } else { take.min(4) };
        let reviews: Vec<Item> = due.into_iter().take(take).map(|(folder, key, _)| Item::Card(folder, key)).filter(|item| Some(item) != current.as_ref()).collect();
        let practice: Vec<Item> = match scope.as_deref() {
            Some(scope) if lesson.is_empty() && reviews.is_empty() && (scope.starts_with("s:") || scope.starts_with("spot:")) && self.sheet.as_ref().is_some_and(|sheet| !sheet.practised) => self
                .courses
                .iter()
                .flat_map(|course| {
                    course
                        .concepts
                        .iter()
                        .filter(|concept| crate::corpus::within(scope, course, concept) && course.seen(concept) && !marking.contains(&(course.folder.clone(), concept.id.clone())))
                        .filter_map(|concept| course.pick(concept))
                        .map(|key| Item::Card(course.folder.clone(), key))
                })
                .collect(),
            _ => vec![],
        };
        let Some(sheet) = &mut self.sheet else { return };
        if !practice.is_empty() {
            sheet.practised = true;
            sheet.queue.extend(practice);
            return;
        }
        if !lesson.is_empty() {
            sheet.more = false;
        }
        sheet.queue.extend(lesson);
        sheet.reviewing.extend(reviews.iter().filter_map(|item| match item {
            Item::Card(folder, key) => Some((folder.clone(), key.clone())),
            _ => None,
        }));
        sheet.queue.extend(reviews);
    }

    /// A due card that's no longer due, or that an answer being marked may count for, while
    /// there's other to do first.
    fn passed_over(&self, item: &Item, others: bool) -> Option<bool> {
        let Item::Card(folder, key) = item else { return None };
        if !self.sheet.as_ref()?.reviewing.contains(&(folder.clone(), key.clone())) {
            return None;
        }
        let concept = key.split_once('/').map_or(key.as_str(), |(concept, _)| concept);
        let course = self.course(folder)?;
        let state = course.states.get(concept)?;
        if state.due_day > self.today() {
            return Some(true);
        }
        (others && self.may_be_shown(folder, concept)).then_some(false)
    }

    /// Answers marked a while ago and not yet read, put on the pile where they don't break into
    /// a slide's exercises; all of them, if there's nothing else to do.
    fn return_marked(&mut self) {
        let Some(sheet) = &self.sheet else { return };
        if sheet.browsing {
            return;
        }
        let scope = sheet.scope.clone();
        let last = sheet.queue.is_empty();
        let now = self.wall().0;
        let ready: Vec<Item> = self
            .unread()
            .into_iter()
            .filter(|item| matches!(item, Item::Feedback(at) if last || at + RETURN_AFTER <= now))
            .filter(|item| self.in_scope(item, scope.as_deref()))
            .collect();
        let slot = self.feedback_slot();
        let Some(sheet) = &mut self.sheet else { return };
        let fresh: Vec<Item> = ready.into_iter().filter(|item| !sheet.queue.contains(item) && sheet.current.as_ref() != Some(item)).collect();
        let at = slot.min(sheet.queue.len());
        for (n, item) in fresh.into_iter().enumerate() {
            sheet.queue.insert(at + n, item);
        }
    }

    pub(crate) fn more_due(&mut self, out: &mut Vec<Cmd>) {
        let Some(sheet) = &mut self.sheet else { return };
        sheet.all = true;
        if sheet.current.is_none() {
            self.refill();
            self.step(out);
        }
    }

    /// Another concept, past the day's.
    pub(crate) fn more(&mut self, out: &mut Vec<Cmd>) {
        let Some(sheet) = &mut self.sheet else { return };
        sheet.more = true;
        if sheet.current.is_none() {
            self.refill();
            self.step(out);
        }
    }

    /// The next thing on the pile: a fresh sheet, or what was written on it before.
    fn step(&mut self, out: &mut Vec<Cmd>) {
        self.return_marked();
        let mut turns = self.sheet.as_ref().map_or(0, |sheet| sheet.queue.len());
        let current = loop {
            let Some(sheet) = &mut self.sheet else { return };
            let Some(item) = sheet.queue.pop_front() else { break None };
            let others = turns > 0 && !sheet.queue.is_empty();
            match self.passed_over(&item, others) {
                Some(true) => continue,
                Some(false) => {
                    turns -= 1;
                    if let Some(sheet) = &mut self.sheet {
                        sheet.queue.push_back(item);
                    }
                }
                None => break Some(item),
            }
        };
        let Some(sheet) = &mut self.sheet else { return };
        sheet.current = current;
        sheet.book = None;
        sheet.turned = false;
        let asking = match &sheet.current {
            Some(Item::Card(folder, key)) => {
                let concept = key.split_once('/').map_or(key.as_str(), |(concept, _)| concept);
                let met = self.courses.iter().find(|course| course.folder == *folder).and_then(|course| Some(course.seen(course.concept(concept)?.1))).unwrap_or(false);
                met.then(|| self.prepared.get(&crate::prepared_key(folder, concept)).cloned()).flatten()
            }
            _ => None,
        };
        let Some(sheet) = &mut self.sheet else { return };
        sheet.asking = asking;
        let key = match &sheet.current {
            Some(Item::Card(_, key)) => Some(key.clone()),
            _ => None,
        };
        out.push(Cmd::Scroll(tau_protocol::Scroll::Up));
        if let Some(key) = key {
            let draft = self.drafts.get(&key).cloned().unwrap_or_default();
            (self.text, self.selected, self.completion) = (draft.clone(), (draft.len(), draft.len()), None);
            self.problems.clear();
            out.extend([
                Cmd::SetField { id: SHEET.into(), text: draft.clone() },
                Cmd::Select { id: SHEET.into(), from: draft.len(), to: draft.len() },
                Cmd::FocusField(SHEET.into()),
            ]);
            self.changed(out);
        }
    }

    /// ⌘↵: what's next to do with what's in front.
    pub(crate) fn on(&mut self, out: &mut Vec<Cmd>) {
        let Some(sheet) = &self.sheet else { return };
        if sheet.book.is_some() {
            return self.close(out);
        }
        match (&sheet.current, self.kind()) {
            (Some(Item::Feedback(at)), _) => {
                let at = *at;
                self.read_up_to(at);
                out.push(Cmd::Save);
                if self.sheet.as_ref().is_some_and(|sheet| sheet.queue.is_empty()) {
                    self.refill();
                }
                self.step(out);
            }
            (Some(Item::Slide(..)), _) => {
                let today = self.today();
                self.slides = if self.slides.0 == today { (today, self.slides.1 + 1) } else { (today, 1) };
                out.push(Cmd::Save);
                self.step(out);
            }
            (Some(Item::Card(..)), _) if self.grading() => self.grade(Grade::Good, out),
            (Some(Item::Card(..)), _) => self.hand_in(out),
            (None, _) => self.desk(out),
        }
    }

    pub(crate) fn turn(&mut self) {
        if let Some(sheet) = &mut self.sheet {
            sheet.turned = true;
        }
    }

    /// What's written, to the grader, which marks it in the background while the next card's
    /// taken; with no grader, the card's turned over, to grade by hand.
    pub(crate) fn hand_in(&mut self, out: &mut Vec<Cmd>) {
        let Some((_, concept, card)) = self.card() else { return };
        if !self.able && card.kind == Kind::Recall {
            return self.turn();
        }
        if self.text.trim().is_empty() {
            self.failed = Some("Write your answer on the sheet first.".into());
            return;
        }
        if !self.able {
            return self.turn();
        }
        let Some(Item::Card(folder, key)) = self.sheet.as_ref().and_then(|sheet| sheet.current.clone()) else { return };
        let needs = self.needs(&folder, &concept.id);
        let shown: Vec<&Concept> = needs.iter().filter_map(|(f, c)| Some(self.course(f)?.concept(c)?.1)).collect();
        let prompt = grader::prompt(concept, card, &shown, &self.text);
        let concept = concept.id.clone();
        let asked = self.sheet.as_ref().and_then(|sheet| sheet.asking.clone());
        let key = asked.as_ref().map_or(key.clone(), |card| card_key(&concept, &card.id));
        let job = Job { folder: folder.clone(), key: key.clone(), card: Some(card.clone()), answer: self.text.clone(), at: self.wall().0, prompt, needs };
        self.grader.ask(job, out);
        if asked.is_some() {
            self.prepared.remove(&crate::prepared_key(&folder, &concept));
        }
        self.drafts.remove(&card_key(&concept, crate::course::FIRST));
        self.drafts.remove(&key);
        self.next(out);
    }

    /// The card's done with: the next one taken, more put on the pile if it's empty.
    fn next(&mut self, out: &mut Vec<Cmd>) {
        out.push(Cmd::Save);
        if let Some(sheet) = &mut self.sheet {
            sheet.done += 1;
            if sheet.queue.is_empty() {
                self.refill();
            }
        }
        self.step(out);
    }

    /// The grader's done with an answer: its score is the review, kept with the attempt, and
    /// what it said is returned to the user. One it couldn't mark isn't reviewed, so it comes up
    /// again.
    pub(crate) fn marked_by_grader(&mut self, job: Job, reply: Reply, out: &mut Vec<Cmd>) {
        let offset = self.wall().1;
        let verdict = match reply {
            Reply::Failed(why) => Err(why),
            Reply::Done(said) => grader::read(&said).ok_or_else(|| "its answer couldn't be read".to_string()),
        };
        out.push(Cmd::Save);
        if let Ok(verdict) = &verdict {
            let score = verdict.score.unwrap_or(75.0);
            let marks: Vec<String> = verdict.marks.iter().map(|(quote, ok, note)| format!("{} “{}”: {}", if *ok { "✓" } else { "✗" }, quote.trim(), note.trim())).collect();
            let marks = marks.join("\n");
            let implied = self.implied(&job, verdict);
            let used: Vec<String> = implied
                .iter()
                .filter_map(|(folder, review)| {
                    let (_, concept) = self.course(folder)?.concept(review.concept())?;
                    Some(format!("{} {} ({:.0})", if review.score.unwrap_or(0.) >= 50. { "✓" } else { "✗" }, concept.title, review.score.unwrap_or(0.)))
                })
                .collect();
            let used = if used.is_empty() { String::new() } else { format!("Also used: {}", used.join(", ")) };
            let feedback = [verdict.verdict.as_str(), verdict.feedback.as_str(), marks.as_str(), used.as_str()].iter().filter(|said| !said.is_empty()).copied().collect::<Vec<_>>().join("\n\n");
            let grade = grade_of(score) as u8;
            let attempt = Attempt {
                card: job.key.clone(),
                at: job.at,
                q: job.card.as_ref().map(|card| card.q.clone()),
                a: job.card.as_ref().map(|card| card.a.clone()),
                answer: job.answer.clone(),
                feedback,
                grade: Some(grade),
                score: Some(score),
            };
            let review = Review { card: job.key.clone(), at: job.at, grade, score: Some(score), via: None };
            for (name, line) in [("answers.jsonl", serde_json::to_string(&attempt)), ("reviews.jsonl", serde_json::to_string(&review))] {
                if let Ok(line) = line {
                    out.push(Cmd::Append { path: format!("{}/{name}", job.folder), text: line + "\n" });
                }
            }
            for (folder, review) in &implied {
                if let Ok(line) = serde_json::to_string(review) {
                    out.push(Cmd::Append { path: format!("{folder}/reviews.jsonl"), text: line + "\n" });
                }
            }
            if let Some(course) = self.courses.iter_mut().find(|course| course.folder == job.folder) {
                course.review(review, offset);
                course.attempts.push(attempt);
            }
            for (folder, review) in implied {
                if let Some(course) = self.courses.iter_mut().find(|course| course.folder == folder) {
                    course.review(review, offset);
                }
            }
        }
        let at = job.at;
        self.returned.push(Returned { at, folder: job.folder, key: job.key, card: job.card, answer: job.answer, marked: verdict });
        self.prepare(out);
        let idle = self.sheet.as_ref().is_some_and(|sheet| sheet.current.is_none() && sheet.queue.is_empty() && !sheet.browsing);
        if idle {
            self.step(out);
        }
        let refill = self.sheet.as_ref().is_some_and(|sheet| sheet.current.is_none() && sheet.queue.is_empty() && !sheet.browsing);
        if refill {
            self.refill();
            if self.sheet.as_ref().is_some_and(|sheet| !sheet.queue.is_empty()) {
                self.step(out);
            }
        }
    }

    /// The concepts an answer used, as the grader judged: a part review of each, by the answer
    /// it was used in, with the course it's in.
    fn implied(&self, job: &Job, verdict: &Verdict) -> Vec<(String, Review)> {
        let via = format!("{}/{}", job.folder.rsplit('/').next().unwrap_or(&job.folder), job.key);
        let mut implied: Vec<(String, Review)> = vec![];
        for (id, score) in &verdict.uses {
            let Some((folder, concept)) = id.strip_prefix('p').and_then(|n| n.parse::<usize>().ok()).and_then(|n| job.needs.get(n.checked_sub(1)?)) else { continue };
            if implied.iter().any(|(f, review)| f == folder && review.concept() == concept) {
                continue;
            }
            let review = Review { card: card_key(concept, crate::course::FIRST), at: job.at, grade: grade_of(*score) as u8, score: Some(*score), via: Some(via.clone()) };
            implied.push((folder.clone(), review));
        }
        implied
    }

    /// Graded: the review's written, the sheet put away, and the next one's taken.
    pub(crate) fn grade(&mut self, grade: Grade, out: &mut Vec<Cmd>) {
        if !self.grading() {
            return;
        }
        let (at, offset) = self.wall();
        let Some(Item::Card(folder, key)) = self.sheet.as_ref().and_then(|sheet| sheet.current.clone()) else { return };
        let Some(course) = self.courses.iter_mut().find(|course| course.folder == folder) else { return };
        let review = Review { card: key.clone(), at, grade: grade as u8, score: None, via: None };
        course.review(review.clone(), offset);
        if let Ok(line) = serde_json::to_string(&review) {
            out.push(Cmd::Append { path: format!("{folder}/reviews.jsonl"), text: line + "\n" });
        }
        self.drafts.remove(&key);
        self.next(out);
    }

    /// The user changed `from..to` of the sheet to `text`.
    pub(crate) fn typed(&mut self, from: usize, to: usize, text: &str, out: &mut Vec<Cmd>) {
        if !(from <= to && self.text.is_char_boundary(from) && self.text.is_char_boundary(to)) {
            return;
        }
        let deleted = self.text[from..to].to_string();
        self.applied(from, to, text);
        self.paired(from, &deleted, text, out);
        self.failed = None;
        if let Some(Item::Card(_, key)) = self.sheet.as_ref().and_then(|sheet| sheet.current.as_ref()) {
            match self.text.trim().is_empty() {
                true => self.drafts.remove(key),
                false => self.drafts.insert(key.clone(), self.text.clone()),
            };
        }
        self.changed(out);
    }

    /// Math's dollars come in pairs: one typed opens and closes it, the cursor between; one typed
    /// at the closing one steps over it; and one opening an empty pair, deleted, takes it along.
    /// A line broken between an empty pair opens it out into display math, the cursor indented
    /// on the line between.
    fn paired(&mut self, from: usize, deleted: &str, typed: &str, out: &mut Vec<Cmd>) {
        let opens = |text: &str, at: usize| text[..at].char_indices().filter(|&(ix, c)| c == '$' && !text[..ix].ends_with('\\')).count() % 2 == 0;
        let mut change = |tutor: &mut Self, at: usize, to: usize, text: &str, cursor: usize| {
            out.extend([Cmd::Edit { id: SHEET.into(), from: at, to, text: text.into() }, Cmd::Select { id: SHEET.into(), from: cursor, to: cursor }]);
            tutor.applied(at, to, text);
            tutor.selected = (cursor, cursor);
        };
        let after = |tutor: &Self, at: usize| tutor.text[at..].starts_with('$');
        let between = from > 0 && self.text[..from].ends_with('$') && opens(&self.text, from - 1) && self.text[from + typed.len()..].starts_with('$');
        if deleted.is_empty() && typed.starts_with('\n') && typed.trim().is_empty() && between {
            let line = self.text[..from].rfind('\n').map_or(0, |at| at + 1);
            let indent: String = self.text[line..].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
            let block = format!("\n{indent}  \n{indent}");
            let cursor = from + 1 + indent.len() + 2;
            return change(self, from, from + typed.len(), &block, cursor);
        }
        match (deleted, typed) {
            ("", "$") if after(self, from + 1) && !opens(&self.text, from) => change(self, from + 1, from + 2, "", from + 1),
            ("", "$") if opens(&self.text, from) && !self.text[..from].ends_with('\\') => change(self, from + 1, from + 1, "$", from + 1),
            ("$", "") if after(self, from) && opens(&self.text, from) => change(self, from, from + 1, "", from),
            _ => {}
        }
    }

    fn applied(&mut self, from: usize, to: usize, text: &str) {
        self.text.replace_range(from..to, text);
        let len = text.len();
        let (a, b) = self.selected;
        self.selected = (moved(a, from, to, len), moved(b, from, to, len));
        self.completion = None;
    }

    fn changed(&mut self, out: &mut Vec<Cmd>) {
        self.version += 1;
        out.extend([Cmd::Check { tag: self.version, source: self.text.clone(), root: None }, Cmd::Wake { after: 800, tag: format!("draft:{}", self.version) }]);
    }

    pub(crate) fn select(&mut self, from: usize, to: usize) {
        self.selected = (from.min(self.text.len()), to.min(self.text.len()));
        self.completion = (from == to).then(|| complete::complete(&self.text, &typst_syntax::parse(&self.text), from)).flatten();
    }

    pub(crate) fn shortcut(&mut self, keys: &str, out: &mut Vec<Cmd>) {
        match keys {
            "cmd-enter" => self.on(out),
            "cmd-[" => self.page(-1, out),
            "ctrl-w" | "ctrl-b" | "ctrl-e" | "ctrl-h" | "ctrl-l" => {
                let at = self.selected.1;
                let to = match keys {
                    "ctrl-w" => next_word(&self.text, at),
                    "ctrl-b" => previous_word(&self.text, at),
                    "ctrl-e" => word_end(&self.text, at),
                    "ctrl-h" => self.text[..at].chars().next_back().map_or(at, |c| at - c.len_utf8()),
                    _ => self.text[at..].chars().next().map_or(at, |c| at + c.len_utf8()),
                };
                self.selected = (to, to);
                self.completion = None;
                out.push(Cmd::Select { id: SHEET.into(), from: to, to });
            }
            "tab" => self.complete(out),
            "escape" if self.completion.is_some() => self.completion = None,
            "escape" => self.desk(out),
            "1" | "2" | "3" | "4" => {
                if let Some(grade) = keys.parse().ok().and_then(Grade::from_number) {
                    self.grade(grade, out);
                }
            }
            _ => {}
        }
    }

    /// The keys the sheet's editor leaves to the tutor: the grades only once it can be graded.
    pub(crate) fn keys(&self) -> Vec<String> {
        let mut keys = vec!["cmd-enter", "cmd-[", "ctrl-h", "ctrl-l", "ctrl-w", "ctrl-b", "ctrl-e", "escape"];
        if self.completion.is_some() {
            keys.push("tab");
        }
        if self.grading() {
            keys.extend(["1", "2", "3", "4"]);
        }
        keys.into_iter().map(str::to_string).collect()
    }

    fn complete(&mut self, out: &mut Vec<Cmd>) {
        let Some(completion) = self.completion.take() else { return };
        let choice = completion.choice().clone();
        let end = completion.from + choice.insert.len() - choice.insert.chars().rev().take(choice.back).map(char::len_utf8).sum::<usize>();
        out.extend([
            Cmd::Edit { id: SHEET.into(), from: completion.from, to: completion.to, text: choice.insert.clone() },
            Cmd::Select { id: SHEET.into(), from: end, to: end },
        ]);
        self.applied(completion.from, completion.to, &choice.insert);
        self.typed_after_complete(out);
    }

    fn typed_after_complete(&mut self, out: &mut Vec<Cmd>) {
        if let Some(Item::Card(_, key)) = self.sheet.as_ref().and_then(|sheet| sheet.current.as_ref()) {
            self.drafts.insert(key.clone(), self.text.clone());
        }
        self.changed(out);
    }

    /// How the sheet looks: Typst as it's typeset, and what Tab would complete.
    pub(crate) fn mark(&mut self, out: &mut Vec<Cmd>) {
        if self.card().is_none() {
            return;
        }
        let (from, to) = self.selected;
        let tree = typst_syntax::parse(&self.text);
        let mut marks = look::marks(&self.text, &tree, from.min(to)..to.max(from), &page::read(&self.text), &self.problems);
        if let Some(completion) = &self.completion {
            let style = Style { color: Some(Color::Dim), ..Style::default() };
            marks.push(Mark { from: completion.to, to: completion.to, look: Look::Show { text: completion.rest().to_string(), style } });
        }
        if marks != self.marked {
            self.marked = marks.clone();
            out.push(Cmd::Mark { id: SHEET.into(), marks });
        }
    }
}
