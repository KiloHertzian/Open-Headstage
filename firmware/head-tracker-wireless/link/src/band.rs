//! Everything the band decides.

use headstage_tracker_wire::Message;
use headstage_tracker_wire::button::Presses;

use crate::battery::Battery;
use crate::channel::{CHANNELS, Noise, start_index};
use crate::frame::{self, PAIR_LEN, READING_LEN};
use crate::lights::{self, BandState};
use crate::pairing::BandPairing;
use crate::sleep::Stillness;

/// The state of the band.
#[derive(Debug, Clone)]
pub struct Band {
    number: u32,
    session: u16,
    /// Goes up with each start of the sensor. It begins at a random place, so
    /// that the computer also sees a band that was switched off and on.
    start: u8,
    counter: u16,
    channel: usize,
    noise: Noise,
    button: Presses,
    pairing: BandPairing,
    stillness: Stillness,
    battery: Battery,
}

impl Band {
    /// `number` is the chip's, `random` three fresh random bytes and `stored`
    /// the channel kept from before, if any.
    pub fn new(number: u32, random: [u8; 3], stored: Option<u32>, now_us: u64) -> Self {
        Self {
            number,
            session: u16::from_le_bytes([random[0], random[1]]),
            start: random[2] & 0x7F,
            counter: 0,
            channel: start_index(number, stored),
            noise: Noise::new(number),
            button: Presses::new(),
            pairing: BandPairing::new(),
            stillness: Stillness::new(now_us),
            battery: Battery::new(),
        }
    }

    /// The radio channel to send on.
    pub fn channel(&self) -> u8 {
        CHANNELS[self.channel]
    }

    /// Takes the state of the button. A short press is a new centre, as on the
    /// wired tracker. A long hold starts pairing on the next channel; it then
    /// gives the channel to store.
    pub fn button(&mut self, down: bool, now_us: u64) -> Option<u32> {
        self.button.poll(down, now_us);
        if down {
            self.stillness.touched(now_us);
        }
        if !self.pairing.held(self.button.held_us(now_us), now_us) {
            return None;
        }
        self.channel = (self.channel + 1) % CHANNELS.len();
        Some(self.channel as u32)
    }

    /// The sensor was set up: it counts directions from a new zero.
    pub fn sensor_started(&mut self) {
        self.start = (self.start + 1) & 0x7F;
        self.stillness.restarted();
    }

    /// The frame for a new orientation.
    pub fn reading(&mut self, orientation: [f32; 4], now_us: u64) -> [u8; READING_LEN] {
        self.stillness.reading(orientation, now_us);
        let message = Message {
            counter: self.counter,
            centre: self.button.count(),
            start: self.start,
            time_us: now_us as u32,
            orientation,
        };
        self.counter = (self.counter + 1) & 0x3FFF;
        frame::reading(self.number, self.session, &message.encode())
    }

    /// The pairing frame, when it is time for one.
    pub fn pair_frame(&mut self, now_us: u64) -> Option<[u8; PAIR_LEN]> {
        self.pairing.due(now_us).then(|| frame::pair(self.number))
    }

    /// Takes whether the channel was busy when a reading was to be sent. True
    /// when the channel changed.
    pub fn sent(&mut self, busy: bool) -> bool {
        let bad = self.noise.attempt(busy);
        if bad {
            self.channel = (self.channel + 1) % CHANNELS.len();
        }
        bad
    }

    /// Takes a measurement of the supply, in millivolts.
    pub fn supply(&mut self, millivolts: u32) {
        self.battery.sample(millivolts);
    }

    /// Time to go to sleep. Never while pairing.
    pub fn sleep_due(&self, now_us: u64) -> bool {
        !self.pairing.active(now_us) && self.stillness.due(now_us)
    }

    /// The band woke up.
    pub fn woke(&mut self, now_us: u64) {
        self.stillness.touched(now_us);
    }

    /// Is the light on?
    pub fn light(&self, sensor: bool, now_us: u64) -> bool {
        let state = if self.button.just_pressed(now_us) {
            BandState::Pressed
        } else if self.pairing.active(now_us) {
            BandState::Pairing
        } else if !sensor {
            BandState::NoSensor
        } else if self.battery.low() {
            BandState::LowBattery
        } else {
            BandState::Running
        };
        lights::band(state, now_us)
    }
}

#[cfg(test)]
mod tests {
    use headstage_tracker_wire::MESSAGE_LEN;

    use super::*;
    use crate::frame::Frame;
    use crate::pairing::{HOLD_US, SEND_US};
    use crate::sleep::STILL_US;

    const STILL: [f32; 4] = [1.0, 0.0, 0.0, 0.0];

    fn read(payload: &[u8]) -> (u16, Message) {
        let Some(Frame::Reading {
            session, message, ..
        }) = frame::parse(payload)
        else {
            panic!("not a reading");
        };
        let message: [u8; MESSAGE_LEN] = message;
        (session, Message::parse(&message).unwrap())
    }

    #[test]
    fn readings_are_numbered_and_carry_presses_and_sensor_starts() {
        let mut band = Band::new(9, [0x34, 0x12, 0xFF], None, 0);
        band.sensor_started();
        let (session, first) = read(&band.reading(STILL, 1_000));
        // 0x7F + 1 goes round to 0.
        assert_eq!((session, first.counter, first.start), (0x1234, 0, 0));
        band.button(true, 2_000);
        band.button(true, 12_000);
        band.sensor_started();
        let (_, second) = read(&band.reading(STILL, 13_000));
        assert_eq!((second.counter, second.centre, second.start), (1, 1, 1));
        assert_eq!(second.time_us, 13_000);
    }

    #[test]
    fn a_long_hold_moves_the_channel_and_sends_pairing_frames() {
        let mut band = Band::new(9, [0; 3], Some(0), 0);
        assert_eq!(band.channel(), 25);
        assert_eq!(band.pair_frame(0), None);
        assert_eq!(band.button(true, 0), None);
        assert_eq!(band.button(true, 10_000), None);
        assert_eq!(band.button(true, 3_000_000), Some(1));
        assert_eq!(band.button(true, 4_000_000), None);
        assert_eq!(band.channel(), 20);
        assert_eq!(band.pair_frame(4_000_000), Some(frame::pair(9)));
    }

    #[test]
    fn a_busy_channel_is_changed() {
        let mut band = Band::new(0, [0; 3], None, 0);
        let changes = (0..480).filter(|_| band.sent(true)).count();
        assert_eq!((changes, band.channel()), (1, 20));
    }

    #[test]
    fn it_sleeps_after_ten_still_minutes_but_not_while_pairing() {
        let mut band = Band::new(9, [0; 3], None, 0);
        band.sensor_started();
        band.reading(STILL, 0);
        assert!(!band.sleep_due(STILL_US - 1));
        assert!(band.sleep_due(STILL_US));
        band.woke(STILL_US);
        assert!(!band.sleep_due(STILL_US + 1));

        // The hold that starts pairing also restarts the sleep clock, so here
        // pairing is started without the button: the time runs out inside it.
        let mut band = Band::new(9, [0; 3], None, 0);
        assert!(band.pairing.held(HOLD_US, STILL_US - 1));
        assert!(!band.sleep_due(STILL_US));
        assert!(band.sleep_due(STILL_US - 1 + SEND_US));
    }

    #[test]
    fn a_press_at_nine_minutes_puts_sleep_off_to_nineteen() {
        const MINUTE_US: u64 = 60_000_000;
        let mut band = Band::new(9, [0; 3], None, 0);
        band.reading(STILL, 0);
        band.button(true, 9 * MINUTE_US);
        band.button(false, 9 * MINUTE_US + 100_000);
        band.reading(STILL, 9 * MINUTE_US + 200_000);
        assert!(!band.sleep_due(10 * MINUTE_US));
        assert!(!band.sleep_due(19 * MINUTE_US - 1));
        assert!(band.sleep_due(19 * MINUTE_US));
    }

    #[test]
    fn without_a_sensor_it_sleeps_too() {
        let band = Band::new(9, [0; 3], None, 0);
        assert!(band.sleep_due(STILL_US));
    }

    #[test]
    fn a_press_shows_before_anything_else() {
        let mut band = Band::new(9, [0; 3], None, 0);
        band.button(true, 100_000);
        band.button(true, 110_000);
        assert!(band.light(false, 700_000 - 300_000));
        for _ in 0..50 {
            band.supply(3000);
        }
        // Three flashes for the low battery, when the sensor is there.
        assert!(band.light(true, 2_000_000));
        assert!(!band.light(true, 2_100_000));
        assert!(band.light(true, 2_250_000));
    }
}
