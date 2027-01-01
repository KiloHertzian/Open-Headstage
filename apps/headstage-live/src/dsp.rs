//! Everything that happens to the sound, on the audio thread.
//!
//! Nothing here allocates, frees, locks, logs or calls the system after
//! [`Processor::new`].

use crate::mailbox::Mailbox;
use headstage_core::{CEILING, FilterSet, HEADROOM_DB, Limiter, MAX_TAPS, Renderer, TurnRenderer};
use headstage_eq::{EqProcessor, EqProfile, loudness_db};
use std::ops::Deref;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::atomic::{Ordering::Acquire, Ordering::Release};

/// Samples handled at a time.
const CHUNK: usize = 256;
/// Length of the room crossfade, in samples.
const ROOM_FADE: usize = 1920;
/// Length of the bypass, volume, mute, limiter and correction fades, in seconds.
const FADE_SECONDS: f32 = 0.02;
/// Louder input than this is a fault, not sound.
const INPUT_LIMIT: f32 = 16.0;
/// Speakers of a film: front left and right, centre, side left and right, back left and right.
pub const FILM: usize = 7;
/// Gain of the bass channel in each of the two front speakers. It is meant to be 10 dB louder
/// than the others, and the two together make up 6 dB of that.
const BASS: f32 = 1.584_893_2;
/// After this many silent samples no film room has anything left to say: the longest one, and all
/// that the renderer still holds back.
const FORGOTTEN: usize = MAX_TAPS + (1 << 16);
/// Share of the centre in each ear, and of a surround speaker in its own, without a room.
pub const HALF_POWER: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// What each ear gets of a speaker without a room: left, right.
pub fn without_room(speaker: usize) -> [f32; 2] {
    match speaker {
        0 => [1.0, 0.0],
        1 => [0.0, 1.0],
        2 => [HALF_POWER, HALF_POWER],
        3 | 5 => [HALF_POWER, 0.0],
        _ => [0.0, HALF_POWER],
    }
}

/// A room ready for the audio thread, as loud as the original sound.
pub struct Package<const N: usize = 2> {
    /// Empty once the audio thread has taken the filters out.
    pub filters: Option<Box<FilterSet<N>>>,
    /// Optional 360-degree multi-angle HRTF/BRIR interpolation engine for head tracking.
    pub turn: Option<Box<TurnRenderer<N>>>,
    /// Sample rate the filters were made for; 0 fits every rate.
    pub rate: u32,
}

impl<const N: usize> Package<N> {
    /// No room: stereo passes unchanged, and a film is mixed down to stereo.
    pub fn identity() -> Self {
        let paths = std::array::from_fn(|speaker| {
            without_room(speaker).map(|gain| if gain == 0.0 { Vec::new() } else { vec![gain] })
        });
        let set = FilterSet::from_paths(&paths).unwrap_or_else(|_| unreachable!("finite taps"));
        Self {
            filters: Some(Box::new(set)),
            turn: None,
            rate: 0,
        }
    }
}

/// The last step before the output, made for one sample rate.
pub struct Guard {
    limiter: Limiter,
    rate: u32,
}

impl Guard {
    /// Allocates.
    pub fn new(rate: u32) -> Self {
        Self {
            limiter: Limiter::new(rate),
            rate,
        }
    }
}

/// What a [`Correction`] plays.
#[derive(Clone, Copy, PartialEq)]
enum Plays {
    Corrected,
    /// The original sound, as loud as the corrected one.
    Matched,
    /// The original sound, bit for bit.
    Original,
}

/// The correction of the headphones, made for one sample rate.
pub struct Correction {
    eq: EqProcessor,
    /// With the correction, and without it at the same loudness. `None` changes nothing.
    pair: Option<[EqProfile; 2]>,
    /// 0 fits every rate.
    pub rate: u32,
    /// What `eq` was last told to play.
    told: Option<Plays>,
}

impl Correction {
    /// Allocates.
    pub fn new(profile: Option<&EqProfile>, rate: u32) -> Self {
        Self {
            eq: EqProcessor::new(rate as f32),
            pair: profile.map(|profile| pair(profile.clone(), rate as f32)),
            rate: if profile.is_some() { rate } else { 0 },
            told: None,
        }
    }

    fn aim(&mut self, controls: &Controls, rate: u32) {
        let Some([corrected, matched]) = &self.pair else {
            return;
        };
        let plays = if controls.other_output.load(Relaxed) {
            Plays::Original
        } else if controls.corrected.load(Relaxed) && self.rate == rate {
            Plays::Corrected
        } else {
            // Filters made for another rate would be out of tune.
            Plays::Matched
        };
        if self.told == Some(plays) {
            return;
        }
        self.told = Some(plays);
        match plays {
            Plays::Corrected => self.eq.set_profile(corrected),
            Plays::Matched => self.eq.set_profile(matched),
            Plays::Original => {}
        }
        self.eq.set_enabled(plays != Plays::Original);
    }

    fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        if self.pair.is_some() {
            self.eq.process(l, r);
        }
    }

    /// Forgets the sound heard so far.
    fn reset(&mut self) {
        if self.pair.is_some() {
            self.eq = EqProcessor::new(self.rate as f32);
            self.told = None;
        }
    }
}

/// What to play with the correction and without it, equally loud. Neither is louder than the
/// profile or the original sound.
fn pair(mut on: EqProfile, rate: f32) -> [EqProfile; 2] {
    let louder = loudness_db(&on, rate);
    on.preamp_db -= louder.max(0.0);
    let off = EqProfile {
        preamp_db: louder.min(0.0),
        bands: Vec::new(),
    };
    [on, off]
}

/// What the person and the rules decide. It holds for music and for films.
pub struct Controls {
    /// The person hears the correction, and not the original sound at the same loudness.
    pub corrected: AtomicBool,
    /// The sound goes to another output than the headphones it is tied to, so the correction
    /// does not belong there.
    pub other_output: AtomicBool,
    pub bypass: AtomicBool,
    /// Linear gain with the headroom in it, as bits.
    volume: AtomicU32,
    /// Fade to silence: the program is closing.
    pub closing: AtomicBool,
    /// Fade to silence: the output feeds back into our input.
    pub feedback: AtomicBool,
    /// Head yaw angle in degrees (positive left), stored as `f32::to_bits`.
    head_turn: AtomicU32,
    /// True when the user explicitly enabled head tracking (Off by default).
    pub head_tracking_on: AtomicBool,
    /// Tripped if a downstream filter ever produces non-finite samples; mutes until cleared.
    pub fault_tripped: AtomicBool,
}

impl Controls {
    pub fn set_volume_db(&self, db: f64) {
        let gain = 10f64.powf((db.clamp(-60.0, 0.0) + HEADROOM_DB) / 20.0) as f32;
        self.volume.store(gain.to_bits(), Relaxed);
    }

    fn volume(&self) -> f32 {
        f32::from_bits(self.volume.load(Relaxed))
    }

    pub fn set_head_turn_deg(&self, deg: f32) {
        let clean = if deg.is_finite() {
            (deg + 180.0).rem_euclid(360.0) - 180.0
        } else {
            0.0
        };
        self.head_turn.store(clean.to_bits(), Relaxed);
    }

    pub fn head_turn_deg(&self) -> f32 {
        f32::from_bits(self.head_turn.load(Relaxed))
    }
}

/// What the audio thread and the rest of the program share about one sound path of `N` speakers.
pub struct Shared<const N: usize = 2> {
    controls: Arc<Controls>,
    /// Newest room, on its way to the audio thread.
    pub incoming: Mailbox<Package<N>>,
    /// Replaced room, on its way back to be freed.
    pub retired: Mailbox<Package<N>>,
    /// Limiter for a new sample rate, on its way to the audio thread.
    pub incoming_guard: Mailbox<Guard>,
    /// Replaced limiter, on its way back to be freed.
    pub retired_guard: Mailbox<Guard>,
    /// Newest headphone correction, on its way to the audio thread.
    pub incoming_correction: Mailbox<Correction>,
    /// Replaced correction, on its way back to be freed.
    pub retired_correction: Mailbox<Correction>,
    /// Newest custom transient response (`.irs`/`.wav`), on its way to the audio thread.
    pub incoming_transient: Mailbox<Package<2>>,
    /// Replaced custom transient response, on its way back to be freed.
    pub retired_transient: Mailbox<Package<2>>,
    /// Samples between our input and our output.
    pub delay: AtomicU32,
    /// The graph's sample rate.
    pub rate: AtomicU32,
    /// Buffer length in samples.
    pub quantum: AtomicU32,
    /// The fade to silence is complete.
    pub silent: AtomicBool,
    /// Sound is running through the streams.
    pub streaming: AtomicBool,
    /// Forget the sound heard so far before the next buffer.
    pub reset: AtomicBool,
    pub late_blocks: AtomicU64,
    /// Times the graph went on without us because we were woken too late.
    pub missed_blocks: AtomicU64,
    /// Frames the limiter turned down.
    pub limited: AtomicU64,
    /// Highest sample of each ear before the limiter, as bits. Only for display.
    peaks: [AtomicU32; 2],
    /// Highest post-output 4x True Peak (ITU-R BS.1770) since last clear.
    max_true_peak: AtomicU32,
    /// Latched true when post-output 4x True Peak crossed `-0.1 dBTP` (`TRUE_PEAK_CLIP`).
    clip_latched: AtomicBool,
    /// Frames remaining in the 1-second amber `LIMIT` indicator hold.
    limiting_hold: AtomicU32,
    /// The same for each channel of a film as it comes in: the speakers, then the bass.
    heard: [AtomicU32; FILM + 1],
}

impl<const N: usize> Deref for Shared<N> {
    type Target = Controls;

    fn deref(&self) -> &Controls {
        &self.controls
    }
}

impl Shared {
    pub fn new(rate: u32, quantum: u32) -> Self {
        let controls = Controls {
            corrected: AtomicBool::new(true),
            other_output: AtomicBool::new(false),
            bypass: AtomicBool::new(false),
            volume: AtomicU32::new(0),
            closing: AtomicBool::new(false),
            feedback: AtomicBool::new(false),
            head_turn: AtomicU32::new(0.0f32.to_bits()),
            head_tracking_on: AtomicBool::new(false),
            fault_tripped: AtomicBool::new(false),
        };
        controls.set_volume_db(0.0);
        Self::with(Arc::new(controls), rate, quantum)
    }

    /// The path of the films beside this one. Volume, rules and correction are the same.
    pub fn films(&self) -> Shared<FILM> {
        let (rate, quantum) = (self.rate.load(Relaxed), self.quantum.load(Relaxed));
        Shared::with(self.controls.clone(), rate, quantum)
    }
}

impl<const N: usize> Shared<N> {
    fn with(controls: Arc<Controls>, rate: u32, quantum: u32) -> Self {
        Self {
            controls,
            incoming: Mailbox::new(),
            retired: Mailbox::new(),
            incoming_guard: Mailbox::new(),
            retired_guard: Mailbox::new(),
            incoming_correction: Mailbox::new(),
            retired_correction: Mailbox::new(),
            incoming_transient: Mailbox::new(),
            retired_transient: Mailbox::new(),
            delay: AtomicU32::new(0),
            rate: AtomicU32::new(rate),
            quantum: AtomicU32::new(quantum),
            silent: AtomicBool::new(false),
            streaming: AtomicBool::new(false),
            reset: AtomicBool::new(false),
            late_blocks: AtomicU64::new(0),
            missed_blocks: AtomicU64::new(0),
            limited: AtomicU64::new(0),
            peaks: [const { AtomicU32::new(0) }; 2],
            max_true_peak: AtomicU32::new(0),
            clip_latched: AtomicBool::new(false),
            limiting_hold: AtomicU32::new(0),
            heard: [const { AtomicU32::new(0) }; FILM + 1],
        }
    }

    /// The highest samples since the last call: left, right.
    pub fn take_peaks(&self) -> [f32; 2] {
        take(&self.peaks)
    }

    pub fn max_true_peak(&self) -> f32 {
        f32::from_bits(self.max_true_peak.load(Relaxed))
    }

    pub fn clip_latched(&self) -> bool {
        self.clip_latched.load(Relaxed)
    }

    pub fn limiting_active(&self) -> bool {
        self.limiting_hold.load(Relaxed) > 0
    }

    pub fn clear_output_clip(&self) {
        self.clip_latched.store(false, Relaxed);
        self.max_true_peak.store(0, Relaxed);
        self.limiting_hold.store(0, Relaxed);
    }

    /// The quit fade is over, or there was nothing to fade.
    pub fn at_rest(&self) -> bool {
        !self.streaming.load(Relaxed) || self.silent.load(Relaxed)
    }
}

impl Shared<FILM> {
    /// The highest samples that came in since the last call: each speaker, then the bass.
    pub fn take_heard(&self) -> [f32; FILM + 1] {
        take(&self.heard)
    }
}

fn take<const C: usize>(peaks: &[AtomicU32; C]) -> [f32; C] {
    std::array::from_fn(|i| f32::from_bits(peaks[i].swap(0, Relaxed)))
}

fn raise(tops: &[AtomicU32], peaks: &[f32]) {
    for (top, peak) in tops.iter().zip(peaks) {
        // The bits of numbers from zero up have the order of the numbers.
        top.fetch_max(peak.to_bits(), Relaxed);
    }
}

/// A gain that moves in a straight line and lands exactly on its target.
struct Ramp {
    value: f32,
    target: f32,
    step: f32,
    left: u32,
}

impl Ramp {
    fn new(value: f32) -> Self {
        Self {
            value,
            target: value,
            step: 0.0,
            left: 0,
        }
    }

    fn aim(&mut self, target: f32, samples: u32) {
        if target != self.target {
            self.target = target;
            self.left = samples.max(1);
            self.step = (target - self.value) / self.left as f32;
        }
    }

    fn snap(&mut self) {
        self.value = self.target;
        self.left = 0;
    }

    #[inline]
    fn next(&mut self) -> f32 {
        if self.left > 0 {
            self.left -= 1;
            self.value = if self.left == 0 {
                self.target
            } else {
                self.value + self.step
            };
        }
        self.value
    }
}

/// Lock-free binaural head-rotation delay + contralateral shadow stage (zero heap allocation).
struct HeadTurn {
    ring: [[f32; 128]; 2],
    pos: usize,
    delay_l: f32,
    delay_r: f32,
    gain_l: f32,
    gain_r: f32,
    lp_l: f32,
    lp_r: f32,
}

impl HeadTurn {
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

    fn reset(&mut self) {
        *self = Self::new();
    }

    fn process(&mut self, turn_deg: f32, rate: u32, l: &mut [f32], r: &mut [f32]) {
        // Positive `turn_deg` = listener turned left -> virtual speakers shift right (`side < 0`),
        // so right ear is nearer (0 delay) and left ear is delayed by full Woodworth ITD (~0..0.66 ms).
        let active = turn_deg.abs() > 0.05;
        let resting = !active
            && self.delay_l < 1e-4
            && self.delay_r < 1e-4
            && (self.gain_l - 1.0).abs() < 1e-4
            && (self.gain_r - 1.0).abs() < 1e-4;
        if resting {
            // Keep delay ring warm while leaving every bit of `l` and `r` untouched.
            for (&sl, &sr) in l.iter().zip(r.iter()) {
                self.ring[0][self.pos] = sl;
                self.ring[1][self.pos] = sr;
                self.lp_l = sl;
                self.lp_r = sr;
                self.pos = (self.pos + 1) & 127;
            }
            return;
        }
        let side = (-turn_deg.to_radians().sin()).clamp(-1.0, 1.0);
        let full_itd = 0.000_66 * (rate.max(8_000) as f32) * side.abs();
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

/// The room, the custom transient stage, the headphone correction, the volume and the limiter.
pub struct Processor<const N: usize = 2> {
    renderer: Renderer<N>,
    turn_renderer: Option<Box<TurnRenderer<N>>>,
    turn_active: bool,
    /// Rate of the room now sounding, and of the one fading in.
    active_rate: u32,
    next_rate: u32,
    /// The empty box of the room fading in; it carries the old filters away.
    carrier: Option<Box<Package<N>>>,
    /// Old filters that the worker has not made room for yet.
    leaving: Option<Box<Package<N>>>,
    /// Custom speaker transient response stage (stereo).
    transient: Renderer<2>,
    transient_active_rate: u32,
    transient_next_rate: u32,
    transient_carrier: Option<Box<Package<2>>>,
    transient_leaving: Option<Box<Package<2>>>,
    head_turn: HeadTurn,
    /// 1 with the simulation, 0 with the original sound.
    wet: Ramp,
    volume: Ramp,
    guard: Box<Guard>,
    /// Limiter for a new rate. It runs along until it holds the same sound,
    /// then the output glides over to it.
    next_guard: Option<Box<Guard>>,
    /// Samples until that glide starts.
    guard_wait: u32,
    guard_fade: Ramp,
    /// Old limiter that the worker has not made room for yet.
    leaving_guard: Option<Box<Guard>>,
    correction: Box<Correction>,
    /// Correction that fades in.
    next_correction: Option<Box<Correction>>,
    correction_fade: Ramp,
    /// Old correction that the worker has not made room for yet.
    leaving_correction: Option<Box<Correction>>,
    true_peak: headstage_core::TruePeakMeter,
    /// Samples since the volume reached zero.
    quiet: usize,
    /// Samples since the last sound came in. Only counted for a film.
    unheard: usize,
    /// No sound has gone out since the start or the last reset.
    fresh: bool,
    input: [[f32; CHUNK]; N],
    /// A film without the room. Stereo needs no copy: that is the input.
    mixed: [[f32; CHUNK]; 2],
    room: [[f32; CHUNK]; 2],
    next: [[f32; CHUNK]; 2],
}

impl<const N: usize> Processor<N> {
    /// Allocates. Starts in the room waiting in `shared`, if there is one.
    pub fn new(shared: &Shared<N>) -> Self {
        let mut first = shared
            .incoming
            .take()
            .unwrap_or_else(|| Box::new(Package::identity()));
        let filters = first
            .filters
            .take()
            .unwrap_or_else(|| unreachable!("a waiting room is full"));
        let turn_renderer = first.turn.take();
        let mut first_tr = shared
            .incoming_transient
            .take()
            .unwrap_or_else(|| Box::new(Package::<2>::identity()));
        let tr_filters = first_tr
            .filters
            .take()
            .unwrap_or_else(|| unreachable!("a waiting transient filter is full"));
        let guard = Box::new(Guard::new(shared.rate.load(Relaxed)));
        let correction = shared.incoming_correction.take();
        let correction = correction.unwrap_or_else(|| Box::new(Correction::new(None, 48_000)));
        shared.delay.store(guard.limiter.latency() as u32, Relaxed);
        Self {
            renderer: Renderer::new(*filters, ROOM_FADE),
            turn_renderer,
            turn_active: false,
            active_rate: first.rate,
            next_rate: first.rate,
            carrier: None,
            leaving: None,
            transient: Renderer::new(*tr_filters, ROOM_FADE),
            transient_active_rate: first_tr.rate,
            transient_next_rate: first_tr.rate,
            transient_carrier: None,
            transient_leaving: None,
            head_turn: HeadTurn::new(),
            wet: Ramp::new(1.0),
            volume: Ramp::new(shared.volume()),
            guard,
            next_guard: None,
            guard_wait: 0,
            guard_fade: Ramp::new(0.0),
            leaving_guard: None,
            correction,
            next_correction: None,
            correction_fade: Ramp::new(0.0),
            leaving_correction: None,
            true_peak: headstage_core::TruePeakMeter::new(),
            quiet: 0,
            unheard: 0,
            fresh: true,
            input: [[0.0; CHUNK]; N],
            mixed: [[0.0; CHUNK]; 2],
            room: [[0.0; CHUNK]; 2],
            next: [[0.0; CHUNK]; 2],
        }
    }

    /// Renders one buffer without a bass channel.
    #[cfg(test)]
    pub fn process(&mut self, shared: &Shared<N>, input: [&[f32]; N], output: [&mut [f32]; 2]) {
        self.process_with_bass(shared, input, &[], output);
    }

    /// Renders one buffer: a channel for each speaker, and a film's bass channel. Missing input
    /// counts as silence.
    pub fn process_with_bass(
        &mut self,
        shared: &Shared<N>,
        input: [&[f32]; N],
        bass: &[f32],
        output: [&mut [f32]; 2],
    ) {
        let [out_l, out_r] = output;
        let len = out_l.len().min(out_r.len());
        self.start_buffer(shared);
        let mut limited = 0u64;
        let mut peaks = [0f32; 2];
        let mut heard = [0f32; FILM + 1];
        let mut at = 0;
        while at < len {
            let n = CHUNK.min(len - at);
            for (clean, raw) in self.input.iter_mut().zip(input) {
                let raw = raw.get(at..).unwrap_or(&[]);
                for (i, c) in clean[..n].iter_mut().enumerate() {
                    *c = clean_sample(raw.get(i).copied().unwrap_or(0.0));
                }
            }
            if N == FILM {
                self.prepare_film(bass.get(at..).unwrap_or(&[]), n, &mut heard);
            }
            let [room_l, room_r] = &mut self.room;
            let tracking_on = shared.head_tracking_on.load(Relaxed);
            let turn_deg = shared.head_turn_deg();
            let mut used_turn_renderer = false;
            if N == FILM && self.unheard > FORGOTTEN && self.carrier.is_none() {
                // An open level meter keeps us awake while nothing plays. The renderer holds
                // nothing but silence, so it can stand still.
                room_l[..n].fill(0.0);
                room_r[..n].fill(0.0);
            } else {
                let speakers = std::array::from_fn(|speaker| &self.input[speaker][..n]);
                if tracking_on && self.carrier.is_none() {
                    if let Some(turn_r) = &mut self.turn_renderer {
                        if !self.turn_active {
                            turn_r.reset();
                            self.turn_active = true;
                        }
                        turn_r.render(turn_deg, speakers, &mut room_l[..n], &mut room_r[..n]);
                        used_turn_renderer = true;
                    }
                }
                if !used_turn_renderer {
                    if self.turn_active {
                        self.renderer.reset();
                        self.turn_active = false;
                    }
                    self.renderer
                        .render_speakers(speakers, &mut room_l[..n], &mut room_r[..n]);
                }
            }
            let rate = shared.rate.load(Relaxed);
            if self.transient_active_rate == rate || self.transient_carrier.is_some() {
                let [tr_in_l, tr_in_r] = &mut self.next;
                tr_in_l[..n].copy_from_slice(&room_l[..n]);
                tr_in_r[..n].copy_from_slice(&room_r[..n]);
                self.transient
                    .process(&tr_in_l[..n], &tr_in_r[..n], &mut room_l[..n], &mut room_r[..n]);
            }
            let fallback_turn = if !used_turn_renderer && (tracking_on || turn_deg.abs() > 0.05) {
                turn_deg.clamp(-90.0, 90.0)
            } else {
                0.0
            };
            self.head_turn
                .process(fallback_turn, rate, &mut room_l[..n], &mut room_r[..n]);
            let [in_l, in_r] = if N == FILM {
                [&self.mixed[0], &self.mixed[1]]
            } else {
                [&self.input[0], &self.input[1]]
            };
            for i in 0..n {
                let wet = self.wet.next();
                let dry = 1.0 - wet;
                let mix = |room: f32, original: f32| room * wet + original * dry;
                (room_l[i], room_r[i]) = (mix(room_l[i], in_l[i]), mix(room_r[i], in_r[i]));
            }
            // After the mix, because the headphones are the same with and without the room.
            self.correct(n);
            let [room_l, room_r] = &mut self.room;
            for (l, r) in room_l[..n].iter_mut().zip(&mut room_r[..n]) {
                let volume = self.volume.next();
                self.quiet = if volume == 0.0 { self.quiet + 1 } else { 0 };
                (*l, *r) = (*l * volume, *r * volume);
                peaks = [peaks[0].max(l.abs()), peaks[1].max(r.abs())];
            }
            limited += self.limit(n);
            let mut fault = false;
            for s in self.room[0][..n].iter().chain(&self.room[1][..n]) {
                if !s.is_finite() || s.abs() > 2.0 {
                    fault = true;
                    break;
                }
            }
            if fault {
                shared.fault_tripped.store(true, Relaxed);
                out_l[at..at + n].fill(0.0);
                out_r[at..at + n].fill(0.0);
                self.true_peak.reset();
            } else {
                out_l[at..at + n].copy_from_slice(&self.room[0][..n]);
                out_r[at..at + n].copy_from_slice(&self.room[1][..n]);
                let [tp_l, tp_r] = self.true_peak.process(&out_l[at..at + n], &out_r[at..at + n]);
                let tp = tp_l.max(tp_r);
                if tp > 0.0 {
                    shared.max_true_peak.fetch_max(tp.to_bits(), Relaxed);
                }
                if tp >= headstage_core::TRUE_PEAK_CLIP {
                    shared.clip_latched.store(true, Relaxed);
                }
            }
            at += n;
        }
        if limited > 0 {
            shared.limited.fetch_add(limited, Relaxed);
            shared
                .limiting_hold
                .store(shared.rate.load(Relaxed).max(8_000), Relaxed);
        } else {
            let prev = shared.limiting_hold.load(Relaxed);
            if prev > 0 {
                shared
                    .limiting_hold
                    .store(prev.saturating_sub(len as u32), Relaxed);
            }
        }
        raise(&shared.peaks, &peaks);
        if N == FILM {
            raise(&shared.heard, &heard);
        }
        self.end_buffer(shared);
    }

    /// Notes how loud each channel of a film is, mixes the sound without a room, which has no
    /// bass channel, and then gives the bass channel to the front speakers. `n` samples.
    fn prepare_film(&mut self, bass: &[f32], n: usize, heard: &mut [f32; FILM + 1]) {
        for (top, channel) in heard.iter_mut().zip(&self.input) {
            *top = channel[..n].iter().fold(*top, |top, x| top.max(x.abs()));
        }
        for (ear, mixed) in self.mixed.iter_mut().enumerate() {
            mixed[..n].fill(0.0);
            for (speaker, channel) in self.input.iter().enumerate() {
                let gain = without_room(speaker)[ear];
                if gain != 0.0 {
                    for (sum, x) in mixed[..n].iter_mut().zip(channel) {
                        *sum += gain * x;
                    }
                }
            }
        }
        let [left, right, ..] = &mut self.input[..] else {
            return;
        };
        for ((l, r), raw) in left[..n].iter_mut().zip(&mut right[..n]).zip(bass) {
            let x = clean_sample(*raw);
            heard[FILM] = heard[FILM].max(x.abs());
            (*l, *r) = (*l + BASS * x, *r + BASS * x);
        }
        let silent = self.input.iter().all(|c| c[..n].iter().all(|x| *x == 0.0));
        self.unheard = if silent { self.unheard + n } else { 0 };
    }

    /// Corrects the first `n` samples of `room` for the headphones.
    fn correct(&mut self, n: usize) {
        let [l, r] = &mut self.room;
        let (l, r) = (&mut l[..n], &mut r[..n]);
        let Some(next) = &mut self.next_correction else {
            self.correction.process(l, r);
            return;
        };
        let [next_l, next_r] = &mut self.next;
        let (next_l, next_r) = (&mut next_l[..n], &mut next_r[..n]);
        next_l.copy_from_slice(l);
        next_r.copy_from_slice(r);
        self.correction.process(l, r);
        next.process(next_l, next_r);
        for i in 0..n {
            let along = self.correction_fade.next();
            // Starts and ends without a corner.
            let share = along * along * (3.0 - 2.0 * along);
            l[i] += (next_l[i] - l[i]) * share;
            r[i] += (next_r[i] - r[i]) * share;
        }
    }

    /// Takes a new correction, or finishes the change to one. Old and new play at the same time
    /// while one fades into the other, so they may be made for different rates.
    fn change_correction(&mut self, shared: &Shared<N>, rate: u32, fade: u32) {
        if self.next_correction.is_none() && self.leaving_correction.is_none() {
            if let Some(correction) = shared.incoming_correction.take() {
                self.next_correction = Some(correction);
                self.correction_fade = Ramp::new(0.0);
                self.correction_fade.aim(1.0, fade);
            }
        }
        if self.fresh || self.correction_fade.left == 0 {
            if let Some(next) = self.next_correction.take() {
                let old = std::mem::replace(&mut self.correction, next);
                self.leaving_correction = Some(old);
            }
        }
        self.correction.aim(shared, rate);
        if let Some(next) = &mut self.next_correction {
            next.aim(shared, rate);
        }
    }

    /// Limits the first `n` samples of `room`. Returns the frames turned down.
    fn limit(&mut self, n: usize) -> u64 {
        let [l, r] = &mut self.room;
        let (l, r) = (&mut l[..n], &mut r[..n]);
        let Some(next) = &mut self.next_guard else {
            return self.guard.limiter.process(l, r);
        };
        let [next_l, next_r] = &mut self.next;
        let (next_l, next_r) = (&mut next_l[..n], &mut next_r[..n]);
        next_l.copy_from_slice(l);
        next_r.copy_from_slice(r);
        let limited = self.guard.limiter.process(l, r);
        next.limiter.process(next_l, next_r);
        for i in 0..n {
            if self.guard_wait > 0 {
                self.guard_wait -= 1;
                continue;
            }
            let share = self.guard_fade.next();
            let glide = |old: f32, new: f32| {
                let mixed = old * (1.0 - share) + new * share;
                mixed.clamp(-CEILING, CEILING)
            };
            l[i] = glide(l[i], next_l[i]);
            r[i] = glide(r[i], next_r[i]);
        }
        limited
    }

    /// Takes a limiter for a new rate, or finishes the change to one.
    fn change_guard(&mut self, shared: &Shared<N>, rate: u32, fade: u32) {
        if self.next_guard.is_none() && self.leaving_guard.is_none() {
            if let Some(guard) = shared.incoming_guard.take() {
                if guard.rate == rate && guard.rate != self.guard.rate {
                    self.next_guard = Some(guard);
                    self.guard_wait = fade;
                    self.guard_fade = Ramp::new(0.0);
                    self.guard_fade.aim(1.0, fade);
                } else {
                    self.leaving_guard = Some(guard);
                }
            }
        }
        let arrived = self.guard_wait == 0 && self.guard_fade.left == 0;
        if self.fresh || arrived {
            if let Some(next) = self.next_guard.take() {
                let old = std::mem::replace(&mut self.guard, next);
                self.leaving_guard = Some(old);
                let delay = self.guard.limiter.latency();
                shared.delay.store(delay as u32, Relaxed);
            }
        }
    }

    fn start_buffer(&mut self, shared: &Shared<N>) {
        if shared.reset.swap(false, Acquire) {
            self.renderer.reset();
            self.transient.reset();
            self.head_turn.reset();
            if let Some(turn_r) = &mut self.turn_renderer {
                turn_r.reset();
            }
            self.turn_active = false;
            shared.fault_tripped.store(false, Relaxed);
            self.collect();
            self.guard.limiter.reset();
            if let Some(next) = &mut self.next_guard {
                next.limiter.reset();
            }
            self.correction.reset();
            if let Some(next) = &mut self.next_correction {
                next.reset();
            }
            self.fresh = true;
        }
        self.send_back(shared);
        if self.carrier.is_none() && self.leaving.is_none() {
            if let Some(room) = shared.incoming.take() {
                self.enter(room);
            }
        }
        if self.transient_carrier.is_none() && self.transient_leaving.is_none() {
            if let Some(tr) = shared.incoming_transient.take() {
                self.enter_transient(tr);
            }
        }

        let rate = shared.rate.load(Relaxed);
        // Films without a room are mixed down here, because the renderer gets the bass too.
        let fits = self.active_rate == rate || (self.active_rate == 0 && N != FILM);
        let fade = (rate as f32 * FADE_SECONDS) as u32;
        // A room made for another rate would be out of tune, so the original
        // sound plays until the converted room is in.
        let wet = fits && !shared.bypass.load(Relaxed);
        self.wet.aim(if wet { 1.0 } else { 0.0 }, fade);
        let mute = shared.closing.load(Relaxed)
            || shared.feedback.load(Relaxed)
            || shared.fault_tripped.load(Relaxed);
        self.volume
            .aim(if mute { 0.0 } else { shared.volume() }, fade);
        self.change_guard(shared, rate, fade);
        self.change_correction(shared, rate, fade);
        if self.fresh {
            self.wet.snap();
            self.volume.snap();
            self.fresh = false;
        }
    }

    fn end_buffer(&mut self, shared: &Shared<N>) {
        self.collect();
        self.send_back(shared);
        // The limiter still holds the last sound for the time of its delay.
        let silent = self.next_guard.is_none() && self.quiet > self.guard.limiter.latency();
        shared.silent.store(silent, Release);
    }

    fn enter(&mut self, mut room: Box<Package<N>>) {
        let Some(filters) = room.filters.take() else {
            self.leaving = Some(room);
            return;
        };
        // Refused only while an earlier swap runs, and then `carrier` is full.
        if let Err(filters) = self.renderer.swap(filters) {
            room.filters = Some(filters);
            self.leaving = Some(room);
            return;
        }
        self.next_rate = room.rate;
        self.carrier = Some(room);
        if self.fresh {
            // Nothing has sounded yet: be in the new room at once.
            self.renderer.reset();
            self.collect();
        }
    }

    /// Picks up the filters of a finished swap.
    fn collect(&mut self) {
        if self.carrier.is_some() {
            if let Some(old) = self.renderer.take_retired() {
                self.active_rate = self.next_rate;
                if let Some(mut carrier) = self.carrier.take() {
                    carrier.filters = Some(old);
                    std::mem::swap(&mut self.turn_renderer, &mut carrier.turn);
                    self.turn_active = false;
                    self.leaving = Some(carrier);
                }
            }
        }
        if self.transient_carrier.is_some() {
            if let Some(old) = self.transient.take_retired() {
                self.transient_active_rate = self.transient_next_rate;
                if let Some(mut carrier) = self.transient_carrier.take() {
                    carrier.filters = Some(old);
                    self.transient_leaving = Some(carrier);
                }
            }
        }
    }

    fn enter_transient(&mut self, mut tr: Box<Package<2>>) {
        let Some(filters) = tr.filters.take() else {
            self.transient_leaving = Some(tr);
            return;
        };
        if let Err(filters) = self.transient.swap(filters) {
            tr.filters = Some(filters);
            self.transient_leaving = Some(tr);
            return;
        }
        self.transient_next_rate = tr.rate;
        self.transient_carrier = Some(tr);
        if self.fresh {
            self.transient.reset();
            self.collect();
        }
    }

    fn send_back(&mut self, shared: &Shared<N>) {
        // Only this thread fills `retired`, so an empty box stays empty.
        if self.leaving.is_some() && shared.retired.is_empty() {
            if let Some(old) = self.leaving.take() {
                // The box was empty, so nothing comes back to be freed here.
                std::mem::forget(shared.retired.put(old));
            }
        }
        if self.transient_leaving.is_some() && shared.retired_transient.is_empty() {
            if let Some(old) = self.transient_leaving.take() {
                std::mem::forget(shared.retired_transient.put(old));
            }
        }
        if self.leaving_guard.is_some() && shared.retired_guard.is_empty() {
            if let Some(old) = self.leaving_guard.take() {
                std::mem::forget(shared.retired_guard.put(old));
            }
        }
        if self.leaving_correction.is_some() && shared.retired_correction.is_empty() {
            if let Some(old) = self.leaving_correction.take() {
                std::mem::forget(shared.retired_correction.put(old));
            }
        }
    }
}

#[inline]
fn clean_sample(x: f32) -> f32 {
    // Values this small only slow the processor down.
    if x.is_finite() && x.abs() > 1e-15 {
        x.clamp(-INPUT_LIMIT, INPUT_LIMIT)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use headstage_core::Irs;
    use headstage_eq::{Band, FilterKind, response_db};
    use rand::{Rng, SeedableRng, rngs::StdRng};

    const RATE: u32 = 48_000;

    fn room(gain: f32, taps: usize, rate: u32) -> Box<Package> {
        let mut path = vec![0.0; taps];
        path[0] = gain;
        let irs = Irs {
            ll: path.clone(),
            lr: Vec::new(),
            rl: Vec::new(),
            rr: path,
        };
        Box::new(Package {
            filters: Some(Box::new(FilterSet::prepare(&irs).unwrap())),
            turn: None,
            rate,
        })
    }

    fn noise(len: usize, level: f32) -> Vec<f32> {
        let mut rng = StdRng::seed_from_u64(7);
        (0..len).map(|_| rng.gen_range(-level..level)).collect()
    }

    /// Plays `x` on both sides in buffers of `block`; returns the left ear.
    fn play(p: &mut Processor, shared: &Shared, x: &[f32], block: usize) -> Vec<f32> {
        let mut out = Vec::new();
        for part in x.chunks(block) {
            let (mut l, mut r) = (vec![0.0; part.len()], vec![0.0; part.len()]);
            p.process(shared, [part, part], [&mut l, &mut r]);
            assert_eq!(l, r);
            out.extend(l);
        }
        out
    }

    fn biggest_step(x: &[f32]) -> f32 {
        x.windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max)
    }

    /// Gain of the loudest volume setting.
    fn top() -> f32 {
        10f32.powf(HEADROOM_DB as f32 / 20.0)
    }

    fn delay(rate: u32) -> usize {
        Limiter::new(rate).latency()
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn no_room_is_the_delayed_original_seven_decibels_down() {
        let shared = Shared::new(RATE, 1024);
        let mut p = Processor::new(&shared);
        let late = delay(RATE);
        assert_eq!(shared.delay.load(Relaxed) as usize, late);
        let x = noise(10_000, 0.98);
        for block in [64, 1024, 777] {
            shared.reset.store(true, Relaxed);
            let y = play(&mut p, &shared, &x, block);
            assert!(y[..late].iter().all(|v| *v == 0.0));
            for (y, x) in y[late..].iter().zip(&x) {
                assert!((y - x * top()).abs() < 1e-7);
            }
        }
        assert_eq!(shared.limited.load(Relaxed), 0);
    }

    #[test]
    fn peaks_are_the_loudest_samples_of_each_ear_since_the_last_look() {
        let shared = Shared::new(RATE, 1024);
        let mut p = Processor::new(&shared);
        let mut left = vec![0.1; 3000];
        let mut right = vec![0.0; 3000];
        (left[700], left[2500], right[2999]) = (-0.75, f32::NAN, 3.0);
        let (mut l, mut r) = (vec![0.0; 1000], vec![0.0; 1000]);
        for at in [0, 1000, 2000] {
            let input = [&left[at..at + 1000], &right[at..at + 1000]];
            p.process(&shared, input, [&mut l, &mut r]);
        }
        let peaks = shared.take_peaks();
        assert!(near(peaks[0], 0.75 * top()) && near(peaks[1], 3.0 * top()));
        assert_eq!(shared.take_peaks(), [0.0; 2]);
    }

    #[test]
    fn output_never_passes_the_ceiling() {
        let shared = Shared::new(RATE, 1024);
        let mut p = Processor::new(&shared);
        let mut x = noise(10_000, 8.0);
        (x[10], x[11], x[12]) = (f32::NAN, f32::INFINITY, -1e30);
        let y = play(&mut p, &shared, &x, 1024);
        assert!(y.iter().all(|v| v.abs() <= CEILING));
        let late = delay(RATE);
        assert_eq!((y[late + 10], y[late + 11]), (0.0, 0.0));
        assert!(y[late + 12] < -0.5);
        let limited = shared.limited.load(Relaxed);
        assert!(limited > 9_000 && limited <= 10_000);
    }

    #[test]
    fn bypass_is_smooth_and_level_matched() {
        let shared = Shared::new(RATE, 1024);
        shared.incoming.put(room(1.0, 1, RATE));
        let mut p = Processor::new(&shared);
        let x: Vec<f32> = (0..48_000).map(|i| (i as f32 * 0.02).sin() * 0.8).collect();
        let mut y = play(&mut p, &shared, &x[..16_384], 1024);
        shared.bypass.store(true, Relaxed);
        y.extend(play(&mut p, &shared, &x[16_384..32_768], 1024));
        shared.bypass.store(false, Relaxed);
        y.extend(play(&mut p, &shared, &x[32_768..], 1024));
        for (y, x) in y[delay(RATE)..].iter().zip(&x) {
            assert!((y - x * top()).abs() < 1e-6);
        }
    }

    #[test]
    fn bypass_between_different_sounds_has_no_step() {
        let shared = Shared::new(RATE, 1024);
        shared.incoming.put(room(-1.0, 1, RATE));
        let mut p = Processor::new(&shared);
        let x = vec![0.8; 8192];
        let mut y = play(&mut p, &shared, &x, 1024);
        shared.bypass.store(true, Relaxed);
        y.extend(play(&mut p, &shared, &x, 1024));
        let level = 0.8 * top();
        assert!(near(y[8000], -level) && near(y[16_383], level));
        assert!(biggest_step(&y[100..]) < 2.0 * level / 900.0);
    }

    #[test]
    fn volume_moves_smoothly_and_lands_exactly() {
        let shared = Shared::new(RATE, 1024);
        let mut p = Processor::new(&shared);
        let x = vec![0.5; 4096];
        let mut y = play(&mut p, &shared, &x, 512);
        shared.set_volume_db(-20.0);
        y.extend(play(&mut p, &shared, &x, 512));
        assert!((y[8191] - 0.05 * top()).abs() < 1e-7);
        assert!(biggest_step(&y[100..]) < 0.5 / 900.0);
        shared.set_volume_db(0.0);
        let last = *play(&mut p, &shared, &x, 512).last().unwrap();
        assert!((last - 0.5 * top()).abs() < 1e-7);
    }

    #[test]
    fn rooms_change_without_a_step_and_come_back_to_be_freed() {
        let shared = Shared::new(RATE, 1024);
        let mut p = Processor::new(&shared);
        let x = vec![0.5; 65_536];
        let mut y = play(&mut p, &shared, &x[..4096], 1024);
        shared.incoming.put(room(0.25, 20_000, RATE));
        y.extend(play(&mut p, &shared, &x, 1024));
        assert!(near(*y.last().unwrap(), 0.125 * top()));
        assert!(biggest_step(&y[100..]) < 1e-3);
        assert!(shared.retired.take().unwrap().filters.is_some());

        // The next one waits until the last one is collected.
        for gain in [0.5, 0.75, 1.0] {
            shared.incoming.put(room(gain, 1, RATE));
            play(&mut p, &shared, &x[..8192], 1024);
        }
        assert!(shared.retired.take().unwrap().filters.is_some());
        let y = play(&mut p, &shared, &x[..8192], 1024);
        assert!(near(*y.last().unwrap(), 0.5 * top()));
    }

    #[test]
    fn a_room_for_another_rate_waits_for_its_replacement() {
        let shared = Shared::new(RATE, 1024);
        shared.incoming.put(room(-1.0, 1, RATE));
        let mut p = Processor::new(&shared);
        let x = vec![0.5; 16_384];
        let mut last = || play(&mut p, &shared, &x, 1024)[16_383];
        assert!(near(last(), -0.5 * top()));
        shared.rate.store(96_000, Relaxed);
        assert!(near(last(), 0.5 * top()));
        shared.incoming.put(room(-0.5, 1, 96_000));
        assert!(near(last(), -0.25 * top()));
    }

    #[test]
    fn a_new_rate_brings_its_limiter_without_a_step() {
        let shared = Shared::new(RATE, 1024);
        let mut p = Processor::new(&shared);
        // Loud enough to keep the limiter at work.
        let x: Vec<f32> = (0..60_000).map(|i| (i as f32 * 0.01).sin() * 3.0).collect();
        let mut y = play(&mut p, &shared, &x[..20_000], 1000);
        shared.rate.store(192_000, Relaxed);
        shared.incoming_guard.put(Box::new(Guard::new(192_000)));
        y.extend(play(&mut p, &shared, &x[20_000..], 1000));
        assert!(y.iter().all(|v| v.abs() <= CEILING));
        let steady = biggest_step(&y[10_000..19_000]);
        assert!(biggest_step(&y[10_000..]) < 1.05 * steady);
        assert_eq!(shared.delay.load(Relaxed) as usize, delay(192_000));
        assert_eq!(shared.retired_guard.take().unwrap().rate, RATE);

        // One for the present rate, or for a rate already left, goes back.
        for rate in [192_000, 44_100] {
            shared.incoming_guard.put(Box::new(Guard::new(rate)));
            play(&mut p, &shared, &x[..2000], 1000);
            assert_eq!(shared.retired_guard.take().unwrap().rate, rate);
        }
        assert_eq!(shared.delay.load(Relaxed) as usize, delay(192_000));
    }

    #[test]
    fn a_reset_forgets_the_tail_and_enters_what_waits() {
        let shared = Shared::new(RATE, 1024);
        let mut late = vec![0.0; 30_000];
        late[29_999] = 1.0;
        let irs = Irs {
            ll: late.clone(),
            lr: Vec::new(),
            rl: Vec::new(),
            rr: late,
        };
        shared.incoming.put(Box::new(Package {
            filters: Some(Box::new(FilterSet::prepare(&irs).unwrap())),
            turn: None,
            rate: RATE,
        }));
        let mut p = Processor::new(&shared);
        play(&mut p, &shared, &[0.9; 20_000], 1024);
        shared.rate.store(96_000, Relaxed);
        shared.incoming.put(room(0.5, 1, 96_000));
        shared.incoming_guard.put(Box::new(Guard::new(96_000)));
        shared.reset.store(true, Relaxed);
        let y = play(&mut p, &shared, &[0.2; 40_000], 1024);
        let (before, after) = y.split_at(delay(96_000));
        assert!(before.iter().all(|v| *v == 0.0));
        assert!(after.iter().all(|v| near(*v, 0.1 * top())));
    }

    #[test]
    fn closing_fades_to_silence() {
        let shared = Shared::new(RATE, 1024);
        let mut p = Processor::new(&shared);
        let x = vec![0.5; 4096];
        let mut y = play(&mut p, &shared, &x, 64);
        assert!(!shared.silent.load(Relaxed));
        shared.closing.store(true, Relaxed);
        for part in x.chunks(64) {
            y.extend(play(&mut p, &shared, part, 64));
            // Silence is reported only once it has reached the output.
            if shared.silent.load(Relaxed) {
                assert_eq!(*y.last().unwrap(), 0.0);
            }
        }
        assert!(shared.silent.load(Relaxed));
        assert!(biggest_step(&y[100..]) < 0.5 / 900.0);
    }

    #[test]
    fn missing_input_is_silence() {
        let shared = Shared::new(RATE, 1024);
        let mut p = Processor::new(&shared);
        let (mut l, mut r) = ([9.0; 600], [9.0; 600]);
        p.process(&shared, [&[0.5; 300], &[]], [&mut l, &mut r]);
        let late = delay(RATE);
        for (i, v) in l.iter().enumerate() {
            let sounds = (late..late + 300).contains(&i);
            assert!(near(*v, if sounds { 0.5 * top() } else { 0.0 }), "{i}: {v}");
        }
        assert!(r.iter().all(|v| *v == 0.0));
    }

    /// Like a real one: more bass, less treble, and quieter as a whole.
    fn profile() -> EqProfile {
        let band = |kind, freq_hz, q, gain_db| Band {
            kind,
            freq_hz,
            q,
            gain_db,
        };
        EqProfile {
            preamp_db: -6.2,
            bands: vec![
                band(FilterKind::LowShelf, 105.0, 0.7, 6.0),
                band(FilterKind::Peak, 180.0, 0.8, -2.5),
                band(FilterKind::Peak, 3200.0, 2.0, -5.5),
                band(FilterKind::Peak, 6100.0, 4.0, 4.0),
                band(FilterKind::HighShelf, 10_000.0, 0.7, -3.0),
            ],
        }
    }

    fn correction(rate: u32) -> Box<Correction> {
        Box::new(Correction::new(Some(&profile()), rate))
    }

    fn loudness(x: &[f32]) -> f32 {
        let power = x.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / x.len() as f64;
        10.0 * power.log10() as f32
    }

    /// Weighted the way ITU-R BS.1770 hears it, with the numbers it prints for 48 kHz.
    fn heard(x: &[f32]) -> f32 {
        let mut x: Vec<f64> = x.iter().map(|v| f64::from(*v)).collect();
        for ([b0, b1, b2], [a1, a2]) in [
            (
                [1.53512485958697, -2.69169618940638, 1.19839281085285],
                [-1.69065929318241, 0.73248077421585],
            ),
            ([1.0, -2.0, 1.0], [-1.99004745483398, 0.99007225036621]),
        ] {
            let (mut z1, mut z2) = (0.0, 0.0);
            for v in &mut x {
                let y = b0 * *v + z1;
                z1 = b1 * *v - a1 * y + z2;
                z2 = b2 * *v - a2 * y;
                *v = y;
            }
        }
        loudness(&x.iter().map(|v| *v as f32).collect::<Vec<_>>())
    }

    fn pink(len: usize) -> Vec<f32> {
        let mut rng = StdRng::seed_from_u64(3);
        let mut b = [0f64; 6];
        // Paul Kellet's filter: within 0.05 dB of pink above 9 Hz.
        let filter = [
            (0.99886, 0.0555179),
            (0.99332, 0.0750759),
            (0.96900, 0.1538520),
            (0.86650, 0.3104856),
            (0.55000, 0.5329522),
            (-0.7616, -0.0168980),
        ];
        let mut last = 0.0;
        (0..len)
            .map(|_| {
                let white: f64 = rng.gen_range(-1.0..1.0);
                for (b, (keep, add)) in b.iter_mut().zip(filter) {
                    *b = keep * *b + add * white;
                }
                let sum = b.iter().sum::<f64>() + last + white * 0.5362;
                last = white * 0.115926;
                (sum * 0.02) as f32
            })
            .collect()
    }

    /// The sound path as it was before there was a correction.
    struct Before {
        renderer: Renderer,
        wet: Ramp,
        volume: Ramp,
        limiter: Limiter,
    }

    impl Before {
        fn play(&mut self, shared: &Shared, x: [&[f32]; 2]) -> [Vec<f32>; 2] {
            let fade = (RATE as f32 * FADE_SECONDS) as u32;
            let bypass = shared.bypass.load(Relaxed);
            self.wet.aim(if bypass { 0.0 } else { 1.0 }, fade);
            self.volume.aim(shared.volume(), fade);
            let mut out = [Vec::new(), Vec::new()];
            for (l, r) in x[0].chunks(CHUNK).zip(x[1].chunks(CHUNK)) {
                let (mut room_l, mut room_r) = (vec![0.0; l.len()], vec![0.0; l.len()]);
                self.renderer.process(l, r, &mut room_l, &mut room_r);
                for i in 0..l.len() {
                    let (wet, volume) = (self.wet.next(), self.volume.next());
                    let dry = 1.0 - wet;
                    room_l[i] = (room_l[i] * wet + l[i] * dry) * volume;
                    room_r[i] = (room_r[i] * wet + r[i] * dry) * volume;
                }
                self.limiter.process(&mut room_l, &mut room_r);
                out[0].extend(room_l);
                out[1].extend(room_r);
            }
            out
        }
    }

    #[test]
    fn without_a_correction_every_bit_is_as_it_was_before_there_was_one() {
        let echo = || {
            let mut rng = StdRng::seed_from_u64(1);
            let mut path = |level: f32| -> Vec<f32> {
                let fall = |i: usize| level * (-(i as f32) / 600.0).exp();
                (0..4000)
                    .map(|i| rng.gen_range(-1.0..1.0) * fall(i))
                    .collect()
            };
            let irs = Irs {
                ll: path(0.2),
                lr: path(0.1),
                rl: path(0.1),
                rr: path(0.2),
            };
            FilterSet::prepare(&irs).unwrap()
        };
        let shared = Shared::new(RATE, 1024);
        shared.incoming.put(Box::new(Package {
            filters: Some(Box::new(echo())),
            turn: None,
            rate: RATE,
        }));
        let mut now = Processor::new(&shared);
        let mut before = Before {
            renderer: Renderer::new(echo(), ROOM_FADE),
            wet: Ramp::new(1.0),
            volume: Ramp::new(shared.volume()),
            limiter: Limiter::new(RATE),
        };
        let x = noise(120_000, 1.0);
        let (left, right) = x.split_at(60_000);
        for (i, (l, r)) in left.chunks(1000).zip(right.chunks(1000)).enumerate() {
            shared.bypass.store(i / 7 % 2 == 1, Relaxed);
            shared.set_volume_db(if i / 11 % 2 == 1 { -9.0 } else { 0.0 });
            if i == 30 {
                // Neither the switch nor the output counts without a correction.
                shared.corrected.store(false, Relaxed);
                shared.other_output.store(true, Relaxed);
                let none = Box::new(Correction::new(None, 48_000));
                shared.incoming_correction.put(none);
            }
            let (mut out_l, mut out_r) = (vec![0.0; 1000], vec![0.0; 1000]);
            now.process(&shared, [l, r], [&mut out_l, &mut out_r]);
            let old = before.play(&shared, [l, r]);
            for (now, old) in [out_l, out_r].iter().zip(&old) {
                assert!(
                    now.iter().zip(old).all(|(a, b)| a.to_bits() == b.to_bits()),
                    "{i}"
                );
            }
        }
        assert!(shared.limited.load(Relaxed) > 0, "the limiter had work");
        assert!(shared.retired_correction.take().is_some());
    }

    /// Turned to another output, the sound is bit for bit the original too.
    #[test]
    fn the_correction_stays_away_from_other_outputs() {
        let x = noise(48_000, 0.5);
        let plain = Shared::new(RATE, 1024);
        let want = play(&mut Processor::new(&plain), &plain, &x, 1024);
        let shared = Shared::new(RATE, 1024);
        shared.incoming_correction.put(correction(RATE));
        let mut p = Processor::new(&shared);
        let with = play(&mut p, &shared, &x[..24_000], 1024);
        assert!((loudness(&with) - loudness(&want[..24_000])).abs() > 1.0);
        shared.other_output.store(true, Relaxed);
        let without = play(&mut p, &shared, &x[24_000..], 1024);
        // After the fade and what the limiter still held.
        let late = 960 + delay(RATE);
        assert_eq!(without[late..], want[24_000 + late..]);
    }

    #[test]
    fn the_correction_is_heard_in_the_room_and_without_it() {
        for bypass in [false, true] {
            let shared = Shared::new(RATE, 1024);
            shared.bypass.store(bypass, Relaxed);
            shared.incoming.put(room(1.0, 1, RATE));
            shared.incoming_correction.put(correction(RATE));
            let mut p = Processor::new(&shared);
            for hz in [50.0, 1000.0, 3200.0, 12_000.0] {
                let tone = |i| (i as f32 * std::f32::consts::TAU * hz / RATE as f32).sin() * 0.2;
                let x: Vec<f32> = (0..24_000).map(tone).collect();
                let y = play(&mut p, &shared, &x, 1024);
                let gain = loudness(&y[4800..]) - loudness(&x[4800..]) - HEADROOM_DB as f32;
                let want = response_db(&profile(), RATE as f32, &[hz])[0];
                assert!((gain - want).abs() < 0.05, "{hz} Hz: {gain}, not {want}");
            }
        }
    }

    #[test]
    fn a_correction_louder_than_the_original_is_turned_down() {
        for preamp_db in [6.0, -6.2] {
            let profile = EqProfile {
                preamp_db,
                ..profile()
            };
            let shared = Shared::new(RATE, 1024);
            let fresh = Correction::new(Some(&profile), RATE);
            shared.incoming_correction.put(Box::new(fresh));
            let mut p = Processor::new(&shared);
            let x: Vec<f32> = pink(RATE as usize * 4).iter().map(|v| v * 0.3).collect();
            let with = heard(&play(&mut p, &shared, &x, 1024)[4800..]);
            let plain = heard(&x[4800..]) + HEADROOM_DB as f32;
            let louder = loudness_db(&profile, RATE as f32);
            assert_eq!(louder > 0.0, preamp_db > 0.0);
            let turned = with - plain - louder.min(0.0);
            assert!(turned.abs() < 0.1, "{preamp_db}: {turned} dB off");
        }
    }

    #[test]
    fn with_and_without_the_correction_are_equally_loud_and_change_without_a_step() {
        let shared = Shared::new(RATE, 1024);
        shared.incoming_correction.put(correction(RATE));
        let mut p = Processor::new(&shared);
        let x = pink(RATE as usize * 6);
        let with = heard(&play(&mut p, &shared, &x, 1024)[4800..]);
        shared.corrected.store(false, Relaxed);
        let without = heard(&play(&mut p, &shared, &x, 1024)[4800..]);
        assert!((with - without).abs() < 0.1, "{with} and {without} dB");
        let plain = heard(&x[4800..]) + HEADROOM_DB as f32;
        assert!(
            without < plain - 1.0,
            "neither is louder than no correction"
        );

        // A low tone shows every step that a change makes.
        let turn = std::f64::consts::TAU * 60.0 / f64::from(RATE);
        let tone = |i| ((f64::from(i) * turn).sin() * 0.5) as f32;
        let x: Vec<f32> = (0..240_000).map(tone).collect();
        let mut y = Vec::new();
        for (i, part) in x.chunks(12_000).enumerate() {
            shared.corrected.store(i % 2 == 0, Relaxed);
            shared.other_output.store(i % 5 == 4, Relaxed);
            if i % 3 == 0 {
                let next = [Some(profile()), None, Some(EqProfile::default())][i / 3 % 3].take();
                let next = Correction::new(next.as_ref(), RATE);
                shared.incoming_correction.put(Box::new(next));
            }
            y.extend(play(&mut p, &shared, part, 512));
            shared.retired_correction.take();
        }
        // The tone itself moves this much from one sample to the next at its loudest, and the
        // fades add the difference of two sounds over 960 samples.
        let tone = 0.5 * top() * std::f32::consts::TAU * 60.0 / RATE as f32;
        assert!(
            biggest_step(&y[1000..]) < 1.5 * tone,
            "{}",
            biggest_step(&y[1000..]) / tone
        );
        let bend = |x: &[f32]| {
            x.windows(3)
                .map(|w| (w[2] - 2.0 * w[1] + w[0]).abs())
                .fold(0.0, f32::max)
        };
        assert!(bend(&y[1000..]) < 3e-5, "a corner: {}", bend(&y[1000..]));
    }

    #[test]
    fn full_scale_noise_through_room_and_correction_stays_under_the_ceiling() {
        for corrected in [true, false] {
            let shared = Shared::new(RATE, 1024);
            shared.corrected.store(corrected, Relaxed);
            shared.incoming.put(room(1.0, 1, RATE));
            // One that only adds: far more than a real one would.
            let mut loud = profile();
            loud.preamp_db = 12.0;
            for loud in [profile(), loud] {
                let next = Correction {
                    pair: Some([loud.clone(), loud]),
                    ..*correction(RATE)
                };
                shared.incoming_correction.put(Box::new(next));
                let mut p = Processor::new(&shared);
                let y = play(&mut p, &shared, &noise(96_000, 1.0), 1024);
                assert!(y.iter().all(|v| v.abs() <= CEILING));
                assert!(loudness(&y) > -30.0);
            }
            assert!(shared.limited.load(Relaxed) > 0);
        }
    }

    #[test]
    fn a_correction_for_another_rate_waits_for_its_replacement() {
        let shared = Shared::new(RATE, 1024);
        shared.incoming_correction.put(correction(RATE));
        let mut p = Processor::new(&shared);
        let x = vec![0.5; 16_384];
        let db = |y: Vec<f32>| 20.0 * (y[16_383] / (0.5 * top())).log10();
        // At 0 Hz the low shelf counts in full.
        assert!((db(play(&mut p, &shared, &x, 1024)) + 0.2).abs() < 0.01);
        shared.rate.store(96_000, Relaxed);
        let matched = loudness_db(&profile(), RATE as f32);
        assert!((db(play(&mut p, &shared, &x, 1024)) - matched).abs() < 0.01);
        shared.incoming_correction.put(correction(96_000));
        assert!((db(play(&mut p, &shared, &x, 1024)) + 0.2).abs() < 0.01);
        assert_eq!(shared.retired_correction.take().unwrap().rate, RATE);
    }

    #[test]
    fn a_reset_plays_the_waiting_correction_at_once() {
        let shared = Shared::new(RATE, 1024);
        shared.incoming_correction.put(correction(RATE));
        let x = noise(8192, 0.5);
        let want = play(&mut Processor::new(&shared), &shared, &x, 1024);

        let mut p = Processor::new(&shared);
        play(&mut p, &shared, &x, 1024);
        shared.incoming_correction.put(correction(RATE));
        shared.reset.store(true, Relaxed);
        assert_eq!(play(&mut p, &shared, &x, 1024), want);
        shared.reset.store(true, Relaxed);
        assert_eq!(
            play(&mut p, &shared, &x, 1024),
            want,
            "and nothing is left of the last sound"
        );
    }

    /// A film room from its paths: each speaker to the left and to the right ear.
    fn cinema(paths: &[[Vec<f32>; 2]; FILM], rate: u32) -> Box<Package<FILM>> {
        Box::new(Package {
            filters: Some(Box::new(FilterSet::from_paths(paths).unwrap())),
            turn: None,
            rate,
        })
    }

    /// Different for each speaker and ear.
    fn cinema_paths(level: f32) -> [[Vec<f32>; 2]; FILM] {
        let mut rng = StdRng::seed_from_u64(5);
        std::array::from_fn(|speaker| {
            std::array::from_fn(|ear| {
                (0..1500 + 300 * speaker + 77 * ear)
                    .map(|i| rng.gen_range(-level..level) * (-(i as f32) / 400.0).exp())
                    .collect()
            })
        })
    }

    /// Plays the seven speakers and the bass (last) in buffers of `block`.
    fn play_film(
        p: &mut Processor<FILM>,
        shared: &Shared<FILM>,
        x: &[Vec<f32>; FILM + 1],
        block: usize,
    ) -> [Vec<f32>; 2] {
        let len = x.iter().map(Vec::len).max().unwrap();
        let mut out = [vec![0.0; len], vec![0.0; len]];
        let [left, right] = &mut out;
        for (i, (l, r)) in left
            .chunks_mut(block)
            .zip(right.chunks_mut(block))
            .enumerate()
        {
            let part = |c: usize| x[c].get(i * block..).unwrap_or(&[]);
            p.process_with_bass(shared, std::array::from_fn(part), part(FILM), [l, r]);
        }
        out
    }

    /// The noise of one channel. Each has its own.
    fn channels(len: usize, level: f32, sounding: &[usize]) -> [Vec<f32>; FILM + 1] {
        let mut rng = StdRng::seed_from_u64(9);
        std::array::from_fn(|c| {
            let on = sounding.contains(&c);
            let mut next = || rng.gen_range(-level..level);
            (0..len).map(|_| if on { next() } else { 0.0 }).collect()
        })
    }

    #[test]
    fn every_speaker_of_a_film_and_the_bass_match_a_direct_convolution() {
        let paths = cinema_paths(0.05);
        let shared = Shared::new(RATE, 1024).films();
        shared.incoming.put(cinema(&paths, RATE));
        let mut p = Processor::new(&shared);
        let late = delay(RATE);
        let everything: Vec<usize> = (0..=FILM).collect();
        let mut cases: Vec<&[usize]> = everything.chunks(1).collect();
        cases.push(&everything);
        for case in cases {
            let x = channels(3000, 0.2, case);
            shared.reset.store(true, Relaxed);
            let y = play_film(&mut p, &shared, &x, 512);
            for (ear, y) in y.iter().enumerate() {
                let (mut worst, mut loudest) = (0f64, 0f64);
                for n in (0..3000 - late).step_by(7) {
                    let mut want = 0f64;
                    for (speaker, paths) in paths.iter().enumerate() {
                        for (k, h) in paths[ear].iter().enumerate().take(n + 1) {
                            let mut sample = f64::from(x[speaker][n - k]);
                            if speaker < 2 {
                                // 4 dB louder in each of the two front speakers.
                                sample += f64::from(x[FILM][n - k]) * 10f64.powf(4.0 / 20.0);
                            }
                            want += sample * f64::from(*h);
                        }
                    }
                    want *= f64::from(top());
                    worst = worst.max((f64::from(y[n + late]) - want).abs());
                    loudest = loudest.max(want.abs());
                }
                assert!(loudest > 0.005, "{case:?}, ear {ear}: silent");
                assert!(worst < 2e-6, "{case:?}, ear {ear}: {worst} off");
            }
        }
        assert_eq!(shared.limited.load(Relaxed), 0);
    }

    /// After a long silence the room stands still. What comes then, and a room that changes in the
    /// silence, sound as if it had not.
    #[test]
    fn a_film_after_a_long_silence_sounds_as_at_the_start() {
        let shared = Shared::new(RATE, 1024).films();
        shared.incoming.put(cinema(&cinema_paths(0.05), RATE));
        let mut p = Processor::new(&shared);
        let all: Vec<usize> = (0..=FILM).collect();
        let x = channels(9000, 0.2, &all);
        let nothing = channels(FORGOTTEN + 5000, 0.2, &[]);
        let first = play_film(&mut p, &shared, &x, 777);
        let close = |a: &[Vec<f32>; 2], b: &[Vec<f32>; 2]| {
            let pairs = a.iter().flatten().zip(b.iter().flatten());
            pairs.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
        };
        let rest = play_film(&mut p, &shared, &nothing, 1024);
        assert!(p.unheard > FORGOTTEN);
        assert!(rest.iter().all(|y| y[y.len() - 4000..] == [0.0; 4000]));
        let again = play_film(&mut p, &shared, &x, 777);
        assert!(close(&first, &again) < 1e-6);

        play_film(&mut p, &shared, &nothing, 1024);
        shared.incoming.put(cinema(&cinema_paths(0.1), RATE));
        play_film(&mut p, &shared, &channels(20_000, 0.2, &[]), 1024);
        assert!(shared.retired.take().is_some(), "the change stands still");
        let louder = play_film(&mut p, &shared, &x, 777);
        let twice = first.map(|y| y.iter().map(|v| 2.0 * v).collect());
        assert!(close(&twice, &louder) < 2e-6);
    }

    /// The same delay and the same sound for no room installed and for the room switched off.
    #[test]
    fn a_film_without_a_room_is_mixed_down_without_its_bass() {
        let x = channels(9000, 0.1, &[0, 1, 2, 3, 4, 5, 6, 7]);
        let shares: [[f32; 2]; FILM] = [
            [1.0, 0.0],
            [0.0, 1.0],
            [0.5f32.sqrt(); 2],
            [0.5f32.sqrt(), 0.0],
            [0.0, 0.5f32.sqrt()],
            [0.5f32.sqrt(), 0.0],
            [0.0, 0.5f32.sqrt()],
        ];
        for installed in [false, true] {
            let shared = Shared::new(RATE, 1024).films();
            if installed {
                shared.incoming.put(cinema(&cinema_paths(0.05), RATE));
                shared.bypass.store(true, Relaxed);
            }
            let y = play_film(&mut Processor::new(&shared), &shared, &x, 480);
            for ear in 0..2 {
                for (n, y) in y[ear][delay(RATE)..].iter().enumerate() {
                    let all = shares.iter().zip(&x);
                    let want: f32 = all.map(|(share, x)| share[ear] * x[n]).sum();
                    assert!((y - want * top()).abs() < 1e-6, "{installed} {n}");
                }
            }
        }
    }

    #[test]
    fn a_film_changes_rooms_bypass_and_rate_without_a_step() {
        let shared = Shared::new(RATE, 1024).films();
        let mut p = Processor::new(&shared);
        let gains = |scale: f32| {
            let path = |i| vec![scale * (i as f32 + 1.0)];
            std::array::from_fn(|speaker| [path(speaker), path(FILM - speaker)])
        };
        let x: [Vec<f32>; FILM + 1] = std::array::from_fn(|c| vec![0.02 * c as f32; 4800]);
        let mut y = play_film(&mut p, &shared, &x, 480)[0].clone();
        let mut levels = vec![*y.last().unwrap()];
        for step in 0..7 {
            match step {
                0 => drop(shared.incoming.put(cinema(&gains(0.1), RATE))),
                1 | 3 => shared.bypass.store(step == 1, Relaxed),
                2 => drop(shared.incoming.put(cinema(&gains(-0.1), RATE))),
                4 => shared.rate.store(96_000, Relaxed),
                5 => drop(shared.incoming.put(cinema(&gains(0.05), 96_000))),
                _ => drop(shared.incoming.put(Box::new(Package::identity()))),
            }
            y.extend(&play_film(&mut p, &shared, &x, 480)[0]);
            y.extend(&play_film(&mut p, &shared, &x, 480)[0]);
            levels.push(*y.last().unwrap());
            drop(shared.retired.take());
        }
        assert!(
            biggest_step(&y[100..]) < 2.0 / 960.0,
            "{}",
            biggest_step(&y[100..])
        );
        let same = |a: usize, b: usize| near(levels[a], levels[b]);
        assert!(
            !same(0, 1) && same(0, 2) && same(0, 3) && !same(0, 4),
            "{levels:?}"
        );
        assert!(same(0, 5) && !same(0, 6) && same(0, 7), "{levels:?}");
        assert!(near(levels[4], -levels[1]));
    }

    #[test]
    fn eight_channels_at_full_scale_stay_under_the_ceiling() {
        // As loud as a room may be, and every channel in step.
        let shared = Shared::new(RATE, 1024).films();
        shared.incoming.put(cinema(&cinema_paths(0.3), RATE));
        let mut p = Processor::new(&shared);
        let square: Vec<f32> = (0..48_000)
            .map(|i| if i / 200 % 2 == 0 { 1.0 } else { -1.0 })
            .collect();
        for x in [
            std::array::from_fn(|_| square.clone()),
            channels(48_000, 1.0, &[0, 1, 2, 3, 4, 5, 6, 7]),
        ] {
            for bypass in [false, true] {
                shared.bypass.store(bypass, Relaxed);
                let y = play_film(&mut p, &shared, &x, 1024);
                assert!(y.iter().flatten().all(|v| v.abs() <= CEILING));
                assert!(loudness(&y[0]) > -20.0);
            }
        }
        assert!(shared.limited.load(Relaxed) > 0);
    }

    #[test]
    fn a_film_shows_how_loud_each_channel_comes_in() {
        let shared = Shared::new(RATE, 1024).films();
        shared.set_volume_db(-30.0);
        let mut x: [Vec<f32>; FILM + 1] = std::array::from_fn(|_| vec![0.0; 1500]);
        for (c, x) in x.iter_mut().enumerate() {
            x[100 * c] = -0.1 * (c as f32 + 1.0);
        }
        play_film(&mut Processor::new(&shared), &shared, &x, 480);
        for (c, peak) in shared.take_heard().into_iter().enumerate() {
            assert!(near(peak, 0.1 * (c as f32 + 1.0)), "{c}: {peak}");
        }
        assert_eq!(shared.take_heard(), [0.0; FILM + 1]);
    }

    #[test]
    fn music_and_films_have_the_same_volume_rules_and_correction() {
        let shared = Shared::new(RATE, 1024);
        let films = shared.films();
        shared.set_volume_db(-12.0);
        shared.closing.store(true, Relaxed);
        shared.other_output.store(true, Relaxed);
        assert_eq!(films.volume(), shared.volume());
        assert!(films.closing.load(Relaxed) && films.other_output.load(Relaxed));
        // A film on the two front speakers alone is ordinary stereo.
        let (shared, x) = (Shared::new(RATE, 1024), noise(20_000, 0.5));
        let films = shared.films();
        shared.incoming_correction.put(correction(RATE));
        films.incoming_correction.put(correction(RATE));
        let stereo = play(&mut Processor::new(&shared), &shared, &x, 1024);
        let mut film: [Vec<f32>; FILM + 1] = Default::default();
        (film[0], film[1]) = (x.clone(), x);
        let film = play_film(&mut Processor::new(&films), &films, &film, 1024);
        assert_eq!(film[0], stereo);
        assert_eq!(film[1], stereo);
    }

    /// Counts what the audio thread asks of the allocator.
    mod alloc {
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
    fn processing_never_allocates_or_frees() {
        let stereo = Shared::new(RATE, 1024);
        let films = stereo.films();
        let paths = |gain, taps| std::array::from_fn(|_| vec![gain; taps]);
        never_allocates(&stereo, || room(0.5, 40_000, RATE));
        never_allocates(&films, || {
            cinema(&[(); FILM].map(|()| paths(1e-5, 40_000)), RATE)
        });
    }

    fn never_allocates<const N: usize>(shared: &Shared<N>, room: impl Fn() -> Box<Package<N>>) {
        let mut p = Processor::new(shared);
        let x = noise(1024, 3.0);
        let (mut l, mut r) = (vec![0.0; 1024], vec![0.0; 1024]);
        let mut run = |p: &mut Processor<N>, blocks: usize| {
            let before = alloc::CALLS.get();
            for _ in 0..blocks {
                p.process_with_bass(shared, [&x; N], &x, [&mut l, &mut r]);
            }
            assert_eq!(alloc::CALLS.get() - before, 0);
        };
        run(&mut p, 50);
        for i in 0..12 {
            let old = shared.incoming.put(room());
            let rate = [44_100, 96_000, 48_000][i % 3];
            shared.rate.store(rate, Relaxed);
            let old_guard = shared.incoming_guard.put(Box::new(Guard::new(rate)));
            let next = (i % 4 != 3).then(profile);
            let next = Box::new(Correction::new(next.as_ref(), rate));
            let old_correction = shared.incoming_correction.put(next);
            run(&mut p, 1);
            shared.corrected.store(i % 2 == 0, Relaxed);
            run(&mut p, 5);
            shared.other_output.store(i % 4 == 2, Relaxed);
            shared.bypass.store(i % 2 == 0, Relaxed);
            shared.set_volume_db(-(i as f64));
            shared.reset.store(i % 3 == 0, Relaxed);
            run(&mut p, 60);
            drop((old, old_guard, old_correction));
            drop((shared.retired.take(), shared.retired_guard.take()));
            assert!(shared.retired_correction.take().is_some());
        }
    }

    #[test]
    fn turn_renderer_melts_360_degrees_with_zero_audio_thread_allocations() {
        use headstage_core::{DIRECTIONS, TurnSet};

        let taps = 64;
        let front = [[vec![0.4f32; taps], vec![0.1f32; taps]], [vec![0.1f32; taps], vec![0.4f32; taps]]];
        let turned: [[Vec<f32>; 2]; 2] = std::array::from_fn(|spk| {
            std::array::from_fn(|ear| {
                let mut flat = Vec::with_capacity(DIRECTIONS * taps);
                for d in 0..DIRECTIONS {
                    if d == 0 {
                        flat.extend_from_slice(&front[spk][ear]);
                    } else {
                        let rad = (d as f32).to_radians();
                        let g = 0.25 + 0.15 * if ear == 0 { -rad.sin() } else { rad.sin() };
                        let mut block = vec![0.0f32; taps];
                        block[0] = g;
                        flat.extend_from_slice(&block);
                    }
                }
                flat
            })
        });
        let make_pkg = || {
            let filters = FilterSet::from_paths(&front).unwrap();
            let set = TurnSet::new(&front, &turned).unwrap();
            Box::new(Package {
                filters: Some(Box::new(filters)),
                turn: Some(Box::new(TurnRenderer::new(set))),
                rate: RATE,
            })
        };

        let shared = Shared::new(RATE, 1024);
        shared.incoming.put(make_pkg());
        let mut p = Processor::new(&shared);
        let x = noise(512, 0.4);
        let (mut l_off, mut r_off) = (vec![0.0; 512], vec![0.0; 512]);
        p.process(&shared, [&x, &x], [&mut l_off, &mut r_off]);

        // Enable head tracking and sweep smoothly across fractional angles (0 -> 37.5 -> 142.3 -> -135.0)
        // with zero heap allocations on the audio thread!
        shared.head_tracking_on.store(true, Relaxed);
        let (mut l_on, mut r_on) = (vec![0.0; 512], vec![0.0; 512]);
        let before = alloc::CALLS.get();
        for angle in [0.0, 15.5, 37.5, 90.0, 142.3, -135.0, 180.0] {
            shared.set_head_turn_deg(angle);
            p.process(&shared, [&x, &x], [&mut l_on, &mut r_on]);
        }
        assert_eq!(alloc::CALLS.get() - before, 0, "TurnRenderer must never allocate on audio thread");
        assert!(l_on.iter().any(|v| v.abs() > 1e-4));
        assert_ne!(l_on, r_on, "turned head produces asymmetric binaural ear signals");
    }
}
