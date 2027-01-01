//! The one number a board keeps through power-off: the dongle the number of
//! its band, the band the channel the user moved it to.
//!
//! ```text
//! mark(4)  value(4)  value with every bit turned over(4)
//! ```
//!
//! Erased flash (all ones), a half-written record and a record of the other
//! board all read as "nothing stored".

/// Mark of the dongle's record.
pub const BAND_NUMBER: u32 = u32::from_le_bytes(*b"OHb1");
/// Mark of the band's record.
pub const CHANNEL: u32 = u32::from_le_bytes(*b"OHc1");
/// Bytes of a record.
pub const LEN: usize = 12;

pub fn encode(mark: u32, value: u32) -> [u8; LEN] {
    let mut out = [0; LEN];
    out[..4].copy_from_slice(&mark.to_le_bytes());
    out[4..8].copy_from_slice(&value.to_le_bytes());
    out[8..].copy_from_slice(&(!value).to_le_bytes());
    out
}

pub fn decode(mark: u32, bytes: &[u8; LEN]) -> Option<u32> {
    let word =
        |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    (word(0) == mark && word(4) == !word(8)).then(|| word(4))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_comes_back_and_nothing_else_does() {
        for value in [0, 1, 0xDEAD_BEEF, u32::MAX] {
            let stored = encode(BAND_NUMBER, value);
            assert_eq!(decode(BAND_NUMBER, &stored), Some(value));
            assert_eq!(decode(CHANNEL, &stored), None);
            for at in 0..LEN {
                let mut bad = stored;
                bad[at] ^= 0x10;
                assert_eq!(decode(BAND_NUMBER, &bad), None, "byte {at}");
            }
        }
        assert_eq!(decode(BAND_NUMBER, &[0xFF; LEN]), None);
        assert_eq!(decode(BAND_NUMBER, &[0; LEN]), None);
        // Written up to the value only.
        let mut half = encode(BAND_NUMBER, 7);
        half[8..].fill(0xFF);
        assert_eq!(decode(BAND_NUMBER, &half), None);
    }
}
