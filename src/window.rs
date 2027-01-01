//! Connects the drawn window of `headstage-ui` to the parameters, the sound and the host.
//!
//! It runs on threads of its own. The audio thread never waits for it: parameters and peaks are
//! atomics, and everything else that is locked here is never locked by `process`.

use crate::autoeq_parser::parse_autoeq_csv;
use crate::spatial::{Playing, Shared};
use crate::{
    NUM_EQ_BANDS, OpenHeadstageParams, PluginWorkflow, choose_ear_file, choose_room, load_chosen,
};
use egui_file_dialog::{DialogState, FileDialog};
use headstage_rooms::RoomFile;
use headstage_ui::{
    Action, Band, BandKind, Control, Correction, GuideAction, LEAST_SIZE, Look, Model, Place,
    PluginGuide, Response, Room, View, Window, Workflow,
};
use nih_plug::prelude::*;
use nih_plug_egui::egui::{self, Context, Key, Modifiers, ViewportCommand, pos2, vec2};
use nih_plug_egui::{EguiState, create_egui_editor};
use parking_lot::Mutex;
use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

/// The drawing is tested up to this size.
const LARGEST_SIZE: [f32; 2] = [1700.0, 1050.0];
/// Side of the corner that resizes the window.
const GRIP: f32 = 18.0;
/// Shorter work than this is not shown, so that nothing flickers while a speaker is dragged.
const BUSY_AFTER: Duration = Duration::from_millis(150);
/// Not even an audio thread that runs takes this long to ask for new filters.
const LATE_AFTER: Duration = Duration::from_millis(500);
/// How long closing waits for the window's thread, which usually ends within a frame.
const CLOSE_WAIT: Duration = Duration::from_secs(1);

const LOOKS: [(Look, &str); 3] = [
    (Look::Graphite, "Graphite"),
    (Look::Green, "Green"),
    (Look::Paper, "Paper"),
];

fn view_named(name: &str) -> View {
    let mut views = View::ALL.into_iter();
    views.find(|view| view.name() == name).unwrap_or_default()
}

fn look_named(name: &str) -> Look {
    let look = LOOKS.iter().find(|look| look.1 == name);
    look.map_or(Look::Graphite, |look| look.0)
}

fn to_ui_workflow(wf: PluginWorkflow) -> Workflow {
    match wf {
        PluginWorkflow::TrackingEqOnly => Workflow::TrackingEqOnly,
        PluginWorkflow::ProducingTight => Workflow::ProducingTight,
        PluginWorkflow::MixingFull => Workflow::MixingFull,
        PluginWorkflow::MasteringLinear => Workflow::MasteringLinear,
    }
}

fn from_ui_workflow(wf: Workflow) -> PluginWorkflow {
    match wf {
        Workflow::TrackingEqOnly => PluginWorkflow::TrackingEqOnly,
        Workflow::ProducingTight => PluginWorkflow::ProducingTight,
        Workflow::MixingFull => PluginWorkflow::MixingFull,
        Workflow::MasteringLinear => PluginWorkflow::MasteringLinear,
    }
}

fn allowed_size((width, height): (u32, u32)) -> (u32, u32) {
    let fit = |v: u32, i: usize| v.clamp(LEAST_SIZE[i] as u32, LARGEST_SIZE[i] as u32);
    (fit(width, 0), fit(height, 1))
}

/// Which file is being asked for.
#[derive(Clone, Copy)]
enum Pick {
    EarFile,
    Correction,
}

/// What the window keeps while it is closed.
struct Gui {
    params: Arc<OpenHeadstageParams>,
    shared: Arc<Shared>,
    window: Window,
    dialog: Option<(Pick, FileDialog)>,
    /// What the last action has to say, until the next one.
    message: Option<String>,
    /// What `response` and `rooms` were made from.
    playing: Option<Arc<Playing>>,
    found: Arc<[RoomFile]>,
    response: Option<Arc<Response>>,
    rooms: Arc<[Room]>,
    /// File name of each of `rooms`.
    files: Vec<String>,
    busy_since: Option<Instant>,
    /// Since when something else plays than what is chosen.
    late_since: Option<Instant>,
    /// Size of the window on the screen.
    size: (u32, u32),
    /// From the pointer to the corner of the window, while that is dragged.
    grip: egui::Vec2,
}

impl Gui {
    fn new(params: Arc<OpenHeadstageParams>, shared: Arc<Shared>) -> Self {
        let view = view_named(&params.view.read());
        Self {
            params,
            shared,
            window: Window::new(view),
            dialog: None,
            message: None,
            playing: None,
            found: Arc::new([]),
            response: None,
            rooms: Arc::new([]),
            files: Vec::new(),
            busy_since: None,
            late_since: None,
            size: (0, 0),
            grip: egui::Vec2::ZERO,
        }
    }

    fn opened(&mut self, ctx: &Context) {
        headstage_ui::setup(ctx);
        self.shared.find_rooms();
        // It is as old as the last time that the window was open.
        self.shared.take_peaks();
        self.size = wanted_size(&self.params);
    }

    fn frame(&mut self, ctx: &Context, setter: &ParamSetter) {
        #[cfg(target_os = "linux")]
        crate::gl_context::end_with_window(ctx);
        self.ask_for_file(ctx, setter);
        // A project may have been loaded.
        let view = view_named(&self.params.view.read());
        if view != self.window.view() {
            self.window.set_view(view);
        }
        self.window.set_plugin_guide(PluginGuide {
            workflow: to_ui_workflow(self.params.workflow.value()),
            safe_offline_render: self.params.safe_offline_bypass.value(),
            has_saved_preset: plugin_preset_path().is_some_and(|p| p.is_file()),
        });
        let model = self.model();
        for action in self.window.show(ctx, &model) {
            self.act(action, setter);
        }
        for guide_action in self.window.guide_actions() {
            match guide_action {
                GuideAction::ChooseWorkflow(wf) => {
                    set(setter, &self.params.workflow, from_ui_workflow(wf));
                }
                GuideAction::SetSafeOfflineRender(on) => {
                    set(setter, &self.params.safe_offline_bypass, on);
                }
                GuideAction::ClearOutputClip => {
                    self.shared.clear_output_clip();
                }
                GuideAction::SavePreset => {
                    save_plugin_preset(&self.params);
                }
                GuideAction::LoadSavedPreset => {
                    if load_plugin_preset(&self.params, setter) {
                        load_chosen(&self.params, &self.shared);
                        note_choice(&self.params, setter);
                    }
                }
                GuideAction::LoadFlagshipPreset => {
                    // `self.files` is sorted by `headstage_rooms::list` priority (#1 = KU100 Reference Listening Room).
                    if let Some(room_file) = self.files.first().cloned() {
                        *self.params.room.write() = room_file;
                        set(setter, &self.params.master_bypass, false);
                        load_chosen(&self.params, &self.shared);
                        note_choice(&self.params, setter);
                    }
                }
            }
        }
        self.resize(ctx, setter);
    }

    fn model(&mut self) -> Model {
        let playing = self.shared.playing();
        let busy = self.is_busy(&playing);
        self.follow(&playing);

        let p = &self.params;
        let chosen = p.room.read().clone();
        let room = match &playing.room {
            _ if chosen.is_empty() => None,
            Some(room) if !busy => Some(room.file.file.as_str()),
            None if !busy => None,
            _ => Some(chosen.as_str()),
        };
        let room = room.and_then(|room| self.files.iter().position(|file| file == room));
        let shown_busy = if busy {
            self.busy_since.get_or_insert_with(Instant::now).elapsed() > BUSY_AFTER
        } else {
            self.busy_since = None;
            false
        };
        let place = |azimuth: &FloatParam, height: &FloatParam| Place {
            azimuth_deg: azimuth.value(),
            height_deg: height.value(),
        };
        let some = |text: &str| (!text.is_empty()).then(|| text.to_owned());
        let notices: Vec<&str> = [&playing.problem, &self.message]
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect();
        Model {
            left: place(&p.speaker_azimuth_left, &p.speaker_elevation_left),
            right: place(&p.speaker_azimuth_right, &p.speaker_elevation_right),
            level_db: util::gain_to_db(p.output_gain.value()),
            headphones_only: p.master_bypass.value(),
            rooms: self.rooms.clone(),
            room,
            room_missing: room.is_none() && !chosen.is_empty(),
            response: self.response.clone(),
            correction: Correction {
                on: p.eq_enable.value(),
                name: some(&p.correction_name.read()),
                bands: std::array::from_fn(|i| {
                    let band = p.eq_bands[i].setting();
                    Band {
                        on: band.enabled,
                        kind: BandKind::ALL[band.filter_type.to_index()],
                        frequency_hz: band.frequency,
                        gain_db: band.gain,
                        q: band.q,
                    }
                }),
            },
            ear_file: some(&file_name(&p.sofa_file_path.read())),
            ear_file_failed: playing.failed(&p.sofa_file_path.read()),
            busy: shown_busy,
            notice: some(&notices.join("\n")),
            peaks: self.shared.take_peaks(),
            output_guard: headstage_ui::OutputGuard {
                max_true_peak: self.shared.max_true_peak(),
                limiting: self.shared.hot_active(),
                clipped: self.shared.clip_latched(),
            },
            look: look_named(&p.look.read()),
            app: None,
        }
    }

    /// Whether something else will play soon. If the audio thread does not ask for it because the
    /// host does not play, this does.
    fn is_busy(&mut self, playing: &Playing) -> bool {
        // Nothing was loaded yet: the host has not started the plugin.
        if self.shared.busy() || playing.status.is_empty() {
            self.late_since = None;
            return true;
        }
        if playing.is_for(self.params.chosen(), self.params.angles()) {
            self.late_since = None;
            return false;
        }
        if self.late_since.get_or_insert_with(Instant::now).elapsed() > LATE_AFTER {
            self.late_since = None;
            load_chosen(&self.params, &self.shared);
        }
        true
    }

    /// Copies responses and room facts only when they changed.
    fn follow(&mut self, playing: &Arc<Playing>) {
        let found = self.shared.rooms();
        let same = |old: &Arc<Playing>| Arc::ptr_eq(old, playing);
        let same_sound = self.playing.as_ref().is_some_and(same);
        if same_sound && Arc::ptr_eq(&found, &self.found) {
            return;
        }
        if !same_sound {
            let irs = &playing.irs;
            self.response = (!playing.passes_through()).then(|| {
                Arc::new(Response {
                    sample_rate: playing.sample_rate,
                    paths: [&irs.ll, &irs.lr, &irs.rl, &irs.rr].map(Vec::clone),
                })
            });
        }
        let mut all: Vec<&RoomFile> = found.iter().collect();
        // Its file may have gone since it was loaded.
        if let Some(room) = playing.room.as_ref().map(|room| &room.file) {
            if all.iter().all(|other| other.file != room.file) {
                all.push(room);
            }
        }
        self.files = all.iter().map(|room| room.file.clone()).collect();
        self.rooms = all.into_iter().map(room_facts).collect();
        self.playing = Some(playing.clone());
        self.found = found;
    }

    fn act(&mut self, action: Action, setter: &ParamSetter) {
        if !matches!(action, Action::End(_)) {
            self.message = None;
        }
        match action {
            Action::ChooseRoom(room) => {
                let file = room.and_then(|i| self.files.get(i));
                let file = file.map_or("", String::as_str);
                choose_room(&self.params, &self.shared, file);
                note_choice(&self.params, setter);
            }
            Action::ChooseLook(look) => {
                let name = LOOKS.iter().find(|other| other.0 == look);
                *self.params.look.write() = name.map_or("", |look| look.1).to_owned();
                note_choice(&self.params, setter);
            }
            Action::ChooseView(view) => {
                *self.params.view.write() = view.name().to_owned();
                note_choice(&self.params, setter);
            }
            // The host chooses the output.
            Action::ChooseOutput(_)
            | Action::OnlyWith(_)
            | Action::OffForSteam(_)
            | Action::Quit => {}
            Action::OpenEarFile => self.open_dialog(Pick::EarFile),
            Action::ImportCorrection => self.open_dialog(Pick::Correction),
            Action::Begin(control) => change(&self.params, setter, control, Step::Begin),
            Action::End(control) => change(&self.params, setter, control, Step::End),
            Action::Set(control, value) => {
                change(&self.params, setter, control, Step::Set(value));
                if is_band(control) {
                    // It is no longer the curve that was imported.
                    self.params.correction_name.write().clear();
                }
            }
        }
    }

    fn open_dialog(&mut self, pick: Pick) {
        let ear_file = self.params.sofa_file_path.read().clone();
        let dialog = match pick {
            Pick::EarFile => FileDialog::new()
                .title("Choose an ear file")
                .add_file_filter_extensions("SOFA files", vec!["sofa"])
                .default_file_filter("SOFA files"),
            Pick::Correction => FileDialog::new()
                .title("Import a correction curve")
                .add_file_filter_extensions("CSV files", vec!["csv"])
                .default_file_filter("CSV files"),
        };
        // The path and the removable drives stay. The rest lists every mount of every disk.
        let dialog = dialog
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show_devices(false);
        let mut dialog = match Path::new(&ear_file).parent() {
            Some(folder) if folder.is_dir() => dialog.initial_directory(folder.into()),
            _ => dialog,
        };
        dialog.pick_file();
        self.dialog = Some((pick, dialog));
    }

    fn ask_for_file(&mut self, ctx: &Context, setter: &ParamSetter) {
        let Some((pick, mut dialog)) = self.dialog.take() else {
            return;
        };
        dialog.update(ctx);
        // The window behind it must not close its own sheet too.
        ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        if let Some(path) = dialog.take_picked() {
            self.use_file(pick, &path, setter);
        } else if matches!(dialog.state(), DialogState::Open) {
            self.dialog = Some((pick, dialog));
        }
    }

    fn use_file(&mut self, pick: Pick, path: &Path, setter: &ParamSetter) {
        match pick {
            Pick::EarFile => {
                let path = path.to_string_lossy().into_owned();
                choose_ear_file(&self.params, &self.shared, path);
                note_choice(&self.params, setter);
            }
            Pick::Correction => {
                self.message = import_correction(&self.params, setter, path).err();
            }
        }
    }

    /// Follows the size in the project, and lets the user drag the corner.
    fn resize(&mut self, ctx: &Context, setter: &ParamSetter) {
        let corner = ctx.screen_rect().max;
        let area = egui::Area::new("resize corner".into())
            .order(egui::Order::Foreground)
            .fixed_pos(corner - vec2(GRIP, GRIP))
            .constrain(false);
        let r = area.show(ctx, |ui| {
            let (rect, r) = ui.allocate_exact_size(vec2(GRIP, GRIP), egui::Sense::drag());
            let lit = r.hovered() || r.dragged();
            let color = ui
                .visuals()
                .text_color()
                .gamma_multiply(if lit { 0.9 } else { 0.4 });
            for step in [5.0, 9.0, 13.0] {
                let edge = rect.max - vec2(3.0, 3.0);
                let line = [pos2(edge.x - step, edge.y), pos2(edge.x, edge.y - step)];
                ui.painter().line_segment(line, (1.0, color));
            }
            r.on_hover_cursor(egui::CursorIcon::ResizeNwSe)
        });
        if let Some(at) = r.inner.interact_pointer_pos() {
            if r.inner.drag_started() {
                self.grip = corner - at;
            }
            if r.inner.dragged() {
                let to = at + self.grip;
                // Casting stops at zero.
                self.ask_for_size((to.x.round() as u32, to.y.round() as u32), setter);
            }
        }
        let wanted = wanted_size(&self.params);
        if wanted != self.size {
            self.size = wanted;
            let size = vec2(wanted.0 as f32, wanted.1 as f32);
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
        }
    }

    fn ask_for_size(&self, size: (u32, u32), setter: &ParamSetter) {
        let size = allowed_size(size);
        if size == self.size {
            return;
        }
        // The host reads the new size from the editor before it agrees.
        let old = std::mem::replace(&mut self.params.window_size.write().size, size);
        if !setter.raw_context.request_resize() {
            self.params.window_size.write().size = old;
        }
    }
}

fn wanted_size(params: &OpenHeadstageParams) -> (u32, u32) {
    allowed_size(params.window_size.read().size)
}

fn file_name(path: &str) -> String {
    let name = Path::new(path).file_name();
    name.map_or(path.to_owned(), |name| name.to_string_lossy().into())
}

fn room_facts(room: &RoomFile) -> Room {
    let info = &room.info;
    Room {
        name: room.name().to_owned(),
        credit: info.credit.clone(),
        width_m: info.width_m,
        depth_m: info.depth_m,
        height_m: info.height_m,
        ear_height_m: info.ear_height_m,
        speaker_angle_deg: info.speaker_angle_deg,
        // Room files do not say it.
        speaker_height_deg: None,
        speaker_distance_m: info.speaker_distance_m,
        rough_size: info.is_approximate("width_m") || info.is_approximate("depth_m"),
        rough_angle: info.is_approximate("speaker_angle_deg"),
        note: info.notes.clone(),
    }
}

#[derive(Clone, Copy)]
enum Step {
    Begin,
    Set(f32),
    End,
}

fn is_band(control: Control) -> bool {
    use Control::*;
    match control {
        BandOn(_) | BandKind(_) | BandFrequency(_) | BandGain(_) | BandQ(_) => true,
        Angle | Height | Level | Volume | HeadphonesOnly | Correction => false,
    }
}

/// Passes one step of a change on to the host, for every parameter that the control moves.
fn change(params: &OpenHeadstageParams, setter: &ParamSetter, control: Control, step: Step) {
    fn one<P: Param>(setter: &ParamSetter, param: &P, step: Step, plain: impl Fn(f32) -> P::Plain) {
        match step {
            Step::Begin => setter.begin_set_parameter(param),
            Step::Set(value) => setter.set_parameter(param, plain(value)),
            Step::End => setter.end_set_parameter(param),
        }
    }
    let same = |value: f32| value;
    let on = |value: f32| value >= 0.5;
    let band = |i: u8| &params.eq_bands[usize::from(i)];
    match control {
        Control::Angle => {
            one(setter, &params.speaker_azimuth_left, step, |v| -v);
            one(setter, &params.speaker_azimuth_right, step, same);
        }
        Control::Height => {
            one(setter, &params.speaker_elevation_left, step, same);
            one(setter, &params.speaker_elevation_right, step, same);
        }
        Control::Level => one(setter, &params.output_gain, step, util::db_to_gain),
        // Only the desktop app has it.
        Control::Volume => {}
        Control::HeadphonesOnly => one(setter, &params.master_bypass, step, on),
        Control::Correction => one(setter, &params.eq_enable, step, on),
        Control::BandOn(i) => one(setter, &band(i).enabled, step, on),
        Control::BandKind(i) => one(setter, &band(i).filter_type, step, |v| {
            Enum::from_index(BandKind::from_value(v) as usize)
        }),
        Control::BandFrequency(i) => one(setter, &band(i).frequency, step, same),
        Control::BandGain(i) => one(setter, &band(i).gain, step, same),
        Control::BandQ(i) => one(setter, &band(i).q, step, same),
    }
}

fn set<P: Param>(setter: &ParamSetter, param: &P, value: P::Plain) {
    setter.begin_set_parameter(param);
    setter.set_parameter(param, value);
    setter.end_set_parameter(param);
}

fn plugin_preset_path() -> Option<std::path::PathBuf> {
    let dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(dirs::config_dir)?;
    Some(dir.join("open-headstage/plugin-preset.json"))
}

fn save_plugin_preset(params: &OpenHeadstageParams) {
    let Some(path) = plugin_preset_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let payload = serde_json::json!({
        "room": *params.room.read(),
        "sofa_file_path": *params.sofa_file_path.read(),
        "correction_name": *params.correction_name.read(),
        "look": *params.look.read(),
        "output_gain": params.output_gain.unmodulated_plain_value(),
        "master_bypass": params.master_bypass.unmodulated_plain_value(),
        "eq_enable": params.eq_enable.unmodulated_plain_value(),
        "safe_offline_bypass": params.safe_offline_bypass.unmodulated_plain_value(),
        "workflow": to_ui_workflow(params.workflow.unmodulated_plain_value()) as u8,
        "az_l": params.speaker_azimuth_left.unmodulated_plain_value(),
        "el_l": params.speaker_elevation_left.unmodulated_plain_value(),
        "az_r": params.speaker_azimuth_right.unmodulated_plain_value(),
        "el_r": params.speaker_elevation_right.unmodulated_plain_value(),
    });
    if let Ok(txt) = serde_json::to_string_pretty(&payload) {
        let _ = std::fs::write(path, txt);
    }
}

fn load_plugin_preset(params: &OpenHeadstageParams, setter: &ParamSetter) -> bool {
    let Some(path) = plugin_preset_path() else {
        return false;
    };
    let Ok(txt) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) else {
        return false;
    };
    if let Some(r) = v["room"].as_str() {
        *params.room.write() = r.to_owned();
    }
    if let Some(s) = v["sofa_file_path"].as_str() {
        *params.sofa_file_path.write() = s.to_owned();
    }
    if let Some(c) = v["correction_name"].as_str() {
        *params.correction_name.write() = c.to_owned();
    }
    if let Some(l) = v["look"].as_str() {
        *params.look.write() = l.to_owned();
    }
    if let Some(g) = v["output_gain"].as_f64() {
        set(setter, &params.output_gain, g as f32);
    }
    if let Some(b) = v["master_bypass"].as_bool() {
        set(setter, &params.master_bypass, b);
    }
    if let Some(e) = v["eq_enable"].as_bool() {
        set(setter, &params.eq_enable, e);
    }
    if let Some(sb) = v["safe_offline_bypass"].as_bool() {
        set(setter, &params.safe_offline_bypass, sb);
    }
    if let Some(wf) = v["workflow"].as_u64() {
        let ui_wf = Workflow::ALL.get(wf as usize).copied().unwrap_or(Workflow::MixingFull);
        set(setter, &params.workflow, from_ui_workflow(ui_wf));
    }
    if let Some(x) = v["az_l"].as_f64() {
        set(setter, &params.speaker_azimuth_left, x as f32);
    }
    if let Some(x) = v["el_l"].as_f64() {
        set(setter, &params.speaker_elevation_left, x as f32);
    }
    if let Some(x) = v["az_r"].as_f64() {
        set(setter, &params.speaker_azimuth_right, x as f32);
    }
    if let Some(x) = v["el_r"].as_f64() {
        set(setter, &params.speaker_elevation_right, x as f32);
    }
    true
}

/// Tells the host that the project has changed, after a choice that is not a parameter. Without
/// it, a host closes the project without asking to save it.
fn note_choice(params: &OpenHeadstageParams, setter: &ParamSetter) {
    set(setter, &params.window_choice, !params.window_choice.value());
}

/// Puts a curve into the bands and switches the correction on. Changes nothing if the file is
/// not usable. The error is for the user.
fn import_correction(
    params: &OpenHeadstageParams,
    setter: &ParamSetter,
    path: &Path,
) -> Result<(), String> {
    let file = file_name(&path.to_string_lossy());
    let read = parse_autoeq_csv(path).map_err(|e| format!("Could not import {file}: {e}"))?;
    if read.is_empty() {
        return Err(format!("Could not import {file}: it holds no filters."));
    }
    let count = read.len();
    let mut read = read.into_iter();
    for band in &params.eq_bands {
        // A band that the file does not name is off.
        let new = read.next().unwrap_or_default().sanitized();
        set(setter, &band.enabled, new.enabled);
        set(setter, &band.filter_type, new.filter_type);
        set(setter, &band.frequency, new.frequency);
        set(setter, &band.q, new.q);
        set(setter, &band.gain, new.gain);
    }
    set(setter, &params.eq_enable, true);
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    *params.correction_name.write() = name.into_owned();
    note_choice(params, setter);
    if count > NUM_EQ_BANDS {
        return Err(format!(
            "{file} has {count} filters. Only the first {NUM_EQ_BANDS} are used."
        ));
    }
    Ok(())
}

/// nih-plug's egui editor, with a size that is kept in the project and an orderly close.
struct HeadstageEditor {
    inner: Box<dyn Editor>,
    egui_state: Arc<EguiState>,
    gui: Arc<Mutex<Gui>>,
    params: Arc<OpenHeadstageParams>,
}

pub fn editor(params: Arc<OpenHeadstageParams>, shared: Arc<Shared>) -> Option<Box<dyn Editor>> {
    let (width, height) = wanted_size(&params);
    let egui_state = EguiState::from_size(width, height);
    let gui = Arc::new(Mutex::new(Gui::new(params.clone(), shared)));
    let inner = create_egui_editor(
        egui_state.clone(),
        gui.clone(),
        |ctx, gui| gui.lock().opened(ctx),
        |ctx, setter, gui| gui.lock().frame(ctx, setter),
    )?;
    Some(Box::new(HeadstageEditor {
        inner,
        egui_state,
        gui,
        params,
    }))
}

impl Editor for HeadstageEditor {
    fn spawn(
        &self,
        parent: ParentWindowHandle,
        context: Arc<dyn GuiContext>,
    ) -> Box<dyn Any + Send> {
        let (width, height) = self.size();
        if let Some(size) = Arc::into_inner(EguiState::from_size(width, height)) {
            nih_plug::params::persist::PersistentField::set(&self.egui_state, size);
        }
        let users = Arc::strong_count(&context);
        // baseview panics without a usable OpenGL, which would end the host.
        let open = AssertUnwindSafe(|| self.inner.spawn(parent, context.clone()));
        let inner = catch_unwind(open).ok();
        if inner.is_none() {
            nih_error!(
                "The window cannot be opened: OpenGL is missing or too old. The sound goes on."
            );
        }
        Box::new(OpenWindow {
            inner,
            gui: self.gui.clone(),
            params: self.params.clone(),
            context,
            users,
        })
    }

    fn size(&self) -> (u32, u32) {
        wanted_size(&self.params)
    }

    fn set_scale_factor(&self, factor: f32) -> bool {
        self.inner.set_scale_factor(factor)
    }

    // The window reads every value again in every frame.
    fn param_value_changed(&self, _id: &str, _normalized_value: f32) {}
    fn param_modulation_changed(&self, _id: &str, _modulation_offset: f32) {}
    fn param_values_changed(&self) {}
}

/// The host closes the window by dropping this.
struct OpenWindow {
    inner: Option<Box<dyn Any + Send>>,
    gui: Arc<Mutex<Gui>>,
    params: Arc<OpenHeadstageParams>,
    context: Arc<dyn GuiContext>,
    /// How many there were of `context` before the window's thread got one.
    users: usize,
}

impl OpenWindow {
    /// Waits until the window's thread is gone or `done`, but not for ever.
    fn wait_until(&self, done: impl Fn() -> bool) {
        let start = Instant::now();
        while Arc::strong_count(&self.context) > self.users
            && !done()
            && start.elapsed() < CLOSE_WAIT
        {
            thread::sleep(Duration::from_millis(1));
        }
    }
}

impl Drop for OpenWindow {
    fn drop(&mut self) {
        // The studio can only be freed while there still are frames.
        if self.inner.is_some() {
            if let Some(mut gui) = self.gui.try_lock_for(CLOSE_WAIT) {
                gui.window.close();
            }
            self.wait_until(|| self.gui.try_lock().is_some_and(|gui| gui.window.is_free()));
        }
        // This only asks the thread to end. Until it did, it could still begin a change, and a
        // window that opens at once would share its state with the old one.
        self.inner = None;
        self.wait_until(|| false);
        if let Some(mut gui) = self.gui.try_lock_for(CLOSE_WAIT) {
            gui.dialog = None;
            let setter = ParamSetter::new(self.context.as_ref());
            for action in gui.window.finish() {
                gui.act(action, &setter);
            }
        }
        // A host keeps the settings in its project instead.
        if self.context.plugin_api() == PluginApi::Standalone {
            crate::save_standalone_config(&self.params);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::parametric_eq::FilterType;
    use crate::{StandaloneConfig, WindowSize};
    use headstage_ui::DEFAULT_SIZE;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// Writes down what it is told, with the plain value.
    #[derive(Default)]
    struct Host {
        said: Mutex<Vec<(&'static str, ParamPtr, f32)>>,
        refuses: AtomicBool,
    }

    impl Host {
        /// The last value of a parameter, if it was set.
        fn value(&self, param: &impl Param) -> Option<f32> {
            let said = self.said.lock();
            let mut sets = said.iter().filter(|step| step.0 == "set");
            sets.rfind(|step| step.1 == param.as_ptr())
                .map(|step| step.2)
        }
    }

    unsafe impl Send for Host {}
    unsafe impl Sync for Host {}

    impl GuiContext for Host {
        fn plugin_api(&self) -> PluginApi {
            PluginApi::Clap
        }
        fn request_resize(&self) -> bool {
            !self.refuses.load(Ordering::Relaxed)
        }
        unsafe fn raw_begin_set_parameter(&self, param: ParamPtr) {
            self.said.lock().push(("begin", param, 0.0));
        }
        unsafe fn raw_set_parameter_normalized(&self, param: ParamPtr, value: f32) {
            let plain = unsafe { param.preview_plain(value) };
            self.said.lock().push(("set", param, plain));
        }
        unsafe fn raw_end_set_parameter(&self, param: ParamPtr) {
            self.said.lock().push(("end", param, 0.0));
        }
        fn get_state(&self) -> nih_plug::wrapper::state::PluginState {
            unimplemented!()
        }
        fn set_state(&self, _state: nih_plug::wrapper::state::PluginState) {
            unimplemented!()
        }
    }

    fn gui() -> Gui {
        gui_of(StandaloneConfig::default())
    }

    fn gui_of(config: StandaloneConfig) -> Gui {
        let params = Arc::new(OpenHeadstageParams::new(config));
        let spatial = crate::spatial::Spatial::new(params.angles());
        Gui::new(params, spatial.shared().clone())
    }

    /// Every parameter gets one begin, then sets, then one end.
    fn assert_whole(host: &Host) {
        let said = host.said.lock();
        for (_, param, _) in said.iter() {
            let steps = said.iter().filter(|other| other.1 == *param);
            let steps: Vec<_> = steps.map(|step| step.0).collect();
            assert_eq!(steps.first(), Some(&"begin"));
            assert_eq!(steps.last(), Some(&"end"));
            assert!(steps[1..steps.len() - 1].iter().all(|step| *step == "set"));
        }
    }

    #[test]
    fn every_control_reaches_its_parameters() {
        let mut gui = gui();
        let host = Host::default();
        let setter = ParamSetter::new(&host);
        let controls = [
            (Control::Angle, 42.0),
            (Control::Height, -7.0),
            (Control::Level, -12.0),
            (Control::HeadphonesOnly, 1.0),
            (Control::Correction, 1.0),
            (Control::BandOn(3), 1.0),
            (Control::BandKind(3), 6.0),
            (Control::BandFrequency(3), 200.0),
            (Control::BandGain(3), -3.0),
            (Control::BandQ(3), 2.0),
        ];
        *gui.params.correction_name.write() = "imported".to_owned();
        for (control, value) in controls {
            for action in [
                Action::Begin(control),
                Action::Set(control, value),
                Action::End(control),
            ] {
                gui.act(action, &setter);
            }
        }
        assert_whole(&host);
        assert_eq!(host.said.lock().len(), 3 * 12);
        assert!(gui.params.correction_name.read().is_empty());

        let p = &gui.params;
        let band = &p.eq_bands[3];
        let notch = FilterType::Notch.to_index() as f32;
        for (got, wanted) in [
            (host.value(&p.speaker_azimuth_left), -42.0),
            (host.value(&p.speaker_azimuth_right), 42.0),
            (host.value(&p.speaker_elevation_left), -7.0),
            (host.value(&p.speaker_elevation_right), -7.0),
            (host.value(&p.output_gain), util::db_to_gain(-12.0)),
            (host.value(&p.master_bypass), 1.0),
            (host.value(&p.eq_enable), 1.0),
            (host.value(&band.enabled), 1.0),
            (host.value(&band.filter_type), notch),
            (host.value(&band.frequency), 200.0),
            (host.value(&band.gain), -3.0),
            (host.value(&band.q), 2.0),
        ] {
            assert!((got.unwrap() - wanted).abs() < 1e-2, "{got:?} {wanted}");
        }
    }

    #[test]
    fn the_kinds_of_band_mean_the_same_on_both_sides() {
        assert_eq!(BandKind::ALL.len(), FilterType::variants().len());
        for (i, kind) in BandKind::ALL.into_iter().enumerate() {
            let name = format!("{:?}", FilterType::from_index(i));
            assert_eq!(format!("{kind:?}"), name);
        }
    }

    /// Waits until the window shows what is chosen, without an audio thread.
    fn settled(gui: &mut Gui) -> Model {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let playing = gui.shared.playing();
            if !gui.is_busy(&playing) {
                return gui.model();
            }
            assert!(Instant::now() < end, "still busy");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_choice_shows_even_if_the_host_does_not_play() {
        let params = Arc::new(OpenHeadstageParams::new(StandaloneConfig::default()));
        let mut spatial = crate::spatial::Spatial::new(params.angles());
        let mut gui = Gui::new(params.clone(), spatial.shared().clone());
        assert!(gui.is_busy(&spatial.shared().playing()), "not started");
        spatial.initialize(params.chosen(), params.angles(), 44_100.0);
        assert!(settled(&mut gui).response.is_none());

        *params.sofa_file_path.write() = "data/hrtf/subject_003.sofa".to_owned();
        let model = settled(&mut gui);
        assert!(model.response.is_some());
        let again = settled(&mut gui);
        assert_eq!(again.response, model.response, "copied again");

        *params.sofa_file_path.write() = "gone.sofa".to_owned();
        let notice = settled(&mut gui).notice.unwrap();
        assert!(notice.starts_with("Could not load gone.sofa"), "{notice}");
        assert!(notice.contains("the file is not there"), "{notice}");
        let model = settled(&mut gui);
        assert!(model.ear_file_failed && !model.room_missing);

        // The project names a room that is gone.
        *params.room.write() = "gone.wav".to_owned();
        let model = settled(&mut gui);
        assert!(model.room_missing && model.room.is_none());
        let host = Host::default();
        gui.act(Action::ChooseRoom(None), &ParamSetter::new(&host));
        assert!(params.room.read().is_empty());
        let model = settled(&mut gui);
        assert!(!model.room_missing);
        assert!(!model.notice.unwrap().contains("gone.wav"));
    }

    #[test]
    fn the_window_shows_the_parameters() {
        let mut config = StandaloneConfig {
            sofa_file_path: "folder/ears.sofa".to_owned(),
            master_bypass: true,
            output_gain: util::db_to_gain(-6.0),
            speaker_azimuth_left: -50.0,
            speaker_elevation_right: 5.0,
            look: "Paper".to_owned(),
            ..Default::default()
        };
        config.eq_bands[9].frequency = 5000.0;
        let model = gui_of(config).model();
        assert_eq!(model.ear_file.as_deref(), Some("ears.sofa"));
        assert!(model.headphones_only && model.response.is_none());
        assert!((model.level_db + 6.0).abs() < 1e-3);
        assert_eq!(model.left.azimuth_deg, -50.0);
        assert_eq!(model.right.height_deg, 5.0);
        assert_eq!(model.look, Look::Paper);
        assert_eq!(model.correction.bands[9].frequency_hz, 5000.0);
        assert_eq!((model.room, model.notice), (None, None));
    }

    #[test]
    fn view_and_look_are_remembered_by_name() {
        let mut gui = gui();
        let host = Host::default();
        let setter = ParamSetter::new(&host);
        for view in View::ALL {
            gui.act(Action::ChooseView(view), &setter);
            assert_eq!(view_named(&gui.params.view.read()), view);
        }
        for (look, _) in LOOKS {
            gui.act(Action::ChooseLook(look), &setter);
            assert_eq!(gui.model().look, look);
        }
        assert_eq!(view_named("from a newer version"), View::Seat);
        assert_eq!(look_named(""), Look::Graphite);
    }

    /// REAPER asks to save a project only after a parameter changed.
    #[test]
    fn every_choice_that_the_project_keeps_is_told_to_the_host() {
        let mut gui = gui();
        let host = Host::default();
        let setter = ParamSetter::new(&host);
        let told = |what: &str| {
            assert_whole(&host);
            let said = std::mem::take(&mut *host.said.lock());
            let steps: Vec<_> = said.iter().map(|step| step.0).collect();
            assert_eq!(steps, ["begin", "set", "end"], "{what}");
        };
        for action in [
            Action::ChooseRoom(None),
            Action::ChooseLook(Look::Paper),
            Action::ChooseView(View::Plan),
        ] {
            gui.act(action, &setter);
            told(&format!("{action:?}"));
        }
        gui.use_file(Pick::EarFile, Path::new("gone.sofa"), &setter);
        told("ear file");

        // The same curve under another name.
        let folder = std::env::temp_dir().join(format!("headstage-choice-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let curve = folder.join("Curve.csv");
        std::fs::write(&curve, "Filter-Type,Fc,Q,Gain\nPK,1000,1,3\n").unwrap();
        gui.use_file(Pick::Correction, &curve, &setter);
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(host.value(&gui.params.window_choice), Some(1.0));
        host.said.lock().clear();

        // Showing the window is not a choice.
        gui.model();
        gui.act(Action::OpenEarFile, &setter);
        assert!(host.said.lock().is_empty());
    }

    /// An editor whose window cannot be made, as without OpenGL.
    struct NoWindow;

    impl Editor for NoWindow {
        fn spawn(&self, _: ParentWindowHandle, _: Arc<dyn GuiContext>) -> Box<dyn Any + Send> {
            panic!("no OpenGL, on purpose")
        }
        fn size(&self) -> (u32, u32) {
            (900, 560)
        }
        fn set_scale_factor(&self, _: f32) -> bool {
            false
        }
        fn param_value_changed(&self, _: &str, _: f32) {}
        fn param_modulation_changed(&self, _: &str, _: f32) {}
        fn param_values_changed(&self) {}
    }

    #[test]
    fn a_window_that_cannot_open_does_not_end_the_host() {
        let gui = gui();
        let editor = HeadstageEditor {
            inner: Box::new(NoWindow),
            egui_state: EguiState::from_size(900, 560),
            params: gui.params.clone(),
            gui: Arc::new(Mutex::new(gui)),
        };
        let context: Arc<dyn GuiContext> = Arc::new(Host::default());
        for _ in 0..2 {
            let window = editor.spawn(ParentWindowHandle::X11Window(0), context.clone());
            let start = Instant::now();
            drop(window);
            assert!(start.elapsed() < CLOSE_WAIT / 2, "waits for nothing");
        }
        assert_eq!(Arc::strong_count(&context), 1);
    }

    /// The curve that the window draws against the filters that `process` runs.
    #[test]
    fn the_drawn_curve_is_what_every_kind_of_band_does() {
        use crate::dsp::parametric_eq::{BandConfig, coefficients};
        use std::f64::consts::TAU;
        for (i, kind) in BandKind::ALL.into_iter().enumerate() {
            for rate in [44_100.0f32, 48_000.0, 192_000.0] {
                for (center, q, gain) in
                    [(100.0, 0.4, 6.0), (2500.0, 1.3, -9.0), (9000.0, 8.0, 3.0)]
                {
                    let config = BandConfig {
                        filter_type: FilterType::from_index(i),
                        center_freq: center,
                        q,
                        gain_db: gain,
                        enabled: true,
                    };
                    let c = coefficients(&config, rate).unwrap();
                    let mut drawn = Correction::default();
                    drawn.bands[4] = Band {
                        on: true,
                        kind,
                        frequency_hz: center,
                        gain_db: gain,
                        q,
                    };
                    for f in [30.0, 100.0, 700.0, 2500.0, 4000.0, 9000.0, 15_000.0] {
                        let w = TAU * f / f64::from(rate);
                        let size = |a: f64, b: f64, c: f64| {
                            let re = a + b * w.cos() + c * (2.0 * w).cos();
                            re.hypot(b * w.sin() + c * (2.0 * w).sin())
                        };
                        let played =
                            20.0 * (size(c.b0, c.b1, c.b2) / size(1.0, c.a1, c.a2)).log10();
                        let shown = drawn.gain_db(f, f64::from(rate));
                        // At the bottom of a notch both are nothing.
                        let same = (shown - played).abs() < 0.01 || shown.max(played) < -100.0;
                        assert!(
                            same,
                            "{kind:?} {center} Hz, Q {q}, at {f} Hz: {shown} {played}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn sizes_are_kept_in_range_and_only_if_the_host_agrees() {
        let default = WindowSize::default().size;
        assert_eq!([default.0 as f32, default.1 as f32], DEFAULT_SIZE);
        assert_eq!(allowed_size((1380, 805)), (1380, 805));
        assert_eq!(allowed_size((0, 9999)), (900, 1050));

        let mut gui = gui();
        gui.size = default;
        let host = Host::default();
        let setter = ParamSetter::new(&host);
        host.refuses.store(true, Ordering::Relaxed);
        gui.ask_for_size((1300, 800), &setter);
        assert_eq!(wanted_size(&gui.params), default);
        host.refuses.store(false, Ordering::Relaxed);
        gui.ask_for_size((1300, 100), &setter);
        assert_eq!(wanted_size(&gui.params), (1300, 560));
    }

    #[test]
    fn a_curve_is_imported_whole_or_not_at_all() {
        let mut gui = gui();
        let host = Host::default();
        let setter = ParamSetter::new(&host);
        let folder = std::env::temp_dir().join(format!("headstage-window-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let write = |name: &str, rows: &str| {
            let path = folder.join(name);
            std::fs::write(&path, format!("Filter-Type,Fc,Q,Gain\n{rows}")).unwrap();
            path
        };

        let bad = write("Bad.csv", "PK,100,1,3\nXX,100,1,3\n");
        assert!(import_correction(&gui.params, &setter, &bad).is_err());
        let empty = write("Empty.csv", "");
        assert!(import_correction(&gui.params, &setter, &empty).is_err());
        assert!(host.said.lock().is_empty());

        let long = write("Long.csv", &"PK,100,1,3\n".repeat(12));
        let said = import_correction(&gui.params, &setter, &long).unwrap_err();
        assert!(said.contains("12 filters"), "{said}");
        host.said.lock().clear();

        let good = write("Good.csv", "LS,105,0.7,-6.5\nPK,3000,2,4\n");
        import_correction(&gui.params, &setter, &good).unwrap();
        assert_whole(&host);
        assert_eq!(gui.model().correction.name.as_deref(), Some("Good"));
        assert_eq!(host.value(&gui.params.eq_enable), Some(1.0));
        let bands = &gui.params.eq_bands;
        assert_eq!(host.value(&bands[0].filter_type), Some(1.0));
        assert!((host.value(&bands[1].frequency).unwrap() - 3000.0).abs() < 0.1);
        let on = |band: &crate::EqBandParams| host.value(&band.enabled) == Some(1.0);
        assert_eq!(bands.iter().filter(|band| on(band)).count(), 2);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
