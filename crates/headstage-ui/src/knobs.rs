//! The same controls as large knobs, with both pictures above them.

use crate::Control;
use crate::ears::Sticks;
use crate::side::{Meters, Wish, angle_text, height_text, level_text, measured};
use crate::theme::{SMALL, text};
use crate::widgets::{Kit, TARGET};
use egui::{Align2, Rect, Stroke, pos2, vec2};

/// Height of the part with the knobs.
pub(crate) const PANEL: f32 = 208.0;

impl Kit<'_> {
    pub fn small_pictures(&mut self, rect: Rect, speaker: &mut usize, cache: &mut Option<Sticks>) {
        let w = (rect.width() * 0.30).clamp(250.0, rect.height().max(250.0) * 1.1);
        let (plan, ears) = rect.split_left_right_at_x(rect.left() + w);
        let mut stage = self.on_stage();
        stage.plan(plan, true);
        stage.ears(ears.with_min_x(ears.left() + 16.0), true, speaker, cache);
    }

    pub fn knob_panel(&mut self, rect: Rect, meters: &Meters) -> Option<Wish> {
        if self.m.app.is_some() {
            return self.app_panel(rect, meters);
        }
        let c = self.c;
        let side = 300f32.min(rect.width() * 0.32);
        let knobs = rect.with_max_x(rect.right() - side - 28.0);
        let radius = ((rect.height() - 118.0) * 0.5).clamp(40.0, 54.0);
        let y = rect.top() + radius + 14.0;
        let third = knobs.width() / 3.0;
        let x = |i: f32| knobs.left() + third * (i + 0.5);
        let fixed = self.m.playing().is_some();
        let [angle, height] = if fixed {
            measured(self.m)
        } else {
            [angle_text(self.m), height_text(self.m)]
        };
        self.knob(pos2(x(0.0), y), radius, Control::Angle, &angle, fixed);
        self.knob(pos2(x(1.0), y), radius, Control::Height, &height, fixed);
        let level = level_text(self.m);
        self.knob(pos2(x(2.0), y), radius, Control::Level, &level, false);

        let caption = y + radius + 82.0;
        let group = |x: f32, s: &str, width: f32| {
            let g = self.lines(s, text(SMALL), c.muted, width);
            self.put(pos2(x, caption), Align2::CENTER_TOP, g);
        };
        if fixed {
            group(x(0.5), "Fixed by this measured studio", third * 1.9);
        } else {
            group(x(0.5), "Speakers", third);
        }
        group(x(2.0), "Output", third);
        for x in [knobs.left() + third * 2.0, knobs.right() + 4.0] {
            self.ui.painter().vline(
                x,
                (rect.top() + 6.0)..=rect.bottom(),
                Stroke::new(1.0, c.line),
            );
        }

        let x = rect.right() - side;
        self.heading(pos2(x, rect.top()), "You");
        let wish = self.you(pos2(x, rect.top() + 24.0), side);
        let y = rect.top() + 24.0 + 74.0;
        let gap = ((rect.height() - 98.0 - 48.0 - TARGET) / 3.0).clamp(4.0, 22.0);
        self.heading(pos2(x, y + gap), "Meters");
        self.output_guard_pill(pos2(x, y + gap), side);
        self.meters(pos2(x, y + gap + 24.0), side, meters);
        let guide = self.looks(
            pos2(x, (y + 2.0 * gap + 48.0).max(rect.bottom() - TARGET)),
            side,
        );
        if self.m.busy {
            self.write(
                pos2(x + side, rect.top() + 9.0),
                Align2::RIGHT_CENTER,
                "Updating",
                text(SMALL),
                c.muted,
            );
        }
        wish.or(guide)
    }
}

/// The dials' part of a stage and the panel under it.
pub(crate) fn split(rect: Rect) -> (Rect, Rect) {
    let spare = (rect.height() - 468.0).max(0.0);
    let panel = PANEL + (spare * 0.25).min(40.0);
    (
        rect.with_max_y(rect.bottom() - panel - 20.0),
        Rect::from_min_size(
            pos2(rect.left(), rect.bottom() - panel),
            vec2(rect.width(), panel),
        ),
    )
}
