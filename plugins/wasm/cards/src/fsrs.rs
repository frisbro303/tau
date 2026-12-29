use std::ops::{Add, Div, Mul, Neg, Sub};

use serde::{Deserialize, Serialize};

pub const DAY: i64 = 86_400_000;
const ROLLOVER_HOURS: i64 = 4;

pub const DEFAULT: [f64; 21] = [
    0.212, 1.2931, 2.3065, 8.2956, 6.4133, 0.8334, 3.0194, 0.001, 1.8722, 0.1666, 0.796, 1.4835, 0.0614, 0.2629, 1.6483, 0.6014, 1.8729, 0.5425, 0.0912,
    0.0658, 0.1542,
];

pub const BOUNDS: [(f64, f64); 21] = [
    (0.001, 100.),
    (0.001, 100.),
    (0.001, 100.),
    (0.001, 100.),
    (1., 10.),
    (0.001, 4.),
    (0.001, 4.),
    (0.001, 0.75),
    (0., 4.5),
    (0., 0.8),
    (0.001, 3.5),
    (0.001, 5.),
    (0.001, 0.25),
    (0.001, 0.9),
    (0., 4.),
    (0., 1.),
    (1., 6.),
    (0., 2.),
    (0., 2.),
    (0., 0.8),
    (0.1, 0.8),
];

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Weights(pub [f64; 21]);

impl Default for Weights {
    fn default() -> Self {
        Weights(DEFAULT)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rating {
    Again = 1,
    Hard = 2,
    Good = 3,
    Easy = 4,
}

impl Rating {
    pub fn from(n: u8) -> Option<Rating> {
        [Rating::Again, Rating::Hard, Rating::Good, Rating::Easy].get(usize::from(n).checked_sub(1)?).copied()
    }

    fn n(self) -> f64 {
        self as u8 as f64
    }
}

pub trait Num: Copy + Add<Output = Self> + Sub<Output = Self> + Mul<Output = Self> + Div<Output = Self> + Neg<Output = Self> {
    fn c(value: f64) -> Self;
    fn v(self) -> f64;
    fn exp(self) -> Self;
    fn ln(self) -> Self;

    fn pow(self, by: Self) -> Self {
        (by * self.ln()).exp()
    }

    fn min(self, other: Self) -> Self {
        if self.v() <= other.v() { self } else { other }
    }

    fn max(self, other: Self) -> Self {
        if self.v() >= other.v() { self } else { other }
    }

    fn clamp(self, lo: f64, hi: f64) -> Self {
        self.max(Self::c(lo)).min(Self::c(hi))
    }
}

impl Num for f64 {
    fn c(value: f64) -> Self {
        value
    }
    fn v(self) -> f64 {
        self
    }
    fn exp(self) -> Self {
        f64::exp(self)
    }
    fn ln(self) -> Self {
        f64::ln(self)
    }
    fn pow(self, by: Self) -> Self {
        self.powf(by)
    }
}

pub struct Model<'a, T>(pub &'a [T; 21]);

impl<T: Num> Model<'_, T> {
    fn w(&self, i: usize) -> T {
        self.0[i]
    }

    fn decay(&self) -> T {
        -self.w(20)
    }

    fn factor(&self) -> T {
        T::c(0.9).pow(T::c(1.) / self.decay()) - T::c(1.)
    }

    pub fn retrievability(&self, elapsed: f64, stability: T) -> T {
        (T::c(1.) + self.factor() * T::c(elapsed.max(0.)) / stability).pow(self.decay())
    }

    pub fn interval(&self, retention: f64, stability: T) -> T {
        stability / self.factor() * (T::c(retention).pow(T::c(1.) / self.decay()) - T::c(1.))
    }

    fn raw_difficulty(&self, rating: Rating) -> T {
        self.w(4) - (self.w(5) * T::c(rating.n() - 1.)).exp() + T::c(1.)
    }

    fn next_difficulty(&self, difficulty: T, rating: Rating) -> T {
        let damped = difficulty - self.w(6) * T::c(rating.n() - 3.) * (T::c(10.) - difficulty) / T::c(9.);
        (self.w(7) * self.raw_difficulty(Rating::Easy) + (T::c(1.) - self.w(7)) * damped).clamp(1., 10.)
    }

    fn short_term(&self, stability: T, rating: Rating) -> T {
        let multiplier = (self.w(17) * (T::c(rating.n() - 3.) + self.w(18))).exp() * stability.pow(-self.w(19));
        stability * if rating == Rating::Again { multiplier } else { multiplier.max(T::c(1.)) }
    }

    fn recall(&self, difficulty: T, stability: T, r: T, rating: Rating) -> T {
        let bonus = match rating {
            Rating::Hard => self.w(15),
            Rating::Easy => self.w(16),
            _ => T::c(1.),
        };
        let grown = self.w(8).exp() * (T::c(11.) - difficulty) * stability.pow(-self.w(9)) * ((self.w(10) * (T::c(1.) - r)).exp() - T::c(1.));
        stability * (grown * bonus + T::c(1.))
    }

    fn forget(&self, difficulty: T, stability: T, r: T) -> T {
        let new = self.w(11) * difficulty.pow(-self.w(12)) * ((stability + T::c(1.)).pow(self.w(13)) - T::c(1.)) * (self.w(14) * (T::c(1.) - r)).exp();
        new.min(stability / (self.w(17) * self.w(18)).exp())
    }

    pub fn step(&self, was: Option<(T, T)>, elapsed: f64, rating: Rating) -> (T, T) {
        let Some((stability, difficulty)) = was else {
            return (self.w(rating as usize - 1).clamp(0.001, 36500.), self.raw_difficulty(rating).clamp(1., 10.));
        };
        let r = self.retrievability(elapsed, stability);
        let stability = if elapsed <= 0. {
            self.short_term(stability, rating)
        } else if rating == Rating::Again {
            self.forget(difficulty, stability, r)
        } else {
            self.recall(difficulty, stability, r, rating)
        };
        (stability.clamp(0.001, 36500.), self.next_difficulty(difficulty, rating))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub due: i64,
    pub stability: f64,
    pub difficulty: f64,
    pub last: i64,
}

impl State {
    pub fn new(now: i64) -> State {
        State { due: now, stability: 0., difficulty: 0., last: now }
    }

    pub fn review(self, weights: &Weights, retention: f64, now: i64, offset: i64, rating: Rating) -> State {
        let model = Model(&weights.0);
        let was = (self.difficulty != 0.).then_some((self.stability, self.difficulty));
        let (stability, difficulty) = model.step(was, days_between(self.last, now, offset) as f64, rating);
        let days = model.interval(retention, stability).max(1.);
        State { due: now + (days * DAY as f64).round() as i64, stability, difficulty, last: now }
    }
}

pub fn day(t: i64, offset: i64) -> i64 {
    (t + offset - ROLLOVER_HOURS * 3_600_000).div_euclid(DAY)
}

pub fn days_between(from: i64, to: i64, offset: i64) -> i64 {
    day(to, offset) - day(from, offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_card_is_scheduled_by_fsrs_from_its_first_rating() {
        let w = Weights::default();
        let start = 1_000 * DAY;
        let once = State::new(start).review(&w, 0.9, start, 0, Rating::Good);
        assert!(once.due >= start + DAY);
        let forgot = State::new(start).review(&w, 0.9, start, 0, Rating::Again);
        assert!(forgot.due >= start + DAY && forgot.due < once.due);
        let twice = once.review(&w, 0.9, once.due, 0, Rating::Good);
        assert!(twice.due - once.due > once.due - start);
    }

    #[test]
    fn easy_waits_longer_than_good() {
        let w = Weights::default();
        let start = 1_000 * DAY;
        let good = State::new(start).review(&w, 0.9, start, 0, Rating::Easy);
        let later = good.review(&w, 0.9, good.due, 0, Rating::Easy);
        let sooner = good.review(&w, 0.9, good.due, 0, Rating::Hard);
        assert!(later.due > sooner.due);
    }

    #[test]
    fn at_its_stability_a_card_is_recalled_nine_times_in_ten() {
        let w = Weights::default();
        let model = Model(&w.0);
        assert!((model.retrievability(7., 7.) - 0.9).abs() < 1e-9);
        assert!((model.interval(0.9, 7.) - 7.).abs() < 1e-9);
    }
}
