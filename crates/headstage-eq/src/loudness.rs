//! How much louder or quieter a correction makes music, so that on and off can be compared at
//! the same loudness.

use crate::filter::{EqProfile, gain_db};
use biquad::Coefficients;
use std::f64::consts::{PI, TAU};

/// What counts as audible, in Hz.
const AUDIBLE: [f64; 2] = [20.0, 20_000.0];
const POINTS_PER_OCTAVE: f64 = 48.0;

/// The change in loudness that `profile` makes, in dB: positive if it is louder with the profile
/// than without. Loudness is the K-weighted power (ITU-R BS.1770) of pink noise from 20 Hz to
/// 20 kHz, the same measure the speaker simulation is matched with.
pub fn loudness_db(profile: &EqProfile, sample_rate: f32) -> f32 {
    let filters: Vec<_> = profile.filters(sample_rate).collect();
    let rate = f64::from(sample_rate);
    let stages = k_weighting(rate);
    let octaves = (AUDIBLE[1].min(0.49 * rate) / AUDIBLE[0]).log2();
    let (mut off, mut on) = (0.0, 0.0);
    // Pink noise has the same power in every octave, so evenly spaced points weigh the same.
    let points = (octaves * POINTS_PER_OCTAVE).max(0.0) as usize;
    for point in 0..points {
        let hz = AUDIBLE[0] * 2f64.powf((point as f64 + 0.5) / POINTS_PER_OCTAVE);
        let angle = TAU * hz / rate;
        let heard: f64 = stages.iter().map(|c| gain_db(c, angle)).sum();
        let change: f64 = filters.iter().map(|c| gain_db(c, angle)).sum();
        off += 10f64.powf(heard / 10.0);
        on += 10f64.powf((heard + change) / 10.0);
    }
    let change = profile.preamp() + 10.0 * (on / off).log10();
    if change.is_finite() {
        change as f32
    } else {
        0.0
    }
}

/// The two BS.1770 stages (head shelf, then high-pass) at any sample rate. The standard prints
/// coefficients for 48 kHz only; these are the analogue filters behind them.
fn k_weighting(sample_rate: f64) -> [Coefficients<f64>; 2] {
    let warp = |hz: f64| (PI * hz / sample_rate).tan();

    let (k, q) = (warp(1681.974450955533), 0.7071752369554196);
    let high = 10f64.powf(3.999843853973347 / 20.0);
    let band = high.powf(0.4996667741545416);
    let a0 = 1.0 + k / q + k * k;
    let shelf = Coefficients {
        b0: (high + band * k / q + k * k) / a0,
        b1: 2.0 * (k * k - high) / a0,
        b2: (high - band * k / q + k * k) / a0,
        a1: 2.0 * (k * k - 1.0) / a0,
        a2: (1.0 - k / q + k * k) / a0,
    };

    let (k, q) = (warp(38.13547087602444), 0.5003270373238773);
    let a0 = 1.0 + k / q + k * k;
    let high_pass = Coefficients {
        b0: 1.0,
        b1: -2.0,
        b2: 1.0,
        a1: 2.0 * (k * k - 1.0) / a0,
        a2: (1.0 - k / q + k * k) / a0,
    };
    [shelf, high_pass]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Band, FilterKind};

    /// The coefficients printed in ITU-R BS.1770 for 48 kHz.
    #[test]
    fn k_weighting_matches_the_standard() {
        let [shelf, high_pass] = k_weighting(48_000.0);
        for (got, want) in [
            (shelf.b0, 1.53512485958697),
            (shelf.b1, -2.69169618940638),
            (shelf.b2, 1.19839281085285),
            (shelf.a1, -1.69065929318241),
            (shelf.a2, 0.73248077421585),
            (high_pass.a1, -1.99004745483398),
            (high_pass.a2, 0.99007225036621),
        ] {
            assert!((got - want).abs() < 1e-8, "{got} should be {want}");
        }
    }

    #[test]
    fn a_plain_gain_changes_loudness_by_that_gain() {
        let profile = EqProfile {
            preamp_db: -6.5,
            bands: vec![],
        };
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            assert!((loudness_db(&profile, rate) + 6.5).abs() < 1e-4);
        }
    }

    #[test]
    fn bass_counts_for_less_than_the_presence_range() {
        let boost = |freq_hz| EqProfile {
            preamp_db: 0.0,
            bands: vec![Band {
                kind: FilterKind::Peak,
                freq_hz,
                q: 1.0,
                gain_db: 6.0,
            }],
        };
        let (bass, presence) = (
            loudness_db(&boost(30.0), 48_000.0),
            loudness_db(&boost(3000.0), 48_000.0),
        );
        assert!(0.0 < bass && bass < presence, "{bass} {presence}");
    }

    #[test]
    fn no_rate_gives_a_number_that_is_not_one() {
        for rate in [0.0, -1.0, 8000.0, f32::NAN, f32::INFINITY] {
            assert!(loudness_db(&EqProfile::default(), rate).is_finite());
        }
    }
}
