//! The column of controls on the right, and the pieces of it that the knobs view uses too.

use crate::guide::GuideAction;
use crate::theme::{BODY, Colors, HEADING, SMALL, bold, text};
use crate::widgets::{Kit, TARGET, pair, show_tip, shown};
use crate::{Action, Control, Look, Model};
use egui::{Align2, Color32, CursorIcon, Pos2, Rect, Sense, Stroke, StrokeKind, pos2, vec2};

pub(crate) const WIDTH: f32 = 280.0;
const ROW: f32 = 34.0;
/// Meters go from this many dB up to full scale.
pub(crate) const QUIETEST: f32 = -60.0;

/// What a piece of the side column asked for that is not an [`Action`].
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Wish {
    Correction,
    Outputs,
    /// The headphone correction of an app.
    Headphones,
    /// The films of an app.
    Films,
    /// Sound chain, custom transients, ears, and computed studio.
    Chain,
    /// Workflow modes, mastering render safety, BRIR papers, and feature requests.
    Guide,
}

pub(crate) struct Meters {
    /// Level shown per ear, dB.
    pub db: [f32; 2],
    /// The ear went over full scale a moment ago.
    pub over: [bool; 2],
}

pub(crate) fn angle_text(m: &Model) -> String {
    pair(m.angles(), |v| shown(Control::Angle, v))
}

pub(crate) fn height_text(m: &Model) -> String {
    pair(m.heights(), |v| shown(Control::Height, v))
}

pub(crate) fn level_text(m: &Model) -> String {
    shown(m.loudness(), m.level_db)
}

/// Measured angle and height of the speakers in the room that plays.
pub(crate) fn measured(m: &Model) -> [String; 2] {
    let show = |control, v: Option<f32>| v.map_or("Not recorded".into(), |v| shown(control, v));
    let room = m.playing();
    let angle = show(Control::Angle, room.and_then(|r| r.speaker_angle_deg));
    [
        if room.is_some_and(|r| r.rough_angle && r.speaker_angle_deg.is_some()) {
            format!("About {angle}")
        } else {
            angle
        },
        show(Control::Height, room.and_then(|r| r.speaker_height_deg)),
    ]
}

const FIXED: &str = "Fixed: the speakers are part of this measurement. \
     Choose \"No room\" to move them.";

/// Why the speakers cannot be moved.
pub(crate) fn fixed_tip(m: &Model) -> &'static str {
    match (&m.app, m.playing()) {
        (None, _) => FIXED,
        (Some(_), Some(_)) => "The speakers are part of this measurement and stay where they were.",
        (Some(_), None) => "No room is chosen, so there are no speakers to hear.",
    }
}

impl Kit<'_> {
    pub fn heading(&self, at: Pos2, s: &str) {
        let g = self.line(s, bold(HEADING), self.c.ink, 1e4);
        self.put(at, Align2::LEFT_TOP, g);
    }

    /// Draws the post-output 4x True-Peak (dBTP) & Limiter status pill right-aligned on a heading line.
    /// Zero added vertical height; clicking resets any latched clip / max True-Peak hold.
    pub fn output_guard_pill(&mut self, at: Pos2, width: f32) {
        let g = self.m.output_guard;
        if !g.clipped && !g.limiting && g.max_true_peak <= 0.003 {
            return;
        }
        let db = if g.max_true_peak > 1e-6 && g.max_true_peak.is_finite() {
            20.0 * g.max_true_peak.log10()
        } else {
            -120.0
        };
        let (label, bg, fg, tip) = if g.clipped {
            (
                format!("CLIP {:+.1} dBTP", db.max(-0.1)),
                Color32::from_rgb(198, 44, 44),
                Color32::WHITE,
                "Post-output 4x inter-sample True Peak exceeded -0.1 dBTP (DAC / Bluetooth codec clip risk). Turn Output / Volume down slightly and click to clear.",
            )
        } else if g.limiting {
            (
                format!("LIMIT {:.1} dBTP", db),
                Color32::from_rgb(194, 120, 18),
                Color32::WHITE,
                "Peak limiter is actively shaving transients at -1.0 dBFS. Lower gain if this stays lit continuously. Click to reset peak hold.",
            )
        } else {
            (
                format!("TP {:.1} dBTP", db),
                self.c.meter,
                self.c.muted,
                "Highest post-output 4x oversampled True Peak (ITU-R BS.1770) since last reset. Click to reset.",
            )
        };
        let galley = self.line(&label, bold(10.5), fg, 150.0);
        let pill_w = (galley.size().x + 12.0).ceil();
        let pill_h = 18.0;
        let rect = Rect::from_min_size(pos2(at.x + width - pill_w, at.y), vec2(pill_w, pill_h));
        let r = self
            .target(rect, "output_guard_pill", Sense::click(), &label, tip)
            .on_hover_cursor(CursorIcon::PointingHand);
        self.ui.painter().rect_filled(rect, 5.0, bg);
        self.put(rect.center(), Align2::CENTER_CENTER, galley);
        if r.clicked() {
            self.hands.guide.push(GuideAction::ClearOutputClip);
            self.ui.ctx().request_repaint();
        }
    }

    /// A bordered row that opens something: what it is on the left, its state on the right.
    pub fn row(&mut self, rect: Rect, what: &str, state: &str, tip: &str) -> bool {
        let r = self
            .target(rect, ("row", what), Sense::click(), what, tip)
            .on_hover_cursor(CursorIcon::PointingHand);
        let c = self.c;
        self.ui.painter().rect(
            rect,
            7.0,
            self.wash(&r),
            Stroke::new(1.0, c.line),
            StrokeKind::Inside,
        );
        let left = self.write(
            rect.left_center() + vec2(12.0, 0.0),
            Align2::LEFT_CENTER,
            what,
            text(BODY),
            c.ink,
        );
        let g = self.line(
            state,
            text(BODY),
            c.muted,
            rect.right() - left.right() - 26.0,
        );
        self.put(
            rect.right_center() - vec2(12.0, 0.0),
            Align2::RIGHT_CENTER,
            g,
        );
        self.ring(&r, rect.expand(2.0), 8.0);
        r.clicked()
    }

    /// Ear file and headphone correction, 74 high.
    pub fn you(&mut self, at: Pos2, width: f32) -> Option<Wish> {
        let ears = Rect::from_min_size(at, vec2(width, ROW));
        let (state, tip) = match (&self.m.ear_file, self.m.playing()) {
            (_, Some(_)) => (
                "Not used here",
                "A measured studio already contains a pair of ears. Choosing an ear file \
                 leaves the studio.",
            ),
            (Some(_), None) if self.m.ear_file_failed => (
                "Not loaded",
                "The chosen ear file could not be loaded, so there are no speakers to hear. \
                 Click to choose another one.",
            ),
            (Some(file), None) => (
                file.as_str(),
                "The file that says how sound reaches your ears. Click to choose another one.",
            ),
            (None, None) => (
                "Choose a file",
                "A SOFA file says how sound from every direction reaches a pair of ears. \
                 Without one there are no speakers to hear.",
            ),
        };
        if self.row(ears, "Ears", state, tip) {
            self.hands.out.push(Action::OpenEarFile);
        }
        let cans = ears.translate(vec2(0.0, ROW + 6.0));
        let correction = &self.m.correction;
        let state = match (correction.on, &correction.name) {
            (false, _) => "No correction",
            (true, Some(name)) => name.as_str(),
            (true, None) => "Corrected",
        };
        self.row(
            cans,
            "Headphones",
            state,
            "Makes the sound of your headphones even. Click to turn it on or off, import a \
             curve or change it.",
        )
        .then_some(Wish::Correction)
    }

    /// Two bars, blue for the left ear and coral for the right. 24 high.
    pub fn meters(&mut self, at: Pos2, width: f32, meters: &Meters) {
        let c = self.c;
        for (i, (name, color)) in [("L", c.left), ("R", c.right)].into_iter().enumerate() {
            let y = at.y + 6.0 + 13.0 * i as f32;
            self.write(
                pos2(at.x, y),
                Align2::LEFT_CENTER,
                name,
                text(11.0),
                c.muted,
            );
            let bar = Rect::from_min_max(pos2(at.x + 15.0, y - 3.0), pos2(at.x + width, y + 3.0));
            let p = self.ui.painter();
            p.rect_filled(bar, 2.0, c.meter);
            let share = ((meters.db[i] - QUIETEST) / -QUIETEST).clamp(0.0, 1.0);
            if share > 0.0 {
                let mut lit = bar;
                lit.set_width(bar.width() * share);
                p.rect_filled(lit, 2.0, color);
            }
            if meters.over[i] {
                let mut end = bar;
                end.set_left(bar.right() - 5.0);
                p.rect_filled(end.expand2(vec2(0.0, 1.0)), 1.0, c.stage_ink);
            }
        }
        let all = Rect::from_min_size(at, vec2(width, 24.0));
        let id = self.ui.id().with("meters");
        let r = self.ui.interact(all, id, Sense::hover());
        let tip = if self.m.app.is_some() {
            "What goes to your headphones for each ear, from very soft to full scale. A mark at the \
             end means it was too loud and had to be held back: turn the volume down."
        } else {
            "What leaves the plugin for each ear, from very soft to full scale. A mark at the \
             end means it was too loud: turn the level down."
        };
        show_tip(self.ui, &r, tip);
    }

    /// The three looks and the Guide button. 28 high.
    pub fn looks(&mut self, at: Pos2, width: f32) -> Option<Wish> {
        let c = self.c;
        self.write(
            pos2(at.x, at.y + TARGET * 0.5),
            Align2::LEFT_CENTER,
            "Look",
            text(BODY),
            c.ink,
        );
        let guide_w = (width - 56.0 - 3.0 * TARGET - 12.0).max(80.0);
        let guide_rect = Rect::from_min_size(pos2(at.x + 56.0, at.y), vec2(guide_w, TARGET));
        let open_guide = self.button(
            guide_rect,
            "Guide",
            "Workflow modes, mastering render safety, acoustic papers and feature requests.",
            false,
        );
        let all = [
            (Look::Graphite, "Graphite"),
            (Look::Green, "Green"),
            (Look::Paper, "Paper"),
        ];
        for (i, (look, name)) in all.into_iter().enumerate() {
            let x = at.x + width - 3.0 * TARGET + TARGET * i as f32;
            let rect = Rect::from_min_size(pos2(x, at.y), vec2(TARGET, TARGET));
            let r = self
                .target(
                    rect,
                    ("look", name),
                    Sense::click(),
                    name,
                    &format!("{name}: colours of this window only, the sound stays the same."),
                )
                .on_hover_cursor(CursorIcon::PointingHand);
            if r.clicked() && look != self.m.look {
                self.hands.out.push(Action::ChooseLook(look));
            }
            let there = Colors::of(look);
            let p = self.ui.painter();
            p.circle(rect.center(), 8.0, there.bg, Stroke::new(1.0, c.muted));
            if look == self.m.look {
                p.circle_stroke(rect.center(), 11.5, Stroke::new(1.5, c.ink));
            }
            self.ring(&r, rect.shrink(1.0), 13.0);
        }
        open_guide.then_some(Wish::Guide)
    }

    /// The whole column.
    pub fn side(&mut self, rect: Rect, meters: &Meters) -> Option<Wish> {
        if self.m.app.is_some() {
            return self.app_side(rect, meters);
        }
        let c = self.c;
        let (x, w) = (rect.left(), rect.width());
        // What the pieces below need without any air.
        let need = 24.0 + 112.0 + 24.0 + 74.0 + 24.0 + 56.0 + 24.0 + TARGET;
        let gap = ((rect.height() - need) / 5.0).clamp(10.0, 26.0);
        let mut y = rect.top();
        self.heading(pos2(x, y), "Speakers");
        if self.m.busy {
            self.write(
                pos2(x + w, y + 9.0),
                Align2::RIGHT_CENTER,
                "Updating",
                text(SMALL),
                c.muted,
            );
        }
        y += 24.0;
        if self.m.playing().is_some() {
            for (name, value) in ["Angle", "Height"].into_iter().zip(measured(self.m)) {
                let mid = y + TARGET * 0.5;
                self.write(pos2(x, mid), Align2::LEFT_CENTER, name, text(BODY), c.ink);
                self.write(
                    pos2(x + w, mid),
                    Align2::RIGHT_CENTER,
                    &value,
                    text(BODY),
                    c.muted,
                );
                y += TARGET;
            }
            let g = self.lines(FIXED, text(SMALL), c.muted, w);
            self.put(pos2(x, y + 4.0), Align2::LEFT_TOP, g);
            y += 56.0;
        } else {
            for (control, value) in [
                (Control::Angle, angle_text(self.m)),
                (Control::Height, height_text(self.m)),
            ] {
                self.slider(
                    Rect::from_min_size(pos2(x, y), vec2(w, 56.0)),
                    control,
                    &value,
                );
                y += 56.0;
            }
        }
        y += gap;
        self.heading(pos2(x, y), "You");
        y += 24.0;
        let wish = self.you(pos2(x, y), w);
        y += 74.0 + gap;
        self.heading(pos2(x, y), "Output");
        self.output_guard_pill(pos2(x, y), w);
        y += 24.0;
        let value = level_text(self.m);
        self.slider(
            Rect::from_min_size(pos2(x, y), vec2(w, 56.0)),
            Control::Level,
            &value,
        );
        y += 57.0;
        self.meters(pos2(x, y), w, meters);
        let guide = self.looks(pos2(x, rect.bottom() - TARGET), w);
        wish.or(guide)
    }
}
