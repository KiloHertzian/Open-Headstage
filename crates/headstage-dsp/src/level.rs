//! ITU-R BS.1770 K-weighted equal-loudness calculation and hearing-safety bounds.

use realfft::RealFftPlanner;
use realfft::num_complex::Complex;

pub const MIN_LOUDNESS_DB: f64 = -80.0;
pub const STEREO_CORRELATION: f64 = 0.5;

/// Loudness gain of a 4-path stereo room `[ll, lr, rl, rr]` relative to stereo bypass.
pub fn room_loudness_gain(paths: &[Vec<f32>], rate: u32) -> f64 {
    let power = |bin: &[Complex<f64>]| pair_power(bin[0], bin[2]) + pair_power(bin[1], bin[3]);
    louder_than(2.0, paths, rate, power)
}

/// Loudness gain of a 2-channel diagonal filter `[left, right]` relative to stereo bypass.
pub fn diagonal_loudness_gain(left: &[f32], right: &[f32], rate: u32) -> f64 {
    let paths = [left.to_vec(), right.to_vec()];
    let power = |bin: &[Complex<f64>]| bin[0].norm_sqr() + bin[1].norm_sqr();
    louder_than(2.0, &paths, rate, power)
}

/// Highest single-frequency gain across any path.
pub fn peak_gain(paths: &[Vec<f32>]) -> f64 {
    let mut planner = RealFftPlanner::new();
    let mut peak = 0f64;
    for path in paths {
        let size = (2 * path.len()).max(64).next_power_of_two();
        peak = spectrum(&mut planner, path, size)
            .iter()
            .map(|c| c.norm())
            .fold(peak, f64::max);
    }
    peak
}

pub fn check_safety_level(
    name: &str,
    loudness: f64,
    peak: f64,
    max_loudness_db: f64,
    max_peak_db: f64,
) -> Result<(), String> {
    let [loud_db, peak_db] = [loudness, peak].map(|g| 20.0 * g.log10());
    if !loud_db.is_finite() || loud_db < MIN_LOUDNESS_DB {
        return Err(format!("{name} is silent"));
    }
    if !(loud_db <= max_loudness_db && peak_db <= max_peak_db) {
        return Err(format!(
            "{name} exceeds safe gain limits ({loud_db:.1} dB average, {peak_db:.1} dB peak)"
        ));
    }
    Ok(())
}

fn pair_power(l: Complex<f64>, r: Complex<f64>) -> f64 {
    l.norm_sqr() + r.norm_sqr() + 2.0 * STEREO_CORRELATION * (l * r.conj()).re
}

fn louder_than(
    original: f64,
    paths: &[Vec<f32>],
    rate: u32,
    power: impl Fn(&[Complex<f64>]) -> f64,
) -> f64 {
    let longest = paths.iter().map(Vec::len).max().unwrap_or(0);
    let size = longest.max(2 * rate as usize).next_power_of_two();
    let mut planner = RealFftPlanner::new();
    let spectra: Vec<_> = paths
        .iter()
        .map(|p| spectrum(&mut planner, p, size))
        .collect();
    let step = f64::from(rate) / size as f64;
    let (mut wet, mut dry) = (0.0, 0.0);
    let mut here = Vec::with_capacity(spectra.len());
    for bin in 1..spectra[0].len() {
        let hz = bin as f64 * step;
        if (20.0..=20_000.0).contains(&hz) {
            let weight = k_weighting(hz) / hz;
            here.clear();
            here.extend(spectra.iter().map(|s| s[bin]));
            wet += weight * power(&here);
            dry += weight * original;
        }
    }
    if dry == 0.0 { 0.0 } else { (wet / dry).sqrt() }
}

pub fn k_weighting(hz: f64) -> f64 {
    const FILTERS: [([f64; 3], [f64; 3]); 2] = [
        (
            [1.535_124_859_586_97, -2.691_696_189_406_38, 1.198_392_810_852_85],
            [1.0, -1.690_659_293_182_41, 0.732_480_774_215_85],
        ),
        (
            [1.0, -2.0, 1.0],
            [1.0, -1.990_047_454_833_98, 0.990_072_250_366_21],
        ),
    ];
    let z = Complex::from_polar(1.0, -std::f64::consts::TAU * hz / 48_000.0);
    let power = |[a, b, c]: [f64; 3]| ((z * c + b) * z + a).norm_sqr();
    FILTERS.iter().map(|&(b, a)| power(b) / power(a)).product()
}

fn spectrum(planner: &mut RealFftPlanner<f64>, path: &[f32], size: usize) -> Vec<Complex<f64>> {
    let fft = planner.plan_fft_forward(size);
    let mut time = fft.make_input_vec();
    for (t, x) in time.iter_mut().zip(path) {
        *t = f64::from(*x);
    }
    let mut freq = fft.make_output_vec();
    let _ = fft.process(&mut time, &mut freq);
    freq
}
