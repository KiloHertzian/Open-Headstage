//! Ear responses for any direction, from responses measured in some directions.

use crate::dsp::{add_shifted, minimum_phase};
use realfft::RealFftPlanner;
use realfft::num_complex::Complex32;
use std::fmt;

/// What reaches the two ears from a direction, without any room.
pub trait EarSet {
    /// Of the responses, in Hz.
    fn sample_rate(&self) -> u32;

    /// Writes the responses of both ears to a far sound from this direction. The azimuth is
    /// positive to the left, the elevation positive above. The time difference between the ears
    /// is part of the result, and the result moves smoothly with the direction.
    fn response(
        &self,
        azimuth_deg: f32,
        elevation_deg: f32,
        left: &mut Vec<f32>,
        right: &mut Vec<f32>,
    );
}

/// Why measured responses cannot be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EarsError {
    /// No directions, or responses without samples.
    Empty,
    /// The number of samples does not fit the number of directions.
    WrongLength,
    /// A direction or a sample is not a finite number.
    NotFinite,
    /// The sample rate is not usable.
    Rate,
}

impl fmt::Display for EarsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "there are no ear responses",
            Self::WrongLength => "the ear responses do not fit the list of directions",
            Self::NotFinite => "the ear data holds values that are not numbers",
            Self::Rate => "the sample rate of the ear data is not usable",
        })
    }
}

impl std::error::Error for EarsError {}

/// Directions closer than this count as one. As the distance of points on a sphere of radius 1.
const SAME: f32 = 1e-4;
/// Room after the measured samples for responses that are moved to a later time.
const EXTRA: usize = 16;

struct Point {
    towards: [f32; 3],
    /// Arrival time at each ear in samples.
    delay: [f32; 2],
    /// Where its samples start.
    start: usize,
}

/// An [`EarSet`] made of measured responses, such as those of a SOFA file.
///
/// Between the measured directions, the nearest responses are first moved to the same arrival
/// time and then mixed. WHY: mixed as they are, their time differences would cancel high tones.
/// In a measured direction, the result is the measurement.
pub struct MeasuredEars {
    rate: u32,
    taps: usize,
    points: Vec<Point>,
    /// All responses, left then right.
    samples: [Vec<f32>; 2],
}

impl MeasuredEars {
    /// `directions` holds azimuth (positive to the left) and elevation in degrees. `left` and
    /// `right` hold `taps` samples for each direction, one after another. Delays that a file
    /// stores apart from its responses must already be applied.
    pub fn new(
        rate: u32,
        taps: usize,
        directions: &[(f32, f32)],
        left: Vec<f32>,
        right: Vec<f32>,
    ) -> Result<Self, EarsError> {
        if !(8_000..=768_000).contains(&rate) {
            return Err(EarsError::Rate);
        }
        if directions.is_empty() || taps == 0 {
            return Err(EarsError::Empty);
        }
        if Some(left.len()) != directions.len().checked_mul(taps) || left.len() != right.len() {
            return Err(EarsError::WrongLength);
        }
        if left.iter().chain(&right).any(|v| !v.is_finite())
            || directions.iter().any(|(a, e)| !(a + e).is_finite())
        {
            return Err(EarsError::NotFinite);
        }
        let mut arrival = Arrival::new(taps, rate);
        let mut points: Vec<Point> = Vec::with_capacity(directions.len());
        for (i, &(azimuth, elevation)) in directions.iter().enumerate() {
            let towards = unit_vector(azimuth, elevation);
            if points.iter().any(|p| {
                (p.towards[2] - towards[2]).abs() < SAME && distance(&p.towards, &towards) < SAME
            }) {
                continue;
            }
            let start = i * taps;
            points.push(Point {
                towards,
                delay: [&left, &right].map(|side| arrival.of(&side[start..start + taps])),
                start,
            });
        }
        Ok(Self {
            rate,
            taps,
            points,
            samples: [left, right],
        })
    }
}

impl EarSet for MeasuredEars {
    fn sample_rate(&self) -> u32 {
        self.rate
    }

    fn response(
        &self,
        azimuth_deg: f32,
        elevation_deg: f32,
        left: &mut Vec<f32>,
        right: &mut Vec<f32>,
    ) {
        let towards = unit_vector(azimuth_deg, elevation_deg);
        let outputs = [left, right];
        let mut near = [f32::MAX; 3];
        for point in &self.points {
            let d = distance(&point.towards, &towards);
            if d < near[2] {
                near[2] = d;
                near.sort_by(f32::total_cmp);
            }
        }
        // Weights fall to zero at this distance, so points come and go without a jump.
        let farthest = near
            .into_iter()
            .filter(|d| *d < f32::MAX)
            .fold(0.0, f32::max);
        let radius = 1.2 * farthest.max(SAME);
        let mut weights: Vec<(&Point, f32)> = Vec::with_capacity(16);
        let mut total = 0.0;
        for point in &self.points {
            let d = distance(&point.towards, &towards);
            if d < radius {
                let weight = ((radius - d) / (radius * d.max(1e-3 * radius))).powi(2);
                total += weight;
                weights.push((point, weight));
            }
        }
        // Right at a measured direction, the others would only add rounding errors.
        if let Some(exact) = weights
            .iter()
            .copied()
            .find(|(p, _)| distance(&p.towards, &towards) < 2e-3 * radius)
        {
            total = exact.1;
            weights = vec![exact];
        }
        for (ear, output) in outputs.into_iter().enumerate() {
            output.clear();
            output.resize(self.taps + EXTRA, 0.0);
            let delay: f32 = weights.iter().map(|(p, w)| p.delay[ear] * w).sum::<f32>() / total;
            for (point, weight) in &weights {
                let samples = &self.samples[ear][point.start..point.start + self.taps];
                add_shifted(samples, delay - point.delay[ear], weight / total, output);
            }
        }
    }
}

/// x to the front, y to the left, z up.
pub(crate) fn unit_vector(azimuth_deg: f32, elevation_deg: f32) -> [f32; 3] {
    let (azimuth, elevation) = (azimuth_deg.to_radians(), elevation_deg.to_radians());
    [
        elevation.cos() * azimuth.cos(),
        elevation.cos() * azimuth.sin(),
        elevation.sin(),
    ]
}

fn distance(a: &[f32; 3], b: &[f32; 3]) -> f32 {
    let square: f32 = a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum();
    square.sqrt()
}

/// Finds arrival times: where a response fits its own minimum-phase version best.
struct Arrival {
    size: usize,
    rate: f32,
    planner: RealFftPlanner<f32>,
}

impl Arrival {
    fn new(taps: usize, rate: u32) -> Self {
        Self {
            size: (2 * taps).next_power_of_two(),
            rate: rate as f32,
            planner: RealFftPlanner::new(),
        }
    }

    fn of(&mut self, response: &[f32]) -> f32 {
        let forward = self.planner.plan_fft_forward(self.size);
        let inverse = self.planner.plan_fft_inverse(self.size);
        let mut time = forward.make_input_vec();
        time[..response.len()].copy_from_slice(response);
        let mut spectrum = forward.make_output_vec();
        forward
            .process(&mut time, &mut spectrum)
            .expect("buffer lengths match the plan");
        let floor = 1e-4 * spectrum.iter().map(|c| c.norm()).fold(1e-20, f32::max);
        let step = self.rate / self.size as f32;
        let gains: Vec<f32> = spectrum.iter().map(|c| c.norm().max(floor).ln()).collect();
        let minimum = minimum_phase(self.size, self.rate, &mut self.planner, |hz| {
            let position = (hz / step).clamp(0.0, (gains.len() - 1) as f32);
            let bin = (position as usize).min(gains.len() - 2);
            let part = position - bin as f32;
            gains[bin] * (1.0 - part) + gains[bin + 1] * part
        });
        for (value, minimum) in spectrum.iter_mut().zip(&minimum) {
            *value *= minimum.exp().conj();
        }
        let last = spectrum.len() - 1;
        spectrum[0] = Complex32::new(spectrum[0].re, 0.0);
        spectrum[last] = Complex32::new(spectrum[last].re, 0.0);
        inverse
            .process(&mut spectrum, &mut time)
            .expect("buffer lengths match the plan");
        let peak = (0..response.len())
            .max_by(|a, b| time[*a].total_cmp(&time[*b]))
            .unwrap_or(0);
        let before = time[(peak + self.size - 1) % self.size];
        let after = time[(peak + 1) % self.size];
        let bend = before - 2.0 * time[peak] + after;
        let offset = if bend < 0.0 {
            (0.5 * (before - after) / bend).clamp(-0.5, 0.5)
        } else {
            0.0
        };
        peak as f32 + offset
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    const RATE: u32 = 48_000;

    fn respond(ears: &MeasuredEars, azimuth: f32, elevation: f32) -> [Vec<f32>; 2] {
        let (mut left, mut right) = (vec![9.0], Vec::new());
        ears.response(azimuth, elevation, &mut left, &mut right);
        [left, right]
    }

    /// A pulse that arrives at 20 samples, up to 15 later at the ear that is turned away.
    fn pulse(towards: f32) -> Vec<f32> {
        let delay = 27.5 - 7.5 * towards;
        (0..64)
            .map(|i| {
                let x = i as f32 - delay;
                if x.abs() < 4.0 {
                    (1.0 + 0.4 * towards) * (PI * x / 8.0).cos().powi(2)
                } else {
                    0.0
                }
            })
            .collect()
    }

    fn ring(step: usize) -> MeasuredEars {
        let directions: Vec<(f32, f32)> = (0..360).step_by(step).map(|a| (a as f32, 0.0)).collect();
        let side = |sign: f32| {
            directions
                .iter()
                .flat_map(|(a, _)| pulse(sign * a.to_radians().sin()))
                .collect()
        };
        MeasuredEars::new(RATE, 64, &directions, side(1.0), side(-1.0)).unwrap()
    }

    #[test]
    fn a_measured_direction_gives_the_measurement() {
        let ears = ring(30);
        for azimuth in [0.0f32, 30.0, 90.0, 270.0, -90.0] {
            let [left, right] = respond(&ears, azimuth, 0.0);
            for (output, sign) in [(left, 1.0), (right, -1.0)] {
                let want = pulse(sign * azimuth.to_radians().sin());
                for (got, want) in output.iter().zip(&want) {
                    assert!((got - want).abs() < 1e-4, "{azimuth}: {got} not {want}");
                }
            }
        }
    }

    #[test]
    fn the_time_between_the_ears_follows_the_direction() {
        let ears = ring(10);
        let centre = |x: &[f32]| {
            let sum: f32 = x.iter().sum();
            x.iter().enumerate().map(|(i, v)| i as f32 * v).sum::<f32>() / sum
        };
        for azimuth in [5.0f32, 33.0, 47.0, 95.0, 184.0] {
            let [left, right] = respond(&ears, azimuth, 0.0);
            let want = 15.0 * azimuth.to_radians().sin();
            let got = centre(&right) - centre(&left);
            // 12 microseconds, about what a listener can just tell.
            assert!((got - want).abs() < 0.6, "{azimuth}: {got} not {want}");
        }
    }

    #[test]
    fn small_steps_in_direction_give_small_changes() {
        let ears = ring(15);
        let mut before = respond(&ears, 0.0, 0.0);
        for step in 1..=180 {
            let now = respond(&ears, step as f32 * 0.5, step as f32 * 0.1);
            for (a, b) in now.iter().zip(&before) {
                let change = a
                    .iter()
                    .zip(b)
                    .fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
                assert!(change < 0.12, "step {step}: {change}");
            }
            before = now;
        }
    }

    #[test]
    fn unusable_data_is_refused() {
        let new = |rate, taps, directions: &[(f32, f32)], left: Vec<f32>, right| {
            MeasuredEars::new(rate, taps, directions, left, right).err()
        };
        let one = [(0.0, 0.0)];
        assert_eq!(new(RATE, 2, &one, vec![1.0; 2], vec![1.0; 2]), None);
        assert_eq!(
            new(0, 2, &one, vec![1.0; 2], vec![1.0; 2]),
            Some(EarsError::Rate)
        );
        assert_eq!(new(RATE, 0, &one, vec![], vec![]), Some(EarsError::Empty));
        assert_eq!(new(RATE, 2, &[], vec![], vec![]), Some(EarsError::Empty));
        assert_eq!(
            new(RATE, 2, &one, vec![1.0; 2], vec![1.0]),
            Some(EarsError::WrongLength)
        );
        assert_eq!(
            new(RATE, 2, &one, vec![1.0, f32::NAN], vec![1.0; 2]),
            Some(EarsError::NotFinite)
        );
        assert_eq!(
            new(RATE, 1, &[(f32::INFINITY, 0.0)], vec![1.0], vec![1.0]),
            Some(EarsError::NotFinite)
        );
    }

    /// Leaves out every tenth direction of a real head and compares what is put in its place.
    /// Needs an ear file of `tools/ears.py`, named by `HEADSTAGE_EARS`.
    #[test]
    fn a_missing_direction_is_guessed_well() {
        let Some(path) = std::env::var_os("HEADSTAGE_EARS").map(std::path::PathBuf::from) else {
            eprintln!("SKIPPED: HEADSTAGE_EARS does not name an ear file");
            return;
        };
        let facts = std::fs::read_to_string(path.with_extension("json")).unwrap();
        let facts: serde_json::Value = serde_json::from_str(&facts).unwrap();
        let taps = facts["taps"].as_u64().unwrap() as usize;
        let mut wav = hound::WavReader::open(&path).unwrap();
        let all: Vec<f32> = wav.samples::<f32>().map(Result::unwrap).collect();
        let (mut kept, mut left, mut right, mut missing) = (vec![], vec![], vec![], vec![]);
        for (i, direction) in facts["directions"].as_array().unwrap().iter().enumerate() {
            let direction = [0, 1].map(|k| direction[k].as_f64().unwrap() as f32);
            let ears = [0, 1].map(|ear| -> Vec<f32> {
                all[2 * i * taps..2 * (i + 1) * taps]
                    .iter()
                    .copied()
                    .skip(ear)
                    .step_by(2)
                    .collect()
            });
            if i % 10 == 5 {
                missing.push((direction, ears));
            } else {
                kept.push((direction[0], direction[1]));
                left.extend(&ears[0]);
                right.extend(&ears[1]);
            }
        }
        let ears = MeasuredEars::new(wav.spec().sample_rate, taps, &kept, left, right).unwrap();
        // Energy of the error against that of the measurement.
        let (mut wrong, mut total) = (0.0, 0.0);
        for (direction, want) in &missing {
            for (got, want) in respond(&ears, direction[0], direction[1]).iter().zip(want) {
                wrong += got
                    .iter()
                    .zip(want)
                    .map(|(a, b)| (a - b).powi(2))
                    .sum::<f32>();
                total += want.iter().map(|v| v * v).sum::<f32>();
            }
        }
        let error = 10.0 * (wrong / total).log10();
        println!("{} directions left out, error {error:.1} dB", missing.len());
        // A gap is twice as wide as what the full set leaves between its directions.
        assert!(error < -12.0, "{error} dB");
    }
}
