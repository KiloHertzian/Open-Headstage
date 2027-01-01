//! Sample-rate conversion of impulse responses with a Kaiser-windowed sinc.

use std::f64::consts::PI;

/// Flat up to here, as a share of the lower Nyquist frequency: 20 kHz at 44.1 kHz. Everything
/// above that Nyquist frequency is gone.
const PASS: f64 = 20.0 / 22.05;
/// The middle of the transition band.
const CUTOFF: f64 = (1.0 + PASS) / 2.0;
/// Reach of the kernel to each side, in samples of the lower rate, and its window shape. By
/// Kaiser's formulas, these give errors of -100 dB for this transition band.
const REACH: f64 = 70.0;
const BETA: f64 = 10.1;
/// Table steps per sample. Linear interpolation between them errs by less than -120 dB.
const STEPS: f64 = 1024.0;
/// Share of a path's energy that may be cut off before time zero: -60 dB.
const CUT: f64 = 1e-6;
/// Room for what the kernel adds at both ends, at any pair of rates allowed in this crate.
pub const EXTRA: usize = 16_384;

/// Converts responses that belong together. They keep their gain at every frequency and
/// their timing against each other.
///
/// The kernel reaches ahead in time. Where that would put sound before the first sample, all of them
/// start later by the same time, 1.6 ms at most from 44.1 kHz up. Files with a little silence at
/// the start need no such delay.
pub fn convert<const N: usize>(paths: &[Vec<f32>; N], from: f64, to: f64) -> [Vec<f32>; N] {
    if from == to {
        return paths.clone();
    }
    let lower = from.min(to);
    // Reach in input samples and in output samples.
    let reach = REACH * from / lower;
    let before = (REACH * to / lower).ceil() as usize;
    let length = paths[0].len();
    let after = (length as f64 * to / from).ceil() as usize + before;

    let table = table();
    let mut out: [Vec<f64>; N] = std::array::from_fn(|_| Vec::with_capacity(before + after));
    let mut weights = Vec::new();
    for n in 0..before + after {
        // This output sample's time, in input samples.
        let time = (n as f64 - before as f64) * from / to;
        let first = (time - reach).ceil().max(0.0) as usize;
        let last = ((time + reach).floor().max(-1.0) as isize + 1) as usize;
        let span = first..last.clamp(first, length.max(first));
        weights.clear();
        // More samples per second would otherwise mean more gain.
        weights.extend(
            span.clone()
                .map(|i| kernel(&table, (time - i as f64).abs() * lower / from) * lower / to),
        );
        for (out, path) in out.iter_mut().zip(paths) {
            let taps = path.get(span.clone()).unwrap_or_default();
            out.push(
                taps.iter()
                    .zip(&weights)
                    .map(|(&x, w)| f64::from(x) * w)
                    .sum(),
            );
        }
    }

    let start = out
        .iter()
        .map(|path| before.min(quiet_samples(path)))
        .min()
        .unwrap_or(0);
    out.map(|path| path[start..].iter().map(|&x| x as f32).collect())
}

/// How many samples at the start hold no more than [`CUT`] of the energy.
fn quiet_samples(path: &[f64]) -> usize {
    let limit = CUT * path.iter().map(|x| x * x).sum::<f64>();
    let mut energy = 0.0;
    path.iter()
        .take_while(|&x| {
            energy += x * x;
            energy <= limit
        })
        .count()
}

/// One half of the kernel, in steps of 1/[`STEPS`] samples of the lower rate.
fn table() -> Vec<f64> {
    let mut table: Vec<f64> = (0..=(REACH * STEPS) as usize)
        .map(|i| {
            let x = i as f64 / STEPS;
            let phase = PI * CUTOFF * x;
            let sinc = if i == 0 { 1.0 } else { phase.sin() / phase };
            let window = (1.0 - (x / REACH).powi(2)).max(0.0).sqrt();
            CUTOFF * sinc * bessel_i0(BETA * window) / bessel_i0(BETA)
        })
        .collect();
    table.push(0.0);
    table
}

fn kernel(table: &[f64], x: f64) -> f64 {
    let at = x * STEPS;
    let i = at as usize;
    match table.get(i..i + 2) {
        Some(pair) => pair[0] + (pair[1] - pair[0]) * (at - i as f64),
        None => 0.0,
    }
}

/// Modified Bessel function of the first kind, order 0.
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > sum * 1e-15 {
        term *= (x / (2.0 * k)).powi(2);
        sum += term;
        k += 1.0;
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATES: [f64; 5] = [44_100.0, 48_000.0, 88_200.0, 96_000.0, 192_000.0];

    /// Gain and phase at `hz`.
    fn response(path: &[f32], rate: f64, hz: f64) -> (f64, f64) {
        let w = 2.0 * PI * hz / rate;
        let (mut re, mut im) = (0.0, 0.0);
        for (n, &x) in path.iter().enumerate() {
            re += f64::from(x) * (w * n as f64).cos();
            im -= f64::from(x) * (w * n as f64).sin();
        }
        (re.hypot(im), im.atan2(re))
    }

    fn click(length: usize, at: usize, gain: f32) -> Vec<f32> {
        let mut path = vec![0.0; length];
        path[at] = gain;
        path
    }

    /// Four clicks at different times, which must come out as four clicks at the same times.
    /// `early` puts the first one on the very first sample.
    fn check(from: f64, to: f64, early: bool) {
        let first = if early { 0 } else { (from * 0.002) as usize };
        let clicks = [
            (first, 1.0),
            (first + 13, 0.4),
            (first + 37, -0.3),
            (first + 1, 0.9),
        ];
        let paths = clicks.map(|(at, gain)| click(1600, at, gain));
        let out = convert(&paths, from, to);
        let mut delays = [0.0; 4];
        for (i, (at, gain)) in clicks.into_iter().enumerate() {
            let tone = |hz: f64| response(&out[i], to, hz);
            for step in 0..=80 {
                let hz = f64::from(step) * 250.0;
                let db = 20.0 * (tone(hz).0 / f64::from(gain.abs())).log10();
                assert!(
                    db.abs() < 0.05,
                    "{from} to {to}, path {i}: {db} dB at {hz} Hz"
                );
            }
            // Time from the phase at 250 Hz, against where the click was.
            let turned = tone(250.0).1 + 2.0 * PI * 250.0 * at as f64 / from;
            let turned = if gain < 0.0 { turned + PI } else { turned };
            delays[i] = -turned.sin().atan2(turned.cos()) / (2.0 * PI * 250.0);
        }
        // In seconds. Cutting the start by `CUT` moves the time a little. Ears notice 1e-5.
        let slack = if early { 1e-6 } else { 2.5e-7 };
        for delay in delays {
            assert!(
                (delay - delays[0]).abs() < slack,
                "{from} to {to}: {delays:?}"
            );
        }
        let most = if early { 1.7e-3 } else { slack };
        assert!(
            (-slack..most).contains(&delays[0]),
            "{from} to {to}: {delays:?}"
        );
    }

    #[test]
    fn gain_is_flat_and_timing_is_kept() {
        for to in RATES {
            check(48_000.0, to, false);
            check(48_000.0, to, true);
            check(to, 48_000.0, false);
        }
        check(44_100.0, 47_999.5, false);
    }

    /// Going down, nothing may fold back into the audible range. Going up, nothing may appear
    /// above what the file holds.
    #[test]
    fn no_false_tones() {
        let energy = |x: &[f32]| x.iter().map(|x| f64::from(x * x)).sum::<f64>();
        for (from, to, hz) in [
            (96_000.0, 44_100.0, 23_000.0),
            (48_000.0, 44_100.0, 23_000.0),
            (192_000.0, 48_000.0, 30_000.0),
        ] {
            let tone: Vec<f32> = (0..8000)
                .map(|n| {
                    // A smooth start and end, so that the tone has no other frequencies.
                    let fade = (PI * f64::from(n) / 8000.0).sin().powi(4);
                    (fade * (2.0 * PI * hz * f64::from(n) / from).sin()) as f32
                })
                .collect();
            let out = convert(&[(); 4].map(|()| tone.clone()), from, to);
            let left = 10.0 * (energy(&out[0]) / energy(&tone)).log10();
            assert!(left < -90.0, "{from} to {to}: {left} dB");
        }
        let up = convert(&[(); 4].map(|()| click(400, 200, 1.0)), 48_000.0, 96_000.0);
        for hz in (24_100..48_000).step_by(100) {
            let gain = response(&up[0], 96_000.0, f64::from(hz)).0;
            assert!(gain < 1e-4, "{gain} at {hz} Hz");
        }
    }

    #[test]
    fn the_extra_length_covers_the_kernel() {
        for (from, to) in [(8_000.0, 768_000.0), (768_000.0, 8_000.0)] {
            let out = convert(&[(); 4].map(|()| vec![1.0]), from, to);
            assert!(out[0].len() <= EXTRA, "{}", out[0].len());
        }
    }
}
