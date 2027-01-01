//! Head tracking: the loudspeakers stay in place while the listener turns.

use crate::Renderer;
use crate::filter::{FilterError, FilterSet, HEAD, LAYOUT};
use std::fmt;

/// Head directions in a [`TurnSet`], one per degree.
pub const DIRECTIONS: usize = 360;

/// Most samples per direction that follow the head; more are ignored.
pub const MAX_TURN_TAPS: usize = LAYOUT[0].end;

/// Samples over which the part that follows the head gives way to the part that does not.
const JOIN: usize = 256;

/// Most degrees turned in one block of 128 samples: 1500 degrees per second at
/// 48 kHz, faster than a head. A larger jump in the angle becomes a quick turn.
const MAX_STEP: f32 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnError {
    /// The turned responses are not [`DIRECTIONS`] equal, non-empty parts.
    Shape,
    Filter(FilterError),
}

impl fmt::Display for TurnError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Shape => write!(f, "turned responses do not hold {DIRECTIONS} directions"),
            Self::Filter(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for TurnError {}

impl From<FilterError> for TurnError {
    fn from(error: FilterError) -> Self {
        Self::Filter(error)
    }
}

/// A room for [`TurnRenderer`]: about 24 MB for stereo, 85 MB for seven speakers.
pub struct TurnSet<const N: usize = 2> {
    /// The first [`MAX_TURN_TAPS`] taps for each head direction.
    directions: Vec<FilterSet<N>>,
    /// The taps after those, the same for every direction.
    rest: FilterSet<N>,
}

impl<const N: usize> TurnSet<N> {
    /// `front[speaker][ear]` is the whole room with the head facing forward.
    /// `turned[speaker][ear]` holds the start of the response for each head
    /// direction, one after another: forward first, then in steps of one degree
    /// to the left. Allocates: never call on the audio thread.
    ///
    /// # Errors
    ///
    /// If the lengths in `turned` differ or are no multiple of [`DIRECTIONS`],
    /// or if [`FilterSet::from_paths`] refuses the responses.
    pub fn new(front: &[[Vec<f32>; 2]; N], turned: &[[Vec<f32>; 2]; N]) -> Result<Self, TurnError> {
        let total = turned.iter().flatten().map(Vec::len).max().unwrap_or(0);
        if total == 0
            || total % DIRECTIONS != 0
            || turned.iter().flatten().any(|path| path.len() != total)
        {
            return Err(TurnError::Shape);
        }
        let stride = total / DIRECTIONS;
        let taps = stride.min(MAX_TURN_TAPS);

        let mut rest = front.clone();
        for path in rest.iter_mut().flatten() {
            let covered = path.len().min(MAX_TURN_TAPS);
            path[..covered].fill(0.0);
        }
        let mut rest = FilterSet::from_paths(&rest)?;
        rest.partitions[0] = 0;
        rest.spectra[0] = Vec::new();

        let directions = (0..DIRECTIONS)
            .map(|direction| {
                let paths = std::array::from_fn(|speaker| {
                    std::array::from_fn(|ear| {
                        let front = &front[speaker][ear];
                        let turned = &turned[speaker][ear][direction * stride..][..taps];
                        join(turned, front)
                    })
                });
                FilterSet::from_paths(&paths)
            })
            .collect::<Result<_, _>>()?;
        Ok(Self { directions, rest })
    }
}

/// The first [`MAX_TURN_TAPS`] taps for one direction: `turned`, then `front`,
/// with a linear fade over the last [`JOIN`] taps of `turned`. Where the two are
/// equal, so is the result.
fn join(turned: &[f32], front: &[f32]) -> Vec<f32> {
    let len = front.len().min(MAX_TURN_TAPS).max(turned.len());
    (0..len)
        .map(|i| {
            let front = front.get(i).copied().unwrap_or(0.0);
            let share = turned.len().saturating_sub(i) as f32 / JOIN as f32;
            match turned.get(i) {
                Some(&turned) if share >= 1.0 => turned,
                Some(&turned) => front + (turned - front) * share,
                None => front,
            }
        })
        .collect()
}

/// A head direction in use during one block, and its share of the sound at the
/// block's start and end.
#[derive(Clone, Copy, Default)]
struct Part {
    direction: usize,
    from: f32,
    to: f32,
}

impl Part {
    fn is_used(&self) -> bool {
        self.from > 0.0 || self.to > 0.0
    }

    /// Adds `sound`, which starts `at` samples into the block.
    fn add(&self, sound: &[f32], at: usize, out: &mut [f32]) {
        let slope = (self.to - self.from) / HEAD as f32;
        for (i, (o, v)) in out.iter_mut().zip(sound).enumerate() {
            *o += v * (self.from + slope * (at + i + 1) as f32);
        }
    }
}

/// Like [`Renderer`], but the loudspeakers stay where they are when the head
/// turns. Adds no delay either.
///
/// Sound between two whole degrees is a mix of both. In each block of 128
/// samples the filters move in a straight line from the last mix to the next.
///
/// Only [`TurnRenderer::new`] allocates. Dropping it frees memory, so drop it
/// off the audio thread.
pub struct TurnRenderer<const N: usize = 2> {
    /// Keeps the input and its spectra, and renders what does not turn.
    base: Renderer<N>,
    directions: Vec<FilterSet<N>>,
    /// Where the head is at the end of the current block, from 0 to 360
    /// degrees. `None` until sound is heard.
    angle: Option<f32>,
    parts: [Part; 4],
    /// `[ear][sample]`: the current block's sound from taps `HEAD..MAX_TURN_TAPS`.
    block: [[f32; HEAD]; 2],
}

impl<const N: usize> TurnRenderer<N> {
    pub fn new(set: TurnSet<N>) -> Self {
        Self {
            base: Renderer::new(set.rest, 1),
            directions: set.directions,
            angle: None,
            parts: Default::default(),
            block: [[0.0; HEAD]; 2],
        }
    }

    /// Samples of delay the engine adds: none.
    pub fn latency_samples(&self) -> usize {
        0
    }

    /// Forgets all sound heard so far, and where the head was.
    pub fn reset(&mut self) {
        self.base.reset();
        self.angle = None;
    }

    /// Renders any number of samples: one input per speaker, one output per ear.
    ///
    /// `angle` is where the head is at the end of these samples, in degrees,
    /// positive to the left. Any number of whole turns may be added. The head
    /// glides there over the call, the short way round; the first call starts
    /// there. An angle that is not finite leaves the head where it is.
    ///
    /// # Panics
    ///
    /// If the slices differ in length.
    pub fn render(
        &mut self,
        angle: f32,
        inputs: [&[f32]; N],
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) {
        let len = out_l.len();
        assert!(
            out_r.len() == len && inputs.iter().all(|input| input.len() == len),
            "channel lengths differ"
        );
        let mut done = 0;
        while done < len {
            if self.base.pos == 0 {
                self.start_block(angle, len - done);
            }
            let n = (HEAD - self.base.pos).min(len - done);
            let span = done..done + n;
            self.base.take_input(inputs, span.clone());
            self.render_ear(0, &mut out_l[span.clone()]);
            self.render_ear(1, &mut out_r[span]);
            self.base.pos += n;
            done += n;
            if self.base.pos == HEAD {
                self.base.end_block();
            }
        }
    }

    /// Chooses the filters for the next 128 samples and renders all but their
    /// first taps. The call goes on for `left` samples.
    fn start_block(&mut self, target: f32, left: usize) {
        let from = self.angle.unwrap_or(0.0);
        let way = (target - from + 180.0).rem_euclid(360.0) - 180.0;
        let step = way * (HEAD as f32 / left as f32).min(1.0);
        let to = if !target.is_finite() {
            from
        } else if self.angle.is_none() || (left <= HEAD && way.abs() <= MAX_STEP) {
            target.rem_euclid(360.0)
        } else {
            (from + step.clamp(-MAX_STEP, MAX_STEP)).rem_euclid(360.0)
        };
        let from = if self.angle.is_none() { to } else { from };
        self.angle = Some(to);

        self.parts = Default::default();
        let mut used = 0;
        for (angle, end) in [(from, false), (to, true)] {
            let low = angle.floor();
            for (direction, share) in [
                (low as usize % DIRECTIONS, 1.0 - (angle - low)),
                ((low as usize + 1) % DIRECTIONS, angle - low),
            ] {
                if share == 0.0 {
                    continue;
                }
                let known = self.parts[..used]
                    .iter()
                    .position(|part| part.direction == direction);
                let at = known.unwrap_or(used);
                used = used.max(at + 1);
                let part = &mut self.parts[at];
                part.direction = direction;
                *(if end { &mut part.to } else { &mut part.from }) = share;
            }
        }

        self.block = [[0.0; HEAD]; 2];
        for part in self.parts.iter().filter(|part| part.is_used()) {
            let sound =
                self.base.levels[0].output_of(self.base.simd, &self.directions[part.direction]);
            for (block, sound) in self.block.iter_mut().zip(sound.chunks_exact(HEAD)) {
                part.add(sound, 0, block);
            }
        }
    }

    /// Output of one ear for the `out.len()` samples from the input's position.
    fn render_ear(&self, ear: usize, out: &mut [f32]) {
        let pos = self.base.pos;
        out.fill(0.0);
        for part in self.parts.iter().filter(|part| part.is_used()) {
            let mut sound = [0.0; HEAD];
            let sound = &mut sound[..out.len()];
            let heads = &self.directions[part.direction].head[ear];
            for (taps, history) in heads.iter().zip(&self.base.history) {
                self.base.simd.fir(sound, taps, &history[pos + 1..]);
            }
            part.add(sound, pos, out);
        }
        for (o, v) in out.iter_mut().zip(&self.block[ear][pos..]) {
            *o += v;
        }
        for level in &self.base.levels[1..] {
            level.add_output(self.base.active, ear, pos, out);
        }
    }
}
