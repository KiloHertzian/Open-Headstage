//! The delay from a sample in the sensor to the computer's USB port.
//!
//! Computed from data sheet numbers, not measured. Not in it: the delay of the
//! sensor's own fusion filter (ST gives none) and whatever the computer and
//! the sound program add.

use crate::frame::READING_LEN;

/// The sensor gives 480 orientations a second.
pub const SAMPLE_PERIOD_US: u64 = 2_083;
/// The band looks again after 500 µs, rounded up to its 30.5 µs clock ticks.
pub const POLL_US: u64 = 549;
/// I²C at 400 kHz: 2.5 µs a bit. Reading how much waits takes 48 bits, one
/// word of the FIFO 93.
pub const I2C_STATUS_US: u64 = 48 * 5 / 2;
pub const I2C_WORD_US: u64 = (93 * 5u64).div_ceil(2);
/// Radio start-up: receiver on, listen for 8 symbols, transmitter on.
pub const RADIO_START_US: u64 = 130 + 128 + 130;
/// USB full speed: the computer asks at least once a frame.
pub const USB_US: u64 = 1_000;

/// Time on air of an 802.15.4 packet: preamble 4, start 1, length 1, payload,
/// CRC 2, at 32 µs a byte.
pub const fn air_us(payload: usize) -> u64 {
    (4 + 1 + 1 + payload as u64 + 2) * 32
}

/// Starting the radio and sending one reading.
pub const SEND_US: u64 = RADIO_START_US + air_us(READING_LEN);

/// The usual way of one sample.
pub const TYPICAL_US: u64 = POLL_US / 2 + I2C_STATUS_US + I2C_WORD_US + SEND_US + USB_US / 2;

/// The longest way of one sample: it arrives while the one before is still
/// being sent, and two words wait in the FIFO.
pub const WORST_US: u64 = SEND_US + I2C_STATUS_US + 2 * I2C_WORD_US + SEND_US + USB_US;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_numbers_of_the_readme() {
        assert_eq!(air_us(READING_LEN), 1_088);
        assert_eq!(SEND_US, 1_476);
        assert_eq!((TYPICAL_US, WORST_US), (2_603, 4_538));
    }

    #[test]
    fn one_reading_is_sent_before_the_next_is_made() {
        const { assert!(I2C_STATUS_US + I2C_WORD_US + SEND_US < SAMPLE_PERIOD_US) };
    }

    #[test]
    fn under_ten_milliseconds_even_with_a_wait_for_the_sample_and_one_loss() {
        const { assert!(WORST_US + 2 * SAMPLE_PERIOD_US < 10_000) };
    }
}
