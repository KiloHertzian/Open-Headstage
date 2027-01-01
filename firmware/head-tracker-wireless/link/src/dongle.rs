//! Everything the dongle decides.

use headstage_tracker_wire::MESSAGE_LEN;

use crate::channel::Scanner;
use crate::frame::{self, Frame};
use crate::lights::Colour;
use crate::pairing::DonglePairing;
use crate::sequence::Sequence;

/// Green as long as a reading came within this time.
const ARRIVING_US: u64 = 500_000;
/// Blue after a press of the band's button.
const PRESS_US: u64 = 300_000;
/// Blinking blue after pairing.
const PAIRED_US: u64 = 2_000_000;

/// What to do with a packet.
#[derive(Debug, Clone, PartialEq)]
pub enum Take {
    /// Send this message to the computer.
    Forward([u8; MESSAGE_LEN]),
    /// Keep this band number through power-off.
    Store(u32),
    Nothing,
}

/// The state of the dongle. Time 0 is when it was plugged in.
#[derive(Debug, Clone)]
pub struct Dongle {
    pairing: DonglePairing,
    order: Sequence,
    scanner: Scanner,
    centre: Option<u8>,
    pressed_us: Option<u64>,
    reading_us: Option<u64>,
    paired_us: Option<u64>,
}

impl Dongle {
    /// `stored` is the band number kept from before, if any.
    pub fn new(stored: Option<u32>) -> Self {
        Self {
            pairing: DonglePairing::new(stored),
            order: Sequence::new(),
            scanner: Scanner::new(),
            centre: None,
            pressed_us: None,
            reading_us: None,
            paired_us: None,
        }
    }

    /// Takes the payload of a packet that passed the radio's check.
    pub fn receive(&mut self, payload: &[u8], now_us: u64) -> Take {
        match frame::parse(payload) {
            Some(Frame::Reading {
                band,
                session,
                counter,
                centre,
                message,
            }) if self.pairing.reading(band) => {
                self.scanner.heard(now_us);
                if !self.order.accept(session, counter, now_us) {
                    return Take::Nothing;
                }
                if self.centre.is_some_and(|last| last != centre) {
                    self.pressed_us = Some(now_us);
                }
                self.centre = Some(centre);
                self.reading_us = Some(now_us);
                Take::Forward(message)
            }
            Some(Frame::Pair { band }) => {
                let new = self.pairing.pair(band, now_us);
                if self.pairing.band() == Some(band) {
                    self.scanner.heard(now_us);
                }
                match new {
                    Some(band) => {
                        self.order = Sequence::new();
                        self.centre = None;
                        self.paired_us = Some(now_us);
                        Take::Store(band)
                    }
                    None => Take::Nothing,
                }
            }
            _ => Take::Nothing,
        }
    }

    /// The radio channel to listen on.
    pub fn channel(&self) -> u8 {
        self.scanner.channel()
    }

    /// Call often. Gives the channel to change to while looking for the band.
    pub fn tick(&mut self, now_us: u64) -> Option<u8> {
        self.scanner.tick(now_us)
    }

    pub fn light(&self, now_us: u64) -> Colour {
        let within =
            |at: Option<u64>, time: u64| at.is_some_and(|at| now_us.saturating_sub(at) < time);
        let blink = |colour| {
            if now_us / 250_000 % 2 == 0 {
                colour
            } else {
                Colour::Off
            }
        };
        if within(self.paired_us, PAIRED_US) {
            blink(Colour::Blue)
        } else if self.pairing.band().is_none() {
            blink(Colour::Red)
        } else if within(self.pressed_us, PRESS_US) {
            Colour::Blue
        } else if within(self.reading_us, ARRIVING_US) {
            Colour::Green
        } else {
            Colour::Red
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::band::Band;

    const STILL: [f32; 4] = [1.0, 0.0, 0.0, 0.0];

    fn pair_up(band: &mut Band, dongle: &mut Dongle) {
        band.button(true, 0);
        band.button(true, 3_000_000);
        band.button(false, 3_000_100);
        let ask = band.pair_frame(3_000_100).unwrap();
        assert!(matches!(dongle.receive(&ask, 3_000_100), Take::Store(_)));
    }

    #[test]
    fn a_new_pair_is_paired_by_the_button_and_then_passes_readings_once() {
        let mut band = Band::new(41, [1, 2, 3], None, 0);
        let mut dongle = Dongle::new(None);
        let before = band.reading(STILL, 1_000);
        assert_eq!(dongle.receive(&before, 1_000), Take::Nothing);
        assert_eq!(dongle.light(0), Colour::Red);
        assert_eq!(dongle.light(250_000), Colour::Off);
        pair_up(&mut band, &mut dongle);
        assert_eq!(dongle.light(3_000_100), Colour::Blue);
        let reading = band.reading(STILL, 6_000_000);
        let Take::Forward(message) = dongle.receive(&reading, 6_000_000) else {
            panic!("not passed on");
        };
        assert_eq!(message[..4], [0xF0, 0x7D, b'O', b'H']);
        assert_eq!(dongle.receive(&reading, 6_000_500), Take::Nothing);
        assert_eq!(dongle.light(6_000_500), Colour::Green);
        assert_eq!(dongle.light(6_500_000), Colour::Red);
    }

    #[test]
    fn a_neighbours_band_is_not_heard() {
        let mut mine = Band::new(41, [1, 2, 3], None, 0);
        let mut theirs = Band::new(42, [4, 5, 6], None, 0);
        let mut dongle = Dongle::new(Some(41));
        assert_eq!(dongle.receive(&theirs.reading(STILL, 1), 1), Take::Nothing);
        assert!(matches!(
            dongle.receive(&mine.reading(STILL, 2), 2),
            Take::Forward(_)
        ));
        assert_eq!(dongle.receive(&crate::frame::pair(42), 3), Take::Nothing);
        assert_eq!(dongle.receive(&theirs.reading(STILL, 4), 4), Take::Nothing);
    }

    #[test]
    fn only_its_own_band_keeps_the_dongle_on_a_channel() {
        use crate::channel::SILENT_US;

        // Another band's readings, then another band's pairing frames: neither
        // may keep the dongle where its own band fell silent.
        for pairing in [false, true] {
            let mut mine = Band::new(41, [1, 2, 3], None, 0);
            let mut theirs = Band::new(42, [4, 5, 6], None, 0);
            let mut dongle = Dongle::new(Some(41));
            dongle.receive(&mine.reading(STILL, 1_000), 1_000);
            for now in (2_000..=1_000 + SILENT_US).step_by(2_000) {
                if pairing {
                    dongle.receive(&crate::frame::pair(42), now);
                } else {
                    dongle.receive(&theirs.reading(STILL, now), now);
                }
            }
            assert!(dongle.tick(1_000 + SILENT_US).is_some(), "{pairing}");
        }
    }

    #[test]
    fn pairing_forgets_the_old_numbering() {
        let mut band = Band::new(41, [1, 2, 3], None, 0);
        let mut dongle = Dongle::new(None);
        // The pairing rules let a dongle take a band only before it has heard
        // one, so the old numbering is put in by hand. The same session, far
        // ahead of the new band's counter.
        let session = u16::from_le_bytes([1, 2]);
        assert!(dongle.order.accept(session, 5_000, 3_000_000));
        dongle.centre = Some(9);
        pair_up(&mut band, &mut dongle);
        let reading = band.reading(STILL, 3_000_200);
        assert!(matches!(
            dongle.receive(&reading, 3_000_200),
            Take::Forward(_)
        ));
        // And the old count of presses is no press now.
        assert_eq!(dongle.pressed_us, None);
    }

    #[test]
    fn a_press_on_the_band_shows_blue() {
        let mut band = Band::new(41, [0; 3], None, 0);
        let mut dongle = Dongle::new(Some(41));
        dongle.receive(&band.reading(STILL, 1_000), 1_000);
        band.button(true, 2_000);
        band.button(true, 12_000);
        dongle.receive(&band.reading(STILL, 13_000), 13_000);
        assert_eq!(dongle.light(13_000), Colour::Blue);
        dongle.receive(&band.reading(STILL, 400_000), 400_000);
        assert_eq!(dongle.light(400_000), Colour::Green);
    }

    #[test]
    fn junk_of_any_length_is_passed_over() {
        let mut dongle = Dongle::new(Some(41));
        let mut random = 0x1234_5678u32;
        for now in 0..20_000u64 {
            let mut payload = [0u8; 40];
            for byte in &mut payload {
                random ^= random << 13;
                random ^= random >> 17;
                random ^= random << 5;
                *byte = random as u8;
            }
            let len = random as usize % 40;
            if len > 4 {
                payload[0] = if now % 2 == 0 {
                    frame::READING
                } else {
                    frame::PAIR
                };
                payload[1..5].copy_from_slice(&41u32.to_le_bytes());
            }
            assert_eq!(dongle.receive(&payload[..len], now), Take::Nothing);
        }
    }
}
