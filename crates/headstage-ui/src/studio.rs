//! The studio picture inside an egui window, and the drawn picture that stands in for it.

use crate::Model;
use crate::scene::{OnScreen, Scene, SeatView};
use crate::theme::Colors;
use egui::{LayerId, Pos2, Rect, Shape, Stroke, StrokeKind, Ui, pos2, vec2};
use glow::HasContext;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

/// Speaker distance in the pictures while the real one is not known.
pub(crate) const USUAL_DISTANCE: f32 = 1.5;

/// The picture's numbers for a model.
pub(crate) fn scene(m: &Model) -> Scene {
    let mean = |[a, b]: [f32; 2]| (a + b) * 0.5;
    let usual = Scene::default();
    let room = m.playing();
    let known = |get: fn(&crate::Room) -> Option<f32>, or: f32| room.and_then(get).unwrap_or(or);
    let distance_m = known(|r| r.speaker_distance_m, USUAL_DISTANCE);
    Scene {
        angle_deg: mean(m.angles()),
        distance_m,
        height_m: distance_m * mean(m.heights()).to_radians().sin(),
        room_width: known(|r| r.width_m, usual.room_width),
        room_depth: known(|r| r.depth_m, usual.room_depth),
        room_height: known(|r| r.height_m, usual.room_height),
        ear_height: known(|r| r.ear_height_m, usual.ear_height),
        look: m.look,
        ..usual
    }
}

/// Where a speaker is in the window, in points.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Mark {
    pub center: Pos2,
    pub cabinet: Rect,
}

#[derive(Default)]
struct Inner {
    /// The context the view belongs to. A plugin window that is opened again gets a new one.
    gl: Option<Arc<glow::Context>>,
    view: Option<SeatView>,
    failed: Option<String>,
    drawn: Option<Scene>,
    /// The window is about to close: what the view holds goes, and nothing new is made.
    closing: bool,
}

#[derive(Clone, Default)]
pub(crate) struct Studio {
    inner: Arc<Mutex<Inner>>,
    /// Never try the 3D picture, and why.
    pub refused: Option<String>,
}

impl Studio {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Why the simple picture is shown, if it is.
    pub fn failed(&self) -> Option<String> {
        self.refused.clone().or_else(|| self.lock().failed.clone())
    }

    /// Another window may open: tries the 3D picture again.
    pub fn forgive(&self) {
        let mut inner = self.lock();
        inner.failed = None;
        inner.closing = false;
    }

    /// From now on, `free` frees what the 3D picture holds, and `paint` draws nothing.
    pub fn close(&self) {
        self.lock().closing = true;
    }

    pub fn holds_nothing(&self) -> bool {
        self.lock().view.is_none()
    }

    /// Frees the OpenGL objects if the window is closing. Only a callback of the painter has the
    /// context that they belong to, so this has to be part of a frame.
    pub fn free(&self, ctx: &egui::Context) {
        let wanted = {
            let inner = self.lock();
            inner.closing && inner.view.is_some()
        };
        if !wanted {
            return;
        }
        let inner = Arc::clone(&self.inner);
        let free = egui_glow::CallbackFn::new(move |_, painter| {
            let mut inner = inner.lock().unwrap_or_else(PoisonError::into_inner);
            inner.destroy(painter.gl());
        });
        ctx.layer_painter(LayerId::background())
            .add(egui::PaintCallback {
                rect: ctx.screen_rect(),
                callback: Arc::new(free),
            });
    }

    pub fn paint(&self, ui: &Ui, rect: Rect, scene: Scene) {
        let inner = Arc::clone(&self.inner);
        let ctx = ui.ctx().clone();
        let draw = egui_glow::CallbackFn::new(move |info, painter| {
            let v = info.viewport_in_pixels();
            let at = [v.left_px, v.from_bottom_px, v.width_px, v.height_px];
            let mut inner = inner.lock().unwrap_or_else(PoisonError::into_inner);
            if inner.draw(painter.gl(), &scene, at) {
                ctx.request_repaint();
            }
        });
        ui.painter().add(egui::PaintCallback {
            rect,
            callback: Arc::new(draw),
        });
    }

    /// Left and right speaker.
    pub fn place(&self, scene: &Scene, rect: Rect, simple: bool, scale: f32) -> [Mark; 2] {
        if simple {
            return simple_place(scene, rect);
        }
        let px = |v: f32| (v * scale).round() as i32;
        let size = [px(rect.width()).max(1), px(rect.height()).max(1)];
        let at = |p: [f32; 2]| rect.min + vec2(p[0], p[1]) / scale;
        SeatView::place(scene, size).map(
            |OnScreen {
                 center, cabinet, ..
             }| Mark {
                center: at(center),
                cabinet: Rect::from_min_max(
                    at([cabinet[0], cabinet[1]]),
                    at([cabinet[2], cabinet[3]]),
                ),
            },
        )
    }
}

impl Inner {
    /// Returns whether the window has to be drawn again.
    fn draw(&mut self, gl: &Arc<glow::Context>, scene: &Scene, at: [i32; 4]) -> bool {
        if !self.gl.as_ref().is_some_and(|old| Arc::ptr_eq(old, gl)) {
            // The old context is gone, and nothing can be freed in it any more.
            *self = Self {
                gl: Some(Arc::clone(gl)),
                ..Self::default()
            };
        }
        if self.failed.is_some() || self.closing {
            return false;
        }
        match self.try_draw(gl, scene, at) {
            Ok(settled) => !settled,
            Err(why) => {
                self.destroy(gl);
                self.failed = Some(why);
                true
            }
        }
    }

    /// Frees the view, if it belongs to `gl`, which must be current.
    fn destroy(&mut self, gl: &Arc<glow::Context>) {
        if self.gl.as_ref().is_some_and(|own| Arc::ptr_eq(own, gl)) {
            if let Some(view) = self.view.take() {
                // SAFETY: the view was made with this context, which is current here.
                unsafe { view.destroy(gl) };
            }
            self.drawn = None;
        }
    }

    fn try_draw(
        &mut self,
        gl: &glow::Context,
        scene: &Scene,
        at: [i32; 4],
    ) -> Result<bool, String> {
        // SAFETY: egui_glow calls this with its context current, and `view` is only ever used
        // with the context it was made with.
        unsafe {
            let view = match &mut self.view {
                Some(view) => view,
                none => {
                    let v = gl.version();
                    if v.is_embedded || (v.major, v.minor) < (3, 2) {
                        return Err(format!("OpenGL {}.{} is too old", v.major, v.minor));
                    }
                    none.insert(SeatView::new(gl)?)
                }
            };
            let begun = (!view.times_itself() && self.drawn != Some(*scene)).then(|| {
                gl.finish();
                Instant::now()
            });
            let frame = view.draw(gl, scene, at)?;
            if let Some(begun) = begun {
                gl.finish();
                view.report_ms(begun.elapsed().as_secs_f32() * 1000.0);
            }
            self.drawn = Some(*scene);
            Ok(frame.settled)
        }
    }
}

fn simple_place(scene: &Scene, rect: Rect) -> [Mark; 2] {
    let (w, h) = (rect.width(), rect.height());
    let rise = (scene.height_m / scene.distance_m).clamp(-0.45, 0.6);
    let side = scene.angle_deg.clamp(10.0, 80.0).to_radians().sin() * 0.42 * w;
    let wide = (w * 0.08).min(h * 0.115);
    [-1.0, 1.0].map(|s| {
        let c = pos2(
            rect.center().x + s * side,
            rect.top() + h * (0.50 - 0.52 * rise),
        );
        Mark {
            center: c,
            cabinet: Rect::from_center_size(c, vec2(wide, wide * 1.75)),
        }
    })
}

/// A room with two speakers in a few lines.
pub(crate) fn simple_picture(ui: &Ui, rect: Rect, c: &Colors, marks: &[Mark; 2]) {
    let p = ui.painter().with_clip_rect(rect);
    let line = Stroke::new(1.0, c.stage_line);
    let wall = Rect::from_min_max(
        rect.lerp_inside(vec2(0.15, 0.17)),
        rect.lerp_inside(vec2(0.85, 0.73)),
    );
    p.rect_filled(rect, 8.0, c.stage);
    p.rect_filled(wall, 0.0, c.stage_line.gamma_multiply(0.45));
    let floor = |x0: f32, x1: f32, color| {
        p.add(Shape::convex_polygon(
            vec![
                pos2(wall.left() + wall.width() * x0, wall.bottom()),
                pos2(wall.left() + wall.width() * x1, wall.bottom()),
                pos2(rect.left() + rect.width() * (x1 * 1.6 - 0.3), rect.bottom()),
                pos2(rect.left() + rect.width() * (x0 * 1.6 - 0.3), rect.bottom()),
            ],
            color,
            Stroke::NONE,
        ));
    };
    floor(0.0, 1.0, c.knob_edge.gamma_multiply(0.7));
    for i in 0..=8 {
        let x = i as f32 / 8.0;
        p.line_segment(
            [
                pos2(wall.left() + wall.width() * x, wall.bottom()),
                pos2(rect.left() + rect.width() * (x * 1.6 - 0.3), rect.bottom()),
            ],
            line,
        );
    }
    for (a, b) in [
        (wall.left_top(), rect.left_top()),
        (wall.right_top(), rect.right_top()),
    ] {
        p.line_segment([a, b], line);
    }
    p.rect_stroke(wall, 0.0, line, StrokeKind::Middle);
    for m in marks {
        let b = m.cabinet;
        let foot = rect.top() + rect.height() * 0.90;
        let half = b.width() * 0.09;
        if b.bottom() < foot {
            p.rect_filled(
                Rect::from_min_max(
                    pos2(b.center().x - half, b.bottom()),
                    pos2(b.center().x + half, foot),
                ),
                0.0,
                c.track,
            );
            p.add(egui::epaint::EllipseShape::filled(
                pos2(b.center().x, foot),
                vec2(b.width() * 0.6, b.width() * 0.15),
                c.track,
            ));
        }
        p.rect(
            b,
            3.0,
            c.knob,
            Stroke::new(1.5, c.stage_muted),
            StrokeKind::Inside,
        );
        let at = |y: f32| pos2(b.center().x, b.top() + b.height() * y);
        p.circle_filled(at(0.22), b.width() * 0.13, c.stage_ink);
        p.circle(
            at(0.64),
            b.width() * 0.36,
            c.track,
            Stroke::new(1.5, c.stage_muted),
        );
        p.circle_filled(at(0.64), b.width() * 0.11, c.knob);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_window_can_be_kept_by_a_plugin() {
        fn kept<T: Send + Sync>() {}
        kept::<crate::Window>();
    }
}
