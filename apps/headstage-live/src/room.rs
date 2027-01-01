//! Room presets: reading, sample-rate conversion and loudness matching.
//!
//! All of this allocates and runs on the worker thread.

use crate::dsp::{FILM, Package};
use headstage_core::{DIRECTIONS, FilterError, FilterSet, MAX_TAPS, TurnRenderer, TurnSet};
use headstage_dsp::{Ear, RoomSpec, apply_ear_and_normalize, render_computed_studio};
use headstage_ears::{FILM_ANGLES, Head};
use headstage_rooms::{FilmRoom, RoomFile};
use realfft::RealFftPlanner;
use realfft::num_complex::Complex;
use std::path::{Path, PathBuf};

/// Sample rates a preset may have.
const RATES: std::ops::RangeInclusive<u32> = 8_000..=768_000;
/// A preset that makes music louder than this is a broken file, not a room.
const MAX_LOUDNESS_DB: f64 = 15.0;
/// The same for a single frequency on one path. Measured rooms reach about 11.
const MAX_PEAK_DB: f64 = 20.0;
/// Quieter than this is as good as silent.
const MIN_LOUDNESS_DB: f64 = -80.0;
/// Correlation assumed between the two speaker signals of ordinary music.
const STEREO_CORRELATION: f64 = 0.5;
/// Half-width of the conversion filter, in zero crossings of the lower rate.
const CROSSINGS: f64 = 64.0;
/// Bandwidth kept by the conversion filter.
const PASSBAND: f64 = 0.97;

/// A preset as read from its file: left to left ear, left to right ear, right
/// to left ear, right to right ear.
#[derive(Debug)]
pub struct Room {
    pub path: PathBuf,
    pub rate: u32,
    paths: [Vec<f32>; 4],
}

impl Room {
    /// Reads and checks a preset.
    ///
    /// # Errors
    ///
    /// A sentence for the person, naming what is wrong with the file.
    pub fn load(path: &Path) -> Result<Self, String> {
        let name = path.display();
        let is_file = std::fs::metadata(path)
            .map_err(|e| format!("cannot open {name}: {e}"))?
            .is_file();
        if !is_file {
            return Err(format!("{name} is not a file"));
        }
        let mut wav = hound::WavReader::open(path)
            .map_err(|e| format!("{name} is not a readable WAV file: {e}"))?;
        let spec = wav.spec();
        if spec.channels != 4 {
            return Err(format!(
                "{name} has {} channel(s); a room preset has 4",
                spec.channels
            ));
        }
        if spec.sample_format != hound::SampleFormat::Float || spec.bits_per_sample != 32 {
            return Err(format!("{name} is not a 32-bit float WAV file"));
        }
        if !RATES.contains(&spec.sample_rate) {
            return Err(format!(
                "{name} has an unusable sample rate: {} Hz",
                spec.sample_rate
            ));
        }
        let len = wav.duration() as usize;
        if len == 0 {
            return Err(format!("{name} holds no sound"));
        }
        if len > MAX_TAPS {
            return Err(format!(
                "{name} is too long: {len} samples, at most {MAX_TAPS}"
            ));
        }

        let mut paths: [Vec<f32>; 4] = std::array::from_fn(|_| Vec::with_capacity(len));
        for (i, sample) in wav.samples::<f32>().enumerate() {
            let sample = sample.map_err(|e| format!("{name} is damaged: {e}"))?;
            if !sample.is_finite() {
                return Err(format!("{name} holds values that are not numbers"));
            }
            paths[i % 4].push(sample);
        }
        if paths.iter().any(|p| p.len() != len) {
            return Err(format!("{name} is cut short"));
        }
        let loudness = loudness_gain(&paths, spec.sample_rate);
        check_level(path, loudness, peak_gain(&paths))?;
        Ok(Self {
            path: path.to_owned(),
            rate: spec.sample_rate,
            paths,
        })
    }

    /// Prepares the room for a graph running at `rate`, as loud as the
    /// original sound.
    ///
    /// # Errors
    ///
    /// If the engine does not accept the room.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn package(&self, rate: u32) -> Result<Package, String> {
        self.package_with_ear(rate, None, 30.0)
    }

    /// Prepares the room at `rate` with an optional SADIE II human ear profile.
    pub fn package_with_ear(
        &self,
        rate: u32,
        ear: Option<Ear>,
        speaker_angle_deg: f32,
    ) -> Result<Package, String> {
        let mut paths = self.paths_at(rate).into_iter();
        let mut next = || paths.next().unwrap_or_default();
        let arr = [next(), next(), next(), next()];
        let file_name = self
            .path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let irs = apply_ear_and_normalize(file_name, speaker_angle_deg, arr, rate, ear)?;
        let front = [
            [irs.ll.clone(), irs.lr.clone()],
            [irs.rl.clone(), irs.rr.clone()],
        ];
        let turn = turn_file_for_stereo(&self.path).and_then(|tp| {
            let head_ear = ear.and_then(|e| Head::of_room(file_name).map(|h| (h, e)));
            load_turn_renderer::<2>(
                &tp,
                &front,
                rate,
                head_ear,
                &[speaker_angle_deg, -speaker_angle_deg],
            )
        });
        let name = self.path.display();
        let filters = FilterSet::prepare(&irs).map_err(|e| match e {
            FilterError::NotFinite => format!("{name} holds values that are not numbers"),
            FilterError::TooLong => format!("{name} is too long for a rate of {rate} Hz"),
        })?;
        Ok(Package {
            filters: Some(Box::new(filters)),
            turn,
            rate,
        })
    }

    /// The four paths, converted to `rate` and no longer than needed.
    fn paths_at(&self, rate: u32) -> Vec<Vec<f32>> {
        let mut paths: Vec<Vec<f32>> = self
            .paths
            .iter()
            .map(|p| convert(p, self.rate, rate))
            .collect();
        trim(&mut paths);
        paths
    }
}

/// A film room of seven speakers, as read from its file.
#[derive(Debug)]
pub struct Cinema {
    pub path: PathBuf,
    room: FilmRoom,
}

impl Cinema {
    /// Reads and checks a film room.
    ///
    /// # Errors
    ///
    /// A sentence for the person, naming what is wrong with the file.
    pub fn load(path: &Path) -> Result<Self, String> {
        let name = path.file_name().and_then(|name| name.to_str());
        let name = name.ok_or_else(|| format!("{} is not a film room", path.display()))?;
        let folder = path.parent().unwrap_or(Path::new(""));
        let room = FilmRoom::open(folder, name).map_err(|e| no_film_room(path, &e))?;
        let cinema = Self {
            path: folder.join(&room.file.file),
            room,
        };
        let paths = cinema.paths_at(cinema.room.sample_rate)?;
        let loudness = film_loudness_gain(&paths, cinema.room.sample_rate);
        check_level(path, loudness, cinema.room.peak_gain.into())?;
        Ok(cinema)
    }

    /// Prepares the room for a graph running at `rate`, as loud as the film mixed down.
    ///
    /// # Errors
    ///
    /// If the room does not fit this rate, or the engine does not accept it.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn package(&self, rate: u32) -> Result<Package<FILM>, String> {
        self.package_with_ear(rate, None)
    }

    pub fn package_with_ear(
        &self,
        rate: u32,
        ear: Option<Ear>,
    ) -> Result<Package<FILM>, String> {
        let flat = self.paths_at(rate)?;
        let mut it = flat.into_iter();
        let mut speaker_pairs: [[Vec<f32>; 2]; FILM] =
            [(); FILM].map(|()| [(); 2].map(|()| it.next().unwrap_or_default()));
        if let Some(chosen_ear) = ear {
            let file_name = self
                .path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            if let Some(head) = Head::of_room(file_name) {
                let _ = headstage_ears::apply(
                    &mut speaker_pairs,
                    &FILM_ANGLES,
                    f64::from(rate),
                    head,
                    Some(chosen_ear),
                );
            }
        }
        let mut paths: Vec<Vec<f32>> = speaker_pairs.into_iter().flatten().collect();
        let gain = film_loudness_gain(&paths, rate);
        for x in paths.iter_mut().flatten() {
            *x = (f64::from(*x) / gain) as f32;
        }
        let mut paths = paths.into_iter();
        let paths = [(); FILM].map(|()| [(); 2].map(|()| paths.next().unwrap_or_default()));
        let file_name = self
            .path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let turn = turn_file_for_film(&self.path).and_then(|tp| {
            let head_ear = ear.and_then(|e| Head::of_room(file_name).map(|h| (h, e)));
            load_turn_renderer::<FILM>(&tp, &paths, rate, head_ear, &FILM_ANGLES)
        });
        let filters = FilterSet::from_paths(&paths).map_err(|e| {
            let why = match e {
                FilterError::NotFinite => "it holds values that are not numbers".into(),
                FilterError::TooLong => format!("it is too long for a rate of {rate} Hz"),
            };
            no_film_room(&self.path, &why)
        })?;
        Ok(Package {
            filters: Some(Box::new(filters)),
            turn,
            rate,
        })
    }

    /// For each speaker the way to the left ear and then to the right one, no longer than needed.
    fn paths_at(&self, rate: u32) -> Result<Vec<Vec<f32>>, String> {
        let paths = self.room.at_rate(rate.into());
        let paths = paths.map_err(|e| no_film_room(&self.path, &e))?;
        let mut paths: Vec<Vec<f32>> = paths.into_iter().flatten().collect();
        trim(&mut paths);
        Ok(paths)
    }
}

/// The film room to start with, in the folder of the film rooms: the one of this file name if it
/// is there, else CR1, else the first.
pub fn film_room(name: Option<&str>) -> Option<PathBuf> {
    let folder = headstage_rooms::film_folder()?;
    Some(folder.join(pick(&headstage_rooms::list(&folder), name)?))
}

/// Renders an adjustable computed studio room as a stereo `Package`.
pub fn computed_package(
    spec: &RoomSpec,
    ear: Option<Ear>,
    rate: u32,
) -> Result<Package, String> {
    let rate = rate.max(8_000);
    let filters = render_computed_studio(&spec.clamp(), ear, rate)?;
    Ok(Package {
        filters: Some(Box::new(filters)),
        turn: None,
        rate,
    })
}

/// Reads the stereo speaker angle from a room's metadata JSON if present, else `30.0` degrees.
pub fn speaker_angle_for(path: &Path) -> f32 {
    path.parent()
        .zip(path.file_name())
        .and_then(|(dir, name)| {
            headstage_rooms::list(dir)
                .into_iter()
                .find(|r| *name == *r.file)
                .and_then(|r| r.info.speaker_angle_deg)
        })
        .unwrap_or(30.0)
}

fn pick<'a>(rooms: &'a [RoomFile], name: Option<&str>) -> Option<&'a str> {
    let find = |name: &str| rooms.iter().find(|room| room.file == name);
    // If any room has an explicit priority (such as ASH-Listening-Room-7.1 at priority 5),
    // `rooms` is already sorted best-first; otherwise fall back to `CR1.wav` then `first()`.
    let has_priority = rooms.iter().any(|r| r.info.priority.is_some());
    let found = name
        .and_then(find)
        .or_else(|| if has_priority { rooms.first() } else { find("CR1.wav") });
    found.or(rooms.first()).map(|room| &*room.file)
}

fn turn_file_for_stereo(room_path: &Path) -> Option<PathBuf> {
    let dir = room_path.parent()?;
    let stem = room_path.file_stem()?.to_str()?;
    let candidate = dir.join("turns").join(format!("{stem}-turn.wav"));
    candidate.is_file().then_some(candidate)
}

fn turn_file_for_film(film_path: &Path) -> Option<PathBuf> {
    let film_dir = film_path.parent()?;
    let presets_dir = film_dir.parent()?;
    let stem = film_path.file_stem()?.to_str()?;
    let candidate = presets_dir
        .join("turns")
        .join("film")
        .join(format!("{stem}-turn.wav"));
    candidate.is_file().then_some(candidate)
}

/// Loads a `<stem>-turn.wav` 360-direction multi-angle HRTF/BRIR table off the audio thread,
/// applies the chosen SADIE II ear profile across directions if selected, matches energy &
/// direction-0 alignment to `front`, and returns a zero-latency `TurnRenderer<N>`.
fn load_turn_renderer<const N: usize>(
    turn_path: &Path,
    front: &[[Vec<f32>; 2]; N],
    rate: u32,
    head_ear: Option<(Head, Ear)>,
    base_angles: &[f32; N],
) -> Option<Box<TurnRenderer<N>>> {
    let mut wav = hound::WavReader::open(turn_path).ok()?;
    let spec = wav.spec();
    let expected_ch = (2 * N) as u16;
    if spec.channels != expected_ch
        || spec.sample_format != hound::SampleFormat::Float
        || spec.bits_per_sample != 32
        || !RATES.contains(&spec.sample_rate)
    {
        return None;
    }
    let frames = wav.duration() as usize;
    if frames == 0 || frames % DIRECTIONS != 0 {
        return None;
    }
    let src_stride = frames / DIRECTIONS;
    let mut raw: Vec<Vec<f32>> = (0..usize::from(expected_ch))
        .map(|_| Vec::with_capacity(frames))
        .collect();
    for (i, s) in wav.samples::<f32>().enumerate() {
        let v = s.ok()?;
        if !v.is_finite() {
            return None;
        }
        raw[i % usize::from(expected_ch)].push(v);
    }
    if raw.iter().any(|c| c.len() != frames) {
        return None;
    }

    // Split by direction so resampling or ear-exchange never blurs across direction boundaries.
    let dst_stride = if spec.sample_rate == rate {
        src_stride
    } else {
        ((src_stride as u64 * u64::from(rate)) / u64::from(spec.sample_rate)).max(64) as usize
    };

    let mut dir_slices: Vec<[[Vec<f32>; 2]; N]> = (0..DIRECTIONS)
        .map(|d| {
            std::array::from_fn(|spk| {
                std::array::from_fn(|ear_i| {
                    let ch = 2 * spk + ear_i;
                    let slice = &raw[ch][d * src_stride..(d + 1) * src_stride];
                    let mut v = convert(slice, spec.sample_rate, rate);
                    v.resize(dst_stride, 0.0);
                    v
                })
            })
        })
        .collect();

    // Apply SADIE II personal ear exchange (e.g. Subject H12) at each head-turn direction (quantized
    // in 5-degree steps for fast loading while TurnRenderer smoothly interpolates between degrees).
    if let Some((head, chosen_ear)) = head_ear {
        let mut last_applied: Option<Vec<[[Vec<f32>; 2]; 1]>> = None;
        let _ = &mut last_applied;
        for d in (0..DIRECTIONS).step_by(5) {
            let rel_angles: [f32; N] = std::array::from_fn(|spk| {
                let a = base_angles[spk] - (d as f32);
                (a + 180.0).rem_euclid(360.0) - 180.0
            });
            let mut probe = dir_slices[d].clone();
            if headstage_ears::apply(&mut probe, &rel_angles, f64::from(rate), head, Some(chosen_ear)).is_ok() {
                dir_slices[d] = probe;
                // Apply same relative angle transform to d+1..d+4 directly
                for sub in 1..5 {
                    if d + sub < DIRECTIONS {
                        let sub_angles: [f32; N] = std::array::from_fn(|spk| {
                            let a = base_angles[spk] - ((d + sub) as f32);
                            (a + 180.0).rem_euclid(360.0) - 180.0
                        });
                        let _ = headstage_ears::apply(
                            &mut dir_slices[d + sub],
                            &sub_angles,
                            f64::from(rate),
                            head,
                            Some(chosen_ear),
                        );
                    }
                }
            }
        }
    }

    // Match RMS energy of direction 0 to `front[..][..take]` and lock direction 0 to `front`!
    let mut e_front = 0.0f64;
    let mut e_turn0 = 0.0f64;
    for spk in 0..N {
        for ear_i in 0..2 {
            let take = dst_stride.min(front[spk][ear_i].len());
            for &x in &front[spk][ear_i][..take] {
                e_front += f64::from(x) * f64::from(x);
            }
            for &x in &dir_slices[0][spk][ear_i][..take] {
                e_turn0 += f64::from(x) * f64::from(x);
            }
        }
    }
    let scale = if e_turn0 > 1e-12 && e_front > 1e-12 {
        (e_front / e_turn0).sqrt() as f32
    } else {
        1.0
    };
    if (scale - 1.0).abs() > 1e-5 {
        for d in &mut dir_slices {
            for spk in d.iter_mut() {
                for ear_v in spk.iter_mut() {
                    for x in ear_v.iter_mut() {
                        *x *= scale;
                    }
                }
            }
        }
    }
    for spk in 0..N {
        for ear_i in 0..2 {
            let take = dst_stride.min(front[spk][ear_i].len());
            dir_slices[0][spk][ear_i][..take].copy_from_slice(&front[spk][ear_i][..take]);
            if take < dst_stride {
                dir_slices[0][spk][ear_i][take..].fill(0.0);
            }
        }
    }

    let turned: [[Vec<f32>; 2]; N] = std::array::from_fn(|spk| {
        std::array::from_fn(|ear_i| {
            let mut flat = Vec::with_capacity(DIRECTIONS * dst_stride);
            for d in &dir_slices {
                flat.extend_from_slice(&d[spk][ear_i]);
            }
            flat
        })
    });

    let set = TurnSet::new(front, &turned).ok()?;
    Some(Box::new(TurnRenderer::new(set)))
}

fn no_film_room(path: &Path, why: &str) -> String {
    format!("cannot play the film room {}: {why}", path.display())
}

/// Refuses a file that is no room but would be heard as silence or as a great noise.
fn check_level(path: &Path, loudness: f64, peak: f64) -> Result<(), String> {
    let name = path.display();
    let [loudness, peak] = [loudness, peak].map(|gain| 20.0 * gain.log10());
    // An endless value is too loud; none at all is minus infinity.
    if loudness < MIN_LOUDNESS_DB {
        return Err(format!("{name} is silent"));
    }
    if !(loudness <= MAX_LOUDNESS_DB && peak <= MAX_PEAK_DB) {
        return Err(format!(
            "{name} is far too loud to be a room preset ({loudness:.0} dB louder \
             than the original, {peak:.0} dB at one frequency)"
        ));
    }
    Ok(())
}

/// Takes away the silence at the end, and what the engine has no room for.
fn trim(paths: &mut [Vec<f32>]) {
    for x in paths.iter_mut().flatten() {
        // Values this small only slow the processor down.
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

/// Fades out what the engine has no room for. Only the last of the
/// reverberation is lost: at 192 kHz it holds 2.7 seconds.
fn shorten(path: &mut Vec<f32>) {
    const FADE: usize = MAX_TAPS / 16;
    if path.len() > MAX_TAPS {
        path.truncate(MAX_TAPS);
        for (i, x) in path.iter_mut().rev().take(FADE).enumerate() {
            *x *= i as f32 / FADE as f32;
        }
    }
}

/// Gain at the loudest frequency of the loudest path.
fn peak_gain(paths: &[Vec<f32>]) -> f64 {
    let mut planner = RealFftPlanner::new();
    let mut peak = 0f64;
    for path in paths {
        // Twice the length, so no peak hides between two frequencies.
        let size = (2 * path.len()).next_power_of_two();
        peak = spectrum(&mut planner, path, size)
            .iter()
            .map(|c| c.norm())
            .fold(peak, f64::max);
    }
    peak
}

/// Converts an impulse response between sample rates, keeping its gain at every
/// frequency and the time of every reflection.
///
/// Sound that the conversion filter would place before time zero is folded back
/// to after it, so no delay is needed and the low-frequency gain stays right.
fn convert(x: &[f32], from: u32, to: u32) -> Vec<f32> {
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
                // `at` with the input mirrored in time.
                let t = n as f64 * step;
                let reach = ((half - t) as usize + 1).min(x.len());
                y += (0..reach)
                    .map(|i| f64::from(x[i]) * table.at((t + i as f64) * cutoff))
                    .sum::<f64>();
            }
            // Slower sampling means fewer, larger taps, and the reverse.
            (y * cutoff * step) as f32
        })
        .collect()
}

/// Half of a Kaiser-windowed sinc, read with linear interpolation.
struct SincTable(Vec<f64>);

impl SincTable {
    const PER_CROSSING: f64 = 2048.0;

    fn new() -> Self {
        let beta = 10.0;
        let len = (CROSSINGS * Self::PER_CROSSING) as usize;
        let value = |i: usize| {
            let x = i as f64 / Self::PER_CROSSING;
            let sinc = if i == 0 {
                1.0
            } else {
                let a = std::f64::consts::PI * x;
                a.sin() / a
            };
            let w = (1.0 - (x / CROSSINGS).powi(2)).max(0.0).sqrt();
            sinc * bessel_i0(beta * w) / bessel_i0(beta)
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

/// Gain that brings the original sound to the loudness of the room, for music
/// with a pink spectrum from 20 Hz to 20 kHz and the K-weighting of ITU-R
/// BS.1770.
fn loudness_gain(paths: &[Vec<f32>], rate: u32) -> f64 {
    let power = |bin: &[Complex<f64>]| pair_power(bin[0], bin[2]) + pair_power(bin[1], bin[3]);
    louder_than(2.0, paths, rate, power)
}

/// The same for a film: gain that brings the film mixed down to the loudness of the room, for
/// equal sound from all seven speakers. A left speaker and its partner on the right are as alike
/// as in music, and otherwise the speakers have nothing in common.
fn film_loudness_gain(paths: &[Vec<f32>], rate: u32) -> f64 {
    let power = |bin: &[Complex<f64>]| {
        let ear = |ear: usize| {
            let from = |speaker: usize| bin[2 * speaker + ear];
            pair_power(from(0), from(1))
                + from(2).norm_sqr()
                + pair_power(from(3), from(4))
                + pair_power(from(5), from(6))
        };
        ear(0) + ear(1)
    };
    // Each ear of the mix has one front speaker, and half the power of the centre and of two more.
    louder_than(2.0 * (1.0 + 3.0 * 0.5), paths, rate, power)
}

/// Power at one ear of two speakers that play half alike.
fn pair_power(l: Complex<f64>, r: Complex<f64>) -> f64 {
    l.norm_sqr() + r.norm_sqr() + 2.0 * STEREO_CORRELATION * (l * r.conj()).re
}

/// The loudness of a room beside a sound of the power `original`. `power` adds up what the paths
/// do at one frequency.
fn louder_than(
    original: f64,
    paths: &[Vec<f32>],
    rate: u32,
    power: impl Fn(&[Complex<f64>]) -> f64,
) -> f64 {
    let longest = paths.iter().map(Vec::len).max().unwrap_or(0);
    // At least two points per hertz.
    let size = longest.max(2 * rate as usize).next_power_of_two();
    let mut planner = RealFftPlanner::new();
    let paths: Vec<_> = paths
        .iter()
        .map(|p| spectrum(&mut planner, p, size))
        .collect();
    let step = f64::from(rate) / size as f64;
    let (mut room, mut plain) = (0.0, 0.0);
    let mut here = Vec::with_capacity(paths.len());
    for bin in 1..paths[0].len() {
        let hz = bin as f64 * step;
        if (20.0..=20_000.0).contains(&hz) {
            let weight = k_weighting(hz) / hz;
            here.clear();
            here.extend(paths.iter().map(|path| path[bin]));
            room += weight * power(&here);
            plain += weight * original;
        }
    }
    (room / plain).sqrt()
}

/// Power gain of the K-weighting, from the two filters BS.1770 gives for 48 kHz.
fn k_weighting(hz: f64) -> f64 {
    const FILTERS: [([f64; 3], [f64; 3]); 2] = [
        (
            [
                1.535_124_859_586_97,
                -2.691_696_189_406_38,
                1.198_392_810_852_85,
            ],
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

/// The frequency response of a path, zeros added up to `size` samples.
fn spectrum(planner: &mut RealFftPlanner<f64>, path: &[f32], size: usize) -> Vec<Complex<f64>> {
    let fft = planner.plan_fft_forward(size);
    let mut time = fft.make_input_vec();
    for (t, x) in time.iter_mut().zip(path) {
        *t = f64::from(*x);
    }
    let mut freq = fft.make_output_vec();
    if fft.process(&mut time, &mut freq).is_err() {
        unreachable!("buffer lengths match the plan");
    }
    freq
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use hound::{SampleFormat, WavSpec};

    pub struct TempDir(pub PathBuf);

    impl TempDir {
        pub fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("headstage-live-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn spec(channels: u16, rate: u32) -> WavSpec {
        WavSpec {
            channels,
            sample_rate: rate,
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
        }
    }

    pub fn write(path: &Path, rate: u32, paths: [&[f32]; 4]) {
        let mut wav = hound::WavWriter::create(path, spec(4, rate)).unwrap();
        for i in 0..paths[0].len() {
            for p in paths {
                wav.write_sample(p[i]).unwrap();
            }
        }
        wav.finalize().unwrap();
    }

    /// A film room: for each sample the way from every speaker to the left and the right ear.
    pub fn write_film(path: &Path, rate: u32, samples: &[[f32; 2 * FILM]]) {
        let mut wav = hound::WavWriter::create(path, spec(2 * FILM as u16, rate)).unwrap();
        for x in samples.iter().flatten() {
            wav.write_sample(*x).unwrap();
        }
        wav.finalize().unwrap();
    }

    /// What a film mixed down sounds like at one ear, in power, if only this speaker plays.
    fn mixed_down(speaker: usize) -> f64 {
        let [l, r] = crate::dsp::without_room(speaker).map(f64::from);
        l * l + r * r
    }

    fn room(rate: u32, paths: [Vec<f32>; 4]) -> Room {
        Room {
            path: PathBuf::from("test.wav"),
            rate,
            paths,
        }
    }

    /// Gain and phase of an impulse response at one frequency.
    fn response(h: &[f32], rate: u32, hz: f64) -> (f64, f64) {
        let w = 2.0 * std::f64::consts::PI * hz / f64::from(rate);
        let (mut re, mut im) = (0.0, 0.0);
        for (n, v) in h.iter().enumerate() {
            re += f64::from(*v) * (w * n as f64).cos();
            im -= f64::from(*v) * (w * n as f64).sin();
        }
        (re.hypot(im), im.atan2(re))
    }

    #[test]
    fn channels_go_to_the_right_ears() {
        let dir = TempDir::new("order");
        let file = dir.0.join("a.wav");
        let one = |at: usize| -> Vec<f32> { (0..4).map(|i| f32::from(i == at)).collect() };
        write(&file, 48_000, [&one(0), &one(1), &one(2), &one(3)]);
        let mut package = Room::load(&file).unwrap().package(48_000).unwrap();
        let set = package.filters.take().unwrap();
        let mut r = headstage_core::Renderer::new(*set, 1);
        let (mut l, mut rr) = ([0.0; 4], [0.0; 4]);
        r.process(&[1.0, 0.0, 0.0, 0.0], &[0.0; 4], &mut l, &mut rr);
        let g = l[0];
        assert!(g > 0.1);
        assert_eq!((l, rr), ([g, 0.0, 0.0, 0.0], [0.0, g, 0.0, 0.0]));
        r.reset();
        r.process(&[0.0; 4], &[1.0, 0.0, 0.0, 0.0], &mut l, &mut rr);
        assert_eq!((l, rr), ([0.0, 0.0, g, 0.0], [0.0, 0.0, 0.0, g]));
    }

    #[test]
    fn bad_files_are_refused_with_a_reason() {
        let dir = TempDir::new("bad");
        let path = |n: &str| dir.0.join(n);
        let refused = |n: &str, why: &str| {
            let e = Room::load(&path(n)).unwrap_err();
            assert!(e.contains(why), "{n}: {e}");
        };
        refused("missing.wav", "cannot open");
        std::fs::create_dir(path("folder.wav")).unwrap();
        refused("folder.wav", "not a file");
        std::fs::write(path("text.wav"), "not sound").unwrap();
        refused("text.wav", "not a readable WAV");

        let mut wav = hound::WavWriter::create(path("two.wav"), spec(2, 48_000)).unwrap();
        wav.write_sample(1.0f32).unwrap();
        wav.write_sample(1.0f32).unwrap();
        wav.finalize().unwrap();
        refused("two.wav", "2 channel(s)");

        let int = WavSpec {
            sample_format: SampleFormat::Int,
            ..spec(4, 48_000)
        };
        let mut wav = hound::WavWriter::create(path("int.wav"), int).unwrap();
        for _ in 0..4 {
            wav.write_sample(1i32).unwrap();
        }
        wav.finalize().unwrap();
        refused("int.wav", "32-bit float");

        let z: &[f32] = &[0.0; 8];
        write(&path("empty.wav"), 48_000, [&[]; 4]);
        refused("empty.wav", "no sound");
        write(&path("silent.wav"), 48_000, [z; 4]);
        refused("silent.wav", "silent");
        write(
            &path("nan.wav"),
            48_000,
            [&[f32::NAN], &[0.0], &[0.0], &[0.0]],
        );
        refused("nan.wav", "not numbers");
        write(
            &path("loud.wav"),
            48_000,
            [&[32_768.0], &[0.0], &[0.0], &[0.0]],
        );
        refused("loud.wav", "too loud");
        let gain = |n: &str, g: f32| write(&path(n), 48_000, [&[g], &[0.0], &[0.0], &[g]]);
        gain("20.wav", 20.0);
        refused("20.wav", "too loud");
        gain("huge.wav", f32::MAX);
        refused("huge.wav", "too loud");
        gain("faint.wav", 1e-16);
        refused("faint.wav", "silent");
        write(&path("rumble.wav"), 48_000, [&[1.0; 9000]; 4]);
        refused("rumble.wav", "too loud");
        // A tone that rings on: little of the music, but far too much of it.
        let ring: Vec<f32> = (0..9000).map(|i| (i as f32 * 0.13).sin() * 0.01).collect();
        write(&path("ring.wav"), 48_000, [&ring; 4]);
        refused("ring.wav", "too loud");
        gain("lively.wav", 4.0);
        assert!(Room::load(&path("lively.wav")).is_ok());
        write(&path("rate.wav"), 100, [&[1.0], &[0.0], &[0.0], &[0.0]]);
        refused("rate.wav", "sample rate");
        let long = vec![0.5; MAX_TAPS + 1];
        write(&path("long.wav"), 48_000, [&long, &long, &long, &long]);
        refused("long.wav", "too long");

        write(&path("cut.wav"), 48_000, [&[0.5; 64]; 4]);
        let whole = std::fs::read(path("cut.wav")).unwrap();
        std::fs::write(path("cut.wav"), &whole[..whole.len() - 100]).unwrap();
        assert!(Room::load(&path("cut.wav")).is_err());
    }

    #[test]
    fn a_film_room_is_as_loud_as_the_film_mixed_down() {
        // A room that is the mix itself, at a third of the level: only the gain is taken out.
        let dir = TempDir::new("cinema");
        let file = dir.0.join("Flat.wav");
        let mix: Vec<f32> = (0..FILM).flat_map(crate::dsp::without_room).collect();
        let sample = std::array::from_fn(|i| mix[i] / 3.0);
        write_film(&file, 48_000, &[sample]);
        let cinema = Cinema::load(&file).unwrap();
        assert_eq!(cinema.path, file);
        let paths = cinema.paths_at(48_000).unwrap();
        let gain = film_loudness_gain(&paths, 48_000);
        // The pairs meet at no ear here, so what they have in common does not matter.
        let speakers: f64 = (0..FILM).map(mixed_down).sum();
        assert!((speakers - 5.0).abs() < 1e-6, "{speakers}");
        assert!((gain - 1.0 / 3.0).abs() < 1e-6, "{gain}");

        let mut package = cinema.package(48_000).unwrap();
        let mut renderer = headstage_core::Renderer::new(*package.filters.take().unwrap(), 1);
        for speaker in 0..FILM {
            let inputs: [&[f32]; FILM] =
                std::array::from_fn(|s| if s == speaker { &[1.0][..] } else { &[0.0][..] });
            let (mut l, mut r) = ([0.0], [0.0]);
            renderer.render_speakers(inputs, &mut l, &mut r);
            let want = crate::dsp::without_room(speaker);
            assert!((l[0] - want[0]).abs() < 1e-6, "{speaker}: {l:?}");
            assert!((r[0] - want[1]).abs() < 1e-6, "{speaker}: {r:?}");
            renderer.reset();
        }
    }

    #[test]
    fn the_last_film_room_comes_back_and_the_usual_one_is_cr1() {
        let dir = TempDir::new("pick");
        let rooms = |names: &[&str]| {
            for name in names {
                write_film(&dir.0.join(name), 48_000, &[[0.5; 14]; 9]);
            }
            headstage_rooms::list(&dir.0)
        };
        assert_eq!(pick(&rooms(&[]), Some("CR1.wav")), None);
        let one = rooms(&["B.wav", "C.wav"]);
        assert_eq!(pick(&one, None), Some("B.wav"));
        assert_eq!(pick(&one, Some("C.wav")), Some("C.wav"));
        let both = rooms(&["CR1.wav"]);
        assert_eq!(pick(&both, None), Some("CR1.wav"));
        assert_eq!(pick(&both, Some("gone.wav")), Some("CR1.wav"));
    }

    #[test]
    fn partners_of_a_film_that_play_alike_count_as_louder() {
        // Every speaker reaches both ears alike.
        let paths = vec![vec![0.5]; 2 * FILM];
        // For each ear three pairs of 1 + 1 + 2 * 0.5 and a centre, a quarter of the power.
        let want = ((3.0 * 3.0 + 1.0) * 0.25 / 2.5f64).sqrt();
        let gain = film_loudness_gain(&paths, 48_000);
        assert!((gain - want).abs() < 1e-9, "{gain} {want}");
    }

    #[test]
    fn bad_film_rooms_are_refused_with_a_reason() {
        let dir = TempDir::new("bad-film");
        let refused = |n: &str, why: &str| {
            let e = Cinema::load(&dir.0.join(n)).unwrap_err();
            assert!(e.contains(why) && e.contains(n), "{n}: {e}");
        };
        refused("missing.wav", "cannot play the film room");
        write(&dir.0.join("stereo.wav"), 48_000, [&[0.5; 9]; 4]);
        refused("stereo.wav", "cannot play the film room");
        write_film(&dir.0.join("silent.wav"), 48_000, &[[0.0; 14]; 9]);
        refused("silent.wav", "silent");
        write_film(&dir.0.join("loud.wav"), 48_000, &[[20.0; 14]; 9]);
        refused("loud.wav", "too loud");
        assert!(Cinema::load(Path::new("/")).is_err());
    }

    /// A band-limited click between two samples keeps its time and gain.
    #[test]
    fn conversion_keeps_gain_and_timing() {
        for (from, to) in [
            (44_100, 48_000),
            (48_000, 44_100),
            (96_000, 48_000),
            (48_000, 192_000),
        ] {
            let mut x = vec![0.0; 2000];
            x[500] = 0.8;
            x[900] = -0.3;
            let y = convert(&x, from, to);
            for hz in [50.0, 1000.0, 8000.0, 17_000.0] {
                let (gain, phase) = response(&x, from, hz);
                let (gain2, phase2) = response(&y, to, hz);
                assert!(
                    (gain - gain2).abs() < 1e-3,
                    "{from}->{to} at {hz}: {gain} {gain2}"
                );
                let off = (phase - phase2).sin().abs();
                assert!(off < 1e-3, "{from}->{to} at {hz}: phase off by {off}");
            }
        }
    }

    #[test]
    fn sound_at_time_zero_keeps_its_low_frequency_gain() {
        for (from, to) in [(44_100, 48_000), (48_000, 96_000), (96_000, 48_000)] {
            let y = convert(&[1.0], from, to);
            for (hz, allowed) in [(20.0, 0.02), (1000.0, 0.02), (5000.0, 0.05)] {
                let gain = response(&y, to, hz).0;
                assert!((gain - 1.0).abs() < allowed, "{from}->{to} at {hz}: {gain}");
            }
        }
    }

    #[test]
    fn a_room_too_long_for_a_high_rate_is_faded_out() {
        let mut long = vec![0.0; 300_000];
        long[0] = 0.5;
        long[299_999] = 0.5;
        let long = room(48_000, std::array::from_fn(|_| long.clone()));
        assert!(long.package(48_000).is_ok());
        let start = room(48_000, std::array::from_fn(|_| vec![0.5]));
        let gain = |r: &Room| loudness_gain(&r.paths_at(96_000), 96_000);
        assert!((gain(&long) - gain(&start)).abs() < 1e-3);

        let mut path = vec![1.0; MAX_TAPS + 5];
        shorten(&mut path);
        assert_eq!(path.len(), MAX_TAPS);
        assert_eq!((path[MAX_TAPS / 2], path[MAX_TAPS - 1]), (1.0, 0.0));
    }

    #[test]
    fn same_rate_is_left_alone() {
        let x = [0.1, -0.2, 0.3];
        assert_eq!(convert(&x, 48_000, 48_000), x);
    }

    #[test]
    fn matched_loudness_follows_the_room_gain() {
        let gain = |paths: [Vec<f32>; 4], rate| loudness_gain(&paths, rate);
        let none = || vec![0.0];
        // Straight through, at a third of the level.
        for rate in [44_100, 48_000, 192_000] {
            let g = gain([vec![0.3], none(), none(), vec![0.3]], rate);
            assert!((g - 0.3).abs() < 1e-6, "{rate}: {g}");
        }
        // Both speakers at both ears: correlated sound adds up.
        let g = gain([vec![1.0], vec![1.0], vec![1.0], vec![1.0]], 48_000);
        assert!((g - 3f64.sqrt()).abs() < 1e-5, "{g}");
        // Only bass left: quieter than its raw level, thanks to the weighting.
        let low: Vec<f32> = vec![0.005; 200];
        assert!(gain([low.clone(), none200(), none200(), low], 48_000) < 0.75);
    }

    /// What only a high rate can carry is not heard, so it does not count.
    #[test]
    fn matched_loudness_is_the_same_at_every_rate() {
        let paths = || {
            std::array::from_fn(|i| {
                let mut path = vec![0.0; 200];
                path.extend([0.4, 0.1 * i as f32, 0.05]);
                path
            })
        };
        let gain = |rate| loudness_gain(&room(48_000, paths()).paths_at(rate), rate);
        for rate in [44_100, 96_000, 192_000] {
            let off = 20.0 * (gain(rate) / gain(48_000)).log10();
            assert!(off.abs() < 0.02, "{rate}: {off} dB");
        }
    }

    #[test]
    fn a_packaged_room_is_as_loud_as_the_original() {
        let paths = || std::array::from_fn(|_| vec![0.25]);
        let mut package = room(48_000, paths()).package(48_000).unwrap();
        let mut renderer = headstage_core::Renderer::new(*package.filters.take().unwrap(), 1);
        let (mut l, mut r) = ([0.0], [0.0]);
        renderer.process(&[1.0], &[0.0], &mut l, &mut r);
        assert!((l[0] - 1.0 / 3f32.sqrt()).abs() < 1e-6, "{}", l[0]);
        assert_eq!(l, r);
    }

    fn none200() -> Vec<f32> {
        vec![0.0; 200]
    }

    /// The table of BS.1770: a tone at 997 Hz gains 0.691 dB.
    #[test]
    fn weighting_is_that_of_the_standard() {
        let db = |hz| 10.0 * k_weighting(hz).log10();
        assert!((db(997.0) - 0.691).abs() < 0.01, "{}", db(997.0));
        assert!((db(10_000.0) - 4.0).abs() < 0.1, "{}", db(10_000.0));
        assert!(db(20.0) < -12.0, "{}", db(20.0));
    }
}
