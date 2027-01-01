//! Curves over frequency, minimum-phase filters, resampling and noise.

use realfft::RealFftPlanner;
use realfft::num_complex::Complex32;
use std::f32::consts::PI;

/// Octave bands in which materials and decay are described: 63 Hz to 16 kHz.
pub(crate) const BANDS: usize = 9;
/// One value per octave band.
pub(crate) type Curve = [f32; BANDS];

/// Centre of an octave band in Hz.
pub(crate) fn centre(band: usize) -> f32 {
    62.5 * (1 << band) as f32
}

/// Position of a frequency on the scale of band numbers, held at both ends.
fn band_position(hz: f32) -> f32 {
    (hz.max(1.0) / centre(0))
        .log2()
        .clamp(0.0, (BANDS - 1) as f32)
}

/// How much each band counts at a frequency. The two weights add up to 1.
pub(crate) fn band_weights(hz: f32) -> (usize, f32, f32) {
    let position = band_position(hz);
    let band = (position as usize).min(BANDS - 2);
    let upper = 0.5 - 0.5 * (PI * (position - band as f32)).cos();
    (band, 1.0 - upper, upper)
}

/// The curve's value at a frequency, smooth between the bands.
pub(crate) fn at(curve: &Curve, hz: f32) -> f32 {
    let (band, lower, upper) = band_weights(hz);
    curve[band] * lower + curve[band + 1] * upper
}

/// Logarithm of the spectrum (gain and phase) of the minimum-phase filter whose gain has the
/// natural logarithm `log_gain(hz)`. Such logarithms can be scaled and added, which makes one
/// filter of many reflections without further transforms. Returns `size / 2 + 1` bins.
pub(crate) fn minimum_phase(
    size: usize,
    rate: f32,
    planner: &mut RealFftPlanner<f32>,
    log_gain: impl Fn(f32) -> f32,
) -> Vec<Complex32> {
    // Finer than asked for, so that the cepstrum does not wrap around.
    const FINER: usize = 8;
    let long = size * FINER;
    let forward = planner.plan_fft_forward(long);
    let inverse = planner.plan_fft_inverse(long);
    let mut spectrum: Vec<Complex32> = (0..=long / 2)
        .map(|bin| Complex32::new(log_gain(bin as f32 * rate / long as f32), 0.0))
        .collect();
    let mut cepstrum = inverse.make_output_vec();
    inverse
        .process(&mut spectrum, &mut cepstrum)
        .expect("buffer lengths match the plan");
    let scale = 1.0 / long as f32;
    for (i, value) in cepstrum.iter_mut().enumerate() {
        *value *= match i {
            0 => scale,
            i if i == long / 2 => scale,
            i if i < long / 2 => 2.0 * scale,
            _ => 0.0,
        };
    }
    forward
        .process(&mut cepstrum, &mut spectrum)
        .expect("buffer lengths match the plan");
    spectrum.iter().step_by(FINER).copied().collect()
}

/// Half the length of the interpolation filter, in samples.
const REACH: isize = 16;

/// A sinc under a Hann-like window; 1 at 0 and 0 at all other whole numbers.
fn windowed_sinc(x: f32, reach: f32) -> f32 {
    if x.abs() < 1e-6 {
        return 1.0;
    }
    if x.abs() >= reach {
        return 0.0;
    }
    let window = (0.5 * PI * x / reach).cos();
    (PI * x).sin() / (PI * x) * window * window
}

/// Adds `gain * input` to `output`, later by `shift` samples, which may be negative or a
/// fraction. What falls outside `output` is lost.
pub(crate) fn add_shifted(input: &[f32], shift: f32, gain: f32, output: &mut [f32]) {
    let whole = shift.floor();
    let fraction = shift - whole;
    let whole = whole as isize;
    let mut kernel = [0.0; 2 * REACH as usize];
    if fraction < 1e-4 {
        kernel[REACH as usize - 1] = gain;
    } else {
        let sine = (PI * fraction).sin() / PI;
        for (i, tap) in kernel.iter_mut().enumerate() {
            // Taps stand at -REACH + 1 ..= REACH around the whole part of the shift.
            let offset = i as isize - REACH + 1;
            let x = offset as f32 - fraction;
            let window = (0.5 * PI * x / REACH as f32).cos();
            let sign = if offset % 2 == 0 { -1.0 } else { 1.0 };
            *tap = gain * sign * sine / x * window * window;
        }
    }
    for (i, &tap) in kernel.iter().enumerate() {
        if tap == 0.0 {
            continue;
        }
        let start = whole + i as isize - REACH + 1;
        let skip = (-start).max(0) as usize;
        let to = start.max(0) as usize;
        if skip >= input.len() || to >= output.len() {
            continue;
        }
        for (o, v) in output[to..].iter_mut().zip(&input[skip..]) {
            *o += tap * v;
        }
    }
}

/// Converts ear responses between sample rates. All of them get the same small delay.
pub(crate) struct Resampler {
    from: u32,
    to: u32,
}

impl Resampler {
    pub(crate) fn new(from: u32, to: u32) -> Self {
        Self { from, to }
    }

    /// Keeps the gain of the filter that `input` stands for.
    pub(crate) fn convert(&self, input: &[f32]) -> Vec<f32> {
        if self.from == self.to {
            return input.to_vec();
        }
        let step = f64::from(self.from) / f64::from(self.to);
        // Below the lower of the two limits.
        let cutoff = (1.0 / step).min(1.0) as f32;
        let reach = REACH as f32 / cutoff;
        let lead = f64::from(reach) / step;
        let length = (input.len() as f64 / step + 2.0 * lead).ceil() as usize;
        (0..length)
            .map(|i| {
                let centre = (i as f64 - lead.ceil()) * step;
                let first = (centre - f64::from(reach)).ceil().max(0.0) as usize;
                let last = (centre + f64::from(reach)).floor();
                if last < 0.0 {
                    return 0.0;
                }
                let last = (last as usize + 1).min(input.len());
                if first >= last {
                    return 0.0;
                }
                input[first..last]
                    .iter()
                    .enumerate()
                    .map(|(j, v)| {
                        let x = ((first + j) as f64 - centre) as f32;
                        v * windowed_sinc(x * cutoff, REACH as f32)
                    })
                    .sum::<f32>()
                    * cutoff
                    * step as f32
            })
            .collect()
    }
}

/// SplitMix64: small, fast and the same everywhere.
pub(crate) struct Random(u64);

impl Random {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Between -1 and 1.
    pub(crate) fn uniform(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 23) as f32 - 1.0
    }

    /// Two independent normal values of variance 1.
    pub(crate) fn normal_pair(&mut self) -> (f32, f32) {
        loop {
            let (x, y) = (self.uniform(), self.uniform());
            let square = x * x + y * y;
            if square > 0.0 && square < 1.0 {
                let scale = (-2.0 * square.ln() / square).sqrt();
                return (x * scale, y * scale);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_moves_a_sine_by_a_fraction() {
        let tone = |t: f32| (0.4 * t).sin();
        let input: Vec<f32> = (0..200).map(|i| tone(i as f32)).collect();
        for shift in [-3.25, -0.5, 0.0, 0.3, 7.75] {
            let mut output = vec![0.0; 200];
            add_shifted(&input, shift, 0.5, &mut output);
            for (i, v) in output.iter().enumerate().take(160).skip(40) {
                let want = 0.5 * tone(i as f32 - shift);
                assert!((v - want).abs() < 1e-3, "shift {shift}: {v} not {want}");
            }
        }
    }

    #[test]
    fn resampling_keeps_gain_and_tone() {
        for (from, to) in [(44_100, 48_000), (48_000, 44_100), (48_000, 96_000)] {
            let mut input = vec![0.0; 100];
            input[50] = 1.0;
            let output = Resampler::new(from, to).convert(&input);
            for hz in [0.0, 1000.0, 10_000.0, 16_000.0] {
                let (mut re, mut im) = (0.0, 0.0);
                for (i, v) in output.iter().enumerate() {
                    let phase = 2.0 * PI * hz * i as f32 / to as f32;
                    re += v * phase.cos();
                    im += v * phase.sin();
                }
                let gain = (re * re + im * im).sqrt();
                assert!((gain - 1.0).abs() < 0.03, "{from} to {to}, {hz} Hz: {gain}");
            }
        }
    }

    #[test]
    fn minimum_phase_of_a_one_pole_filter() {
        let (size, rate, pole) = (256, 48_000.0, 0.7f32);
        let exact = |hz: f32| {
            let phase = -2.0 * PI * hz / rate;
            1.0 / (Complex32::new(1.0, 0.0) - pole * Complex32::from_polar(1.0, phase))
        };
        let got = minimum_phase(size, rate, &mut RealFftPlanner::new(), |hz| {
            exact(hz).norm().ln()
        });
        for (bin, value) in got.iter().enumerate() {
            let want = exact(bin as f32 * rate / size as f32);
            assert!((value.exp() - want).norm() < 1e-3, "bin {bin}");
        }
    }

    #[test]
    fn band_weights_add_up() {
        for hz in [0.0, 20.0, 62.5, 100.0, 1234.0, 16_000.0, 30_000.0] {
            let (band, lower, upper) = band_weights(hz);
            assert!(band + 1 < BANDS && (lower + upper - 1.0).abs() < 1e-6);
        }
        assert!((at(&[0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0], 1000.0) - 4.0).abs() < 1e-5);
    }
}
