use std::collections::{HashMap, HashSet};

use crate::deck::Deck;
use crate::fsrs::{Model, Rating, day, days_between};

pub struct Summary {
    pub total: usize,
    pub due: usize,
    pub today: usize,
    pub new: usize,
    pub streak: usize,
    pub retained: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Counts {
    pub again: usize,
    pub hard: usize,
    pub good: usize,
    pub easy: usize,
}

impl Counts {
    pub fn total(&self) -> usize {
        self.again + self.hard + self.good + self.easy
    }

    fn add(&mut self, rating: Rating) {
        match rating {
            Rating::Again => self.again += 1,
            Rating::Hard => self.hard += 1,
            Rating::Good => self.good += 1,
            Rating::Easy => self.easy += 1,
        }
    }
}

pub fn summary(deck: &Deck, now: i64, offset: i64, new_per_day: usize) -> Summary {
    let (unlearnt, reviewed): (Vec<_>, Vec<_>) = deck.cards.iter().partition(|card| card.state.difficulty == 0.);
    let retained = (!reviewed.is_empty()).then(|| {
        let sum: f64 = reviewed
            .iter()
            .map(|card| Model(&deck.weights.0).retrievability(days_between(card.state.last, now, offset).max(0) as f64, card.state.stability))
            .sum();
        (100. * sum / reviewed.len() as f64).round() as u32
    });
    Summary {
        total: deck.cards.len(),
        due: deck.due(now, offset, new_per_day),
        today: deck.reviews.iter().filter(|(t, _)| day(*t, offset) == day(now, offset)).count(),
        new: unlearnt.len(),
        streak: streak(deck, now, offset),
        retained,
    }
}

fn streak(deck: &Deck, now: i64, offset: i64) -> usize {
    let days: HashSet<i64> = deck.reviews.iter().map(|(t, _)| day(*t, offset)).collect();
    let today = day(now, offset);
    let mut at = if days.contains(&today) { today } else { today - 1 };
    let mut streak = 0;
    while days.contains(&at) {
        streak += 1;
        at -= 1;
    }
    streak
}

pub fn history(deck: &Deck, now: i64, offset: i64, days: i64) -> Vec<(i64, Counts)> {
    let mut by_day: HashMap<i64, Counts> = HashMap::new();
    for (t, rating) in &deck.reviews {
        by_day.entry(day(*t, offset)).or_default().add(*rating);
    }
    let today = day(now, offset);
    (0..days).map(|k| today - (days - 1) + k).map(|at| (at, by_day.get(&at).copied().unwrap_or_default())).collect()
}

pub fn forecast(deck: &Deck, now: i64, offset: i64, days: i64) -> Vec<(i64, usize)> {
    let today = day(now, offset);
    let mut by_day: HashMap<i64, usize> = HashMap::new();
    for card in deck.cards.iter().filter(|card| deck.introduced(card)) {
        *by_day.entry(day(card.state.due, offset).max(today)).or_default() += 1;
    }
    (0..days).map(|k| today + k).map(|at| (at, by_day.get(&at).copied().unwrap_or_default())).collect()
}

pub fn totals(history: &[(i64, Counts)]) -> Counts {
    history.iter().fold(Counts::default(), |all, (_, counts)| Counts {
        again: all.again + counts.again,
        hard: all.hard + counts.hard,
        good: all.good + counts.good,
        easy: all.easy + counts.easy,
    })
}

pub fn day_month(day: i64) -> String {
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{d:02}/{m:02}")
}

pub fn days_label(days: i64, ahead: bool) -> String {
    match (days, ahead) {
        (365, false) => "Last year".into(),
        (365, true) => "Next year".into(),
        (days, false) => format!("Last {days} days"),
        (days, true) => format!("Next {days} days"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deck::Op;
    use crate::fsrs::DAY;

    #[test]
    fn days_are_told_as_day_and_month() {
        assert_eq!(day_month(0), "01/01");
        assert_eq!(day_month(20_814), "27/12");
    }

    #[test]
    fn the_streak_counts_back_from_today_or_yesterday() {
        let now = 1_000 * DAY + 12 * 3_600_000;
        let add = Op::Add { id: "a".into(), front: "Q".into(), back: "A".into(), source: None, t: 0 };
        let review = |days: i64| Op::Review { id: "a".into(), rating: 3, t: now - days * DAY };
        let deck = Deck::replay(&[add.clone(), review(1), review(2), review(4)], &crate::fsrs::Weights::default(), 0.9, 0);
        assert_eq!(streak(&deck, now, 0), 2);
        let deck = Deck::replay(&[add, review(0), review(1)], &crate::fsrs::Weights::default(), 0.9, 0);
        assert_eq!(streak(&deck, now, 0), 2);
        let history = history(&deck, now, 0, 7);
        assert_eq!((history.len(), totals(&history).good), (7, 2));
    }
}
