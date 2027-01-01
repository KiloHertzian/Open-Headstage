//! Apache-2.0 computed studio room renderer (using built-in SADIE II ear profiles) and ear-swapped
//! measured rooms.

use crate::level::room_loudness_gain;
use headstage_core::{FilterSet, Irs};
use headstage_ears::{Ear, Head, apply_stereo, difference};
use headstage_room::{EarSet, RoomSpec, render};
use std::f32::consts::PI;

/// Built-in Apache-2.0 spherical-head + SADIE II ear model so `headstage-room` renders adjustable
/// studio rooms on every platform without needing external or disputed-licence SOFA files.
pub struct SadieComputedEars {
    ear: Option<Ear>,
}

impl SadieComputedEars {
    pub const fn new(ear: Option<Ear>) -> Self {
        Self { ear }
    }
}

impl EarSet for SadieComputedEars {
    fn sample_rate(&self) -> u32 {
        48_000
    }

    fn response(&self, azimuth_deg: f32, elevation_deg: f32, left: &mut Vec<f32>, right: &mut Vec<f32>) {
        const TAPS: usize = 128;
        const RATE: f32 = 48_000.0;
        // Woodworth-Schlosberg spherical head radius 8.75 cm + pinna elevation shadow
        let az = azimuth_deg.to_radians();
        let el = elevation_deg.to_radians();
        let side = (az.sin() * el.cos()).clamp(-1.0, 1.0);
        // Maximum ITD ~0.68 ms (~32.6 samples @ 48 kHz)
        let extra_us = self
            .ear
            .and_then(|ear| difference(Head::Ku100, ear, azimuth_deg).ok())
            .map_or(0.0, |d| d.right_later);
        let half_itd_samples = 13.5 * side + 0.5 * extra_us * 1e-6 * RATE;

        // Average high-frequency head shadow + SADIE ear spectral delta if chosen
        let ear_tilt = self
            .ear
            .and_then(|ear| difference(Head::Ku100, ear, azimuth_deg).ok());

        for (idx, (out, s)) in [(left, side), (right, -side)].into_iter().enumerate() {
            out.clear();
            out.resize(TAPS, 0.0);
            let center = 36.0 - half_itd_samples.copysign(1.0) * (if idx == 0 { side.signum() } else { -side.signum() }) * half_itd_samples.abs() / half_itd_samples.abs().max(1e-6);
            let delay = if idx == 0 {
                36.0 - half_itd_samples
            } else {
                36.0 + half_itd_samples
            }
            .clamp(8.0, 96.0);
            let _ = center;

            // Broadband head-shadow gain + 1-pole low-pass for contralateral ear
            let direct_gain = (1.0 + 0.38 * s).clamp(0.42, 1.42);
            let hf_adjust_db = ear_tilt.as_ref().map_or(0.0, |d| {
                let slice = &d.db[idx];
                if slice.is_empty() {
                    0.0
                } else {
                    let mid_hi = &slice[slice.len() / 2..];
                    mid_hi.iter().sum::<f32>() / mid_hi.len() as f32
                }
            });
            let presence = 10f32.powf((hf_adjust_db * 0.5).clamp(-6.0, 6.0) / 20.0);

            // Fractional-delay windowed sinc pulse + subtle pinna notch/reflection for elevation
            let whole = delay.floor() as isize;
            let frac = delay - delay.floor();
            for k in -12isize..=12 {
                let pos = whole + k;
                if (0..TAPS as isize).contains(&pos) {
                    let x = k as f32 - frac;
                    let sinc = if x.abs() < 1e-5 {
                        1.0
                    } else {
                        (PI * x).sin() / (PI * x)
                    };
                    let win = 0.5 * (1.0 + (PI * x / 13.0).cos());
                    out[pos as usize] += direct_gain * sinc * win;
                }
            }
            // Mild contralateral head-shadow smoothing when s < 0, or presence boost
            if s < -0.1 {
                let alpha = (0.38 * (-s)).clamp(0.0, 0.42);
                let mut prev = 0.0f32;
                for sample in out.iter_mut() {
                    let y = (1.0 - alpha) * *sample + alpha * prev;
                    prev = y;
                    *sample = y;
                }
            }
            if (presence - 1.0).abs() > 0.02 {
                // Simple zero-phase-ish 3-tap presence emphasis around mid-highs
                let copy = out.clone();
                for n in 1..TAPS - 1 {
                    let hp = copy[n] - 0.5 * (copy[n - 1] + copy[n + 1]);
                    out[n] = copy[n] + (presence - 1.0) * 0.45 * hp;
                }
            }
            // Pinna shoulder/concha reflection (~0.18..0.35 ms after direct) for externalization
            let pinna_offset = ((5.0 + 4.0 * (1.0 - el.sin())) as usize).min(20);
            let copy = out.clone();
            for n in pinna_offset..TAPS {
                out[n] -= 0.14 * copy[n - pinna_offset];
            }
        }
    }
}

/// Renders an adjustable computed studio room `Irs` at `rate` Hz, matched to stereo bypass loudness.
pub fn render_computed_studio_irs(
    spec: &RoomSpec,
    ear: Option<Ear>,
    rate: u32,
) -> Result<Irs, String> {
    let ears = SadieComputedEars::new(ear);
    let rendered = render(spec, &ears, rate).map_err(|e| e.to_string())?;
    let mut paths = [rendered.ll, rendered.lr, rendered.rl, rendered.rr];
    let gain = room_loudness_gain(&paths, rate).max(1e-9);
    for p in &mut paths {
        for x in p.iter_mut() {
            *x = (f64::from(*x) / gain) as f32;
        }
    }
    let [ll, lr, rl, rr] = paths;
    Ok(Irs { ll, lr, rl, rr })
}

/// Renders an adjustable computed studio room at `rate` Hz, matched to stereo bypass loudness.
pub fn render_computed_studio(
    spec: &RoomSpec,
    ear: Option<Ear>,
    rate: u32,
) -> Result<FilterSet<2>, String> {
    let irs = render_computed_studio_irs(spec, ear, rate)?;
    FilterSet::prepare(&irs).map_err(|e| format!("computed room error: {e:?}"))
}

/// Applies an optional SADIE II ear exchange to a 4-channel stereo room `[ll, lr, rl, rr]` and
/// normalizes to bypass loudness.
pub fn apply_ear_and_normalize(
    room_file_name: &str,
    speaker_angle_deg: f32,
    paths: [Vec<f32>; 4],
    rate: u32,
    ear: Option<Ear>,
) -> Result<Irs, String> {
    let [ll, lr, rl, rr] = paths;
    let mut irs = Irs { ll, lr, rl, rr };
    if let Some(chosen_ear) = ear {
        if let Some(head) = Head::of_room(room_file_name) {
            let _ = apply_stereo(&mut irs, speaker_angle_deg, f64::from(rate), head, Some(chosen_ear));
        }
    }
    let arr = [irs.ll, irs.lr, irs.rl, irs.rr];
    let gain = room_loudness_gain(&arr, rate).max(1e-9);
    let scale = |mut v: Vec<f32>| {
        for x in &mut v {
            *x = (f64::from(*x) / gain) as f32;
        }
        v
    };
    let [ll, lr, rl, rr] = arr;
    Ok(Irs {
        ll: scale(ll),
        lr: scale(lr),
        rl: scale(rl),
        rr: scale(rr),
    })
}
