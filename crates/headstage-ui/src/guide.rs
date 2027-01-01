//! Workflow modes, mastering render-safety controls, academic BRIR papers reading room,
//! and feature-request / listening-report guide (`Sheet::Guide`).

use crate::theme::{BODY, SMALL, bold, text};
use crate::widgets::{Kit, TARGET};
use egui::{Align2, Rect, ScrollArea, UiBuilder, pos2, vec2};

/// DAW plugin workflow mode (latency, room length, and headphone EQ phase response).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Workflow {
    /// 0.0 ms latency, minimum-phase IIR EQ, room bypassed for ultra-dry live tracking.
    TrackingEqOnly,
    /// 0.0 ms latency, minimum-phase IIR EQ + 14 ms onset-aligned early speaker cue.
    ProducingTight,
    /// 0.0 ms latency, minimum-phase IIR EQ + full zero-delay non-uniform partitioned 3D room.
    #[default]
    MixingFull,
    /// 21.3 ms PDC-compensated linear-phase FIR EQ (0 deg phase shift) + full 3D room.
    MasteringLinear,
}

impl Workflow {
    pub const ALL: [Self; 4] = [
        Self::TrackingEqOnly,
        Self::ProducingTight,
        Self::MixingFull,
        Self::MasteringLinear,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::TrackingEqOnly => "Tracking · Headphone EQ only (0.0 ms)",
            Self::ProducingTight => "Producing · Tight early speaker cue (0.0 ms)",
            Self::MixingFull => "Mixing · Full 3D studio room (0.0 ms)",
            Self::MasteringLinear => "Mastering · Linear-phase EQ + 3D room (21.3 ms PDC)",
        }
    }

    pub fn badge(self) -> &'static str {
        match self {
            Self::TrackingEqOnly => "0 ms · No pre-ring",
            Self::ProducingTight => "0 ms · 14 ms cue",
            Self::MixingFull => "0 ms · Min-phase",
            Self::MasteringLinear => "1024 smp · Linear",
        }
    }

    pub fn tip(self) -> &'static str {
        match self {
            Self::TrackingEqOnly => {
                "Zero-latency minimum-phase IIR headphone EQ with room reflections off, for recording vocals, guitars or synths."
            }
            Self::ProducingTight => {
                "Strips time-of-flight pre-delay and trims the room to a 14 ms early speaker cue so drum and MIDI pocket timing stays tight at ultra-low CPU."
            }
            Self::MixingFull => {
                "Full measured 3D control room via zero-delay non-uniform partitioned convolution plus minimum-phase IIR headphone EQ (no pre-ringing)."
            }
            Self::MasteringLinear => {
                "Symmetric 2049-tap linear-phase FIR headphone EQ (0 deg phase shift, 1024-sample PDC latency) plus full 3D studio room."
            }
        }
    }
}

/// Plugin & preset workflow state shown on the Guide page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PluginGuide {
    pub workflow: Workflow,
    pub safe_offline_render: bool,
    pub has_saved_preset: bool,
}

impl Default for PluginGuide {
    fn default() -> Self {
        Self {
            workflow: Workflow::MixingFull,
            safe_offline_render: true,
            has_saved_preset: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuideAction {
    ChooseWorkflow(Workflow),
    SetSafeOfflineRender(bool),
    ClearOutputClip,
    SavePreset,
    LoadSavedPreset,
    LoadFlagshipPreset,
}

pub const FEATURE_REQUEST_URL: &str = "https://github.com/KiloHertzian/Open-Headstage/issues/new/choose";
pub const APP_RELEASE_VERSION: &str = "0.9.8";

pub struct ChangelogEntry {
    pub version: &'static str,
    pub date: &'static str,
    pub summary: &'static str,
}

pub const DATED_CHANGELOG: &[ChangelogEntry] = &[
    ChangelogEntry {
        version: "v0.9.8",
        date: "2026-12-31",
        summary: "Published clean standalone public edition across Windows, macOS, Linux, and Android with automated 4-platform GitHub Release binary packaging and zero personal network defaults.",
    },
    ChangelogEntry {
        version: "v0.9.7",
        date: "2026-12-31",
        summary: "Added dual-path Direct Wi-Fi LAN + private VPN stream failover (900 ms fast LAN probe with automatic VPN fallback) and native-queue-aware anti-jitter buffering (eliminating false re-buffering pauses when the 1.0 s Rust DSP queue still holds audio).",
    },
    ChangelogEntry {
        version: "v0.9.6",
        date: "2026-12-31",
        summary: "Eliminated Android main-thread UI stalls (in-memory room metadata cache, non-blocking room/output startup, skip-existing FUSE asset sync), fixed audio-server false-idle zero-splicing under high CPU load, cut server pre-roll latency from 280 ms to 40 ms with POSIX SCHED_RR & DSCP CS5 Wi-Fi QoS, and expanded Android's 7.1 surround queue to 1.0 s.",
    },
    ChangelogEntry {
        version: "v0.9.5",
        date: "2026-12-31",
        summary: "Added in-app dated Changelog across Desktop, CLAP, and Android; abuse-proof GitHub Bug Report & Feature Request composer with opt-in system & DSP diagnostics (off by default, zero telemetry or webhooks); hardened native PipeWire silent-sink isolation; and published dataset licensing guide & 7.1 media-server roadmap.",
    },
    ChangelogEntry {
        version: "v0.9.0",
        date: "2026-12-30",
        summary: "Discrete 7-speaker 7.1 surround convolution + 360° IMU head-tracking on Android, plus self-hosted Jellyfin TV 7.1 Companion WAV relay with 4.4 s PCM timeline buffer and live read-ahead lip-sync controls.",
    },
    ChangelogEntry {
        version: "v0.8.0",
        date: "2026-12-30",
        summary: "360° sub-sample onset-aligned HRTF angle interpolation (TurnRenderer) for stereo & 7.1 with 0 audio-thread allocations, 6-axis phone IMU head tracker (60 Hz OpenTrack UDP :4242), and causal minimum-phase < 260 Hz room bass transfer.",
    },
    ChangelogEntry {
        version: "v0.7.5",
        date: "2026-12-30",
        summary: "4x oversampled ITU-R BS.1770 True-Peak (dBTP) meter & clip latch, auto-saved last setup + Save/Load preset snapshots, and Windows WASAPI / macOS CoreAudio Hermite drift servo.",
    },
    ChangelogEntry {
        version: "v0.7.3",
        date: "2026-12-29",
        summary: "Four DAW CLAP workflow modes (Tracking 0 ms EQ-only, Producing 14 ms tight cue, Mixing full room, Mastering linear-phase FIR), automatic offline-render bypass guard, and built-in BRIR papers guide.",
    },
    ChangelogEntry {
        version: "v0.7.0",
        date: "2026-12-28",
        summary: "Self-hosted LAN / private VPN WAV/PCM Audio server player with anti-jitter pre-buffer, +6 dB limiter-protected Gain slider, private custom speaker transient (.irs/.wav) slot, and < 160 Hz excess-group-delay room tightener.",
    },
    ChangelogEntry {
        version: "v0.6.0",
        date: "2026-12-27",
        summary: "Offline AutoEq headphone compensation (8,054 models), SADIE II mirror-symmetrized human ear profiles, and adjustable computed studio.",
    },
];

fn percent_encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 32);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push_str("%20"),
            _ => {
                use std::fmt::Write;
                let _ = write!(&mut out, "%{b:02X}");
            }
        }
    }
    out
}

fn build_desktop_diagnostics(m: &crate::Model, plugin: PluginGuide) -> String {
    let host_mode = if m.app.is_some() {
        "Desktop Standalone App"
    } else {
        plugin.workflow.label()
    };
    let room_kind = if m.room.is_some() {
        "Active measured studio room"
    } else {
        "None / Dry"
    };
    let late = m.app.as_ref().map_or(0, |a| a.late_blocks);
    let buf_ms = m.app.as_ref().map_or(0.0, |a| a.buffer_ms);
    format!(
        "App: Open Headstage v{APP_RELEASE_VERSION} ({host_mode})\n\
         System: {} ({})\n\
         Audio & DSP: Room={room_kind} · Bypass={} · Buffer={buf_ms:.1} ms · Late blocks={late}\n\
         Output guard: Limiting={} · Clipped={}",
        std::env::consts::OS,
        std::env::consts::ARCH,
        m.headphones_only,
        m.output_guard.limiting,
        m.output_guard.clipped,
    )
}

pub struct PaperEntry {
    pub title: &'static str,
    pub authors: &'static str,
    pub summary: &'static str,
}

pub const BRIR_PAPERS: &[PaperEntry] = &[
    PaperEntry {
        title: "1. WDR Broadcast Control Rooms (CR1 & CR7) — TH Köln",
        authors: "P. Stade, B. Bernschütz & M. Rühl (Audio Group Cologne / Tonmeistertagung, 2012 · Zenodo 3930833)",
        summary: "High-resolution Neumann KU100 binaural and omnidirectional impulse responses of Westdeutscher Rundfunk studios. Raw studio sub-160 Hz room modes can cause slow bass overhang on headphones; Open Headstage's tightened variants apply minimum-phase excess-group-delay cleanup below 160 Hz while preserving exact interaural imaging.",
    },
    PaperEntry {
        title: "2. ITU-R BS.1116 Critical Listening Room BRIRs — Salford / BBC R&D",
        authors: "C. Pike, F. Melchior & T. Tew (BBC R&D White Paper WHP 284 / AES Convention, 2014)",
        summary: "Reference binaural measurements inside an ITU-R BS.1116 compliant critical listening room with controlled 0.2–0.3 s decay time, demonstrating stable phantom-centre localization without control-room console comb filtering.",
    },
    PaperEntry {
        title: "3. IoSR Real Room BRIRs (Office, Classroom, Seminar, Auditorium)",
        authors: "J. Francombe, R. Mason et al. (Institute of Sound Recording, Univ. of Surrey, 2016 · MIT)",
        summary: "Cortex Mk.2 dummy-head measurements across everyday and reverberant spaces studying how early-to-late reflection ratios drive externalization ('out-of-head' speaker perception) versus timbral colouration.",
    },
    PaperEntry {
        title: "4. SADIE II Individualized Human HRTFs & Outer-Ear Pinna Cues",
        authors: "C. Armstrong, L. Thresh, D. Murphy & G. Kearney (Univ. of York, Applied Sciences 8(11):2029, 2018 · Apache-2.0)",
        summary: "Measured human and dummy-head HRIRs showing why high-frequency pinna notches (3–12 kHz) govern front-back and elevation cues. Open Headstage swaps the early direct-sound ear response while keeping the room's diffuse acoustic tail.",
    },
    PaperEntry {
        title: "5. Low-Frequency Group Delay, Reverb Windowing & Target Curves",
        authors: "S. Pearce et al. (ASH-IR / ASH Toolset technical notes & community DSP studies, 2019–2025)",
        summary: "Shows why synchronous low-frequency modal control (100–200 Hz), coherent high-vs-low RT60 windowing, and un-boosted room targets prevent double-counting Harman headphone bass shelves.",
    },
    PaperEntry {
        title: "6. AutoEq Headphone Compensation & LTI Convolution Ordering",
        authors: "J. Pasanen (AutoEq, 2018–2024 · MIT) & S. Olive, T. Welti, E. McMullin (JAES, 2013–2018)",
        summary: "Because BRIR convolution and headphone EQ are linear time-invariant (LTI), applying stereo headphone EQ after 4-channel speaker-to-ear summing is mathematically identical at half the CPU cost. Multiple rigs/averages reflect real pad-wear and coupling variance.",
    },
];

impl Kit<'_> {
    pub(crate) fn guide_sheet(&mut self, rect: Rect, plugin: PluginGuide) -> bool {
        let heading = if self.m.app.is_none() {
            "Workflow, mastering safety & acoustic papers"
        } else {
            "Listening guide, acoustic papers & feedback"
        };
        let (inside, done) = self.page(rect, heading);
        let is_plugin = self.m.app.is_none();
        let eq_on = self.m.correction.on;
        let mut child = self.ui.new_child(UiBuilder::new().max_rect(inside));
        let (m, c, hands) = (self.m, self.c, &mut *self.hands);

        ScrollArea::vertical()
            .id_salt("guide_sheet")
            .auto_shrink(false)
            .show(&mut child, |ui| {
                let width = (inside.width() - 16.0).max(240.0);
                ui.spacing_mut().item_spacing.y = 8.0;

                // 0. Preset Snapshot & Flagship Bass-Cleaned Room
                guide_heading(ui, &c, "Presets & flagship bass-cleaned studio", width);
                guide_body(
                    ui,
                    m,
                    c,
                    hands,
                    "Your last active setup is saved automatically across restarts. You can also store a snapshot preset or jump straight to the flagship WDR Control Room 7 (Tight) preset (<160 Hz minimum-phase modal & excess-group-delay bass cleanup):",
                    width,
                );
                let (_, preset_row) = ui.allocate_space(vec2(width, TARGET + 4.0));
                {
                    let gap = 8.0;
                    let col_w = ((width - 2.0 * gap) / 3.0).max(90.0);
                    let r1 = Rect::from_min_size(preset_row.min, vec2(col_w, TARGET));
                    let r2 = Rect::from_min_size(pos2(r1.right() + gap, preset_row.top()), vec2(col_w, TARGET));
                    let r3 = Rect::from_min_size(pos2(r2.right() + gap, preset_row.top()), vec2(col_w, TARGET));
                    let mut kit = Kit { ui, m, c, hands };
                    if kit.button(
                        r1,
                        "Save preset",
                        "Saves your current room, ears, correction, and output settings as your recallable snapshot preset.",
                        false,
                    ) {
                        kit.hands.guide.push(GuideAction::SavePreset);
                    }
                    let load_lbl = if plugin.has_saved_preset {
                        "Load saved preset"
                    } else {
                        "Load preset"
                    };
                    if kit.button(
                        r2,
                        load_lbl,
                        "Restores your last explicitly saved snapshot preset.",
                        false,
                    ) {
                        kit.hands.guide.push(GuideAction::LoadSavedPreset);
                    }
                    if kit.button(
                        r3,
                        "Default Top Room",
                        "Loads your #1 highest-priority installed studio room (and resets bypass).",
                        false,
                    ) {
                        kit.hands.guide.push(GuideAction::LoadFlagshipPreset);
                    }
                }

                ui.add_space(6.0);

                if is_plugin {
                    // 1. Mastering Chain Warning & Offline Render Safety
                    guide_heading(ui, &c, "Mastering chain safety (do not bake into stereo/mono masters)", width);
                    guide_body(
                        ui,
                        m,
                        c,
                        hands,
                        "IMPORTANT: Open Headstage simulates loudspeakers in a room plus your personal headphone EQ. Always keep it OFF (or on REAPER's Monitoring FX bus, View -> Monitoring FX) when rendering a standard stereo, mono, club, or streaming master — otherwise speaker listeners hear two rooms stacked together with comb-filtered crossfeed, and headphone listeners inherit the wrong headphone EQ curve.",
                        width,
                    );

                    let (_, chk_rect) = ui.allocate_space(vec2(width, TARGET + 6.0));
                    {
                        let mut kit = Kit { ui, m, c, hands };
                        if kit.check(
                            chk_rect,
                            "Auto-bypass on offline render / master bounce (Safe Mastering — Recommended)",
                            "Automatically bypasses both the 3D room and headphone EQ whenever the DAW bounces or renders offline.",
                            plugin.safe_offline_render,
                        ) {
                            kit.hands
                                .guide
                                .push(GuideAction::SetSafeOfflineRender(!plugin.safe_offline_render));
                        }
                    }

                    if !plugin.safe_offline_render {
                        let warn = if eq_on {
                            "Binaural render active: Room WILL be baked into offline bounces (for dedicated headphone-only binaural releases). Turn Headphone Correction OFF before bouncing so listeners on other headphone models do not get your personal headphone EQ baked in!"
                        } else {
                            "Binaural render active: Room WILL be baked into offline bounces (Headphone Correction is OFF — ready for dedicated headphone-only binaural export)."
                        };
                        guide_body(ui, m, c, hands, warn, width);
                    }

                    ui.add_space(6.0);

                    // 2. DAW Workflow Modes (Latency vs Phase / Pre-Ringing)
                    guide_heading(ui, &c, "DAW workflow mode (latency vs phase & pre-ringing)", width);
                    guide_body(
                        ui,
                        m,
                        c,
                        hands,
                        "Switch modes based on what you are doing in the DAW:\n• Minimum-phase EQ (Tracking / Producing / Mixing): 0.0 ms added latency and zero pre-ringing before drum transients, with natural analog-style phase rotation.\n• Linear-phase FIR EQ (Mastering): 0 deg phase shift across 20 Hz–20 kHz to preserve exact mid/side stereo phase and crest factor, at the cost of 21.3 ms monitoring latency (auto-reported to DAW PDC) and subtle pre-ringing on steep boosts.",
                        width,
                    );

                    for wf in Workflow::ALL {
                        let (_, row_rect) = ui.allocate_space(vec2(width, 34.0));
                        let mut kit = Kit { ui, m, c, hands };
                        let chosen = plugin.workflow == wf;
                        if kit.pick(
                            row_rect,
                            ("wf_pick", wf as u8),
                            wf.label(),
                            wf.badge(),
                            wf.tip(),
                            chosen,
                        ) && !chosen
                        {
                            kit.hands.guide.push(GuideAction::ChooseWorkflow(wf));
                        }
                    }
                } else {
                    guide_heading(ui, &c, "Platform listening profile (full FFT quality vs gaming latency)", width);
                    guide_body(
                        ui,
                        m,
                        c,
                        hands,
                        "This system-wide app is tuned for music and film listening quality: it runs full non-uniform zero-delay FFT room convolution (0 ms algorithmic FFT delay + 1.5 ms safety peak limiter, plus your OS audio buffer). For competitive low-latency gaming where games already render their own binaural cues, turn on \"Off while Steam is open\" under When the room plays, or click Bypass.\n\nProducing or mastering in REAPER / a DAW? Use the Open Headstage CLAP plug-in on your DAW's Monitoring FX chain — it includes 0 ms Tracking/Producing modes, Linear-Phase Mastering mode, and automatic offline-render bypass so you never bake the room into a master file.",
                        width,
                    );
                }

                ui.add_space(8.0);

                // 3. Academic BRIR & Psychoacoustic Papers Reading Room
                guide_heading(ui, &c, "Binaural impulse response (BRIR) papers & acoustic notes", width);
                guide_body(
                    ui,
                    m,
                    c,
                    hands,
                    "Dig deeper into the peer-reviewed acoustic measurements and signal-processing research behind Open Headstage's rooms, human ear profiles, and headphone compensation:",
                    width,
                );

                for paper in BRIR_PAPERS {
                    ui.add_space(4.0);
                    guide_subheading(ui, m, c, hands, paper.title, width);
                    guide_body(ui, m, c, hands, paper.authors, width);
                    guide_body(ui, m, c, hands, paper.summary, width);
                }

                ui.add_space(10.0);

                // 4. Abuse-Proof Bug Reports, Feature Requests & Dated Changelog
                guide_heading(ui, &c, "Report a bug or request a feature (abuse-proof, opt-in diagnostics)", width);
                guide_body(
                    ui,
                    m,
                    c,
                    hands,
                    "Open Headstage collects zero background telemetry and exposes no open webhook that bots could abuse. Reports open as a pre-filled GitHub issue where you inspect every word before submitting.",
                    width,
                );
                let opt_in_id = egui::Id::new("headstage_feedback_diag_opt_in");
                let mut attach_diag = ui.ctx().data_mut(|d| *d.get_temp_mut_or(opt_in_id, false));
                let (_, chk_row) = ui.allocate_space(vec2(width, TARGET));
                {
                    let mut kit = Kit { ui, m, c, hands };
                    let chk_btn = Rect::from_min_size(chk_row.min, vec2(width.min(460.0), TARGET));
                    let lbl = if attach_diag {
                        "[x] Include anonymised system & DSP diagnostics (opt-in ON)"
                    } else {
                        "[ ] Include anonymised system & DSP diagnostics (opt-in OFF)"
                    };
                    if kit.button(
                        chk_btn,
                        lbl,
                        "Toggle attaching the anonymised app version, OS/arch, and DSP health block previewed below.",
                        attach_diag,
                    ) {
                        attach_diag = !attach_diag;
                        kit.ui.ctx().data_mut(|d| d.insert_temp(opt_in_id, attach_diag));
                    }
                }
                let diag_text = build_desktop_diagnostics(m, plugin);
                guide_body(ui, m, c, hands, &diag_text, width);

                let compose_gh_url = |is_bug: bool, with_diag: bool| -> (String, String) {
                    let label = if is_bug { "bug" } else { "enhancement" };
                    let title = if is_bug {
                        format!("[Bug] Issue report (Open Headstage v{APP_RELEASE_VERSION})")
                    } else {
                        format!("[Feature] Feature request / listening note (v{APP_RELEASE_VERSION})")
                    };
                    let mut body = format!(
                        "### Description\n(Describe what happened or what you would like to see)\n\n### App Version\nOpen Headstage v{APP_RELEASE_VERSION} ({}/{})\n",
                        std::env::consts::OS,
                        std::env::consts::ARCH
                    );
                    if with_diag {
                        body.push_str("\n### Opt-In System & DSP Diagnostics (user-approved)\n```text\n");
                        body.push_str(&diag_text);
                        body.push_str("\n```\n");
                    }
                    let url = format!(
                        "https://github.com/KiloHertzian/Open-Headstage/issues/new?labels={label}&title={}&body={}",
                        percent_encode_query(&title),
                        percent_encode_query(&body),
                    );
                    (url, format!("{title}\n\n{body}"))
                };

                let (_, btn_row) = ui.allocate_space(vec2(width, TARGET + 4.0));
                {
                    let mut kit = Kit { ui, m, c, hands };
                    let gap = 8.0;
                    let w3 = ((width - 2.0 * gap) / 3.0).max(110.0);
                    let b1 = Rect::from_min_size(btn_row.min, vec2(w3, TARGET));
                    let b2 = Rect::from_min_size(pos2(b1.right() + gap, btn_row.min.y), vec2(w3, TARGET));
                    let b3 = Rect::from_min_size(pos2(b2.right() + gap, btn_row.min.y), vec2((width - 2.0 * (w3 + gap)).max(90.0), TARGET));
                    if kit.button(b1, "Report Bug on GitHub", "Opens a pre-filled GitHub bug report in your browser.", false) {
                        let (url, _) = compose_gh_url(true, attach_diag);
                        kit.ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                    }
                    if kit.button(b2, "Request Feature", "Opens a pre-filled GitHub feature request or listening report.", false) {
                        let (url, _) = compose_gh_url(false, attach_diag);
                        kit.ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                    }
                    if kit.button(b3, "Copy Report", "Copies the report template to your clipboard.", false) {
                        let (_, clip) = compose_gh_url(true, attach_diag);
                        kit.ui.ctx().copy_text(clip);
                    }
                }

                ui.add_space(12.0);
                guide_heading(ui, &c, "What's new — Dated Changelog", width);
                for entry in DATED_CHANGELOG {
                    ui.add_space(4.0);
                    let header = format!("{} — {}", entry.version, entry.date);
                    guide_subheading(ui, m, c, hands, &header, width);
                    guide_body(ui, m, c, hands, entry.summary, width);
                }

                ui.add_space(12.0);
                guide_heading(ui, &c, "Project story & how to support Open Headstage", width);
                guide_body(
                    ui,
                    m,
                    c,
                    hands,
                    "Open Headstage started in Sherbrooke, Quebec as a solo open-source passion project built by Tim Chaikhraziev at Telos Machina (https://telosmachina.ai), a bootstrapped engineering and automation company co-founded by Tim and David. We are self-funded and are not asking for donations or financial backing right now — if Open Headstage makes your headphones more enjoyable to listen or mix on, the support we appreciate most is sharing it on audio blogs or headphone and home-theater forums, starring https://github.com/KiloHertzian/Open-Headstage, or posting a listening report.",
                    width,
                );
            });
        done
    }
}

fn guide_heading(ui: &mut egui::Ui, c: &crate::theme::Colors, title: &str, width: f32) {
    let (_, rect) = ui.allocate_space(vec2(width, 22.0));
    ui.painter().text(
        pos2(rect.left(), rect.center().y),
        Align2::LEFT_CENTER,
        title,
        bold(BODY),
        c.ink,
    );
}

fn guide_subheading(
    ui: &mut egui::Ui,
    m: &crate::Model,
    c: crate::theme::Colors,
    hands: &mut crate::widgets::Hands,
    title: &str,
    width: f32,
) {
    let kit = Kit { ui, m, c, hands };
    let g = kit.lines(title, bold(SMALL), c.ink, width);
    let h = g.size().y.ceil();
    let (_, rect) = ui.allocate_space(vec2(width, h));
    ui.painter().galley(rect.min, g, c.ink);
}

fn guide_body(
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
