//! Newest wins: which readings the dongle passes on.
//!
//! The band numbers its readings with the message's `counter` (0 to 16383,
//! then 0 again). A repeat and a reading older than the last one are dropped.
//! Two things start the numbering anew: another `session` (the band was
//! switched off and on) and half a second without a reading.

/// After this long without a reading, any number is new.
pub const START_OVER_US: u64 = 500_000;
/// The counter has 14 bits.
const COUNTER_MASK: u16 = 0x3FFF;

/// The last reading that was passed on.
#[derive(Debug, Clone, Default)]
pub struct Sequence {
    last: Option<(u16, u16, u64)>,
}

impl Sequence {
    pub const fn new() -> Self {
        Self { last: None }
    }

    /// True when this reading is newer than everything passed on before.
    pub fn accept(&mut self, session: u16, counter: u16, now_us: u64) -> bool {
        if let Some((last_session, last_counter, at)) = self.last {
            let ahead = counter.wrapping_sub(last_counter) & COUNTER_MASK;
            // Newer is 1 to half the range ahead; the other half is older.
            let older = ahead == 0 || ahead > COUNTER_MASK / 2;
            if session == last_session && older && now_us.saturating_sub(at) < START_OVER_US {
                return false;
            }
        }
        self.last = Some((session, counter, now_us));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeats_and_old_readings_are_dropped_and_losses_are_not_waited_for() {
        let mut order = Sequence::new();
        assert!(order.accept(1, 10, 0));
        assert!(!order.accept(1, 10, 1_000));
        assert!(!order.accept(1, 9, 2_000));
        // Three were lost: the next one is taken at once.
        assert!(order.accept(1, 14, 3_000));
        assert!(!order.accept(1, 12, 4_000));
    }

    #[test]
    fn the_counter_goes_round() {
        let mut order = Sequence::new();
        assert!(order.accept(1, 16_383, 0));
        assert!(order.accept(1, 0, 2_000));
        assert!(!order.accept(1, 16_383, 4_000));
    }

    #[test]
    fn a_restarted_band_is_taken_at_once() {
        let mut order = Sequence::new();
        assert!(order.accept(1, 500, 0));
        assert!(order.accept(2, 0, 100));
    }

    #[test]
    fn silence_starts_the_count_over() {
        let mut order = Sequence::new();
        assert!(order.accept(1, 500, 0));
        assert!(!order.accept(1, 400, START_OVER_US - 1));
        assert!(order.accept(1, 400, START_OVER_US));
        // A dropped reading does not push the half second further away.
        assert!(!order.accept(1, 300, START_OVER_US + 1));
    }
}
