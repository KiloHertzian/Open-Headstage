//! The one button of a tracker: counts presses and says how long it is held.
//!
//! Times are in microseconds from any fixed start, such as power-on.

/// Held this long before it counts, so that a bounce counts once.
const BOUNCE_US: u64 = 10_000;
/// How long a counted press is shown on the light.
const SHOWN_US: u64 = 300_000;

/// Presses of one button.
#[derive(Debug, Clone, Default)]
pub struct Presses {
    down_since: Option<u64>,
    counted: bool,
    count: u8,
    counted_at: Option<u64>,
}

impl Presses {
    /// A button that has not been pressed.
    pub const fn new() -> Self {
        Self {
            down_since: None,
            counted: false,
            count: 0,
            counted_at: None,
        }
    }

    /// Takes the state of the button now. Call it often.
    pub fn poll(&mut self, down: bool, now_us: u64) {
        if !down {
            (self.down_since, self.counted) = (None, false);
            return;
        }
        let since = *self.down_since.get_or_insert(now_us);
        if !self.counted && now_us.saturating_sub(since) >= BOUNCE_US {
            self.counted = true;
            self.count = (self.count + 1) & 0x7F;
            self.counted_at = Some(now_us);
        }
    }

    /// Number of presses, 0 to 127, then 0 again. This is `centre` in a
    /// [`Message`](crate::Message).
    pub fn count(&self) -> u8 {
        self.count
    }

    /// A press was counted a moment ago.
    pub fn just_pressed(&self, now_us: u64) -> bool {
        self.counted_at
            .is_some_and(|at| now_us.saturating_sub(at) < SHOWN_US)
    }

    /// How long the button has been down, 0 when it is up.
    pub fn held_us(&self, now_us: u64) -> u64 {
        self.down_since
            .map_or(0, |since| now_us.saturating_sub(since))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_counts_once_after_ten_milliseconds() {
        let mut button = Presses::new();
        button.poll(true, 1_000);
        button.poll(true, 10_999);
        assert_eq!(button.count(), 0);
        button.poll(true, 11_000);
        button.poll(true, 500_000);
        assert_eq!(button.count(), 1);
        assert_eq!(button.held_us(500_000), 499_000);
        button.poll(false, 600_000);
        assert_eq!(button.held_us(600_000), 0);
    }

    #[test]
    fn a_bounce_does_not_count() {
        let mut button = Presses::new();
        for step in 0..100u64 {
            button.poll(step % 2 == 0, step * 4_000);
        }
        assert_eq!(button.count(), 0);
    }

    #[test]
    fn a_press_is_shown_for_a_moment() {
        let mut button = Presses::new();
        button.poll(true, 0);
        button.poll(true, 10_000);
        assert!(button.just_pressed(309_999));
        assert!(!button.just_pressed(310_000));
    }

    #[test]
    fn the_count_stays_in_seven_bits() {
        let mut button = Presses::new();
        for press in 0..128u64 {
            button.poll(true, press * 100_000);
            button.poll(true, press * 100_000 + 10_000);
            button.poll(false, press * 100_000 + 20_000);
        }
        assert_eq!(button.count(), 0);
    }
}
