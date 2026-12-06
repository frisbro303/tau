pub const WEIGHTS: [f64; 21] = [
    0.212, 1.2931, 2.3065, 8.2956, 6.4133, 0.8334, 3.0194, 0.001, 1.8722, 0.1666, 0.796, 1.4835, 0.0614, 0.2629, 1.6483, 0.6014, 1.8729, 0.5425,
    0.0912, 0.0658, 0.1542,
];

pub const RETENTION: f64 = 0.9;
pub const MAX_INTERVAL: u32 = 36500;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Grade {
    Again = 1,
    Hard = 2,
    Good = 3,
    Easy = 4,
}

impl Grade {
    pub fn from_number(number: u8) -> Option<Grade> {
        Some(match number {
            1 => Grade::Again,
            2 => Grade::Hard,
            3 => Grade::Good,
            4 => Grade::Easy,
            _ => return None,
        })
    }

}

impl From<Grade> for f64 {
    fn from(grade: Grade) -> f64 {
        grade as u8 as f64
    }
}

/// A grader's score out of 100 as a rating, 1 to 4: under half is forgotten (again); from there
/// it runs smoothly from hard (50) through good (75) to easy (100).
pub fn rating(score: f64) -> f64 {
    if score < 50.0 { 1.0 } else { (2.0 + 2.0 * (score - 50.0) / 50.0).clamp(2.0, 4.0) }
}

/// Forgotten: rated again.
fn lapsed(rating: f64) -> bool {
    rating < 1.5
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Memory {
    pub stability: f64,
    pub difficulty: f64,
}

pub struct Fsrs {
    w: [f64; 21],
}

impl Default for Fsrs {
    fn default() -> Self {
        Fsrs { w: WEIGHTS }
    }
}

impl Fsrs {
    fn decay(&self) -> f64 {
        -self.w[20]
    }

    fn factor(&self) -> f64 {
        RETENTION.powf(1.0 / self.decay()) - 1.0
    }

    pub fn retrievability(&self, days: f64, stability: f64) -> f64 {
        (1.0 + self.factor() * days.max(0.0) / stability).powf(self.decay())
    }

    pub fn interval(&self, stability: f64) -> u32 {
        let days = stability / self.factor() * (RETENTION.powf(1.0 / self.decay()) - 1.0);
        (days.round() as u32).clamp(1, MAX_INTERVAL)
    }

    /// The first stability, between the weights of the grades either side of `rating`
    /// (geometrically).
    fn initial_stability(&self, rating: f64) -> f64 {
        if lapsed(rating) {
            return self.w[0].max(0.001);
        }
        let rating = rating.clamp(2.0, 4.0);
        let (low, high) = (rating.floor(), rating.ceil());
        let (a, b) = (self.w[low as usize - 1].max(0.001), self.w[high as usize - 1].max(0.001));
        (a.ln() + (b.ln() - a.ln()) * (rating - low)).exp()
    }

    fn initial_difficulty(&self, rating: f64) -> f64 {
        self.w[4] - (self.w[5] * (rating - 1.0)).exp() + 1.0
    }

    fn next_difficulty(&self, difficulty: f64, rating: f64) -> f64 {
        let delta = -self.w[6] * (rating - 3.0);
        let damped = difficulty + delta * (10.0 - difficulty) / 9.0;
        let reverted = self.w[7] * self.initial_difficulty(4.0) + (1.0 - self.w[7]) * damped;
        reverted.clamp(1.0, 10.0)
    }

    /// Recalled: the hard penalty and the easy bonus fade in between the grades.
    fn recalled(&self, memory: Memory, r: f64, rating: f64) -> f64 {
        let hard = if rating < 3.0 { self.w[15].powf(3.0 - rating.max(2.0)) } else { 1.0 };
        let easy = if rating > 3.0 { self.w[16].powf(rating.min(4.0) - 3.0) } else { 1.0 };
        let grows = self.w[8].exp() * (11.0 - memory.difficulty) * memory.stability.powf(-self.w[9]) * ((self.w[10] * (1.0 - r)).exp() - 1.0);
        memory.stability * (1.0 + grows * hard * easy)
    }

    fn forgot(&self, memory: Memory, r: f64) -> f64 {
        let long = self.w[11]
            * memory.difficulty.powf(-self.w[12])
            * ((memory.stability + 1.0).powf(self.w[13]) - 1.0)
            * (self.w[14] * (1.0 - r)).exp();
        let short = memory.stability / (self.w[17] * self.w[18]).exp();
        long.min(short)
    }

    fn same_day(&self, memory: Memory, rating: f64) -> f64 {
        let mut grows = (self.w[17] * (rating - 3.0 + self.w[18])).exp() * memory.stability.powf(-self.w[19]);
        if rating >= 3.0 {
            grows = grows.max(1.0);
        }
        memory.stability * grows
    }

    /// A first review, rated 1 to 4 (a grade, or a score's rating).
    pub fn first(&self, rating: impl Into<f64>) -> Memory {
        let rating = rating.into();
        Memory { stability: self.initial_stability(rating), difficulty: self.initial_difficulty(rating).clamp(1.0, 10.0) }
    }

    pub fn next(&self, memory: Memory, days: u32, rating: impl Into<f64>) -> Memory {
        let rating = rating.into();
        let difficulty = self.next_difficulty(memory.difficulty, rating);
        let stability = if days == 0 {
            self.same_day(memory, rating)
        } else {
            let r = self.retrievability(days as f64, memory.stability);
            if lapsed(rating) { self.forgot(memory, r) } else { self.recalled(memory, r, rating) }
        };
        Memory { stability: stability.clamp(0.001, 36500.0), difficulty }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_its_stability_a_memory_is_recalled_nine_times_in_ten() {
        let fsrs = Fsrs::default();
        assert!((fsrs.retrievability(10.0, 10.0) - 0.9).abs() < 1e-9);
        assert!((fsrs.retrievability(0.0, 10.0) - 1.0).abs() < 1e-9);
        assert_eq!(fsrs.interval(10.0), 10);
        assert_eq!(fsrs.interval(0.2), 1);
    }

    #[test]
    fn a_first_review_takes_its_weights() {
        let fsrs = Fsrs::default();
        let good = fsrs.first(Grade::Good);
        assert!((good.stability - 2.3065).abs() < 1e-9);
        assert!((good.difficulty - (6.4133 - (0.8334f64 * 2.0).exp() + 1.0)).abs() < 1e-9);
        assert!(fsrs.first(Grade::Again).difficulty > good.difficulty);
    }

    #[test]
    fn good_grows_again_shrinks_and_easier_is_further() {
        let fsrs = Fsrs::default();
        let memory = fsrs.first(Grade::Good);
        let good = fsrs.next(memory, 3, Grade::Good);
        let again = fsrs.next(memory, 3, Grade::Again);
        let easy = fsrs.next(memory, 3, Grade::Easy);
        let hard = fsrs.next(memory, 3, Grade::Hard);
        assert!(good.stability > memory.stability && again.stability < memory.stability);
        assert!(hard.stability < good.stability && good.stability < easy.stability);
        assert!(again.difficulty > memory.difficulty && easy.difficulty < memory.difficulty);
    }

    #[test]
    fn a_score_rates_smoothly_between_the_grades() {
        let fsrs = Fsrs::default();
        assert_eq!((rating(30.0), rating(50.0), rating(75.0), rating(100.0)), (1.0, 2.0, 3.0, 4.0));
        let memory = fsrs.first(Grade::Good);
        let at = |score: f64| fsrs.next(memory, 3, rating(score)).stability;
        assert!(at(60.0) < at(70.0) && at(70.0) < at(80.0) && at(80.0) < at(95.0));
        assert!((at(75.0) - fsrs.next(memory, 3, Grade::Good).stability).abs() < 1e-9);
        assert!((fsrs.first(rating(75.0)).stability - fsrs.first(Grade::Good).stability).abs() < 1e-9);
        assert!(fsrs.first(rating(85.0)).stability > fsrs.first(Grade::Good).stability);
    }

    #[test]
    fn the_same_day_good_never_shrinks_and_again_does() {
        let fsrs = Fsrs::default();
        let memory = fsrs.first(Grade::Again);
        assert!(fsrs.next(memory, 0, Grade::Good).stability >= memory.stability);
        let learned = Memory { stability: 5.0, difficulty: 5.0 };
        assert!(fsrs.next(learned, 0, Grade::Again).stability < 5.0);
    }
}
