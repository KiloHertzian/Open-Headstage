//! Zero-delay binaural convolution engine.
//!
//! An `N`-input (speakers), 2-output (ears) matrix convolver with non-uniform
//! partitions. Stereo is `N = 2`, the default.
//!
//!
//! | taps | method | when computed |
//! |---|---|---|
//! | 0..128 | direct FIR | per sample |
//! | 128..2048 | 128-sample partitions | when an input block completes |
//! | 2048..16384 | 1024-sample partitions | spread over the next 1024 samples |
//! | 16384.. | 8192-sample partitions | spread over the next 8192 samples |
//!
//! Input spectra are computed once and shared by both ears and, during a swap,
//! by the old and new filters.
//!
//! [`TurnRenderer`] is the same engine for a listener whose head is tracked: the
//! first two rows of the table follow the head.
//!
//! [`Limiter`] is a separate safety net for after the renderer and its gain: it
//! keeps peaks under [`CEILING`] and adds 1.5 ms of delay.

mod filter;
mod kernel;
mod level;
mod limiter;
pub mod truepeak;
mod turn;

pub use filter::{FilterError, FilterSet, Irs, MAX_TAPS};
pub use limiter::{CEILING, HEADROOM_DB, Limiter};
pub use truepeak::{TRUE_PEAK_CLIP, TruePeakMeter, linear_to_db};
pub use turn::{DIRECTIONS, MAX_TURN_TAPS, TurnError, TurnRenderer, TurnSet};

use filter::HEAD;
use kernel::Simd;
use level::{Level, zeroed};
use realfft::RealFftPlanner;
use std::ops::Range;

/// Input kept in the time domain: more than three of the largest partitions, so
/// a transform may run late within its job.
const RING: usize = 4 * 8192;

/// Where a filter swap stands.
#[derive(Clone, Copy, PartialEq)]
enum Swap {
    Idle,
    /// The incoming set's long tail is still being computed.
    Preparing,
    /// Crossfading; holds the samples faded so far.
    Fading(usize),
}

/// Renders `N` speaker signals (two by default) to two ears, with no added delay.
///
/// Only [`Renderer::new`] allocates. Dropping it frees memory, so drop it off
/// the audio thread.
pub struct Renderer<const N: usize = 2> {
    simd: Simd,
    sets: [Option<Box<FilterSet<N>>>; 2],
    active: usize,
    retired: Option<Box<FilterSet<N>>>,
    swap: Swap,
    fade_samples: usize,
    levels: [Level<N>; 3],
    /// Per input: the previous 128 samples, then the block being filled.
    history: [[f32; 2 * HEAD]; N],
    /// Samples in the block being filled.
    pos: usize,
    /// Per input: completed blocks.
    ring: [Vec<f32>; N],
    ring_pos: usize,
}

impl Renderer {
    /// Stereo: [`Renderer::render_speakers`] with the left and right speakers.
    ///
    /// # Panics
    ///
    /// If the four slices differ in length.
    pub fn process(&mut self, in_l: &[f32], in_r: &[f32], out_l: &mut [f32], out_r: &mut [f32]) {
        self.render_speakers([in_l, in_r], out_l, out_r);
    }
}

impl<const N: usize> Renderer<N> {
    /// `fade_samples` is the length of the linear crossfade used by [`Renderer::swap`].
    pub fn new(filters: FilterSet<N>, fade_samples: usize) -> Self {
        let mut planner = RealFftPlanner::new();
        Self {
            simd: Simd::detect(),
            sets: [Some(Box::new(filters)), None],
            active: 0,
            retired: None,
            swap: Swap::Idle,
            fade_samples: fade_samples.max(1),
            levels: std::array::from_fn(|i| Level::new(i, &mut planner)),
            history: [[0.0; 2 * HEAD]; N],
            pos: 0,
            ring: std::array::from_fn(|_| zeroed(RING)),
            ring_pos: 0,
        }
    }

    /// Samples of delay the engine adds: none.
    pub fn latency_samples(&self) -> usize {
        0
    }

    /// Fades to a new filter set. The input already heard stays, so the new
    /// set's tail is complete.
    ///
    /// A set no longer than 128 taps starts fading at once; a longer one may
    /// take up to 16384 samples to prepare first.
    ///
    /// # Errors
    ///
    /// Hands the set back while an earlier swap is still running, or while its
    /// retired set has not been collected with [`Renderer::take_retired`].
    pub fn swap(&mut self, filters: Box<FilterSet<N>>) -> Result<(), Box<FilterSet<N>>> {
        if self.swap != Swap::Idle || self.retired.is_some() {
            return Err(filters);
        }
        let slot = 1 - self.active;
        // Empty: the previous set moved to `retired`, so nothing is freed here.
        self.sets[slot] = Some(filters);
        for level in &mut self.levels {
            level.clear_slot(slot);
        }
        self.swap = Swap::Preparing;
        self.start_fade_if_ready();
        Ok(())
    }

    /// The set replaced by the last swap, once its fade has ended. Free it off
    /// the audio thread.
    pub fn take_retired(&mut self) -> Option<Box<FilterSet<N>>> {
        self.retired.take()
    }

    /// Forgets all sound heard so far. A swap in progress completes at once.
    pub fn reset(&mut self) {
        if self.swap != Swap::Idle {
            self.finish_swap();
        }
        for level in &mut self.levels {
            level.reset();
        }
        self.history = [[0.0; 2 * HEAD]; N];
        self.pos = 0;
        for ring in &mut self.ring {
            ring.fill(0.0);
        }
        self.ring_pos = 0;
    }

    /// Renders any number of samples, including none: one input per speaker,
    /// one output per ear.
    ///
    /// # Panics
    ///
    /// If the slices differ in length.
    pub fn render_speakers(&mut self, inputs: [&[f32]; N], out_l: &mut [f32], out_r: &mut [f32]) {
        let len = out_l.len();
        assert!(
            out_r.len() == len && inputs.iter().all(|input| input.len() == len),
            "channel lengths differ"
        );
        let mut done = 0;
        while done < len {
            let n = (HEAD - self.pos).min(len - done);
            let span = done..done + n;
            self.take_input(inputs, span.clone());
            self.render(0, &mut out_l[span.clone()]);
            self.render(1, &mut out_r[span]);
            self.pos += n;
            done += n;

            if let Swap::Fading(faded) = self.swap {
                let faded = faded.saturating_add(n);
                if faded >= self.fade_samples {
                    self.finish_swap();
                } else {
                    self.swap = Swap::Fading(faded);
                }
            }
            if self.pos == HEAD {
                self.end_block();
            }
        }
    }

    /// Copies the input samples in `span`, which must fit in the block being filled.
    fn take_input(&mut self, inputs: [&[f32]; N], span: Range<usize>) {
        let at = HEAD + self.pos;
        for (history, input) in self.history.iter_mut().zip(inputs) {
            history[at..at + span.len()].copy_from_slice(&input[span.clone()]);
        }
    }

    /// Output of one ear for the `out.len()` samples starting at `pos`.
    fn render(&self, ear: usize, out: &mut [f32]) {
        self.render_slot(self.active, ear, out);
        let Swap::Fading(faded) = self.swap else {
            return;
        };
        let mut incoming = [0.0; HEAD];
        let incoming = &mut incoming[..out.len()];
        self.render_slot(1 - self.active, ear, incoming);
        for (i, (o, new)) in out.iter_mut().zip(incoming).enumerate() {
            let gain = ((faded + i + 1) as f32 / self.fade_samples as f32).min(1.0);
            *o = *o * (1.0 - gain) + *new * gain;
        }
    }

    fn render_slot(&self, slot: usize, ear: usize, out: &mut [f32]) {
        let Some(set) = &self.sets[slot] else {
            return;
        };
        out.fill(0.0);
        for (taps, history) in set.head[ear].iter().zip(&self.history) {
            self.simd.fir(out, taps, &history[self.pos + 1..]);
        }
        for level in &self.levels {
            level.add_output(slot, ear, self.pos, out);
        }
    }

    fn end_block(&mut self) {
        for (history, ring) in self.history.iter_mut().zip(&mut self.ring) {
            ring[self.ring_pos..self.ring_pos + HEAD].copy_from_slice(&history[HEAD..]);
            history.copy_within(HEAD.., 0);
        }
        self.ring_pos = (self.ring_pos + HEAD) % RING;
        self.pos = 0;

        let mut sets = [self.sets[0].as_deref(), self.sets[1].as_deref()];
        if self.swap == Swap::Idle {
            sets[1 - self.active] = None;
        }
        for level in &mut self.levels {
            level.step(self.simd, &self.ring, self.ring_pos, sets);
        }
        self.start_fade_if_ready();
    }

    fn start_fade_if_ready(&mut self) {
        if self.swap != Swap::Preparing {
            return;
        }
        let slot = 1 - self.active;
        let Some(set) = &self.sets[slot] else {
            return;
        };
        if self.levels.iter().all(|level| level.is_ready(slot, set)) {
            self.swap = Swap::Fading(0);
        }
    }

    fn finish_swap(&mut self) {
        let old = self.active;
        self.active = 1 - old;
        // `swap` refuses while `retired` is full, so nothing is freed here.
        self.retired = self.sets[old].take();
        for level in &mut self.levels {
            level.retire_slot(old);
        }
        self.swap = Swap::Idle;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn impulse_at(tap: usize, gain: f32) -> FilterSet {
        let mut path = vec![0.0; tap + 1];
        path[tap] = gain;
        FilterSet::prepare(&Irs {
            ll: path,
            lr: Vec::new(),
            rl: Vec::new(),
            rr: Vec::new(),
        })
        .unwrap()
    }

    fn render(e: &mut Renderer, input: &[f32]) -> Vec<f32> {
        let (mut l, mut r) = (vec![0.0; input.len()], vec![0.0; input.len()]);
        e.process(input, input, &mut l, &mut r);
        l
    }

    /// One tap on each side of every level boundary, deep into the last level.
    #[test]
    fn single_taps_arrive_on_time() {
        for tap in [
            0, 127, 128, 255, 256, 2047, 2048, 3071, 16_383, 16_384, 24_576, 100_000,
        ] {
            let mut e = Renderer::new(impulse_at(tap, 1.0), 1);
            let mut input = vec![0.0; tap + 20_000];
            input[5] = 1.0;
            for (i, v) in render(&mut e, &input).iter().enumerate() {
                let want = if i == tap + 5 { 1.0 } else { 0.0 };
                assert!((v - want).abs() < 1e-5, "tap {tap}: sample {i} is {v}");
            }
        }
    }

    /// Repeated swaps between lengths reach every level with no stale output.
    #[test]
    fn swaps_between_lengths_leave_nothing_behind() {
        let taps = [50_000, 3, 20_000, 500, 5000, 100, 40_000, 1];
        let input: Vec<f32> = (0..400_000)
            .map(|i| if i % 997 == 0 { 1.0 } else { 0.0 })
            .collect();
        let mut e = Renderer::new(impulse_at(taps[0], 1.0), 64);
        let (mut at, chunk) = (0, 41_000);
        for (n, &tap) in taps.iter().enumerate() {
            if n > 0 {
                assert!(e.swap(Box::new(impulse_at(tap, 1.0))).is_ok());
            }
            let got = render(&mut e, &input[at..at + chunk]);
            for (i, v) in got.iter().enumerate().skip(16_500) {
                let t = at + i;
                let want = if t >= tap { input[t - tap] } else { 0.0 };
                assert!((v - want).abs() < 1e-5, "tap {tap}: sample {t} is {v}");
            }
            at += chunk;
            drop(e.take_retired());
        }
    }

    #[test]
    fn swap_waits_until_the_old_set_is_collected() {
        let mut e = Renderer::new(impulse_at(0, 1.0), 8);
        assert!(e.swap(Box::new(impulse_at(0, 0.5))).is_ok());
        render(&mut e, &[0.0; 8]);
        assert!(e.swap(Box::new(impulse_at(0, 0.25))).is_err());
        assert!(e.take_retired().is_some());
        assert!(e.swap(Box::new(impulse_at(0, 0.25))).is_ok());
    }

    #[test]
    fn longest_accepted_response() {
        let path = |n| Irs {
            ll: vec![0.0; n],
            lr: Vec::new(),
            rl: Vec::new(),
            rr: Vec::new(),
        };
        assert!(FilterSet::prepare(&path(MAX_TAPS)).is_ok());
        assert_eq!(
            FilterSet::prepare(&path(MAX_TAPS + 1)).err(),
            Some(FilterError::TooLong)
        );
    }
}
