//! What goes over the air: the payload of one IEEE 802.15.4 packet.
//!
//! ```text
//! reading:  14  band(4)  session(2)  body(19)     26 bytes
//! pair:     24  band(4)                            5 bytes
//! ```
//!
//! `band` is the number of the chip in the band, lowest byte first. `session`
//! is a random number drawn when the band starts. `body` is the tracker
//! message without its five fixed bytes ([`headstage_tracker_wire::body`]).
//!
//! The first byte sits where an 802.15.4 device expects the frame type. Both
//! values name the type 4, which the standard of 2006 reserves, so that other
//! devices on the channel (Zigbee, Thread) drop the packet.

use headstage_tracker_wire::{BODY_LEN, MESSAGE_LEN, Message, body, from_body};

/// First byte of a reading.
pub const READING: u8 = 0x14;
/// First byte of a pairing frame.
pub const PAIR: u8 = 0x24;
/// Bytes of a reading.
pub const READING_LEN: usize = 7 + BODY_LEN;
/// Bytes of a pairing frame.
pub const PAIR_LEN: usize = 5;

/// A frame that was understood.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Frame {
    /// One reading. `message` is what the dongle sends to the computer.
    Reading {
        band: u32,
        session: u16,
        counter: u16,
        centre: u8,
        message: [u8; MESSAGE_LEN],
    },
    /// A band asking to be listened to.
    Pair { band: u32 },
}

/// The frame for one encoded tracker message.
pub fn reading(band: u32, session: u16, message: &[u8; MESSAGE_LEN]) -> [u8; READING_LEN] {
    let mut out = [0; READING_LEN];
    out[0] = READING;
    out[1..5].copy_from_slice(&band.to_le_bytes());
    out[5..7].copy_from_slice(&session.to_le_bytes());
    out[7..].copy_from_slice(&body(message));
    out
}

/// The pairing frame of a band.
pub fn pair(band: u32) -> [u8; PAIR_LEN] {
    let mut out = [0; PAIR_LEN];
    out[0] = PAIR;
    out[1..].copy_from_slice(&band.to_le_bytes());
    out
}

/// Reads a payload. Anything that is not exactly one of the two frames, or a
/// reading whose message would be refused by the computer, gives `None`.
pub fn parse(payload: &[u8]) -> Option<Frame> {
    let band = u32::from_le_bytes(payload.get(1..5)?.try_into().ok()?);
    match (payload[0], payload.len()) {
        (PAIR, PAIR_LEN) => Some(Frame::Pair { band }),
        (READING, READING_LEN) => {
            let message = from_body(payload[7..].try_into().ok()?);
            let read = Message::parse(&message)?;
            Some(Frame::Reading {
                band,
                session: u16::from_le_bytes([payload[5], payload[6]]),
                counter: read.counter,
                centre: read.centre,
                message,
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message() -> [u8; MESSAGE_LEN] {
        Message {
            counter: 1234,
            centre: 5,
            start: 6,
            time_us: 7_000_000,
            orientation: [0.5, 0.5, -0.5, 0.5],
        }
        .encode()
    }

    #[test]
    fn a_reading_arrives_as_it_was_sent() {
        let sent = reading(0xA1B2_C3D4, 0xBEEF, &message());
        assert_eq!(sent.len(), 26);
        assert_eq!(sent[1..5], [0xD4, 0xC3, 0xB2, 0xA1]);
        assert_eq!(
            parse(&sent),
            Some(Frame::Reading {
                band: 0xA1B2_C3D4,
                session: 0xBEEF,
                counter: 1234,
                centre: 5,
                message: message(),
            })
        );
    }

    #[test]
    fn a_pairing_frame_arrives() {
        assert_eq!(parse(&pair(77)), Some(Frame::Pair { band: 77 }));
    }

    #[test]
    fn other_lengths_kinds_and_damaged_bodies_are_refused() {
        let good = reading(1, 2, &message());
        for len in 0..READING_LEN {
            assert_eq!(parse(&good[..len]), None, "{len}");
        }
        let mut long = [0; READING_LEN + 1];
        long[..READING_LEN].copy_from_slice(&good);
        assert_eq!(parse(&long), None);
        // Every byte of the body is covered by the message's check.
        for index in 7..READING_LEN {
            let mut bad = good;
            bad[index] ^= 1;
            assert_eq!(parse(&bad), None, "byte {index}");
        }
        for kind in 0..=255u8 {
            if kind != READING && kind != PAIR {
                let mut other = good;
                other[0] = kind;
                assert_eq!(parse(&other), None);
            }
        }
        let mut long_pair = [0; 6];
        long_pair[..5].copy_from_slice(&pair(1));
        assert_eq!(parse(&long_pair), None);
    }

    #[test]
    fn both_kinds_are_a_reserved_802_15_4_frame_type() {
        for kind in [READING, PAIR] {
            assert_eq!(kind & 0x07, 4);
        }
    }
}
