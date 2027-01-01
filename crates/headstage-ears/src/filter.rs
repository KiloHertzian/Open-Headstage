//! The filters for one speaker, and how they join the early sound to the late one.

use crate::data::{BANDS, band_of};
use crate::{Difference, EARLY_MS, EarsError};
use realfft::RealFftPlanner;
use realfft::num_complex::Complex32;
use std::f32::consts::PI;

/// Length of a filter in seconds: 256 samples at 48 kHz.
const SECONDS: f64 = 256.0 / 48_000.0;
/// The exchange fades out over this many seconds, before the late sound begins.
const FADE: f64 = 0.010;
/// The far ear is moved by this many seconds at most.
const MOST: f64 = 250e-6;
/// Half the length of the filter that moves sound by a part of a sample.
const REACH: usize = 16;

/// The filters for one speaker's sound at the left and at the right ear.
pub(crate) struct Pair {
    filters: [Vec<f32>; 2],
    /// By how many samples each ear is moved. The ear nearer to the speaker stays.
    shift: [f32; 2],
    /// How much of each sample is exchanged. Nothing after the end.
    share: Vec<f32>,
}

impl Pair {
    pub(crate) fn new(change: &Difference, rate: f64) -> Result<Self, EarsError> {
        let filters = [0, 1].map(|ear| minimum_phase(&change.db[ear], rate));
        // The filters move the ears against each other already, by a few microseconds.
        let done = later(&filters, rate);
        let samples = (f64::from(change.right_later) * 1e-6 - done).clamp(-MOST, MOST) * rate;
        let shift = if change.left_is_near {
            [0.0, samples as f32]
        } else {
            [-samples as f32, 0.0]
        };

        // What the last exchanged sample does ends before the late sound begins.
        let after = filters[0].len() + REACH + (MOST * rate).ceil() as usize + 1;
        let end = (EARLY_MS / 1000.0 * rate) as usize - after;
        let fade = (FADE * rate) as usize;
        let share = (0..end)
            .map(|i| match i + fade {
                j if j < end => 1.0,
                j => (0.5 * PI * ((j - end) as f32 + 0.5) / fade as f32)
                    .cos()
                    .powi(2),
            })
            .collect();
        Ok(Self {
            filters,
            shift,
            share,
        })
    }

    pub(crate) fn apply(&self, path: &mut [Vec<f32>; 2]) {
        for ((path, filter), &shift) in path.iter_mut().zip(&self.filters).zip(&self.shift) {
            let mut sound = vec![0.0; path.len().min(self.share.len()) + filter.len() + 1];
            for ((i, sample), &share) in path.iter_mut().enumerate().zip(&self.share) {
                let exchanged = *sample * share;
                *sample -= exchanged;
                for (out, &tap) in sound[i..].iter_mut().zip(filter) {
                    *out += tap * exchanged;
                }
            }
            add_moved(&sound, shift, path);
        }
    }
}

/// The filter with the given levels in the bands and the least possible delay.
fn minimum_phase(db: &[f32], rate: f64) -> Vec<f32> {
    let length = (SECONDS * rate).round() as usize;
    let size = (16 * length).next_power_of_two();
    let mut planner = RealFftPlanner::<f32>::new();
    let (forward, inverse) = (
        planner.plan_fft_forward(size),
        planner.plan_fft_inverse(size),
    );
    let mut spectrum: Vec<Complex32> = (0..=size / 2)
        .map(|bin| {
            let hz = (bin as f64 * rate / size as f64) as f32;
            Complex32::new(level(db, hz) * std::f32::consts::LN_10 / 20.0, 0.0)
        })
        .collect();
    let mut wave = inverse.make_output_vec();
    let valid = "buffer lengths match the plan";
    inverse.process(&mut spectrum, &mut wave).expect(valid);
    // The part of the cepstrum before time 0 is folded onto the part after it.
    for (i, value) in wave.iter_mut().enumerate() {
        *value *= match i {
            0 => 1.0,
            i if i < size / 2 => 2.0,
            i if i == size / 2 => 1.0,
            _ => 0.0,
        } / size as f32;
    }
    forward.process(&mut wave, &mut spectrum).expect(valid);
    for bin in &mut spectrum {
        *bin = bin.exp();
    }
    for end in [0, size / 2] {
        spectrum[end].im = 0.0;
    }
    inverse.process(&mut spectrum, &mut wave).expect(valid);
    wave.truncate(length);
    let fade = length / 4;
    for (i, value) in wave.iter_mut().enumerate() {
        *value /= size as f32;
        if i >= length - fade {
            let part = (i + fade - length) as f32 / fade as f32;
            *value *= (0.5 * PI * part).cos().powi(2);
        }
    }
    wave
}

/// The level at a frequency: held above the bands, and going to 0 dB from 200 Hz down to 100 Hz,
/// where ears do nothing.
fn level(db: &[f32], hz: f32) -> f32 {
    let position = band_of(hz.max(1.0));
    if position < 0.0 {
        let part = (1.0 + position / 12.0).max(0.0);
        return db[0] * (0.5 - 0.5 * (PI * part).cos());
    }
    let position = position.min((BANDS - 1) as f32);
    let band = (position as usize).min(BANDS - 2);
    let part = position - band as f32;
    db[band] * (1.0 - part) + db[band + 1] * part
}

/// How many seconds later sound between 200 Hz and 1.5 kHz comes out of the second filter: where
/// the two match best.
fn later(filters: &[Vec<f32>; 2], rate: f64) -> f64 {
    let bands: Vec<(f64, Complex32)> = (0..=26)
        .map(|i| {
            let hz = 200.0 + 50.0 * f64::from(i);
            let [first, second] = [0, 1].map(|ear| {
                let turn = -2.0 * std::f64::consts::PI * hz / rate;
                (filters[ear].iter().enumerate())
                    .map(|(n, &tap)| tap * Complex32::from_polar(1.0, (turn * n as f64) as f32))
                    .sum::<Complex32>()
            });
            (hz, second * first.conj())
        })
        .collect();
    let match_at = |time: f64| -> f32 {
        let turn = 2.0 * std::f64::consts::PI * time;
        (bands.iter())
            .map(|&(hz, both)| (both * Complex32::from_polar(1.0, (turn * hz) as f32)).re)
            .sum()
    };
    (-300..=300)
        .map(|i| f64::from(i) * 1e-6)
        .max_by(|&a, &b| match_at(a).total_cmp(&match_at(b)))
        .unwrap_or(0.0)
}

/// Adds `sound` to `out`, `shift` samples later. The shift may be negative or a part of a sample.
fn add_moved(sound: &[f32], shift: f32, out: &mut [f32]) {
    let whole = shift.floor();
    let part = shift - whole;
    let reach = REACH as i32;
    for offset in 1 - reach..=reach {
        let x = offset as f32 - part;
        let tap = if x.abs() < 1e-4 {
            1.0
        } else if part < 1e-4 {
            continue;
        } else {
            (PI * x).sin() / (PI * x) * (0.5 * PI * x / REACH as f32).cos().powi(2)
        };
        let start = whole as i32 + offset;
        let skip = start.min(0).unsigned_abs() as usize;
        let from = start.max(0) as usize;
        if skip < sound.len() && from < out.len() {
            for (out, value) in out[from..].iter_mut().zip(&sound[skip..]) {
                *out += tap * value;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gain_db(filter: &[f32], hz: f64, rate: f64) -> f32 {
        let turn = -2.0 * std::f64::consts::PI * hz / rate;
        let sum: Complex32 = (filter.iter().enumerate())
            .map(|(n, &tap)| tap * Complex32::from_polar(1.0, (turn * n as f64) as f32))
            .sum();
        20.0 * sum.norm().log10()
    }

    #[test]
    fn a_filter_has_the_levels_asked_for() {
        // 6 dB up around 1 kHz, 8 dB down around 6 kHz.
        let bump = |band: usize, at: f32, db: f32| db * (-((band as f32 - at) / 5.0).powi(2)).exp();
        let db: Vec<f32> = (0..BANDS)
            .map(|b| bump(b, 28.0, 6.0) + bump(b, 59.0, -8.0))
            .collect();
        for rate in [44_100.0, 48_000.0, 96_000.0, 192_000.0] {
            let filter = minimum_phase(&db, rate);
            for band in (12..BANDS).step_by(4) {
                let hz = f64::from(crate::data::hz(band));
                let got = gain_db(&filter, hz, rate);
                assert!(
                    (got - db[band]).abs() < 0.35,
                    "{rate} {hz}: {got} not {}",
                    db[band]
                );
            }
            assert!(gain_db(&filter, 40.0, rate).abs() < 0.35);
        }
    }

    #[test]
    fn no_change_is_a_single_sample() {
        let filter = minimum_phase(&[0.0; BANDS], 48_000.0);
        assert!((filter[0] - 1.0).abs() < 1e-5);
        assert!(filter[1..].iter().all(|tap| tap.abs() < 1e-5));
    }

    #[test]
    fn moving_keeps_the_sound() {
        let tone = |t: f32| (0.4 * t).sin();
        let sound: Vec<f32> = (0..200).map(|i| tone(i as f32)).collect();
        for shift in [-3.25, -0.5, -2.0, 0.0, 0.3, 7.75] {
            let mut out = vec![0.0; 200];
            add_moved(&sound, shift, &mut out);
            for (i, value) in out.iter().enumerate().take(160).skip(40) {
                let want = tone(i as f32 - shift);
                assert!((value - want).abs() < 2e-3, "{shift}: {value} not {want}");
            }
        }
    }

    #[test]
    fn the_time_between_two_filters_is_found() {
        for late in [-5, 0, 3, 9] {
            let single = |at: i32| (0..64).map(|i| f32::from(i == at)).collect();
            let time = later(&[single(20), single(20 + late)], 48_000.0);
            assert!(
                (time * 48_000.0 - f64::from(late)).abs() < 0.03,
                "{late}: {time}"
            );
        }
    }
}
