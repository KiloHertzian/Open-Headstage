// Copyright 2025 SignalVerse
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

// src/spatial.rs

//! Everything between the chosen sound and the convolution engine.
//!
//! The sound comes from an ear file (SOFA) with speakers at adjustable angles, or from a measured
//! room. A room wins over the ear file, and plays as measured: the angles have no effect on it.
//! A room that cannot be loaded leaves the ear file playing.
//!
//! Several threads take part. The audio thread owns [`Spatial`] and calls [`Spatial::poll`] and
//! [`Spatial::process`], which never lock, allocate or free. nih-plug's background thread runs
//! [`Shared::prepare`]. What is chosen in the editor is loaded on a thread of its own, see
//! [`Shared::spawn`]. The host's main thread calls [`Spatial::initialize`] while no audio runs,
//! and [`Spatial::refresh`] with the audio thread waiting.
//!
//! Filter sets travel to the audio thread through `ready` and come back through `retired`. The
//! editor reads [`Shared::playing`], whose lock the audio thread never takes.

use crossbeam::queue::ArrayQueue;
use headstage_core::{FilterSet, Irs, Renderer};
use headstage_rooms::{Room, RoomFile};
use parking_lot::{Mutex, RwLock};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::dsp::delay::apply_delay;
use crate::dsp::level::matching_gain;
use crate::dsp::parametric_eq::{BandConfig, LINEAR_EQ_DELAY, LINEAR_EQ_TAPS, linear_phase_fir};
use crate::sofa::loader::MySofa;

/// Length of the crossfade between two filter sets.
const FADE_SECONDS: f32 = 0.02;
/// Distance of the simulated speakers in metres. Most files hold one distance only.
const RADIUS: f32 = 1.0;
/// Largest gain a room may have at any frequency once it is as loud as the dry sound: 20 dB.
/// Measured rooms reach about 8 dB. A file far above that is not a room, and could hurt.
const MAX_ROOM_GAIN: f32 = 10.0;

/// Speaker directions in degrees, as the app shows them: negative azimuth is left of centre,
/// positive elevation is up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Angles {
    pub left_azimuth: f32,
    pub left_elevation: f32,
    pub right_azimuth: f32,
    pub right_elevation: f32,
}

/// The one place where the sign changes: SOFA azimuths are positive to the LEFT.
fn sofa_azimuth(app_azimuth: f32) -> f32 {
    -app_azimuth
}

/// What a filter set was made for.
#[derive(Clone, Copy)]
struct Origin {
    angles: Angles,
    tight_cue: bool,
    generation: u64,
    /// It is a measured room, so it fits all angles.
    room: bool,
}

/// A filter set, ready to play.
struct Prepared {
    filters: Box<FilterSet>,
    /// Filter length in samples, or 0 when the sound just passes through.
    taps: usize,
    origin: Origin,
}

struct PreparedLinearEq {
    filters: Box<FilterSet>,
    bands: [BandConfig; 10],
    sample_rate: f32,
}

/// Where the project says what to play.
#[derive(Clone, Copy)]
pub struct Chosen<'a> {
    /// Path of the ear file, or empty.
    pub sofa: &'a RwLock<String>,
    /// File name of the room, or empty.
    pub room: &'a RwLock<String>,
}

/// The loaded room.
#[derive(Clone, Debug)]
pub struct RoomFacts {
    pub file: RoomFile,
    /// Length of the measurement.
    pub seconds: f64,
}

/// What the window shows of the sound. It is exact for the newest filters, which the audio
/// thread starts to fade to within half a second.
pub struct Playing {
    /// For the user: which file is loaded, or why it is not.
    pub status: String,
    /// The part of `status` that went wrong, if anything did.
    pub problem: Option<String>,
    ear_file_failed: bool,
    /// `None` while the ear file plays, also if a chosen room could not be loaded.
    pub room: Option<RoomFacts>,
    /// The four responses, at the loudness they play at. A path without sound may be empty.
    pub irs: Irs,
    pub sample_rate: f32,
    /// What it was made for: the chosen room, the ear file and the angles.
    chosen_room: String,
    ear_file: String,
    angles: Angles,
}

impl Playing {
    /// Whether this is what `chosen` and `angles` ask for. After a change it takes a moment to
    /// be so, or until the host plays: the audio thread asks for new filters.
    pub fn is_for(&self, chosen: Chosen, angles: Angles) -> bool {
        let fixed = self.room.is_some() || self.passes_through();
        self.chosen_room == *chosen.room.read()
            && (self.room.is_some() || self.ear_file == *chosen.sofa.read())
            && (fixed || self.angles == angles)
    }

    /// Whether the ear file at `path` was tried and cannot be used.
    pub fn failed(&self, path: &str) -> bool {
        self.ear_file_failed && self.ear_file == path
    }

    /// Whether the angle and elevation parameters change the sound. A room is fixed.
    pub fn angles_have_effect(&self) -> bool {
        self.room.is_none()
    }

    /// Nothing is loaded, so the sound is not changed.
    pub fn passes_through(&self) -> bool {
        self.irs.lr.is_empty() && self.irs.rl.is_empty()
    }
}

struct LoadedRoom {
    /// The name it was asked for by.
    asked: String,
    facts: RoomFacts,
    /// Four responses for the current sample rate, as loud as the dry sound.
    irs: [Vec<f32>; 4],
}

/// The loaded files and what their filters are made for.
struct Source {
    file: Option<MySofa>,
    /// What `file` was opened from, or the path that failed.
    path: String,
    file_error: Option<String>,
    /// The room that was asked for last, whether or not it could be loaded.
    chosen_room: String,
    room: Option<LoadedRoom>,
    room_error: Option<String>,
    sample_rate: f32,
    /// The newest [`Spatial::generation`] whose choice is taken into account.
    generation: u64,
}

impl Source {
    /// Loads what is chosen, unless it is loaded already: reading and resampling takes long.
    fn open(&mut self, chosen: Chosen, rooms: Option<&Path>) {
        let name = chosen.room.read().clone();
        if self.room.as_ref().is_none_or(|room| room.asked != name) {
            self.room = None;
            self.room_error = None;
            if !name.is_empty() {
                match self.open_room(&name, rooms) {
                    Ok(room) => self.room = Some(room),
                    Err(e) => self.room_error = Some(format!("Could not play room {name}: {e}.")),
                }
            }
        }
        self.chosen_room = name;
        if self.room.is_none() {
            let path = chosen.sofa.read().clone();
            self.open_file(&path);
        }
    }

    fn open_room(&self, name: &str, folder: Option<&Path>) -> Result<LoadedRoom, String> {
        let room = Room::open(folder.ok_or("there is no folder for rooms")?, name)?;
        let mut irs = room.at_rate(f64::from(self.sample_rate))?;
        let gain = match_level(&mut irs, self.sample_rate).ok_or("it is silent")?;
        if room.peak_gain * gain > MAX_ROOM_GAIN {
            return Err("one tone would be far too loud, so this is not a room".to_owned());
        }
        Ok(LoadedRoom {
            asked: name.to_owned(),
            facts: RoomFacts {
                seconds: room.seconds(),
                file: room.file,
            },
            irs: [irs.ll, irs.lr, irs.rl, irs.rr],
        })
    }

    fn open_file(&mut self, path: &str) {
        if self.file.is_some() && self.path == path {
            return;
        }
        self.file = None;
        self.file_error = None;
        self.path = path.to_owned();
        if !path.is_empty() {
            match MySofa::open(path, self.sample_rate) {
                Ok(file) => self.file = Some(file),
                // libmysofa gives the same number for a missing file and an unusable one.
                Err(_) if !Path::new(path).exists() => {
                    self.file_error = Some("the file is not there.".to_owned());
                }
                Err(error) => self.file_error = Some(error.to_string()),
            }
        }
    }

    /// The four responses to play, or `None` if nothing is loaded.
    fn responses(&self, angles: Angles) -> Result<Option<Irs>, String> {
        if let Some(room) = &self.room {
            let [ll, lr, rl, rr] = room.irs.clone();
            return Ok(Some(Irs { ll, lr, rl, rr }));
        }
        let Some(file) = &self.file else {
            return Ok(None);
        };
        let ears = |azimuth: f32, elevation: f32| {
            let hrir = file
                .get_hrtf_irs(sofa_azimuth(azimuth), elevation, RADIUS)
                .map_err(|e| e.to_string())?;
            let delayed = |ir: &[f32], seconds: f32| {
                apply_delay(ir, f64::from(seconds) * f64::from(self.sample_rate))
            };
            Ok::<_, String>((
                delayed(&hrir.left, hrir.delay_left),
                delayed(&hrir.right, hrir.delay_right),
            ))
        };
        let (ll, lr) = ears(angles.left_azimuth, angles.left_elevation)?;
        let (rl, rr) = ears(angles.right_azimuth, angles.right_elevation)?;
        let mut irs = Irs { ll, lr, rl, rr };
        match_level(&mut irs, self.sample_rate).ok_or("the filters are silent")?;
        Ok(Some(irs))
    }

    fn status(&self) -> String {
        let problem = self.problem();
        if let Some(room) = &self.room {
            let name = room.facts.file.name();
            return match problem {
                None => format!("Room: {name}"),
                Some(problem) => format!("Room: {name} ({problem})"),
            };
        }
        let file = match (&self.file, &self.file_error) {
            // It is in `problem`.
            (_, Some(_)) => None,
            (Some(_), None) => Some(format!("Loaded: {}", self.file_name())),
            (None, None) => Some("No SOFA file: the sound passes through".to_owned()),
        };
        problem
            .into_iter()
            .chain(file)
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn problem(&self) -> Option<String> {
        if let Some(room) = &self.room {
            let error = room.facts.file.info_error.as_ref()?;
            return Some(format!("its info file is unusable: {error}"));
        }
        let file = self
            .file_error
            .as_ref()
            .map(|error| format!("Could not load {}: {error}", self.file_name()));
        let all: Vec<String> = self.room_error.clone().into_iter().chain(file).collect();
        (!all.is_empty()).then(|| all.join(" "))
    }

    fn file_name(&self) -> String {
        Path::new(&self.path)
            .file_name()
            .map_or(self.path.clone(), |name| name.to_string_lossy().into())
    }
}

/// Makes `irs` as loud as the dry sound and returns the gain that took. `None` if they are silent.
fn match_level(irs: &mut Irs, sample_rate: f32) -> Option<f32> {
    let gain = matching_gain(irs, f64::from(sample_rate))?;
    for path in [&mut irs.ll, &mut irs.lr, &mut irs.rl, &mut irs.rr] {
        path.iter_mut().for_each(|tap| *tap *= gain);
    }
    Some(gain)
}

/// Strips common pre-onset acoustic propagation silence and windows the response to a tight 14 ms
/// early speaker cue (preserving exact interaural ITD/ILD while removing late reverb overhang for
/// live producing/tracking).
pub fn tighten_early_cue(irs: &mut Irs, sample_rate: f32) {
    let paths = [&irs.ll, &irs.lr, &irs.rl, &irs.rr];
    let peak = paths
        .iter()
        .flat_map(|p| p.iter())
        .fold(0.0_f32, |m, x| m.max(x.abs()));
    if peak <= 1e-8 {
        return;
    }
    let thresh = peak * 0.10;
    let first_onset = paths
        .iter()
        .filter_map(|p| p.iter().position(|x| x.abs() >= thresh))
        .min()
        .unwrap_or(0);
    let pre_margin = ((0.0004 * sample_rate).round() as usize).max(4);
    let trim = first_onset.saturating_sub(pre_margin);

    let keep = ((0.014 * sample_rate).round() as usize).max(64);
    let fade_len = ((0.006 * sample_rate).round() as usize).clamp(16, keep / 2);
    let fade_start = keep - fade_len;

    for path in [&mut irs.ll, &mut irs.lr, &mut irs.rl, &mut irs.rr] {
        if path.is_empty() {
            continue;
        }
        if trim > 0 && trim < path.len() {
            path.drain(0..trim);
        } else if trim >= path.len() {
            path.clear();
            continue;
        }
        if path.len() > keep {
            path.truncate(keep);
        }
        for (idx, sample) in path.iter_mut().enumerate().skip(fade_start) {
            let t = ((idx - fade_start) as f32 / (fade_len as f32)).clamp(0.0, 1.0);
            let w = 0.5 * (1.0 + (std::f32::consts::PI * t).cos());
            *sample *= w;
        }
    }
    let _ = match_level(irs, sample_rate);
}

fn unity_linear_eq_filters() -> FilterSet {
    let mut delay = vec![0.0_f32; LINEAR_EQ_TAPS];
    delay[LINEAR_EQ_DELAY] = 1.0;
    let irs = Irs {
        ll: delay.clone(),
        lr: Vec::new(),
        rl: Vec::new(),
        rr: delay,
    };
    FilterSet::prepare(&irs).expect("valid delayed unit impulse")
}

/// Passes the sound through unchanged.
fn unity() -> Irs {
    Irs {
        ll: vec![1.0],
        lr: Vec::new(),
        rl: Vec::new(),
        rr: vec![1.0],
    }
}

fn unity_filters() -> FilterSet {
    FilterSet::prepare(&unity()).expect("a single finite tap is a valid filter")
}

/// What the audio thread, the background thread and the editor share.
pub struct Shared {
    /// Never locked on the audio thread. Held from reading the source until the result is in
    /// `ready`, so results arrive in the order of the changes they reflect.
    source: Mutex<Source>,
    /// Holds one set: a newer one replaces one that was never collected.
    ready: ArrayQueue<Prepared>,
    retired: ArrayQueue<Box<FilterSet>>,
    eq_ready: ArrayQueue<PreparedLinearEq>,
    eq_retired: ArrayQueue<Box<FilterSet>>,
    tight_cue: std::sync::atomic::AtomicBool,
    /// Requests that are queued or running.
    tasks: AtomicUsize,
    /// The newest thread started by [`Shared::spawn`].
    thread: Mutex<Option<JoinHandle<()>>>,
    playing: Mutex<Arc<Playing>>,
    /// Where the rooms are, and those that [`Shared::find_rooms`] found there.
    rooms_folder: Option<PathBuf>,
    rooms: Mutex<Arc<[RoomFile]>>,
    /// Highest output level per ear since the last [`Shared::take_peaks`], as the bits of an `f32`.
    peaks: [AtomicU32; 2],
    /// Highest post-output 4x True Peak (ITU-R BS.1770) since last clear.
    max_true_peak: AtomicU32,
    /// Latched true when post-output 4x True Peak crossed `-0.1 dBTP` (`TRUE_PEAK_CLIP`).
    clip_latched: std::sync::atomic::AtomicBool,
    /// Frames remaining to keep the amber hot-output (`> -1.0 dBFS`) warning lit.
    hot_hold_frames: AtomicUsize,
}

impl Shared {
    /// For the user: which file is loaded, or why it is not.
    pub fn status(&self) -> String {
        self.playing.lock().status.clone()
    }

    /// What plays now. Cheap: compare with `Arc::ptr_eq` to see whether anything changed.
    pub fn playing(&self) -> Arc<Playing> {
        self.playing.lock().clone()
    }

    /// Files are being loaded or filters made.
    pub fn busy(&self) -> bool {
        let loading = |thread: &JoinHandle<()>| !thread.is_finished();
        self.tasks.load(Ordering::Relaxed) > 0 || self.thread.lock().as_ref().is_some_and(loading)
    }

    /// The highest output level of the left and the right ear since the last call; 1.0 is full
    /// scale. Drop the first value after opening a window: it may be old.
    pub fn take_peaks(&self) -> [f32; 2] {
        [0, 1].map(|ear: usize| f32::from_bits(self.peaks[ear].swap(0, Ordering::Relaxed)))
    }

    pub fn max_true_peak(&self) -> f32 {
        f32::from_bits(self.max_true_peak.load(Ordering::Relaxed))
    }

    pub fn clip_latched(&self) -> bool {
        self.clip_latched.load(Ordering::Relaxed)
    }

    pub fn hot_active(&self) -> bool {
        self.hot_hold_frames.load(Ordering::Relaxed) > 0
    }

    pub fn clear_output_clip(&self) {
        self.clip_latched.store(false, Ordering::Relaxed);
        self.max_true_peak.store(0, Ordering::Relaxed);
        self.hot_hold_frames.store(0, Ordering::Relaxed);
    }

    /// The folder to put room files in, whether or not it exists.
    pub fn rooms_folder(&self) -> Option<&Path> {
        self.rooms_folder.as_deref()
    }

    /// The rooms found by the last [`Shared::find_rooms`].
    pub fn rooms(&self) -> Arc<[RoomFile]> {
        self.rooms.lock().clone()
    }

    /// Looks for rooms on another thread. Call it when a window opens.
    pub fn find_rooms(self: &Arc<Self>) {
        let shared = self.clone();
        self.spawn(move || {
            let folder = shared.rooms_folder.as_deref();
            let found = folder.map(headstage_rooms::list).unwrap_or_default();
            *shared.rooms.lock() = found.into();
        });
    }

    pub fn set_tight_cue(&self, on: bool) {
        self.tight_cue.store(on, Ordering::Relaxed);
    }

    pub fn tight_cue(&self) -> bool {
        self.tight_cue.load(Ordering::Relaxed)
    }

    /// Prepares filters for `request` and hands them to the audio thread. Loads what is chosen if
    /// a new state may have changed it.
    pub fn prepare(&self, request: &Request, chosen: Chosen) {
        self.free_retired();
        let mut source = self.source.lock();
        if let Some(bands) = request.linear_eq {
            let sr = source.sample_rate;
            let taps = linear_phase_fir(&bands, sr);
            let irs = Irs {
                ll: taps.clone(),
                lr: Vec::new(),
                rl: Vec::new(),
                rr: taps,
            };
            if let Ok(filters) = FilterSet::prepare(&irs) {
                drop(self.eq_ready.force_push(PreparedLinearEq {
                    filters: Box::new(filters),
                    bands,
                    sample_rate: sr,
                }));
            }
        }
        // An older one was asked for before the last `initialize`, which used newer angles.
        if request.generation < source.generation {
            return;
        }
        if request.generation > source.generation {
            source.generation = request.generation;
            source.open(chosen, self.rooms_folder());
        }
        if request.rebuild_spatial {
            self.hand_over(self.build(&mut source, request.angles, request.tight_cue));
        }
    }

    /// Loads the ear file and the room that are chosen now, also if they are open already, and
    /// hands their filters to the audio thread.
    pub fn load(&self, chosen: Chosen, angles: Angles) {
        self.free_retired();
        let mut source = self.source.lock();
        source.file = None;
        self.reopen(&mut source, chosen, angles);
    }

    /// Like [`Shared::load`], but keeps an ear file that is open already.
    pub fn load_room(&self, chosen: Chosen, angles: Angles) {
        self.free_retired();
        let mut source = self.source.lock();
        self.reopen(&mut source, chosen, angles);
    }

    /// The choice is read with `source` locked, so that the last of several wins.
    fn reopen(&self, source: &mut Source, chosen: Chosen, angles: Angles) {
        source.room = None;
        source.open(chosen, self.rooms_folder());
        self.hand_over(self.build(source, angles, self.tight_cue()));
    }

    /// Runs `work` on a new thread, after any earlier work given to this function. Dropping
    /// [`Spatial`] waits for it.
    ///
    /// The editor uses this instead of nih-plug's `AsyncExecutor`. That one keeps the plugin
    /// alive, and the plugin keeps the editor alive, so neither would ever be freed.
    pub fn spawn(&self, work: impl FnOnce() + Send + 'static) {
        let mut slot = self.thread.lock();
        let earlier = slot.take();
        *slot = Some(thread::spawn(move || {
            if let Some(earlier) = earlier {
                let _ = earlier.join();
            }
            work();
        }));
    }

    /// Always gives a playable set: without usable filters the sound passes through.
    fn build(&self, source: &mut Source, angles: Angles, tight_cue: bool) -> Prepared {
        let result = source.responses(angles).and_then(|irs| match irs {
            Some(mut irs) => {
                if tight_cue {
                    tighten_early_cue(&mut irs, source.sample_rate);
                }
                let filters = FilterSet::prepare(&irs).map_err(|e| e.to_string())?;
                Ok(Some((irs, filters)))
            }
            None => Ok(None),
        });
        // After a failed load there is no file, and the reason must stay.
        if source.file.is_some() {
            source.file_error = result.as_ref().err().cloned();
        }
        let loaded = result.ok().flatten();
        let taps = loaded.as_ref().map_or(0, |(irs, _)| {
            let paths = [&irs.ll, &irs.lr, &irs.rl, &irs.rr];
            paths.map(Vec::len).into_iter().max().unwrap_or(0)
        });
        let (irs, filters) = loaded.unwrap_or_else(|| (unity(), unity_filters()));

        let playing = Playing {
            status: source.status(),
            problem: source.problem(),
            ear_file_failed: source.file_error.is_some(),
            room: source.room.as_ref().map(|room| room.facts.clone()),
            irs,
            sample_rate: source.sample_rate,
            chosen_room: source.chosen_room.clone(),
            ear_file: source.path.clone(),
            angles,
        };
        *self.playing.lock() = Arc::new(playing);
        Prepared {
            filters: Box::new(filters),
            taps,
            origin: Origin {
                angles,
                tight_cue,
                generation: source.generation,
                room: source.room.is_some(),
            },
        }
    }

    fn hand_over(&self, prepared: Prepared) {
        drop(self.ready.force_push(prepared));
    }

    fn free_retired(&self) {
        while self.retired.pop().is_some() {}
        while self.eq_retired.pop().is_some() {}
    }
}

/// Counts one request for as long as it exists, also when the queue refuses it.
struct Ticket(Arc<Shared>);

impl Ticket {
    fn new(shared: &Arc<Shared>) -> Self {
        shared.tasks.fetch_add(1, Ordering::Relaxed);
        Self(shared.clone())
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        // Pairs with the load in `poll`: whoever sees the task gone also sees its result.
        self.0.tasks.fetch_sub(1, Ordering::Release);
    }
}

/// Asks the background thread for the filters of new angles, or of a choice that may be new.
pub struct Request {
    angles: Angles,
    tight_cue: bool,
    rebuild_spatial: bool,
    linear_eq: Option<[BandConfig; 10]>,
    generation: u64,
    _ticket: Ticket,
}

/// The audio thread's side.
pub struct Spatial {
    shared: Arc<Shared>,
    renderer: Renderer,
    /// Collected, but the renderer is still busy with the previous change.
    next: Option<Prepared>,
    /// What the newest collected set was made for.
    newest: Origin,
    linear_eq_renderer: Renderer,
    next_eq: Option<PreparedLinearEq>,
    newest_eq: Option<([BandConfig; 10], f32)>,
    sample_rate: f32,
    /// Filter length of the set in use, or 0 when the sound passes through.
    taps: usize,
    /// Goes up whenever the choice may have changed.
    generation: u64,
    true_peak: headstage_core::TruePeakMeter,
}

impl Drop for Spatial {
    /// The host may unload the library next, so no thread may still run its code.
    fn drop(&mut self) {
        let thread = self.shared.thread.lock().take();
        if let Some(thread) = thread {
            let _ = thread.join();
        }
    }
}

impl Spatial {
    /// Passes sound through until [`Spatial::initialize`] is called.
    pub fn new(angles: Angles) -> Self {
        Self::with_rooms(angles, headstage_rooms::folder())
    }

    fn with_rooms(angles: Angles, rooms_folder: Option<PathBuf>) -> Self {
        let source = Source {
            file: None,
            path: String::new(),
            file_error: None,
            chosen_room: String::new(),
            room: None,
            room_error: None,
            sample_rate: 48_000.0,
            generation: 0,
        };
        let playing = Playing {
            status: String::new(),
            problem: None,
            ear_file_failed: false,
            room: None,
            irs: unity(),
            sample_rate: source.sample_rate,
            chosen_room: String::new(),
            ear_file: String::new(),
            angles,
        };
        Self {
            shared: Arc::new(Shared {
                source: Mutex::new(source),
                ready: ArrayQueue::new(1),
                retired: ArrayQueue::new(4),
                eq_ready: ArrayQueue::new(1),
                eq_retired: ArrayQueue::new(4),
                tight_cue: std::sync::atomic::AtomicBool::new(false),
                tasks: AtomicUsize::new(0),
                thread: Mutex::new(None),
                playing: Mutex::new(Arc::new(playing)),
                rooms_folder,
                rooms: Mutex::new(Arc::new([])),
                peaks: Default::default(),
                max_true_peak: AtomicU32::new(0),
                clip_latched: std::sync::atomic::AtomicBool::new(false),
                hot_hold_frames: AtomicUsize::new(0),
            }),
            renderer: Renderer::new(unity_filters(), 1),
            next: None,
            newest: Origin {
                angles,
                tight_cue: false,
                generation: 0,
                room: false,
            },
            linear_eq_renderer: Renderer::new(unity_linear_eq_filters(), 1),
            next_eq: None,
            newest_eq: None,
            sample_rate: 48_000.0,
            taps: 0,
            generation: 0,
            true_peak: headstage_core::TruePeakMeter::new(),
        }
    }

    pub fn shared(&self) -> &Arc<Shared> {
        &self.shared
    }

    /// Loads what is chosen and its first filters before returning. Not for the audio thread.
    pub fn initialize(&mut self, chosen: Chosen, angles: Angles, sample_rate: f32) {
        let mut source = self.shared.source.lock();
        if source.sample_rate != sample_rate {
            // Their responses were resampled for the old rate.
            source.file = None;
            source.room = None;
            source.sample_rate = sample_rate;
        }
        self.generation += 1;
        source.generation = self.generation;
        source.open(chosen, self.shared.rooms_folder());
        let first = self.shared.build(&mut source, angles, self.shared.tight_cue());
        // Made for the previous rate or file. Nothing newer can arrive while the lock is held.
        while self.shared.ready.pop().is_some() {}
        while self.shared.eq_ready.pop().is_some() {}
        drop(source);

        self.next = None;
        self.next_eq = None;
        self.newest_eq = None;
        self.sample_rate = sample_rate;
        self.shared.free_retired();
        self.newest = first.origin;
        self.taps = first.taps;
        let fade = (FADE_SECONDS * sample_rate) as usize;
        self.renderer = Renderer::new(*first.filters, fade);
        self.linear_eq_renderer = Renderer::new(unity_linear_eq_filters(), fade);
    }

    /// Initializes the linear-phase EQ renderer synchronously during [`Plugin::initialize`].
    pub fn initialize_linear_eq(&mut self, bands: [BandConfig; 10], sample_rate: f32) {
        let taps = linear_phase_fir(&bands, sample_rate);
        let irs = Irs {
            ll: taps.clone(),
            lr: Vec::new(),
            rl: Vec::new(),
            rr: taps,
        };
        if let Ok(filters) = FilterSet::prepare(&irs) {
            let fade = (FADE_SECONDS * sample_rate) as usize;
            self.linear_eq_renderer = Renderer::new(filters, fade);
            self.newest_eq = Some((bands, sample_rate));
        }
    }

    /// Takes in a new state while the sound goes on: the next [`Spatial::poll`] asks for its
    /// file, and the renderer fades to it. The audio thread waits for this, so it does no work.
    pub fn refresh(&mut self) {
        self.generation += 1;
    }

    /// Takes in finished filters. Returns a request to schedule if `wanted` or a new state needs
    /// new ones.
    pub fn poll(&mut self, wanted: Angles) -> Option<Request> {
        self.poll_with_eq(wanted, None)
    }

    /// Like [`Spatial::poll`], also keeping the optional linear-phase EQ FIR up to date.
    pub fn poll_with_eq(
        &mut self,
        wanted: Angles,
        wanted_linear_eq: Option<[BandConfig; 10]>,
    ) -> Option<Request> {
        // Before collecting: a task that ends in between counts as running for one more call,
        // and is not mistaken for one that was lost.
        let idle = self.shared.tasks.load(Ordering::Acquire) == 0;
        let want_tight = self.shared.tight_cue();

        let retired = &self.shared.retired;
        // This thread is the only one that adds to `retired`, so a push after `is_full` fits.
        if !retired.is_full() {
            if let Some(old) = self.renderer.take_retired() {
                let _ = retired.push(old);
            }
        }
        if self.next.is_none() || !retired.is_full() {
            if let Some(new) = self.shared.ready.pop() {
                self.newest = new.origin;
                if let Some(unused) = self.next.replace(new) {
                    let _ = retired.push(unused.filters);
                }
            }
        }
        if let Some(next) = self.next.take() {
            match self.renderer.swap(next.filters) {
                Ok(()) => self.taps = next.taps,
                Err(filters) => self.next = Some(Prepared { filters, ..next }),
            }
        }

        let eq_retired = &self.shared.eq_retired;
        if !eq_retired.is_full() {
            if let Some(old) = self.linear_eq_renderer.take_retired() {
                let _ = eq_retired.push(old);
            }
        }
        if self.next_eq.is_none() || !eq_retired.is_full() {
            if let Some(new) = self.shared.eq_ready.pop() {
                self.newest_eq = Some((new.bands, new.sample_rate));
                if let Some(unused) = self.next_eq.replace(new) {
                    let _ = eq_retired.push(unused.filters);
                }
            }
        }
        if let Some(next_eq) = self.next_eq.take() {
            if let Err(filters) = self.linear_eq_renderer.swap(next_eq.filters) {
                self.next_eq = Some(PreparedLinearEq { filters, ..next_eq });
            }
        }

        // A background task is also what empties `retired`.
        let spatial_current = self.newest.generation == self.generation
            && self.newest.tight_cue == want_tight
            && (self.newest.room || self.newest.angles == wanted);
        let need_linear_eq = match wanted_linear_eq {
            Some(bands) if self.newest_eq != Some((bands, self.sample_rate)) => Some(bands),
            _ => None,
        };
        let need_task = !spatial_current
            || need_linear_eq.is_some()
            || retired.is_full()
            || eq_retired.is_full();
        (idle && need_task).then(|| Request {
            angles: wanted,
            tight_cue: want_tight,
            rebuild_spatial: !spatial_current,
            linear_eq: need_linear_eq,
            generation: self.generation,
            _ticket: Ticket::new(&self.shared),
        })
    }

    pub fn process_linear_eq(&mut self, input: [&[f32]; 2], output: [&mut [f32]; 2]) {
        let [out_l, out_r] = output;
        self.linear_eq_renderer
            .process(input[0], input[1], out_l, out_r);
    }

    pub fn process(&mut self, input: [&[f32]; 2], output: [&mut [f32]; 2]) {
        let [out_l, out_r] = output;
        self.renderer.process(input[0], input[1], out_l, out_r);
    }

    /// Filter length in samples, or 0 when the sound just passes through.
    pub fn taps(&self) -> usize {
        self.taps
    }

    /// Takes note of the levels the listener hears (including 4x post-output True Peak), for [`Shared::take_peaks`].
    pub fn note_peaks(&mut self, ears: [&[f32]; 2]) {
        for (peak, ear) in self.shared.peaks.iter().zip(ears) {
            let highest = ear.iter().fold(0.0, |peak: f32, x| peak.max(x.abs()));
            // The bits of positive numbers are in the same order as the numbers.
            peak.fetch_max(highest.to_bits(), Ordering::Relaxed);
        }
        let [tp_l, tp_r] = self.true_peak.process(ears[0], ears[1]);
        let tp = tp_l.max(tp_r);
        if tp > 0.0 {
            self.shared
                .max_true_peak
                .fetch_max(tp.to_bits(), Ordering::Relaxed);
        }
        if tp >= headstage_core::TRUE_PEAK_CLIP {
            self.shared.clip_latched.store(true, Ordering::Relaxed);
        } else if tp >= headstage_core::CEILING {
            self.shared
                .hot_hold_frames
                .store(self.sample_rate.max(8_000.0) as usize, Ordering::Relaxed);
        } else {
            let n = ears[0].len();
            let prev = self.shared.hot_hold_frames.load(Ordering::Relaxed);
            if prev > 0 {
                self.shared
                    .hot_hold_frames
                    .store(prev.saturating_sub(n), Ordering::Relaxed);
            }
        }
    }

    /// Forgets all sound heard so far.
    pub fn reset(&mut self) {
        self.renderer.reset();
        self.linear_eq_renderer.reset();
        self.true_peak.reset();
    }

    /// Waits until no request is queued or running, for two seconds at most. Not for the audio
    /// thread, unless it renders offline.
    pub fn wait_for_tasks(&self) {
        let end = Instant::now() + Duration::from_secs(2);
        while self.shared.tasks.load(Ordering::Acquire) > 0 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/data/hrtf/subject_003.sofa");
    const RATE: f32 = 44_100.0;

    /// What a project would hold.
    struct Project {
        sofa: RwLock<String>,
        room: RwLock<String>,
    }

    impl Project {
        fn new(sofa: &str, room: &str) -> Self {
            Self {
                sofa: RwLock::new(sofa.to_owned()),
                room: RwLock::new(room.to_owned()),
            }
        }

        fn chosen(&self) -> Chosen<'_> {
            Chosen {
                sofa: &self.sofa,
                room: &self.room,
            }
        }
    }

    fn ear_file() -> Project {
        Project::new(FILE, "")
    }

    fn angles(left: f32, right: f32) -> Angles {
        Angles {
            left_azimuth: left,
            left_elevation: 0.0,
            right_azimuth: right,
            right_elevation: 0.0,
        }
    }

    fn started(path: &str, at: Angles) -> Spatial {
        let mut spatial = Spatial::new(at);
        spatial.initialize(Project::new(path, "").chosen(), at, RATE);
        spatial
    }

    /// Responses of both ears to a click in one channel.
    fn click(spatial: &mut Spatial, channel: usize) -> [Vec<f32>; 2] {
        const N: usize = 4096;
        let silence = vec![0.0; N];
        let mut input = [silence.clone(), silence.clone()];
        input[channel][0] = 1.0;
        let mut out = [silence.clone(), silence];
        let [l, r] = &mut out;
        spatial.process([&input[0], &input[1]], [l, r]);
        out
    }

    fn energy(x: &[f32]) -> f32 {
        x.iter().map(|v| v * v).sum()
    }

    /// Runs the background side until nothing more is asked for, as a host would.
    fn settle(spatial: &mut Spatial, wanted: Angles) {
        settle_with(spatial, wanted, &ear_file());
    }

    fn settle_with(spatial: &mut Spatial, wanted: Angles, project: &Project) {
        for _ in 0..10 {
            if let Some(request) = spatial.poll(wanted) {
                spatial.shared.prepare(&request, project.chosen());
            }
            click(spatial, 0);
        }
    }

    fn assert_sounds_like(spatial: &mut Spatial, at: Angles) {
        let mut fresh = started(FILE, at);
        for channel in 0..2 {
            let (got, want) = (click(spatial, channel), click(&mut fresh, channel));
            assert!(energy(&want[0]) > 0.0);
            for ear in 0..2 {
                for (g, w) in got[ear].iter().zip(&want[ear]) {
                    assert!((g - w).abs() < 1e-5, "{at:?}: {g} should be {w}");
                }
            }
        }
    }

    #[test]
    fn negative_app_azimuth_is_left() {
        assert_eq!(sofa_azimuth(-30.0), 30.0);
        // Both speakers on the left: each is louder in the left ear.
        let mut spatial = started(FILE, angles(-30.0, -60.0));
        for channel in 0..2 {
            let [left, right] = click(&mut spatial, channel);
            assert!(energy(&left) > 2.0 * energy(&right), "speaker {channel}");
        }
    }

    #[test]
    fn last_value_wins() {
        let start = angles(-30.0, 30.0);
        let mut spatial = started(FILE, start);
        assert!(spatial.poll(start).is_none(), "nothing changed");

        // Moves while one request is under way are not requested one by one.
        let first = spatial
            .poll(angles(-40.0, 30.0))
            .expect("asks for new filters");
        assert!(spatial.poll(angles(-50.0, 30.0)).is_none());
        assert!(spatial.poll(angles(-80.0, 45.0)).is_none());
        spatial.shared.prepare(&first, ear_file().chosen());
        drop(first);
        settle(&mut spatial, angles(-80.0, 45.0));
        assert_sounds_like(&mut spatial, angles(-80.0, 45.0));

        // Back to the earlier value while its replacement is on the way.
        let away = spatial
            .poll(angles(10.0, 45.0))
            .expect("asks for new filters");
        assert!(spatial.poll(angles(-80.0, 45.0)).is_none());
        spatial.shared.prepare(&away, ear_file().chosen());
        drop(away);
        settle(&mut spatial, angles(-80.0, 45.0));
        assert_sounds_like(&mut spatial, angles(-80.0, 45.0));

        // A full task queue drops the request; the next call asks again.
        drop(
            spatial
                .poll(angles(0.0, 60.0))
                .expect("asks for new filters"),
        );
        settle(&mut spatial, angles(0.0, 60.0));
        assert_sounds_like(&mut spatial, angles(0.0, 60.0));
    }

    #[test]
    fn work_from_before_initialize_is_discarded() {
        let mut spatial = started(FILE, angles(-30.0, 30.0));
        let queued = spatial.poll(angles(-80.0, 30.0)).unwrap();
        // Finished before, never collected.
        spatial.shared.prepare(&queued, ear_file().chosen());
        spatial.initialize(ear_file().chosen(), angles(-10.0, 30.0), RATE);
        assert!(spatial.shared.ready.is_empty());
        // Queued before, run after.
        spatial.shared.prepare(&queued, ear_file().chosen());
        assert!(spatial.shared.ready.is_empty());
        drop(queued);
        assert_sounds_like(&mut spatial, angles(-10.0, 30.0));
    }

    #[test]
    fn a_file_chosen_while_playing_is_loaded() {
        let at = angles(-30.0, 30.0);
        let mut spatial = started("", at);
        assert_eq!(spatial.taps(), 0);
        assert!(spatial.shared.status().starts_with("No SOFA file"));

        spatial.shared.load(ear_file().chosen(), at);
        settle(&mut spatial, at);
        assert!(spatial.taps() >= 200);
        assert_eq!(spatial.shared.status(), "Loaded: subject_003.sofa");
        assert_sounds_like(&mut spatial, at);

        spatial
            .shared
            .load(Project::new("/nonexistent/x.sofa", "").chosen(), at);
        settle(&mut spatial, angles(-31.0, 30.0));
        assert_eq!(spatial.taps(), 0);
        let status = spatial.shared.status();
        assert!(status.starts_with("Could not load x.sofa"), "{status}");
        assert!(status.contains("the file is not there"), "{status}");
        assert!(spatial.shared.playing().failed("/nonexistent/x.sofa"));
        assert!(!spatial.shared.playing().failed(FILE));

        // A file that is there but holds something else.
        let other = Project::new("Cargo.toml", "");
        spatial.shared.load(other.chosen(), at);
        let status = spatial.shared.status();
        assert!(status.contains("not a readable SOFA file"), "{status}");
    }

    #[test]
    fn a_new_state_while_playing_loads_its_file_in_the_background() {
        let at = angles(-30.0, 30.0);
        let mut spatial = started("", at);
        spatial.refresh();
        // Playing goes on with the old filters; nothing waits for the file.
        let request = spatial.poll(at).expect("asks for the file");
        assert!(energy(&click(&mut spatial, 0)[0]) == 1.0);
        // Another state arrives before the first one is done. The older result must not count
        // as the newer one's.
        spatial.refresh();
        spatial
            .shared
            .prepare(&request, Project::new("", "").chosen());
        drop(request);
        settle(&mut spatial, at);
        assert_sounds_like(&mut spatial, at);
        assert!(spatial.poll(at).is_none(), "asks only once");
    }

    #[test]
    fn spawned_work_runs_in_order_and_ends_before_drop_returns() {
        let spatial = started("", angles(-30.0, 30.0));
        let done = Arc::new(Mutex::new(Vec::new()));
        for i in 0..3 {
            let done = done.clone();
            spatial.shared.spawn(move || {
                thread::sleep(Duration::from_millis(20 - 10 * i));
                done.lock().push(i);
            });
        }
        drop(spatial);
        assert_eq!(*done.lock(), [0, 1, 2]);
    }

    /// A folder with one room, which ends when dropped.
    struct Rooms(PathBuf);

    impl Rooms {
        fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
            std::fs::create_dir_all(&folder).unwrap();
            let spec = hound::WavSpec {
                channels: 4,
                sample_rate: RATE as u32,
                bits_per_sample: 32,
                sample_format: hound::SampleFormat::Float,
            };
            let mut wav = hound::WavWriter::create(folder.join("a.wav"), spec).unwrap();
            for i in 0..600 {
                for path in 0..4 {
                    let tap = if i == 20 + 30 * path { 0.5 } else { 0.0 };
                    wav.write_sample(tap as f32).unwrap();
                }
            }
            wav.finalize().unwrap();
            Self(folder)
        }

        fn started(&self, project: &Project, at: Angles) -> Spatial {
            let mut spatial = Spatial::with_rooms(at, Some(self.0.clone()));
            spatial.initialize(project.chosen(), at, RATE);
            spatial
        }
    }

    impl Drop for Rooms {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Only the click of each path, at its own time, in both ears of both speakers.
    fn assert_is_the_room(spatial: &mut Spatial) {
        for (speaker, times) in [[20, 50], [80, 110]].into_iter().enumerate() {
            let got = click(spatial, speaker);
            for ear in 0..2 {
                let peak = got[ear][times[ear]];
                assert!(peak > 0.1, "speaker {speaker}, ear {ear}: {peak}");
                let rest = energy(&got[ear]) - peak * peak;
                assert!(rest < 1e-9, "speaker {speaker}, ear {ear}: {rest}");
            }
        }
    }

    #[test]
    fn a_room_plays_at_any_angle_and_gives_way_to_the_ear_file() {
        let rooms = Rooms::new("headstage-room-plays");
        let at = angles(-30.0, 30.0);
        let project = Project::new(FILE, "a.wav");
        let mut spatial = rooms.started(&project, at);
        assert_is_the_room(&mut spatial);
        assert_eq!(spatial.taps(), 600);
        assert_eq!(spatial.shared.status(), "Room: a");
        let playing = spatial.shared.playing();
        assert!(!playing.angles_have_effect());
        assert_eq!(playing.irs.ll.len(), 600);
        assert!(spatial.poll(angles(-60.0, 45.0)).is_none(), "angles matter");

        // The window goes back to the ear file while the angles have moved.
        project.room.write().clear();
        spatial.shared.load_room(project.chosen(), at);
        settle_with(&mut spatial, angles(-60.0, 45.0), &project);
        assert_sounds_like(&mut spatial, angles(-60.0, 45.0));
        assert!(spatial.shared.playing().angles_have_effect());

        // A state with a room arrives.
        *project.room.write() = "a.wav".to_owned();
        spatial.refresh();
        settle_with(&mut spatial, at, &project);
        assert_is_the_room(&mut spatial);
    }

    #[test]
    fn a_missing_room_leaves_the_ear_file() {
        let rooms = Rooms::new("headstage-room-missing");
        let at = angles(-30.0, 30.0);
        let project = Project::new(FILE, "gone.wav");
        let mut spatial = rooms.started(&project, at);
        assert_sounds_like(&mut spatial, at);
        assert!(spatial.shared.playing().room.is_none());
        let status = spatial.shared.status();
        assert!(
            status.starts_with("Could not play room gone.wav: "),
            "{status}"
        );
        assert!(status.ends_with("Loaded: subject_003.sofa"), "{status}");
    }

    #[test]
    fn the_window_gets_rooms_and_peaks() {
        let rooms = Rooms::new("headstage-room-window");
        let at = angles(-30.0, 30.0);
        let mut spatial = rooms.started(&Project::new("", ""), at);
        let shared = spatial.shared().clone();
        assert!(shared.rooms().is_empty());
        shared.find_rooms();
        spatial.note_peaks([&[0.1, -0.5], &[0.0, 0.25]]);
        spatial.note_peaks([&[0.2, f32::NAN], &[0.75, 0.0]]);
        assert_eq!(shared.take_peaks(), [0.5, 0.75]);
        assert_eq!(shared.take_peaks(), [0.0, 0.0]);
        // Waits for the search.
        drop(spatial);
        assert_eq!(shared.rooms()[0].file, "a.wav");
    }
}
