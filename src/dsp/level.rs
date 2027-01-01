// Copyright 2025 SignalVerse
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

// src/dsp/level.rs

use headstage_core::Irs;
use realfft::RealFftPlanner;
use std::f64::consts::PI;

/// What counts as audible, in Hz. Without the upper end, the gain would make up for ultrasound
/// that filters measured at 44.1 kHz do not have.
const AUDIBLE: [f64; 2] = [20.0, 20_000.0];
/// Shortest transform used: bins at most 3 Hz apart at 192 kHz.
const MIN_FFT: usize = 65_536;

/// The gain that makes a filter set as loud as the dry signal.
///
/// Loudness here is K-weighted power (ITU-R BS.1770) of pink noise from 20 Hz to 20 kHz, summed
/// over both ears, and averaged over two cases: the same signal in both channels, and unrelated
/// signals.
///
/// Returns `None` if the filters are silent.
pub fn matching_gain(irs: &Irs, sample_rate: f64) -> Option<f32> {
    let paths = [&irs.ll, &irs.lr, &irs.rl, &irs.rr];
    let longest = paths.iter().map(|path| path.len()).max().unwrap_or(0);
    let size = longest.next_power_of_two().max(MIN_FFT);
    let fft = RealFftPlanner::<f64>::new().plan_fft_forward(size);
    let [ll, lr, rl, rr] = paths.map(|path| {
        let mut input = fft.make_input_vec();
        for (to, &from) in input.iter_mut().zip(path) {
            *to = f64::from(from);
        }
        let mut spectrum = fft.make_output_vec();
        // It only fails on wrong buffer lengths, and these come from the plan.
        fft.process(&mut input, &mut spectrum)
            .expect("buffer lengths match the plan");
        spectrum
    });

    let stages = k_weighting(sample_rate);
    let (mut dry, mut wet) = (0.0, 0.0);
    let [low, high] = AUDIBLE.map(|hz| hz * size as f64 / sample_rate);
    for bin in low.ceil() as usize..=(high as usize).min(size / 2) {
        // Pink noise has a power of 1/f; the constant factor cancels out.
        let weight = stages
            .iter()
            .map(|s| s.power(bin as f64 / size as f64))
            .product::<f64>()
            / bin as f64;
        let same = (ll[bin] + rl[bin]).norm_sqr() + (lr[bin] + rr[bin]).norm_sqr();
        let unrelated =
            ll[bin].norm_sqr() + lr[bin].norm_sqr() + rl[bin].norm_sqr() + rr[bin].norm_sqr();
        dry += weight * 2.0;
        wet += weight * (same + unrelated) / 2.0;
    }
    let gain = (dry / wet).sqrt() as f32;
    (gain.is_finite() && gain > 0.0).then_some(gain)
}

struct Biquad {
    b: [f64; 3],
    a: [f64; 3],
}

impl Biquad {
    /// Power gain at `frequency`, as a fraction of the sample rate.
    fn power(&self, frequency: f64) -> f64 {
        let w = 2.0 * PI * frequency;
        let at = |c: &[f64; 3]| {
            let re = c[0] + c[1] * w.cos() + c[2] * (2.0 * w).cos();
            let im = c[1] * w.sin() + c[2] * (2.0 * w).sin();
            re * re + im * im
        };
        at(&self.b) / at(&self.a)
    }
}

/// The two BS.1770 stages (head shelf, then high-pass) at any sample rate. The standard prints
/// coefficients for 48 kHz only; these are the analogue filters behind them.
fn k_weighting(sample_rate: f64) -> [Biquad; 2] {
    let warp = |hz: f64| (PI * hz / sample_rate).tan();

    let (k, q) = (warp(1681.974450955533), 0.7071752369554196);
    let high = 10f64.powf(3.999843853973347 / 20.0);
    let band = high.powf(0.4996667741545416);
    let a0 = 1.0 + k / q + k * k;
    let shelf = Biquad {
        b: [
            (high + band * k / q + k * k) / a0,
            2.0 * (k * k - high) / a0,
            (high - band * k / q + k * k) / a0,
        ],
        a: [1.0, 2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
    };

    let (k, q) = (warp(38.13547087602444), 0.5003270373238773);
    let a0 = 1.0 + k / q + k * k;
    let high_pass = Biquad {
        b: [1.0, -2.0, 1.0],
        a: [1.0, 2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
    };
    [shelf, high_pass]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The coefficients printed in ITU-R BS.1770 for 48 kHz.
    #[test]
    fn k_weighting_matches_the_standard() {
        let [shelf, high_pass] = k_weighting(48_000.0);
        let want = [
            (
                shelf.b,
                [1.53512485958697, -2.69169618940638, 1.19839281085285],
            ),
            (shelf.a, [1.0, -1.69065929318241, 0.73248077421585]),
            (high_pass.b, [1.0, -2.0, 1.0]),
            (high_pass.a, [1.0, -1.99004745483398, 0.99007225036621]),
        ];
        for (got, want) in want {
            for (g, w) in got.iter().zip(want) {
                assert!((g - w).abs() < 1e-8, "{got:?} should be {want:?}");
            }
        }
    }

    fn irs(ll: f32, lr: f32, rl: f32, rr: f32) -> Irs {
        Irs {
            ll: vec![ll],
            lr: vec![lr],
            rl: vec![rl],
            rr: vec![rr],
        }
    }

    #[test]
    fn known_gains() {
        let gain = |irs: &Irs| matching_gain(irs, 44_100.0).unwrap();
        assert!((gain(&irs(1.0, 0.0, 0.0, 1.0)) - 1.0).abs() < 1e-6);
        assert!((gain(&irs(0.25, 0.0, 0.0, 0.25)) - 4.0).abs() < 1e-5);
        // Every path 1: same signal gives power 8, unrelated signals 4, dry is 2.
        assert!((gain(&irs(1.0, 1.0, 1.0, 1.0)) - (2.0f32 / 6.0).sqrt()).abs() < 1e-6);
        // A delay does not change the level.
        let mut late = irs(1.0, 0.0, 0.0, 1.0);
        late.ll = vec![0.0, 0.0, 1.0];
        assert!((gain(&late) - 1.0).abs() < 1e-6);
    }

    /// Resampled filters hold nothing above the file's own Nyquist. That is inaudible and must
    /// not be made up for with gain.
    #[test]
    fn empty_ultrasound_does_not_raise_the_gain() {
        for sample_rate in [48_000.0, 96_000.0, 192_000.0] {
            // Passes everything below 21 kHz.
            let cutoff = 2.0 * 21_000.0 / sample_rate;
            let half = 2000.0;
            let low_pass: Vec<f32> = (0..=2 * half as usize)
                .map(|i| {
                    let t = i as f64 - half;
                    let x = PI * t * cutoff;
                    let sinc = if t == 0.0 { 1.0 } else { x.sin() / x };
                    (cutoff * sinc * (0.5 + 0.5 * (PI * t / half).cos())) as f32
                })
                .collect();
            let filters = Irs {
                ll: low_pass.clone(),
                lr: vec![],
                rl: vec![],
                rr: low_pass,
            };
            let gain = matching_gain(&filters, sample_rate).unwrap();
            let db = 20.0 * gain.log10();
            assert!(db.abs() < 0.02, "{sample_rate} Hz: {db} dB");
        }
    }

    #[test]
    fn silent_filters_have_no_gain() {
        assert_eq!(matching_gain(&irs(0.0, 0.0, 0.0, 0.0), 44_100.0), None);
        let empty = Irs {
            ll: vec![],
            lr: vec![],
            rl: vec![],
            rr: vec![],
        };
        assert_eq!(matching_gain(&empty, 44_100.0), None);
    }
}
