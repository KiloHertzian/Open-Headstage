//! Look-ahead peak limiter: a safety net for the rare sample above [`CEILING`].
//!
//! The gain is shared by both ears. Each frame asks for the gain that brings it
//! to the ceiling. The lowest request of the last look-ahead plus hold frames is
//! taken, released slowly upwards, then averaged twice over the look-ahead, so
//! the gain glides down and has arrived when the delayed peak comes out.

use std::collections::VecDeque;

/// Highest absolute sample value the limiter lets out: -1 dBFS.
pub const CEILING: f32 = 0.891_250_9;

/// Level of the loudest volume setting, in decibels: room for the peaks that
/// a room adds to loud music.
pub const HEADROOM_DB: f64 = -7.0;

const LOOK_AHEAD_S: f64 = 0.0015;
/// Half a period at 20 Hz, so the gain stays still between peaks of steady bass.
const HOLD_S: f64 = 0.025;
/// Release time constant.
const RELEASE_S: f64 = 0.1;
/// The release aims this far past unity, so that it gets there in finite time.
const RELEASE_OVERSHOOT: f64 = 0.01;
/// Unity gain in the integer averages, which therefore never drift.
const UNITY: u64 = 1 << 40;

/// Moving average of the latest gains.
struct Average {
    values: Box<[u64]>,
    at: usize,
    sum: u64,
}

impl Average {
    fn new(len: usize) -> Self {
        Self {
            values: vec![UNITY; len].into_boxed_slice(),
            at: 0,
            sum: len as u64 * UNITY,
        }
    }

    fn push(&mut self, value: u64) -> u64 {
        self.sum = self.sum - self.values[self.at] + value;
        self.values[self.at] = value;
        self.at = (self.at + 1) % self.values.len();
        self.sum / self.values.len() as u64
    }

    fn reset(&mut self) {
        self.values.fill(UNITY);
        self.at = 0;
        self.sum = self.values.len() as u64 * UNITY;
    }
}

/// Stereo look-ahead limiter.
///
/// Holds every sample at or below [`CEILING`]. While no peak is being handled,
/// the output is the input, bit for bit, [`Limiter::latency`] samples later.
///
/// Only [`Limiter::new`] allocates. Dropping it frees memory, so drop it off
/// the audio thread.
pub struct Limiter {
    delay: Box<[[f32; 2]]>,
    delay_at: usize,
    /// `(frame, gain)` requests that can still become the minimum, gains rising.
    minima: VecDeque<(u64, f64)>,
    /// Frames over which the minimum is taken.
    window: usize,
    frame: u64,
    released: f64,
    /// Share of the remaining way covered by the release each sample.
    release: f64,
    smooth: [Average; 2],
}

impl Limiter {
    /// Allocates everything for audio at `sample_rate` hertz.
    pub fn new(sample_rate: u32) -> Self {
        let rate = f64::from(sample_rate.max(1));
        let ahead = ((rate * LOOK_AHEAD_S).round() as usize).max(1);
        let window = ahead + (rate * HOLD_S).round() as usize + 1;
        Self {
            delay: vec![[0.0; 2]; ahead].into_boxed_slice(),
            delay_at: 0,
            minima: VecDeque::with_capacity(window),
            window,
            frame: 0,
            released: 1.0,
            release: -(-1.0 / (rate * RELEASE_S)).exp_m1(),
            // Together they span exactly `ahead + 1` frames.
            smooth: [
                Average::new(ahead / 2 + 1),
                Average::new(ahead - ahead / 2 + 1),
            ],
        }
    }

    /// Samples of delay the limiter adds: the look-ahead of 1.5 ms.
    pub fn latency(&self) -> usize {
        self.delay.len()
    }

    /// Forgets all sound heard so far.
    pub fn reset(&mut self) {
        self.delay.fill([0.0; 2]);
        self.delay_at = 0;
        self.minima.clear();
        self.frame = 0;
        self.released = 1.0;
        for average in &mut self.smooth {
            average.reset();
        }
    }

    /// Limits any number of frames in place and returns how many of the frames
    /// written had their gain reduced.
    ///
    /// NaN and infinite samples are treated as silence. If the two slices differ
    /// in length, only the frames present in both are processed.
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) -> u64 {
        let mut reduced = 0;
        for (left, right) in left.iter_mut().zip(right) {
            let (frame, gain) = self.step([*left, *right]);
            if gain == UNITY {
                [*left, *right] = frame;
            } else {
                let gain = gain as f64 / UNITY as f64;
                // The clamp only catches rounding.
                [*left, *right] =
                    frame.map(|x| ((f64::from(x) * gain) as f32).clamp(-CEILING, CEILING));
                reduced += 1;
            }
        }
        reduced
    }

    /// Takes one frame in; gives the delayed frame and the gain to apply to it.
    fn step(&mut self, input: [f32; 2]) -> ([f32; 2], u64) {
        let input = input.map(|x| if x.is_finite() { x } else { 0.0 });
        let peak = input[0].abs().max(input[1].abs());
        let needed = if peak > CEILING {
            f64::from(CEILING) / f64::from(peak)
        } else {
            1.0
        };

        // Sliding minimum. At most `window` entries, so it never grows.
        let expired = |&(at, _): &(u64, f64)| at + self.window as u64 <= self.frame;
        if self.minima.front().is_some_and(expired) {
            self.minima.pop_front();
        }
        while self.minima.back().is_some_and(|&(_, g)| g >= needed) {
            self.minima.pop_back();
        }
        self.minima.push_back((self.frame, needed));
        self.frame += 1;
        let lowest = self.minima.front().map_or(needed, |&(_, g)| g);

        let rising = self.released + (1.0 + RELEASE_OVERSHOOT - self.released) * self.release;
        self.released = rising.min(lowest);
        let once = self.smooth[0].push((self.released * UNITY as f64) as u64);
        let gain = self.smooth[1].push(once);

        let out = std::mem::replace(&mut self.delay[self.delay_at], input);
        self.delay_at = (self.delay_at + 1) % self.delay.len();
        (out, gain)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::rngs::StdRng;
    use rand::{Rng, SeedableRng};
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;
    use std::f64::consts::TAU;

    const RATES: [u32; 4] = [44_100, 48_000, 96_000, 192_000];

    thread_local! {
        static HEAP_CALLS: Cell<usize> = const { Cell::new(0) };
    }

    /// Counts this thread's calls to the allocator.
    struct Counting;

    // SAFETY: every call goes straight to the system allocator.
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            HEAP_CALLS.set(HEAP_CALLS.get() + 1);
            unsafe { System.alloc(layout) }
        }

        unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
            HEAP_CALLS.set(HEAP_CALLS.get() + 1);
            unsafe { System.dealloc(pointer, layout) }
        }
    }

    #[global_allocator]
    static ALLOCATOR: Counting = Counting;

    #[test]
    fn process_and_reset_never_touch_the_allocator() {
        for rate in RATES {
            let mut limiter = Limiter::new(rate);
            let mut left: Vec<f32> = (0..rate)
                .map(|i| 8.0 - 6.0 * i as f32 / rate as f32)
                .collect();
            left[100] = f32::NAN;
            let mut right = noise(61, left.len(), 4.0);
            let before = HEAP_CALLS.get();
            limiter.process(&mut left, &mut right);
            limiter.reset();
            limiter.process(&mut left, &mut right);
            assert_eq!(HEAP_CALLS.get(), before);
            // The counter does count.
            drop(std::hint::black_box(Box::new(0u8)));
            assert!(HEAP_CALLS.get() > before);
        }
    }

    fn db(x: f32) -> f32 {
        10f32.powf(x / 20.0)
    }

    fn noise(seed: u64, len: usize, amplitude: f32) -> Vec<f32> {
        let mut rng = StdRng::seed_from_u64(seed);
        (0..len)
            .map(|_| rng.gen_range(-amplitude..=amplitude))
            .collect()
    }

    fn sine(rate: u32, hz: f64, amplitude: f32, len: usize) -> Vec<f32> {
        (0..len)
            .map(|i| (f64::from(amplitude) * (TAU * hz * i as f64 / f64::from(rate)).sin()) as f32)
            .collect()
    }

    fn run(limiter: &mut Limiter, left: &[f32], right: &[f32]) -> (Vec<f32>, Vec<f32>, u64) {
        let (mut l, mut r) = (left.to_vec(), right.to_vec());
        let reduced = limiter.process(&mut l, &mut r);
        (l, r, reduced)
    }

    fn bits(x: &[f32]) -> Vec<u32> {
        x.iter().map(|v| v.to_bits()).collect()
    }

    fn assert_delayed(input: &[f32], output: &[f32], delay: usize, from: usize) {
        for i in from.max(delay)..output.len() {
            assert_eq!(
                output[i].to_bits(),
                input[i - delay].to_bits(),
                "sample {i}"
            );
        }
    }

    #[test]
    fn latency_is_one_and_a_half_milliseconds() {
        for (rate, want) in RATES.into_iter().zip([66, 72, 144, 288]) {
            assert_eq!(Limiter::new(rate).latency(), want);
        }
    }

    #[test]
    fn below_the_ceiling_the_output_is_the_delayed_input() {
        for rate in RATES {
            let mut left = noise(1, 50_000, CEILING);
            let right = noise(2, 50_000, CEILING);
            left[10..16].copy_from_slice(&[CEILING, -CEILING, -0.0, 0.0, 1e-42, -1e-42]);
            let mut limiter = Limiter::new(rate);
            let delay = limiter.latency();
            let (l, r, reduced) = run(&mut limiter, &left, &right);
            assert_eq!(reduced, 0);
            assert_delayed(&left, &l, delay, 0);
            assert_delayed(&right, &r, delay, 0);
            assert!(l[..delay].iter().chain(&r[..delay]).all(|&v| v == 0.0));
        }
    }

    #[test]
    fn exact_again_once_the_release_has_ended() {
        for rate in RATES {
            for over in [0.1, 3.0, 25.0] {
                let at = 1000;
                let mut input = sine(rate, 997.0, 0.5, rate as usize * 2);
                input[at] = CEILING * db(over);
                let mut limiter = Limiter::new(rate);
                let delay = limiter.latency();
                let (out, _, reduced) = run(&mut limiter, &input, &input);
                let ms = reduced as f64 * 1000.0 / f64::from(rate);
                println!("{rate} Hz, +{over} dB spike: gain below unity for {ms:.1} ms");
                assert!(ms < 600.0);
                // One unbroken stretch: exact before it and after it.
                assert_delayed(&input, &out[..at], delay, 0);
                assert_delayed(&input, &out, delay, at + reduced as usize + 1);
            }
        }
    }

    /// Hard material for the ceiling: noise, squares, lone spikes and steps.
    fn hostile(rate: u32) -> Vec<(&'static str, Vec<f32>, Vec<f32>)> {
        let len = rate as usize / 2;
        let square = |period: usize, amplitude: f32| -> Vec<f32> {
            (0..len)
                .map(|i| {
                    if i / period % 2 == 0 {
                        amplitude
                    } else {
                        -amplitude
                    }
                })
                .collect()
        };
        let mut spikes = sine(rate, 440.0, 0.8, len);
        let mut rng = StdRng::seed_from_u64(7);
        for i in (500..len).step_by(911) {
            spikes[i] = if rng.gen_bool(0.5) { 1.0 } else { -1.0 } * db(24.0);
        }
        spikes[len - 2000] = f32::MAX;
        spikes[len - 1999] = -f32::MAX;
        let steps: Vec<f32> = (0..len)
            .map(|i| [0.1, 2.0, -0.5, -9.0, 0.9, 1.0, 0.0, 15.8][i / 1777 % 8])
            .collect();
        let mut growing = noise(8, len, 1.0);
        for (i, v) in growing.iter_mut().enumerate() {
            *v *= i as f32 / len as f32 * 6.0;
        }
        vec![
            ("noise", noise(3, len, 8.0), noise(4, len, 8.0)),
            ("loud noise", noise(5, len, 1.2), noise(6, len, 1.2)),
            ("square 1", square(1, 4.0), square(3, 2.0)),
            ("square 400", square(400, 1.0), square(77, db(24.0))),
            ("spikes", spikes, sine(rate, 80.0, 1.5, len)),
            ("steps", steps.clone(), steps),
            ("growing", growing.clone(), growing),
        ]
    }

    #[test]
    fn output_never_passes_the_ceiling() {
        for rate in RATES {
            for (name, left, right) in hostile(rate) {
                let (l, r, reduced) = run(&mut Limiter::new(rate), &left, &right);
                let top = l.iter().chain(&r).fold(0f32, |a, v| a.max(v.abs()));
                assert!(top <= CEILING, "{name} at {rate}: {top}");
                assert!(reduced > 0, "{name} at {rate}");

                // The gain alone must do it, without help from the clamp.
                let mut limiter = Limiter::new(rate);
                let mut worst: f64 = 0.0;
                for (&a, &b) in left.iter().zip(&right) {
                    let ([x, y], gain) = limiter.step([a, b]);
                    let peak = f64::from(x.abs().max(y.abs()));
                    worst = worst.max(peak * gain as f64 / UNITY as f64);
                }
                assert!(
                    worst <= f64::from(CEILING) * (1.0 + 1e-12),
                    "{name} at {rate}: {worst}"
                );
                println!("{rate} Hz {name}: peak out {top}, before clamp {worst:.9}");
            }
        }
    }

    #[test]
    fn gain_is_down_in_time_and_moves_without_steps() {
        for rate in RATES {
            let mut limiter = Limiter::new(rate);
            let delay = limiter.latency();
            let at = 2000;
            let mut left = vec![0.5; rate as usize];
            let right = left.clone();
            left[at] = db(24.0);
            let (l, r, _) = run(&mut limiter, &left, &right);
            // The right ear carries a constant, so it reads out the gain.
            let gain: Vec<f32> = r.iter().map(|v| v / 0.5).collect();
            let peak = at + delay;
            let needed = CEILING / db(24.0);
            assert!((l[peak] - CEILING).abs() < 1e-6, "{}", l[peak]);
            assert!((gain[peak] - needed).abs() < 1e-6);
            assert!(gain[at - 1 + delay / 8] > 0.95);
            assert!(gain[at..=peak].windows(2).all(|w| w[1] <= w[0]));
            assert!(gain[peak..].windows(2).all(|w| w[1] >= w[0]));
            assert_eq!(gain[at - 1], 1.0);
            let step = gain[delay..]
                .windows(2)
                .fold(0f32, |a, w| a.max((w[1] - w[0]).abs()));
            // Two equal averages give an S curve at most twice as steep as a ramp.
            let limit = 2.1 * (1.0 - needed) / delay as f32;
            println!("{rate} Hz: largest gain change per sample {step:.6} (limit {limit:.6})");
            assert!(step <= limit);
        }
    }

    #[test]
    fn both_ears_share_one_gain() {
        for rate in RATES {
            let left = noise(11, 30_000, 3.0);
            let right = noise(12, 30_000, 0.3);
            let mut limiter = Limiter::new(rate);
            let delay = limiter.latency();
            let (l, r, reduced) = run(&mut limiter, &left, &right);
            assert!(reduced > 20_000);
            for i in delay..l.len() {
                let (x, y) = (left[i - delay], right[i - delay]);
                if x.abs() > 1e-3 && y.abs() > 1e-3 {
                    assert!((l[i] / x - r[i] / y).abs() < 1e-6, "{rate}: sample {i}");
                }
            }
        }
    }

    #[test]
    fn block_size_does_not_matter() {
        for rate in RATES {
            let mut left = noise(21, 100_000, 0.8);
            let mut right = noise(22, 100_000, 0.8);
            for i in (100..100_000).step_by(17_003) {
                left[i] = 5.0;
                right[i + 40] = f32::NAN;
            }
            let (l, r, reduced) = run(&mut Limiter::new(rate), &left, &right);
            for largest in [1, 7, 128, 4096] {
                let mut rng = StdRng::seed_from_u64(largest as u64);
                let mut limiter = Limiter::new(rate);
                let (mut a, mut b) = (left.clone(), right.clone());
                let (mut at, mut count) = (0, 0);
                while at < a.len() {
                    let n = rng.gen_range(0..=largest).min(a.len() - at);
                    count += limiter.process(&mut a[at..at + n], &mut b[at..at + n]);
                    at += n;
                }
                assert_eq!(bits(&a), bits(&l));
                assert_eq!(bits(&b), bits(&r));
                assert_eq!(count, reduced);
            }
        }
    }

    #[test]
    fn empty_and_uneven_blocks_are_harmless() {
        let mut limiter = Limiter::new(48_000);
        assert_eq!(limiter.process(&mut [], &mut []), 0);
        let (mut l, mut r) = ([0.5; 4], [0.5; 2]);
        assert_eq!(limiter.process(&mut l, &mut r), 0);
        assert_eq!(l[2..], [0.5, 0.5]);
        for rate in [0, 1, 8000] {
            let (mut l, mut r) = ([2.0; 512], [-2.0; 512]);
            Limiter::new(rate).process(&mut l, &mut r);
            assert!(l.iter().chain(&r).all(|v| v.abs() <= CEILING));
        }
    }

    /// Distortion and noise relative to a sine of `hz`, over a whole second.
    fn distortion(rate: u32, hz: f64, signal: &[f32]) -> f64 {
        let n = rate as usize;
        let tail = &signal[signal.len() - n..];
        let phase = |i: usize| TAU * hz * i as f64 / f64::from(rate);
        let (mut s, mut c) = (0.0, 0.0);
        for (i, &v) in tail.iter().enumerate() {
            s += f64::from(v) * phase(i).sin();
            c += f64::from(v) * phase(i).cos();
        }
        let (s, c) = (2.0 * s / n as f64, 2.0 * c / n as f64);
        let residual: f64 = tail
            .iter()
            .enumerate()
            .map(|(i, &v)| (f64::from(v) - s * phase(i).sin() - c * phase(i).cos()).powi(2))
            .sum();
        (residual / n as f64).sqrt() / ((s * s + c * c) / 2.0).sqrt()
    }

    #[test]
    fn steady_bass_is_not_distorted() {
        for rate in RATES {
            for hz in [20.0, 30.0, 57.0, 60.0, 100.0] {
                let input = sine(rate, hz, CEILING * db(3.0), rate as usize * 3);
                let (out, _, _) = run(&mut Limiter::new(rate), &input, &input);
                let thd = distortion(rate, hz, &out);
                println!("{rate} Hz, {hz} Hz sine +3 dB: THD+N {:.5} %", thd * 100.0);
                assert!(thd < 0.005, "{rate}, {hz}: {thd}");
                let top = out[out.len() - rate as usize..]
                    .iter()
                    .fold(0f32, |a, v| a.max(v.abs()));
                assert!(top > CEILING * 0.999, "turned down too far: {top}");
            }
        }
    }

    #[test]
    fn release_takes_about_a_tenth_of_a_second() {
        for rate in RATES {
            let mut limiter = Limiter::new(rate);
            let mut input = vec![0.25; rate as usize];
            input[1000] = CEILING * db(6.0);
            let (_, r, _) = run(&mut limiter, &input, &input);
            let low = db(-6.0);
            // Count from the frame after the peak itself.
            let halfway = 1 + r[1001 + limiter.latency()..]
                .iter()
                .position(|v| v / 0.25 > low + (1.0 - low) * 0.632)
                .unwrap();
            let ms = halfway as f64 * 1000.0 / f64::from(rate);
            println!("{rate} Hz: 63 % recovered {ms:.1} ms after the peak (hold included)");
            assert!((100.0..150.0).contains(&ms));
        }
    }

    #[test]
    fn bad_samples_do_not_spread() {
        for rate in RATES {
            let mut left = noise(31, rate as usize, 0.7);
            let right = noise(32, rate as usize, 0.7);
            let mut silenced = left.clone();
            for (i, bad) in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY]
                .into_iter()
                .enumerate()
            {
                left[500 + i] = bad;
                silenced[500 + i] = 0.0;
            }
            let mut limiter = Limiter::new(rate);
            let delay = limiter.latency();
            let (l, r, reduced) = run(&mut limiter, &left, &right);
            assert_eq!(reduced, 0);
            assert!(l.iter().chain(&r).all(|v| v.is_finite()));
            assert_delayed(&silenced, &l, delay, 0);
            assert_delayed(&right, &r, delay, 0);

            let mut all_bad = vec![f32::NAN; 1000];
            let mut other = vec![f32::INFINITY; 1000];
            limiter.process(&mut all_bad, &mut other);
            assert!(all_bad.iter().chain(&other).all(|v| v.is_finite()));
            let (l, _, _) = run(&mut limiter, &silenced, &right);
            assert_delayed(&silenced, &l, delay, delay);
        }
    }

    #[test]
    fn reset_is_like_new() {
        for rate in RATES {
            let loud = noise(41, 10_000, 9.0);
            let next = noise(42, 20_000, 1.1);
            let mut used = Limiter::new(rate);
            run(&mut used, &loud, &loud);
            used.reset();
            let a = run(&mut used, &next, &next);
            let b = run(&mut Limiter::new(rate), &next, &next);
            assert_eq!(bits(&a.0), bits(&b.0));
            assert_eq!(bits(&a.1), bits(&b.1));
            assert_eq!(a.2, b.2);
        }
    }

    /// A slowly fading loud signal keeps the most entries in the minimum queue.
    #[test]
    fn the_queue_never_grows() {
        for rate in RATES {
            let mut limiter = Limiter::new(rate);
            let capacity = limiter.minima.capacity();
            let mut longest = 0;
            for i in 0..rate {
                let v = 8.0 - 6.0 * i as f32 / rate as f32;
                limiter.step([v, v]);
                longest = longest.max(limiter.minima.len());
            }
            assert_eq!(longest, limiter.window);
            assert_eq!(limiter.minima.capacity(), capacity);
        }
    }

    /// `cargo test --release -p headstage-core limiter_cost -- --ignored --nocapture`
    #[test]
    #[ignore = "timing, for release builds"]
    fn limiter_cost() {
        for rate in RATES {
            let len = rate as usize * 20;
            let fading: Vec<f32> = (0..len)
                .map(|i| 8.0 - 6.0 * (i % rate as usize) as f32 / rate as f32)
                .collect();
            for (name, input) in [
                ("quiet", noise(51, len, 0.5)),
                ("loud noise", noise(52, len, 4.0)),
                ("longest queue", fading),
            ] {
                let mut limiter = Limiter::new(rate);
                let (mut l, mut r) = (input.clone(), input);
                let start = std::time::Instant::now();
                for (l, r) in l.chunks_mut(256).zip(r.chunks_mut(256)) {
                    std::hint::black_box(limiter.process(l, r));
                }
                let ms = start.elapsed().as_secs_f64() * 1000.0 / 20.0;
                std::hint::black_box((l, r));
                println!("{rate} Hz {name}: {ms:.3} ms per second of audio");
            }
        }
    }
}
