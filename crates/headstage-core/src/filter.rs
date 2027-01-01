//! Impulse responses and their prepared (partitioned, transformed) form.

use realfft::RealFftPlanner;
use std::fmt;

/// Taps convolved directly in the time domain; also the engine's internal step.
pub(crate) const HEAD: usize = 128;

/// Longest impulse response accepted. The renderer keeps this much input
/// history, so any accepted set can be swapped in without allocating.
pub const MAX_TAPS: usize = 1 << 19;

/// Speaker-to-ear impulse responses: `lr` is left speaker, right ear.
pub struct Irs {
    pub ll: Vec<f32>,
    pub lr: Vec<f32>,
    pub rl: Vec<f32>,
    pub rr: Vec<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterError {
    /// A response holds a NaN or an infinity.
    NotFinite,
    /// A response is longer than [`MAX_TAPS`].
    TooLong,
}

impl fmt::Display for FilterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFinite => write!(f, "impulse response holds a non-finite value"),
            Self::TooLong => write!(f, "impulse response is longer than {MAX_TAPS} taps"),
        }
    }
}

impl std::error::Error for FilterError {}

/// One set of equal-size partitions.
#[derive(Clone, Copy)]
pub(crate) struct Layout {
    /// Partition size in samples.
    pub size: usize,
    /// First tap covered, in partitions. 1: the result is needed at once.
    /// 2: there is one partition of time to compute it.
    pub lead: usize,
    /// One past the last tap covered.
    pub end: usize,
}

pub(crate) const LAYOUT: [Layout; 3] = [
    Layout {
        size: HEAD,
        lead: 1,
        end: 2048,
    },
    Layout {
        size: 1024,
        lead: 2,
        end: 16_384,
    },
    Layout {
        size: 8192,
        lead: 2,
        end: MAX_TAPS,
    },
];

impl Layout {
    pub(crate) fn start(&self) -> usize {
        self.size * self.lead
    }

    /// Partitions needed for a response of `len` taps.
    pub(crate) fn partitions(&self, len: usize) -> usize {
        len.min(self.end)
            .saturating_sub(self.start())
            .div_ceil(self.size)
    }

    /// Floats per real or imaginary half of a spectrum, padded for vector loops.
    pub(crate) fn stride(&self) -> usize {
        (self.size + 1).next_multiple_of(8)
    }
}

/// Filters ready for the audio thread, for `N` speakers (stereo by default).
///
/// Paths are ordered by ear, then speaker: for stereo `ll, rl, lr, rr`.
pub struct FilterSet<const N: usize = 2> {
    /// First `HEAD` taps of each path, time-reversed: `[ear][speaker]`.
    pub(crate) head: [[[f32; HEAD]; N]; 2],
    /// Per level: `[partition][path][real half, imaginary half]`.
    pub(crate) spectra: [Vec<f32>; 3],
    pub(crate) partitions: [usize; 3],
}

impl FilterSet {
    /// Transforms the responses. Allocates: never call on the audio thread.
    pub fn prepare(irs: &Irs) -> Result<Self, FilterError> {
        Self::from_paths(&[
            [irs.ll.clone(), irs.lr.clone()],
            [irs.rl.clone(), irs.rr.clone()],
        ])
    }
}

impl<const N: usize> FilterSet<N> {
    /// Transforms the responses of `N` speakers: `paths[speaker][ear]`, ear 0
    /// left. Allocates: never call on the audio thread.
    pub fn from_paths(paths: &[[Vec<f32>; 2]; N]) -> Result<Self, FilterError> {
        let len = paths.iter().flatten().map(Vec::len).max().unwrap_or(0);
        if len > MAX_TAPS {
            return Err(FilterError::TooLong);
        }
        if paths.iter().flatten().flatten().any(|v| !v.is_finite()) {
            return Err(FilterError::NotFinite);
        }

        let mut head = [[[0.0; HEAD]; N]; 2];
        for (ear, heads) in head.iter_mut().enumerate() {
            for (reversed, speaker) in heads.iter_mut().zip(paths) {
                for (i, v) in speaker[ear].iter().take(HEAD).enumerate() {
                    reversed[HEAD - 1 - i] = *v;
                }
            }
        }

        let mut planner = RealFftPlanner::<f32>::new();
        let partitions = LAYOUT.map(|l| l.partitions(len));
        let spectra = std::array::from_fn(|level| {
            let layout = LAYOUT[level];
            let (size, stride) = (layout.size, layout.stride());
            let fft = planner.plan_fft_forward(2 * size);
            let mut time = fft.make_input_vec();
            let mut freq = fft.make_output_vec();
            let mut out = vec![0.0; partitions[level] * 2 * N * 2 * stride];
            // The inverse transform is unnormalised; scale here, once.
            let scale = 1.0 / (2 * size) as f32;
            for (i, block) in out.chunks_exact_mut(2 * stride).enumerate() {
                let (part, pair) = (i / (2 * N), i % (2 * N));
                let path = &paths[pair % N][pair / N];
                let from = (layout.start() + part * size).min(path.len());
                let to = (from + size).min(path.len()).min(layout.end);
                time.fill(0.0);
                for (t, v) in time.iter_mut().zip(&path[from..to]) {
                    *t = v * scale;
                }
                fft.process(&mut time, &mut freq)
                    .expect("buffer lengths match the plan");
                let (re, im) = block.split_at_mut(stride);
                for (k, c) in freq.iter().enumerate() {
                    re[k] = c.re;
                    im[k] = c.im;
                }
            }
            out
        });

        Ok(Self {
            head,
            spectra,
            partitions,
        })
    }
}
