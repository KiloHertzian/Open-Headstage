//! Which radio channel, and what to do when it is busy.
//!
//! Three IEEE 802.15.4 channels that miss the usual Wi-Fi channels 1, 6 and
//! 11 in whole or in part. The band picks one and moves on when too many
//! readings find it busy. The dongle is not told: when its band falls silent it
//! tries the three in turn.

/// 2475, 2450 and 2425 MHz.
pub const CHANNELS: [u8; 3] = [25, 20, 15];

/// The dongle looks for its band after this long without a frame from it.
pub const SILENT_US: u64 = 200_000;
/// How long the dongle listens on one channel while looking.
pub const DWELL_US: u64 = 30_000;

/// The place in [`CHANNELS`] a band starts on: the one stored after the user
/// moved it, or else one that depends on the chip, so that two sets in one
/// home mostly start apart.
pub fn start_index(band: u32, stored: Option<u32>) -> usize {
    let index = stored.unwrap_or(band) as usize;
    index % CHANNELS.len()
}

/// The channel counts as busy above this energy at the antenna.
pub const BUSY_ABOVE_DBM: i8 = -60;

/// The number for the radio's threshold register (CCAEDTHRES) that stands for
/// `dbm`: 1 dB a step, 0 at -92 dBm.
///
/// This is how Nordic's own driver does it: `dbm - ED_RSSIOFFS` in
/// `nrf_802154_ccaedthres_from_dbm_calculate`,
/// <https://github.com/zephyrproject-rtos/hal_nordic>, commit a2cd08a9. The
/// product specification prints 4 dB a step, which the driver's header calls
/// imprecise. Read from those sources, not measured. The driver's correction
/// for the chip's temperature, a few steps, is not made here.
pub const fn cca_threshold(dbm: i8) -> u8 {
    // ED_RSSIOFFS of the nRF52840.
    const OFFSET_DBM: i16 = -92;
    let steps = dbm as i16 - OFFSET_DBM;
    if steps < 0 { 0 } else { steps as u8 }
}

/// Counts how often the channel was busy.
#[derive(Debug, Clone)]
pub struct Noise {
    window: u16,
    tried: u16,
    busy: u16,
}

impl Noise {
    /// One to one and a half seconds of readings. The length depends on the
    /// chip, so that two bands on one channel do not both leave at once.
    pub fn new(band: u32) -> Self {
        Self {
            window: 480 + (band % 240) as u16,
            tried: 0,
            busy: 0,
        }
    }

    /// Takes one attempt to send. True means: move to the next channel, more
    /// than a quarter of the last window found this one busy.
    pub fn attempt(&mut self, busy: bool) -> bool {
        self.tried += 1;
        self.busy += u16::from(busy);
        if self.tried < self.window {
            return false;
        }
        let bad = self.busy > self.window / 4;
        (self.tried, self.busy) = (0, 0);
        bad
    }
}

/// The dongle's way of finding its band.
#[derive(Debug, Clone, Default)]
pub struct Scanner {
    index: usize,
    since_us: u64,
    heard_us: Option<u64>,
}

impl Scanner {
    pub const fn new() -> Self {
        Self {
            index: 0,
            since_us: 0,
            heard_us: None,
        }
    }

    pub fn channel(&self) -> u8 {
        CHANNELS[self.index]
    }

    /// A frame from the band arrived: stay here.
    pub fn heard(&mut self, now_us: u64) {
        self.heard_us = Some(now_us);
        self.since_us = now_us;
    }

    /// Gives the channel to change to, when it is time to look elsewhere.
    pub fn tick(&mut self, now_us: u64) -> Option<u8> {
        let silent = self
            .heard_us
            .is_none_or(|at| now_us.saturating_sub(at) >= SILENT_US);
        if !silent || now_us.saturating_sub(self.since_us) < DWELL_US {
            return None;
        }
        self.index = (self.index + 1) % CHANNELS.len();
        self.since_us = now_us;
        Some(self.channel())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels_are_apart_from_the_usual_wifi_channels() {
        // 802.15.4 channel k is at 2405 + 5 (k - 11) MHz, 2 MHz wide. Wi-Fi
        // channels 1, 6, 11 are at 2412, 2437, 2462 MHz; their strong middle
        // is 16.6 MHz wide.
        for channel in CHANNELS {
            let ours = 2405 + 5 * (i32::from(channel) - 11);
            for wifi in [2412, 2437, 2462] {
                assert!((ours - wifi).abs() >= 12, "channel {channel} and {wifi}");
            }
        }
    }

    #[test]
    fn busy_means_more_than_minus_60_dbm_in_steps_of_one_db_from_minus_92() {
        assert_eq!(cca_threshold(BUSY_ABOVE_DBM), 32);
        assert_eq!(cca_threshold(-59), 33);
        assert_eq!(cca_threshold(-92), 0);
        assert_eq!(cca_threshold(i8::MIN), 0);
    }

    #[test]
    fn a_stored_channel_comes_before_the_chip_number() {
        assert_eq!(start_index(7, None), 1);
        assert_eq!(start_index(7, Some(2)), 2);
        assert_eq!(start_index(u32::MAX, Some(u32::MAX)), 0);
    }

    #[test]
    fn a_busy_channel_is_left_after_one_window_and_a_quiet_one_is_kept() {
        let mut noise = Noise::new(0);
        // A quarter busy: stays.
        assert!((0..960).all(|i| !noise.attempt(i % 4 == 0)));
        // A third busy: moves, once a window.
        let moves = (0..960).filter(|i| noise.attempt(i % 3 == 0)).count();
        assert_eq!(moves, 2);
    }

    #[test]
    fn two_bands_do_not_judge_at_the_same_moment() {
        assert_ne!(Noise::new(1).window, Noise::new(2).window);
    }

    #[test]
    fn the_dongle_stays_while_it_hears_and_tries_all_three_when_it_does_not() {
        let mut scanner = Scanner::new();
        scanner.heard(1_000);
        assert_eq!(scanner.tick(1_000 + SILENT_US - 1), None);
        let mut now = 1_000 + SILENT_US;
        let mut seen = vec![scanner.channel()];
        for _ in 0..3 {
            seen.push(scanner.tick(now).unwrap());
            assert_eq!(scanner.tick(now + DWELL_US - 1), None);
            now += DWELL_US;
        }
        assert_eq!(seen, [25, 20, 15, 25]);
    }
}
