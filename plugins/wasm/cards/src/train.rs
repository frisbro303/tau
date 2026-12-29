#![allow(clippy::suspicious_arithmetic_impl)]

use std::collections::HashMap;
use std::ops::{Add, Div, Mul, Neg, Sub};

use crate::deck::Op;
use crate::fsrs::{BOUNDS, DEFAULT, Model, Num, Rating, Weights, days_between};

pub const LEAST: usize = 32;
pub const AGAIN_AFTER: usize = 20;
const STEPS: u32 = 300;
const RATE: f64 = 0.03;
const PRIOR: f64 = 8.;

#[derive(Clone, Copy, Debug)]
pub struct Dual {
    v: f64,
    g: [f64; 21],
}

impl Dual {
    fn of(v: f64) -> Dual {
        Dual { v, g: [0.; 21] }
    }

    fn map(self, v: f64, by: f64) -> Dual {
        let mut g = self.g;
        g.iter_mut().for_each(|g| *g *= by);
        Dual { v, g }
    }
}

impl Add for Dual {
    type Output = Dual;
    fn add(self, o: Dual) -> Dual {
        let mut g = self.g;
        g.iter_mut().zip(o.g).for_each(|(a, b)| *a += b);
        Dual { v: self.v + o.v, g }
    }
}

impl Sub for Dual {
    type Output = Dual;
    fn sub(self, o: Dual) -> Dual {
        self + -o
    }
}

impl Neg for Dual {
    type Output = Dual;
    fn neg(self) -> Dual {
        self.map(-self.v, -1.)
    }
}

impl Mul for Dual {
    type Output = Dual;
    fn mul(self, o: Dual) -> Dual {
        let mut g = self.g;
        g.iter_mut().zip(o.g).for_each(|(a, b)| *a = *a * o.v + self.v * b);
        Dual { v: self.v * o.v, g }
    }
}

impl Div for Dual {
    type Output = Dual;
    fn div(self, o: Dual) -> Dual {
        let mut g = self.g;
        g.iter_mut().zip(o.g).for_each(|(a, b)| *a = (*a * o.v - self.v * b) / (o.v * o.v));
        Dual { v: self.v / o.v, g }
    }
}

impl Num for Dual {
    fn c(value: f64) -> Self {
        Dual::of(value)
    }
    fn v(self) -> f64 {
        self.v
    }
    fn exp(self) -> Self {
        let e = self.v.exp();
        self.map(e, e)
    }
    fn ln(self) -> Self {
        self.map(self.v.ln(), 1. / self.v)
    }
}

/// Each card's reviews since it was last added or reset: days since the one before, and the rating.
pub type History = Vec<(f64, Rating)>;

pub fn histories(ops: &[Op], offset: i64) -> Vec<History> {
    let mut open: HashMap<&str, (i64, History)> = HashMap::new();
    let mut done = vec![];
    for op in ops {
        match op {
            Op::Add { id, .. } | Op::Delete { id } => done.extend(open.remove(id.as_str()).map(|(_, history)| history)),
            Op::Reset { id, .. } => done.extend(open.remove(id.as_str()).map(|(_, history)| history)),
            Op::Review { id, rating, t } => {
                let Some(rating) = Rating::from(*rating) else { continue };
                let (last, history) = open.entry(id.as_str()).or_insert((*t, vec![]));
                history.push((days_between(*last, *t, offset) as f64, rating));
                *last = *t;
            }
            Op::Defer { .. } => {}
        }
    }
    done.extend(open.into_values().map(|(_, history)| history));
    done.retain(|history| history.len() > 1);
    done
}

/// How many reviews there are to learn from: those after a day or more, of a card seen before.
pub fn scored(histories: &[History]) -> usize {
    histories.iter().map(|history| history.iter().skip(1).filter(|(elapsed, _)| *elapsed > 0.).count()).sum()
}

fn loss<T: Num>(w: &[T; 21], histories: &[History]) -> (T, usize) {
    let model = Model(w);
    let mut total = T::c(0.);
    let mut n = 0;
    for history in histories {
        let mut state = None;
        for &(elapsed, rating) in history {
            if let Some((stability, _)) = state.filter(|_| elapsed > 0.) {
                let p = model.retrievability(elapsed, stability).clamp(1e-4, 1. - 1e-4);
                total = total - if rating == Rating::Again { (T::c(1.) - p).ln() } else { p.ln() };
                n += 1;
            }
            state = Some(model.step(state, elapsed, rating));
        }
    }
    (total, n)
}

fn objective<T: Num>(w: &[T; 21], histories: &[History]) -> T {
    let (total, n) = loss(w, histories);
    let mut prior = T::c(0.);
    for (i, (lo, hi)) in BOUNDS.iter().enumerate() {
        let off = (w[i] - T::c(DEFAULT[i])) / T::c((hi - lo) / PRIOR);
        prior = prior + off * off;
    }
    (total + prior * T::c(0.5)) / T::c(n.max(1) as f64)
}

/// The log loss per review of `w` on what was reviewed.
pub fn log_loss(w: &Weights, histories: &[History]) -> f64 {
    let (total, n) = loss(&w.0, histories);
    total / n.max(1) as f64
}

pub struct Training {
    pub histories: Vec<History>,
    pub reviews: usize,
    w: [f64; 21],
    m: [f64; 21],
    s: [f64; 21],
    pub step: u32,
}

impl Training {
    pub fn new(histories: Vec<History>, from: &Weights) -> Training {
        let reviews = scored(&histories);
        Training { histories, reviews, w: from.0, m: [0.; 21], s: [0.; 21], step: 0 }
    }

    pub fn done(&self) -> bool {
        self.step >= STEPS
    }

    pub fn advance(&mut self, steps: u32) {
        for _ in 0..steps {
            if self.done() {
                return;
            }
            self.step += 1;
            let mut w = [Dual::of(0.); 21];
            for (i, dual) in w.iter_mut().enumerate() {
                dual.v = self.w[i];
                dual.g[i] = 1.;
            }
            let g = objective(&w, &self.histories).g;
            let rate = RATE * (1. - 0.9 * f64::from(self.step) / f64::from(STEPS));
            let t = f64::from(self.step) as i32;
            for i in 0..21 {
                if !g[i].is_finite() {
                    continue;
                }
                self.m[i] = 0.9 * self.m[i] + 0.1 * g[i];
                self.s[i] = 0.999 * self.s[i] + 0.001 * g[i] * g[i];
                let m = self.m[i] / (1. - 0.9f64.powi(t));
                let s = self.s[i] / (1. - 0.999f64.powi(t));
                self.w[i] = (self.w[i] - rate * m / (s.sqrt() + 1e-8)).clamp(BOUNDS[i].0, BOUNDS[i].1);
            }
        }
    }

    /// What it learnt, if it predicts what was reviewed better than what it started from.
    pub fn learnt(&self, from: &Weights) -> Option<Weights> {
        let learnt = Weights(self.w);
        (log_loss(&learnt, &self.histories) < log_loss(from, &self.histories)).then_some(learnt)
    }

    /// Steps a slice takes: about the same work, however many reviews there are.
    pub fn slice(&self) -> u32 {
        let reviews: usize = self.histories.iter().map(Vec::len).sum();
        (20_000 / reviews.max(1)).clamp(1, 40) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsrs::DAY;

    fn review(id: &str, rating: u8, day: i64) -> Op {
        Op::Review { id: id.into(), rating, t: day * DAY + DAY / 2 }
    }

    #[test]
    fn the_gradient_is_the_slope_of_the_loss() {
        let histories =
            vec![vec![(0., Rating::Good), (3., Rating::Good), (9., Rating::Again), (1., Rating::Hard)], vec![(0., Rating::Again), (1., Rating::Good)]];
        let mut w = [Dual::of(0.); 21];
        for (i, dual) in w.iter_mut().enumerate() {
            dual.v = DEFAULT[i] + 0.01;
            dual.g[i] = 1.;
        }
        let analytic = objective(&w, &histories).g;
        for i in [0, 2, 8, 10, 14, 20] {
            let h = 1e-6;
            let mut up = DEFAULT.map(|w| w + 0.01);
            let mut down = up;
            up[i] += h;
            down[i] -= h;
            let numeric = (objective(&up, &histories) - objective(&down, &histories)) / (2. * h);
            assert!((analytic[i] - numeric).abs() < 1e-4 * (1. + numeric.abs()), "w{i}: {} vs {numeric}", analytic[i]);
        }
    }

    #[test]
    fn histories_restart_at_a_reset_and_skip_cards_reviewed_once() {
        let ops = [review("a", 3, 0), review("a", 3, 2), Op::Reset { id: "a".into(), t: 3 * DAY }, review("a", 1, 4), review("a", 3, 6), review("b", 3, 0)];
        let got = histories(&ops, 0);
        assert_eq!(got.len(), 2);
        assert!(got.contains(&vec![(0., Rating::Good), (2., Rating::Good)]));
        assert!(got.contains(&vec![(0., Rating::Again), (2., Rating::Good)]));
    }

    #[test]
    fn it_learns_that_this_reader_forgets_faster() {
        let mut histories = vec![];
        for _ in 0..40 {
            histories.push(vec![(0., Rating::Good), (3., Rating::Again), (1., Rating::Good), (3., Rating::Again)]);
            histories.push(vec![(0., Rating::Good), (1., Rating::Good), (3., Rating::Again)]);
        }
        let from = Weights::default();
        let mut training = Training::new(histories, &from);
        while !training.done() {
            let slice = training.slice();
            training.advance(slice);
        }
        let learnt = training.learnt(&from).expect("it does better");
        assert!(learnt.0[2] < from.0[2], "a Good first rating holds for less");
    }
}
