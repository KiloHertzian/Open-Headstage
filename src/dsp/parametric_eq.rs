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

// src/dsp/parametric_eq.rs

use biquad::{Biquad, Coefficients, DirectForm2Transposed, Type};
use nih_plug::prelude::Enum;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum, Serialize, Deserialize, Default)]
pub enum FilterType {
    #[default]
    Peak,
    LowShelf,
    HighShelf,
    LowPass,
    HighPass,
    BandPass,
    Notch,
    AllPass,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BandConfig {
    pub filter_type: FilterType,
    pub center_freq: f32,
    pub q: f32,
    pub gain_db: f32,
    pub enabled: bool,
}

/// Number of taps in the Mastering linear-phase FIR headphone equalizer (odd -> exact integer group delay).
pub const LINEAR_EQ_TAPS: usize = 2049;
/// Group delay of [`linear_phase_fir`] in samples (`1024` samples = `21.33 ms` at 48 kHz).
pub const LINEAR_EQ_DELAY: usize = LINEAR_EQ_TAPS / 2;

/// `None` for settings that give no valid filter.
pub(crate) fn coefficients(config: &BandConfig, sample_rate: f32) -> Option<Coefficients<f64>> {
    let gain = f64::from(config.gain_db);
    let filter_type = match config.filter_type {
        FilterType::Peak => Type::PeakingEQ(gain),
        FilterType::LowShelf => Type::LowShelf(gain),
        FilterType::HighShelf => Type::HighShelf(gain),
        FilterType::LowPass => Type::LowPass,
        FilterType::HighPass => Type::HighPass,
        FilterType::BandPass => Type::BandPass,
        FilterType::Notch => Type::Notch,
        FilterType::AllPass => Type::AllPass,
    };
    headstage_eq::coefficients(filter_type, config.center_freq, config.q, sample_rate)
}

/// Evaluates the combined linear amplitude response of all enabled bands at `freq_hz`.
pub fn combined_magnitude(bands: &[BandConfig], freq_hz: f64, sample_rate: f32) -> f64 {
    let sr = f64::from(sample_rate).max(8_000.0);
    let w = std::f64::consts::TAU * freq_hz.clamp(0.0, sr * 0.4999) / sr;
    let (cw1, sw1) = (w.cos(), w.sin());
    let (cw2, sw2) = ((2.0 * w).cos(), (2.0 * w).sin());
    let mut mag = 1.0_f64;
    for b in bands.iter().filter(|b| b.enabled) {
        if b.filter_type == FilterType::AllPass {
            continue;
        }
        if let Some(c) = coefficients(b, sample_rate) {
            let num_re = c.b0 + c.b1 * cw1 + c.b2 * cw2;
            let num_im = -c.b1 * sw1 - c.b2 * sw2;
            let den_re = 1.0 + c.a1 * cw1 + c.a2 * cw2;
            let den_im = -c.a1 * sw1 - c.a2 * sw2;
            let den2 = (den_re * den_re + den_im * den_im).max(1e-18);
            let h2 = (num_re * num_re + num_im * num_im) / den2;
            mag *= h2.sqrt();
        }
    }
    mag.clamp(1e-4, 64.0)
}

/// Synthesizes a symmetric [`LINEAR_EQ_TAPS`]-tap zero-phase (delayed by [`LINEAR_EQ_DELAY`] samples)
/// FIR filter matching the magnitude of `bands`, with 0 deg phase shift across 20 Hz..20 kHz.
pub fn linear_phase_fir(bands: &[BandConfig], sample_rate: f32) -> Vec<f32> {
    let any_active = bands.iter().any(|b| {
        b.enabled
            && b.filter_type != FilterType::AllPass
            && (b.gain_db.abs() > 1e-4
                || !matches!(
                    b.filter_type,
                    FilterType::Peak | FilterType::LowShelf | FilterType::HighShelf
                ))
    });
    if !any_active {
        let mut pure_delay = vec![0.0_f32; LINEAR_EQ_TAPS];
        pure_delay[LINEAR_EQ_DELAY] = 1.0;
        return pure_delay;
    }

    const N_FFT: usize = 4096;
    let sr = f64::from(sample_rate).max(8_000.0);
    let mut planner = realfft::RealFftPlanner::<f64>::new();
    let c2r = planner.plan_fft_inverse(N_FFT);
    let mut spectrum = c2r.make_input_vec();
    for (k, bin) in spectrum.iter_mut().enumerate() {
        let freq = (k as f64) * sr / (N_FFT as f64);
        let mag = combined_magnitude(bands, freq, sample_rate);
        *bin = realfft::num_complex::Complex::new(mag, 0.0);
    }
    let mut time = c2r.make_output_vec();
    if c2r.process(&mut spectrum, &mut time).is_err() {
        let mut pure_delay = vec![0.0_f32; LINEAR_EQ_TAPS];
        pure_delay[LINEAR_EQ_DELAY] = 1.0;
        return pure_delay;
    }

    let scale = 1.0 / (N_FFT as f64);
    let denom = (LINEAR_EQ_TAPS - 1) as f64;
    let mut taps = vec![0.0_f32; LINEAR_EQ_TAPS];
    // Enforce exact even symmetry around LINEAR_EQ_DELAY so phase rotation is identically 0.0 rad.
    taps[LINEAR_EQ_DELAY] = (time[0] * scale) as f32;
    for d in 1..=LINEAR_EQ_DELAY {
        let n = LINEAR_EQ_DELAY - d;
        let window = 0.5 * (1.0 - (std::f64::consts::TAU * (n as f64) / denom).cos());
        let val = (time[d] * scale * window) as f32;
        taps[LINEAR_EQ_DELAY - d] = val;
        taps[LINEAR_EQ_DELAY + d] = val;
    }
    taps
}

struct Band {
    /// What the coefficients were computed for.
    config: BandConfig,
    left: DirectForm2Transposed<f64>,
    right: DirectForm2Transposed<f64>,
}

pub struct StereoParametricEQ {
    sample_rate: f32,
    bands: Vec<Band>,
}

impl StereoParametricEQ {
    pub fn new(num_bands: usize, sample_rate: f32) -> Self {
        let pass_through = Coefficients {
            a1: 0.0,
            a2: 0.0,
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
        };
        let filter = DirectForm2Transposed::<f64>::new(pass_through);
        let config = BandConfig {
            filter_type: FilterType::Peak,
            center_freq: 1000.0,
            q: 0.7,
            gain_db: 0.0,
            enabled: false,
        };
        Self {
            sample_rate,
            bands: (0..num_bands)
                .map(|_| Band {
                    config,
                    left: filter,
                    right: filter,
                })
                .collect(),
        }
    }

    /// Applies new settings to one band. Does nothing if they are the current ones.
    pub fn set_band(&mut self, index: usize, config: BandConfig) {
        let band = &mut self.bands[index];
        if band.config == config {
            return;
        }
        if config.enabled {
            if !band.config.enabled {
                // What it holds is from when it was last on.
                band.left.reset_state();
                band.right.reset_state();
            }
            if let Some(new) = coefficients(&config, self.sample_rate) {
                band.left.update_coefficients(new);
                band.right.update_coefficients(new);
            }
        }
        band.config = config;
    }

    pub fn process_block(&mut self, left: &mut [f32], right: &mut [f32]) {
        for band in self.bands.iter_mut().filter(|band| band.config.enabled) {
            for sample in left.iter_mut() {
                *sample = band.left.run(f64::from(*sample)) as f32;
            }
            for sample in right.iter_mut() {
                *sample = band.right.run(f64::from(*sample)) as f32;
            }
        }
    }

    pub fn reset(&mut self) {
        for band in &mut self.bands {
            band.left.reset_state();
            band.right.reset_state();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOW_PASS: BandConfig = BandConfig {
        filter_type: FilterType::LowPass,
        center_freq: 1000.0,
        q: 0.707,
        gain_db: 0.0,
        enabled: true,
    };

    #[test]
    fn only_enabled_bands_process() {
        for enabled in [false, true] {
            let mut eq = StereoParametricEQ::new(2, 48_000.0);
            eq.set_band(
                1,
                BandConfig {
                    enabled,
                    ..LOW_PASS
                },
            );
            let (mut left, mut right) = ([0.5], [0.5]);
            eq.process_block(&mut left, &mut right);
            assert_eq!(left[0] != 0.5, enabled);
            assert_eq!(right[0] != 0.5, enabled);
        }
    }

    #[test]
    fn any_setting_gives_stable_coefficients_at_any_rate() {
        for sample_rate in [8000.0, 22_050.0, 44_100.0, 192_000.0, 768_000.0] {
            let types = 0..FilterType::variants().len();
            for filter_type in types.map(FilterType::from_index) {
                for center_freq in [0.0, 20.0, 11_025.0, 20_000.0] {
                    for q in [0.0, 0.1, 10.0] {
                        for gain_db in [-24.0, 0.0, 24.0] {
                            let config = BandConfig {
                                filter_type,
                                center_freq,
                                q,
                                gain_db,
                                enabled: true,
                            };
                            let c = coefficients(&config, sample_rate).expect("valid");
                            assert!(c.b0.is_finite() && c.b1.is_finite() && c.b2.is_finite());
                            // Both poles inside the unit circle.
                            assert!(
                                c.a2.abs() < 1.0 && c.a1.abs() < 1.0 + c.a2,
                                "{config:?} at {sample_rate}: {c:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn linear_phase_fir_is_symmetric_and_matches_band_gains() {
        let bands = [
            BandConfig {
                filter_type: FilterType::LowShelf,
                center_freq: 100.0,
                q: 0.707,
                gain_db: 6.0,
                enabled: true,
            },
            BandConfig {
                filter_type: FilterType::Peak,
                center_freq: 3000.0,
                q: 1.4,
                gain_db: -4.0,
                enabled: true,
            },
        ];
        let fir = linear_phase_fir(&bands, 48_000.0);
        assert_eq!(fir.len(), LINEAR_EQ_TAPS);
        for d in 1..=LINEAR_EQ_DELAY {
            assert_eq!(
                fir[LINEAR_EQ_DELAY - d],
                fir[LINEAR_EQ_DELAY + d],
                "asymmetric at {d}"
            );
        }
        let dc_gain: f32 = fir.iter().sum();
        assert!((dc_gain - 2.0).abs() < 0.08, "dc_gain={dc_gain}");

        let flat = linear_phase_fir(&[], 48_000.0);
        assert_eq!(flat[LINEAR_EQ_DELAY], 1.0);
        assert_eq!(flat.iter().map(|x| x.abs()).sum::<f32>(), 1.0);
    }
}
