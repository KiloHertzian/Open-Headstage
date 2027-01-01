//! What the headphone correction does to each pitch, for drawing its curve.

use crate::{Band, BandKind, Correction};
use std::f64::consts::TAU;

impl Correction {
    /// Gain in dB of all bands together at frequency `f`, whether or not the correction is on.
    /// The filters are the usual cookbook ones (R. Bristow-Johnson). They have to be the ones
    /// that the caller plays.
    pub fn gain_db(&self, f: f64, sample_rate: f64) -> f64 {
        let bands = self.bands.iter().filter(|b| b.on);
        bands
            .map(|b| 10.0 * power(b, f, sample_rate).max(1e-12).log10())
            .sum()
    }
}

fn power(band: &Band, f: f64, sample_rate: f64) -> f64 {
    let f0 = f64::from(band.frequency_hz).clamp(1.0, 0.49 * sample_rate);
    let (sin, cos) = (TAU * f0 / sample_rate).sin_cos();
    let alpha = sin / (2.0 * f64::from(band.q).max(0.01));
    let a = 10f64.powf(f64::from(band.gain_db) / 40.0);
    let root = 2.0 * a.sqrt() * alpha;
    let (b, a) = match band.kind {
        BandKind::Peak => (
            [1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a],
            [1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a],
        ),
        BandKind::LowShelf => (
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
        BandKind::HighShelf => (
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
        kind => {
            let b = match kind {
                BandKind::LowPass => [(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0],
                BandKind::HighPass => [(1.0 + cos) / 2.0, -1.0 - cos, (1.0 + cos) / 2.0],
                // The cookbook has two. This one is as loud as Q in the middle.
                BandKind::BandPass => [sin / 2.0, 0.0, -sin / 2.0],
                BandKind::Notch => [1.0, -2.0 * cos, 1.0],
                _ => [1.0 - alpha, -2.0 * cos, 1.0 + alpha],
            };
            (b, [1.0 + alpha, -2.0 * cos, 1.0 - alpha])
        }
    };
    let w = TAU * f / sample_rate;
    let size = |c: [f64; 3]| {
        let re = c[0] + c[1] * w.cos() + c[2] * (2.0 * w).cos();
        let im = c[1] * w.sin() + c[2] * (2.0 * w).sin();
        re * re + im * im
    };
    size(b) / size(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(kind: BandKind, f: f64) -> f64 {
        let mut c = Correction::default();
        c.bands[3] = Band {
            on: true,
            kind,
            frequency_hz: 1000.0,
            gain_db: 6.0,
            q: 0.7,
        };
        c.gain_db(f, 48_000.0)
    }

    #[test]
    fn every_kind_has_the_gain_it_is_known_for() {
        let near = |a: f64, b: f64| assert!((a - b).abs() < 0.2, "{a} instead of {b}");
        near(at(BandKind::Peak, 1000.0), 6.0);
        near(at(BandKind::Peak, 20.0), 0.0);
        near(at(BandKind::LowShelf, 20.0), 6.0);
        near(at(BandKind::LowShelf, 15_000.0), 0.0);
        near(at(BandKind::HighShelf, 20.0), 0.0);
        near(at(BandKind::HighShelf, 15_000.0), 6.0);
        near(at(BandKind::LowPass, 20.0), 0.0);
        near(at(BandKind::LowPass, 1000.0), -3.1);
        near(at(BandKind::HighPass, 15_000.0), 0.0);
        near(at(BandKind::BandPass, 1000.0), -3.1);
        near(at(BandKind::AllPass, 1000.0), 0.0);
        near(at(BandKind::AllPass, 300.0), 0.0);
        assert!(at(BandKind::HighPass, 100.0) < -35.0);
        assert!(at(BandKind::Notch, 1000.0) < -60.0);
    }

    #[test]
    fn a_band_that_is_off_does_nothing() {
        let mut c = Correction::default();
        c.bands[0].gain_db = 12.0;
        assert_eq!(c.gain_db(1000.0, 48_000.0), 0.0);
    }
}
