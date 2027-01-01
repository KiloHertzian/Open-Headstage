//! One level of uniform partitions: overlap-save with a frequency-domain delay
//! line, its work spread over the steps available before the result is due.
//!
//! "Slot" is one of the renderer's two filter sets (current and incoming).

use crate::filter::{FilterSet, HEAD, LAYOUT, Layout};
use crate::kernel::Simd;
use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::hint::black_box;
use std::sync::Arc;

/// Cost of one transform, in units of one partition multiply-add.
const FFT_COST: usize = 8;

/// A zeroed buffer whose pages are already mapped, so that the audio thread
/// does not take page faults on first use.
pub(crate) fn zeroed(len: usize) -> Vec<f32> {
    vec![black_box(0.0); len]
}

/// The work started when an input partition completes.
#[derive(Default)]
struct Job {
    include: [bool; 2],
    /// The slot's set was retired after the job started: skip its work.
    dead: [bool; 2],
    partitions: [usize; 2],
    /// Ring position one past the newest input sample of this job.
    input_end: usize,
    next_unit: usize,
    units: usize,
    done: usize,
    cost: usize,
}

/// `N` is the number of inputs.
pub(crate) struct Level<const N: usize> {
    index: usize,
    layout: Layout,
    /// 128-sample steps per partition.
    steps: usize,
    /// Steps since the last partition boundary.
    tick: usize,
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
    time: Vec<f32>,
    freq: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    /// Input spectra: `[frame][input][real half, imaginary half]`.
    delay: Vec<f32>,
    frames: usize,
    newest: usize,
    /// Frames written since the last reset; older ones are ignored.
    filled: usize,
    /// Per slot: `[ear][real half, imaginary half]`.
    sum: [Vec<f32>; 2],
    /// Per slot: `[ear][sample]`, the block being heard and the block being made.
    playing: [Vec<f32>; 2],
    pending: [Vec<f32>; 2],
    /// Whether `playing` holds this slot's real output.
    ready: [bool; 2],
    job: Job,
}

impl<const N: usize> Level<N> {
    pub(crate) fn new(index: usize, planner: &mut RealFftPlanner<f32>) -> Self {
        let layout = LAYOUT[index];
        let (size, stride) = (layout.size, layout.stride());
        let forward = planner.plan_fft_forward(2 * size);
        let inverse = planner.plan_fft_inverse(2 * size);
        let scratch = forward.get_scratch_len().max(inverse.get_scratch_len());
        let frames = layout.partitions(usize::MAX);
        Self {
            index,
            layout,
            steps: size / HEAD,
            tick: 0,
            time: zeroed(2 * size),
            freq: forward.make_output_vec(),
            scratch: vec![Complex::default(); scratch],
            forward,
            inverse,
            delay: zeroed(frames * N * 2 * stride),
            frames,
            newest: 0,
            filled: 0,
            sum: std::array::from_fn(|_| zeroed(2 * 2 * stride)),
            playing: std::array::from_fn(|_| zeroed(2 * size)),
            pending: std::array::from_fn(|_| zeroed(2 * size)),
            ready: [false; 2],
            job: Job::default(),
        }
    }

    pub(crate) fn reset(&mut self) {
        self.tick = 0;
        self.filled = 0;
        self.ready = [false; 2];
        self.job = Job::default();
        for buffer in self.playing.iter_mut().chain(&mut self.pending) {
            buffer.fill(0.0);
        }
    }

    /// Forgets whatever an earlier set left in `slot`, before a new one uses it.
    pub(crate) fn clear_slot(&mut self, slot: usize) {
        self.playing[slot].fill(0.0);
        self.pending[slot].fill(0.0);
        self.ready[slot] = false;
    }

    pub(crate) fn retire_slot(&mut self, slot: usize) {
        self.job.dead[slot] = true;
    }

    /// True once this level can supply `slot`'s share of the output.
    pub(crate) fn is_ready(&self, slot: usize, set: &FilterSet<N>) -> bool {
        set.partitions[self.index] == 0 || self.ready[slot]
    }

    /// Adds this level's output for one ear, `pos` samples into the current step.
    pub(crate) fn add_output(&self, slot: usize, ear: usize, pos: usize, out: &mut [f32]) {
        let from = ear * self.layout.size + self.tick * HEAD + pos;
        for (o, v) in out.iter_mut().zip(&self.playing[slot][from..]) {
            *o += v;
        }
    }

    /// Call once per completed 128-sample step. `input_end` is the ring position
    /// after the newest sample; `sets[slot]` is `Some` for every set in use.
    pub(crate) fn step(
        &mut self,
        simd: Simd,
        ring: &[Vec<f32>; N],
        input_end: usize,
        sets: [Option<&FilterSet<N>>; 2],
    ) {
        self.tick = (self.tick + 1) % self.steps;
        if self.tick == 0 {
            if self.layout.lead == 2 {
                self.publish();
            }
            self.start(input_end, sets);
        }
        // Do an equal share of the job each step.
        let target = (self.job.cost * (self.tick + 1)).div_ceil(self.steps);
        while self.job.done < target && self.job.next_unit < self.job.units {
            self.job.done += self.run_unit(self.job.next_unit, simd, ring, sets);
            self.job.next_unit += 1;
        }
        if self.layout.lead == 1 {
            self.publish();
        }
    }

    /// This level's output for the next partition with the filters in `set`:
    /// `[ear][sample]`. For a renderer that chooses its filters anew each step;
    /// uses slot 1, so that renderer cannot swap.
    pub(crate) fn output_of(&mut self, simd: Simd, set: &FilterSet<N>) -> &[f32] {
        self.sum[1].fill(0.0);
        for partition in 0..set.partitions[self.index] {
            for path in 0..2 * N {
                self.multiply_add(simd, 1, set, partition, path);
            }
        }
        for ear in 0..2 {
            self.transform_output(1, ear);
        }
        &self.pending[1]
    }

    fn publish(&mut self) {
        std::mem::swap(&mut self.playing, &mut self.pending);
        for slot in 0..2 {
            self.ready[slot] = self.job.include[slot] && !self.job.dead[slot];
        }
    }

    fn start(&mut self, input_end: usize, sets: [Option<&FilterSet<N>>; 2]) {
        let mut job = Job {
            input_end,
            ..Job::default()
        };
        job.units = N;
        job.cost = N * FFT_COST;
        for (slot, set) in sets.iter().enumerate() {
            let Some(set) = set else { continue };
            let partitions = set.partitions[self.index];
            job.include[slot] = true;
            job.partitions[slot] = partitions;
            if partitions == 0 {
                self.pending[slot].fill(0.0);
            } else {
                self.sum[slot].fill(0.0);
                job.units += 2 * N * partitions + 2;
                job.cost += 2 * N * partitions + 2 * FFT_COST;
            }
        }
        self.job = job;
        self.newest = (self.newest + 1) % self.frames;
        self.filled = (self.filled + 1).min(self.frames);
    }

    /// Units in order: one transform per input, every multiply-add, then one
    /// inverse transform per slot and ear. Returns the unit's cost.
    fn run_unit(
        &mut self,
        unit: usize,
        simd: Simd,
        ring: &[Vec<f32>; N],
        sets: [Option<&FilterSet<N>>; 2],
    ) -> usize {
        if unit < N {
            self.transform_input(unit, &ring[unit]);
            return FFT_COST;
        }
        let mut unit = unit - N;
        for (slot, set) in sets.iter().enumerate() {
            let count = 2 * N * self.job.partitions[slot];
            if unit < count {
                match set {
                    Some(set) if !self.job.dead[slot] => {
                        self.multiply_add(simd, slot, set, unit / (2 * N), unit % (2 * N));
                    }
                    _ => {}
                }
                return 1;
            }
            unit -= count;
        }
        for slot in 0..2 {
            if self.job.partitions[slot] == 0 {
                continue;
            }
            if unit < 2 {
                if !self.job.dead[slot] {
                    self.transform_output(slot, unit);
                }
                return FFT_COST;
            }
            unit -= 2;
        }
        unreachable!("unit beyond the end of the job")
    }

    fn transform_input(&mut self, input: usize, ring: &[f32]) {
        let len = self.time.len();
        let from = (self.job.input_end + ring.len() - len) % ring.len();
        let first = len.min(ring.len() - from);
        self.time[..first].copy_from_slice(&ring[from..from + first]);
        self.time[first..].copy_from_slice(&ring[..len - first]);
        // Cannot fail: every buffer has the length the plan asks for.
        let _ =
            self.forward
                .process_with_scratch(&mut self.time, &mut self.freq, &mut self.scratch);
        let stride = self.layout.stride();
        let at = (self.newest * N + input) * 2 * stride;
        let (re, im) = self.delay[at..at + 2 * stride].split_at_mut(stride);
        for ((re, im), c) in re.iter_mut().zip(im).zip(&self.freq) {
            *re = c.re;
            *im = c.im;
        }
    }

    fn multiply_add(
        &mut self,
        simd: Simd,
        slot: usize,
        set: &FilterSet<N>,
        partition: usize,
        path: usize,
    ) {
        if partition >= self.filled {
            return;
        }
        let (ear, input) = (path / N, path % N);
        let width = 2 * self.layout.stride();
        let frame = (self.newest + self.frames - partition) % self.frames;
        let x = (frame * N + input) * width;
        let h = (partition * 2 * N + path) * width;
        simd.complex_mac(
            &mut self.sum[slot][ear * width..(ear + 1) * width],
            &self.delay[x..x + width],
            &set.spectra[self.index][h..h + width],
        );
    }

    fn transform_output(&mut self, slot: usize, ear: usize) {
        let (size, stride) = (self.layout.size, self.layout.stride());
        let at = ear * 2 * stride;
        let (re, im) = self.sum[slot][at..at + 2 * stride].split_at(stride);
        for ((c, re), im) in self.freq.iter_mut().zip(re).zip(im) {
            *c = Complex::new(*re, *im);
        }
        // Real signals have no imaginary part at DC and Nyquist.
        self.freq[0].im = 0.0;
        self.freq[size].im = 0.0;
        let _ =
            self.inverse
                .process_with_scratch(&mut self.freq, &mut self.time, &mut self.scratch);
        self.pending[slot][ear * size..(ear + 1) * size].copy_from_slice(&self.time[size..]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Seven inputs, two sets at once: every job ends within its partition and
    /// no step does much more than its share.
    #[test]
    fn seven_inputs_spread_evenly_and_finish_in_time() {
        let paths = std::array::from_fn(|_| std::array::from_fn(|_| vec![0.001; 100_000]));
        let set = FilterSet::<7>::from_paths(&paths).unwrap();
        let ring: [Vec<f32>; 7] = std::array::from_fn(|_| zeroed(4 * 8192));
        let mut planner = RealFftPlanner::new();
        for index in 0..LAYOUT.len() {
            let mut level = Level::<7>::new(index, &mut planner);
            let mut done = 0;
            for step in 1..=3 * level.steps {
                level.step(Simd::detect(), &ring, 0, [Some(&set), Some(&set)]);
                if level.tick == 0 {
                    done = 0;
                }
                if step < level.steps {
                    continue;
                }
                let job = &level.job;
                let share = job.cost.div_ceil(level.steps);
                assert!(job.done - done < share + FFT_COST, "level {index}: uneven");
                done = job.done;
                if level.tick == level.steps - 1 {
                    assert_eq!(job.next_unit, job.units, "level {index}: unfinished");
                    assert_eq!(job.done, job.cost, "level {index}: cost");
                }
            }
        }
    }
}
