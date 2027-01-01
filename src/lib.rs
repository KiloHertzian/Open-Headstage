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

use nih_plug::prelude::*;
use nih_plug::wrapper::state::ParamValue;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

// Make sure our modules are declared
#[cfg_attr(not(feature = "ui"), allow(dead_code))]
mod autoeq_parser;
mod dsp;
#[cfg(all(feature = "ui", target_os = "linux"))]
mod gl_context;
mod sofa;
pub mod spatial;
#[cfg(feature = "ui")]
mod window;

use crate::autoeq_parser::{BandSetting, FREQUENCY_RANGE, Q_RANGE};
use crate::dsp::parametric_eq::{
    BandConfig, FilterType, LINEAR_EQ_DELAY, LINEAR_EQ_TAPS, StereoParametricEQ,
};
use crate::spatial::{Angles, Chosen, Request, Shared, Spatial};

/// DAW monitoring workflow mode: controls latency, early-vs-full room tail, and IIR vs linear-phase FIR EQ.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum, Serialize, Deserialize, Default)]
pub enum PluginWorkflow {
    #[name = "Tracking: EQ Only (0 ms)"]
    TrackingEqOnly,
    #[name = "Producing: Tight Cue (0 ms)"]
    ProducingTight,
    #[default]
    #[name = "Mixing: Full Room (0 ms)"]
    MixingFull,
    #[name = "Mastering: Linear-Phase EQ"]
    MasteringLinear,
}

fn default_safe_render() -> bool {
    true
}

const NUM_EQ_BANDS: usize = 10;
/// The equaliser follows moving parameters in steps of this many samples.
const EQ_STEP: usize = 32;
/// Samples rendered at a time; the size of the scratch buffers.
const CHUNK: usize = 256;
/// Length of the crossfade when bypass is switched.
const BYPASS_FADE_SECONDS: f32 = 0.02;

#[derive(Params)]
pub struct EqBandParams {
    #[id = "en"]
    pub enabled: BoolParam,
    #[id = "type"]
    pub filter_type: EnumParam<FilterType>,
    #[id = "fc"]
    pub frequency: FloatParam,
    #[id = "q"]
    pub q: FloatParam,
    #[id = "gain"]
    pub gain: FloatParam,
}

impl EqBandParams {
    fn new(band: BandSetting) -> Self {
        let band = band.sanitized();
        Self {
            enabled: BoolParam::new("Enabled", band.enabled),
            filter_type: EnumParam::new("Type", band.filter_type),
            frequency: FloatParam::new(
                "Frequency",
                band.frequency,
                FloatRange::Skewed {
                    min: 20.0,
                    max: 20000.0,
                    factor: FloatRange::skew_factor(-2.0),
                },
            )
            .with_unit(" Hz")
            .with_smoother(SmoothingStyle::Logarithmic(50.0)),
            q: FloatParam::new(
                "Q",
                band.q,
                FloatRange::Linear {
                    min: 0.1,
                    max: 10.0,
                },
            )
            .with_smoother(SmoothingStyle::Linear(50.0)),
            gain: FloatParam::new(
                "Gain",
                band.gain,
                FloatRange::Linear {
                    min: -16.0,
                    max: 16.0,
                },
            )
            .with_unit(" dB")
            .with_smoother(SmoothingStyle::Linear(50.0)),
        }
    }

    fn setting(&self) -> BandSetting {
        BandSetting {
            enabled: self.enabled.value(),
            filter_type: self.filter_type.value(),
            frequency: self.frequency.value(),
            q: self.q.value(),
            gain: self.gain.value(),
        }
    }
}

/// Size of the window in points. Older projects saved it in this shape too.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct WindowSize {
    size: (u32, u32),
}

impl Default for WindowSize {
    fn default() -> Self {
        Self { size: (1160, 710) }
    }
}

#[derive(Params)]
pub struct OpenHeadstageParams {
    #[persist = "editor-state"]
    window_size: RwLock<WindowSize>,
    /// Names of the window's view and look. An unknown or empty name means the usual one.
    #[persist = "view"]
    view: RwLock<String>,
    #[persist = "look"]
    look: RwLock<String>,
    /// Which curve the bands were imported from, or empty.
    #[persist = "correction-name"]
    correction_name: RwLock<String>,

    #[persist = "sofa-path"]
    pub sofa_file_path: Arc<RwLock<String>>,

    /// File name of the measured room, or empty for the ear file. See [`choose_room`].
    #[persist = "room"]
    pub room: Arc<RwLock<String>>,

    #[id = "bypass"]
    pub master_bypass: BoolParam,

    #[id = "out_gain"]
    pub output_gain: FloatParam,

    #[id = "az_l"]
    pub speaker_azimuth_left: FloatParam,
    #[id = "el_l"]
    pub speaker_elevation_left: FloatParam,

    #[id = "az_r"]
    pub speaker_azimuth_right: FloatParam,
    #[id = "el_r"]
    pub speaker_elevation_right: FloatParam,

    #[id = "eq_enable"]
    pub eq_enable: BoolParam,

    #[id = "workflow"]
    pub workflow: EnumParam<PluginWorkflow>,

    /// When enabled (the default), offline DAW bounces/renders bypass both the virtual room and
    /// headphone EQ so they are never accidentally baked into a stereo or mono master file.
    #[id = "safe_render"]
    pub safe_offline_bypass: BoolParam,

    /// Flips when the window changes one of the `persist` fields above, because a host only asks
    /// to save a project after a parameter changed. The value means nothing.
    #[id = "window_choice"]
    window_choice: BoolParam,

    #[nested(array, group = "EQ Bands")]
    pub eq_bands: Vec<EqBandParams>,
}

impl OpenHeadstageParams {
    fn new(config: StandaloneConfig) -> Self {
        let eq_bands = (0..NUM_EQ_BANDS)
            .map(|i| EqBandParams::new(config.eq_bands.get(i).cloned().unwrap_or_default()))
            .collect();

        Self {
            window_size: RwLock::new(config.window_size),
            view: RwLock::new(config.view),
            look: RwLock::new(config.look),
            correction_name: RwLock::new(config.correction_name),
            sofa_file_path: Arc::new(RwLock::new(config.sofa_file_path)),
            room: Arc::new(RwLock::new(config.room)),
            master_bypass: BoolParam::new("Bypass", config.master_bypass),
            output_gain: FloatParam::new(
                "Output Gain",
                config.output_gain,
                FloatRange::Linear {
                    min: util::db_to_gain(-30.0),
                    max: util::db_to_gain(0.0),
                },
            )
            .with_smoother(SmoothingStyle::Logarithmic(50.0))
            .with_unit(" dB")
            .with_value_to_string(formatters::v2s_f32_gain_to_db(2))
            .with_string_to_value(formatters::s2v_f32_gain_to_db()),
            // Not smoothed: the engine fades between the filters of two angles.
            speaker_azimuth_left: FloatParam::new(
                "L Azimuth",
                config.speaker_azimuth_left,
                FloatRange::Linear {
                    min: -90.0,
                    max: 90.0,
                },
            )
            .with_unit("°"),
            speaker_elevation_left: FloatParam::new(
                "L Elevation",
                config.speaker_elevation_left,
                FloatRange::Linear {
                    min: -45.0,
                    max: 45.0,
                },
            )
            .with_unit("°"),
            speaker_azimuth_right: FloatParam::new(
                "R Azimuth",
                config.speaker_azimuth_right,
                FloatRange::Linear {
                    min: -90.0,
                    max: 90.0,
                },
            )
            .with_unit("°"),
            speaker_elevation_right: FloatParam::new(
                "R Elevation",
                config.speaker_elevation_right,
                FloatRange::Linear {
                    min: -45.0,
                    max: 45.0,
                },
            )
            .with_unit("°"),
            eq_enable: BoolParam::new("Enable EQ", config.eq_enable),
            workflow: EnumParam::new("Workflow Mode", config.workflow),
            safe_offline_bypass: BoolParam::new(
                "Auto-Bypass Offline Render",
                config.safe_offline_bypass,
            ),
            window_choice: BoolParam::new("Window Choice", false)
                .non_automatable()
                .hide()
                .hide_in_generic_ui(),
            eq_bands,
        }
    }

    fn angles(&self) -> Angles {
        Angles {
            left_azimuth: self.speaker_azimuth_left.value(),
            left_elevation: self.speaker_elevation_left.value(),
            right_azimuth: self.speaker_azimuth_right.value(),
            right_elevation: self.speaker_elevation_right.value(),
        }
    }

    fn chosen(&self) -> Chosen<'_> {
        Chosen {
            sofa: &self.sofa_file_path,
            room: &self.room,
        }
    }

    fn band_settings(&self) -> Vec<BandSetting> {
        self.eq_bands.iter().map(EqBandParams::setting).collect()
    }

    fn linear_eq_configs(&self) -> [BandConfig; NUM_EQ_BANDS] {
        let on = self.eq_enable.value();
        let q_round = |v: f32, step: f32| (v / step).round() * step;
        std::array::from_fn(|i| {
            let b = self.eq_bands[i].setting().sanitized();
            BandConfig {
                filter_type: b.filter_type,
                center_freq: q_round(b.frequency, 0.1),
                q: q_round(b.q, 0.01),
                gain_db: q_round(b.gain, 0.05),
                enabled: on && b.enabled,
            }
        })
    }
}

/// Plays a room, by its file name as in [`headstage_rooms::RoomFile::file`], or the ear file if
/// `file` is empty. For the window: returns at once and loads on another thread.
pub fn choose_room(params: &Arc<OpenHeadstageParams>, shared: &Arc<Shared>, file: &str) {
    *params.room.write() = file.to_owned();
    load_chosen(params, shared);
}

/// Loads what the parameters choose, on another thread.
fn load_chosen(params: &Arc<OpenHeadstageParams>, shared: &Arc<Shared>) {
    let (params, shared_too) = (params.clone(), shared.clone());
    shared.spawn(move || {
        shared_too.load_room(params.chosen(), params.angles());
        nih_log!("Sound: {}", shared_too.status());
    });
}

/// Plays the ear file at `path` instead of any room. Otherwise like [`choose_room`].
pub fn choose_ear_file(params: &Arc<OpenHeadstageParams>, shared: &Arc<Shared>, path: String) {
    *params.sofa_file_path.write() = path;
    params.room.write().clear();
    let (params, shared_too) = (params.clone(), shared.clone());
    shared.spawn(move || {
        shared_too.load(params.chosen(), params.angles());
        nih_log!("Sound: {}", shared_too.status());
    });
}

pub struct OpenHeadstagePlugin {
    params: Arc<OpenHeadstageParams>,
    spatial: Spatial,
    parametric_eq: StereoParametricEQ,
    /// Samples since the last equaliser step, 0..[`EQ_STEP`].
    eq_step_pos: usize,
    /// Share of the simulation in the sound, in samples of the bypass crossfade: 0 is dry,
    /// `fade_len` is fully simulated.
    fade_pos: usize,
    fade_len: usize,
    /// Scratch buffers for the simulated sound, linear-phase EQ, and the output gain.
    wet: [[f32; CHUNK]; 2],
    eq_scratch: [[f32; CHUNK]; 2],
    gain: [f32; CHUNK],
    sample_rate: f32,
    reported_latency: u32,
    /// The host renders to a file: there is no deadline.
    offline: bool,
    /// `process` ran since the last activation.
    playing: bool,
    /// The next `reset` belongs to a state load, not to the host.
    skip_reset: bool,
}

impl OpenHeadstagePlugin {
    fn new(params: Arc<OpenHeadstageParams>) -> Self {
        Self {
            spatial: Spatial::new(params.angles()),
            params,
            parametric_eq: StereoParametricEQ::new(NUM_EQ_BANDS, 48_000.0),
            eq_step_pos: 0,
            fade_pos: 0,
            fade_len: 1,
            wet: [[0.0; CHUNK]; 2],
            eq_scratch: [[0.0; CHUNK]; 2],
            gain: [0.0; CHUNK],
            sample_rate: 0.0,
            reported_latency: 0,
            offline: false,
            playing: false,
            skip_reset: false,
        }
    }

    /// Where the bypass crossfade is heading.
    fn fade_target(&self) -> usize {
        if self.params.master_bypass.value()
            || self.params.workflow.value() == PluginWorkflow::TrackingEqOnly
        {
            0
        } else {
            self.fade_len
        }
    }

    fn wanted_latency(&self) -> u32 {
        if self.offline && self.params.safe_offline_bypass.value() {
            0
        } else if self.params.workflow.value() == PluginWorkflow::MasteringLinear {
            LINEAR_EQ_DELAY as u32
        } else {
            0
        }
    }

    /// Asks for new filters if they are needed. Offline, also waits for them, so that every
    /// render of a project is the same.
    fn update_filters(&mut self, context: &mut impl ProcessContext<Self>) {
        let wanted = self.params.angles();
        let wf = self.params.workflow.value();
        self.spatial
            .shared()
            .set_tight_cue(wf == PluginWorkflow::ProducingTight);
        let want_lin_eq =
            (wf == PluginWorkflow::MasteringLinear).then(|| self.params.linear_eq_configs());
        // Offline, the second round collects the result, unless a queue was full.
        for _ in 0..if self.offline { 4 } else { 1 } {
            let Some(request) = self.spatial.poll_with_eq(wanted, want_lin_eq) else {
                return;
            };
            context.execute_background(request);
            if self.offline {
                self.spatial.wait_for_tasks();
            }
        }
    }

    /// Runs the symmetric 2049-tap linear-phase FIR headphone equaliser in place without allocating.
    fn equalize_linear(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (l_chunk, r_chunk) in left.chunks_mut(CHUNK).zip(right.chunks_mut(CHUNK)) {
            let n = l_chunk.len();
            let [sl, sr] = &mut self.eq_scratch;
            sl[..n].copy_from_slice(l_chunk);
            sr[..n].copy_from_slice(r_chunk);
            self.spatial
                .process_linear_eq([&sl[..n], &sr[..n]], [l_chunk, r_chunk]);
        }
    }

    /// Runs the headphone equaliser in place. The smoothed settings advance on a grid that is
    /// counted across calls, so the host's block size does not matter.
    fn equalize(&mut self, left: &mut [f32], right: &mut [f32]) {
        let mut done = 0;
        while done < left.len() {
            if self.eq_step_pos == 0 {
                let on = self.params.eq_enable.value();
                for (i, band) in self.params.eq_bands.iter().enumerate() {
                    // Settings that stand still cost only a comparison.
                    self.parametric_eq.set_band(
                        i,
                        BandConfig {
                            filter_type: band.filter_type.value(),
                            center_freq: band.frequency.smoothed.next_step(EQ_STEP as u32),
                            q: band.q.smoothed.next_step(EQ_STEP as u32),
                            gain_db: band.gain.smoothed.next_step(EQ_STEP as u32),
                            enabled: on && band.enabled.value(),
                        },
                    );
                }
            }
            let end = left.len().min(done + EQ_STEP - self.eq_step_pos);
            self.parametric_eq
                .process_block(&mut left[done..end], &mut right[done..end]);
            self.eq_step_pos = (self.eq_step_pos + end - done) % EQ_STEP;
            done = end;
        }
    }

    /// Simulates the speakers and applies bypass and output gain, in place. At most [`CHUNK`]
    /// samples.
    fn simulate(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len();
        let target = self.fade_target();
        let [wet_l, wet_r] = &mut self.wet;
        let (wet_l, wet_r) = (&mut wet_l[..n], &mut wet_r[..n]);
        // Runs during bypass too, so that switching back is seamless.
        self.spatial.process([left, right], [wet_l, wet_r]);
        let gain = &mut self.gain[..n];
        self.params.output_gain.smoothed.next_block_exact(gain);

        for i in 0..n {
            if self.fade_pos < target {
                self.fade_pos += 1;
            } else if self.fade_pos > target {
                self.fade_pos -= 1;
            }
            // Exact at both ends: untouched input at 0, only the simulation at 1.
            let share = self.fade_pos as f32 / self.fade_len as f32;
            left[i] = (left[i] * (1.0 - share) + wet_l[i] * share) * gain[i];
            right[i] = (right[i] * (1.0 - share) + wet_r[i] * share) * gain[i];
        }
    }
}

fn get_config_path() -> Option<PathBuf> {
    let mut config_path = dirs::config_dir()?;
    config_path.push(OpenHeadstagePlugin::VENDOR);
    config_path.push(OpenHeadstagePlugin::NAME);
    config_path.push("open_headstage_standalone.json");
    Some(config_path)
}

// Standalone Persistence
//
// To handle saving and loading the plugin's state in the standalone version, we use a
// dedicated, serializable struct. This is necessary because `nih-plug`'s `Params` struct
// and its parameter types are not directly serializable with `serde`.
//
// The `StandaloneConfig` struct mirrors all the parameters and persistent fields of the
// `OpenHeadstageParams` struct, but uses simple, serializable types (like `f32`, `bool`).
//
// **On Startup:**
// 1. The `OpenHeadstagePlugin::default()` constructor is called.
// 2. It attempts to load and deserialize the `StandaloneConfig` from a JSON file.
// 3. The loaded config (or a default one) is passed to `OpenHeadstageParams::new()`.
// 4. `OpenHeadstageParams::new()` uses the config's values to initialize the `FloatParam`,
//    `BoolParam`, etc. with their correct starting values.
//
// **On Save:**
// 1. The standalone's window closes. A plugin in a host never saves here: its host does.
// 2. `save_standalone_config()` writes the current values to the JSON file.

#[derive(Serialize, Deserialize, Clone)]
struct StandaloneConfig {
    sofa_file_path: String,
    /// Missing in files from before there were rooms.
    #[serde(default)]
    room: String,
    master_bypass: bool,
    output_gain: f32,
    speaker_azimuth_left: f32,
    speaker_elevation_left: f32,
    speaker_azimuth_right: f32,
    speaker_elevation_right: f32,
    eq_enable: bool,
    eq_bands: Vec<BandSetting>,
    // Missing in files from before the window with views.
    #[serde(default)]
    window_size: WindowSize,
    #[serde(default)]
    view: String,
    #[serde(default)]
    look: String,
    #[serde(default)]
    correction_name: String,
    #[serde(default)]
    workflow: PluginWorkflow,
    #[serde(default = "default_safe_render")]
    safe_offline_bypass: bool,
}

impl Default for StandaloneConfig {
    fn default() -> Self {
        Self {
            sofa_file_path: String::new(),
            room: String::new(),
            master_bypass: false,
            output_gain: util::db_to_gain(0.0),
            speaker_azimuth_left: -30.0,
            speaker_elevation_left: 0.0,
            speaker_azimuth_right: 30.0,
            speaker_elevation_right: 0.0,
            eq_enable: false,
            eq_bands: vec![BandSetting::default(); NUM_EQ_BANDS],
            window_size: WindowSize::default(),
            view: String::new(),
            look: String::new(),
            correction_name: String::new(),
            workflow: PluginWorkflow::MixingFull,
            safe_offline_bypass: true,
        }
    }
}

impl StandaloneConfig {
    #[cfg_attr(not(feature = "ui"), allow(dead_code))]
    fn of(params: &OpenHeadstageParams) -> Self {
        Self {
            sofa_file_path: params.sofa_file_path.read().clone(),
            room: params.room.read().clone(),
            master_bypass: params.master_bypass.value(),
            output_gain: params.output_gain.value(),
            speaker_azimuth_left: params.speaker_azimuth_left.value(),
            speaker_elevation_left: params.speaker_elevation_left.value(),
            speaker_azimuth_right: params.speaker_azimuth_right.value(),
            speaker_elevation_right: params.speaker_elevation_right.value(),
            eq_enable: params.eq_enable.value(),
            eq_bands: params.band_settings(),
            window_size: *params.window_size.read(),
            view: params.view.read().clone(),
            look: params.look.read().clone(),
            correction_name: params.correction_name.read().clone(),
            workflow: params.workflow.value(),
            safe_offline_bypass: params.safe_offline_bypass.value(),
        }
    }
}

#[cfg(feature = "ui")]
fn save_standalone_config(params: &OpenHeadstageParams) {
    let save = || -> Option<()> {
        let path = get_config_path()?;
        fs::create_dir_all(path.parent()?).ok()?;
        let json = serde_json::to_string_pretty(&StandaloneConfig::of(params)).ok()?;
        fs::write(path, json).ok()
    };
    if save().is_none() {
        nih_log!("The settings could not be saved");
    }
}

impl Default for OpenHeadstagePlugin {
    fn default() -> Self {
        let config = get_config_path()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        let params = Arc::new(OpenHeadstageParams::new(config));

        Self::new(params)
    }
}

impl Plugin for OpenHeadstagePlugin {
    const NAME: &'static str = "Open Headstage";
    const VENDOR: &'static str = "Open Headstage contributors";
    const URL: &'static str = "https://github.com/KiloHertzian/Open-Headstage";
    // No project address: questions go to the issue tracker.
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: NonZeroU32::new(2),
        main_output_channels: NonZeroU32::new(2),
        ..AudioIOLayout::const_default()
    }];

    const MIDI_INPUT: MidiConfig = MidiConfig::None;
    const SAMPLE_ACCURATE_AUTOMATION: bool = true;

    type SysExMessage = ();
    type BackgroundTask = Request;

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    /// Projects saved by older versions hold 0 Hz and Q 0 for unused bands, and no room.
    fn filter_state(state: &mut PluginState) {
        // Without this, a room chosen before such a project is loaded would stay.
        for key in ["room", "correction-name"] {
            let empty = || "\"\"".to_owned();
            state.fields.entry(key.to_owned()).or_insert_with(empty);
        }
        let default = BandSetting::default();
        for band in 1..=NUM_EQ_BANDS {
            for (id, range, default) in [
                ("fc", FREQUENCY_RANGE, default.frequency),
                ("q", Q_RANGE, default.q),
            ] {
                if let Some(ParamValue::F32(value)) = state.params.get_mut(&format!("{id}_{band}"))
                {
                    if !range.contains(value) {
                        *value = default;
                    }
                }
            }
        }
    }

    // The executor must not be kept: see `Shared::spawn`.
    #[cfg(feature = "ui")]
    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        window::editor(self.params.clone(), self.spatial.shared().clone())
    }

    fn task_executor(&mut self) -> Box<dyn Fn(Self::BackgroundTask) + Send> {
        let params = self.params.clone();
        let spatial = self.spatial.shared().clone();

        Box::new(move |request| spatial.prepare(&request, params.chosen()))
    }

    fn initialize(
        &mut self,
        _audio_io_layout: &AudioIOLayout,
        buffer_config: &BufferConfig,
        context: &mut impl InitContext<Self>,
    ) -> bool {
        let sample_rate = buffer_config.sample_rate;
        self.offline = buffer_config.process_mode == ProcessMode::Offline;
        // nih-plug also calls this, then `reset`, when the host loads a state. The audio thread
        // waits meanwhile, so the sound must go on: `process` asks for what changed.
        if self.playing && sample_rate == self.sample_rate {
            self.spatial.refresh();
            self.skip_reset = true;
            return true;
        }
        self.sample_rate = sample_rate;
        self.parametric_eq = StereoParametricEQ::new(NUM_EQ_BANDS, sample_rate);
        self.fade_len = ((BYPASS_FADE_SECONDS * sample_rate) as usize).max(1);
        let wf = self.params.workflow.value();
        self.spatial
            .shared()
            .set_tight_cue(wf == PluginWorkflow::ProducingTight);
        // The first filters are ready before the first sample.
        self.spatial
            .initialize(self.params.chosen(), self.params.angles(), sample_rate);
        if wf == PluginWorkflow::MasteringLinear {
            self.spatial
                .initialize_linear_eq(self.params.linear_eq_configs(), sample_rate);
        }
        nih_log!("Sound: {}", self.spatial.shared().status());
        let lat = self.wanted_latency();
        self.reported_latency = lat;
        context.set_latency_samples(lat);
        self.reset();
        true
    }

    fn reset(&mut self) {
        if std::mem::take(&mut self.skip_reset) {
            return;
        }
        self.spatial.reset();
        self.parametric_eq.reset();
        self.eq_step_pos = 0;
        self.fade_pos = self.fade_target();
    }

    fn deactivate(&mut self) {
        // nih-plug's background thread serves all instances and stops for good when it finds a
        // task whose instance is gone. So leave none behind.
        self.spatial.wait_for_tasks();
        // That thread lets go of this instance just after a task counts as done. If it were the
        // last to hold it, it would have to free itself.
        std::thread::sleep(std::time::Duration::from_millis(1));
        self.playing = false;
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        self.playing = true;
        let lat = self.wanted_latency();
        if lat != self.reported_latency {
            self.reported_latency = lat;
            context.set_latency_samples(lat);
        }

        // Safe Mastering Default: never bake virtual speakers, room reflections, or personal
        // headphone EQ into an offline bounced stereo/mono master unless explicitly turned off.
        if self.offline && self.params.safe_offline_bypass.value() {
            let [left, right] = buffer.as_slice() else {
                return ProcessStatus::Error("Mismatched channel count");
            };
            self.spatial.note_peaks([left, right]);
            return ProcessStatus::Normal;
        }

        self.update_filters(context);
        let wf = self.params.workflow.value();

        let [left, right] = buffer.as_slice() else {
            return ProcessStatus::Error("Mismatched channel count");
        };
        if wf == PluginWorkflow::MasteringLinear {
            self.equalize_linear(left, right);
        } else {
            self.equalize(left, right);
        }
        for (left, right) in left.chunks_mut(CHUNK).zip(right.chunks_mut(CHUNK)) {
            self.simulate(left, right);
        }
        self.spatial.note_peaks([left, right]);

        let room_taps = if wf == PluginWorkflow::TrackingEqOnly && self.fade_pos == 0 {
            0
        } else {
            self.spatial.taps()
        };
        let eq_taps = if wf == PluginWorkflow::MasteringLinear {
            LINEAR_EQ_TAPS
        } else {
            0
        };
        match room_taps + eq_taps {
            0 => ProcessStatus::Normal,
            taps => ProcessStatus::Tail(taps as u32),
        }
    }
}

impl ClapPlugin for OpenHeadstagePlugin {
    const CLAP_ID: &'static str = "com.opensource.open-headstage";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Binaural speaker simulation plugin");
    const CLAP_MANUAL_URL: Option<&'static str> =
        Some("https://github.com/KiloHertzian/Open-Headstage#readme");
    const CLAP_SUPPORT_URL: Option<&'static str> =
        Some("https://github.com/KiloHertzian/Open-Headstage/issues");
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Stereo];
}

// VST3 support is disabled by default to avoid the GPLv3 license.
// To re-enable, add the `vst3` feature to the `nih_plug` dependency in `Cargo.toml`
// and uncomment the code below.
//
// impl Vst3Plugin for OpenHeadstagePlugin {
//     const VST3_CLASS_ID: [u8; 16] = *b"OpenHeadstageXXX";
//     const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
//         &[Vst3SubCategory::Fx, Vst3SubCategory::Spatial];
// }

nih_export_clap!(OpenHeadstagePlugin);
// nih_export_vst3!(OpenHeadstagePlugin);

#[cfg(test)]
mod tests {
    use super::*;

    /// Written by a version that still had the audio device settings and unusable band defaults.
    #[test]
    fn old_settings_files_still_load() {
        let config: StandaloneConfig = serde_json::from_str(
            r#"{
                "sofa_file_path": "x.sofa", "audio_host": "ALSA", "audio_device": "default",
                "master_bypass": true, "output_gain": 0.5,
                "speaker_azimuth_left": -40.0, "speaker_elevation_left": 0.0,
                "speaker_azimuth_right": 30.0, "speaker_elevation_right": 0.0,
                "eq_enable": true,
                "eq_bands": [{"enabled": false, "filter_type": "Peak", "frequency": 0.0,
                              "q": 0.0, "gain": 0.0}]
            }"#,
        )
        .unwrap();
        let params = OpenHeadstageParams::new(config);
        assert!(params.master_bypass.value());
        assert_eq!(params.angles().left_azimuth, -40.0);
        assert_eq!(*params.sofa_file_path.read(), "x.sofa");
        assert_eq!(*params.room.read(), "");
        assert_eq!(*params.window_size.read(), WindowSize::default());
        assert_eq!(params.eq_bands.len(), NUM_EQ_BANDS);
        for band in params.band_settings() {
            assert_eq!(band, BandSetting::default());
        }
    }

    #[test]
    fn saved_settings_come_back() {
        let mut config = StandaloneConfig {
            room: "a.wav".to_owned(),
            speaker_azimuth_right: 45.0,
            window_size: WindowSize { size: (1300, 800) },
            view: "Ears".to_owned(),
            look: "Paper".to_owned(),
            correction_name: "My headphones".to_owned(),
            ..Default::default()
        };
        config.eq_bands[2].gain = 3.0;
        let saved = StandaloneConfig::of(&OpenHeadstageParams::new(config.clone()));
        let text = serde_json::to_string(&saved).unwrap();
        assert_eq!(text, serde_json::to_string(&config).unwrap());
        let read: StandaloneConfig = serde_json::from_str(&text).unwrap();
        assert_eq!(serde_json::to_string(&read).unwrap(), text);
    }

    #[test]
    fn the_window_of_an_old_project_keeps_its_size() {
        let params = OpenHeadstageParams::new(StandaloneConfig::default());
        let fields = [("editor-state", r#"{"size":[1380,805]}"#)];
        let fields = fields.map(|(key, value)| (key.to_owned(), value.to_owned()));
        params.deserialize_fields(&fields.into());
        assert_eq!(params.window_size.read().size, (1380, 805));
        assert_eq!(*params.view.read(), "");
    }

    #[test]
    fn old_projects_get_usable_unused_bands() {
        let mut state = PluginState {
            version: String::new(),
            params: [
                ("fc_1", 0.0),
                ("q_1", 0.0),
                ("gain_1", 3.0),
                ("fc_10", 0.0),
                ("fc_2", 20.0),
                ("q_2", 10.0),
            ]
            .map(|(id, value)| (id.to_owned(), ParamValue::F32(value)))
            .into(),
            fields: Default::default(),
        };
        OpenHeadstagePlugin::filter_state(&mut state);
        for (id, want) in [
            ("fc_1", 1000.0),
            ("q_1", 0.7),
            ("gain_1", 3.0),
            ("fc_10", 1000.0),
            // The ends of the ranges are valid.
            ("fc_2", 20.0),
            ("q_2", 10.0),
        ] {
            let ParamValue::F32(got) = state.params[id] else {
                panic!("{id} changed its type");
            };
            assert_eq!(got, want, "{id}");
        }
        // An older project has no room; a newer one keeps its own.
        assert_eq!(state.fields["room"], r#""""#);
        assert_eq!(state.fields["correction-name"], r#""""#);
        state.fields.insert("room".into(), r#""x.wav""#.into());
        OpenHeadstagePlugin::filter_state(&mut state);
        assert_eq!(state.fields["room"], r#""x.wav""#);
    }

    #[test]
    fn workflow_latency_and_offline_master_guard() {
        let mut cfg = StandaloneConfig::default();
        assert!(cfg.safe_offline_bypass, "Safe mastering auto-bypass must default to ON");
        assert_eq!(cfg.workflow, PluginWorkflow::MixingFull);

        cfg.workflow = PluginWorkflow::MasteringLinear;
        let mut plugin = OpenHeadstagePlugin::new(Arc::new(OpenHeadstageParams::new(cfg.clone())));
        plugin.offline = false;
        assert_eq!(plugin.wanted_latency(), LINEAR_EQ_DELAY as u32);

        // During offline bounce with safe_offline_bypass = true, latency drops to 0 and master is untouched.
        plugin.offline = true;
        assert_eq!(plugin.wanted_latency(), 0);

        // Intentional binaural headphone export (safe_offline_bypass = false) keeps PDC latency.
        cfg.safe_offline_bypass = false;
        let mut binaural = OpenHeadstagePlugin::new(Arc::new(OpenHeadstageParams::new(cfg)));
        binaural.offline = true;
        assert_eq!(binaural.wanted_latency(), LINEAR_EQ_DELAY as u32);
    }

    #[test]
    fn tight_early_cue_strips_predelay_and_preserves_itd() {
        let sr = 48_000.0;
        let mut ll = vec![0.0_f32; 4_800];
        let mut lr = vec![0.0_f32; 4_800];
        // 200 samples of common time-of-flight silence, then 15 samples ITD between ipsilateral & contralateral ear, plus late tail.
        ll[200] = 0.9;
        lr[215] = 0.45;
        for i in 220..4_800 {
            ll[i] = 0.15 * ((i as f32) * 0.07).sin();
            lr[i] = 0.12 * ((i as f32) * 0.05).cos();
        }
        let mut irs = headstage_core::Irs {
            ll: ll.clone(),
            lr: lr.clone(),
            rl: lr,
            rr: ll,
        };
        crate::spatial::tighten_early_cue(&mut irs, sr);
        let max_keep = (0.014 * sr).round() as usize;
        assert!(irs.ll.len() <= max_keep);
        let idx_ll = irs
            .ll
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.abs().partial_cmp(&b.1.abs()).unwrap())
            .unwrap()
            .0;
        let idx_lr = irs
            .lr
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.abs().partial_cmp(&b.1.abs()).unwrap())
            .unwrap()
            .0;
        assert_eq!(idx_lr - idx_ll, 15, "ITD must be preserved to the exact sample");
        assert!(irs.ll.last().unwrap().abs() < 1e-5, "end of window must fade to 0");
    }
}
