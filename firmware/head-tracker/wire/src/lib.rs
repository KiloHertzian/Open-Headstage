//! Open Headstage Tracker: everything that needs no hardware.
//!
//! The firmwares and the computer build this crate, so the message format is
//! written in one place:
//!
//! - [`Message`] is one reading, sent as a USB MIDI SysEx message;
//! - [`usb_midi_packets`] cuts a SysEx message into USB MIDI event packets;
//! - [`sensor`] has the registers of the ST LSM6DSV16X and how to read its
//!   answers;
//! - [`button`] counts the presses of the tracker's button;
//! - `driver` (feature `bus`, for the firmwares) talks to the sensor over I²C.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod button;
#[cfg(feature = "bus")]
pub mod driver;
pub mod sensor;

/// Name of the USB device. The computer finds the tracker by this name.
pub const DEVICE_NAME: &str = "Open Headstage Tracker";

/// Version of the message format.
pub const VERSION: u8 = 1;

/// Length of one message, from `F0` to `F7`.
pub const MESSAGE_LEN: usize = 24;

/// The name of the maker, as the trackers report it on USB.
pub const MANUFACTURER: &str = "Open Headstage";
/// USB vendor and product number of both trackers: pid.codes' number for
/// tests (1209:0001). It is nobody's: get our own before boards are given to
/// other people.
pub const USB_IDS: (u16, u16) = (0x1209, 0x0001);

/// Length of the part of a message that changes: all of it but `F0`, the three
/// header bytes and `F7`. The radio link sends only this part.
pub const BODY_LEN: usize = MESSAGE_LEN - 5;

/// The part of an encoded message that changes from one tracker reading to the
/// next.
pub fn body(message: &[u8; MESSAGE_LEN]) -> [u8; BODY_LEN] {
    let mut out = [0; BODY_LEN];
    out.copy_from_slice(&message[4..MESSAGE_LEN - 1]);
    out
}

/// Puts the fixed bytes back around a [`body`]. It does not check the body:
/// [`Message::parse`] does.
pub fn from_body(body: &[u8; BODY_LEN]) -> [u8; MESSAGE_LEN] {
    let mut out = [0; MESSAGE_LEN];
    out[0] = SYSEX_START;
    out[1..4].copy_from_slice(&HEADER);
    out[4..MESSAGE_LEN - 1].copy_from_slice(body);
    out[MESSAGE_LEN - 1] = SYSEX_END;
    out
}

/// Room needed by [`usb_midi_packets`] for one message.
pub const PACKETS_LEN: usize = MESSAGE_LEN.div_ceil(3) * 4;

const SYSEX_START: u8 = 0xF0;
const SYSEX_END: u8 = 0xF7;
/// SysEx id for non-commercial use, then two letters of our own.
const HEADER: [u8; 3] = [0x7D, b'O', b'H'];

const COMPONENT_ZERO: i32 = 8192;
const COMPONENT_ONE: f32 = 8191.0;

/// One reading of the tracker.
///
/// ```text
/// F0 7D 'O' 'H' version counter(2) centre start time(5) w(2) x(2) y(2) z(2) check F7
/// ```
///
/// Numbers are cut into groups of 7 bits, lowest group first. The check byte
/// is the sum of all bytes between `F0` and itself, lowest 7 bits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Message {
    /// Goes up by one with each message, 0 to 16383.
    pub counter: u16,
    /// Goes up by one with each press of the button, 0 to 127.
    pub centre: u8,
    /// Goes up by one each time the sensor is started, 0 to 127. Its direction
    /// then begins at zero again, wherever it points.
    pub start: u8,
    /// When the message was made, in microseconds since the tracker started. The
    /// reading in it is a little older.
    pub time_us: u32,
    /// Orientation of the sensor as `[w, x, y, z]`, z up.
    pub orientation: [f32; 4],
}

impl Message {
    /// The message as bytes, ready to send.
    pub fn encode(&self) -> [u8; MESSAGE_LEN] {
        let mut out = [0u8; MESSAGE_LEN];
        out[0] = SYSEX_START;
        out[1..4].copy_from_slice(&HEADER);
        out[4] = VERSION;
        put(&mut out[5..7], u64::from(self.counter));
        out[7] = self.centre & 0x7F;
        out[8] = self.start & 0x7F;
        put(&mut out[9..14], u64::from(self.time_us));
        for (slot, value) in out[14..22].chunks_exact_mut(2).zip(self.orientation) {
            let scaled = value.clamp(-1.0, 1.0) * COMPONENT_ONE;
            // `as` rounds toward zero: add a half first. NaN becomes 0.
            let rounded = (scaled + if scaled < 0.0 { -0.5 } else { 0.5 }) as i32;
            put(slot, (rounded + COMPONENT_ZERO) as u64);
        }
        out[22] = check(&out[1..22]);
        out[23] = SYSEX_END;
        out
    }

    /// Reads one whole message. Anything else gives `None`: wrong length,
    /// another sender, another version, a wrong check byte or a quaternion
    /// that cannot be an orientation.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let bytes: &[u8; MESSAGE_LEN] = bytes.try_into().ok()?;
        if bytes[0] != SYSEX_START
            || bytes[23] != SYSEX_END
            || bytes[1..4] != HEADER
            || bytes[4] != VERSION
            || bytes[1..23].iter().any(|b| *b > 0x7F)
            || bytes[22] != check(&bytes[1..22])
        {
            return None;
        }
        let time = get(&bytes[9..14]);
        let mut orientation = [0.0f32; 4];
        for (value, slot) in orientation.iter_mut().zip(bytes[14..22].chunks_exact(2)) {
            *value = (get(slot) as i32 - COMPONENT_ZERO) as f32 / COMPONENT_ONE;
        }
        let length_squared: f32 = orientation.iter().map(|v| v * v).sum();
        if !(0.9..=1.1).contains(&length_squared) {
            return None;
        }
        Some(Self {
            counter: get(&bytes[5..7]) as u16,
            centre: bytes[7],
            start: bytes[8],
            time_us: u32::try_from(time).ok()?,
            orientation,
        })
    }
}

fn put(out: &mut [u8], mut value: u64) {
    for byte in out {
        *byte = (value & 0x7F) as u8;
        value >>= 7;
    }
}

fn get(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .rev()
        .fold(0, |value, byte| (value << 7) | u64::from(*byte))
}

fn check(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |sum, b| sum.wrapping_add(*b)) & 0x7F
}

/// Cuts one SysEx message into 4-byte USB MIDI event packets on cable 0 and
/// returns the number of bytes written to `out`.
///
/// `out` needs 4 bytes for every 3 bytes of the message ([`PACKETS_LEN`] for
/// a [`Message`]); what does not fit is left out.
pub fn usb_midi_packets(sysex: &[u8], out: &mut [u8]) -> usize {
    let count = sysex.len().div_ceil(3);
    let mut written = 0;
    for (index, (chunk, packet)) in sysex.chunks(3).zip(out.chunks_exact_mut(4)).enumerate() {
        // Code index number: 4 = SysEx goes on, 5, 6, 7 = ends with 1, 2, 3
        // bytes (USB MIDI 1.0, table 4-1).
        packet[0] = if index + 1 == count {
            0x04 + chunk.len() as u8
        } else {
            0x04
        };
        packet[1..].fill(0);
        packet[1..=chunk.len()].copy_from_slice(chunk);
        written += 4;
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> Message {
        Message {
            counter: 16_000,
            centre: 3,
            start: 127,
            time_us: u32::MAX - 5,
            orientation: [0.5, -0.5, 0.5, -0.5],
        }
    }

    #[test]
    fn a_message_comes_back_as_it_was_sent() {
        let sent = example();
        let got = Message::parse(&sent.encode()).unwrap();
        assert_eq!(
            (got.counter, got.centre, got.start, got.time_us),
            (16_000, 3, 127, u32::MAX - 5)
        );
        for (a, b) in got.orientation.iter().zip(sent.orientation) {
            assert!((a - b).abs() < 1.0 / 8000.0, "{a} {b}");
        }
    }

    #[test]
    fn the_body_and_the_fixed_bytes_make_the_message_again() {
        let bytes = example().encode();
        assert_eq!(from_body(&body(&bytes)), bytes);
    }

    #[test]
    fn all_bytes_between_the_marks_are_seven_bit() {
        let bytes = example().encode();
        assert_eq!(bytes[0], 0xF0);
        assert_eq!(bytes[MESSAGE_LEN - 1], 0xF7);
        assert!(bytes[1..MESSAGE_LEN - 1].iter().all(|b| *b < 0x80));
    }

    #[test]
    fn any_single_changed_byte_is_refused() {
        let good = example().encode();
        for index in 0..MESSAGE_LEN {
            for change in [1u8, 0x80] {
                let mut bad = good;
                bad[index] ^= change;
                assert_eq!(Message::parse(&bad), None, "byte {index} xor {change}");
            }
        }
    }

    #[test]
    fn short_long_and_impossible_messages_are_refused() {
        let good = example().encode();
        for len in 0..MESSAGE_LEN {
            assert_eq!(Message::parse(&good[..len]), None);
        }
        let mut long = [0u8; MESSAGE_LEN + 1];
        long[..MESSAGE_LEN].copy_from_slice(&good);
        assert_eq!(Message::parse(&long), None);

        let zero = Message {
            orientation: [0.0; 4],
            ..example()
        };
        assert_eq!(Message::parse(&zero.encode()), None);
    }

    #[test]
    fn packets_carry_the_whole_message_and_mark_its_end() {
        let bytes = example().encode();
        let mut out = [0u8; PACKETS_LEN];
        let written = usb_midi_packets(&bytes, &mut out);
        assert_eq!(written, 32);

        let mut back = Vec::new();
        for packet in out[..written].chunks(4) {
            let used = match packet[0] {
                0x04 | 0x07 => 3,
                0x06 => 2,
                0x05 => 1,
                other => panic!("code {other}"),
            };
            back.extend_from_slice(&packet[1..1 + used]);
        }
        assert_eq!(back, bytes);
        // 24 bytes: eight full packets.
        assert_eq!(out[28], 0x07);
    }

    #[test]
    fn packets_end_marks_for_each_remainder() {
        let mut out = [0u8; 8];
        for (len, code) in [(4usize, 0x05u8), (5, 0x06), (6, 0x07)] {
            assert_eq!(usb_midi_packets(&[1; 6][..len], &mut out), 8);
            assert_eq!((out[0], out[4]), (0x04, code));
        }
    }
}
