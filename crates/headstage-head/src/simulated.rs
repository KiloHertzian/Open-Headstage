//! Scripted turns, for tests and for trying the sound without a tracker.

use std::time::{Duration, Instant};

use crate::head::Reading;
use crate::pose::Quat;
use crate::tracking::Source;

/// Readings a second.
const RATE: f64 = 240.0;

/// A head that follows a script and starts again at its end.
#[derive(Debug, Clone)]
pub struct Simulated {
    /// (seconds, turn in degrees, positive to the left), times going up.
    script: Vec<(f64, f32)>,
    started: Option<Instant>,
    sent: u64,
}

impl Simulated {
    /// The head moves smoothly from each point of `script` to the next.
    pub fn new(script: Vec<(f64, f32)>) -> Self {
        Self {
            script,
            started: None,
            sent: 0,
        }
    }

    /// Look left, front, right, front, over 12 seconds.
    pub fn look_around() -> Self {
        Self::new(vec![
            (0.0, 0.0),
            (2.0, 0.0),
            (3.0, 45.0),
            (5.0, 45.0),
            (6.0, 0.0),
            (8.0, 0.0),
            (9.0, -45.0),
            (11.0, -45.0),
            (12.0, 0.0),
        ])
    }

    /// The turn at this time.
    pub fn turn_at(&self, seconds: f64) -> f32 {
        let Some(&(end, last)) = self.script.last() else {
            return 0.0;
        };
        let t = if end > 0.0 { seconds % end } else { 0.0 };
        let Some(next) = self.script.iter().position(|&(at, _)| at > t) else {
            return last;
        };
        if next == 0 {
            return self.script[0].1;
        }
        let ((from_time, from), (to_time, to)) = (self.script[next - 1], self.script[next]);
        let part = ((t - from_time) / (to_time - from_time)) as f32;
        from + (to - from) * part * part * (3.0 - 2.0 * part)
    }

    fn reading_at(&self, seconds: f64) -> Reading {
        Reading {
            orientation: Quat::from_angles(self.turn_at(seconds), 0.0, 0.0),
            time: seconds,
            recentre: false,
            restarted: false,
            centred: false,
        }
    }
}

impl Source for Simulated {
    fn read(&mut self, wait: Duration, each: &mut dyn FnMut(Reading)) {
        std::thread::sleep(wait.min(Duration::from_secs_f64(1.0 / RATE)));
        let started = *self.started.get_or_insert_with(Instant::now);
        let due = (started.elapsed().as_secs_f64() * RATE) as u64;
        // After a long stall only the newest readings matter.
        self.sent = self.sent.max(due.saturating_sub(24));
        while self.sent <= due {
            each(self.reading_at(self.sent as f64 / RATE));
            self.sent += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_is_followed_smoothly_and_repeats() {
        let head = Simulated::look_around();
        for (at, turn) in [(0.0, 0.0), (2.5, 22.5), (4.0, 45.0), (10.0, -45.0)] {
            assert!((head.turn_at(at) - turn).abs() < 0.01, "at {at}");
            assert!(
                (head.turn_at(at + 12.0) - turn).abs() < 0.01,
                "at {at} again"
            );
        }
        let mut last = head.turn_at(0.0);
        for i in 1..(24.0 * RATE) as u32 {
            let now = head.turn_at(f64::from(i) / RATE);
            assert!((now - last).abs() < 0.3, "{i}: {last} to {now}");
            last = now;
        }
    }

    #[test]
    fn an_empty_script_looks_ahead() {
        assert_eq!(Simulated::new(Vec::new()).turn_at(3.0), 0.0);
    }
}
