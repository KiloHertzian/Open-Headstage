//! Who listens to whom.
//!
//! A band is known by the number of its chip, so it stores nothing about
//! pairing. Holding its button for three seconds makes it send pairing frames
//! for ten seconds. The dongle stores the number of one band.

/// The band's button held this long starts pairing.
pub const HOLD_US: u64 = 3_000_000;
/// How long pairing frames are sent.
pub const SEND_US: u64 = 10_000_000;
/// Time between two pairing frames, shorter than the dongle's stay on one
/// channel.
pub const EVERY_US: u64 = 16_000;
/// A paired dongle takes another band only this long after it was plugged in.
pub const OPEN_US: u64 = 60_000_000;

/// The band's side.
#[derive(Debug, Clone, Default)]
pub struct BandPairing {
    held: bool,
    until_us: u64,
    next_us: u64,
}

impl BandPairing {
    pub const fn new() -> Self {
        Self {
            held: false,
            until_us: 0,
            next_us: 0,
        }
    }

    /// Takes how long the button has been down. True once for each long hold,
    /// when pairing starts.
    pub fn held(&mut self, held_us: u64, now_us: u64) -> bool {
        if held_us < HOLD_US {
            self.held = false;
            return false;
        }
        if self.held {
            return false;
        }
        self.held = true;
        self.until_us = now_us + SEND_US;
        self.next_us = now_us;
        true
    }

    pub fn active(&self, now_us: u64) -> bool {
        now_us < self.until_us
    }

    /// True when it is time for the next pairing frame.
    pub fn due(&mut self, now_us: u64) -> bool {
        if !self.active(now_us) || now_us < self.next_us {
            return false;
        }
        self.next_us = now_us + EVERY_US;
        true
    }
}

/// The dongle's side. Time 0 is when it was plugged in.
#[derive(Debug, Clone)]
pub struct DonglePairing {
    band: Option<u32>,
    /// Its own band was heard, or it just paired: no other band is taken
    /// until it is plugged in again.
    taken: bool,
}

impl DonglePairing {
    pub const fn new(band: Option<u32>) -> Self {
        Self { band, taken: false }
    }

    pub fn band(&self) -> Option<u32> {
        self.band
    }

    /// Is this reading from the band this dongle listens to?
    pub fn reading(&mut self, band: u32) -> bool {
        let own = self.band == Some(band);
        self.taken |= own;
        own
    }

    /// Takes a pairing frame. Gives the band to store, when it is a new one.
    pub fn pair(&mut self, band: u32, now_us: u64) -> Option<u32> {
        if self.band == Some(band) {
            self.taken = true;
            return None;
        }
        if self.band.is_some() && (self.taken || now_us >= OPEN_US) {
            return None;
        }
        (self.band, self.taken) = (Some(band), true);
        Some(band)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_long_hold_starts_pairing_and_only_once() {
        let mut band = BandPairing::new();
        assert!(!band.held(HOLD_US - 1, 100));
        assert!(!band.active(100));
        assert!(band.held(HOLD_US, 5_000_000));
        assert!(!band.held(HOLD_US + 9_000_000, 6_000_000));
        assert!(band.active(5_000_000 + SEND_US - 1));
        assert!(!band.active(5_000_000 + SEND_US));
        // Let go and hold again.
        assert!(!band.held(0, 20_000_000));
        assert!(band.held(HOLD_US, 30_000_000));
    }

    #[test]
    fn pairing_frames_come_at_a_steady_pace_and_stop() {
        let mut band = BandPairing::new();
        assert!(!band.due(0));
        band.held(HOLD_US, 0);
        let sent = (0..30_000u64).filter(|i| band.due(i * 500)).count();
        assert_eq!(sent as u64, SEND_US.div_ceil(EVERY_US));
    }

    #[test]
    fn a_new_dongle_takes_the_first_band_that_asks_at_any_time() {
        let mut dongle = DonglePairing::new(None);
        assert!(!dongle.reading(5));
        assert_eq!(dongle.pair(5, 10 * OPEN_US), Some(5));
        assert!(dongle.reading(5));
        assert!(!dongle.reading(6));
    }

    #[test]
    fn a_paired_dongle_takes_another_band_only_soon_after_plugging_in() {
        let mut dongle = DonglePairing::new(Some(5));
        assert_eq!(dongle.pair(6, OPEN_US), None);
        assert_eq!(dongle.pair(6, OPEN_US - 1), Some(6));
        assert_eq!(dongle.band(), Some(6));
        // And then no third one.
        assert_eq!(dongle.pair(7, 1_000), None);
    }

    #[test]
    fn a_dongle_that_hears_its_own_band_is_not_taken_over() {
        let mut dongle = DonglePairing::new(Some(5));
        assert!(dongle.reading(5));
        assert_eq!(dongle.pair(6, 1_000), None);
        // Its own band asking again changes nothing and locks it too.
        let mut dongle = DonglePairing::new(Some(5));
        assert_eq!(dongle.pair(5, 1_000), None);
        assert_eq!(dongle.pair(6, 2_000), None);
    }
}
