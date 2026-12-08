use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::fsrs::{self, Fsrs, Grade, Memory};

pub const DAY: i64 = 86_400_000;
pub const ROLLOVER_HOURS: i64 = 4;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Outline {
    pub title: String,
    #[serde(default)]
    pub about: String,
    pub slides: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub title: String,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub file: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cite {
    pub source: String,
    pub at: String,
    #[serde(default)]
    pub quote: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Recall,
    Problem,
    Write,
}

impl Kind {
    fn recall(&self) -> bool {
        *self == Kind::Recall
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Card {
    pub id: String,
    #[serde(default, skip_serializing_if = "Kind::recall")]
    pub kind: Kind,
    pub q: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<String>,
    pub a: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<String>,
    pub cite: Option<Cite>,
}

/// A slide's file, `<slide>.json`: its title, what it rests on, and the concepts it teaches,
/// each asked by one card.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Lesson {
    pub title: String,
    #[serde(default)]
    pub cites: Vec<Cite>,
    pub concepts: Vec<Entry>,
}

/// A concept as written: its card, asked the first time, beside its id and title. When it
/// falls due, a question's written for it afresh (`writer`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub kind: Kind,
    pub q: String,
    #[serde(default)]
    pub steps: Vec<String>,
    pub a: String,
    #[serde(default)]
    pub points: Vec<String>,
    pub cite: Option<Cite>,
    #[serde(default)]
    pub needs: Vec<String>,
}

/// The id of a concept's card as written.
pub const FIRST: &str = "first";

/// What's scheduled: a concept, taught on a slide with others, asked by its card.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Concept {
    pub id: String,
    pub title: String,
    pub cards: Vec<Card>,
    /// Its slide: the id, the title, what it cites, and the Typst.
    pub lesson: String,
    pub heading: String,
    pub cites: Vec<Cite>,
    pub slide: String,
    pub needs: Vec<String>,
}

impl Concept {
    /// The concepts a slide's file teaches.
    pub fn taught(lesson_id: &str, lesson: Lesson, slide: &str) -> Vec<Concept> {
        lesson
            .concepts
            .into_iter()
            .map(|entry| Concept {
                id: entry.id.clone(),
                title: entry.title,
                cards: vec![Card { id: FIRST.into(), kind: entry.kind, q: entry.q, steps: entry.steps, a: entry.a, points: entry.points, cite: entry.cite }],
                lesson: lesson_id.to_string(),
                heading: lesson.title.clone(),
                cites: lesson.cites.clone(),
                slide: slide.to_string(),
                needs: entry.needs,
            })
            .collect()
    }
}

/// A card answered, and how well: graded 1 to 4 by hand, or scored out of 100 by the grader
/// (the grade then its rounding, for what reads only grades).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Review {
    pub card: String,
    pub at: i64,
    pub grade: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score: Option<f64>,
    /// Shown by an answer to another concept, which used this one: `<course folder name>/<card
    /// key>` of that answer. Not a review of its own, only part of one (`IMPLIED`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
}

/// How much a concept's use in an answer to another counts, of a review of its own: the change
/// it makes to what's remembered, this much of what a review with that score would make.
pub const IMPLIED: f64 = 0.5;

impl Review {
    pub fn rating(&self) -> Option<f64> {
        match self.score {
            Some(score) => Some(fsrs::rating(score)),
            None => Grade::from_number(self.grade).map(f64::from),
        }
    }

    /// How well, out of 100: the score, or what a grade stands for.
    pub fn score(&self) -> f64 {
        self.score.unwrap_or(match self.grade {
            1 => 25.0,
            2 => 55.0,
            3 => 80.0,
            _ => 95.0,
        })
    }

    pub fn concept(&self) -> &str {
        self.card.split_once('/').map_or(self.card.as_str(), |(concept, _)| concept)
    }
}

/// The grade a score rounds to.
pub fn grade_of(score: f64) -> Grade {
    match fsrs::rating(score) {
        r if r < 1.5 => Grade::Again,
        r if r < 2.5 => Grade::Hard,
        r if r < 3.5 => Grade::Good,
        _ => Grade::Easy,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Attempt {
    pub card: String,
    pub at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub q: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a: Option<String>,
    pub answer: String,
    pub feedback: String,
    pub grade: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct State {
    pub memory: Memory,
    pub first_day: i64,
    pub last_day: i64,
    pub due_day: i64,
}

#[derive(Clone, Debug, Default)]
pub struct Course {
    pub folder: String,
    pub outline: Outline,
    pub sources: BTreeMap<String, Source>,
    pub concepts: Vec<Concept>,
    pub reviews: Vec<Review>,
    pub attempts: Vec<Attempt>,
    /// What's remembered of each concept, by its id: a concept is what's scheduled, each review
    /// asking one of its cards.
    pub states: HashMap<String, State>,
    pub problems: Vec<String>,
}

pub fn day(at: i64, offset_minutes: i32) -> i64 {
    (at + offset_minutes as i64 * 60_000 - ROLLOVER_HOURS * 3_600_000).div_euclid(DAY)
}

pub fn card_key(concept: &str, card: &str) -> String {
    format!("{concept}/{card}")
}

pub fn parse_reviews(text: &str) -> Vec<Review> {
    let mut reviews: Vec<Review> = text.lines().filter_map(|line| serde_json::from_str(line.trim()).ok()).collect();
    reviews.sort_by_key(|review| review.at);
    reviews.dedup();
    reviews
}

pub fn reviews_text(reviews: &[Review]) -> String {
    reviews.iter().filter_map(|review| serde_json::to_string(review).ok()).map(|line| line + "\n").collect()
}

pub fn parse_attempts(text: &str) -> Vec<Attempt> {
    let mut attempts: Vec<Attempt> = text.lines().filter_map(|line| serde_json::from_str(line.trim()).ok()).collect();
    attempts.sort_by_key(|attempt| attempt.at);
    attempts.dedup();
    attempts
}

pub fn attempts_text(attempts: &[Attempt]) -> String {
    attempts.iter().filter_map(|attempt| serde_json::to_string(attempt).ok()).map(|line| line + "\n").collect()
}

impl Course {
    /// Where the course stands on the desk: a group's courses together, by title, where the
    /// group's name would stand among the other courses' titles.
    pub fn shelved(&self) -> (&str, &str, &str) {
        match self.outline.group.as_str() {
            "" => (&self.outline.title, "", &self.folder),
            group => (group, &self.outline.title, &self.folder),
        }
    }

    pub fn replay(&mut self, offset: i32) {
        let fsrs = Fsrs::default();
        self.states.clear();
        for review in &self.reviews {
            let Some(rating) = review.rating() else { continue };
            let concept = review.concept().to_string();
            let today = day(review.at, offset);
            let had = self.states.get(&concept);
            if review.via.is_some() {
                let Some(state) = had.copied() else { continue };
                let full = fsrs.next(state.memory, (today - state.last_day).max(0) as u32, rating);
                let part = |was: f64, would: f64| was + IMPLIED * (would - was);
                let memory = Memory { stability: part(state.memory.stability, full.stability).max(0.001), difficulty: part(state.memory.difficulty, full.difficulty) };
                let due_day = today + fsrs.interval(memory.stability) as i64;
                self.states.insert(concept, State { memory, last_day: today, due_day, ..state });
                continue;
            }
            let memory = match had {
                None => fsrs.first(rating),
                Some(state) => fsrs.next(state.memory, (today - state.last_day).max(0) as u32, rating),
            };
            let first_day = had.map_or(today, |state| state.first_day);
            let due_day = if rating < 1.5 { today } else { today + fsrs.interval(memory.stability) as i64 };
            self.states.insert(concept, State { memory, first_day, last_day: today, due_day });
        }
    }

    pub fn review(&mut self, review: Review, offset: i32) {
        self.reviews.push(review);
        self.reviews.sort_by_key(|review| review.at);
        self.replay(offset);
    }

    pub fn seen(&self, concept: &Concept) -> bool {
        self.states.contains_key(&concept.id)
    }

    pub fn concepts_seen(&self) -> usize {
        self.concepts.iter().filter(|concept| self.seen(concept)).count()
    }

    pub fn new_today(&self, today: i64) -> usize {
        self.states.values().filter(|state| state.first_day == today).count()
    }

    /// The concepts due, likeliest forgotten first, each with the card to ask.
    pub fn due(&self, today: i64) -> Vec<(f64, String)> {
        let fsrs = Fsrs::default();
        let mut due: Vec<(f64, String)> = self
            .concepts
            .iter()
            .filter_map(|concept| {
                let state = self.states.get(&concept.id)?;
                let odds = fsrs.retrievability((today - state.last_day) as f64, state.memory.stability);
                (state.due_day <= today && state.first_day < today).then_some((odds, self.pick(concept)?))
            })
            .collect();
        due.sort_by(|a, b| a.0.total_cmp(&b.0));
        due
    }

    /// The concepts begun today and forgotten since, each with the card to ask.
    pub fn learning(&self, today: i64) -> Vec<String> {
        self.concepts
            .iter()
            .filter(|concept| self.states.get(&concept.id).is_some_and(|state| state.first_day == today && state.due_day <= today))
            .filter_map(|concept| self.pick(concept))
            .collect()
    }

    /// Which of a concept's cards to ask, from how its last answer went: its cards run from
    /// recall to the hardest exercise, so a weak answer (40 or under) starts it over and a strong
    /// one (95 and up) gets the hardest, in between in proportion; never the card just asked, if there's another, and of two as near, the one asked
    /// longest ago.
    pub fn pick(&self, concept: &Concept) -> Option<String> {
        let keys: Vec<String> = concept.cards.iter().map(|card| card_key(&concept.id, &card.id)).collect();
        let last = self.reviews.iter().rev().find(|review| review.concept() == concept.id && review.via.is_none());
        let level = last.map_or(0.5, |review| ((review.score() - 40.0) / 55.0).clamp(0.0, 1.0));
        let target = level * keys.len().saturating_sub(1) as f64;
        let asked = |key: &str| self.reviews.iter().rev().find(|review| review.card == key && review.via.is_none()).map_or(i64::MIN, |review| review.at);
        let near = |at: usize, key: &str| ((at as f64 - target).abs(), asked(key));
        keys.iter()
            .enumerate()
            .filter(|(_, key)| keys.len() == 1 || last.is_none_or(|review| review.card != **key))
            .min_by(|(a, x), (b, y)| near(*a, x).partial_cmp(&near(*b, y)).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(_, key)| key.clone())
    }

    pub fn next_new(&self) -> Option<usize> {
        self.concepts.iter().position(|concept| !self.seen(concept) && !concept.cards.is_empty())
    }

    /// A card by its key: a question written for a review is known by its concept's card.
    pub fn card(&self, key: &str) -> Option<(&Concept, &Card)> {
        let (concept, card) = key.split_once('/')?;
        let concept = self.concepts.iter().find(|c| c.id == concept)?;
        Some((concept, concept.cards.iter().find(|c| c.id == card).or(concept.cards.first())?))
    }

    /// The concepts taught on `lesson`'s slide, in order.
    pub fn lesson(&self, lesson: &str) -> impl Iterator<Item = &Concept> {
        self.concepts.iter().filter(move |concept| concept.lesson == lesson)
    }

    pub fn concept(&self, id: &str) -> Option<(usize, &Concept)> {
        self.concepts.iter().enumerate().find(|(_, concept)| concept.id == id)
    }

    /// Where `cite` points: the source, by its authors, title and year, and the place in it.
    pub fn reference(&self, cite: &Cite) -> String {
        let Some(source) = self.sources.get(&cite.source) else { return format!("{}, {} (unknown source)", cite.source, cite.at) };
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

    pub fn check(&mut self) {
        let mut problems = vec![];
        let mut ids = std::collections::BTreeSet::new();
        for (at, concept) in self.concepts.iter().enumerate() {
            if !ids.insert(concept.id.as_str()) {
                problems.push(format!("two concepts are called {}", concept.id));
            }
            if concept.id.contains('/') {
                problems.push(format!("{} has a / in its id", concept.id));
            }
            if concept.cards.is_empty() {
                problems.push(format!("{} has no cards", concept.id));
            }
            let first = at == 0 || self.concepts[at - 1].lesson != concept.lesson;
            if first && concept.cites.is_empty() {
                problems.push(format!("{}'s slide cites nothing", concept.lesson));
            }
            let mut cites: Vec<(String, &Cite)> = if first { concept.cites.iter().map(|cite| (format!("{}'s slide", concept.lesson), cite)).collect() } else { vec![] };
            for card in &concept.cards {
                let key = card_key(&concept.id, &card.id);
                if card.kind == Kind::Problem && card.steps.is_empty() {
                    problems.push(format!("problem {key} has no steps"));
                }
                if card.kind == Kind::Write && card.a.trim().is_empty() && card.points.is_empty() {
                    problems.push(format!("{key} has nothing to grade by: no answer or points"));
                }
                match &card.cite {
                    Some(cite) => cites.push((format!("card {}", card_key(&concept.id, &card.id)), cite)),
                    None => problems.push(format!("card {} cites nothing", card_key(&concept.id, &card.id))),
                }
            }
            for (whose, cite) in cites {
                if !self.sources.contains_key(&cite.source) {
                    problems.push(format!("{whose} cites {}, which isn't in sources.json", cite.source));
                }
                if cite.quote.trim().is_empty() {
                    problems.push(format!("{whose} has no quote"));
                }
            }
        }
        self.problems = problems;
    }
}

pub fn normalized(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for c in text.chars() {
        let c = match c {
            '\u{2060}' | '\u{00AD}' | '\u{200B}' | '\u{FEFF}' => continue,
            '‘' | '’' | '′' => '\'',
            '“' | '”' | '″' => '"',
            '–' | '—' | '−' | '‐' => '-',
            c if c.is_whitespace() => ' ',
            c => c,
        };
        if c == ' ' {
            space = true;
            continue;
        }
        if space && !out.is_empty() {
            out.push(' ');
        }
        space = false;
        out.extend(c.to_lowercase());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn course() -> Course {
        let card = |id: &str| Card { id: id.into(), q: "q".into(), a: "a".into(), ..Card::default() };
        let concept = |id: &str, cards: Vec<Card>| Concept { id: id.into(), title: id.into(), cites: vec![], cards, lesson: id.into(), ..Concept::default() };
        Course { concepts: vec![concept("one", vec![card("a"), card("b")]), concept("two", vec![card("c")])], ..Course::default() }
    }

    #[test]
    fn a_day_begins_at_four_in_the_morning_where_the_user_is() {
        let midnight_utc = 20_000 * DAY;
        assert_eq!(day(midnight_utc, 0), 19_999);
        assert_eq!(day(midnight_utc + 4 * 3_600_000, 0), 20_000);
        assert_eq!(day(midnight_utc + 3 * 3_600_000, 60), 20_000, "4 in Copenhagen");
    }

    #[test]
    fn the_log_is_sorted_and_merged_by_union() {
        let one = r#"{"card":"one/a","at":5,"grade":3}"#;
        let two = r#"{"card":"one/b","at":2,"grade":1}"#;
        let merged = parse_reviews(&format!("{one}\n{two}\n{one}\nnot json\n"));
        assert_eq!(merged.iter().map(|r| r.at).collect::<Vec<_>>(), [2, 5]);
        assert_eq!(parse_reviews(&reviews_text(&merged)), merged);
    }

    fn graded(card: &str, at: i64, grade: Grade) -> Review {
        Review { card: card.into(), at, grade: grade as u8, score: None, via: None }
    }

    #[test]
    fn concepts_come_one_at_a_time_and_fall_due_as_a_whole() {
        let mut course = course();
        let today = day(100 * DAY, 0);
        assert_eq!(course.next_new(), Some(0));
        course.review(graded("one/a", 100 * DAY, Grade::Good), 0);
        assert!(course.seen(&course.concepts[0].clone()));
        assert_eq!(course.next_new(), Some(1));
        assert_eq!(course.new_today(today), 1);
        assert!(course.due(today).is_empty());
        course.review(graded("one/b", 100 * DAY + 1000, Grade::Again), 0);
        assert!(course.due(today).is_empty(), "the day it's learned, it isn't reviewed");
        assert_eq!(course.learning(today).len(), 1, "the concept is learned again, by one card");
        assert_eq!(course.due(today + 3).len(), 1, "one concept, one review");
        assert!(course.learning(today + 3).is_empty());
        assert_eq!(course.new_today(today + 1), 0);
    }

    #[test]
    fn a_use_in_another_answer_counts_part_of_a_review_and_never_begins_a_concept() {
        let mut course = course();
        let at = 100 * DAY;
        let implied = |at: i64, score: f64| Review { card: "one/a".into(), at, grade: grade_of(score) as u8, score: Some(score), via: Some("other/two/c".into()) };
        course.review(implied(at, 90.), 0);
        assert!(course.states.is_empty(), "not met yet, so not begun");
        course.reviews.clear();
        course.review(graded("one/a", at, Grade::Good), 0);
        let learned = course.states["one"];
        let mut used = course.clone();
        used.review(implied(at + 2 * DAY, 90.), 0);
        let mut asked = course.clone();
        asked.review(Review { via: None, ..implied(at + 2 * DAY, 90.) }, 0);
        let (used, asked) = (used.states["one"], asked.states["one"]);
        assert!(learned.memory.stability < used.memory.stability && used.memory.stability < asked.memory.stability, "a part of a review");
        assert!(used.due_day > learned.due_day);
        let mut wrong = course.clone();
        wrong.review(implied(at + 2 * DAY, 20.), 0);
        let wrong = wrong.states["one"];
        assert!(wrong.memory.stability < learned.memory.stability && wrong.due_day > day(at + 2 * DAY, 0), "weaker, but not relearned today");
        assert_eq!(course.pick(&course.concepts[0].clone()), Some("one/b".into()));
    }

    #[test]
    fn the_card_asked_follows_how_the_last_answer_went() {
        let card = |id: &str| Card { id: id.into(), q: "q".into(), a: "a".into(), ..Card::default() };
        let concept = Concept { id: "c".into(), title: "C".into(), cites: vec![], cards: ["r", "e1", "e2", "e3"].map(card).to_vec(), ..Concept::default() };
        let mut course = Course { concepts: vec![concept.clone()], ..Course::default() };
        let scored = |card: &str, at: i64, score: f64| Review { card: format!("c/{card}"), at, grade: grade_of(score) as u8, score: Some(score), via: None };
        course.review(scored("e1", 1, 98.0), 0);
        assert_eq!(course.pick(&concept).as_deref(), Some("c/e3"), "a strong answer, the hardest next");
        course.review(scored("e3", 2, 20.0), 0);
        assert_eq!(course.pick(&concept).as_deref(), Some("c/r"), "a weak one, back to the start");
        course.review(scored("r", 3, 60.0), 0);
        assert_eq!(course.pick(&concept).as_deref(), Some("c/e1"), "middling: a step up");
    }

    #[test]
    fn what_cites_nothing_or_an_unknown_source_is_a_problem() {
        let mut course = course();
        course.sources.insert("dummit".into(), Source { title: "Abstract Algebra".into(), ..Source::default() });
        course.concepts[1].cites = vec![Cite { source: "dummit".into(), at: "p. 16".into(), quote: "A group is".into() }];
        course.concepts[1].cards[0].cite = Some(Cite { source: "lang".into(), at: "p. 3".into(), quote: String::new() });
        course.check();
        assert!(course.problems.contains(&"one's slide cites nothing".to_string()));
        assert!(course.problems.contains(&"card two/c cites lang, which isn't in sources.json".to_string()));
        assert!(course.problems.contains(&"card two/c has no quote".to_string()));
        assert!(!course.problems.iter().any(|p| p.starts_with("two's slide")));
    }

    #[test]
    fn quotes_are_found_whatever_their_spaces_dashes_and_quote_marks() {
        let text = normalized("A group is a set\u{2060} G together  with a\nbinary operation — called “product”.");
        assert!(text.contains(&normalized("a group is a set G together with a binary operation - called \"product\".")));
        assert!(!text.contains(&normalized("A ring is a set")));
    }
}
