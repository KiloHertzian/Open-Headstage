//! Sound captured from other apps. Each app has a lane: a capture thread puts
//! sound in through a `Tap`, the audio callback takes it out through a `Reader`.
//!
//! The capture and the output run on different clocks, and the capture arrives
//! in bursts. The tap holds the least sound waiting in the lane at a small
//! target, by converting the rate by a fraction of a percent.

use crossbeam_queue::ArrayQueue;
use rubato::{
    Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize};

/// Apps that can be captured at the same time.
pub const LANES: usize = 4;
/// Half a second.
const QUEUE: usize = 24_000;
/// Fade when a lane starts, stops or runs dry: 5 ms.
const RAMP: usize = 240;
/// Sound always left for a fade in case nothing more arrives: 1 ms.
const TAIL: usize = 48;
/// Sound that waits before a lane starts.
const START: usize = 1536;
/// Least sound that should be left after each callback: at first, added after
/// each gap, and at most.
const SPARE: usize = 240;
const SPARE_STEP: usize = 240;
const SPARE_MAX: usize = 4800;

const CHUNK: usize = 128;
const SINC: usize = 128;
/// Frames between two corrections of the rate: half a second.
const WINDOW: usize = 24_000;
/// The rate changes by at most 0.3 %, which is a twentieth of a semitone.
const BEND: f64 = 0.003;
/// More than this too much (50 ms) is dropped, under a fade, not bent away.
const EXCESS: usize = 2400;

/// What the capture thread and the callback share. All lock-free.
pub struct Lane {
    queue: ArrayQueue<[f32; 2]>,
    /// The original is silenced, so this lane may be heard.
    wanted: AtomicBool,
    /// Follows `wanted` once the tap has dropped old sound.
    sounding: AtomicBool,
    /// The volume that the other app gives its own sound, 0 to 1, as f32 bits.
    /// Android captures the sound before that volume.
    level: AtomicU32,
    /// Wanted least sound left after a callback; grows after gaps.
    spare: AtomicUsize,
    /// Least sound left after a callback since last read.
    low: AtomicUsize,
    gaps: AtomicU64,
}

impl Default for Lane {
    fn default() -> Self {
        Self {
            queue: ArrayQueue::new(QUEUE),
            wanted: AtomicBool::new(false),
            sounding: AtomicBool::new(false),
            level: AtomicU32::new(1f32.to_bits()),
            spare: AtomicUsize::new(SPARE),
            low: AtomicUsize::new(usize::MAX),
            gaps: AtomicU64::new(0),
        }
    }
}

impl Lane {
    /// Lets the lane be heard, or fades it out.
    pub fn sound(&self, on: bool) {
        self.wanted.store(on, Relaxed);
        if !on {
            self.sounding.store(false, Relaxed);
        }
    }

    /// Never makes the sound louder than it was captured.
    pub fn set_level(&self, level: f32) {
        let level = if level.is_nan() {
            0.0
        } else {
            level.clamp(0.0, 1.0)
        };
        self.level.store(level.to_bits(), Relaxed);
    }

    /// Frames between the capture and the output buffer.
    pub fn waiting(&self) -> usize {
        self.queue.len() + SINC / 2
    }
}

/// The callback's side of a lane. Allocates nothing.
#[derive(Default)]
pub struct Reader {
    running: bool,
    /// Frames to take in this callback.
    left: usize,
    /// Position in the fade at the start, 0 to `RAMP`.
    up: usize,
    /// Length of the fade out at the end, or 0 to go on.
    down: usize,
    /// Follows the lane's level without a jump.
    level: f32,
    target: f32,
}

impl Reader {
    /// Plans one callback of `frames`. True if there was too little sound.
    pub fn begin(&mut self, lane: &Lane, playing: bool, frames: usize) -> bool {
        let wanted = playing && lane.sounding.load(Relaxed);
        if !self.running && !wanted {
            self.left = 0;
            return false;
        }
        let waiting = lane.queue.len();
        self.target = f32::from_bits(lane.level.load(Relaxed));
        if !self.running {
            if waiting < START.max(frames + lane.spare.load(Relaxed)) {
                self.left = 0;
                return false;
            }
            self.running = true;
            self.up = 0;
            self.level = self.target;
        }
        let dry = waiting < frames + TAIL;
        self.left = if wanted {
            frames.min(waiting)
        } else {
            frames.min(waiting).min(RAMP)
        };
        self.running = wanted && !dry;
        self.down = if self.running { 0 } else { self.left.min(RAMP) };
        if dry && wanted {
            let spare = lane.spare.load(Relaxed);
            lane.spare
                .store((spare + SPARE_STEP).min(SPARE_MAX), Relaxed);
            lane.gaps.fetch_add(1, Relaxed);
        }
        dry && wanted
    }

    /// The next frame, faded.
    #[inline]
    pub fn next(&mut self, lane: &Lane) -> [f32; 2] {
        if self.left == 0 {
            return [0.0; 2];
        }
        self.left -= 1;
        self.up = (self.up + 1).min(RAMP);
        let mut gain = self.up as f32 / RAMP as f32;
        if self.left < self.down {
            gain *= self.left as f32 / self.down as f32;
        }
        let step = 1.0 / RAMP as f32;
        self.level += (self.target - self.level).clamp(-step, step);
        gain *= self.level;
        let [l, r] = lane.queue.pop().unwrap_or_default();
        [l * gain, r * gain]
    }

    pub fn end(&self, lane: &Lane) {
        if self.running {
            lane.low.fetch_min(lane.queue.len(), Relaxed);
        }
    }
}

/// The capture thread's side of a lane.
pub struct Tap {
    sinc: SincFixedIn<f32>,
    input: [Vec<f32>; 2],
    output: [Vec<f32>; 2],
    sounding: bool,
    since: usize,
    /// Position in the fade around dropped sound: `RAMP` is full level.
    level: usize,
    drop: usize,
}

impl Tap {
    pub fn new(lane: &Lane) -> Result<Self, String> {
        lane.sound(false);
        lane.set_level(1.0);
        lane.spare.store(SPARE, Relaxed);
        let window = WindowFunction::Hann2;
        let sinc = SincFixedIn::new(
            1.0,
            1.01,
            SincInterpolationParameters {
                sinc_len: SINC,
                f_cutoff: rubato::calculate_cutoff(SINC, window),
                oversampling_factor: 256,
                interpolation: SincInterpolationType::Linear,
                window,
            },
            CHUNK,
            2,
        )
        .map_err(|e| e.to_string())?;
        let most = sinc.output_frames_max();
        Ok(Self {
            sinc,
            input: [Vec::with_capacity(CHUNK), Vec::with_capacity(CHUNK)],
            output: [vec![0.0; most], vec![0.0; most]],
            sounding: false,
            since: 0,
            level: RAMP,
            drop: 0,
        })
    }

    /// Takes interleaved stereo at 48 kHz; returns its largest sample.
    pub fn push(&mut self, lane: &Lane, samples: &[f32]) -> f32 {
        self.sounding = lane.wanted.load(Relaxed);
        if self.sounding && !lane.sounding.load(Relaxed) {
            // What waits here is from before the last stop.
            while lane.queue.pop().is_some() {}
            self.sinc.reset();
            self.input.iter_mut().for_each(Vec::clear);
            lane.low.store(usize::MAX, Relaxed);
            (self.since, self.level, self.drop) = (0, RAMP, 0);
            lane.sounding.store(true, Relaxed);
        }
        let mut peak = 0.0f32;
        for frame in samples.chunks_exact(2) {
            for (channel, &v) in self.input.iter_mut().zip(frame) {
                let v = if v.is_finite() { v } else { 0.0 };
                peak = peak.max(v.abs());
                channel.push(v);
            }
            if self.input[0].len() == CHUNK {
                self.convert(lane);
            }
        }
        peak
    }

    fn convert(&mut self, lane: &Lane) {
        let made = self
            .sinc
            .process_into_buffer(&self.input, &mut self.output, None)
            .map_or(0, |(_, made)| made);
        self.input.iter_mut().for_each(Vec::clear);
        if !self.sounding {
            return;
        }
        for i in 0..made {
            if self.drop > 0 {
                if self.level == 0 {
                    self.drop -= 1;
                    continue;
                }
                self.level -= 1;
            } else {
                self.level = (self.level + 1).min(RAMP);
            }
            let gain = self.level as f32 / RAMP as f32;
            // A full queue means that the output stands still.
            let _ = lane
                .queue
                .push([self.output[0][i] * gain, self.output[1][i] * gain]);
        }
        self.since += CHUNK;
        if self.since >= WINDOW {
            self.since = 0;
            self.steer(lane);
        }
    }

    fn steer(&mut self, lane: &Lane) {
        let low = lane.low.swap(usize::MAX, Relaxed);
        if low == usize::MAX {
            return;
        }
        let spare = lane.spare.load(Relaxed);
        if low > spare + EXCESS {
            self.drop = low - spare;
        }
        // Aims to be right in four seconds.
        let over = (low as f64 - spare as f64) / (4.0 * 48_000.0);
        let _ = self
            .sinc
            .set_resample_ratio(1.0 - over.clamp(-BEND, BEND), true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    fn tone(at: usize, rate: f64) -> f32 {
        (0.5 * (TAU * 997.0 * at as f64 / rate).sin()) as f32
    }

    /// Runs a capture that arrives in `burst`s and whose clock is `skew` fast,
    /// against callbacks of 192 frames. Returns the output and, for each
    /// callback, how much sound was waiting after it.
    struct Run {
        lane: Lane,
        out: Vec<f32>,
        left: Vec<usize>,
        gaps: usize,
    }

    fn run(seconds: usize, burst: usize, skew: f64, stall: Option<usize>) -> Run {
        let lane = Lane::default();
        let mut tap = Tap::new(&lane).unwrap();
        let mut reader = Reader::default();
        lane.sound(true);
        let (mut sent, mut out, mut left, mut gaps) = (0, Vec::new(), Vec::new(), 0);
        for callback in 0..seconds * 250 {
            let now = (callback * 192) as f64 * (1.0 + skew);
            let stalled = stall.is_some_and(|s| (s..s + 25).contains(&callback));
            while !stalled && sent + burst <= now as usize {
                let block: Vec<f32> = (sent..sent + burst)
                    .flat_map(|i| [tone(i, 48_000.0); 2])
                    .collect();
                for part in block.chunks(480) {
                    tap.push(&lane, part);
                }
                sent += burst;
            }
            gaps += usize::from(reader.begin(&lane, true, 192));
            for _ in 0..192 {
                out.push(reader.next(&lane)[0]);
            }
            reader.end(&lane);
            left.push(lane.queue.len());
        }
        Run {
            lane,
            out,
            left,
            gaps,
        }
    }

    fn largest_step(x: &[f32]) -> f32 {
        x.windows(2).fold(0.0, |m, w| m.max((w[1] - w[0]).abs()))
    }

    /// Level of what is left of `x` after its best-fitting 997 Hz tone, in dB
    /// below the tone, over a stretch short enough for the rate not to matter.
    fn residue(x: &[f32]) -> f64 {
        let (mut best, w0) = (f64::MAX, TAU * 997.0 / 48_000.0);
        for bend in -200..=200 {
            let w = w0 * (1.0 + f64::from(bend) * 2e-5);
            let (mut a, mut b, mut aa, mut bb, mut ab) = (0.0, 0.0, 0.0, 0.0, 0.0);
            for (i, &v) in x.iter().enumerate() {
                let (s, c) = (w * i as f64).sin_cos();
                a += f64::from(v) * s;
                b += f64::from(v) * c;
                aa += s * s;
                bb += c * c;
                ab += s * c;
            }
            let det = aa * bb - ab * ab;
            let (p, q) = ((a * bb - b * ab) / det, (b * aa - a * ab) / det);
            let rest: f64 = x
                .iter()
                .enumerate()
                .map(|(i, &v)| {
                    let (s, c) = (w * i as f64).sin_cos();
                    (f64::from(v) - p * s - q * c).powi(2)
                })
                .sum();
            let tone = (p * p + q * q) / 2.0 * x.len() as f64;
            best = best.min(10.0 * (rest / tone).log10());
        }
        best
    }

    #[test]
    fn clocks_that_differ_stay_together_without_gaps() {
        for skew in [-2e-4, 0.0, 2e-4] {
            for burst in [240, 960, 1024] {
                let r = run(60, burst, skew, None);
                assert_eq!(r.gaps, 0, "skew {skew} burst {burst}");
                // After half a minute the least left is near the target.
                let low = *r.left[30 * 250..].iter().min().unwrap();
                assert!((40..400).contains(&low), "skew {skew} burst {burst}: {low}");
                assert!(largest_step(&r.out) < 0.07, "skew {skew} burst {burst}");
                let late = residue(&r.out[r.out.len() - 1024..]);
                assert!(late < -60.0, "skew {skew} burst {burst}: {late} dB");
            }
        }
    }

    #[test]
    fn a_stall_fades_and_then_waits_longer() {
        // 100 ms without capture, which then arrives all at once.
        let r = run(40, 960, 0.0, Some(2500));
        assert_eq!(r.gaps, 1);
        assert_eq!(r.lane.spare.load(Relaxed), SPARE + SPARE_STEP);
        // The tone itself moves 0.065; the shortest fade adds 0.01.
        assert!(largest_step(&r.out) < 0.08, "{}", largest_step(&r.out));
        let low = *r.left[30 * 250..].iter().min().unwrap();
        assert!(low < 800, "{low}");
    }

    #[test]
    fn full_level_and_no_more() {
        let r = run(10, 960, 0.0, None);
        let peak = r.out.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!((0.499..0.501).contains(&peak), "{peak}");
    }

    #[test]
    fn a_lane_that_may_not_sound_is_silent_but_listens() {
        let lane = Lane::default();
        let mut tap = Tap::new(&lane).unwrap();
        let mut reader = Reader::default();
        assert_eq!(tap.push(&lane, &[0.0; 9600]), 0.0);
        assert_eq!(tap.push(&lane, &[0.0, -0.25, f32::NAN, 0.0]), 0.25);
        for _ in 0..50 {
            assert!(!reader.begin(&lane, true, 192));
            assert_eq!(reader.next(&lane), [0.0; 2]);
        }
    }

    #[test]
    fn stopping_fades_and_old_sound_does_not_return() {
        let lane = Lane::default();
        let mut tap = Tap::new(&lane).unwrap();
        let mut reader = Reader::default();
        lane.sound(true);
        tap.push(&lane, &[0.5; 2 * 4800]);
        let mut out = Vec::new();
        let mut callback = |lane: &Lane| {
            reader.begin(lane, true, 192);
            for _ in 0..192 {
                out.push(reader.next(lane)[0]);
            }
            reader.end(lane);
        };
        (0..10).for_each(|_| callback(&lane));
        lane.sound(false);
        (0..10).for_each(|_| callback(&lane));
        // Silence is captured from here on; nothing of the 0.5 is left.
        lane.sound(true);
        for _ in 0..40 {
            callback(&lane);
            tap.push(&lane, &[0.0; 384]);
        }
        assert!(largest_step(&out[..]) < 0.01);
        assert!(out[1920 - 192..1920].iter().all(|v| (v - 0.5).abs() < 0.01));
        assert!(out[1920 + 192..].iter().all(|v| v.abs() < 0.001));
    }

    #[test]
    fn follows_the_volume_of_the_other_app_and_never_amplifies() {
        let lane = Lane::default();
        let mut tap = Tap::new(&lane).unwrap();
        let mut reader = Reader::default();
        lane.sound(true);
        tap.push(&lane, &[0.5; 2 * 12_000]);
        let mut out = Vec::new();
        for level in [0.5, 1.0, 4.0, f32::NAN, 0.25] {
            lane.set_level(level);
            for _ in 0..10 {
                reader.begin(&lane, true, 192);
                out.extend((0..192).map(|_| reader.next(&lane)[0]));
                reader.end(&lane);
            }
        }
        for (i, want) in [0.25, 0.5, 0.5, 0.0, 0.125].into_iter().enumerate() {
            let got = out[1920 * (i + 1) - 1];
            assert!((got - want).abs() < 0.002, "{i}: {got}");
        }
        assert!(largest_step(&out) < 0.01, "{}", largest_step(&out));
        assert!(out.iter().all(|v| *v < 0.51));
    }

    #[test]
    fn high_notes_pass_at_full_level() {
        let lane = Lane::default();
        let mut tap = Tap::new(&lane).unwrap();
        lane.sound(true);
        for hz in [100.0, 10_000.0, 18_000.0, 20_000.0] {
            let block: Vec<f32> = (0..12_800)
                .flat_map(|i| [(0.5 * (TAU * hz * i as f64 / 48_000.0).sin()) as f32; 2])
                .collect();
            tap.push(&lane, &block);
            let got: Vec<f32> = std::iter::from_fn(|| lane.queue.pop())
                .map(|f| f[0])
                .collect();
            let part = &got[2000..12_000];
            let rms = (part.iter().map(|v| v * v).sum::<f32>() / part.len() as f32).sqrt();
            let db = 20.0 * (rms / (0.5 / 2f32.sqrt())).log10();
            assert!(db.abs() < 0.2, "{hz} Hz: {db} dB");
        }
    }
}
