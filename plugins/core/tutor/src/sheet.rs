//! The sheet: what's studied, one thing at a time, and what's written on it.

use std::collections::VecDeque;

use serde_json::json;
use tau_protocol::{Cmd, Color, Look, Mark, Style};

use crate::course::{Attempt, Card, Concept, Kind, card_key};
use crate::fsrs::Grade;
use crate::grader::{self, Reply, Verdict};
use crate::{SHEET, Tutor, complete, look, page};

/// What's studied: a concept's slide, or a card, in a course's folder.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Slide(String, String),
    Card(String, String),
}

/// How far the grader's got with what was handed in.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Marking {
    #[default]
    Not,
    Marking,
    Marked(Verdict),
    Failed(String),
}

/// A mark the grader made on what's written: a tick or a cross on `from..to`, and its note.
#[derive(Clone, Debug, PartialEq)]
pub struct Pen {
    pub from: usize,
    pub to: usize,
    pub ok: bool,
    pub note: String,
}

#[derive(Debug, Default)]
pub struct Sheet {
    /// What's studied: what's new in a course, or (none) what's due in every one.
    pub course: Option<String>,
    pub queue: VecDeque<Item>,
    pub current: Option<Item>,
    /// The answer side's shown.
    pub turned: bool,
    /// How many of a problem's steps have been peeked at.
    pub peeked: usize,
    pub marking: Marking,
    pub pens: Vec<Pen>,
    /// What was handed in last.
    pub handed_in: Option<String>,
    pub done: usize,
    /// Another concept was asked for, past the day's.
    pub more: bool,
    /// A slide read before, gone back to: its concept, in the course of what's in front.
    pub book: Option<String>,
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
            Item::Card(folder, key) => Some((folder, key.split_once('/')?.0)),
        }
    }

    /// The concept shown: what's in front's, or the one gone back to.
    pub(crate) fn concept(&self) -> Option<(&crate::course::Course, &Concept)> {
        let (folder, id) = self.place()?;
        let id = self.sheet.as_ref()?.book.as_deref().unwrap_or(id);
        let course = self.course(folder)?;
        Some((course, course.concept(id)?.1))
    }

    /// The slides read in the course of what's in front, in its order: each concept begun, and
    /// the one being learned.
    pub(crate) fn shelf(&self) -> Vec<&Concept> {
        let Some((folder, id)) = self.place() else { return vec![] };
        let Some(course) = self.course(folder) else { return vec![] };
        course.concepts.iter().filter(|concept| concept.id == id || course.seen(concept)).collect()
    }

    /// Where the slide shown is on the shelf, and how many there are.
    pub(crate) fn shelved(&self) -> Option<(usize, usize)> {
        let (_, concept) = self.concept()?;
        let shelf = self.shelf();
        Some((shelf.iter().position(|c| c.id == concept.id)?, shelf.len()))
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
        if !on_card && target == id {
            return self.close(out);
        }
        if let Some(sheet) = &mut self.sheet {
            sheet.book = Some(target);
        }
        out.push(Cmd::Scroll(tau_protocol::Scroll::Up));
    }

    /// Back from the slides read to what's in front, as it was left.
    pub(crate) fn close(&mut self, out: &mut Vec<Cmd>) {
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
        let Item::Card(folder, key) = self.sheet.as_ref()?.current.as_ref()? else { return None };
        let course = self.course(folder)?;
        let (concept, card) = course.card(key)?;
        Some((course, concept, card))
    }

    pub(crate) fn kind(&self) -> Option<Kind> {
        self.card().map(|(.., card)| card.kind)
    }

    /// It can be graded now: the card's turned over, or what was handed in is marked.
    pub(crate) fn grading(&self) -> bool {
        let Some(sheet) = &self.sheet else { return false };
        self.card().is_some() && (sheet.turned || matches!(sheet.marking, Marking::Marked(_) | Marking::Failed(_)))
    }

    /// The grade suggested: the grader's, or good.
    pub(crate) fn suggested(&self) -> Grade {
        match &self.sheet.as_ref().map(|sheet| &sheet.marking) {
            Some(Marking::Marked(Verdict { grade: Some(grade), .. })) => *grade,
            _ => Grade::Good,
        }
    }

    /// Studying: what's due in every course, or what's new in one.
    pub(crate) fn begin(&mut self, course: Option<String>, more: bool, out: &mut Vec<Cmd>) {
        self.sheet = Some(Sheet { course, more, ..Sheet::default() });
        self.refill();
        self.step(out);
    }

    pub(crate) fn desk(&mut self, out: &mut Vec<Cmd>) {
        self.grader.stop(out);
        self.sheet = None;
        out.push(Cmd::Scroll(tau_protocol::Scroll::Up));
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

    /// More on the pile: in review, what's due that fits in today's time (all of it, once asked
    /// to keep going); in a course, what's being learned, then a new concept, if it fits.
    fn refill(&mut self) {
        let today = self.today();
        let (due, fit) = self.reviews();
        let room = self.sheet.as_ref().and_then(|sheet| sheet.course.as_deref()).and_then(|folder| self.course(folder)).is_some_and(|course| self.room_for(course));
        let Some(sheet) = &mut self.sheet else { return };
        let Some(folder) = sheet.course.clone() else {
            let take = if sheet.more { due.len() } else { fit };
            let items = due.into_iter().take(take).map(|(folder, key, _)| Item::Card(folder, key));
            sheet.queue.extend(items.filter(|item| Some(item) != sheet.current.as_ref()));
            return;
        };
        let Some(course) = self.courses.iter().find(|course| course.folder == folder) else { return };
        let card = |key: String| Item::Card(folder.clone(), key);
        let learning = course.learning(today);
        if !learning.is_empty() {
            sheet.queue.extend(learning.into_iter().map(card));
            return;
        }
        let added = course.added();
        if !added.is_empty() {
            sheet.queue.extend(added.into_iter().map(card));
            return;
        }
        if (room || sheet.more)
            && let Some(at) = course.next_new()
        {
            sheet.more = false;
            let concept = &course.concepts[at];
            sheet.queue.push_back(Item::Slide(folder.clone(), concept.id.clone()));
            sheet.queue.extend(concept.cards.iter().map(|c| card(card_key(&concept.id, &c.id))));
        }
    }

    /// The next thing on the pile: a fresh sheet, or what was written on it before.
    fn step(&mut self, out: &mut Vec<Cmd>) {
        self.grader.stop(out);
        let Some(sheet) = &mut self.sheet else { return };
        sheet.current = sheet.queue.pop_front();
        sheet.book = None;
        (sheet.turned, sheet.peeked, sheet.marking, sheet.handed_in) = (false, 0, Marking::Not, None);
        sheet.pens.clear();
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
        let changed = sheet.handed_in.as_ref().is_some_and(|handed_in| *handed_in != self.text);
        match (&sheet.current, self.kind()) {
            (Some(Item::Slide(..)), _) => {
                let today = self.today();
                self.slides = if self.slides.0 == today { (today, self.slides.1 + 1) } else { (today, 1) };
                out.push(Cmd::Save);
                self.step(out);
            }
            (Some(Item::Card(..)), Some(Kind::Recall)) if !self.able && !sheet.turned => self.turn(),
            (Some(Item::Card(..)), Some(_)) if matches!(sheet.marking, Marking::Marking) => {}
            (Some(Item::Card(..)), Some(_)) if !self.grading() || changed => self.hand_in(out),
            (Some(Item::Card(..)), _) => self.grade(self.suggested(), out),
            (None, _) => self.desk(out),
        }
    }

    pub(crate) fn turn(&mut self) {
        if let Some(sheet) = &mut self.sheet {
            sheet.turned = true;
        }
    }

    /// ⌘.: the solution's next step.
    pub(crate) fn peek(&mut self) {
        let steps = self.card().map_or(0, |(.., card)| card.steps.len());
        if let Some(sheet) = self.sheet.as_mut().filter(|sheet| !sheet.turned) {
            sheet.peeked = (sheet.peeked + 1).min(steps);
        }
    }

    /// What's written, to the grader, a recall card's answer as an exercise's; without one, the
    /// solution's shown, to grade by hand.
    pub(crate) fn hand_in(&mut self, out: &mut Vec<Cmd>) {
        let Some((_, concept, card)) = self.card() else { return };
        if card.kind == Kind::Recall && !self.able {
            return self.turn();
        }
        if self.text.trim().is_empty() {
            self.failed = Some("Write your answer on the sheet first.".into());
            return;
        }
        let Some(sheet) = &self.sheet else { return };
        let prompt = grader::prompt(concept, card, &self.text, sheet.peeked);
        let able = self.able;
        let Some(sheet) = &mut self.sheet else { return };
        sheet.handed_in = Some(self.text.clone());
        sheet.pens.clear();
        if able {
            sheet.marking = Marking::Marking;
            self.grader.ask(prompt, out);
        } else {
            sheet.turned = true;
        }
    }

    /// The grader's done: its marks put on what was handed in, if it's still on the sheet.
    pub(crate) fn marked_by_grader(&mut self, reply: Reply, out: &mut Vec<Cmd>) {
        let (at, _) = self.wall();
        let key = match self.sheet.as_ref().and_then(|sheet| sheet.current.clone()) {
            Some(Item::Card(folder, key)) => Some((folder, key)),
            _ => None,
        };
        let Some(sheet) = &mut self.sheet else { return };
        if sheet.marking != Marking::Marking {
            return;
        }
        let verdict = match reply {
            Reply::Failed(why) => {
                (sheet.marking, sheet.turned) = (Marking::Failed(why), true);
                return;
            }
            Reply::Done(said) => grader::read(&said),
        };
        let Some(verdict) = verdict else {
            (sheet.marking, sheet.turned) = (Marking::Failed("The grader's answer couldn't be read.".into()), true);
            return;
        };
        let handed_in = sheet.handed_in.clone().unwrap_or_default();
        if handed_in == self.text {
            for (quote, ok, note) in &verdict.marks {
                let Some(from) = self.text.find(quote.as_str()).filter(|_| !quote.trim().is_empty()) else { continue };
                if sheet.pens.iter().any(|pen| pen.from < from + quote.len() && from < pen.to) {
                    continue;
                }
                sheet.pens.push(Pen { from, to: from + quote.len(), ok: *ok, note: note.clone() });
            }
            sheet.pens.sort_by_key(|pen| pen.from);
        }
        if let Some((folder, card)) = key {
            let feedback = [verdict.verdict.as_str(), verdict.feedback.as_str()].iter().filter(|said| !said.is_empty()).copied().collect::<Vec<_>>().join("\n\n");
            let attempt = Attempt { card, at, q: None, answer: handed_in, feedback, grade: verdict.grade.map(|grade| grade as u8) };
            if let Ok(line) = serde_json::to_string(&attempt) {
                out.push(Cmd::Append { path: format!("{folder}/answers.jsonl"), text: line + "\n" });
            }
        }
        (sheet.marking, sheet.turned) = (Marking::Marked(verdict), true);
    }

    /// Graded: the review's written, the sheet put away, and the next one's taken.
    pub(crate) fn grade(&mut self, grade: Grade, out: &mut Vec<Cmd>) {
        if !self.grading() {
            return;
        }
        let (at, offset) = self.wall();
        let Some(Item::Card(folder, key)) = self.sheet.as_ref().and_then(|sheet| sheet.current.clone()) else { return };
        let Some(course) = self.courses.iter_mut().find(|course| course.folder == folder) else { return };
        course.review(key.clone(), at, grade, offset);
        let line = json!({ "card": key, "at": at, "grade": grade as u8 }).to_string();
        out.extend([Cmd::Append { path: format!("{folder}/reviews.jsonl"), text: line + "\n" }, Cmd::Save]);
        self.drafts.remove(&key);
        if let Some(sheet) = &mut self.sheet {
            sheet.done += 1;
            if sheet.queue.is_empty() {
                self.refill();
            }
        }
        self.step(out);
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
    fn paired(&mut self, from: usize, deleted: &str, typed: &str, out: &mut Vec<Cmd>) {
        let opens = |text: &str, at: usize| text[..at].char_indices().filter(|&(ix, c)| c == '$' && !text[..ix].ends_with('\\')).count() % 2 == 0;
        let mut change = |tutor: &mut Self, at: usize, to: usize, text: &str, cursor: usize| {
            out.extend([Cmd::Edit { id: SHEET.into(), from: at, to, text: text.into() }, Cmd::Select { id: SHEET.into(), from: cursor, to: cursor }]);
            tutor.applied(at, to, text);
            tutor.selected = (cursor, cursor);
        };
        let after = |tutor: &Self, at: usize| tutor.text[at..].starts_with('$');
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
        if let Some(sheet) = &mut self.sheet {
            for pen in &mut sheet.pens {
                (pen.from, pen.to) = (moved(pen.from, from, to, len), moved(pen.to, from, to, len));
            }
            sheet.pens.retain(|pen| pen.from < pen.to);
        }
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
            "cmd-." => self.peek(),
            "cmd-/" => self.ask(out),
            "ctrl-h" => self.page(-1, out),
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
        let mut keys = vec!["cmd-enter", "cmd-.", "cmd-/", "ctrl-h", "escape"];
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

    /// The pen's mark the cursor's in.
    pub(crate) fn pen(&self) -> Option<&Pen> {
        let at = self.selected.0;
        self.sheet.as_ref()?.pens.iter().find(|pen| pen.from <= at && at <= pen.to)
    }

    /// How the sheet looks: Typst as it's typeset, the pen's marks, and what Tab would complete.
    pub(crate) fn mark(&mut self, out: &mut Vec<Cmd>) {
        if self.card().is_none() {
            return;
        }
        let (from, to) = self.selected;
        let tree = typst_syntax::parse(&self.text);
        let mut marks = look::marks(&self.text, &tree, from.min(to)..to.max(from), &page::read(&self.text), &self.problems);
        for pen in self.sheet.iter().flat_map(|sheet| &sheet.pens) {
            let color = if pen.ok { Color::Success } else { Color::Danger };
            marks.push(Mark { from: pen.from, to: pen.to, look: Look::Style(Style { underline: Some(color), wavy: !pen.ok, ..Style::default() }) });
            let sign = if pen.ok { " ✓" } else { " ✗" };
            marks.push(Mark { from: pen.to, to: pen.to, look: Look::Show { text: sign.into(), style: Style { color: Some(color), bold: true, ..Style::default() } } });
        }
        if let Some(completion) = &self.completion {
            let style = Style { color: Some(Color::Dim), ..Style::default() };
            marks.push(Mark { from: completion.to, to: completion.to, look: Look::Show { text: completion.rest().to_string(), style } });
        }
        if marks != self.marked {
            self.marked = marks.clone();
            out.push(Cmd::Mark { id: SHEET.into(), marks });
        }
    }

    /// What a chat's told when the user asks about what's on the sheet: the answer not given away
    /// before it's been turned to.
    pub(crate) fn context(&self) -> Option<String> {
        let sheet = self.sheet.as_ref()?;
        let (course, concept) = self.concept()?;
        let mut said = format!(
            "The user is studying in Tutor, tau's spaced-repetition session: the course \"{}\" ({}), the concept \"{}\".\n\nIts slide:\n{}\n",
            course.outline.title,
            course.folder,
            concept.title,
            concept.slide.trim()
        );
        if sheet.book.is_some() {
            return Some(said + "\nThey've gone back to read this slide again.");
        }
        let Some((_, _, card)) = self.card() else { return Some(said + "\nThey're reading the slide.") };
        said.push_str(&format!("\nThey're on this card ({}):\n{}\n", card_key(&concept.id, &card.id), card.q.trim()));
        if !self.text.trim().is_empty() {
            said.push_str(&format!("\nWhat they've written:\n{}\n", self.text.trim()));
        }
        if sheet.turned {
            said.push_str(&format!("\nThe answer, which they've seen:\n{}\n", card.a.trim()));
            if let Marking::Marked(verdict) = &sheet.marking {
                said.push_str(&format!("\nThe grader said: {} {}\n", verdict.verdict, verdict.feedback));
            }
        } else {
            said.push_str(&format!(
                "\nThey haven't seen the answer yet: help them think, and don't give it away unless they ask for it. It is:\n{}\n",
                card.a.trim()
            ));
        }
        said.push_str("\nIf they ask to change the card or the slide, change the course's files (the skill tutor-courses says how).");
        Some(said)
    }
}
