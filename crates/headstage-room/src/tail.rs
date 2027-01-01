//! Late sound: noise that decays as the room does and reaches the ears from all sides.

use crate::dsp::{BANDS, Random, at, band_weights};
use crate::image::Handover;
use crate::physics::{Physics, SOUND, loudspeaker_power};
use realfft::RealFftPlanner;
use realfft::num_complex::Complex32;
use std::f32::consts::PI;

/// Length of the tail in decay times of the middle octaves.
const LENGTH: f32 = 1.25;
/// Part of the tail that fades to silence at its end.
const FADE: f32 = 0.15;

/// What the ears make of sound from all directions at once.
pub(crate) struct Diffuse {
    /// Hz from one bin to the next.
    pub step: f32,
    /// Per bin: gain at the left ear, at the right ear, and how alike the two ears are, -1 to 1.
    pub bins: Vec<[f32; 3]>,
}

impl Diffuse {
    fn at(&self, hz: f32) -> [f32; 3] {
        let position = (hz / self.step).min((self.bins.len() - 1) as f32);
        let bin = (position as usize).min(self.bins.len() - 2);
        let part = position - bin as f32;
        std::array::from_fn(|i| self.bins[bin][i] * (1.0 - part) + self.bins[bin + 1][i] * part)
    }
}

/// Samples of tail that this room needs.
pub(crate) fn taps(physics: &Physics, rate: u32) -> usize {
    (physics.decay[4] * LENGTH * rate as f32) as usize
}

/// The tail of one speaker at both ears, `length` samples from the direct sound on. `distance` is
/// that of the speaker in metres.
#[allow(clippy::too_many_arguments)]
pub(crate) fn tail(
    physics: &Physics,
    diffuse: &Diffuse,
    handover: Handover,
    distance: f32,
    rate: u32,
    length: usize,
    seed: u64,
    planner: &mut RealFftPlanner<f32>,
) -> [Vec<f32>; 2] {
    let rate = rate as f32;
    let size = length.next_power_of_two();
    let forward = planner.plan_fft_forward(size);
    let inverse = planner.plan_fft_inverse(size);

    // Two noises. Each ear gets a sum and a difference of them, which sets their likeness.
    let mut random = Random::new(seed);
    let mut noises = [forward.make_input_vec(), forward.make_input_vec()];
    let [first, second] = &mut noises;
    for (a, b) in first.iter_mut().zip(second.iter_mut()) {
        (*a, *b) = random.normal_pair();
    }
    let spectra = noises.map(|mut noise| {
        let mut spectrum = forward.make_output_vec();
        forward
            .process(&mut noise, &mut spectrum)
            .expect("buffer lengths match the plan");
        spectrum
    });

    // Energy per second of all mirror images together, against the direct sound: their number
    // grows with the square of time, and their energy falls with it.
    let density = 4.0 * PI * SOUND * distance * distance / physics.volume;
    let level = (density / rate).sqrt() / size as f32;
    let step = rate / size as f32;
    let mut ears =
        [Vec::new(), Vec::new()].map(|_: Vec<Complex32>| Vec::with_capacity(size / 2 + 1));
    let loudspeaker = loudspeaker_power();
    let mut expected = [0.0f32; BANDS];
    for (bin, (a, b)) in spectra[0].iter().zip(&spectra[1]).enumerate() {
        let hz = bin as f32 * step;
        let [left, right, alike] = diffuse.at(hz);
        let level = level * at(&loudspeaker, hz).sqrt();
        let (same, other) = (
            a * (0.5 * (1.0 + alike)).max(0.0).sqrt(),
            b * (0.5 * (1.0 - alike)).max(0.0).sqrt(),
        );
        ears[0].push((same + other) * (left * level));
        ears[1].push((same - other) * (right * level));
        let (band, lower, upper) = band_weights(hz);
        let power = (left * left + right * right) * level * level * size as f32;
        expected[band] += 2.0 * power * lower * lower;
        expected[band + 1] += 2.0 * power * upper * upper;
    }

    let fade_from = (length as f32 * (1.0 - FADE)) as usize;
    let mut output = [vec![0.0; length], vec![0.0; length]];
    let mut spectrum = inverse.make_input_vec();
    let mut time = [inverse.make_output_vec(), inverse.make_output_vec()];
    let start = distance / SOUND;
    for (band, expected) in expected.into_iter().enumerate() {
        let envelope = envelope(physics, handover, band, start, rate, length);
        let mut energy = 0.0;
        for (time, ear) in time.iter_mut().zip(&ears) {
            for (bin, (value, source)) in spectrum.iter_mut().zip(ear).enumerate() {
                let (lower_band, lower, upper) = band_weights(bin as f32 * step);
                *value = if band == lower_band {
                    source * lower
                } else if band == lower_band + 1 {
                    source * upper
                } else {
                    Complex32::new(0.0, 0.0)
                };
            }
            spectrum[0] = Complex32::new(0.0, 0.0);
            let last = spectrum.len() - 1;
            spectrum[last] = Complex32::new(0.0, 0.0);
            inverse
                .process(&mut spectrum, time)
                .expect("buffer lengths match the plan");
            for (value, gain) in time.iter_mut().zip(&envelope) {
                *value *= gain;
                energy += *value * *value;
            }
        }
        // A short noise in a narrow band may come out too loud or too soft by chance, and the
        // two speakers would then differ in the bass.
        let wanted = expected * envelope.iter().map(|g| g * g).sum::<f32>();
        let correct = (wanted / energy.max(1e-30)).sqrt().clamp(0.5, 2.0);
        for (output, time) in output.iter_mut().zip(&time) {
            for (o, v) in output.iter_mut().zip(time) {
                *o += v * correct;
            }
        }
    }
    for channel in &mut output {
        let count = (length - fade_from).max(1) as f32;
        for (i, value) in channel[fade_from..].iter_mut().enumerate() {
            *value *= 0.5 + 0.5 * (PI * (i + 1) as f32 / count).cos();
        }
    }
    output
}

/// Amplitude over time: the room's decay, less the energy that the mirror images still carry.
fn envelope(
    physics: &Physics,
    handover: Handover,
    band: usize,
    start: f32,
    rate: f32,
    length: usize,
) -> Vec<f32> {
    let fall = 3.0 * 10f32.ln() / physics.decay[band];
    let mirrored = 2.0 * physics.mirrored[band];
    let step = 1.0 / rate;
    let mut decay = (-fall * start).exp();
    let factor = (-fall * step).exp();
    (0..length)
        .map(|i| {
            let time = i as f32 * step;
            let mut gain = decay;
            if time < handover.to {
                let images = handover.images(time);
                gain *= (1.0 - images * images * (mirrored * physics.bounces * time).exp())
                    .max(0.0)
                    .sqrt();
            }
            decay *= factor;
            gain
        })
        .collect()
}
