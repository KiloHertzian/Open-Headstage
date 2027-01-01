//! The speakers and the listener from above, to scale.

use crate::Control;
use crate::seat::{SIDES, spread};
use crate::side::fixed_tip;
use crate::studio::USUAL_DISTANCE;
use crate::theme::{BODY, SMALL, bold, text};
use crate::widgets::{Kit, Spec, degrees, number, show_tip};
use egui::epaint::EllipseShape;
use egui::{
    Align2, CursorIcon, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Vec2, pos2, vec2,
};

/// The listener sits this far down the room, the same as in the studio picture.
const SEAT: f32 = 0.611;
/// A cabinet, seen from above, in metres.
const CABINET: f32 = 0.27;
/// Air between a speaker and a wall.
const AIR: f32 = 0.3;

struct Map {
    /// Between the ears.
    head: Pos2,
    /// Points per metre.
    scale: f32,
    distance: f32,
    room: Option<Rect>,
}

/// Points. Not to scale where that would be too small or too large to use.
fn cabinet(map: &Map, size: f32) -> f32 {
    (map.scale * CABINET).clamp(14.0, 34.0 * size.max(1.0))
}

impl Kit<'_> {
    /// `rect` is the whole stage. A small plan has no words.
    pub fn plan(&mut self, rect: Rect, small: bool) {
        self.ui.painter().rect_filled(rect, 8.0, self.c.stage);
        let map = self.map(rect, small);
        let size = if small {
            0.6
        } else {
            (rect.height() / 620.0).clamp(1.0, 1.35)
        };
        self.plan_drawing(&map, size);
        if self.m.silent_speakers() {
            self.dim(rect);
        }
        self.plan_speakers(&map, rect, size, small);
        if !small {
            self.plan_captions(rect);
        }
    }

    fn map(&self, rect: Rect, small: bool) -> Map {
        let room = self.m.playing();
        let distance = room
            .and_then(|r| r.speaker_distance_m)
            .unwrap_or(USUAL_DISTANCE);
        let inside = if small {
            rect.shrink(14.0)
        } else {
            Rect::from_min_max(rect.min + vec2(28.0, 24.0), rect.max - vec2(28.0, 58.0))
        };
        if let Some((w, d)) = room.and_then(|r| r.width_m.zip(r.depth_m)) {
            let scale = (inside.width() / w).min(inside.height() / d);
            let walls = Rect::from_center_size(inside.center(), vec2(w, d) * scale);
            // Never draw a speaker in or behind a wall.
            let (sin, cos) = self.m.angles()[0].to_radians().sin_cos();
            let ahead = (SEAT * d - AIR) / cos.max(0.05);
            let aside = (w * 0.5 - AIR) / sin.abs().max(0.05);
            return Map {
                head: pos2(walls.center().x, walls.top() + walls.height() * SEAT),
                scale,
                distance: distance.min(ahead).min(aside).max(0.3),
                room: Some(walls),
            };
        }
        // Nothing but a half circle to put the speakers on.
        let (edge, above) = if small { (26.0, 26.0) } else { (84.0, 62.0) };
        let radius = (inside.width() * 0.5 - edge).min(inside.height() - above - 26.0);
        let spare = inside.height() - above - 26.0 - radius;
        Map {
            head: pos2(inside.center().x, inside.bottom() - 26.0 - spare * 0.5),
            scale: radius / distance,
            distance,
            room: None,
        }
    }

    /// Signed angles, negative to the left.
    fn directions(&self) -> [f32; 2] {
        let [l, r] = self.m.angles();
        [-l, r].map(f32::to_radians)
    }

    fn plan_drawing(&self, map: &Map, size: f32) {
        let c = self.c;
        let p = self.ui.painter();
        let radius = map.distance * map.scale;
        let along = |a: f32, r: f32| map.head + vec2(a.sin(), -a.cos()) * r;
        let faint = Stroke::new(1.0, c.line);
        match map.room {
            Some(walls) => {
                p.rect(
                    walls,
                    0.0,
                    c.ink.gamma_multiply(0.03),
                    Stroke::new(3.0 * size.max(0.7), c.ink),
                    StrokeKind::Middle,
                );
            }
            None => {
                let arc = (-90..=90).step_by(3);
                p.add(Shape::line(
                    arc.map(|d| along((d as f32).to_radians(), radius))
                        .collect(),
                    faint,
                ));
                for d in (-90..=90).step_by(10) {
                    let a = (d as f32).to_radians();
                    let long = if d % 30 == 0 { 9.0 } else { 5.0 };
                    let color = if d % 30 == 0 { c.muted } else { c.line };
                    p.line_segment(
                        [
                            along(a, radius + 24.0 * size),
                            along(a, radius + (24.0 + long) * size),
                        ],
                        Stroke::new(1.0, color),
                    );
                }
            }
        }
        // Straight ahead, and the angle on both sides of it.
        p.add(Shape::dashed_line(
            &[along(0.0, 26.0 * size), along(0.0, radius * 0.62)],
            Stroke::new(1.0, c.muted),
            4.0,
            4.0,
        ));
        for a in self.directions() {
            let steps = 16;
            let arc = (0..=steps).map(|i| along(a * i as f32 / steps as f32, radius * 0.42));
            p.add(Shape::line(arc.collect(), Stroke::new(1.2, c.muted)));
        }
        let ear = 12.0 * size;
        for (side, a) in self.directions().into_iter().enumerate() {
            let from = along(a, radius);
            for (to, color) in [(0, c.left), (1, c.right)] {
                let end = map.head + vec2([-ear, ear][to], 0.0);
                let width = if to == side { 4.0 } else { 1.8 };
                p.line_segment([from, end], Stroke::new(width * size.max(0.75), color));
            }
        }
        for a in self.directions() {
            self.plan_cabinet(along(a, radius), a, cabinet(map, size));
        }
        for (x, color) in [(-ear, c.left), (ear, c.right)] {
            p.circle_filled(map.head + vec2(x, 0.0), 4.5 * size, color);
        }
        p.add(Shape::convex_polygon(
            [(-4.5, -11.0), (0.0, -19.5), (4.5, -11.0)]
                .map(|(x, y)| map.head + vec2(x, y) * size)
                .to_vec(),
            c.ink,
            Stroke::NONE,
        ));
        p.add(EllipseShape::filled(
            map.head,
            vec2(11.0, 14.0) * size,
            c.ink,
        ));
    }

    fn plan_cabinet(&self, at: Pos2, a: f32, w: f32) {
        let c = self.c;
        let right = vec2(a.cos(), a.sin());
        let back = vec2(a.sin(), -a.cos());
        let q = |x: f32, y: f32| at + right * x * w + back * y * w;
        let p = self.ui.painter();
        p.add(Shape::convex_polygon(
            vec![q(-0.5, 0.0), q(0.5, 0.0), q(0.5, 1.0), q(-0.5, 1.0)],
            c.ink,
            Stroke::NONE,
        ));
        p.line_segment(
            [q(-0.36, 0.14), q(0.36, 0.14)],
            Stroke::new(w * 0.1, c.stage),
        );
    }

    fn plan_speakers(&mut self, map: &Map, rect: Rect, size: f32, small: bool) {
        let radius = map.distance * map.scale;
        let fixed = self.m.fixed();
        let wide = cabinet(map, size);
        let body = wide * 0.5;
        let size = if small { 36.0 } else { 48.0 * size };
        let dirs = self.directions();
        let along = |a: f32, r: f32| map.head + vec2(a.sin(), -a.cos()) * r;
        let mut areas =
            dirs.map(|a| Rect::from_center_size(along(a, radius + body), Vec2::splat(size)));
        let [l, r] = areas;
        if l.intersects(r) {
            let mid = (l.center().x + r.center().x) * 0.5;
            let turn = if dirs[0] <= dirs[1] { 1.0 } else { -1.0 };
            let half = vec2(size * 0.5 + 1.0, 0.0) * turn;
            areas = [
                Rect::from_center_size(pos2(mid, l.center().y) - half, l.size()),
                Rect::from_center_size(pos2(mid, r.center().y) + half, r.size()),
            ];
        }
        for (side, area) in areas.into_iter().enumerate() {
            if fixed {
                let id = self.ui.id().with(("measured plan speaker", side));
                let r = self.ui.interact(area, id, Sense::hover());
                show_tip(self.ui, &r, fixed_tip(self.m));
                continue;
            }
            let r = self
                .target(
                    area,
                    ("plan speaker", side),
                    Sense::click_and_drag(),
                    &format!("{} speaker", SIDES[side]),
                    "Drag around your head to change the angle. Double click to put angle and \
                     height back.",
                )
                .on_hover_cursor(CursorIcon::Grab);
            self.plan_drag(&r, side, map.head, dirs[side]);
            self.speaker_inputs(&r, side);
            if r.hovered() || r.dragged() {
                self.ui.painter().circle_stroke(
                    area.center(),
                    size * 0.5,
                    Stroke::new(1.5, self.c.muted),
                );
            }
            self.ring(&r, area, size * 0.5);
        }
        if small || (self.m.app.is_some() && self.m.playing().is_none()) {
            return;
        }
        let labels = [0, 1].map(|side| self.speaker_label(side, false));
        let mut boxes = [0, 1].map(|side| {
            let s = labels[side].size() + vec2(8.0, 4.0);
            let d = along(dirs[side], 1.0) - map.head;
            // Outside the target, however the text lies to it.
            let reach = size * 0.5 + 4.0;
            let c = areas[side].center();
            let x = if d.x.abs() < 0.35 {
                [-1.0, 1.0][side] * (s.x * 0.5 + 3.0)
            } else {
                d.x.signum() * (s.x * 0.5 + reach * d.x.abs() - 6.0).max(0.0)
            };
            Rect::from_center_size(c + vec2(x, -(reach + s.y * 0.5)), s)
        });
        spread(&mut boxes, rect.shrink(8.0));
        for (r, g) in boxes.into_iter().zip(labels) {
            self.ui
                .painter()
                .rect_filled(r, 4.0, self.c.stage.gamma_multiply(0.86));
            self.put(r.center(), Align2::CENTER_CENTER, g);
        }
    }

    fn plan_drag(&mut self, r: &Response, side: usize, head: Pos2, now: f32) {
        let Some(p) = r.interact_pointer_pos().filter(|_| r.dragged()) else {
            return self.released(r);
        };
        let angle = |p: Pos2| (p.x - head.x).atan2(head.y - p.y);
        let origin = self.ui.input(|i| i.pointer.press_origin()).unwrap_or(p);
        let off = self.grab(r, || vec2(angle(origin) - now, 0.0)).x;
        let outward = [-1.0, 1.0][side];
        let v = (angle(p) - off).to_degrees() * outward;
        let fine = self.ui.input(|i| i.modifiers.shift);
        let v = Spec::of(Control::Angle).round(v, fine);
        self.hands.drag(self.m, Control::Angle, v);
        self.ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    }

    fn plan_captions(&self, rect: Rect) {
        let c = self.c;
        // The key to the two colours, bottom right.
        let mut x = rect.right() - 16.0;
        let y = rect.bottom() - 24.0;
        for (name, color) in [("Right ear", c.right), ("Left ear", c.left)] {
            let r = self.write(pos2(x, y), Align2::RIGHT_CENTER, name, bold(BODY), color);
            x = r.left() - 18.0;
        }
        let m = self.m;
        let note = match m.playing() {
            Some(room) => {
                let mut s = match (room.width_m, room.depth_m) {
                    (Some(w), Some(d)) => format!(
                        "{}{} m wide, {} m deep. ",
                        if room.rough_size { "About " } else { "" },
                        number(w, 2),
                        number(d, 2)
                    ),
                    _ => "The size of this studio is not recorded. ".into(),
                };
                s += if room.speaker_distance_m.is_some() {
                    "Where the listener sat is not recorded."
                } else {
                    "Where the listener and the speakers stood is not recorded."
                };
                s
            }
            None if m.app.is_some() => "Seen from above. Illustration.".into(),
            None => format!(
                "Seen from above. The middle is 0°, each long mark is {}.",
                degrees(30.0)
            ),
        };
        let g = self.lines(&note, text(SMALL), c.muted, x - rect.left() - 34.0);
        self.put(pos2(rect.left() + 16.0, y), Align2::LEFT_CENTER, g);
    }
}
