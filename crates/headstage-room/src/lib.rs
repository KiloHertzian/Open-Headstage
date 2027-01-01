//! Computes how two loudspeakers sound in a room of any size.
//!
//! The result has the same form as a measured room: four responses, speaker to ear, ready for
//! `headstage-core`.
//!
//! | Time after the direct sound | How |
//! |---|---|
//! | 0 | the ear set's own response, unchanged |
//! | up to 22 to 55 ms, by volume | mirror images of the speaker, each from its own direction, with the loss of every surface it met; between them, growing scattered sound |
//! | later | noise with the decay of each octave and the likeness of the ears in a diffuse field |
//!
//! Levels follow from the room's volume and decay time. No part is set by ear.
//!
//! [`render`] allocates and takes milliseconds, so it is not for the audio thread.

mod dsp;
mod ears;
mod image;
mod physics;
mod tail;

pub use ears::{EarSet, EarsError, MeasuredEars};

use dsp::{Resampler, at, minimum_phase};
use image::{Desk, Handover, Image, desk_log_gain, images};
use physics::{Physics, SURFACES, loudspeaker, scatterings};
use realfft::RealFftPlanner;
use realfft::num_complex::Complex32;
use std::f32::consts::PI;
use std::fmt;
use std::ops::RangeInclusive;
use tail::Diffuse;

/// Sample rates that can be rendered, in Hz.
const RATES: RangeInclusive<u32> = 8_000..=384_000;
/// Longest result: what `headstage-core` accepts.
const MAX_TAPS: usize = 1 << 19;
/// Seconds before the first sound that counts.
const LEAD: f32 = 0.0005;
/// Samples kept free before each echo for the filter that places it between two samples.
const GUARD: usize = 16;
/// Directions that stand for "from everywhere".
const DIRECTIONS: usize = 240;
/// Directions of the loudspeaker for which a filter is made, from behind it to its axis.
const FACINGS: usize = 17;
/// Longest ear response taken, in seconds.
const MAX_EAR_SECONDS: f32 = 0.1;

/// The room, the seat and the speakers. Both speakers stand at ear height, mirrored, and point at
/// the listener, who sits in the middle between the side walls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoomSpec {
    pub width_m: f32,
    pub depth_m: f32,
    pub height_m: f32,
    /// Height of the listener's ears above the floor.
    pub ear_height_m: f32,
    /// Angle of each speaker from straight ahead.
    pub speaker_angle_deg: f32,
    /// From the listener to each speaker.
    pub speaker_distance_m: f32,
    /// Time in which the middle octaves fall by 60 dB.
    pub decay_s: f32,
    /// 0 to 1: how much faster the treble dies away.
    pub damping: f32,
    /// 0 to 1: amplitude of everything after the direct sound. 1 is what such a room would do;
    /// 0 leaves the direct sound only.
    pub liveliness: f32,
}

impl Default for RoomSpec {
    /// A good small control room.
    fn default() -> Self {
        Self {
            width_m: 4.2,
            depth_m: 5.2,
            height_m: 2.6,
            ear_height_m: 1.2,
            speaker_angle_deg: 30.0,
            speaker_distance_m: 1.6,
            decay_s: 0.22,
            damping: 0.15,
            liveliness: 1.0,
        }
    }
}

impl RoomSpec {
    /// The nearest room that can be rendered: every value within its safe range, the head below
    /// the ceiling and the speakers inside the walls. Values that are not numbers become those of
    /// the default room.
    #[must_use]
    pub fn clamp(self) -> Self {
        let usual = Self::default();
        let fit = |value: f32, usual: f32, low: f32, high: f32| {
            if value.is_nan() { usual } else { value }.clamp(low, high)
        };
        let width_m = fit(self.width_m, usual.width_m, 2.0, 20.0);
        let depth_m = fit(self.depth_m, usual.depth_m, 2.0, 20.0);
        let height_m = fit(self.height_m, usual.height_m, 2.0, 8.0);
        let speaker_angle_deg = fit(self.speaker_angle_deg, usual.speaker_angle_deg, 5.0, 90.0);
        let (sine, cosine) = speaker_angle_deg.to_radians().sin_cos();
        let to_side = (0.5 * width_m - 0.25) / sine;
        let to_front = (depth_m - 0.9) / cosine.max(1e-3);
        Self {
            width_m,
            depth_m,
            height_m,
            ear_height_m: fit(
                self.ear_height_m,
                usual.ear_height_m,
                0.5,
                (height_m - 0.3).min(2.2),
            ),
            speaker_angle_deg,
            speaker_distance_m: fit(
                self.speaker_distance_m,
                usual.speaker_distance_m,
                0.4,
                to_side.min(to_front).min(8.0),
            ),
            decay_s: fit(self.decay_s, usual.decay_s, 0.08, 2.0),
            damping: fit(self.damping, usual.damping, 0.0, 1.0),
            liveliness: fit(self.liveliness, usual.liveliness, 0.0, 1.0),
        }
    }

    fn is_finite(&self) -> bool {
        [
            self.width_m,
            self.depth_m,
            self.height_m,
            self.ear_height_m,
            self.speaker_angle_deg,
            self.speaker_distance_m,
            self.decay_s,
            self.damping,
            self.liveliness,
        ]
        .iter()
        .all(|v| v.is_finite())
    }

    /// From the listener to the wall behind the speakers. The listener sits in the front half
    /// where the speakers leave room for that.
    pub(crate) fn front_wall_m(&self) -> f32 {
        let speakers = self.speaker_distance_m * self.speaker_angle_deg.to_radians().cos();
        (speakers + 0.6)
            .max(0.42 * self.depth_m)
            .min(self.depth_m - 0.6)
    }
}

/// Responses from each speaker to each ear, all of the same length: `lr` is left speaker, right
/// ear. The direct sound has the gain of the ear set.
#[derive(Clone, Debug, PartialEq)]
pub struct RoomFilters {
    pub ll: Vec<f32>,
    pub lr: Vec<f32>,
    pub rl: Vec<f32>,
    pub rr: Vec<f32>,
    /// In Hz.
    pub rate: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomError {
    /// The room holds a value that is not a number, or is infinite.
    Spec,
    /// The sample rate asked for is not usable.
    Rate(u32),
    /// The ear set's own sample rate is not usable.
    EarRate(u32),
    /// The ear set gives no sound for the direction of a speaker.
    SilentEars,
    /// The ear set gives values that are not numbers.
    NotFinite,
    /// The ear set's responses are too long for the sound of one direction.
    LongEars,
}

impl fmt::Display for RoomError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Spec => write!(f, "the room holds a value that is not a number"),
            Self::Rate(rate) => write!(f, "a room cannot be computed at {rate} Hz"),
            Self::EarRate(rate) => write!(f, "ear responses at {rate} Hz are not usable"),
            Self::SilentEars => write!(f, "the ear responses are silent"),
            Self::NotFinite => write!(f, "the ear responses hold values that are not numbers"),
            Self::LongEars => write!(f, "the ear responses are too long"),
        }
    }
}

impl std::error::Error for RoomError {}

/// Computes the room. `spec` is first brought into its safe ranges with [`RoomSpec::clamp`].
///
/// The same input gives the same samples. The noise and the irregularities do not depend on the
/// room, so a small change of the room makes a small change of the sound.
///
/// # Errors
///
/// If a value of the room is not finite, or a sample rate or the ear set is not usable.
pub fn render(spec: &RoomSpec, ears: &dyn EarSet, rate: u32) -> Result<RoomFilters, RoomError> {
    if !RATES.contains(&rate) {
        return Err(RoomError::Rate(rate));
    }
    if !RATES.contains(&ears.sample_rate()) {
        return Err(RoomError::EarRate(ears.sample_rate()));
    }
    if !spec.is_finite() {
        return Err(RoomError::Spec);
    }
    let spec = spec.clamp();
    let physics = Physics::new(&spec);
    let handover = Handover::new(&physics);
    let mut source = Ears::new(ears, rate);
    let mut planner = RealFftPlanner::new();

    let arrivals = [1.0, -1.0].map(|side| images(&spec, side, handover));
    let mut direct = Vec::with_capacity(2);
    for speaker in &arrivals {
        direct.push(source.response(speaker[0].azimuth_deg, speaker[0].elevation_deg)?);
    }
    if direct.iter().flatten().flatten().all(|v| v.abs() < 1e-9) {
        return Err(RoomError::SilentEars);
    }
    let ear_taps = direct.iter().flatten().map(Vec::len).max().unwrap_or(0);
    let everywhere = source.everywhere()?;
    let timing = Timing::of(&everywhere).ok_or(RoomError::SilentEars)?;
    // Nothing is heard before the first sound from any direction, so that wait is cut.
    let cut = (GUARD + timing.first).saturating_sub((LEAD * rate as f32).round() as usize);

    // The tail ends with a fade, so the longest allowed result has to limit the tail itself.
    let tail_from = GUARD + timing.middle;
    let tail_taps = tail::taps(&physics, rate).min(MAX_TAPS + cut - tail_from);
    let length = if spec.liveliness > 0.0 {
        tail_from + tail_taps
    } else {
        GUARD + ear_taps
    };
    let mut speakers = [(); 2].map(|()| [vec![0.0f32; length], vec![0.0f32; length]]);
    if spec.liveliness > 0.0 {
        let filters = Filters::new(&physics, ear_taps, rate as f32, &mut planner);
        let diffuse = diffuse(&everywhere, &filters, &mut planner);
        for (side, outputs) in speakers.iter_mut().enumerate() {
            filters.add_echoes(&arrivals[side][1..], &mut source, outputs, &mut planner)?;
            let tail = tail::tail(
                &physics,
                &diffuse,
                handover,
                spec.speaker_distance_m,
                rate,
                tail_taps,
                // Any two different numbers.
                0x0050_4545 + side as u64,
                &mut planner,
            );
            for (output, tail) in outputs.iter_mut().zip(&tail) {
                for (o, v) in output[tail_from..].iter_mut().zip(tail) {
                    *o += v;
                }
                for value in output.iter_mut() {
                    *value *= spec.liveliness;
                }
            }
        }
    }
    for (outputs, direct) in speakers.iter_mut().zip(&direct) {
        for (output, direct) in outputs.iter_mut().zip(direct) {
            for (o, v) in output[GUARD..].iter_mut().zip(direct) {
                *o += v;
            }
            output.drain(..cut);
        }
    }
    let [[ll, lr], [rl, rr]] = speakers;
    Ok(RoomFilters {
        ll,
        lr,
        rl,
        rr,
        rate,
    })
}

/// Responses of both ears.
type Pair = [Vec<f32>; 2];

/// When sound arrives in the responses of an ear set, in samples.
///
/// WHY from all directions: taken from the direct sound, these whole numbers would jump while a
/// speaker moves, and the direct sound would slip against the tail.
struct Timing {
    /// The earliest arrival at an ear.
    first: usize,
    /// The usual one, which is that of the middle of the head.
    middle: usize,
}

impl Timing {
    fn of(everywhere: &[Pair]) -> Option<Self> {
        let onsets: Vec<usize> = everywhere
            .iter()
            .flatten()
            .filter_map(|ear| onset(ear))
            .collect();
        Some(Self {
            first: *onsets.iter().min()?,
            middle: onsets.iter().sum::<usize>() / onsets.len(),
        })
    }
}

/// First sample that is not merely the approach to the sound.
fn onset(response: &[f32]) -> Option<usize> {
    let peak = response.iter().fold(0.0f32, |peak, v| peak.max(v.abs()));
    if peak < 1e-9 {
        return None;
    }
    response.iter().position(|v| v.abs() > 0.1 * peak)
}

/// An ear set at the sample rate of the result.
struct Ears<'a> {
    set: &'a dyn EarSet,
    resampler: Resampler,
    raw: [Vec<f32>; 2],
    limit: usize,
}

impl<'a> Ears<'a> {
    fn new(set: &'a dyn EarSet, rate: u32) -> Self {
        Self {
            set,
            resampler: Resampler::new(set.sample_rate(), rate),
            raw: Default::default(),
            limit: (MAX_EAR_SECONDS * set.sample_rate() as f32) as usize,
        }
    }

    fn response(&mut self, azimuth: f32, elevation: f32) -> Result<Pair, RoomError> {
        let [left, right] = &mut self.raw;
        self.set.response(azimuth, elevation, left, right);
        if left.iter().chain(&*right).any(|v| !v.is_finite()) {
            return Err(RoomError::NotFinite);
        }
        if left.len().max(right.len()) > self.limit {
            return Err(RoomError::LongEars);
        }
        Ok([self.resampler.convert(left), self.resampler.convert(right)])
    }

    /// Responses for directions that cover the sphere evenly.
    fn everywhere(&mut self) -> Result<Vec<Pair>, RoomError> {
        let golden = 180.0 * (3.0 - 5f32.sqrt());
        (0..DIRECTIONS)
            .map(|i| {
                // A spiral with the same area for each point.
                let height = 1.0 - (2 * i + 1) as f32 / DIRECTIONS as f32;
                let azimuth = (i as f32 * golden) % 360.0 - 180.0;
                self.response(azimuth, height.asin().to_degrees())
            })
            .collect()
    }
}

/// Filters of all materials, as logarithms of spectra that can be added.
struct Filters {
    size: usize,
    rate: f32,
    surfaces: [Vec<Complex32>; SURFACES],
    mirrored: Vec<Complex32>,
    air: Vec<Complex32>,
    loudspeaker: Vec<Vec<Complex32>>,
    /// Reflection from the desk, then its shadow on the floor.
    desk: [Vec<Complex32>; 2],
    /// Gain towards the highest frequency. WHY: a delay by part of a sample rings if the
    /// highest tones are at full strength.
    top: Vec<f32>,
}

impl Filters {
    fn new(
        physics: &Physics,
        ear_taps: usize,
        rate: f32,
        planner: &mut RealFftPlanner<f32>,
    ) -> Self {
        let size = (ear_taps + 2 * GUARD + (0.004 * rate) as usize).next_power_of_two();
        let mut filter = |gain: &dyn Fn(f32) -> f32| minimum_phase(size, rate, planner, gain);
        Self {
            size,
            rate,
            surfaces: std::array::from_fn(|i| filter(&|hz| at(&physics.reflection[i], hz))),
            mirrored: filter(&|hz| at(&physics.mirrored, hz)),
            air: filter(&|hz| at(&physics.air, hz)),
            loudspeaker: (0..FACINGS)
                .map(|i| {
                    let facing = i as f32 / (FACINGS - 1) as f32;
                    let curve = std::array::from_fn(|band| loudspeaker(band, facing).ln());
                    filter(&|hz| at(&curve, hz))
                })
                .collect(),
            desk: [
                filter(&|hz| desk_log_gain(Desk::Reflects, hz)),
                filter(&|hz| desk_log_gain(Desk::Covers(1.0), hz)),
            ],
            top: (0..=size / 2)
                .map(|bin| {
                    let part = (bin as f32 / (size / 2) as f32 - 0.85) / 0.15;
                    (0.5 * PI * part.max(0.0)).cos().powi(2)
                })
                .collect(),
        }
    }

    /// Adds every echo, filtered by all that it met, as the ears hear it.
    fn add_echoes(
        &self,
        echoes: &[Image],
        ears: &mut Ears,
        outputs: &mut [Vec<f32>; 2],
        planner: &mut RealFftPlanner<f32>,
    ) -> Result<(), RoomError> {
        let forward = planner.plan_fft_forward(self.size);
        let inverse = planner.plan_fft_inverse(self.size);
        let mut time = forward.make_input_vec();
        let mut spectrum = forward.make_output_vec();
        let mut path = spectrum.clone();
        for echo in echoes {
            let samples = echo.delay * self.rate;
            let whole = samples.floor();
            self.path(echo, samples - whole, &mut path);
            let responses = ears.response(echo.azimuth_deg, echo.elevation_deg)?;
            for (response, output) in responses.iter().zip(outputs.iter_mut()) {
                time.fill(0.0);
                // An ear set might give longer responses in some directions.
                let count = response.len().min(self.size - GUARD);
                time[GUARD..GUARD + count].copy_from_slice(&response[..count]);
                forward
                    .process(&mut time, &mut spectrum)
                    .expect("buffer lengths match the plan");
                for (value, path) in spectrum.iter_mut().zip(&path) {
                    *value *= path;
                }
                spectrum[0].im = 0.0;
                spectrum[self.size / 2] = Complex32::new(0.0, 0.0);
                inverse
                    .process(&mut spectrum, &mut time)
                    .expect("buffer lengths match the plan");
                let from = (whole as usize).min(output.len());
                for (o, v) in output[from..].iter_mut().zip(&time) {
                    *o += v;
                }
            }
        }
        Ok(())
    }

    /// Spectrum of everything on the way from the speaker, with the rest of the delay.
    fn path(&self, echo: &Image, fraction: f32, path: &mut [Complex32]) {
        let reflections = echo.hits.iter().map(|h| f32::from(*h)).sum::<f32>();
        let scattering = scatterings(reflections);
        let facing = echo.facing * (FACINGS - 1) as f32;
        let nearest = (facing as usize).min(FACINGS - 2);
        let facing = facing - nearest as f32;
        let [behind, before] = [nearest, nearest + 1].map(|i| &self.loudspeaker[i]);
        let gain = echo.gain / self.size as f32;
        let turn = -2.0 * PI * fraction / self.size as f32;
        let desk = match echo.desk {
            Desk::None => None,
            Desk::Reflects => Some((&self.desk[0], 1.0)),
            Desk::Covers(part) => Some((&self.desk[1], part)),
        };
        for (bin, value) in path.iter_mut().enumerate() {
            let mut sum = self.mirrored[bin] * scattering
                + self.air[bin] * echo.air
                + behind[bin] * (1.0 - facing)
                + before[bin] * facing;
            for (surface, hits) in self.surfaces.iter().zip(echo.hits) {
                if hits > 0 {
                    sum += surface[bin] * f32::from(hits);
                }
            }
            if let Some((filter, part)) = desk {
                sum += filter[bin] * part;
            }
            *value = Complex32::from_polar(
                gain * self.top[bin] * sum.re.exp(),
                sum.im + turn * bin as f32,
            );
        }
    }
}

/// Averages the ear set over all directions.
fn diffuse(everywhere: &[Pair], filters: &Filters, planner: &mut RealFftPlanner<f32>) -> Diffuse {
    let forward = planner.plan_fft_forward(filters.size);
    let mut time = forward.make_input_vec();
    let mut spectra = [forward.make_output_vec(), forward.make_output_vec()];
    let mut sums = vec![[0.0f32; 3]; filters.size / 2 + 1];
    for responses in everywhere {
        for (response, spectrum) in responses.iter().zip(&mut spectra) {
            time.fill(0.0);
            let count = response.len().min(filters.size);
            time[..count].copy_from_slice(&response[..count]);
            forward
                .process(&mut time, spectrum)
                .expect("buffer lengths match the plan");
        }
        for (sum, (l, r)) in sums.iter_mut().zip(spectra[0].iter().zip(&spectra[1])) {
            sum[0] += l.norm_sqr();
            sum[1] += r.norm_sqr();
            sum[2] += (l * r.conj()).re;
        }
    }
    Diffuse {
        step: filters.rate / filters.size as f32,
        bins: sums
            .iter()
            .map(|[left, right, both]| {
                let alike = both / (left * right).sqrt().max(1e-20);
                let count = everywhere.len() as f32;
                [
                    (left / count).sqrt(),
                    (right / count).sqrt(),
                    alike.clamp(-1.0, 1.0),
                ]
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two short pulses, later and softer at the far ear.
    struct Plain;

    impl EarSet for Plain {
        fn sample_rate(&self) -> u32 {
            48_000
        }

        fn response(
            &self,
            azimuth: f32,
            elevation: f32,
            left: &mut Vec<f32>,
            right: &mut Vec<f32>,
        ) {
            let side = azimuth.to_radians().sin() * elevation.to_radians().cos();
            for (ear, side) in [(left, side), (right, -side)] {
                ear.clear();
                ear.resize(64, 0.0);
                dsp::add_shifted(
                    &[0.25, 0.5, 0.25],
                    30.0 - 14.0 * side,
                    1.0 + 0.4 * side,
                    ear,
                );
            }
        }
    }

    fn room(edit: impl Fn(&mut RoomSpec)) -> RoomFilters {
        let mut spec = RoomSpec::default();
        edit(&mut spec);
        render(&spec, &Plain, 48_000).unwrap()
    }

    fn difference(a: &[f32], b: &[f32]) -> f32 {
        let wrong: f32 = a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum();
        (wrong / b.iter().map(|v| v * v).sum::<f32>()).sqrt()
    }

    #[test]
    fn without_liveliness_only_the_ears_are_heard() {
        let got = room(|s| s.liveliness = 0.0);
        let (mut left, mut right) = (Vec::new(), Vec::new());
        Plain.response(30.0, 0.0, &mut left, &mut right);
        let start = left
            .iter()
            .position(|v| *v == left.iter().copied().fold(0.0, f32::max));
        let at = got
            .ll
            .iter()
            .position(|v| *v == got.ll.iter().copied().fold(0.0, f32::max));
        let (start, at) = (start.unwrap(), at.unwrap());
        assert_eq!(got.ll[at - 5..at + 25], left[start - 5..start + 25]);
        assert_eq!(got.lr[at - 5..at + 25], right[start - 5..start + 25]);
        assert_eq!(got.ll, got.rr);
        assert_eq!(got.lr, got.rl);
    }

    #[test]
    fn liveliness_scales_everything_but_the_direct_sound() {
        let [none, half, full] = [0.0, 0.5, 1.0].map(|l| room(|s| s.liveliness = l).ll);
        for (i, (half, full)) in half.iter().zip(&full).enumerate() {
            let direct = none.get(i).copied().unwrap_or(0.0);
            assert!((half - 0.5 * (direct + full)).abs() < 1e-6, "sample {i}");
        }
    }

    /// A knob may move while music plays, so the noise must not start afresh at each step. The
    /// last pair stands on either side of a doubling of the transform.
    #[test]
    fn a_small_step_of_a_knob_changes_little() {
        for (a, b) in [(0.22, 0.222), (0.4, 0.404), (0.2725, 0.2735)] {
            let [a, b] = [a, b].map(|decay| room(|s| s.decay_s = decay).ll);
            assert!(difference(&a, &b) < 0.05, "decay: {}", difference(&a, &b));
        }
        let [a, b] = [0.15, 0.16].map(|damping| room(|s| s.damping = damping).ll);
        assert!(difference(&a, &b) < 0.05, "damping: {}", difference(&a, &b));
    }

    /// The change of the sound must vanish with the step. Each stretch of a knob is halved again
    /// and again towards the half that changes more; a jump would stay.
    #[test]
    fn no_knob_has_a_jump() {
        type Knob = fn(&mut RoomSpec) -> &mut f32;
        let knobs: [(&str, Knob, f32, f32, usize); 9] = [
            ("angle", |s| &mut s.speaker_angle_deg, 5.0, 90.0, 24),
            ("distance", |s| &mut s.speaker_distance_m, 0.5, 3.0, 4),
            ("width", |s| &mut s.width_m, 2.0, 12.0, 4),
            ("depth", |s| &mut s.depth_m, 2.0, 12.0, 4),
            ("height", |s| &mut s.height_m, 2.0, 6.0, 4),
            ("ear height", |s| &mut s.ear_height_m, 0.5, 2.2, 4),
            ("decay", |s| &mut s.decay_s, 0.1, 0.6, 4),
            ("damping", |s| &mut s.damping, 0.0, 1.0, 2),
            ("liveliness", |s| &mut s.liveliness, 0.0, 1.0, 2),
        ];
        for (name, knob, from, to, stretches) in knobs {
            let at = |value: f32| {
                let got = room(|s| *knob(s) = value);
                (value, [got.ll, got.lr, got.rl, got.rr])
            };
            // Path by path: their lengths may differ by a sample.
            let change = |a: &[Vec<f32>; 4], b: &[Vec<f32>; 4]| {
                a.iter()
                    .zip(b)
                    .map(|(a, b)| difference(a, b))
                    .fold(0.0, f32::max)
            };
            let step = (to - from) / stretches as f32;
            for i in 0..stretches {
                let mut low = at(from + step * i as f32);
                let mut high = at(from + step * (i + 1) as f32);
                for _ in 0..14 {
                    let middle = at(0.5 * (low.0 + high.0));
                    if change(&low.1, &middle.1) > change(&middle.1, &high.1) {
                        high = middle;
                    } else {
                        low = middle;
                    }
                }
                let left = change(&low.1, &high.1);
                assert!(left < 0.01, "{name} at {}: {left}", low.0);
            }
        }
    }

    /// The longest result still ends in silence, not in a cut.
    #[test]
    fn a_shortened_tail_fades_too() {
        let spec = RoomSpec {
            width_m: 20.0,
            depth_m: 20.0,
            height_m: 8.0,
            decay_s: 2.0,
            ..RoomSpec::default()
        };
        let got = render(&spec, &Plain, 384_000).unwrap().ll;
        assert!(got.len() <= MAX_TAPS && got.len() > MAX_TAPS - 1000);
        let loudest = |part: &[f32]| part.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        let (end, before) = (got.len() - 384, got.len() * 7 / 10);
        assert!(loudest(&got[end..]) < 0.01 * loudest(&got[before..before + 384]));
    }

    #[test]
    fn clamping_keeps_the_speakers_inside() {
        for (width, depth, angle) in [(2.0, 2.0, 90.0), (20.0, 2.0, 5.0), (3.0, 9.0, 45.0)] {
            let spec = RoomSpec {
                width_m: width,
                depth_m: depth,
                speaker_angle_deg: angle,
                speaker_distance_m: 50.0,
                ear_height_m: 50.0,
                ..RoomSpec::default()
            }
            .clamp();
            let (y, x) = spec.speaker_angle_deg.to_radians().sin_cos();
            let distance = spec.speaker_distance_m;
            assert!(
                distance >= 0.4 && distance * y < 0.5 * spec.width_m,
                "{spec:?}"
            );
            assert!(distance * x < spec.front_wall_m(), "{spec:?}");
            assert!(spec.front_wall_m() < spec.depth_m && spec.ear_height_m < spec.height_m);
            assert_eq!(spec, spec.clamp());
        }
    }

    #[test]
    fn what_cannot_be_used_is_an_error() {
        let spec = RoomSpec::default();
        assert_eq!(render(&spec, &Plain, 0), Err(RoomError::Rate(0)));
        let odd = RoomSpec {
            decay_s: f32::NAN,
            ..spec
        };
        assert_eq!(render(&odd, &Plain, 48_000), Err(RoomError::Spec));
        assert_eq!(odd.clamp(), spec);
    }
}
