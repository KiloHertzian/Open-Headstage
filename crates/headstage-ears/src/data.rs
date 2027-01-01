//! The heads in `data/ears.bin`, as `tools/make_ears.py` writes it.
//!
//! After eight bytes `OHEARS1\0` and the four counts of heads, bands, sides and turns there is one
//! record for each head: its name in eight bytes, the time between the ears for each turn in
//! microseconds as `i16` with the low byte first, and for each side the level in each band as `i8`
//! in steps of a quarter dB.

static FILE: &[u8] = include_bytes!("../data/ears.bin");

const START: usize = 12;
const NAME: usize = 8;
/// Bands of 1/12 octave from 200 Hz.
pub(crate) const BANDS: usize = 77;
/// Directions seen from one ear: -170 to 180 degrees in steps of 10, 0 in front, the ear's own side
/// positive.
const SIDES: usize = 36;
/// Directions of 0 to 180 degrees in steps of 10, to either side.
const TURNS: usize = 19;
const RECORD: usize = NAME + 2 * TURNS + SIDES * BANDS;
/// The first records are the dummy heads KU100, KEMAR and Cortex Mk.2. People follow.
pub(crate) const DUMMIES: usize = 3;

const _: () = {
    assert!(FILE.len() > START + DUMMIES * RECORD);
    assert!((FILE.len() - START) % RECORD == 0);
    assert!(FILE[8] as usize == (FILE.len() - START) / RECORD);
    assert!(FILE[9] as usize == BANDS && FILE[10] as usize == SIDES && FILE[11] as usize == TURNS);
};

/// Centre of a band in Hz.
pub(crate) fn hz(band: usize) -> f32 {
    200.0 * (band as f32 / 12.0).exp2()
}

/// The position of a frequency on the scale of band numbers.
pub(crate) fn band_of(hz: f32) -> f32 {
    12.0 * (hz / 200.0).log2()
}

pub(crate) fn people() -> usize {
    (FILE.len() - START) / RECORD - DUMMIES
}

fn record(head: usize) -> &'static [u8] {
    &FILE[START + head * RECORD..][..RECORD]
}

pub(crate) fn name(head: usize) -> &'static str {
    let name = record(head)[..NAME].split(|&byte| byte == 0).next();
    std::str::from_utf8(name.unwrap_or_default()).unwrap_or_default()
}

pub(crate) fn curve(head: usize) -> Curve {
    Curve(&record(head)[NAME..])
}

/// What one head does to sound at ear height, against its own average over all directions.
#[derive(Clone, Copy)]
pub(crate) struct Curve(&'static [u8]);

impl Curve {
    /// Level at an ear, in dB. The angle, -180 to 180 degrees, is positive on the ear's own side.
    /// Nothing if this direction was not measured.
    pub(crate) fn db(self, angle: f32, band: usize) -> Option<f32> {
        // Side 0 is -170 degrees and the last one is 180, which is also -180.
        let position = angle / 10.0 + 17.0;
        between(position, |side| {
            let side = side.rem_euclid(SIDES as i32) as usize;
            match self.0[2 * TURNS + side * BANDS + band] as i8 {
                i8::MIN => None,
                steps => Some(f32::from(steps) * 0.25),
            }
        })
    }

    /// How much later the sound reaches the farther ear, in microseconds, for a speaker 0 to 180
    /// degrees to a side.
    pub(crate) fn time(self, angle: f32) -> Option<f32> {
        between(angle / 10.0, |turn| {
            let at = 2 * usize::try_from(turn).ok().filter(|&turn| turn < TURNS)?;
            match i16::from_le_bytes([self.0[at], self.0[at + 1]]) {
                i16::MIN => None,
                time => Some(f32::from(time)),
            }
        })
    }
}

/// The value at a position between whole numbers, on a straight line.
fn between(position: f32, value: impl Fn(i32) -> Option<f32>) -> Option<f32> {
    let low = position.floor();
    let part = position - low;
    let first = value(low as i32)?;
    if part < 1e-4 {
        return Some(first);
    }
    Some(first * (1.0 - part) + value(low as i32 + 1)? * part)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_heads_are_what_the_code_expects() {
        assert_eq!([name(0), name(1), name(2)], ["D1", "D2", "CORTEX"]);
        assert_eq!(people(), 6);
        for head in DUMMIES..DUMMIES + people() {
            assert!(name(head).starts_with('H'), "{}", name(head));
        }
        assert!((hz(BANDS - 1) - 16_127.0).abs() < 1.0);
        assert!((band_of(hz(40)) - 40.0).abs() < 1e-3);
    }

    /// The levels against the average over all directions stay within what ears do, and the ear on
    /// the speaker's side gets more treble and gets it first.
    #[test]
    fn the_curves_look_like_ears() {
        for head in 0..DUMMIES + people() {
            let curve = curve(head);
            for angle in [30.0, 60.0, 90.0] {
                let treble = |angle| (48..72).map(|b| curve.db(angle, b).unwrap()).sum::<f32>();
                let more = (treble(angle) - treble(-angle)) / 24.0;
                assert!(
                    (5.0..30.0).contains(&more),
                    "{} {angle}: {more}",
                    name(head)
                );
            }
            let time = |angle| curve.time(angle).unwrap();
            assert!(time(0.0) == 0.0 && time(30.0) > 240.0 && time(30.0) < 340.0);
            assert!(time(90.0) > 600.0 && time(90.0) < 850.0, "{}", time(90.0));
            // Straight ahead, where the average over all directions is not far off.
            assert!(curve.db(0.0, 0).unwrap().abs() < 3.0);
        }
    }

    #[test]
    fn values_lie_between_the_measured_directions() {
        let curve = curve(DUMMIES);
        for band in [0, 40, 76] {
            let at = |angle| curve.db(angle, band).unwrap();
            assert_eq!(at(180.0), at(-180.0));
            let middle = (at(30.0) + at(40.0)) / 2.0;
            assert!((at(35.0) - middle).abs() < 1e-4);
            let middle = (at(180.0) + at(-170.0)) / 2.0;
            assert!((at(-175.0) - middle).abs() < 1e-4);
        }
        assert_eq!(curve.time(181.0), None);
        assert_eq!(curve.time(-1.0), None);
    }

    #[test]
    fn the_cortex_is_unknown_behind() {
        let curve = curve(2);
        assert!(curve.db(90.0, 0).is_some() && curve.db(-90.0, 0).is_some());
        assert!(curve.db(95.0, 0).is_none() && curve.db(-95.0, 0).is_none());
        assert!(curve.time(90.0).is_some() && curve.time(91.0).is_none());
    }
}
