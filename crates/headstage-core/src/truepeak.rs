//! Post-output 4x oversampled inter-sample True-Peak (dBTP) detector.
//!
//! Digital audio limited to `-1.0 dBFS` at discrete sample instants can still
//! reconstruct analog peaks +0.8 to +3.0 dB higher *between* samples inside a
//! DAC's reconstruction filter, an OS mixer resampler, or a Bluetooth AAC/LDAC
//! encoder (ITU-R BS.1770-4 Annex 2).
//!
//! [`TruePeakMeter`] evaluates a 48-tap (4-phase x 12-tap) Hann-windowed sinc
//! polyphase filter on the final post-output stereo stream with zero heap
//! allocations. Phase 0 is centered on integer sample instants (`1.0`), so the
//! measured true peak is guaranteed to be at least as large as the raw digital
//! sample peak.

/// EBU R128 / streaming DAC clip-warning threshold: -0.1 dBTP (`10^(-0.1/20)`).
pub const TRUE_PEAK_CLIP: f32 = 0.988_553_1;

const TAPS: usize = 12;

/// Sub-phases 1..=3 (0.25, 0.50, 0.75 sample offsets) of the 48-tap 4x
/// Hann-windowed sinc polyphase interpolator, DC-normalized to unity (`1.0`).
/// Phase 0 is the exact integer sample at `k = 5`.
const INTER_PHASES: [[f32; TAPS]; 3] = [
    [
        -0.001_630_94,
        0.010_354_99,
        -0.030_093_31,
        0.069_125_30,
        -0.161_381_10,
        0.896_035_24,
        0.288_544_91,
        -0.103_407_11,
        0.046_242_87,
        -0.018_517_12,
        0.004_893_64,
        -0.000_167_36,
    ],
    [
        -0.000_985_12,
        0.010_349_62,
        -0.033_673_15,
        0.080_066_49,
        -0.180_965_97,
        0.625_208_14,
        0.625_208_14,
        -0.180_965_97,
        0.080_066_49,
        -0.033_673_15,
        0.010_349_62,
        -0.000_985_12,
    ],
    [
        -0.000_167_36,
        0.004_893_64,
        -0.018_517_12,
        0.046_242_87,
        -0.103_407_11,
        0.288_544_91,
        0.896_035_24,
        -0.161_381_10,
        0.069_125_30,
        -0.030_093_31,
        0.010_354_99,
        -0.001_630_94,
    ],
];

/// Zero-allocation stereo 4x oversampled True-Peak meter.
#[derive(Clone, Copy, Debug)]
pub struct TruePeakMeter {
    /// Ring buffer of the last 12 samples per ear, doubled (`24`) so contiguous
    /// 12-tap slices can be dotted without modulo wrapping in the inner loop.
    hist: [[f32; TAPS * 2]; 2],
    pos: usize,
}

impl Default for TruePeakMeter {
    fn default() -> Self {
        Self::new()
    }
}

impl TruePeakMeter {
    pub const fn new() -> Self {
        Self {
            hist: [[0.0; TAPS * 2]; 2],
            pos: 0,
        }
    }

    pub fn reset(&mut self) {
        self.hist = [[0.0; TAPS * 2]; 2];
        self.pos = 0;
    }

    /// Evaluates one stereo frame and returns `[left_true_peak, right_true_peak]`.
    #[inline]
    pub fn step(&mut self, left: f32, right: f32) -> [f32; 2] {
        let l = if left.is_finite() { left } else { 0.0 };
        let r = if right.is_finite() { right } else { 0.0 };

        let write = self.pos;
        self.hist[0][write] = l;
        self.hist[0][write + TAPS] = l;
        self.hist[1][write] = r;
        self.hist[1][write + TAPS] = r;

        let next_pos = if write + 1 == TAPS { 0 } else { write + 1 };
        self.pos = next_pos;

        // `next_pos` is the oldest sample in the 12-sample window `next_pos .. next_pos + 12`.
        let win_l = &self.hist[0][next_pos..next_pos + TAPS];
        let win_r = &self.hist[1][next_pos..next_pos + TAPS];

        // Phase 0 (exact integer sample) + current sample immediate guard.
        let mut peak_l = l.abs().max(win_l[5].abs());
        let mut peak_r = r.abs().max(win_r[5].abs());

        for coeffs in &INTER_PHASES {
            let mut sum_l = 0.0f32;
            let mut sum_r = 0.0f32;
            for k in 0..TAPS {
                let c = coeffs[k];
                sum_l += win_l[k] * c;
                sum_r += win_r[k] * c;
            }
            peak_l = peak_l.max(sum_l.abs());
            peak_r = peak_r.max(sum_r.abs());
        }

        [peak_l, peak_r]
    }

    /// Measures a stereo block and returns the maximum 4x True Peak `[left, right]`
    /// observed across all frames in the block.
    pub fn process(&mut self, left: &[f32], right: &[f32]) -> [f32; 2] {
        let mut max_l = 0.0f32;
        let mut max_r = 0.0f32;
        for (&l, &r) in left.iter().zip(right) {
            let [pl, pr] = self.step(l, r);
            max_l = max_l.max(pl);
            max_r = max_r.max(pr);
        }
        [max_l, max_r]
    }
}

/// Converts a linear amplitude into decibels (`dBTP` / `dBFS`), clamped at `-120.0` for silence.
#[inline]
pub fn linear_to_db(amp: f32) -> f32 {
    if amp > 1e-6 && amp.is_finite() {
        20.0 * amp.log10()
    } else {
        -120.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dc_and_single_impulse_never_underread_sample_peak() {
        let mut m = TruePeakMeter::new();
        // Warm the 12-tap window so the initial 0 -> DC square step Gibbs overshoot has passed.
        let _ = m.process(&[0.75; 12], &[-0.5; 12]);
        let [pl, pr] = m.process(&[0.75; 64], &[-0.5; 64]);
        assert!((pl - 0.75).abs() < 1e-4, "dc left: {pl}");
        assert!((pr - 0.50).abs() < 1e-4, "dc right: {pr}");

        // And an abrupt 0 -> 0.90 digital step exhibits real Gibbs reconstruction overshoot (> 1.0)!
        m.reset();
        let [step_l, _] = m.process(&[0.90; 16], &[0.0; 16]);
        assert!(step_l > TRUE_PEAK_CLIP, "step Gibbs overshoot should trip clip: {step_l}");

        m.reset();
        let mut imp = [0.0f32; 32];
        imp[10] = 0.95;
        let [il, _] = m.process(&imp, &[0.0; 32]);
        assert!(il >= 0.95, "impulse underread: {il}");
    }

    #[test]
    fn detects_intersample_clipping_on_fs_over_4_sine_below_0dbfs() {
        // Fs/4 sine sampled at 45, 135, 225, 315 deg: sample peak is 0.80 (-1.94 dBFS, well below
        // the -1.0 dBFS sample limiter ceiling 0.891!), yet true reconstructed analog peak is
        // 0.80 * sqrt(2) = 1.131 (+1.07 dBTP), which clips a DAC!
        let mut m = TruePeakMeter::new();
        let left: Vec<f32> = (0..128)
            .map(|i| match i % 4 {
                0 | 1 => 0.80,
                _ => -0.80,
            })
            .collect();
        let right = vec![0.25; 128];
        let _ = m.process(&left[..12], &right[..12]);
        let [tp_l, tp_r] = m.process(&left[12..], &right[12..]);
        assert!(
            tp_l > 1.10 && tp_l > TRUE_PEAK_CLIP,
            "expected >1.10 true peak on Fs/4 inter-sample transient, got {tp_l}"
        );
        assert!((tp_r - 0.25).abs() < 1e-3);
    }

    #[test]
    fn sanitizes_nan_and_infinity() {
        let mut m = TruePeakMeter::new();
        let [pl, pr] = m.process(&[f32::NAN, 0.2, f32::INFINITY], &[f32::NEG_INFINITY, -0.3, 0.0]);
        assert!(pl.is_finite() && pr.is_finite());
        assert!(pl >= 0.2 && pr >= 0.3);
    }
}
