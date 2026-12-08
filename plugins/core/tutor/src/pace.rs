//! Time: how long the user takes over each kind of card, learned from the review log, and what
//! fits in the time they've set aside for a day: the reviews due, likeliest forgotten first, and
//! a new concept only while there's room for it today and its reviews fit the days after.

use std::collections::BTreeMap;

use crate::course::{Course, Kind, day};
use crate::fsrs::Fsrs;

/// A gap between two reviews longer than this is a break, not time on the second card.
const BREAK: i64 = 10 * 60_000;
/// How long each takes, in seconds, till the log says otherwise.
const RECALL: f64 = 20.;
const PROBLEM: f64 = 240.;
const WRITE: f64 = 180.;
pub const SLIDE: f64 = 120.;
/// How many days ahead the reviews are forecast, and how much of a day they may take.
const AHEAD: i64 = 7;
const SHARE: f64 = 0.8;
/// How many timed reviews of a kind outweigh its default.
const TRUST: f64 = 5.;

/// Seconds a card of each kind takes the user.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pace {
    pub recall: f64,
    pub problem: f64,
    pub write: f64,
}

impl Default for Pace {
    fn default() -> Self {
        Pace { recall: RECALL, problem: PROBLEM, write: WRITE }
    }
}

impl Pace {
    pub fn of(&self, kind: Kind) -> f64 {
        match kind {
            Kind::Recall => self.recall,
            Kind::Problem => self.problem,
            Kind::Write => self.write,
        }
    }

    /// From the log: each review timed by the one before it, if that was moments before, and
    /// each kind's mean drawn toward its default till there are enough.
    pub fn learned(courses: &[Course]) -> Pace {
        let mut all: Vec<(i64, Kind)> =
            courses.iter().flat_map(|course| course.reviews.iter().filter(|review| review.via.is_none()).filter_map(|review| Some((review.at, course.card(&review.card)?.1.kind)))).collect();
        all.sort_by_key(|(at, _)| *at);
        let mut timed: BTreeMap<u8, (f64, f64)> = BTreeMap::new();
        for pair in all.windows(2) {
            let gap = pair[1].0 - pair[0].0;
            if (1_000..BREAK).contains(&gap) {
                let sum = timed.entry(pair[1].1 as u8).or_default();
                (sum.0, sum.1) = (sum.0 + gap as f64 / 1000., sum.1 + 1.);
            }
        }
        let default = Pace::default();
        let mean = |kind: Kind| {
            let (sum, count) = timed.get(&(kind as u8)).copied().unwrap_or_default();
            (sum + TRUST * default.of(kind)) / (count + TRUST)
        };
        Pace { recall: mean(Kind::Recall), problem: mean(Kind::Problem), write: mean(Kind::Write) }
    }

    /// The seconds the concepts at `concepts` take the first time, with their slide if it's
    /// to be read.
    pub fn lesson(&self, course: &Course, concepts: &[usize], slide: bool) -> f64 {
        let cards: f64 = concepts.iter().filter_map(|&at| course.concepts[at].cards.first()).map(|card| self.of(card.kind)).sum();
        if slide { SLIDE + cards } else { cards }
    }

    pub fn card(&self, course: &Course, key: &str) -> f64 {
        course.card(key).map_or(self.recall, |(_, card)| self.of(card.kind))
    }
}

/// Seconds spent studying on `today`, as the log has it, and the slides read.
pub fn spent(courses: &[Course], pace: &Pace, today: i64, offset: i32, slides: usize) -> f64 {
    let mut done: Vec<(i64, f64)> = courses
        .iter()
        .flat_map(|course| course.reviews.iter().filter(|review| review.via.is_none() && day(review.at, offset) == today).map(|review| (review.at, pace.card(course, &review.card))))
        .collect();
    done.sort_by_key(|(at, _)| *at);
    let mut seconds = slides as f64 * SLIDE;
    let mut before: Option<i64> = None;
    for (at, guess) in done {
        seconds += match before {
            Some(was) if at - was < BREAK => (at - was) as f64 / 1000.,
            _ => guess,
        };
        before = Some(at);
    }
    seconds
}

/// What's due today, likeliest forgotten first, each with how long it takes.
pub fn due(courses: &[Course], pace: &Pace, today: i64) -> Vec<(String, String, f64)> {
    let mut due: Vec<(f64, String, String, f64)> = courses
        .iter()
        .flat_map(|course| course.due(today).into_iter().map(|(odds, key)| (odds, course.folder.clone(), key.clone(), pace.card(course, &key))))
        .collect();
    due.sort_by(|a, b| a.0.total_cmp(&b.0));
    due.into_iter().map(|(_, folder, key, seconds)| (folder, key, seconds)).collect()
}

/// The reviews due that fit in `left` seconds.
pub fn fitting(due: &[(String, String, f64)], left: f64) -> usize {
    let mut used = 0.;
    due.iter()
        .take_while(|(.., seconds)| {
            used += seconds;
            used <= left
        })
        .count()
}

/// Seconds a day the reviews ahead take, on average over the next week: what's learned now,
/// as each concept falls due (its later reviews, a good guess at, too), a card of it at a time.
pub fn ahead(courses: &[Course], pace: &Pace, today: i64) -> f64 {
    let fsrs = Fsrs::default();
    let mut seconds = 0.;
    for course in courses {
        for concept in &course.concepts {
            let Some(state) = course.states.get(&concept.id) else { continue };
            let each = concept.cards.iter().map(|card| pace.of(card.kind)).sum::<f64>() / concept.cards.len().max(1) as f64;
            let mut due = state.due_day.max(today + 1);
            let mut stability = state.memory.stability;
            while due <= today + AHEAD {
                seconds += each;
                stability *= 2.5;
                due += i64::from(fsrs.interval(stability).max(1));
            }
        }
    }
    seconds / AHEAD as f64
}

/// Whether a new concept taking `seconds` fits: in what's left today after the reviews, and
/// while the days ahead's reviews leave room in them.
pub fn room(left: f64, seconds: f64, ahead: f64, budget: f64) -> bool {
    seconds <= left && ahead <= SHARE * budget
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::course::{Card, Concept, DAY, Review};

    fn course(reviews: Vec<(&str, i64)>) -> Course {
        let card = |id: &str, kind: Kind| Card { id: id.into(), kind, q: "q".into(), a: "a".into(), ..Card::default() };
        let concept = Concept { id: "c".into(), title: "C".into(), cites: vec![], cards: vec![card("r", Kind::Recall), card("p", Kind::Problem)], ..Concept::default() };
        let mut course = Course { folder: "f".into(), concepts: vec![concept], ..Course::default() };
        course.reviews = reviews.into_iter().map(|(card, at)| Review { card: format!("c/{card}"), at, grade: 3, score: None, via: None }).collect();
        course.replay(0);
        course
    }

    #[test]
    fn the_pace_is_learned_from_the_gaps_between_reviews_and_breaks_are_left_out() {
        let at = 100 * DAY + 10 * 3_600_000;
        let courses = [course(vec![("r", at), ("p", at + 600_000 - 1), ("r", at + 3_600_000)])];
        let pace = Pace::learned(&courses);
        assert!((pace.problem - (5. * PROBLEM + 600.) / 6.).abs() < 0.01, "{pace:?}");
        assert_eq!(pace.recall, RECALL, "an hour's gap is a break");
        let spent = spent(&courses, &pace, day(at, 0), 0, 1);
        assert!((spent - (SLIDE + RECALL + 600. + RECALL)).abs() < 0.01, "{spent}");
    }

    #[test]
    fn what_fits_is_taken_in_order() {
        let due = vec![("f".into(), "a".into(), 20.), ("f".into(), "b".into(), 240.), ("f".into(), "c".into(), 20.)];
        assert_eq!((fitting(&due, 30.), fitting(&due, 260.), fitting(&due, 0.)), (1, 2, 0));
    }
}
