//! Zero-delay Kaiser-windowed sinc sample-rate conversion and tail trimming for impulse responses.

use headstage_core::MAX_TAPS;

const CROSSINGS: f64 = 64.0;
const PASSBAND: f64 = 0.97;

/// Converts an impulse response between sample rates, folding pre-time-zero energy forward so zero
/// latency is added and low-frequency gain stays accurate.
pub fn convert(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to {
        return x.to_vec();
    }
    let (from, to) = (f64::from(from), f64::from(to));
    let step = from / to;
    let cutoff = PASSBAND * (to / from).min(1.0);
    let half = CROSSINGS / cutoff;
    let table = SincTable::new();
    let at = |t: f64| -> f64 {
        let first = (t - half).ceil().max(0.0) as usize;
        let last = ((t + half).floor() as usize + 1).min(x.len());
        (first..last)
            .map(|i| f64::from(x[i]) * table.at((t - i as f64).abs() * cutoff))
            .sum()
    };
    let len = ((x.len() as f64 + half) / step).ceil() as usize;
    let before_zero = (half / step) as usize;
    (0..len)
        .map(|n| {
            let mut y = at(n as f64 * step);
            if n > 0 && n <= before_zero {
                let t = n as f64 * step;
                let reach = ((half - t) as usize + 1).min(x.len());
                y += (0..reach)
                    .map(|i| f64::from(x[i]) * table.at((t + i as f64) * cutoff))
                    .sum::<f64>();
            }
            (y * cutoff * step) as f32
        })
        .collect()
}

/// Trims trailing sub-`-300 dB` silence and fades if exceeding [`MAX_TAPS`].
pub fn trim(paths: &mut [Vec<f32>]) {
    for x in paths.iter_mut().flatten() {
        if x.abs() < 1e-15 {
            *x = 0.0;
        }
    }
    let used = paths
        .iter()
        .filter_map(|p| p.iter().rposition(|x| *x != 0.0))
        .max()
        .map_or(1, |last| last + 1);
    for p in paths {
        p.truncate(used);
        shorten(p);
    }
}

pub fn shorten(path: &mut Vec<f32>) {
    const FADE: usize = MAX_TAPS / 16;
    if path.len() > MAX_TAPS {
        path.truncate(MAX_TAPS);
        for (i, x) in path.iter_mut().rev().take(FADE).enumerate() {
            *x *= i as f32 / FADE as f32;
        }
    }
}

struct SincTable(Vec<f64>);

impl SincTable {
    const PER_CROSSING: f64 = 2048.0;

    fn new() -> Self {
        let beta = 10.0;
        let len = (CROSSINGS * Self::PER_CROSSING) as usize;
        let denom = bessel_i0(beta);
        let value = |i: usize| {
            let x = i as f64 / Self::PER_CROSSING;
            let sinc = if i == 0 {
                1.0
            } else {
                let a = std::f64::consts::PI * x;
                a.sin() / a
            };
            let w = (1.0 - (x / CROSSINGS).powi(2)).max(0.0).sqrt();
            sinc * bessel_i0(beta * w) / denom
        };
        let mut table: Vec<f64> = (0..=len).map(value).collect();
        table.push(0.0);
        Self(table)
    }

    fn at(&self, x: f64) -> f64 {
        let place = x * Self::PER_CROSSING;
        let i = place as usize;
        match self.0.get(i..i + 2) {
            Some(pair) => pair[0] + (pair[1] - pair[0]) * (place - i as f64),
            None => 0.0,
        }
    }
}

fn bessel_i0(x: f64) -> f64 {
    let quarter = x * x / 4.0;
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > sum * 1e-16 {
        term *= quarter / (k * k);
        sum += term;
        k += 1.0;
    }
    sum
}
