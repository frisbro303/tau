use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::fsrs::{Rating, State, Weights, day};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub path: String,
    pub page: usize,
    #[serde(default)]
    pub quote: String,
    #[serde(default)]
    pub peek: Option<String>,
    #[serde(default)]
    pub glyphs: Option<(usize, usize)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    Add {
        id: String,
        front: String,
        back: String,
        #[serde(default)]
        source: Option<Source>,
        #[serde(default)]
        t: i64,
    },
    Review {
        id: String,
        rating: u8,
        t: i64,
    },
    Reset {
        id: String,
        t: i64,
    },
    Defer {
        id: String,
        days: i64,
        t: i64,
    },
    Delete {
        id: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub id: String,
    pub front: String,
    pub back: String,
    pub source: Option<Source>,
    pub state: State,
}

#[derive(Default)]
pub struct Deck {
    pub cards: Vec<Card>,
    first_review: HashMap<String, i64>,
    pub reviews: Vec<(i64, Rating)>,
    pub weights: Weights,
}

/// Whether two fronts ask the same: the same words, or nearly all of them shared.
pub fn alike(a: &str, b: &str) -> bool {
    let words = |text: &str| -> std::collections::BTreeSet<String> {
        text.split(|c: char| !c.is_alphanumeric()).filter(|word| word.chars().count() > 2).map(str::to_lowercase).collect()
    };
    let (a, b) = (words(a), words(b));
    if a.is_empty() || b.is_empty() {
        return a == b;
    }
    let shared = a.intersection(&b).count() as f64;
    shared / a.union(&b).count() as f64 >= 0.8
}

pub fn parse(text: &str) -> Vec<Op> {
    text.lines().filter_map(|line| serde_json::from_str(line).ok()).collect()
}

impl Deck {
    pub fn replay<'a>(ops: impl IntoIterator<Item = &'a Op>, weights: &Weights, retention: f64, offset: i64) -> Deck {
        let mut deck = Deck { weights: *weights, ..Deck::default() };
        for op in ops {
            match op {
                Op::Add { id, front, back, source, t } => {
                    deck.cards.retain(|card| card.id != *id);
                    deck.cards.push(Card { id: id.clone(), front: front.clone(), back: back.clone(), source: source.clone(), state: State::new(*t) });
                }
                Op::Review { id, rating, t } => {
                    if let (Some(card), Some(rating)) = (deck.find(id), Rating::from(*rating)) {
                        card.state = card.state.review(weights, retention, *t, offset, rating);
                        deck.reviews.push((*t, rating));
                        deck.first_review.entry(id.clone()).or_insert(*t);
                    }
                }
                Op::Reset { id, t } => {
                    if let Some(card) = deck.find(id) {
                        card.state = State::new(*t);
                    }
                }
                Op::Defer { id, days, t } => {
                    if let Some(card) = deck.find(id) {
                        card.state.due = t + days * crate::fsrs::DAY;
                    }
                }
                Op::Delete { id } => deck.cards.retain(|card| card.id != *id),
            }
        }
        deck
    }

    fn find(&mut self, id: &str) -> Option<&mut Card> {
        self.cards.iter_mut().find(|card| card.id == id)
    }

    pub fn get(&self, id: &str) -> Option<&Card> {
        self.cards.iter().find(|card| card.id == id)
    }

    pub fn introduced(&self, card: &Card) -> bool {
        self.first_review.contains_key(&card.id)
    }

    pub fn new_today(&self, now: i64, offset: i64) -> usize {
        self.first_review.values().filter(|t| day(**t, offset) == day(now, offset)).count()
    }

    fn may_show(&self, card: &Card, now: i64, offset: i64, new_per_day: usize) -> bool {
        card.state.due <= now && (self.first_review.contains_key(&card.id) || self.new_today(now, offset) < new_per_day)
    }

    pub fn next(&self, now: i64, offset: i64, new_per_day: usize) -> Option<&Card> {
        self.cards.iter().filter(|card| self.may_show(card, now, offset, new_per_day)).min_by_key(|card| card.state.due)
    }

    pub fn due(&self, now: i64, offset: i64, new_per_day: usize) -> usize {
        let new_left = new_per_day.saturating_sub(self.new_today(now, offset));
        let seen = self.cards.iter().filter(|card| card.state.due <= now && self.first_review.contains_key(&card.id)).count();
        let new = self.cards.iter().filter(|card| card.state.due <= now && !self.first_review.contains_key(&card.id)).count();
        seen + new.min(new_left)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsrs::DAY;

    #[test]
    fn fronts_alike_are_those_asking_the_same() {
        assert!(alike("What is a simplicial complex?", "what is a *simplicial complex*"));
        assert!(alike("In algorithm analysis, what does amortized time mean?", "In algorithm analysis what does _amortized_ time mean"));
        assert!(!alike("What is a simplicial complex?", "What is a simplicial map?"));
        assert!(!alike("What does the nerve theorem state?", "Who proved the nerve theorem?"));
    }

    fn add(id: &str) -> Op {
        Op::Add { id: id.into(), front: "Q".into(), back: "A".into(), source: None, t: 0 }
    }

    #[test]
    fn the_log_is_read_a_line_at_a_time_and_bad_lines_skipped() {
        let text = format!("{}\nnot json\n{}\n", serde_json::to_string(&add("a")).unwrap(), r#"{"review":{"id":"a","rating":4,"t":5}}"#);
        assert_eq!(parse(&text), vec![add("a"), Op::Review { id: "a".into(), rating: 4, t: 5 }]);
    }

    #[test]
    fn new_cards_wait_once_the_days_are_used_up() {
        let now = 100 * DAY;
        let ops = vec![add("a"), add("b"), Op::Review { id: "a".into(), rating: 1, t: now }];
        let deck = Deck::replay(&ops, &Weights::default(), 0.9, 0);
        assert!(deck.next(now, 0, 1).is_none(), "a was today's one new card, and isn't due again today");
        assert_eq!(deck.next(now, 0, 2).map(|card| card.id.as_str()), Some("b"));
        assert_eq!((deck.due(now, 0, 1), deck.due(now, 0, 2)), (0, 1));
    }

    #[test]
    fn deleted_and_deferred_cards_are_not_shown() {
        let now = 100 * DAY;
        let ops = vec![add("a"), add("b"), Op::Delete { id: "a".into() }, Op::Defer { id: "b".into(), days: 2, t: now }];
        let deck = Deck::replay(&ops, &Weights::default(), 0.9, 0);
        assert_eq!(deck.cards.len(), 1);
        assert!(deck.next(now, 0, 20).is_none());
        assert!(deck.next(now + 3 * DAY, 0, 20).is_some());
    }
}
