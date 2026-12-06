use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::fsrs::{Fsrs, Grade, Memory};

pub const DAY: i64 = 86_400_000;
pub const ROLLOVER_HOURS: i64 = 4;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Outline {
    pub title: String,
    #[serde(default)]
    pub about: String,
    pub concepts: Vec<String>,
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

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Concept {
    #[serde(skip)]
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub cites: Vec<Cite>,
    pub cards: Vec<Card>,
    #[serde(skip)]
    pub slide: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Review {
    pub card: String,
    pub at: i64,
    pub grade: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Attempt {
    pub card: String,
    pub at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub q: Option<String>,
    pub answer: String,
    pub feedback: String,
    pub grade: Option<u8>,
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
    pub fn replay(&mut self, offset: i32) {
        let fsrs = Fsrs::default();
        self.states.clear();
        for review in &self.reviews {
            let Some(grade) = Grade::from_number(review.grade) else { continue };
            let today = day(review.at, offset);
            let memory = match self.states.get(&review.card) {
                None => fsrs.first(grade),
                Some(state) => fsrs.next(state.memory, (today - state.last_day).max(0) as u32, grade),
            };
            let first_day = self.states.get(&review.card).map_or(today, |state| state.first_day);
            let due_day = if grade == Grade::Again { today } else { today + fsrs.interval(memory.stability) as i64 };
            self.states.insert(review.card.clone(), State { memory, first_day, last_day: today, due_day });
        }
    }

    pub fn review(&mut self, card: String, at: i64, grade: Grade, offset: i32) {
        self.reviews.push(Review { card, at, grade: grade as u8 });
        self.replay(offset);
    }

    pub fn seen(&self, concept: &Concept) -> bool {
        concept.cards.iter().any(|card| self.states.contains_key(&card_key(&concept.id, &card.id)))
    }

    pub fn concepts_seen(&self) -> usize {
        self.concepts.iter().filter(|concept| self.seen(concept)).count()
    }

    pub fn new_today(&self, today: i64) -> usize {
        let started = |concept: &&Concept| {
            let firsts = concept.cards.iter().filter_map(|card| self.states.get(&card_key(&concept.id, &card.id))).map(|state| state.first_day);
            firsts.min() == Some(today)
        };
        self.concepts.iter().filter(started).count()
    }

    pub fn due(&self, today: i64) -> Vec<(f64, String)> {
        let fsrs = Fsrs::default();
        let mut due: Vec<(f64, String)> = self
            .keys()
            .filter_map(|key| {
                let state = self.states.get(&key)?;
                (state.due_day <= today && state.first_day < today).then(|| (fsrs.retrievability((today - state.last_day) as f64, state.memory.stability), key))
            })
            .collect();
        due.sort_by(|a, b| a.0.total_cmp(&b.0));
        due
    }

    pub fn learning(&self, today: i64) -> Vec<String> {
        self.keys().filter(|key| self.states.get(key).is_some_and(|state| state.first_day == today && state.due_day <= today)).collect()
    }

    fn keys(&self) -> impl Iterator<Item = String> + '_ {
        self.concepts.iter().flat_map(|concept| concept.cards.iter().map(move |card| card_key(&concept.id, &card.id)))
    }

    pub fn added(&self) -> Vec<String> {
        self.concepts
            .iter()
            .filter(|concept| self.seen(concept))
            .flat_map(|concept| concept.cards.iter().map(move |card| card_key(&concept.id, &card.id)))
            .filter(|key| !self.states.contains_key(key))
            .collect()
    }

    pub fn next_new(&self) -> Option<usize> {
        self.concepts.iter().position(|concept| !self.seen(concept) && !concept.cards.is_empty())
    }

    pub fn card(&self, key: &str) -> Option<(&Concept, &Card)> {
        let (concept, card) = key.split_once('/')?;
        let concept = self.concepts.iter().find(|c| c.id == concept)?;
        Some((concept, concept.cards.iter().find(|c| c.id == card)?))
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
        for concept in &self.concepts {
            if concept.cards.is_empty() {
                problems.push(format!("{} has no cards", concept.id));
            }
            if concept.cites.is_empty() {
                problems.push(format!("{}'s slide cites nothing", concept.id));
            }
            let mut cites: Vec<(String, &Cite)> = concept.cites.iter().map(|cite| (format!("{}'s slide", concept.id), cite)).collect();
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
        let concept = |id: &str, cards: Vec<Card>| Concept { id: id.into(), title: id.into(), cites: vec![], cards, slide: String::new() };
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

    #[test]
    fn concepts_come_one_at_a_time_and_reviews_fall_due() {
        let mut course = course();
        let today = day(100 * DAY, 0);
        assert_eq!(course.next_new(), Some(0));
        course.review("one/a".into(), 100 * DAY, Grade::Good, 0);
        assert!(course.seen(&course.concepts[0].clone()));
        assert_eq!(course.next_new(), Some(1));
        assert_eq!(course.new_today(today), 1);
        assert!(course.due(today).is_empty());
        course.review("one/b".into(), 100 * DAY + 1000, Grade::Again, 0);
        assert!(course.due(today).is_empty(), "the day it's learned, it isn't reviewed");
        assert_eq!(course.learning(today), ["one/b"], "it's learned again");
        let keys = |due: Vec<(f64, String)>| due.into_iter().map(|(_, key)| key).collect::<Vec<_>>();
        assert_eq!(keys(course.due(today + 3)), ["one/b", "one/a"]);
        assert!(course.learning(today + 3).is_empty());
        assert_eq!(course.new_today(today + 1), 0);
    }

    #[test]
    fn a_card_added_to_a_concept_seen_is_new_till_it_is_reviewed() {
        let mut course = course();
        course.review("one/a".into(), 100 * DAY, Grade::Good, 0);
        assert_eq!(course.added(), ["one/b"], "two isn't seen: it comes with its slide");
        course.review("one/b".into(), 100 * DAY, Grade::Good, 0);
        assert!(course.added().is_empty());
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
