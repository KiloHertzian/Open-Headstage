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

// src/dsp/delay.rs

use std::f64::consts::PI;

/// Reach of the interpolation kernel to each side, in samples. With this window the passband
/// ends at about 0.92 of Nyquist: 20 kHz at 44.1 kHz.
const REACH: usize = 32;
const KAISER_BETA: f64 = 8.0;

/// Delays `ir` by `delay` samples, which must be finite and not negative.
///
/// Whole samples are a plain shift. A fraction goes through a windowed-sinc interpolator, whose
/// small ripple before sample 0 is cut off so that the result needs no extra latency. That only
/// matters for a response that starts at full level with a delay below [`REACH`] samples.
pub fn apply_delay(ir: &[f32], delay: f64) -> Vec<f32> {
    let nearest = delay.round();
    if (delay - nearest).abs() < 1e-3 {
        // Under 0.03 microseconds, and what single-precision delays leave of whole numbers.
        let mut out = vec![0.0; nearest as usize];
        out.extend_from_slice(ir);
        return out;
    }

    let whole = delay.floor() as usize;
    let fraction = delay - delay.floor();
    // kernel[k] is the weight at an offset of k - (REACH - 1) samples from `whole`.
    let kernel: Vec<f64> = (0..2 * REACH)
        .map(|k| {
            let x = k as f64 - (REACH - 1) as f64 - fraction;
            let window =
                bessel_i0(KAISER_BETA * (1.0 - (x / REACH as f64).powi(2)).max(0.0).sqrt())
                    / bessel_i0(KAISER_BETA);
            (PI * x).sin() / (PI * x) * window
        })
        .collect();

    let mut out = vec![0.0f64; ir.len() + whole + REACH];
    for (i, &sample) in ir.iter().enumerate() {
        for (k, weight) in kernel.iter().enumerate() {
            if let Some(at) = (i + whole + k).checked_sub(REACH - 1) {
                out[at] += f64::from(sample) * weight;
            }
        }
    }
    out.into_iter().map(|v| v as f32).collect()
}

/// Modified Bessel function of the first kind, order 0.
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > sum * 1e-12 {
        term *= (x / (2.0 * k)).powi(2);
        sum += term;
        k += 1.0;
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_delays_are_a_plain_shift() {
        assert_eq!(apply_delay(&[1.0, 2.0], 0.0), [1.0, 2.0]);
        assert_eq!(apply_delay(&[1.0, 2.0], 3.0), [0.0, 0.0, 0.0, 1.0, 2.0]);
        // A whole number that went through single precision.
        assert_eq!(apply_delay(&[1.0], 2.00001), [0.0, 0.0, 1.0]);
    }

    /// Magnitude 1 and the exact phase, up to 20 kHz at 44.1 kHz.
    #[test]
    fn fractional_delays_are_exact_up_to_20_khz() {
        for delay in [40.5, 63.01, 50.25, 71.837] {
            let out = apply_delay(&[1.0], delay);
            for hz in [20.0, 1000.0, 10_000.0, 16_000.0, 20_000.0] {
                let w = 2.0 * PI * hz / 44_100.0;
                let (mut re, mut im) = (0.0, 0.0);
                for (n, &v) in out.iter().enumerate() {
                    // Turned back by the delay, so the ideal result is 1 + 0i.
                    let phase = w * (n as f64 - delay);
                    re += f64::from(v) * phase.cos();
                    im -= f64::from(v) * phase.sin();
                }
                let error = ((re - 1.0).powi(2) + im.powi(2)).sqrt();
                assert!(error < 0.01, "{delay} samples at {hz} Hz: error {error}");
            }
        }
    }

    #[test]
    fn short_fractional_delays_keep_their_place() {
        let out = apply_delay(&[1.0], 0.5);
        assert!((out[0] - out[1]).abs() < 1e-6 && out[0] > 0.6, "{out:?}");
    }
}
