//! The filters of a correction, and what they do to each frequency.

use biquad::{Coefficients, Hertz, Type};
use std::f64::consts::TAU;

/// The most bands a profile uses. More are ignored, here and in the processor.
pub const MAX_BANDS: usize = 32;
/// The most a band or the preamp can add. Far more than any correction asks for, and little enough
/// that a wrong file is not a danger.
pub(crate) const MAX_GAIN_DB: f32 = 30.0;
/// The most the preamp can take away.
pub(crate) const MAX_CUT_DB: f32 = 60.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FilterKind {
    Peak,
    LowShelf,
    HighShelf,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    pub kind: FilterKind,
    pub freq_hz: f32,
    pub q: f32,
    pub gain_db: f32,
}

/// A headphone correction: a gain for everything, then filters.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EqProfile {
    pub preamp_db: f32,
    pub bands: Vec<Band>,
}

/// Filter coefficients in double precision: near 20 Hz at 192 kHz, single precision is off by
/// several percent. `None` for settings that give no valid filter.
///
/// The formulas are those of the Audio EQ Cookbook, which AutoEq uses as well.
pub fn coefficients(
    kind: Type<f64>,
    freq_hz: f32,
    q: f32,
    sample_rate: f32,
) -> Option<Coefficients<f64>> {
    let sample_rate = f64::from(sample_rate);
    // Below Nyquist: 20 kHz is a valid setting, also at a sample rate of 22.05 kHz.
    let frequency = f64::from(freq_hz).min(0.49 * sample_rate).max(1.0);
    Coefficients::<f64>::from_params(
        kind,
        Hertz::<f64>::from_hz(sample_rate).ok()?,
        Hertz::<f64>::from_hz(frequency).ok()?,
        f64::from(q).max(0.01),
    )
    .ok()
}

impl Band {
    /// `None` for a band that does nothing or has a setting that is not a number.
    pub(crate) fn coefficients(&self, sample_rate: f32) -> Option<Coefficients<f64>> {
        let numbers = [self.freq_hz, self.q, self.gain_db];
        if self.gain_db == 0.0 || !numbers.iter().all(|n| n.is_finite()) {
            return None;
        }
        let gain = f64::from(self.gain_db.clamp(-MAX_GAIN_DB, MAX_GAIN_DB));
        let kind = match self.kind {
            FilterKind::Peak => Type::PeakingEQ(gain),
            FilterKind::LowShelf => Type::LowShelf(gain),
            FilterKind::HighShelf => Type::HighShelf(gain),
        };
        coefficients(kind, self.freq_hz, self.q, sample_rate)
    }
}

impl EqProfile {
    /// The filters that do something, at most [`MAX_BANDS`].
    pub(crate) fn filters(&self, sample_rate: f32) -> impl Iterator<Item = Coefficients<f64>> + '_ {
        self.bands
            .iter()
            .take(MAX_BANDS)
            .filter_map(move |band| band.coefficients(sample_rate))
    }

    pub(crate) fn preamp(&self) -> f64 {
        if self.preamp_db.is_finite() {
            f64::from(self.preamp_db.clamp(-MAX_CUT_DB, MAX_GAIN_DB))
        } else {
            0.0
        }
    }
}

/// The gain in dB of one filter. `angle` is 2 pi times the frequency over the sample rate.
pub(crate) fn gain_db(c: &Coefficients<f64>, angle: f64) -> f64 {
    // |H|^2 written with sin^2(angle / 2): stays exact at low frequencies, where the usual form
    // subtracts nearly equal numbers.
    let s = (angle / 2.0).sin().powi(2);
    let power = |b0: f64, b1: f64, b2: f64| {
        let sum = b0 + b1 + b2;
        sum * sum - 4.0 * (b0 * b1 + 4.0 * b0 * b2 + b1 * b2) * s + 16.0 * b0 * b2 * s * s
    };
    10.0 * (power(c.b0, c.b1, c.b2) / power(1.0, c.a1, c.a2)).log10()
}

/// The gain in dB of the whole profile, preamp included, at each of `freqs`. Frequencies above
/// half the sample rate get the gain at half the sample rate.
pub fn response_db(profile: &EqProfile, sample_rate: f32, freqs: &[f32]) -> Vec<f32> {
    let filters: Vec<_> = profile.filters(sample_rate).collect();
    let rate = f64::from(sample_rate);
    freqs
        .iter()
        .map(|&hz| {
            let angle = TAU * f64::from(hz).clamp(0.0, rate.max(0.0) / 2.0) / rate;
            let sum: f64 = filters.iter().map(|c| gain_db(c, angle)).sum();
            (profile.preamp() + sum) as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(kind: FilterKind, freq_hz: f32, q: f32, gain_db: f32) -> EqProfile {
        EqProfile {
            preamp_db: 0.0,
            bands: vec![Band {
                kind,
                freq_hz,
                q,
                gain_db,
            }],
        }
    }

    /// The Audio EQ Cookbook written out here, with the complex response taken directly.
    fn cookbook(kind: FilterKind, f0: f64, q: f64, gain: f64, rate: f64, hz: f64) -> f64 {
        let a = 10f64.powf(gain / 40.0);
        let w0 = TAU * f0 / rate;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * q);
        let root = 2.0 * a.sqrt() * alpha;
        let (b, d) = match kind {
            FilterKind::Peak => (
                [1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a],
                [1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a],
            ),
            FilterKind::LowShelf => (
                [
                    a * ((a + 1.0) - (a - 1.0) * cos + root),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
                    a * ((a + 1.0) - (a - 1.0) * cos - root),
                ],
                [
                    (a + 1.0) + (a - 1.0) * cos + root,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cos),
                    (a + 1.0) + (a - 1.0) * cos - root,
                ],
            ),
            FilterKind::HighShelf => (
                [
                    a * ((a + 1.0) + (a - 1.0) * cos + root),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
                    a * ((a + 1.0) + (a - 1.0) * cos - root),
                ],
                [
                    (a + 1.0) - (a - 1.0) * cos + root,
                    2.0 * ((a - 1.0) - (a + 1.0) * cos),
                    (a + 1.0) - (a - 1.0) * cos - root,
                ],
            ),
        };
        let w = TAU * hz / rate;
        let size = |c: [f64; 3]| {
            let re = c[0] + c[1] * w.cos() + c[2] * (2.0 * w).cos();
            let im = c[1] * w.sin() + c[2] * (2.0 * w).sin();
            re.hypot(im)
        };
        20.0 * (size(b) / size(d)).log10()
    }

    #[test]
    fn every_filter_follows_the_cookbook_at_every_rate() {
        for rate in [44_100.0, 48_000.0, 96_000.0, 192_000.0] {
            for kind in [
                FilterKind::Peak,
                FilterKind::LowShelf,
                FilterKind::HighShelf,
            ] {
                for (f0, q, gain) in [
                    (20.0, 0.7, 6.0),
                    (105.0, 0.7, -9.5),
                    (1000.0, 5.0, 6.0),
                    (10_000.0, 0.7, -12.0),
                    (20_000.0, 1.4, 3.0),
                ] {
                    let profile = one(kind, f0, q, gain);
                    let freqs = [20.0, 105.0, 900.0, 1000.0, 7000.0, 19_000.0];
                    let got = response_db(&profile, rate, &freqs);
                    for (hz, got) in freqs.iter().zip(got) {
                        let want = cookbook(
                            kind,
                            f0.into(),
                            q.into(),
                            gain.into(),
                            rate.into(),
                            (*hz).into(),
                        );
                        assert!(
                            (f64::from(got) - want).abs() < 1e-3,
                            "{kind:?} {f0} Hz at {rate}, {hz} Hz: {got} should be {want}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn preamp_and_bands_add_up() {
        let mut profile = one(FilterKind::Peak, 1000.0, 1.0, 4.0);
        profile.bands.push(profile.bands[0]);
        profile.preamp_db = -5.0;
        let got = response_db(&profile, 48_000.0, &[1000.0]);
        assert!((got[0] - 3.0).abs() < 1e-4, "{got:?}");
    }

    #[test]
    fn settings_that_are_not_numbers_do_nothing() {
        for bad in [f32::NAN, f32::INFINITY] {
            let mut profile = one(FilterKind::Peak, bad, 1.0, 4.0);
            profile.bands.push(Band {
                gain_db: bad,
                freq_hz: 100.0,
                ..profile.bands[0]
            });
            profile.preamp_db = bad;
            assert_eq!(response_db(&profile, 48_000.0, &[100.0]), [0.0]);
        }
    }
}
