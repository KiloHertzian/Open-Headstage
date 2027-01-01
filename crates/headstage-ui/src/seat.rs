//! The speakers as seen from the listening chair.

use crate::side::fixed_tip;
use crate::studio::{Mark, Studio, scene, simple_picture};
use crate::theme::{BODY, SMALL, bold, text};
use crate::widgets::{Kit, Spec, degrees, number, show_tip};
use crate::{Control, Model};
use egui::epaint::Mesh;
use egui::text::{LayoutJob, TextFormat};
use egui::{Align2, CursorIcon, Galley, Pos2, Rect, Response, Sense, Shape, Stroke, pos2, vec2};
use std::sync::Arc;

pub(crate) const SIDES: [&str; 2] = ["Left", "Right"];

/// The value in `lo..=hi` where a rising function reaches `target`.
fn solve(lo: f32, hi: f32, target: f32, f: impl Fn(f32) -> f32) -> f32 {
    let (mut lo, mut hi) = (lo, hi);
    for _ in 0..14 {
        let mid = (lo + hi) * 0.5;
        if f(mid) < target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) * 0.5
}

/// The model with both speakers at one angle and height.
fn with(m: &Model, angle: f32, height: f32) -> Model {
    let mut m = m.clone();
    m.set(Control::Angle, angle);
    m.set(Control::Height, height);
    m
}

struct View<'a> {
    studio: &'a Studio,
    rect: Rect,
    simple: bool,
    scale: f32,
}

impl View<'_> {
    fn marks(&self, m: &Model) -> [Mark; 2] {
        self.studio
            .place(&scene(m), self.rect, self.simple, self.scale)
    }

    /// Lowest and highest speaker the picture can show, in whole degrees.
    fn heights(&self, m: &Model) -> (f32, f32) {
        let angle = m.value(Control::Angle);
        let y = |h: f32| -self.marks(&with(m, angle, h))[1].center.y;
        let (low, high) = (y(-45.0) + 0.5, y(45.0) - 0.5);
        (
            solve(-45.0, 0.0, low, y).ceil(),
            solve(0.0, 45.0, high, y).floor(),
        )
    }
}

impl Kit<'_> {
    /// Wheel, keys and double click on a speaker.
    pub fn speaker_inputs(&mut self, r: &Response, side: usize) {
        let m = self.m;
        let (angle, height) = (Spec::of(Control::Angle), Spec::of(Control::Height));
        let step = |spec: &Spec, n: f32, fine: bool| {
            let v = m.value(spec.control) + if fine { n * 0.1 } else { n };
            (n != 0.0).then(|| spec.round(v, fine))
        };
        let outward = [-1.0, 1.0][side];
        let notches = self.notches(r);
        let fine = self.ui.input(|i| i.modifiers.shift);
        if let Some(v) = step(&angle, notches, fine) {
            self.hands.once(m, Control::Angle, v);
        }
        if let Some(([x, y], fine)) = self.arrows(r) {
            if let Some(v) = step(&angle, x * outward, fine) {
                self.hands.once(m, Control::Angle, v);
            }
            if let Some(v) = step(&height, y, fine) {
                self.hands.once(m, Control::Height, v);
            }
        }
        if r.double_clicked() {
            for control in [Control::Angle, Control::Height] {
                self.hands.once(m, control, control.range().2);
            }
        }
    }

    /// "Left 30°, 10° up"
    pub fn speaker_label(&self, side: usize, short: bool) -> Arc<Galley> {
        let c = self.c;
        let room = self.m.playing();
        let mut say = String::new();
        if room.is_none_or(|r| r.speaker_angle_deg.is_some()) {
            let about = if room.is_some_and(|r| r.rough_angle) {
                "about "
            } else {
                ""
            };
            say = format!(" {about}{}", degrees(self.m.angles()[side]));
        }
        let h = self.m.heights()[side];
        if number(h, 1) != "0" && !short {
            let way = if h > 0.0 { "up" } else { "down" };
            say += &format!(", {} {way}", degrees(h.abs()));
        }
        if let Some(d) = room.and_then(|r| r.speaker_distance_m) {
            say += &format!(", {} m", number(d, 1));
        }
        let mut job = LayoutJob::default();
        job.append(SIDES[side], 0.0, TextFormat::simple(bold(BODY), c.ink));
        job.append(&say, 0.0, TextFormat::simple(text(BODY), c.ink));
        self.ui.fonts(|f| f.layout_job(job))
    }

    fn pill(&self, rect: Rect) {
        self.ui
            .painter()
            .rect_filled(rect, 6.0, self.c.stage.gamma_multiply(0.86));
    }

    pub fn seat(&mut self, rect: Rect, studio: &Studio) {
        let m = self.m;
        let scale = self.ui.ctx().pixels_per_point();
        let why = studio.failed();
        let view = View {
            studio,
            rect,
            simple: why.is_some(),
            scale,
        };
        let now = scene(m);
        let marks = view.marks(m);
        if why.is_some() {
            simple_picture(self.ui, rect, &self.c, &marks);
        } else {
            self.ui.painter().rect_filled(rect, 8.0, self.c.stage);
            studio.paint(self.ui, rect, now);
        }
        if m.silent_speakers() {
            self.dim(rect);
        }
        self.round_corners(rect);

        let note = match why {
            Some(_) => "This computer cannot draw the studio, so this is a simple picture. The \
                        sound is the same."
                .into(),
            None => self.seat_note(&view),
        };
        let g = self.lines(&note, text(SMALL), self.c.muted, rect.width() - 48.0);
        let size = g.size() + vec2(20.0, 12.0);
        let at = Rect::from_min_size(rect.left_bottom() + vec2(12.0, -12.0 - size.y), size);
        self.pill(at);
        self.put(at.min + vec2(10.0, 6.0), Align2::LEFT_TOP, g);
        if let Some(why) = why {
            let id = self.ui.id().with("why simple");
            let r = self.ui.interact(at, id, Sense::hover());
            show_tip(self.ui, &r, &why);
        }

        self.seat_speakers(&view, marks);
    }

    fn seat_note(&self, view: &View) -> String {
        let m = self.m;
        if let Some(room) = m.playing() {
            let mut s = "Illustration, not a photo of this studio.".to_owned();
            if room.speaker_distance_m.is_none() {
                s += " How far away the speakers stood is not recorded.";
            }
            return s;
        }
        if m.silent_speakers() || m.response.is_none() {
            // No speaker is heard. What is heard stands under the picture.
            return "Illustration.".into();
        }
        let [a, b] = m.angles();
        let [low, high] = m.heights();
        let (angle, height) = (m.value(Control::Angle), m.value(Control::Height));
        if a != b || low != high {
            return "Illustration. Your two speakers are set differently; the picture shows \
                    the middle of both."
                .into();
        }
        let edge = angle.clamp(10.0, 80.0);
        if angle != edge {
            return format!(
                "Illustration. The picture stops at {}, the sound does not.",
                degrees(edge)
            );
        }
        let (low, high) = view.heights(m);
        if height < low || height > high {
            return format!(
                "Illustration. The picture stops at {} {}, the sound does not.",
                degrees(if height < low { low.abs() } else { high }),
                if height < low { "down" } else { "up" }
            );
        }
        "Illustration. You hear the speakers' angle and height, but no room.".into()
    }

    fn seat_speakers(&mut self, view: &View, marks: [Mark; 2]) {
        let m = self.m;
        let rect = view.rect;
        let mut areas = marks.map(|k| {
            let grown = k.cabinet.expand(6.0);
            Rect::from_center_size(grown.center(), grown.size().max(vec2(44.0, 44.0)))
                .intersect(rect)
        });
        let middle = rect.center().x;
        areas[0].max.x = areas[0].max.x.min(middle);
        areas[1].min.x = areas[1].min.x.max(middle);

        let fixed = m.fixed();
        for side in 0..2 {
            if fixed {
                let id = self.ui.id().with(("measured speaker", side));
                let r = self.ui.interact(areas[side], id, Sense::hover());
                show_tip(self.ui, &r, fixed_tip(m));
                continue;
            }
            let name = format!("{} speaker", SIDES[side]);
            let r = self
                .target(
                    areas[side],
                    ("seat speaker", side),
                    Sense::click_and_drag(),
                    &name,
                    "Drag sideways to change the angle, up or down to change the height. \
                     Double click to put both back.",
                )
                .on_hover_cursor(CursorIcon::Grab);
            self.seat_drag(&r, side, view, &marks);
            self.speaker_inputs(&r, side);
            if r.hovered() || r.dragged() {
                self.ui.painter().rect_stroke(
                    areas[side],
                    6.0,
                    Stroke::new(1.5, self.c.ink.gamma_multiply(0.7)),
                    egui::StrokeKind::Inside,
                );
            }
            self.ring(&r, areas[side], 6.0);
        }

        if m.app.is_some() && m.playing().is_none() {
            // Nobody hears them, so they have no angle to speak of.
            return;
        }
        let labels = [0, 1].map(|side| self.speaker_label(side, false));
        let mut boxes = [0, 1].map(|side| {
            let size = labels[side].size() + vec2(16.0, 10.0);
            let area = areas[side];
            let x = marks[side].cabinet.center().x;
            let mut r = Rect::from_center_size(pos2(x, area.top() - 4.0 - size.y * 0.5), size);
            if r.top() < rect.top() + 8.0 {
                r = r.translate(vec2(0.0, area.bottom() + 4.0 - r.top()));
            }
            r
        });
        spread(&mut boxes, rect.shrink(8.0));
        for (r, g) in boxes.into_iter().zip(labels) {
            self.pill(r);
            self.put(r.center(), Align2::CENTER_CENTER, g);
        }
    }

    fn seat_drag(&mut self, r: &Response, side: usize, view: &View, marks: &[Mark; 2]) {
        let m = self.m;
        let Some(p) = r.interact_pointer_pos().filter(|_| r.dragged()) else {
            return self.released(r);
        };
        let origin = self.ui.input(|i| i.pointer.press_origin()).unwrap_or(p);
        let off = self.grab(r, || origin - marks[side].center);
        let aim = p - off;
        let moved = (p - origin).abs();
        let [turn, lift] = [
            self.hands.is_held(Control::Angle) || moved.x > 3.0,
            self.hands.is_held(Control::Height) || moved.y > 8.0,
        ];
        let (mut angle, mut height) = (m.value(Control::Angle), m.value(Control::Height));
        let (low, high) = view.heights(m);
        let outward = [-1.0, 1.0][side];
        // Moving one way also moves the picture a little the other way, so go round twice.
        for _ in 0..2 {
            if turn {
                angle = solve(10.0, 80.0, aim.x * outward, |a| {
                    view.marks(&with(m, a, height))[side].center.x * outward
                });
            }
            if lift {
                height = solve(low, high, -aim.y, |h| {
                    -view.marks(&with(m, angle, h))[side].center.y
                });
            }
        }
        let fine = self.ui.input(|i| i.modifiers.shift);
        for (go, control, v) in [
            (turn, Control::Angle, angle),
            (lift, Control::Height, height),
        ] {
            if go {
                let v = Spec::of(control).round(v, fine);
                self.hands.drag(m, control, v);
            }
        }
        self.ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    }

    /// Shows that a picture is not what is heard now.
    pub fn dim(&self, rect: Rect) {
        self.ui
            .painter()
            .rect_filled(rect, 8.0, self.c.stage.gamma_multiply(0.62));
    }

    /// The studio is painted with square corners. Cover them.
    fn round_corners(&self, rect: Rect) {
        // `c` holds stage colours here; the page behind the stage has its own.
        let page = crate::theme::Colors::of(self.m.look).bg;
        let r = 8.0;
        for (corner, dx, dy) in [
            (rect.left_top(), 1.0, 1.0),
            (rect.right_top(), -1.0, 1.0),
            (rect.right_bottom(), -1.0, -1.0),
            (rect.left_bottom(), 1.0, -1.0),
        ] {
            let mid = corner + vec2(dx, dy) * r;
            let arc: Vec<Pos2> = (0..=8)
                .map(|i| {
                    let (s, c) = (i as f32 / 8.0 * std::f32::consts::FRAC_PI_2).sin_cos();
                    mid - vec2(dx * s, dy * c) * r
                })
                .collect();
            let mut mesh = Mesh::default();
            mesh.colored_vertex(corner - vec2(dx, dy), page);
            for p in &arc {
                mesh.colored_vertex(*p, page);
            }
            for i in 1..=8 {
                mesh.add_triangle(0, i, i + 1);
            }
            let p = self.ui.painter();
            p.add(Shape::mesh(mesh));
            p.add(Shape::line(arc, Stroke::new(1.0, page)));
        }
    }
}

/// Keeps two labels inside `area` and beside each other.
pub(crate) fn spread(boxes: &mut [Rect; 2], area: Rect) {
    for r in boxes.iter_mut() {
        let low = area.min - r.min;
        let high = area.max - r.max;
        *r = r.translate(vec2(
            0f32.max(low.x).min(high.x.max(low.x)),
            0f32.max(low.y).min(high.y.max(low.y)),
        ));
    }
    let [a, b] = *boxes;
    if !a.expand(3.0).intersects(b) {
        return;
    }
    // The one further left goes left, the left speaker if there is no difference.
    let first = usize::from(b.center().x < a.center().x);
    let (l, r) = (boxes[first], boxes[1 - first]);
    let mid = ((l.center().x + r.center().x) * 0.5).clamp(
        area.left() + l.width() + 3.0,
        area.right() - r.width() - 3.0,
    );
    boxes[first] = l.translate(vec2(mid - 3.0 - l.right(), 0.0));
    boxes[1 - first] = r.translate(vec2(mid + 3.0 - r.left(), 0.0));
}
