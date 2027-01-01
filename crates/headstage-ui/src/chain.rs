//! Sound-chain controls for `headstage-live`: custom speaker transient responses (`.irs`/`.wav`),
//! SADIE II ear exchange & blind A/B ear-fit test, live computed adjustable studio, tone + IEM
//! pinna contour, head tracking, and input capture source selection.

use crate::theme::{BODY, SMALL, bold, text};
use crate::widgets::{Kit, TARGET, number};
use egui::{Align2, CursorIcon, Rect, ScrollArea, Sense, Stroke, StrokeKind, UiBuilder, pos2, vec2};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct Chain {
    /// Custom `.irs` / `.wav` transient response file names in the local transients directory.
    pub transients: Arc<[String]>,
    pub transient: Option<usize>,
    pub transient_on: bool,
    /// `0.0..=1.0`.
    pub transient_mix: f32,
    pub transients_folder: String,

    /// Ear profiles: index `0` is `"Recorded"`, `1..` are SADIE II human ears (`"Ears 1"`..).
    pub ears: Arc<[String]>,
    pub ear: usize,
    pub ear_supported: bool,
    pub blind_active: bool,
    pub blind_b: bool,
    pub blind_summary: Option<String>,
    pub ear_credit: Arc<str>,

    /// Live computed adjustable studio (`headstage-room` + `SadieComputedEars`).
    pub computed_on: bool,
    pub width_m: f32,
    pub depth_m: f32,
    pub distance_m: f32,
    pub angle_deg: f32,
    pub decay_s: f32,
    pub liveliness: f32,

    /// Tone & IEM pinna layer.
    pub bass_db: f32,
    pub treble_db: f32,
    pub in_ear_pinna: bool,

    /// Head tracking (OpenTrack UDP 127.0.0.1:4242 or USB tracker).
    pub head_tracking_on: bool,
    pub head_live: bool,
    pub head_turn_deg: f32,

    /// Optional loopback/input source picker (used on macOS CoreAudio / Windows WASAPI).
    pub inputs: Arc<[String]>,
    pub input: Option<usize>,

    /// Hearing-safety and Apache-2.0 no-warranty notice.
    pub safety_notice: Arc<str>,
}

impl Default for Chain {
    fn default() -> Self {
        Self {
            transients: Arc::new([]),
            transient: None,
            transient_on: false,
            transient_mix: 1.0,
            transients_folder: String::new(),
            ears: Arc::new(["Recorded".into()]),
            ear: 0,
            ear_supported: true,
            blind_active: false,
            blind_b: false,
            blind_summary: None,
            ear_credit: "".into(),
            computed_on: false,
            width_m: 4.2,
            depth_m: 5.2,
            distance_m: 1.6,
            angle_deg: 30.0,
            decay_s: 0.22,
            liveliness: 1.0,
            bass_db: 0.0,
            treble_db: 0.0,
            in_ear_pinna: false,
            head_tracking_on: false,
            head_live: false,
            head_turn_deg: 0.0,
            inputs: Arc::new([]),
            input: None,
            safety_notice: "".into(),
        }
    }
}

impl Chain {
    pub(crate) fn tidy(&mut self) {
        let fix = |v: &mut f32, lo: f32, hi: f32, home: f32| {
            *v = if v.is_finite() { v.clamp(lo, hi) } else { home };
        };
        fix(&mut self.transient_mix, 0.0, 1.0, 1.0);
        fix(&mut self.width_m, 2.0, 20.0, 4.2);
        fix(&mut self.depth_m, 2.0, 20.0, 5.2);
        fix(&mut self.distance_m, 0.5, 6.0, 1.6);
        fix(&mut self.angle_deg, 15.0, 60.0, 30.0);
        fix(&mut self.decay_s, 0.08, 1.5, 0.22);
        fix(&mut self.liveliness, 0.0, 1.0, 1.0);
        fix(&mut self.bass_db, -9.0, 9.0, 0.0);
        fix(&mut self.treble_db, -9.0, 9.0, 0.0);
        fix(&mut self.head_turn_deg, -180.0, 180.0, 0.0);
        if self.transient.is_some_and(|i| i >= self.transients.len()) {
            self.transient = None;
        }
        if self.ear >= self.ears.len() {
            self.ear = 0;
        }
    }

    /// Short status word for the right-hand row (`"Chain"`).
    pub fn state(&self) -> String {
        let mut active = Vec::new();
        if self.transient_on && self.transient.is_some() {
            active.push("IRS");
        }
        if self.computed_on {
            active.push("Studio");
        }
        if self.ear > 0 && (self.ear_supported || self.computed_on) {
            active.push("Ears");
        }
        if self.bass_db.abs() >= 0.1 || self.treble_db.abs() >= 0.1 || self.in_ear_pinna {
            active.push("Tone");
        }
        if self.head_tracking_on {
            active.push("Head");
        }
        if active.is_empty() {
            "Standard".into()
        } else {
            active.join(" + ")
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ChainAction {
    ChooseTransient(Option<usize>),
    SetTransientOn(bool),
    SetTransientMix(f32),
    ImportTransient,
    ChooseEar(usize),
    StartBlindAb,
    ListenBlind(bool),
    PickBlind(bool),
    CancelBlindAb,
    SetComputedStudio(bool),
    SetRoomWidth(f32),
    SetRoomDepth(f32),
    SetSpeakerDistance(f32),
    SetSpeakerAngle(f32),
    SetRoomDecay(f32),
    SetRoomLiveliness(f32),
    ResetComputedStudio,
    SetBassDb(f32),
    SetTrebleDb(f32),
    SetInEarPinna(bool),
    SetHeadTracking(bool),
    RecenterHead,
    ChooseInput(Option<usize>),
}

impl Kit<'_> {
    pub(crate) fn chain_sheet(&mut self, rect: Rect) -> bool {
        let (inside, done) = self.page(rect, "Sound chain & studio");
        let Some(chain) = self.m.app.as_ref().and_then(|a| a.chain.as_ref()).cloned() else {
            return true;
        };
        let mut child = self.ui.new_child(UiBuilder::new().max_rect(inside));
        let (m, c, hands) = (self.m, self.c, &mut *self.hands);
        ScrollArea::vertical()
            .id_salt("chain_sheet")
            .auto_shrink(false)
            .show(&mut child, |ui| {
                let width = (inside.width() - 16.0).max(240.0);
                ui.spacing_mut().item_spacing.y = 8.0;

                // 1. Custom Speaker Transient Response (.irs / .wav)
                section_heading(ui, &c, "Custom transient response (.irs / .wav)", width);
                let sub = if chain.transients_folder.is_empty() {
                    "Adds a custom speaker or impulse-response stage to the chain (kept local, never uploaded).".to_owned()
                } else {
                    format!(
                        "Local folder: {} (kept private on this device; auto loudness-matched & peak-capped).",
                        chain.transients_folder
                    )
                };
                note_line(ui, m, c, hands, &sub, width);

                let (_, top_row) = ui.allocate_space(vec2(width, TARGET + 4.0));
                {
                    let mut kit = Kit { ui, m, c, hands };
                    let toggle_rect = Rect::from_min_size(top_row.min, vec2((width - 156.0).max(120.0), TARGET + 4.0));
                    if kit.check(
                        toggle_rect,
                        "Enable custom transient response",
                        "Applies the chosen .irs or .wav impulse response in the chain.",
                        chain.transient_on,
                    ) {
                        kit.hands.chain.push(ChainAction::SetTransientOn(!chain.transient_on));
                    }
                    let import_rect = Rect::from_min_size(
                        pos2(top_row.right() - 148.0, top_row.top() + 2.0),
                        vec2(148.0, TARGET),
                    );
                    if kit.button(
                        import_rect,
                        "Add .irs / .wav…",
                        "Copies a 1- or 2-channel .irs or .wav impulse response into your local transients folder.",
                        false,
                    ) {
                        kit.hands.chain.push(ChainAction::ImportTransient);
                    }
                }

                // Mix slider
                if let Some(v) = drag_bar(
                    ui, m, c, hands, width,
                    "Transient mix",
                    &format!("{:.0}%", chain.transient_mix * 100.0),
                    chain.transient_mix,
                    0.0,
                    1.0,
                    1.0,
                    "Blends dry and convolved signal with automatic peak time-alignment.",
                ) {
                    hands.chain.push(ChainAction::SetTransientMix(v));
                }

                // List of available transient responses ("None" + files)
                let total_tr = 1 + chain.transients.len();
                for idx in 0..total_tr {
                    let (_, row_rect) = ui.allocate_space(vec2(width, 32.0));
                    let mut kit = Kit { ui, m, c, hands };
                    let file_idx = idx.checked_sub(1);
                    let (label, state_word, chosen) = match file_idx {
                        None => ("No transient filter", "Bypass stage", chain.transient.is_none()),
                        Some(i) => (
                            chain.transients[i].as_str(),
                            if chain.transient == Some(i) && chain.transient_on { "Active" } else { "Local" },
                            chain.transient == Some(i),
                        ),
                    };
                    if kit.pick(
                        row_rect,
                        ("transient_pick", idx),
                        label,
                        state_word,
                        "Selects this local transient response.",
                        chosen,
                    ) && !chosen
                    {
                        kit.hands.chain.push(ChainAction::ChooseTransient(file_idx));
                    }
                }

                ui.add_space(8.0);

                // 2. Ears & Blind A/B Ear Fit Test (SPEC Stage 5)
                section_heading(ui, &c, "Ears & blind A/B fit test", width);
                let ear_note = if chain.ear_supported || chain.computed_on {
                    "Swaps the dummy head's early outer-ear response for one of 6 measured human ear profiles (SADIE II)."
                } else {
                    "Select a known measured room (WDR, TU Berlin, Spirit, Auditorium 3, Surrey, Hannover) or turn on Computed Studio below to swap ears."
                };
                note_line(ui, m, c, hands, ear_note, width);

                if chain.blind_active {
                    let (_, ab_row) = ui.allocate_space(vec2(width, TARGET + 4.0));
                    let mut kit = Kit { ui, m, c, hands };
                    let w4 = ((width - 24.0) / 4.0).max(60.0);
                    let r_a = Rect::from_min_size(pos2(ab_row.left(), ab_row.top()), vec2(w4, TARGET));
                    let r_b = Rect::from_min_size(pos2(ab_row.left() + w4 + 8.0, ab_row.top()), vec2(w4, TARGET));
                    let r_keep = Rect::from_min_size(pos2(ab_row.left() + 2.0 * (w4 + 8.0), ab_row.top()), vec2(w4, TARGET));
                    let r_stop = Rect::from_min_size(pos2(ab_row.left() + 3.0 * (w4 + 8.0), ab_row.top()), vec2(w4, TARGET));
                    if kit.button(r_a, "Listen A", "Plays hidden ear candidate A.", !chain.blind_b) {
                        kit.hands.chain.push(ChainAction::ListenBlind(false));
                    }
                    if kit.button(r_b, "Listen B", "Plays hidden ear candidate B.", chain.blind_b) {
                        kit.hands.chain.push(ChainAction::ListenBlind(true));
                    }
                    let keep_label = if chain.blind_b { "Keep B" } else { "Keep A" };
                    if kit.button(r_keep, keep_label, "Keeps whichever candidate sounds best in front of you and reveals its name.", false) {
                        kit.hands.chain.push(ChainAction::PickBlind(chain.blind_b));
                    }
                    if kit.button(r_stop, "Stop test", "Leaves the blind comparison.", false) {
                        kit.hands.chain.push(ChainAction::CancelBlindAb);
                    }
                } else {
                    // Compact grid of ear pills (2 columns)
                    let pairs = chain.ears.len().div_ceil(2);
                    for row_i in 0..pairs {
                        let (_, row_rect) = ui.allocate_space(vec2(width, 32.0));
                        let col_w = (width - 8.0) * 0.5;
                        for col in 0..2 {
                            let idx = row_i * 2 + col;
                            if idx >= chain.ears.len() {
                                break;
                            }
                            let cell = Rect::from_min_size(
                                pos2(row_rect.left() + col as f32 * (col_w + 8.0), row_rect.top()),
                                vec2(col_w, 32.0),
                            );
                            let mut kit = Kit { ui, m, c, hands };
                            let chosen = chain.ear == idx;
                            if kit.pick(
                                cell,
                                ("ear_pick", idx),
                                &chain.ears[idx],
                                "",
                                "Applies this ear profile to the direct and early room sound.",
                                chosen,
                            ) && !chosen
                            {
                                kit.hands.chain.push(ChainAction::ChooseEar(idx));
                            }
                        }
                    }
                    if chain.ears.len() > 1 {
                        let (_, btn_row) = ui.allocate_space(vec2(width, TARGET + 2.0));
                        let mut kit = Kit { ui, m, c, hands };
                        let btn = Rect::from_min_size(btn_row.min, vec2(176.0, TARGET));
                        if kit.button(
                            btn,
                            "Start blind A/B test",
                            "Compares your current ear profile against another candidate without showing which is which.",
                            false,
                        ) {
                            kit.hands.chain.push(ChainAction::StartBlindAb);
                        }
                        if let Some(summary) = &chain.blind_summary {
                            kit.write(
                                pos2(btn.right() + 12.0, btn.center().y),
                                Align2::LEFT_CENTER,
                                summary,
                                text(SMALL),
                                c.muted,
                            );
                        }
                    }
                }

                ui.add_space(8.0);

                // 3. Computed Adjustable Studio (SPEC Stage 4)
                section_heading(ui, &c, "Adjustable computed studio", width);
                note_line(
                    ui,
                    m,
                    c,
                    hands,
                    "Synthesizes an image-source + diffuse-tail control room of any dimensions when you want to dial speaker distance, room size, and decay live.",
                    width,
                );
                {
                    let (_, row_rect) = ui.allocate_space(vec2(width, TARGET + 4.0));
                    let mut kit = Kit { ui, m, c, hands };
                    let chk = Rect::from_min_size(row_rect.min, vec2((width - 132.0).max(120.0), TARGET + 4.0));
                    if kit.check(
                        chk,
                        "Use adjustable computed studio instead of measured WAV",
                        "Renders the custom room geometry below in real time.",
                        chain.computed_on,
                    ) {
                        kit.hands.chain.push(ChainAction::SetComputedStudio(!chain.computed_on));
                    }
                    let rst = Rect::from_min_size(pos2(row_rect.right() - 124.0, row_rect.top() + 2.0), vec2(124.0, TARGET));
                    if kit.button(rst, "Reset studio", "Restores default 4.2 × 5.2 m control room.", false) {
                        kit.hands.chain.push(ChainAction::ResetComputedStudio);
                    }
                }
                if let Some(v) = drag_bar(ui, m, c, hands, width, "Room width", &format!("{} m", number(chain.width_m, 1)), chain.width_m, 2.5, 16.0, 4.2, "Left-to-right width between side walls.") {
                    hands.chain.push(ChainAction::SetRoomWidth(v));
                }
                if let Some(v) = drag_bar(ui, m, c, hands, width, "Room depth", &format!("{} m", number(chain.depth_m, 1)), chain.depth_m, 2.5, 16.0, 5.2, "Front-to-back depth of the studio.") {
                    hands.chain.push(ChainAction::SetRoomDepth(v));
                }
                if let Some(v) = drag_bar(ui, m, c, hands, width, "Speaker distance", &format!("{} m", number(chain.distance_m, 2)), chain.distance_m, 0.7, 5.0, 1.6, "Distance from listener to each loudspeaker.") {
                    hands.chain.push(ChainAction::SetSpeakerDistance(v));
                }
                if let Some(v) = drag_bar(ui, m, c, hands, width, "Speaker angle", &format!("±{}°", number(chain.angle_deg, 0)), chain.angle_deg, 15.0, 60.0, 30.0, "Stereo speaker spread from centre.") {
                    hands.chain.push(ChainAction::SetSpeakerAngle(v));
                }
                if let Some(v) = drag_bar(ui, m, c, hands, width, "Decay (RT60)", &format!("{} s", number(chain.decay_s, 2)), chain.decay_s, 0.10, 1.20, 0.22, "Reverberation decay time.") {
                    hands.chain.push(ChainAction::SetRoomDecay(v));
                }
                if let Some(v) = drag_bar(ui, m, c, hands, width, "Room reflection amount", &format!("{:.0}%", chain.liveliness * 100.0), chain.liveliness, 0.0, 1.0, 1.0, "0% leaves direct anechoic speakers; 100% plays full room reflections.") {
                    hands.chain.push(ChainAction::SetRoomLiveliness(v));
                }

                ui.add_space(8.0);

                // 4. Tone, IEM Pinna & Head Tracking
                section_heading(ui, &c, "Tone, IEM pinna & head tracking", width);
                if let Some(v) = drag_bar(ui, m, c, hands, width, "Bass shelf (105 Hz)", &format!("{:+.1} dB", chain.bass_db), chain.bass_db, -9.0, 9.0, 0.0, "Low-shelf tilt layered cleanly onto headphone correction with automatic loudness matching.") {
                    hands.chain.push(ChainAction::SetBassDb(v));
                }
                if let Some(v) = drag_bar(ui, m, c, hands, width, "Treble shelf (6.5 kHz)", &format!("{:+.1} dB", chain.treble_db), chain.treble_db, -9.0, 9.0, 0.0, "High-shelf tilt layered onto headphone correction.") {
                    hands.chain.push(ChainAction::SetTrebleDb(v));
                }
                {
                    let (_, row_rect) = ui.allocate_space(vec2(width, 32.0));
                    let mut kit = Kit { ui, m, c, hands };
                    if kit.check(
                        row_rect,
                        "In-ear monitor (IEM) outer-ear compensation",
                        "Restores the 2.8 kHz pinna presence bypassed when earphones seal directly inside the ear canal.",
                        chain.in_ear_pinna,
                    ) {
                        kit.hands.chain.push(ChainAction::SetInEarPinna(!chain.in_ear_pinna));
                    }
                }
                {
                    let (_, row_rect) = ui.allocate_space(vec2(width, TARGET + 4.0));
                    let mut kit = Kit { ui, m, c, hands };
                    let status = if !chain.head_tracking_on {
                        "Enable 360° head tracking (Phone IMU / OpenTrack UDP :4242 / USB)".to_owned()
                    } else if chain.head_live {
                        format!("360° head tracking live ({:+.0}°)", chain.head_turn_deg)
                    } else {
                        "Head tracking waiting on UDP :4242 (enable Phone IMU)…".to_owned()
                    };
                    let chk = Rect::from_min_size(row_rect.min, vec2((width - 124.0).max(120.0), TARGET + 4.0));
                    if kit.check(
                        chk,
                        &status,
                        "Keeps virtual studio speakers anchored in front of you when you turn your head.",
                        chain.head_tracking_on,
                    ) {
                        kit.hands.chain.push(ChainAction::SetHeadTracking(!chain.head_tracking_on));
                    }
                    let ctr = Rect::from_min_size(pos2(row_rect.right() - 116.0, row_rect.top() + 2.0), vec2(116.0, TARGET));
                    if kit.button(ctr, "Centre head", "Sets your current head direction as straight ahead.", false) {
                        kit.hands.chain.push(ChainAction::RecenterHead);
                    }
                }

                // 5. Optional Capture / Loopback Input Source (macOS BlackHole / Windows Loopback)
                if !chain.inputs.is_empty() {
                    ui.add_space(8.0);
                    section_heading(ui, &c, "Audio capture input", width);
                    let total_in = 1 + chain.inputs.len();
                    for idx in 0..total_in {
                        let (_, row_rect) = ui.allocate_space(vec2(width, 32.0));
                        let mut kit = Kit { ui, m, c, hands };
                        let dev_idx = idx.checked_sub(1);
                        let (label, tip, chosen) = match dev_idx {
                            None => ("Automatic loopback / virtual cable", "Auto-selects system loopback or virtual audio input.", chain.input.is_none()),
                            Some(i) => (chain.inputs[i].as_str(), "Captures audio from this device.", chain.input == Some(i)),
                        };
                        if kit.pick(row_rect, ("input_pick", idx), label, "", tip, chosen) && !chosen {
                            kit.hands.chain.push(ChainAction::ChooseInput(dev_idx));
                        }
                    }
                }

                // 6. Credits & Hearing-Safety / No-Warranty Footer
                ui.add_space(10.0);
                if !chain.ear_credit.is_empty() {
                    note_line(ui, m, c, hands, &chain.ear_credit, width);
                }
                if !chain.safety_notice.is_empty() {
                    note_line(ui, m, c, hands, &chain.safety_notice, width);
                }
            });
        done
    }
}

fn section_heading(ui: &mut egui::Ui, c: &crate::theme::Colors, title: &str, width: f32) {
    let (_, rect) = ui.allocate_space(vec2(width, 22.0));
    ui.painter().text(
        pos2(rect.left(), rect.center().y),
        Align2::LEFT_CENTER,
        title,
        bold(BODY),
        c.ink,
    );
}

fn note_line(
    ui: &mut egui::Ui,
    m: &crate::Model,
    c: crate::theme::Colors,
    hands: &mut crate::widgets::Hands,
    s: &str,
    width: f32,
) {
    let kit = Kit { ui, m, c, hands };
    let g = kit.lines(s, text(SMALL), c.muted, width);
    let h = g.size().y.ceil();
    let (_, rect) = ui.allocate_space(vec2(width, h));
    ui.painter().galley(rect.min, g, c.muted);
}

#[allow(clippy::too_many_arguments)]
fn drag_bar(
    ui: &mut egui::Ui,
    m: &crate::Model,
    c: crate::theme::Colors,
    hands: &mut crate::widgets::Hands,
    width: f32,
    label: &str,
    value_text: &str,
    value: f32,
    lo: f32,
    hi: f32,
    home: f32,
    tip: &str,
) -> Option<f32> {
    let (_, rect) = ui.allocate_space(vec2(width, 40.0));
    let mut kit = Kit { ui, m, c, hands };
    kit.write(
        pos2(rect.left(), rect.top() + 9.0),
        Align2::LEFT_CENTER,
        label,
        text(BODY),
        c.ink,
    );
    kit.write(
        pos2(rect.right(), rect.top() + 9.0),
        Align2::RIGHT_CENTER,
        value_text,
        text(BODY),
        c.muted,
    );
    let track = Rect::from_min_max(pos2(rect.left(), rect.top() + 22.0), pos2(rect.right(), rect.bottom()));
    let r = kit
        .target(track, ("chain_slider", label), Sense::click_and_drag(), label, tip)
        .on_hover_cursor(CursorIcon::PointingHand);
    let bar = Rect::from_center_size(track.center(), vec2(track.width(), 4.0));
    let share = ((value - lo) / (hi - lo)).clamp(0.0, 1.0);
    let x = bar.left() + bar.width() * share;
    let p = kit.ui.painter();
    p.rect_filled(bar, 2.0, c.meter);
    p.rect_filled(bar.with_max_x(x), 2.0, c.ink);
    p.circle(pos2(x, bar.center().y), 6.0, c.ink, Stroke::new(1.5, c.bg));
    kit.ring(&r, track.expand(1.0), 6.0);
    if r.double_clicked() {
        return Some(home);
    }
    if r.dragged() || r.clicked() {
        if let Some(pos) = r.interact_pointer_pos() {
            let t = ((pos.x - bar.left()) / bar.width().max(1.0)).clamp(0.0, 1.0);
            let raw = lo + (hi - lo) * t;
            let rounded = (raw * 100.0).round() / 100.0;
            if (rounded - value).abs() > 1e-4 {
                return Some(rounded.clamp(lo, hi));
            }
        }
    }
    let _ = StrokeKind::Inside;
    None
}
