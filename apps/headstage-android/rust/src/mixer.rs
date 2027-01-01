//! What runs in the audio callback: queue, engine, bypass, pause fade,
//! headphone correction, level, limiter, meters. Nothing here allocates, locks,
//! logs or touches a file.

use crate::lane::{LANES, Lane, Reader};
use crate::room::FILM;
use crossbeam_queue::ArrayQueue;
use headstage_core::{FilterSet, Limiter, Renderer, TurnRenderer};
use headstage_eq::{EqProcessor, EqProfile};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64};
use std::sync::{Mutex, OnceLock};

/// Level of everything that is played, [`headstage_core::HEADROOM_DB`] (-7 dB)
/// as a factor, so that loud music keeps room for the peaks a room adds. The
/// same for a room, bypass and "No room"; user preamp gain scales equally
/// before the look-ahead peak limiter (-1 dBFS ceiling).
pub const HEADROOM: f32 = 0.446_683_6;
pub const MIN_PREAMP_DB: f32 = -6.0;
pub const MAX_PREAMP_DB: f32 = 14.0;
/// How long the limiter counts as working after it last turned a frame down:
/// one second, so that a screen that looks once a second sees it.
const HOLD: usize = 48_000;
/// Crossfade for a room change or bypass: 20 ms.
pub const FADE: usize = 960;
/// Fade for pause and resume: 10 ms.
const GATE: usize = 480;
const CHUNK: usize = 256;
/// After a pause, a correction that still rings below this (-80 dBFS) counts
/// as silent.
const SILENT: f32 = 1e-4;
/// Stereo frames between the decoder and the callback: one second.
pub const QUEUE: usize = 48_000;
/// 8-channel 7.1 surround frames between the stream/decoder and the callback: one second.
pub const FILM_QUEUE: usize = 48_000;

/// The sound with the correction, and the sound without it just as loud; the
/// bass and treble sliders are in both. `None` changes nothing.
pub type Correction = Option<[EqProfile; 2]>;

#[derive(Default)]
pub struct Stats {
    /// Audio-thread CPU time spent in the room and the headphone correction.
    pub engine_ns: AtomicU64,
    /// Longest callback since last read, in thousandths of its time limit.
    pub max_permille: AtomicU32,
    /// Cores the callback ran on since last read, one bit each.
    pub core_mask: AtomicU64,
    pub last_core: AtomicU32,
    pub frames: AtomicU64,
    /// Frames the limiter turned down.
    pub limited: AtomicU64,
    /// Callbacks that found too little music waiting.
    pub starved: AtomicU64,
}

/// Everything the callback shares with the other threads, all lock-free.
pub struct Shared {
    pub queue: ArrayQueue<[f32; 2]>,
    pub film_queue: ArrayQueue<[f32; 8]>,
    pub film_mode: AtomicBool,
    /// Sound captured from other apps, added to the queue's.
    pub lanes: [Lane; LANES],
    /// The room to fade to next.
    pub next: ArrayQueue<Box<FilterSet>>,
    /// The room faded out, to be freed by a control thread.
    pub retired: ArrayQueue<Box<FilterSet>>,
    /// Discrete 7.1 (7-speaker) cinema room to fade to next.
    pub next_film: ArrayQueue<Box<FilterSet<FILM>>>,
    /// Retired discrete 7.1 cinema room, freed off the audio thread.
    pub retired_film: ArrayQueue<Box<FilterSet<FILM>>>,
    /// Optional 360-degree multi-angle HRTF/BRIR interpolation engine for head tracking.
    pub next_turn: ArrayQueue<Option<Box<TurnRenderer>>>,
    /// Retired `TurnRenderer`, freed off the audio thread.
    pub retired_turn: ArrayQueue<Box<TurnRenderer>>,
    /// Optional 360-degree 7.1 surround multi-angle TurnRenderer for head tracking.
    pub next_film_turn: ArrayQueue<Option<Box<TurnRenderer<FILM>>>>,
    /// Retired 7.1 `TurnRenderer<FILM>`, freed off the audio thread.
    pub retired_film_turn: ArrayQueue<Box<TurnRenderer<FILM>>>,
    /// True when the user explicitly turned on Phone IMU head tracking (Off by default).
    pub head_tracking_on: AtomicBool,
    /// Latest head yaw in degrees (f32 bits, positive = turned left).
    pub head_turn_bits: AtomicU32,
    /// Custom speaker transient response (`.irs` / `.wav`) to fade to next.
    pub next_transient: ArrayQueue<Box<FilterSet>>,
    /// Replaced transient response, freed by a control thread.
    pub retired_transient: ArrayQueue<Box<FilterSet>>,
    pub transient_on: AtomicBool,
    /// The same two for the headphone correction.
    next_eq: ArrayQueue<Box<Correction>>,
    retired_eq: ArrayQueue<Box<Correction>>,
    /// What a new output starts with. Not for the callback.
    correction: Mutex<Correction>,
    /// Plays the first of the [`Correction`], else the second.
    pub corrected: AtomicBool,
    /// Change through `set_playing`, so that `flush` knows when to wait.
    pub playing: AtomicBool,
    /// Set by the callback once a pause has faded out.
    silent: AtomicBool,
    /// Silent frames handed over since the last sound of a pause.
    quiet: AtomicU64,
    /// The limiter turned a frame down within the last `HOLD` frames.
    limiting: AtomicBool,
    pub bypass: AtomicBool,
    /// Linear makeup/preamp multiplier (f32 bits) applied equally to Room and Bypass before Limiter.
    pub preamp_bits: AtomicU32,
    /// Highest post-output 4x oversampled True Peak (f32 bits) since last clear.
    pub max_true_peak_bits: AtomicU32,
    /// Latched true when post-output 4x True Peak reached `-0.1 dBTP` (`TRUE_PEAK_CLIP`).
    pub output_clipped: AtomicBool,
    /// Set while a source is delivering, so that silence counts as a gap.
    pub feeding: AtomicBool,
    pub stats: Stats,
    /// For the recording test only: input and output of each frame. Absent in
    /// normal use.
    pub probe: OnceLock<ArrayQueue<[f32; 4]>>,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            queue: ArrayQueue::new(QUEUE),
            film_queue: ArrayQueue::new(FILM_QUEUE),
            film_mode: AtomicBool::new(false),
            lanes: Default::default(),
            next: ArrayQueue::new(1),
            retired: ArrayQueue::new(16),
            next_film: ArrayQueue::new(1),
            retired_film: ArrayQueue::new(8),
            next_turn: ArrayQueue::new(1),
            retired_turn: ArrayQueue::new(8),
            next_film_turn: ArrayQueue::new(1),
            retired_film_turn: ArrayQueue::new(4),
            head_tracking_on: AtomicBool::new(false),
            head_turn_bits: AtomicU32::new(0.0f32.to_bits()),
            next_transient: ArrayQueue::new(1),
            retired_transient: ArrayQueue::new(16),
            transient_on: AtomicBool::new(false),
            next_eq: ArrayQueue::new(1),
            // One that the callback is just handing over, and the one after it.
            retired_eq: ArrayQueue::new(2),
            correction: Mutex::new(None),
            corrected: AtomicBool::new(true),
            playing: AtomicBool::new(false),
            silent: AtomicBool::new(true),
            quiet: AtomicU64::new(0),
            limiting: AtomicBool::new(false),
            bypass: AtomicBool::new(false),
            preamp_bits: AtomicU32::new(1.0f32.to_bits()),
            max_true_peak_bits: AtomicU32::new(0),
            output_clipped: AtomicBool::new(false),
            feeding: AtomicBool::new(false),
            stats: Stats::default(),
            probe: OnceLock::new(),
        }
    }
}

impl Shared {
    pub fn set_playing(&self, on: bool) {
        if on {
            self.silent.store(false, Relaxed);
            self.quiet.store(0, Relaxed);
        }
        self.playing.store(on, Relaxed);
    }

    /// Silent frames that were handed to the output after the last sound of a
    /// pause, 0 while playing. Once it reaches the output's delay, the faded
    /// end has been heard.
    pub fn quiet_frames(&self) -> u64 {
        self.quiet.load(Relaxed)
    }

    /// Fades to another headphone correction. Not for the callback.
    pub fn correct(&self, new: Correction) {
        let mut now = self.correction.lock().unwrap_or_else(|e| e.into_inner());
        now.clone_from(&new);
        drop(self.next_eq.force_push(Box::new(new)));
        while self.retired_eq.pop().is_some() {}
    }

    /// Snapshot of the currently active EQ + tone profile.
    pub fn active_eq_profile(&self) -> Option<EqProfile> {
        let guard = self.correction.lock().unwrap_or_else(|e| e.into_inner());
        let [on, off] = guard.as_ref()?;
        Some(if self.corrected.load(Relaxed) { on.clone() } else { off.clone() })
    }

    /// Sets makeup/preamp gain in decibels (`-6.0..=14.0` dB) applied equally to Room and Bypass
    /// right before the -1.0 dBFS look-ahead limiter.
    pub fn set_preamp_db(&self, db: f32) {
        let clean = if db.is_finite() {
            db.clamp(MIN_PREAMP_DB, MAX_PREAMP_DB)
        } else {
            0.0
        };
        let linear = 10.0f32.powf(clean / 20.0);
        self.preamp_bits.store(linear.to_bits(), Relaxed);
    }

    /// Whether the limiter is turning peaks down now.
    pub fn limiter_active(&self) -> bool {
        self.playing.load(Relaxed) && self.limiting.load(Relaxed)
    }

    /// Forgets what an earlier output's limiter did.
    pub fn new_output(&self) {
        self.limiting.store(false, Relaxed);
        self.quiet.store(0, Relaxed);
    }

    pub fn max_true_peak_db(&self) -> f32 {
        let amp = f32::from_bits(self.max_true_peak_bits.load(Relaxed));
        headstage_core::linear_to_db(amp)
    }

    pub fn output_clipped(&self) -> bool {
        self.output_clipped.load(Relaxed)
    }

    pub fn clear_output_clip(&self) {
        self.output_clipped.store(false, Relaxed);
        self.max_true_peak_bits.store(0, Relaxed);
    }

    pub fn set_head_tracking(&self, on: bool) {
        self.head_tracking_on.store(on, Relaxed);
        if !on {
            self.head_turn_bits.store(0.0f32.to_bits(), Relaxed);
        }
    }

    pub fn set_head_turn_deg(&self, deg: f32) {
        let clean = if deg.is_finite() {
            (deg + 180.0).rem_euclid(360.0) - 180.0
        } else {
            0.0
        };
        self.head_turn_bits.store(clean.to_bits(), Relaxed);
    }

    /// Drops the queued music without a click: fades out first, then leaves
    /// `playing` as it was. `wait` is called until the callback has faded, at
    /// most 100 times in case the stream is not running.
    pub fn flush(&self, mut wait: impl FnMut()) {
        let was = self.playing.swap(false, Relaxed);
        for _ in 0..100 {
            if self.silent.load(Relaxed) {
                break;
            }
            wait();
        }
        while self.queue.pop().is_some() {}
        while self.film_queue.pop().is_some() {}
        self.film_mode.store(false, Relaxed);
        if was {
            self.set_playing(true);
        }
    }
}

pub fn now_ns(clock: libc::clockid_t) -> u64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `t` is valid for writes and both clocks used here always exist.
    unsafe { libc::clock_gettime(clock, &mut t) };
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

/// Zero-allocation Woodworth ITD + head-shadow fallback when a room has no 360-degree `-turn.wav`.
struct FallbackTurn {
    ring: [[f32; 128]; 2],
    pos: usize,
    delay_l: f32,
    delay_r: f32,
    gain_l: f32,
    gain_r: f32,
    lp_l: f32,
    lp_r: f32,
}

impl FallbackTurn {
    fn new() -> Self {
        Self {
            ring: [[0.0; 128]; 2],
            pos: 0,
            delay_l: 0.0,
            delay_r: 0.0,
            gain_l: 1.0,
            gain_r: 1.0,
            lp_l: 0.0,
            lp_r: 0.0,
        }
    }

    fn process(&mut self, turn_deg: f32, l: &mut [f32], r: &mut [f32]) {
        let clamped = turn_deg.clamp(-90.0, 90.0);
        let active = clamped.abs() > 0.05;
        let resting = !active
            && self.delay_l < 1e-4
            && self.delay_r < 1e-4
            && (self.gain_l - 1.0).abs() < 1e-4
            && (self.gain_r - 1.0).abs() < 1e-4;
        if resting {
            for (&sl, &sr) in l.iter().zip(r.iter()) {
                self.ring[0][self.pos] = sl;
                self.ring[1][self.pos] = sr;
                self.lp_l = sl;
                self.lp_r = sr;
                self.pos = (self.pos + 1) & 127;
            }
            return;
        }
        let side = (-clamped.to_radians().sin()).clamp(-1.0, 1.0);
        let full_itd = 0.000_66 * (crate::room::RATE as f32) * side.abs();
        let target_dl = if active && side < 0.0 { full_itd.clamp(0.0, 96.0) } else { 0.0 };
        let target_dr = if active && side > 0.0 { full_itd.clamp(0.0, 96.0) } else { 0.0 };
        let target_gl = if active { (1.0 + 0.16 * side).clamp(0.75, 1.18) } else { 1.0 };
        let target_gr = if active { (1.0 - 0.16 * side).clamp(0.75, 1.18) } else { 1.0 };
        let smooth = 0.004f32;
        let shadow_l = if active && side < -0.05 { (-0.25 * side).clamp(0.0, 0.25) } else { 0.0 };
        let shadow_r = if active && side > 0.05 { (0.25 * side).clamp(0.0, 0.25) } else { 0.0 };
        for (sl, sr) in l.iter_mut().zip(r.iter_mut()) {
            self.ring[0][self.pos] = *sl;
            self.ring[1][self.pos] = *sr;
            self.delay_l += (target_dl - self.delay_l) * smooth;
            self.delay_r += (target_dr - self.delay_r) * smooth;
            self.gain_l += (target_gl - self.gain_l) * smooth;
            self.gain_r += (target_gr - self.gain_r) * smooth;
            let read = |ring: &[f32; 128], pos: usize, d: f32| -> f32 {
                let d = d.clamp(0.0, 120.0);
                let whole = d.floor() as usize;
                let frac = d - whole as f32;
                let i0 = (pos + 128 - whole) & 127;
                let i1 = (pos + 127 - whole) & 127;
                ring[i0] * (1.0 - frac) + ring[i1] * frac
            };
            let yl = read(&self.ring[0], self.pos, self.delay_l) * self.gain_l;
            let yr = read(&self.ring[1], self.pos, self.delay_r) * self.gain_r;
            self.lp_l = (1.0 - shadow_l) * yl + shadow_l * self.lp_l;
            self.lp_r = (1.0 - shadow_r) * yr + shadow_r * self.lp_r;
            *sl = self.lp_l;
            *sr = self.lp_r;
            self.pos = (self.pos + 1) & 127;
        }
    }
}

pub struct Mixer {
    renderer: Renderer,
    waiting: Option<Box<FilterSet>>,
    film_renderer: Renderer<FILM>,
    waiting_film: Option<Box<FilterSet<FILM>>>,
    turn_renderer: Option<Box<TurnRenderer>>,
    turn_active: bool,
    film_turn_renderer: Option<Box<TurnRenderer<FILM>>>,
    film_turn_active: bool,
    fallback_turn: FallbackTurn,
    transient: Renderer,
    waiting_transient: Option<Box<FilterSet>>,
    transient_swapping: bool,
    scratch: [[f32; CHUNK]; 2],
    readers: [Reader; LANES],
    /// Share of the room in the output: 1 in a room, 0 in bypass.
    wet: usize,
    /// 0 paused, `GATE` playing.
    gate: usize,
    /// Fades the queued music in after the queue had nothing, so that the
    /// start of a new track has no edge.
    fill: usize,
    eq: EqProcessor,
    correction: Box<Correction>,
    corrected: bool,
    preamp: f32,
    limiter: Limiter,
    true_peak: headstage_core::TruePeakMeter,
    /// Frames since the limiter last turned one down, at most `HOLD`.
    calm: usize,
    /// Silent frames since a pause faded out.
    quiet: u64,
    /// The pause fade of each frame of the chunk.
    ramp: [f32; CHUNK],
    input: [[f32; CHUNK]; 2],
    film_input: [[f32; CHUNK]; crate::room::FILM],
    output: [[f32; CHUNK]; 2],
    /// What goes to the limiter.
    mix: [[f32; CHUNK]; 2],
}

impl Mixer {
    /// Allocates: call off the audio thread.
    pub fn new(filters: FilterSet, shared: &Shared) -> Self {
        let correction = shared.correction.lock().unwrap_or_else(|e| e.into_inner());
        let tr_init = shared
            .next_transient
            .pop()
            .map(|b| *b)
            .unwrap_or_else(|| crate::room::prepare(&crate::room::unity()).expect("unity"));
        let film_init = shared
            .next_film
            .pop()
            .map(|b| *b)
            .unwrap_or_else(crate::room::unity_film);
        let turn_init = shared.next_turn.pop().flatten();
        let film_turn_init = shared.next_film_turn.pop().flatten();
        let mut mixer = Self {
            renderer: Renderer::new(filters, FADE),
            waiting: None,
            film_renderer: Renderer::new(film_init, FADE),
            waiting_film: None,
            turn_renderer: turn_init,
            turn_active: false,
            film_turn_renderer: film_turn_init,
            film_turn_active: false,
            fallback_turn: FallbackTurn::new(),
            transient: Renderer::new(tr_init, FADE),
            waiting_transient: None,
            transient_swapping: false,
            scratch: [[0.0; CHUNK]; 2],
            readers: Default::default(),
            wet: if shared.bypass.load(Relaxed) { 0 } else { FADE },
            gate: 0,
            fill: 0,
            eq: EqProcessor::new(crate::room::RATE as f32),
            correction: Box::new(correction.clone()),
            corrected: shared.corrected.load(Relaxed),
            preamp: f32::from_bits(shared.preamp_bits.load(Relaxed)),
            limiter: Limiter::new(crate::room::RATE),
            true_peak: headstage_core::TruePeakMeter::new(),
            calm: HOLD,
            quiet: 0,
            ramp: [0.0; CHUNK],
            input: [[0.0; CHUNK]; 2],
            film_input: [[0.0; CHUNK]; crate::room::FILM],
            output: [[0.0; CHUNK]; 2],
            mix: [[0.0; CHUNK]; 2],
        };
        mixer.aim_eq();
        mixer
    }

    /// Tells the correction what to fade to.
    fn aim_eq(&mut self) {
        if let Some([on, off]) = &*self.correction {
            self.eq.set_profile(if self.corrected { on } else { off });
        }
        self.eq.set_enabled(self.correction.is_some());
    }

    /// Frames of delay the limiter adds.
    pub fn latency(&self) -> usize {
        self.limiter.latency()
    }

    /// Fills `out`, interleaved stereo at 48 kHz.
    pub fn render(&mut self, shared: &Shared, out: &mut [f32]) {
        let start = now_ns(libc::CLOCK_MONOTONIC);
        if self.waiting.is_none() {
            self.waiting = shared.next.pop();
        }
        if let Some(set) = self.waiting.take() {
            self.waiting = self.renderer.swap(set).err();
        }
        if let Some(old_room) = self.renderer.take_retired() {
            let _ = shared.retired.push(old_room);
        }
        if self.waiting_film.is_none() {
            self.waiting_film = shared.next_film.pop();
        }
        if let Some(set) = self.waiting_film.take() {
            self.waiting_film = self.film_renderer.swap(set).err();
        }
        if let Some(old_film) = self.film_renderer.take_retired() {
            let _ = shared.retired_film.push(old_film);
        }
        if !shared.retired_turn.is_full() {
            if let Some(new_turn) = shared.next_turn.pop() {
                if let Some(old_turn) = std::mem::replace(&mut self.turn_renderer, new_turn) {
                    let _ = shared.retired_turn.push(old_turn);
                }
                self.turn_active = false;
            }
        }
        if !shared.retired_film_turn.is_full() {
            if let Some(new_fturn) = shared.next_film_turn.pop() {
                if let Some(old_fturn) = std::mem::replace(&mut self.film_turn_renderer, new_fturn) {
                    let _ = shared.retired_film_turn.push(old_fturn);
                }
                self.film_turn_active = false;
            }
        }
        if self.waiting_transient.is_none() {
            self.waiting_transient = shared.next_transient.pop();
        }
        if let Some(set) = self.waiting_transient.take() {
            match self.transient.swap(set) {
                Ok(()) => self.transient_swapping = true,
                Err(set) => self.waiting_transient = Some(set),
            }
        }
        let corrected = shared.corrected.load(Relaxed);
        let mut turn = corrected != self.corrected;
        if !shared.retired_eq.is_full() {
            if let Some(new) = shared.next_eq.pop() {
                // Only this thread fills `retired_eq`, so the push cannot fail.
                let _ = shared
                    .retired_eq
                    .push(std::mem::replace(&mut self.correction, new));
                turn = true;
            }
        }
        if turn {
            self.corrected = corrected;
            self.aim_eq();
        }
        let playing = shared.playing.load(Relaxed);
        let bypass = shared.bypass.load(Relaxed);
        let mut starved = false;
        let mut dry = false;
        for (reader, lane) in self.readers.iter_mut().zip(&shared.lanes) {
            dry |= reader.begin(lane, playing, out.len() / 2);
        }
        let mut limited = 0;
        let mut engine = 0;
        let late = self.limiter.latency() as u64;
        let use_film = shared.film_mode.load(Relaxed) || !shared.film_queue.is_empty();
        for chunk in out.chunks_mut(2 * CHUNK) {
            let n = chunk.len() / 2;
            if use_film {
                for i in 0..n {
                    let mut spk = [0.0f32; crate::room::FILM];
                    let mut dry_lr = [0.0f32; 2];
                    if playing || self.gate > 0 {
                        if let Some(f8) = shared.film_queue.pop() {
                            self.fill = (self.fill + 1).min(GATE);
                            let gain = self.fill as f32 / GATE as f32;
                            let lfe = f8[3] * gain * crate::room::BASS;
                            spk[0] = f8[0] * gain + lfe;
                            spk[1] = f8[1] * gain + lfe;
                            spk[2] = f8[2] * gain;
                            spk[3] = f8[4] * gain;
                            spk[4] = f8[5] * gain;
                            spk[5] = f8[6] * gain;
                            spk[6] = f8[7] * gain;
                            for s in 0..crate::room::FILM {
                                let w = crate::room::without_room(s);
                                dry_lr[0] += w[0] * spk[s];
                                dry_lr[1] += w[1] * spk[s];
                            }
                        } else {
                            self.fill = 0;
                            starved = true;
                        }
                    }
                    for (reader, lane) in self.readers.iter_mut().zip(&shared.lanes) {
                        let [more_l, more_r] = reader.next(lane);
                        spk[0] += more_l;
                        spk[1] += more_r;
                        dry_lr[0] += more_l;
                        dry_lr[1] += more_r;
                    }
                    self.gate = if playing {
                        (self.gate + 1).min(GATE)
                    } else {
                        self.gate.saturating_sub(1)
                    };
                    let gate = self.gate as f32 / GATE as f32;
                    self.ramp[i] = gate;
                    for s in 0..crate::room::FILM {
                        self.film_input[s][i] = spk[s] * gate;
                    }
                    self.input[0][i] = dry_lr[0] * gate;
                    self.input[1][i] = dry_lr[1] * gate;
                }
            } else {
                for i in 0..n {
                    let [mut l, mut r] = [0.0; 2];
                    if playing || self.gate > 0 {
                        if let Some(frame) = shared.queue.pop() {
                            self.fill = (self.fill + 1).min(GATE);
                            let gain = self.fill as f32 / GATE as f32;
                            [l, r] = frame.map(|v| v * gain);
                        } else {
                            self.fill = 0;
                            starved = true;
                        }
                    }
                    for (reader, lane) in self.readers.iter_mut().zip(&shared.lanes) {
                        let [more_l, more_r] = reader.next(lane);
                        l += more_l;
                        r += more_r;
                    }
                    self.gate = if playing {
                        (self.gate + 1).min(GATE)
                    } else {
                        self.gate.saturating_sub(1)
                    };
                    let gate = self.gate as f32 / GATE as f32;
                    self.ramp[i] = gate;
                    self.input[0][i] = l * gate;
                    self.input[1][i] = r * gate;
                }
            }
            let [in_l, in_r] = &self.input;
            let [out_l, out_r] = &mut self.output;
            let before = now_ns(libc::CLOCK_THREAD_CPUTIME_ID);
            let tracking_on = shared.head_tracking_on.load(Relaxed);
            let turn_deg = f32::from_bits(shared.head_turn_bits.load(Relaxed));
            let mut used_turn = false;
            if use_film {
                let spk_slices: [&[f32]; crate::room::FILM] =
                    std::array::from_fn(|s| &self.film_input[s][..n]);
                if tracking_on && self.waiting_film.is_none() {
                    if let Some(fturn) = &mut self.film_turn_renderer {
                        if !self.film_turn_active {
                            fturn.reset();
                            self.film_turn_active = true;
                        }
                        fturn.render(turn_deg, spk_slices, &mut out_l[..n], &mut out_r[..n]);
                        used_turn = true;
                    }
                }
                if !used_turn {
                    if self.film_turn_active {
                        self.film_renderer.reset();
                        self.film_turn_active = false;
                    }
                    self.film_renderer
                        .render_speakers(spk_slices, &mut out_l[..n], &mut out_r[..n]);
                }
            } else {
                if tracking_on && self.waiting.is_none() {
                    if let Some(turn_r) = &mut self.turn_renderer {
                        if !self.turn_active {
                            turn_r.reset();
                            self.turn_active = true;
                        }
                        turn_r.render(turn_deg, [&in_l[..n], &in_r[..n]], &mut out_l[..n], &mut out_r[..n]);
                        used_turn = true;
                    }
                }
                if !used_turn {
                    if self.turn_active {
                        self.renderer.reset();
                        self.turn_active = false;
                    }
                    self.renderer
                        .process(&in_l[..n], &in_r[..n], &mut out_l[..n], &mut out_r[..n]);
                }
            }
            if shared.transient_on.load(Relaxed) || self.transient_swapping {
                let [sc_l, sc_r] = &mut self.scratch;
                sc_l[..n].copy_from_slice(&out_l[..n]);
                sc_r[..n].copy_from_slice(&out_r[..n]);
                self.transient
                    .process(&sc_l[..n], &sc_r[..n], &mut out_l[..n], &mut out_r[..n]);
            }
            let fb_deg = if tracking_on && !used_turn { turn_deg } else { 0.0 };
            self.fallback_turn.process(fb_deg, &mut out_l[..n], &mut out_r[..n]);
            for i in 0..n {
                self.wet = if bypass {
                    self.wet.saturating_sub(1)
                } else {
                    (self.wet + 1).min(FADE)
                };
                let wet = self.wet as f32 / FADE as f32;
                // The room's tail still sounds after its input, so it fades too.
                let gate = self.ramp[i];
                for ear in 0..2 {
                    self.mix[ear][i] =
                        self.input[ear][i] * (1.0 - wet) + self.output[ear][i] * gate * wet;
                }
            }
            // The headphone is the same with a room and without.
            let [mix_l, mix_r] = &mut self.mix;
            self.eq.process(&mut mix_l[..n], &mut mix_r[..n]);
            engine += now_ns(libc::CLOCK_THREAD_CPUTIME_ID) - before;
            let preamp_target = f32::from_bits(shared.preamp_bits.load(Relaxed));
            let preamp_step = 4.0 / FADE as f32;
            for i in 0..n {
                let sounds = [mix_l[i], mix_r[i]].iter().any(|v| v.abs() > SILENT);
                self.quiet = if playing || self.ramp[i] > 0.0 || sounds {
                    0
                } else {
                    self.quiet + 1
                };
                self.preamp += (preamp_target - self.preamp).clamp(-preamp_step, preamp_step);
                let gain = HEADROOM * self.preamp;
                mix_l[i] *= gain;
                mix_r[i] *= gain;
            }
            // The last step: nothing leaves above -1 dBFS sample peak; 4x True-Peak checks inter-sample DAC reconstructs.
            let turned = self.limiter.process(&mut mix_l[..n], &mut mix_r[..n]);
            let [tp_l, tp_r] = self.true_peak.process(&mix_l[..n], &mix_r[..n]);
            let tp = tp_l.max(tp_r);
            if tp > 0.0 {
                shared.max_true_peak_bits.fetch_max(tp.to_bits(), Relaxed);
            }
            if tp >= headstage_core::TRUE_PEAK_CLIP {
                shared.output_clipped.store(true, Relaxed);
            }
            limited += turned;
            self.calm = if turned > 0 {
                0
            } else {
                (self.calm + n).min(HOLD)
            };
            for (i, frame) in chunk.chunks_exact_mut(2).enumerate() {
                frame[0] = self.mix[0][i];
                frame[1] = self.mix[1][i];
                if let Some(probe) = shared.probe.get() {
                    let _ = probe.push([self.input[0][i], self.input[1][i], frame[0], frame[1]]);
                }
            }
        }
        for (reader, lane) in self.readers.iter().zip(&shared.lanes) {
            reader.end(lane);
        }
        // Only this thread pushes to `retired*`; control threads drain up to 16 queued sets.
        if !shared.retired.is_full() {
            if let Some(old) = self.renderer.take_retired() {
                let _ = shared.retired.push(old);
            }
        }
        if !shared.retired_film.is_full() {
            if let Some(old) = self.film_renderer.take_retired() {
                let _ = shared.retired_film.push(old);
            }
        }
        if !shared.retired_transient.is_full() {
            if let Some(old) = self.transient.take_retired() {
                self.transient_swapping = false;
                let _ = shared.retired_transient.push(old);
            }
        }

        shared.silent.store(!playing && self.gate == 0, Relaxed);
        // The limiter still holds the last sound for the time of its delay.
        shared.quiet.store(self.quiet.saturating_sub(late), Relaxed);
        if !playing && self.gate == 0 {
            self.calm = HOLD;
        }
        shared.limiting.store(self.calm < HOLD, Relaxed);

        let stats = &shared.stats;
        let frames = (out.len() / 2) as u64;
        stats.engine_ns.fetch_add(engine, Relaxed);
        stats.frames.fetch_add(frames, Relaxed);
        stats.limited.fetch_add(limited, Relaxed);
        if dry || (starved && shared.feeding.load(Relaxed)) {
            stats.starved.fetch_add(1, Relaxed);
        }
        // SAFETY: no arguments and no memory involved.
        let core = unsafe { libc::sched_getcpu() };
        if (0..64).contains(&core) {
            stats.last_core.store(core as u32, Relaxed);
            stats.core_mask.fetch_or(1 << core, Relaxed);
        }
        if frames > 0 {
            let limit = frames * 1_000_000_000 / u64::from(crate::room::RATE);
            let took = now_ns(libc::CLOCK_MONOTONIC) - start;
            stats
                .max_permille
                .fetch_max((took * 1000 / limit) as u32, Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::room;
    use headstage_core::{CEILING, Irs};

    fn gain_room(gain: f32) -> Irs {
        Irs {
            ll: vec![0.0, 0.0, gain],
            lr: Vec::new(),
            rl: Vec::new(),
            rr: vec![0.0, 0.0, gain],
        }
    }

    fn run(mixer: &mut Mixer, shared: &Shared, frames: usize, at: &mut usize) -> Vec<f32> {
        for _ in 0..frames {
            let v = (*at as f32 * 0.02).sin() * 0.5;
            shared.queue.push([v, v]).unwrap();
            *at += 1;
        }
        let mut out = vec![0.0; 2 * frames];
        mixer.render(shared, &mut out);
        out
    }

    #[test]
    fn switching_room_bypass_and_pause_does_not_click() {
        let shared = Shared::default();
        shared.playing.store(true, Relaxed);
        let mut mixer = Mixer::new(room::prepare(&room::unity()).unwrap(), &shared);
        let mut at = 0;
        let mut out = run(&mut mixer, &shared, 2000, &mut at);
        let set = room::prepare(&gain_room(-0.8)).unwrap();
        assert!(shared.next.push(Box::new(set)).is_ok());
        out.extend(run(&mut mixer, &shared, 4000, &mut at));
        shared.bypass.store(true, Relaxed);
        out.extend(run(&mut mixer, &shared, 2000, &mut at));
        shared.bypass.store(false, Relaxed);
        out.extend(run(&mut mixer, &shared, 2000, &mut at));
        shared.playing.store(false, Relaxed);
        out.extend(run(&mut mixer, &shared, 2000, &mut at));
        assert!(shared.retired.pop().is_some());
        let left: Vec<f32> = out.iter().step_by(2).copied().collect();
        let step = left
            .windows(2)
            .fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        // The sine itself moves 0.0063 per sample at this level.
        assert!(step < 0.008, "largest step {step}");
        assert_eq!(left.last(), Some(&0.0));
    }

    #[test]
    fn rapid_consecutive_room_swaps_never_stall_without_stats_polling() {
        let shared = Shared::default();
        shared.playing.store(true, Relaxed);
        let mut mixer = Mixer::new(room::prepare(&room::unity()).unwrap(), &shared);
        let mut at = 0;
        let _ = run(&mut mixer, &shared, 1000, &mut at);
        for k in 1..=10 {
            let gain = 0.2 + (k as f32) * 0.07;
            let irs = Irs {
                ll: vec![gain],
                lr: vec![gain * 0.5],
                rl: vec![gain * 0.5],
                rr: vec![gain],
            };
            let set = room::prepare(&irs).unwrap();
            drop(shared.next.force_push(Box::new(set)));
            // Render > FADE (960 frames) without polling `shared.retired` from the UI thread.
            let block = run(&mut mixer, &shared, 1500, &mut at);
            let peak = block.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            assert!(peak > 0.01, "swap {k} produced silence");
        }
        // Verify the 10th room's cross-ear gain actually landed (not stuck on swap #2!).
        for _ in 0..2000 {
            shared.queue.push([1.0, 0.0]).unwrap();
        }
        let mut out = vec![0.0; 2 * 2000];
        mixer.render(&shared, &mut out);
        let right_ear = out[2 * 1999 + 1].abs();
        let expected_right = 0.9 * 0.5 * HEADROOM;
        assert!(
            (right_ear - expected_right).abs() < 0.02,
            "10th swap did not land: right_ear={right_ear}, expected={expected_right}"
        );
    }

    fn largest_step(out: &[f32]) -> f32 {
        let left: Vec<f32> = out.iter().step_by(2).copied().collect();
        left.windows(2)
            .fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()))
    }

    #[test]
    fn another_sound_or_stop_does_not_click() {
        for stop in [false, true] {
            let shared = Shared::default();
            shared.set_playing(true);
            let mut mixer = Mixer::new(room::prepare(&room::unity()).unwrap(), &shared);
            let mut at = 0;
            let mut out = run(&mut mixer, &shared, 2000, &mut at);
            // Music still waiting, as there always is.
            for _ in 0..4000 {
                let v = (at as f32 * 0.02).sin() * 0.5;
                shared.queue.push([v, v]).unwrap();
                at += 1;
            }
            if stop {
                shared.set_playing(false);
            }
            let mut render = |out: &mut Vec<f32>, frames: usize| {
                let mut block = vec![0.0; 2 * frames];
                mixer.render(&shared, &mut block);
                out.extend(block);
            };
            shared.flush(|| render(&mut out, 192));
            assert!(shared.queue.is_empty());
            assert_eq!(shared.playing.load(Relaxed), !stop);
            render(&mut out, 2000);
            let step = largest_step(&out);
            assert!(step < 0.008, "stop {stop}: largest step {step}");
        }
    }

    #[test]
    fn resuming_in_a_room_has_no_late_edge() {
        // A reflection 5 ms after the direct sound.
        let mut taps = vec![0.0; 241];
        (taps[0], taps[240]) = (0.5, 0.5);
        let irs = Irs {
            ll: taps.clone(),
            lr: Vec::new(),
            rl: Vec::new(),
            rr: taps,
        };
        let shared = Shared::default();
        shared.set_playing(true);
        let mut mixer = Mixer::new(room::prepare(&irs).unwrap(), &shared);
        let mut at = 0;
        let mut out = run(&mut mixer, &shared, 2000, &mut at);
        shared.set_playing(false);
        out.extend(run(&mut mixer, &shared, 2000, &mut at));
        shared.set_playing(true);
        out.extend(run(&mut mixer, &shared, 2000, &mut at));
        let step = largest_step(&out);
        assert!(step < 0.008, "largest step {step}");
    }

    #[test]
    fn an_empty_queue_counts_as_a_gap_only_while_a_source_feeds() {
        let shared = Shared::default();
        shared.set_playing(true);
        let mut mixer = Mixer::new(room::prepare(&room::unity()).unwrap(), &shared);
        let gaps = || shared.stats.starved.load(Relaxed);
        let mut out = [0.0; 1024];
        mixer.render(&shared, &mut out);
        assert_eq!(gaps(), 0);
        shared.feeding.store(true, Relaxed);
        mixer.render(&shared, &mut out);
        assert_eq!(gaps(), 1);
        run(&mut mixer, &shared, 512, &mut 0);
        assert_eq!(gaps(), 1);
    }

    #[test]
    fn captured_apps_add_up_at_the_level_of_a_file() {
        let shared = Shared::default();
        shared.set_playing(true);
        let mut mixer = Mixer::new(room::prepare(&room::unity()).unwrap(), &shared);
        let mut out = vec![0.0; 2 * 192];
        let mut last = 0.0;
        for (i, level) in [(0, 0.5), (2, 0.25)] {
            let mut tap = crate::lane::Tap::new(&shared.lanes[i]).unwrap();
            shared.lanes[i].sound(true);
            tap.push(&shared.lanes[i], &[level; 2 * 9600]);
            last += level;
            for _ in 0..10 {
                mixer.render(&shared, &mut out);
            }
            let got = out[382];
            assert!((got - last * HEADROOM).abs() < 0.002, "{got} for {last}");
            assert_eq!(shared.stats.starved.load(Relaxed), 0);
        }
        // Nothing more arrives: one gap for each app, then silence.
        for _ in 0..60 {
            mixer.render(&shared, &mut out);
        }
        assert_eq!(shared.stats.starved.load(Relaxed), 2);
        assert_eq!(out[382], 0.0);
    }

    #[test]
    fn every_mode_keeps_the_headroom() {
        for bypass in [false, true] {
            let shared = Shared::default();
            shared.set_playing(true);
            shared.bypass.store(bypass, Relaxed);
            let mut mixer = Mixer::new(room::prepare(&room::unity()).unwrap(), &shared);
            for _ in 0..4800 {
                shared.queue.push([1.0, -1.0]).unwrap();
            }
            let mut out = vec![0.0; 2 * 4800];
            mixer.render(&shared, &mut out);
            for (got, want) in out[2 * 4799..].iter().zip([HEADROOM, -HEADROOM]) {
                assert!((got - want).abs() < 1e-4, "bypass {bypass}: {got}");
            }
        }
    }

    #[test]
    fn engine_time_covers_the_whole_callback() {
        // A room long enough for the engine to take most of the time.
        let taps: Vec<f32> = (0..24_000).map(|i| 0.001 * (i as f32).sin()).collect();
        let irs = Irs {
            ll: taps.clone(),
            lr: taps.clone(),
            rl: taps.clone(),
            rr: taps,
        };
        // Engine time and thread time for the same audio, in calls of `sizes`.
        let measure = |sizes: &[usize]| {
            let shared = Shared::default();
            shared.set_playing(true);
            let mut mixer = Mixer::new(room::prepare(&irs).unwrap(), &shared);
            let mut thread = 0;
            for _ in 0..40 {
                for &frames in sizes {
                    for _ in 0..frames {
                        shared.queue.push([0.1, 0.1]).unwrap();
                    }
                    let mut out = vec![0.0; 2 * frames];
                    let before = now_ns(libc::CLOCK_THREAD_CPUTIME_ID);
                    mixer.render(&shared, &mut out);
                    thread += now_ns(libc::CLOCK_THREAD_CPUTIME_ID) - before;
                }
            }
            (shared.stats.engine_ns.load(Relaxed), thread)
        };
        let (long, thread) = measure(&[1920]);
        let (short, _) = measure(&[256, 256, 256, 256, 256, 256, 256, 128]);
        assert!(
            long > short / 2,
            "one call {long} ns, short calls {short} ns"
        );
        assert!(long <= thread, "engine {long} ns, thread {thread} ns");
    }

    #[test]
    fn a_paused_mixer_keeps_the_music() {
        let shared = Shared::default();
        let mut mixer = Mixer::new(room::prepare(&room::unity()).unwrap(), &shared);
        shared.queue.push([1.0, 1.0]).unwrap();
        let mut out = [1.0; 64];
        mixer.render(&shared, &mut out);
        assert_eq!(out, [0.0; 64]);
        assert_eq!(shared.queue.len(), 1);
    }

    /// Plays `input` through the mixer in callbacks of changing sizes.
    fn play(mixer: &mut Mixer, shared: &Shared, input: &[[f32; 2]]) -> Vec<f32> {
        let mut out = vec![0.0; 2 * input.len()];
        let mut at = 0;
        for frames in [96, 192, 481, 1, 3840].into_iter().cycle() {
            let end = input.len().min(at + frames);
            for &frame in &input[at..end] {
                shared.queue.push(frame).unwrap();
            }
            mixer.render(shared, &mut out[2 * at..2 * end]);
            at = end;
            if at == input.len() {
                break;
            }
        }
        out
    }

    fn mixer_for(irs: &Irs, bypass: bool) -> (Shared, Mixer) {
        let shared = Shared::default();
        shared.set_playing(true);
        shared.bypass.store(bypass, Relaxed);
        let mixer = Mixer::new(room::prepare(irs).unwrap(), &shared);
        (shared, mixer)
    }

    fn noise(len: usize, level: f32, mut x: u32) -> Vec<f32> {
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x as f32 / u32::MAX as f32 - 0.5) * 2.0 * level
            })
            .collect()
    }

    /// Direct sound, sound from the other speaker, reflections and a tail.
    fn small_room() -> Irs {
        let path = |first: usize, gain: f32, seed: u32| {
            let mut taps = noise(6000, 0.01, seed);
            for (i, v) in taps.iter_mut().enumerate() {
                *v *= (-(i as f32) / 1200.0).exp();
            }
            taps[..first].fill(0.0);
            taps[first] = gain;
            taps[first + 250] += 0.4 * gain;
            taps
        };
        Irs {
            ll: path(0, 0.6, 11),
            lr: path(14, 0.3, 12),
            rl: path(14, 0.3, 13),
            rr: path(0, 0.6, 14),
        }
    }

    #[test]
    fn the_level_is_that_of_the_core() {
        let want = 10f64.powf(headstage_core::HEADROOM_DB / 20.0) as f32;
        assert_eq!(HEADROOM, want);
    }

    #[test]
    fn below_the_ceiling_the_output_is_the_exact_convolution() {
        let irs = small_room();
        let n = 40_000;
        let input: Vec<[f32; 2]> = noise(n, 0.25, 1)
            .into_iter()
            .zip(noise(n, 0.25, 2))
            .map(|(l, r)| [l, r])
            .collect();
        let (shared, mut mixer) = mixer_for(&irs, false);
        let late = mixer.latency();
        let out = play(&mut mixer, &shared, &input);
        assert_eq!(shared.stats.limited.load(Relaxed), 0);
        let (mut error, mut level) = (0.0f64, 0.0f64);
        // Past the fades at the start.
        for i in 8000..n - late {
            for (ear, paths) in [[&irs.ll, &irs.rl], [&irs.lr, &irs.rr]].iter().enumerate() {
                let mut want = 0.0f64;
                for (speaker, h) in paths.iter().enumerate() {
                    for (k, &tap) in h.iter().enumerate().take(i + 1) {
                        want += f64::from(tap) * f64::from(input[i - k][speaker]);
                    }
                }
                want *= f64::from(HEADROOM);
                error += (f64::from(out[2 * (i + late) + ear]) - want).powi(2);
                level += want * want;
            }
        }
        let db = 10.0 * (error / level).log10();
        assert!(db < -90.0, "{db} dB");
    }

    #[test]
    fn loud_sound_is_limited_at_the_ceiling_and_the_meters_say_so() {
        for bypass in [false, true] {
            let loud = Irs {
                ll: vec![4.0],
                lr: Vec::new(),
                rl: Vec::new(),
                rr: vec![4.0],
            };
            // In bypass only a sound past full scale gets there.
            let level = if bypass { 3.0 } else { 0.9 };
            let (shared, mut mixer) = mixer_for(&loud, bypass);
            assert!(!shared.limiter_active());
            let input: Vec<[f32; 2]> = noise(9600, level, 5).iter().map(|&v| [v, -v]).collect();
            let out = play(&mut mixer, &shared, &input);
            assert!(out.iter().all(|v| v.abs() <= CEILING), "bypass {bypass}");
            assert!(out.iter().any(|v| v.abs() > 0.99 * CEILING));
            let limited = shared.stats.limited.load(Relaxed);
            assert!(limited > 1000, "{limited}");
            assert!(shared.limiter_active());
            // Still working a moment later, and not a second after that.
            play(&mut mixer, &shared, &vec![[0.0; 2]; 24_000]);
            assert!(shared.limiter_active());
            play(&mut mixer, &shared, &vec![[0.0; 2]; 48_000]);
            assert!(!shared.limiter_active());
            // Nor while paused.
            play(&mut mixer, &shared, &input);
            assert!(shared.limiter_active());
            shared.set_playing(false);
            assert!(!shared.limiter_active());
        }
    }

    /// K-weighted power of both ears, ITU-R BS.1770 at 48 kHz.
    fn loudness_power(out: &[f32]) -> f64 {
        const STAGES: [([f64; 3], [f64; 2]); 2] = [
            (
                [1.53512485958697, -2.69169618940638, 1.19839281085285],
                [-1.69065929318241, 0.73248077421585],
            ),
            ([1.0, -2.0, 1.0], [-1.99004745483398, 0.99007225036621]),
        ];
        let mut total = 0.0;
        for ear in 0..2 {
            let mut x: Vec<f64> = out
                .iter()
                .skip(ear)
                .step_by(2)
                .map(|&v| f64::from(v))
                .collect();
            for (b, a) in STAGES {
                let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
                for v in &mut x {
                    let y = b[0] * *v + b[1] * x1 + b[2] * x2 - a[0] * y1 - a[1] * y2;
                    (x2, x1, y2, y1) = (x1, *v, y1, y);
                    *v = y;
                }
            }
            total += x[12_000..].iter().map(|v| v * v).sum::<f64>();
        }
        total
    }

    /// Pink noise from 20 Hz to 20 kHz.
    fn pink(seed: u32) -> Vec<f32> {
        const N: usize = 1 << 18;
        let fft = realfft::RealFftPlanner::<f32>::new().plan_fft_inverse(N);
        let mut spectrum = fft.make_input_vec();
        let phase = noise(spectrum.len(), std::f32::consts::PI, seed);
        for (bin, (v, phase)) in spectrum.iter_mut().zip(phase).enumerate() {
            let hz = bin as f32 * 48_000.0 / N as f32;
            if (20.0..=20_000.0).contains(&hz) {
                let size = 1.0 / (bin as f32).sqrt();
                (v.re, v.im) = (size * phase.cos(), size * phase.sin());
            }
        }
        let mut out = fft.make_output_vec();
        fft.process(&mut spectrum, &mut out).unwrap();
        let rms = (out.iter().map(|v| v * v).sum::<f32>() / N as f32).sqrt();
        out.iter_mut().for_each(|v| *v *= 0.08 / rms);
        out
    }

    #[test]
    fn room_no_room_and_bypass_are_equally_loud() {
        let irs = room::match_loudness(small_room()).unwrap();
        let (left, right) = (pink(3), pink(4));
        let power = |irs: &Irs, bypass: bool| {
            // The same in both channels, and unrelated.
            [&left, &right]
                .into_iter()
                .map(|other| {
                    let input: Vec<[f32; 2]> =
                        left.iter().zip(other).map(|(&l, &r)| [l, r]).collect();
                    let (shared, mut mixer) = mixer_for(irs, bypass);
                    let out = play(&mut mixer, &shared, &input);
                    assert_eq!(shared.stats.limited.load(Relaxed), 0);
                    loudness_power(&out)
                })
                .sum::<f64>()
        };
        let none = power(&room::unity(), false);
        for (name, got) in [("room", power(&irs, false)), ("bypass", power(&irs, true))] {
            let db = 10.0 * (got / none).log10();
            assert!(db.abs() < 0.5, "{name}: {db} dB from no room");
        }
    }

    /// A room with each choice of ears, loaded as the app loads it.
    fn with_ears(test: &str) -> Vec<Irs> {
        let file = room::tests::room_file(test, "CR1.wav");
        std::iter::once(None)
            .chain(room::Ear::all().map(Some))
            .map(|ear| {
                let listener = ear.map(|ear| room::Listener { ear, angle: 30.0 });
                room::load(Some(&file), listener).unwrap()
            })
            .collect()
    }

    /// Changing the ears is a change of room, measured as one: no step larger
    /// than the sound itself makes, and no hole.
    #[test]
    fn changing_ears_while_playing_neither_clicks_nor_drops_out() {
        let rooms = with_ears("click");
        let peak = |left: &[f32]| left.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        let left = |out: &[f32]| -> Vec<f32> { out.iter().step_by(2).copied().collect() };
        // What each of them does while nothing changes.
        let (mut steepest, mut softest) = (0.0f32, f32::MAX);
        for irs in &rooms {
            let (shared, mut mixer) = mixer_for(irs, false);
            let mut at = 0;
            run(&mut mixer, &shared, 12_000, &mut at);
            let steady = run(&mut mixer, &shared, 4_000, &mut at);
            steepest = steepest.max(largest_step(&steady));
            softest = softest.min(peak(&left(&steady)));
        }
        let (shared, mut mixer) = mixer_for(&rooms[0], false);
        let mut at = 0;
        run(&mut mixer, &shared, 12_000, &mut at);
        let mut out = Vec::new();
        // Every choice once, and back to Recorded.
        for irs in rooms[1..].iter().chain(&rooms[..1]) {
            let set = Box::new(room::prepare(irs).unwrap());
            assert!(shared.next.push(set).is_ok());
            out.extend(run(&mut mixer, &shared, 8_000, &mut at));
            assert!(shared.retired.pop().is_some(), "the set was not taken");
        }
        let step = largest_step(&out);
        assert!(step < 1.2 * steepest, "step {step}, steady {steepest}");
        // A period of the tone is 314 samples.
        for (i, part) in left(&out).chunks_exact(480).enumerate() {
            let got = peak(part);
            assert!(got > 0.8 * softest, "hole at {i}: {got} of {softest}");
        }
    }

    #[test]
    fn every_ear_is_as_loud_as_recorded_and_leaves_the_limiter_alone() {
        let (left, right) = (pink(3), pink(4));
        let power = |irs: &Irs| {
            [&left, &right]
                .into_iter()
                .map(|other| {
                    let input: Vec<[f32; 2]> =
                        left.iter().zip(other).map(|(&l, &r)| [l, r]).collect();
                    let (shared, mut mixer) = mixer_for(irs, false);
                    let out = play(&mut mixer, &shared, &input);
                    assert_eq!(shared.stats.limited.load(Relaxed), 0);
                    loudness_power(&out)
                })
                .sum::<f64>()
        };
        let rooms = with_ears("level");
        let recorded = power(&rooms[0]);
        for (i, irs) in rooms.iter().enumerate().skip(1) {
            let db = 10.0 * (power(irs) / recorded).log10();
            assert!(db.abs() < 0.1, "ears {i}: {db} dB from recorded");
        }
    }

    #[test]
    fn a_new_track_after_a_flush_starts_without_an_edge() {
        let (shared, mut mixer) = mixer_for(&room::unity(), false);
        let mut at = 0;
        let mut out = run(&mut mixer, &shared, 2000, &mut at);
        // Music still waiting, as there always is.
        for _ in 0..4000 {
            let v = (at as f32 * 0.02).sin() * 0.5;
            shared.queue.push([v, v]).unwrap();
            at += 1;
        }
        shared.flush(|| {
            let mut block = [0.0; 2 * 192];
            mixer.render(&shared, &mut block);
            out.extend(block);
        });
        // The next source takes a moment, and starts in the middle of a wave.
        for _ in 0..5 {
            let mut block = [0.0; 2 * 192];
            mixer.render(&shared, &mut block);
            out.extend(block);
        }
        out.extend(play(&mut mixer, &shared, &vec![[0.5; 2]; 2000]));
        assert!((out.last().unwrap() - 0.5 * HEADROOM).abs() < 1e-6);
        let step = largest_step(&out);
        assert!(step < 0.008, "largest step {step}");
    }

    #[test]
    fn a_pause_counts_the_silence_that_follows_it() {
        let (shared, mut mixer) = mixer_for(&room::unity(), false);
        run(&mut mixer, &shared, 2000, &mut 0);
        assert_eq!(shared.quiet_frames(), 0);
        shared.set_playing(false);
        let out = run(&mut mixer, &shared, 2000, &mut 0);
        // What is counted as silent is silent.
        let quiet = shared.quiet_frames() as usize;
        let last = out.iter().rposition(|v| *v != 0.0).unwrap() / 2;
        assert!(quiet > 1000 && last < 2000 - quiet, "{quiet}, last {last}");
        shared.set_playing(true);
        assert_eq!(shared.quiet_frames(), 0);
    }

    /// The published corrections of four made-up headphones.
    fn correction(i: usize) -> [EqProfile; 2] {
        let text = [
            include_str!(
                "../../../../crates/headstage-eq/tests/fixtures/made-up-over-ear-a_ParametricEQ.txt"
            ),
            include_str!(
                "../../../../crates/headstage-eq/tests/fixtures/made-up-over-ear-b_ParametricEQ.txt"
            ),
            include_str!(
                "../../../../crates/headstage-eq/tests/fixtures/made-up-over-ear-c_ParametricEQ.txt"
            ),
            include_str!(
                "../../../../crates/headstage-eq/tests/fixtures/made-up-over-ear-d_ParametricEQ.txt"
            ),
        ];
        crate::eq::pair(headstage_eq::parse_parametric_eq(text[i]).unwrap())
    }

    fn bits(sound: &[f32]) -> Vec<u32> {
        sound.iter().map(|v| v.to_bits()).collect()
    }

    fn stereo(level: f32, len: usize) -> Vec<[f32; 2]> {
        let (left, right) = (noise(len, level, 21), noise(len, level, 22));
        left.into_iter().zip(right).map(|(l, r)| [l, r]).collect()
    }

    /// What this app played before it had a correction: the fades of a start,
    /// the room, the headroom, the limiter.
    fn without_the_step(irs: &Irs, bypass: bool, input: &[[f32; 2]]) -> Vec<f32> {
        let gate = |i: usize| (i + 1).min(GATE) as f32 / GATE as f32;
        let [mut l, mut r] = [0, 1].map(|ear| -> Vec<f32> {
            let faded = input.iter().enumerate();
            faded.map(|(i, v)| v[ear] * gate(i) * gate(i)).collect()
        });
        if !bypass {
            let mut room = Renderer::new(room::prepare(irs).unwrap(), FADE);
            let (mut a, mut b) = (vec![0.0; l.len()], vec![0.0; l.len()]);
            room.process(&l, &r, &mut a, &mut b);
            let faded = |v: Vec<f32>| v.iter().enumerate().map(|(i, v)| v * gate(i)).collect();
            (l, r) = (faded(a), faded(b));
        }
        l.iter_mut().chain(&mut r).for_each(|v| *v *= HEADROOM);
        Limiter::new(room::RATE).process(&mut l, &mut r);
        l.into_iter().zip(r).flat_map(|(l, r)| [l, r]).collect()
    }

    #[test]
    fn no_correction_is_bit_for_bit_the_app_without_the_step() {
        // Loud enough for the limiter to work.
        let input = stereo(1.0, 30_000);
        for (irs, bypass) in [
            (room::unity(), false),
            (small_room(), false),
            (small_room(), true),
        ] {
            let want = bits(&without_the_step(&irs, bypass, &input));
            let (shared, mut mixer) = mixer_for(&irs, bypass);
            assert!(bits(&play(&mut mixer, &shared, &input)) == want);

            // Nor does comparing, without a correction.
            let (shared, mut mixer) = mixer_for(&irs, bypass);
            shared.corrected.store(false, Relaxed);
            assert!(bits(&play(&mut mixer, &shared, &input)) == want);
        }
    }

    #[test]
    fn a_correction_that_was_there_leaves_nothing_behind() {
        // Too quiet for the limiter, which would remember.
        let input = stereo(0.1, 12_000);
        for bypass in [false, true] {
            let want = without_the_step(&small_room(), bypass, &input);
            let (shared, mut mixer) = mixer_for(&small_room(), bypass);
            shared.correct(Some(correction(0)));
            let mut out = play(&mut mixer, &shared, &input[..6000]);
            assert!(bits(&out) != bits(&want[..12_000]));
            shared.correct(None);
            out.extend(play(&mut mixer, &shared, &input[6000..]));
            assert_eq!(shared.stats.limited.load(Relaxed), 0);
            // The fade, and what the limiter delays.
            let settled = 2 * (6000 + FADE + mixer.latency());
            assert!(bits(&out[settled..]) == bits(&want[settled..]));
        }
    }

    #[test]
    fn corrected_and_not_corrected_are_equally_loud() {
        let input: Vec<[f32; 2]> = pink(3)
            .into_iter()
            .zip(pink(4))
            .map(|(l, r)| [l, r])
            .collect();
        let louder = crate::eq::pair(EqProfile {
            preamp_db: 0.0,
            bands: vec![headstage_eq::Band {
                kind: headstage_eq::FilterKind::Peak,
                freq_hz: 2000.0,
                gain_db: 6.0,
                q: 0.5,
            }],
        });
        let all = [
            correction(0),
            correction(1),
            correction(2),
            correction(3),
            louder,
        ];
        let plain = {
            let (shared, mut mixer) = mixer_for(&room::unity(), false);
            loudness_power(&play(&mut mixer, &shared, &input))
        };
        for (i, both) in all.into_iter().enumerate() {
            let [on, off] = [true, false].map(|corrected| {
                let (shared, _) = mixer_for(&room::unity(), false);
                shared.correct(Some(both.clone()));
                shared.corrected.store(corrected, Relaxed);
                let mut mixer = Mixer::new(room::prepare(&room::unity()).unwrap(), &shared);
                let out = play(&mut mixer, &shared, &input);
                assert_eq!(shared.stats.limited.load(Relaxed), 0);
                loudness_power(&out)
            });
            let db = 10.0 * (on / off).log10();
            println!("headphone {i}: corrected is {db:+.4} dB from not corrected");
            assert!(db.abs() < 0.1, "headphone {i}: {db} dB");
            // Neither is louder than with no correction at all.
            assert!(10.0 * (on / plain).log10() < 0.1);
        }
    }

    #[test]
    fn a_change_of_the_correction_has_no_step() {
        for bypass in [false, true] {
            let (shared, mut mixer) = mixer_for(&room::unity(), bypass);
            let mut at = 0;
            let mut out = Vec::new();
            let mut steady = 0.0f32;
            for change in [
                &(|| shared.correct(Some(correction(0)))) as &dyn Fn(),
                &|| shared.corrected.store(false, Relaxed),
                &|| shared.corrected.store(true, Relaxed),
                &|| shared.correct(Some(correction(3))),
                &|| shared.correct(None),
            ] {
                change();
                out.extend(run(&mut mixer, &shared, 9600, &mut at));
                steady = steady.max(largest_step(&out[out.len() - 2000..]));
            }
            let step = largest_step(&out);
            println!("bypass {bypass}: largest step {step}, without a change {steady}");
            assert!(step < 1.02 * steady, "{step}, steady {steady}");
        }
    }

    /// The published correction of a made-up headphone.
    fn made_up() -> EqProfile {
        let text = include_str!(
            "../../../../crates/headstage-eq/tests/fixtures/made-up-over-ear-a_ParametricEQ.txt"
        );
        headstage_eq::parse_parametric_eq(text).unwrap()
    }

    #[test]
    fn corrected_and_not_stay_equally_loud_with_the_sliders_off_zero() {
        let input: Vec<[f32; 2]> = pink(3)
            .into_iter()
            .zip(pink(4))
            .map(|(l, r)| [l, r])
            .collect();
        let power = |both: Correction, corrected: bool| {
            let (shared, _) = mixer_for(&room::unity(), false);
            shared.correct(both);
            shared.corrected.store(corrected, Relaxed);
            let mut mixer = Mixer::new(room::prepare(&room::unity()).unwrap(), &shared);
            let out = play(&mut mixer, &shared, &input);
            assert_eq!(shared.stats.limited.load(Relaxed), 0);
            loudness_power(&out)
        };
        let plain = power(None, true);
        for tone in [[12, 12], [-12, -12], [12, -12], [-12, 12], [3, 0]] {
            let both = crate::eq::mix(Some(made_up()), tone);
            let [on, off] = [true, false].map(|corrected| power(both.clone(), corrected));
            let db = 10.0 * (on / off).log10();
            println!(
                "sliders {tone:?}: corrected is {db:+.4} dB from not corrected, and \
                 {:+.2} dB from no correction and no sliders",
                10.0 * (off / plain).log10()
            );
            assert!(db.abs() < 0.1, "{tone:?}: {db} dB");
            assert!(10.0 * (off / plain).log10() < 0.1);
        }
    }

    #[test]
    fn corrected_or_not_is_heard_while_playing() {
        let last = |switches: &[bool]| {
            let (shared, mut mixer) = mixer_for(&room::unity(), false);
            shared.correct(crate::eq::mix(Some(made_up()), [8, -6]));
            let mut at = 0;
            let mut out = Vec::new();
            for &corrected in switches {
                shared.corrected.store(corrected, Relaxed);
                out = run(&mut mixer, &shared, 9600, &mut at);
            }
            out.split_off(out.len() - 2000)
        };
        let far = |a: &[f32], b: &[f32]| {
            let apart = a.iter().zip(b).map(|(a, b)| (a - b).abs());
            apart.fold(0.0, f32::max)
        };
        let [on, off] = [true, false].map(|corrected| last(&[corrected; 3]));
        assert!(far(&on, &off) > 0.01);
        // Switching over ends where starting there does.
        assert!(far(&last(&[true, true, false]), &off) < 1e-5);
        assert!(far(&last(&[true, false, true]), &on) < 1e-5);
    }

    #[test]
    fn moving_a_slider_does_not_click() {
        // How sharply the wave turns: a jump or a corner stands far out.
        let bend = |out: &[f32]| {
            let turn = |i: usize| (out[i] - 2.0 * out[i + 2] + out[i + 4]).abs();
            (0..out.len() - 4).map(turn).fold(0.0, f32::max)
        };
        for correction in [None, Some(made_up())] {
            let (shared, mut mixer) = mixer_for(&room::unity(), false);
            let set = |tone| shared.correct(crate::eq::mix(correction.clone(), tone));
            let mut at = 0;
            let mut out = Vec::new();
            let (mut step, mut turn) = (0.0f32, 0.0f32);
            // The sound and the correction come in first; that is not a slider.
            set([0, 0]);
            run(&mut mixer, &shared, 4800, &mut at);
            // Jumps, as far as from one end to the other, and back to zero.
            for tone in [
                [0, 0],
                [1, 0],
                [12, 0],
                [-12, 0],
                [0, 12],
                [0, -12],
                [12, 12],
                [0, 0],
            ] {
                set(tone);
                out.extend(run(&mut mixer, &shared, 9600, &mut at));
                step = step.max(largest_step(&out[out.len() - 2000..]));
                turn = turn.max(bend(&out[out.len() - 2000..]));
            }
            // A finger dragging: a new value every 4 ms, before the last is in.
            for steps in (-12..=12).chain((-12..=12).rev()) {
                set([steps, -steps]);
                out.extend(run(&mut mixer, &shared, 192, &mut at));
            }
            out.extend(run(&mut mixer, &shared, 9600, &mut at));
            let (got_step, got_turn) = (largest_step(&out), bend(&out));
            let with = correction.is_some();
            println!(
                "correction {with}: largest step {got_step} ({:.3} times that of a still \
                 slider), sharpest turn {got_turn} ({:.3} times)",
                got_step / step,
                got_turn / turn
            );
            assert!(got_step < 1.02 * step, "{got_step}, still {step}");
            assert!(got_turn < 1.1 * turn, "{got_turn}, still {turn}");
        }
    }

    #[test]
    fn full_scale_noise_through_room_and_correction_stays_under_the_ceiling() {
        let input = stereo(1.0, 48_000);
        for bypass in [false, true] {
            for i in 0..4 {
                let (shared, mut mixer) = mixer_for(&small_room(), bypass);
                shared.correct(Some(correction(i)));
                let out = play(&mut mixer, &shared, &input);
                let peak = out.iter().fold(0.0f32, |m, v| m.max(v.abs()));
                assert!(peak <= CEILING && peak > 0.1, "{peak}");
            }
        }
    }

    #[test]
    fn a_new_output_starts_with_the_correction() {
        let input = stereo(0.1, 4000);
        let (shared, mut old) = mixer_for(&room::unity(), false);
        shared.correct(Some(correction(1)));
        play(&mut old, &shared, &input);
        let new = || Mixer::new(room::prepare(&room::unity()).unwrap(), &shared);
        let out = play(&mut new(), &shared, &input);
        // The same again while the box still waits.
        shared.correct(Some(correction(1)));
        assert!(bits(&play(&mut new(), &shared, &input)) == bits(&out));

        let [on, _] = correction(1);
        let mut alone = EqProcessor::new(room::RATE as f32);
        alone.set_profile(&on);
        alone.set_enabled(true);
        let gate = |i: usize| (i + 1).min(GATE) as f32 / GATE as f32;
        let [mut l, mut r] = [0, 1].map(|ear| -> Vec<f32> {
            let faded = input.iter().enumerate();
            faded
                .map(|(i, v)| v[ear] * gate(i) * gate(i) * gate(i))
                .collect()
        });
        alone.process(&mut l, &mut r);
        let late = old.latency();
        for i in 0..input.len() - late {
            let got = out[2 * (i + late)];
            assert!((got - l[i] * HEADROOM).abs() < 1e-5, "{i}: {got}");
        }
    }

    #[test]
    fn a_pause_waits_until_the_correction_has_rung_out() {
        let band = headstage_eq::Band {
            kind: headstage_eq::FilterKind::Peak,
            freq_hz: 40.0,
            gain_db: 12.0,
            q: 8.0,
        };
        let ringing = EqProfile {
            preamp_db: 0.0,
            bands: vec![band],
        };
        let (shared, mut mixer) = mixer_for(&room::unity(), false);
        shared.correct(Some([ringing.clone(), ringing]));
        let hum = |i: usize| (i as f32 * 40.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.3;
        let input: Vec<[f32; 2]> = (0..24_000).map(|i| [hum(i); 2]).collect();
        play(&mut mixer, &shared, &input);
        shared.set_playing(false);
        let mut out = Vec::new();
        for _ in 0..500 {
            let mut block = [0.0; 2 * 192];
            mixer.render(&shared, &mut block);
            out.extend(block);
            if shared.quiet_frames() > 0 {
                break;
            }
        }
        let quiet = shared.quiet_frames() as usize;
        assert!(quiet > 0 && out.len() / 2 > 10 * GATE, "{}", out.len());
        let end = &out[out.len() - 2 * quiet..];
        assert!(end.iter().all(|v| v.abs() <= SILENT));
    }

    #[test]
    fn engine_time_covers_the_correction() {
        let cost = |corrected: bool| {
            let (shared, mut mixer) = mixer_for(&room::unity(), true);
            shared.correct(corrected.then(|| correction(0)));
            play(&mut mixer, &shared, &stereo(0.1, 96_000));
            shared.stats.engine_ns.load(Relaxed)
        };
        let least = |corrected| (0..5).map(|_| cost(corrected)).min().unwrap();
        let (with, without) = (least(true), least(false));
        println!("engine time for 2 s: {with} ns with a correction, {without} ns without");
        assert!(with > without);
    }

    /// Counts what this thread asks of the allocator.
    mod heap {
        use std::alloc::{GlobalAlloc, Layout, System};
        use std::cell::Cell;

        thread_local!(pub static CALLS: Cell<u64> = const { Cell::new(0) });
        struct Counting;
        // SAFETY: forwards to the system allocator unchanged.
        unsafe impl GlobalAlloc for Counting {
            unsafe fn alloc(&self, l: Layout) -> *mut u8 {
                let _ = CALLS.try_with(|c| c.set(c.get() + 1));
                unsafe { System.alloc(l) }
            }
            unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
                let _ = CALLS.try_with(|c| c.set(c.get() + 1));
                unsafe { System.dealloc(p, l) }
            }
        }
        #[global_allocator]
        static COUNTING: Counting = Counting;
    }

    #[test]
    fn preamp_boosts_room_and_bypass_equally_under_limiter_ceiling() {
        let shared = Shared::default();
        shared.set_playing(true);
        shared.set_preamp_db(6.0);
        let mut mixer = Mixer::new(room::prepare(&room::unity()).unwrap(), &shared);
        let mut room_out = vec![0.0; 2 * 2400];
        for _ in 0..2400 {
            shared.queue.push([0.4, -0.4]).unwrap();
        }
        mixer.render(&shared, &mut room_out);
        let room_tail = room_out[2 * 2399].abs();

        shared.bypass.store(true, Relaxed);
        let mut bypass_out = vec![0.0; 2 * 2400];
        for _ in 0..2400 {
            shared.queue.push([0.4, -0.4]).unwrap();
        }
        mixer.render(&shared, &mut bypass_out);
        let bypass_tail = bypass_out[2 * 2399].abs();
        let want = 0.4 * HEADROOM * 10.0f32.powf(6.0 / 20.0);
        assert!((room_tail - want).abs() < 1e-3, "room={room_tail}, want={want}");
        assert!((bypass_tail - want).abs() < 1e-3, "bypass={bypass_tail}, want={want}");

        // Even at +12 dB preamp with full-scale 1.0 input, the lookahead limiter caps at CEILING.
        shared.set_preamp_db(12.0);
        for _ in 0..2400 {
            shared.queue.push([1.0, -1.0]).unwrap();
        }
        let mut hot_out = vec![0.0; 2 * 2400];
        mixer.render(&shared, &mut hot_out);
        let top = hot_out.iter().fold(0.0f32, |a, v| a.max(v.abs()));
        assert!(top <= CEILING + 1e-5, "exceeded ceiling: {top}");
    }

    #[test]
    fn the_callback_never_allocates_or_frees() {
        let (shared, mut mixer) = mixer_for(&small_room(), false);
        let mut out = vec![0.0; 2 * 3840];
        for round in 0..6 {
            if round > 0 {
                let set = Box::new(room::prepare(&small_room()).unwrap());
                assert!(shared.next.push(set).is_ok());
            }
            shared.bypass.store(round % 2 == 1, Relaxed);
            if round != 3 {
                // Two at once: the callback may find both or only the second.
                shared.correct(None);
                shared.correct((round != 5).then(|| correction(round % 4)));
            }
            shared.corrected.store(round % 3 != 1, Relaxed);
            for _ in 0..3840 {
                shared.queue.push([0.9, -0.9]).unwrap();
            }
            let before = heap::CALLS.get();
            for _ in 0..3 {
                mixer.render(&shared, &mut out);
                shared.set_playing(round % 3 != 2);
            }
            assert_eq!(heap::CALLS.get(), before, "round {round}");
            while shared.queue.pop().is_some() {}
            shared.set_playing(true);
            drop(shared.retired.pop());
        }
        // The counter does count.
        let before = heap::CALLS.get();
        drop(std::hint::black_box(Box::new(0u8)));
        assert!(heap::CALLS.get() > before);
    }
}
