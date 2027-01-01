//! Keeps dragging smooth: watches how long moving pictures take and picks a lighter setting when
//! they are too slow. Pure bookkeeping, no graphics calls, so it is easy to test.

/// How a moving picture is drawn: samples per pixel, and picture size as a share of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    pub msaa: i32,
    pub scale: f32,
}

pub const LEVELS: [Level; 4] = [
    Level {
        msaa: 4,
        scale: 1.0,
    },
    Level {
        msaa: 2,
        scale: 1.0,
    },
    Level {
        msaa: 2,
        scale: 0.75,
    },
    Level {
        msaa: 1,
        scale: 0.6,
    },
];
/// Rough cost of each level against the first one; used to guess whether stepping up would fit.
const COST: [f32; 4] = [1.0, 0.70, 0.45, 0.25];
/// Slow pictures in a row before stepping down.
const SLOW: u32 = 4;
/// Quick pictures in a row before stepping up, at first and at most.
const QUICK: u32 = 40;
const QUICK_MOST: u32 = 1280;
/// A step up only counts as good after this many pictures without a step back down.
const PROOF: u32 = 120;
/// Seconds without a moving picture after which the next drag tries one level better, at first
/// and at most. Whatever made the machine slow may be over by then.
const REST: f32 = 3.0;
const REST_MOST: f32 = 60.0;

#[derive(Clone, Debug)]
pub struct Pace {
    level: usize,
    slow: u32,
    quick: u32,
    /// Quick pictures needed before the next step up. Doubles each time a step up fails.
    need: u32,
    /// Seconds at rest needed for a try. Doubles in the same way.
    rest: f32,
    /// Pictures since the last step up, while that step is still on trial.
    trial: Option<u32>,
    skip: u32,
}

impl Default for Pace {
    fn default() -> Self {
        Pace {
            level: 0,
            slow: 0,
            quick: 0,
            need: QUICK,
            rest: REST,
            trial: None,
            skip: 1,
        }
    }
}

impl Pace {
    pub fn level(&self) -> usize {
        self.level
    }

    fn go(&mut self, level: usize) {
        self.level = level.min(LEVELS.len() - 1);
        (self.slow, self.quick) = (0, 0);
        // The first picture at a new level also pays for making its buffers.
        self.skip = 1;
    }

    /// Call when moving pictures start again after `still` seconds without any.
    pub fn rested(&mut self, still: f32) {
        if self.level > 0 && still >= self.rest {
            self.go(self.level - 1);
            self.trial = Some(0);
        }
    }

    /// Tell it how long one moving picture took and which level it was drawn at.
    pub fn note(&mut self, ms: f32, level: usize, budget_ms: f32) {
        // Timings arrive a few pictures late; ones from before a change say nothing about now.
        if level != self.level || !ms.is_finite() || ms <= 0.0 {
            return;
        }
        if self.skip > 0 {
            self.skip -= 1;
            return;
        }
        if let Some(n) = &mut self.trial {
            *n += 1;
            if *n > PROOF {
                self.trial = None;
                (self.need, self.rest) = (QUICK, REST);
            }
        }
        if ms > budget_ms {
            self.quick = 0;
            self.slow += 1;
            let far_over = ms > 2.0 * budget_ms;
            if self.level + 1 < LEVELS.len() && (self.slow >= SLOW || (far_over && self.slow >= 2))
            {
                if self.trial.take().is_some() {
                    self.need = (self.need * 2).min(QUICK_MOST);
                    self.rest = (self.rest * 2.0).min(REST_MOST);
                }
                self.go(self.level + if far_over { 2 } else { 1 });
            }
            return;
        }
        self.slow = 0;
        if self.level == 0 {
            return;
        }
        let guess = ms * COST[self.level - 1] / COST[self.level];
        if guess < 0.7 * budget_ms {
            self.quick += 1;
            if self.quick >= self.need {
                self.go(self.level - 1);
                self.trial = Some(0);
            }
        } else {
            self.quick = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run `n` pictures on a machine where the best level takes `full` ms.
    fn run(p: &mut Pace, n: usize, full: impl Fn(usize) -> f32) -> (Vec<usize>, usize) {
        let mut seen = vec![];
        let mut changes = 0;
        for i in 0..n {
            let l = p.level();
            seen.push(l);
            p.note(full(i) * COST[l], l, 10.0);
            changes += (p.level() != l) as usize;
        }
        (seen, changes)
    }

    #[test]
    fn fast_machine_never_leaves_the_best_level() {
        let (seen, changes) = run(&mut Pace::default(), 2000, |i| {
            if i % 50 == 0 { 30.0 } else { 4.0 }
        });
        assert_eq!(changes, 0, "single slow pictures must not matter");
        assert!(seen.iter().all(|l| *l == 0));
    }

    #[test]
    fn slow_machine_steps_down_quickly_and_stays() {
        let mut p = Pace::default();
        let (seen, changes) = run(&mut p, 600, |_| 13.0);
        assert_eq!(*seen.last().unwrap(), 1);
        assert!(seen.iter().position(|l| *l == 1).unwrap() <= 6);
        assert_eq!(
            changes, 1,
            "13 ms at the best level never guesses back under the limit"
        );
        let mut p = Pace::default();
        let (seen, _) = run(&mut p, 60, |_| 35.0);
        assert_eq!(*seen.last().unwrap(), 3);
    }

    #[test]
    fn recovers_when_the_machine_gets_quicker() {
        let mut p = Pace::default();
        run(&mut p, 50, |_| 35.0);
        let (seen, _) = run(&mut p, 400, |_| 3.0);
        assert_eq!(*seen.last().unwrap(), 0);
    }

    #[test]
    fn a_misleading_guess_does_not_make_it_flicker() {
        // Level 1 looks very cheap here, but level 0 is always too slow.
        let mut p = Pace::default();
        let (mut changes, mut last) = (0, 0);
        for _ in 0..6000 {
            let l = p.level();
            p.note(if l == 0 { 14.0 } else { 3.0 }, l, 10.0);
            changes += (p.level() != l) as usize;
            last = p.level();
        }
        assert_eq!(last, 1);
        assert!(changes <= 17, "changed {changes} times in 6000 pictures");
    }

    #[test]
    fn a_short_hiccup_does_not_leave_it_on_a_lighter_level() {
        // 8 ms at the best level: fits the limit, but too close to it to step up during a drag.
        let mut p = Pace::default();
        run(&mut p, 10, |_| 13.0);
        assert_eq!(p.level(), 1);
        run(&mut p, 600, |_| 8.0);
        assert_eq!(p.level(), 1, "stays put while the drag goes on");
        p.rested(0.5);
        assert_eq!(p.level(), 1, "too short a rest");
        p.rested(4.0);
        let (seen, changes) = run(&mut p, 600, |_| 8.0);
        assert!(changes == 0 && seen.iter().all(|l| *l == 0));
    }

    #[test]
    fn a_slow_machine_is_not_tried_after_every_rest() {
        let mut p = Pace::default();
        run(&mut p, 50, |_| 13.0);
        let mut slow = 0;
        for _ in 0..100 {
            p.rested(5.0);
            slow += run(&mut p, 60, |_| 13.0)
                .0
                .iter()
                .filter(|l| **l == 0)
                .count();
        }
        assert!(slow > 0, "never tried");
        assert!(slow <= 10, "{slow} slow pictures in 100 drags");
        // A long break earns another try.
        p.rested(61.0);
        assert_eq!(p.level(), 0);
    }

    #[test]
    fn late_timings_from_another_level_are_ignored() {
        let mut p = Pace::default();
        for _ in 0..20 {
            p.note(50.0, 2, 10.0);
        }
        assert_eq!(p.level(), 0);
    }
}
