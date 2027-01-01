//! Finds the tracker's messages in a stream of MIDI bytes.

use headstage_tracker_wire::{MESSAGE_LEN, Message};

use crate::head::Reading;
use crate::pose::Quat;

/// Longest step of the tracker's clock that still counts as going on. A
/// bigger one, or one backwards, means the tracker started again.
const LONGEST_STEP_US: u32 = 10_000_000;

/// Reads the MIDI bytes of the tracker, in pieces of any size, and gives out
/// its readings. Everything else in the stream is dropped.
#[derive(Debug, Clone, Default)]
pub struct Decoder {
    message: [u8; MESSAGE_LEN],
    len: usize,
    /// Time of the last message on the tracker's clock.
    last_time: Option<u32>,
    /// The same clock as seconds that only go up.
    seconds: f64,
    /// The button count of the last message.
    last_centre: u8,
    /// The count of sensor starts of the last message.
    last_start: u8,
}

impl Decoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Forgets a half-read message, for when the device was closed.
    pub fn drop_partial(&mut self) {
        self.len = 0;
    }

    pub fn push(&mut self, bytes: &[u8], mut each: impl FnMut(Reading)) {
        for &byte in bytes {
            match byte {
                // Real-time bytes may come in the middle of a message.
                0xF8..=0xFF => {}
                0xF0 => {
                    self.message[0] = byte;
                    self.len = 1;
                }
                // Between messages: not ours.
                _ if self.len == 0 => {}
                0xF7 => {
                    if self.len == MESSAGE_LEN - 1 {
                        self.message[self.len] = byte;
                        if let Some(message) = Message::parse(&self.message) {
                            each(self.reading(&message));
                        }
                    }
                    self.len = 0;
                }
                // A data byte, with room left for it and the end mark.
                0x00..=0x7F if self.len < MESSAGE_LEN - 1 => {
                    self.message[self.len] = byte;
                    self.len += 1;
                }
                // Too long, or another status byte: drop the message.
                _ => self.len = 0,
            }
        }
    }

    fn reading(&mut self, message: &Message) -> Reading {
        let (mut recentre, mut restarted) = (false, false);
        if let Some(last) = self.last_time {
            let step = message.time_us.wrapping_sub(last);
            if step > LONGEST_STEP_US {
                recentre = true;
                self.seconds += 1.0;
            } else {
                self.seconds += f64::from(step) * 1e-6;
            }
            recentre |= message.centre != self.last_centre;
            restarted = message.start != self.last_start;
        }
        self.last_time = Some(message.time_us);
        self.last_centre = message.centre;
        self.last_start = message.start;
        let [w, x, y, z] = message.orientation;
        Reading {
            orientation: Quat::new(w, x, y, z),
            time: self.seconds,
            recentre,
            restarted,
            centred: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::head::{Head, HeadSettings};

    fn message(time_us: u32, centre: u8) -> [u8; MESSAGE_LEN] {
        Message {
            counter: 0,
            centre,
            start: 0,
            time_us,
            orientation: [1.0, 0.0, 0.0, 0.0],
        }
        .encode()
    }

    fn read(decoder: &mut Decoder, bytes: &[u8]) -> Vec<Reading> {
        let mut out = Vec::new();
        decoder.push(bytes, |r| out.push(r));
        out
    }

    #[test]
    fn messages_in_pieces_with_clock_bytes_between_are_read() {
        let mut stream = Vec::new();
        for i in 0..5 {
            for (n, byte) in message(i * 2083, 0).into_iter().enumerate() {
                stream.push(byte);
                if n % 4 == 0 {
                    stream.push(0xF8);
                }
            }
        }
        for size in [1, 2, 3, 7, 1000] {
            let mut decoder = Decoder::new();
            let mut got = Vec::new();
            for piece in stream.chunks(size) {
                got.extend(read(&mut decoder, piece));
            }
            assert_eq!(got.len(), 5, "pieces of {size}");
            assert!((got[4].time - 4.0 * 0.002_083).abs() < 1e-9);
            assert!(got.iter().all(|r| !r.recentre));
        }
    }

    #[test]
    fn a_cut_off_or_mixed_message_is_dropped_and_the_next_one_read() {
        let good = message(0, 0);
        let mut decoder = Decoder::new();
        // Cut off, then a whole one.
        assert!(read(&mut decoder, &good[..10]).is_empty());
        assert_eq!(read(&mut decoder, &good).len(), 1);
        // A note in the middle, then its own tail.
        assert!(read(&mut decoder, &good[..10]).is_empty());
        assert!(read(&mut decoder, &[0x90, 0x40, 0x7F]).is_empty());
        assert!(read(&mut decoder, &good[10..]).is_empty());
        // Too long.
        assert!(read(&mut decoder, &good[..MESSAGE_LEN - 1]).is_empty());
        assert!(read(&mut decoder, &[0x01, 0x02, 0xF7]).is_empty());
        assert_eq!(read(&mut decoder, &good).len(), 1);
    }

    #[test]
    fn a_press_of_the_button_and_a_restart_ask_for_a_new_centre() {
        let mut decoder = Decoder::new();
        let mut recentre = |time_us, centre| read(&mut decoder, &message(time_us, centre))[0];
        assert!(!recentre(60_000_000, 0).recentre);
        assert!(!recentre(60_002_083, 0).recentre);
        assert!(recentre(60_004_166, 1).recentre);
        assert!(!recentre(60_006_249, 1).recentre);
        // Started again: its clock is near zero.
        let after = recentre(1_000_000, 0);
        assert!(after.recentre);
        assert!(after.time > 0.0);
        // The clock running over its end is no restart.
        let mut decoder = Decoder::new();
        read(&mut decoder, &message(u32::MAX - 100, 0));
        assert!(!read(&mut decoder, &message(1983, 0))[0].recentre);
    }

    #[test]
    fn a_restart_of_the_sensor_alone_keeps_the_turn() {
        // Held at 50 degrees to the left; then the sensor counts from zero.
        let sent = |time_us, start, turn| {
            let Quat { w, x, y, z } = Quat::from_angles(turn, 0.0, 0.0);
            Message {
                counter: 0,
                centre: 0,
                start,
                time_us,
                orientation: [w, x, y, z],
            }
            .encode()
        };
        let (mut decoder, mut head) = (Decoder::new(), Head::new(HeadSettings::default()));
        let mut feed = |from: u32, start, turn: &dyn Fn(u32) -> f32| {
            let mut out = 0.0;
            for i in 0..480 {
                let time = from + i * 2083;
                let now = f64::from(time) * 1e-6;
                decoder.push(&sent(time, start, turn(i)), |r| head.push(r, now));
                out = head.update(now).turn;
            }
            out
        };
        feed(0, 1, &|_| 0.0);
        assert!((feed(1_000_000, 1, &|_| 50.0) - 50.0).abs() < 0.05);
        // 0.24 s to notice and to start again, then a turn by 10 degrees more.
        let out = feed(2_240_000, 2, &|i| (i as f32 / 10.0).min(10.0));
        assert!((out - 60.0).abs() < 0.05, "{out}");
        // After a long pause nobody knows where the head was: this is the front.
        let out = feed(6_000_000, 3, &|_| 20.0);
        assert!(out.abs() < 0.05, "{out}");
    }

    /// Small repeatable random numbers (xorshift).
    struct Random(u32);

    impl Random {
        fn next(&mut self) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            self.0
        }
    }

    #[test]
    fn random_and_damaged_input_never_panics_and_gives_only_sound_readings() {
        let mut random = Random(0x1234_5678);
        let mut decoder = Decoder::new();
        let mut good_after_noise = 0;
        for _ in 0..20_000 {
            let mut piece = message(random.next(), (random.next() % 128) as u8).to_vec();
            match random.next() % 5 {
                0 => piece.truncate(random.next() as usize % MESSAGE_LEN),
                1 => {
                    let at = random.next() as usize % piece.len();
                    piece[at] = random.next() as u8;
                }
                2 => {
                    let at = random.next() as usize % piece.len();
                    piece.insert(at, random.next() as u8);
                }
                3 => {
                    piece = (0..random.next() % 60)
                        .map(|_| random.next() as u8)
                        .collect()
                }
                _ => {
                    // Something that starts like ours and is random inside.
                    for byte in &mut piece[5..MESSAGE_LEN - 1] {
                        *byte = (random.next() % 128) as u8;
                    }
                }
            }
            decoder.push(&piece, |r| {
                let q = r.orientation;
                let length = q.w * q.w + q.x * q.x + q.y * q.y + q.z * q.z;
                assert!((0.9..=1.1).contains(&length) && r.time.is_finite());
            });
            good_after_noise += read(&mut decoder, &message(0, 0)).len();
        }
        assert_eq!(good_after_noise, 20_000);
    }
}
