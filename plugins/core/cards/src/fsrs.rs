use serde::{Deserialize, Serialize};

pub const DAY: i64 = 86_400_000;
const ROLLOVER_HOURS: i64 = 4;
const MINUTE: i64 = 60_000;
/// How long a card being learnt waits at each step: Good moves it on, and past the last it's learnt.
const LEARNING_STEPS: [i64; 2] = [MINUTE, 10 * MINUTE];

const W: [f64; 21] = [
    0.212, 1.2931, 2.3065, 8.2956, 6.4133, 0.8334, 3.0194, 0.001, 1.8722, 0.1666, 0.796, 1.4835, 0.0614, 0.2629, 1.6483, 0.6014, 1.8729, 0.5425, 0.0912,
    0.0658, 0.1542,
];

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

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub due: i64,
    pub stability: f64,
    pub difficulty: f64,
    pub last: i64,
    pub learning: Option<u8>,
}

impl State {
    pub fn new(now: i64) -> State {
        State { due: now, stability: 0., difficulty: 0., last: now, learning: Some(0) }
    }

    pub fn review(self, retention: f64, now: i64, offset: i64, rating: Rating) -> State {
        if let Some(step) = self.learning {
            let wait = |step: u8| LEARNING_STEPS[usize::from(step).min(LEARNING_STEPS.len() - 1)];
            let next = match rating {
                Rating::Easy => None,
                Rating::Again => Some((0, wait(0))),
                Rating::Hard => Some((step, wait(step) * 3 / 2)),
                Rating::Good => Some(step + 1).filter(|next| usize::from(*next) < LEARNING_STEPS.len()).map(|next| (next, wait(next))),
            };
            if let Some((step, wait)) = next {
                return State { due: now + wait, last: now, learning: Some(step), ..self };
            }
        }
        let (difficulty, stability) = if self.difficulty == 0. {
            (initial_difficulty(rating), W[rating as usize - 1])
        } else {
            let elapsed = days_between(self.last, now, offset) as f64;
            let r = retrievability(elapsed, self.stability);
            let stability = if elapsed <= 0. {
                short_term(self.stability, rating)
            } else if rating == Rating::Again {
                forget(self.difficulty, self.stability, r)
            } else {
                recall(self.difficulty, self.stability, r, rating)
            };
            (next_difficulty(self.difficulty, rating), stability.clamp(0.001, 36500.))
        };
        let days = (stability / factor() * (retention.powf(1. / decay()) - 1.)).max(1.);
        State { due: now + (days * DAY as f64).round() as i64, stability, difficulty, last: now, learning: None }
    }
}

pub fn day(t: i64, offset: i64) -> i64 {
    (t + offset - ROLLOVER_HOURS * 3_600_000).div_euclid(DAY)
}

pub fn days_between(from: i64, to: i64, offset: i64) -> i64 {
    day(to, offset) - day(from, offset)
}

fn decay() -> f64 {
    -W[20]
}

fn factor() -> f64 {
    0.9f64.powf(1. / decay()) - 1.
}

pub fn retrievability(elapsed: f64, stability: f64) -> f64 {
    (1. + factor() * elapsed.max(0.) / stability).powf(decay())
}

fn raw_difficulty(rating: Rating) -> f64 {
    W[4] - (W[5] * (rating.n() - 1.)).exp() + 1.
}

fn initial_difficulty(rating: Rating) -> f64 {
    raw_difficulty(rating).clamp(1., 10.)
}

fn next_difficulty(difficulty: f64, rating: Rating) -> f64 {
    let damped = difficulty - W[6] * (rating.n() - 3.) * (10. - difficulty) / 9.;
    (W[7] * raw_difficulty(Rating::Easy) + (1. - W[7]) * damped).clamp(1., 10.)
}

fn short_term(stability: f64, rating: Rating) -> f64 {
    let multiplier = (W[17] * (rating.n() - 3. + W[18])).exp() * stability.powf(-W[19]);
    stability * if rating == Rating::Again { multiplier } else { multiplier.max(1.) }
}

fn recall(difficulty: f64, stability: f64, r: f64, rating: Rating) -> f64 {
    let bonus = match rating {
        Rating::Hard => W[15],
        Rating::Easy => W[16],
        _ => 1.,
    };
    stability * (W[8].exp() * (11. - difficulty) * stability.powf(-W[9]) * ((W[10] * (1. - r)).exp() - 1.) * bonus + 1.)
}

fn forget(difficulty: f64, stability: f64, r: f64) -> f64 {
    let new = W[11] * difficulty.powf(-W[12]) * ((stability + 1.).powf(W[13]) - 1.) * (W[14] * (1. - r)).exp();
    new.min(stability / (W[17] * W[18]).exp())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_card_is_learnt_in_two_goods_then_scheduled() {
        let start = 1_000 * DAY;
        let once = State::new(start).review(0.9, start, 0, Rating::Good);
        assert_eq!((once.learning, once.due), (Some(1), start + 10 * MINUTE));
        let again = once.review(0.9, once.due, 0, Rating::Again);
        assert_eq!((again.learning, again.due), (Some(0), once.due + MINUTE));
        let twice = once.review(0.9, once.due, 0, Rating::Good);
        assert_eq!(twice.learning, None);
        assert!(twice.due >= start + DAY);
        let forgot = twice.review(0.9, twice.due, 0, Rating::Again);
        assert!(forgot.stability < twice.stability);
    }

    #[test]
    fn easy_waits_longer_than_good() {
        let start = 1_000 * DAY;
        let good = State::new(start).review(0.9, start, 0, Rating::Easy);
        let later = good.review(0.9, good.due, 0, Rating::Easy);
        let sooner = good.review(0.9, good.due, 0, Rating::Hard);
        assert!(later.due > sooner.due);
    }
}
