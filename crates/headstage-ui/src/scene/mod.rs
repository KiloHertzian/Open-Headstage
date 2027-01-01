//! Seat view: two walnut monitors in an evening control room, seen from the listening chair.
//!
//! `SeatView::draw` paints one `Scene` into whatever framebuffer is bound. The first call after a
//! change already shows the full picture; the next few calls smooth its edges, and after that a
//! call only copies the finished picture. Needs OpenGL 3.2 core.

// The GL calls all sit in unsafe functions; a block around each would say nothing new.
#![allow(unsafe_op_in_unsafe_fn)]

mod desk;
mod gfx;
mod looks;
mod mat;
mod mesh;
mod pace;
#[cfg(test)]
pub(crate) mod pictures;
pub(crate) mod room;
mod speaker;
#[cfg(test)]
mod tests;
mod tex;

use self::gfx::{Buffers, Program, Saved, TexSpec, texture};
use self::looks::Palette;
use self::mesh::V3;
use self::pace::{LEVELS, Level, Pace};
use self::room::Layout;
pub use self::room::{Look, Scene};
use glow::HasContext;

/// Where a speaker landed in the picture. Pixels from the top left of the viewport.
#[derive(Clone, Copy, Debug, Default)]
#[cfg_attr(not(test), allow(dead_code))]
pub struct OnScreen {
    /// Middle of the front plate.
    pub center: [f32; 2],
    /// Just above the cabinet: the place for a label.
    pub label: [f32; 2],
    /// Box around the cabinet: left, top, right, bottom.
    pub cabinet: [f32; 4],
}

/// The window needs only a part of this. The tests read the rest.
#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
pub struct Frame {
    pub left: OnScreen,
    pub right: OnScreen,
    /// False while another call would still make the picture cleaner.
    pub settled: bool,
    /// The distance drawn. Shorter than asked for when a wall is in the way, a little longer
    /// when a close pair at a narrow angle would touch in the middle.
    pub distance_m: f32,
    /// The height drawn: tweeter above (or below) the ear, metres.
    pub height_m: f32,
    pub moved_off_wall: bool,
    /// Lifted because the console was in the way.
    pub raised: bool,
    /// The height asked for did not fit under the ceiling, or was past what can be drawn.
    pub height_limited: bool,
    /// Which entry of `pace::LEVELS` moving pictures are drawn with right now. 0 is the best.
    pub level: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quality {
    /// Samples per pixel in one pass: 1, 2 or 4.
    pub msaa: i32,
    /// Passes averaged once the scene stops changing. At least 1.
    pub refine: u32,
    /// Draw moving pictures more lightly when they take longer than `budget_ms`.
    pub auto: bool,
    pub budget_ms: f32,
}

impl Default for Quality {
    fn default() -> Self {
        Quality {
            msaa: 4,
            refine: 12,
            auto: true,
            budget_ms: 10.0,
        }
    }
}

const DESK: &[u8] = include_bytes!("../../textures/desk.tex");
const HALL: &[u8] = include_bytes!("../../textures/hall.tex");
const WOOD: &[u8] = include_bytes!("../../textures/wood.tex");
const LIGHT: &[u8] = include_bytes!("../../textures/light.rgb");

/// Buffers for one level: draw with several samples, then average them into `one`.
struct Target {
    level: Level,
    size: [i32; 2],
    draw: glow::Framebuffer,
    color: Option<glow::Renderbuffer>,
    depth: glow::Renderbuffer,
    flat: glow::Framebuffer,
    one: glow::Texture,
}

/// GPU clock readings around one moving picture.
struct Clock {
    q: [glow::Query; 2],
    /// Level the picture was drawn at, while its reading is still on the way.
    waiting: Option<usize>,
    cpu_ms: f32,
}

#[derive(Clone, Copy, PartialEq)]
enum Show {
    Level(usize),
    Sum,
}

pub struct SeatView {
    pub quality: Quality,
    scene_p: Program,
    speaker_p: Program,
    copy_p: Program,
    empty: glow::VertexArray,
    room: Buffers,
    speaker: Buffers,
    scratch: mesh::Mesh,
    /// Wood, holes, light, console, hall: the texture units they sit on.
    tex: [glow::Texture; 5],
    targets: Vec<Target>,
    sum: Option<(glow::Texture, glow::Framebuffer)>,
    size: [i32; 2],
    last: Option<(Scene, [i32; 2], Quality)>,
    step: u32,
    show: Show,
    pace: Pace,
    /// When the last moving picture was drawn.
    moved: std::time::Instant,
    clocks: Vec<Clock>,
    tick: usize,
    /// Lets a test recolour parts of the scene so it can find them in the picture.
    #[cfg(test)]
    paint_over: Option<fn(&mut Palette)>,
}

struct Camera {
    view: [f32; 4],
    /// Monitors are drawn narrower by this much, which cancels the sideways stretch of a flat
    /// picture away from its middle and keeps the drivers round.
    squeeze: f32,
}

/// The larger of two numbers, with the corner where they meet rounded off.
fn smooth_max(a: f32, b: f32) -> f32 {
    soft_max(a, b, 0.0008)
}

fn soft_max(a: f32, b: f32, round: f32) -> f32 {
    0.5 * (a + b + ((a - b) * (a - b) + round).sqrt())
}

/// Nothing further away than this is drawn. The far end of the hall in the largest room is
/// about 60 m off. Goes into scene.vert.
const FAR: f32 = 200.0;

impl Camera {
    /// The picture widens and gently curves once the speakers move past about 30 degrees, but
    /// less than they move, so they keep travelling outwards on the screen.
    fn new(l: &Layout, size: [i32; 2]) -> Camera {
        let angle = l.angle.to_degrees();
        let k = 0.95 * mesh::ramp(angle, 32.0, 72.0);
        let c = l.angle.cos();
        let squeeze = (k + c) / (k * c + 1.0);
        let aspect = size[0] as f32 / size[1] as f32;
        let mut cam = Camera {
            view: [1.0, 1.0, 0.0, k],
            squeeze,
        };
        let [x, y] = cam.slope(l.right.pos);
        let (mut side, mut top, mut low) = (0.0f32, f32::MIN, f32::MAX);
        for p in outline(&l.right, squeeze) {
            let s = cam.slope(p);
            side = side.max(s[0]);
            top = top.max(s[1]);
            low = low.min(s[1]);
        }
        // Where the speaker should sit, as a share of half the picture's width.
        let past = (angle - 30.0).max(0.0);
        let place = 0.786 + 0.02 * (1.0 - (-past / 8.0).exp()) + 0.0024 * past;
        let mut hw = smooth_max(0.69, x / place);
        // The whole cabinet stays inside the picture. A large one is let closer to the edge as
        // the angle grows, so it still answers the slider.
        hw = smooth_max(hw, side / (0.955 + 0.00075 * past));
        let level = hw / aspect;
        // Look up a little in wide views, or the front of the console fills the bottom.
        let lift = 0.207 - 0.20 * mesh::ramp(hw, 0.85, 1.5);
        // Follow a high or low speaker by tilting, a little less than it moves. A large one has
        // less room to move in. Only what tilting cannot do is left to a wider view.
        let room = 0.12 + 0.3 * (0.5 - speaker::TOP / (l.distance * level)).max(0.0);
        let place = lift + y.signum() * room * (1.0 + 2.5 * y.abs() / level).ln();
        // The rounder corner for high speakers keeps the picture from zooming out all at once.
        let hh = soft_max(level, (top - y) / (0.90 - place), 0.0008 + 0.05 * y * y);
        let hh = smooth_max(hh, (y - low) / (0.95 + place));
        let hh = smooth_max(hh, y.abs() / 1.1);
        let hw = hh * aspect;
        let shift = place * hh - y;
        cam.view = [hw, hh, shift, k];
        cam
    }
    /// Sideways and upward slope of a point as seen from the eye.
    fn slope(&self, p: V3) -> [f32; 2] {
        let e = mesh::sub(p, [0.0, room::EAR, 0.0]);
        let k = self.view[3];
        let w = ((k * (e[0] * e[0] + e[2] * e[2]).sqrt() + e[2]) / (k + 1.0)).max(1e-3);
        [e[0] / w, e[1] / w]
    }
    fn project(&self, p: V3, size: [i32; 2]) -> [f32; 2] {
        let [sx, sy] = self.slope(p);
        let [hw, hh, shift, _] = self.view;
        let (x, y) = (sx / hw, (sy + shift) / hh);
        [
            (x * 0.5 + 0.5) * size[0] as f32,
            (0.5 - y * 0.5) * size[1] as f32,
        ]
    }
}

/// The corners that decide how large a cabinet looks.
fn outline(s: &room::Spot, squeeze: f32) -> Vec<V3> {
    let mut v = Vec::new();
    let r = speaker::ROUND;
    for sx in [-squeeze, squeeze] {
        for sy in [-1.0f32, 1.0] {
            for [z, w, h] in speaker::BODY {
                for (c, d) in [(0.0, 1.0), (0.5, 0.866), (0.866, 0.5), (1.0, 0.0)] {
                    v.push(s.at([
                        sx * (w - r + r * c),
                        speaker::BODY_Y + sy * (h - r + r * d),
                        z,
                    ]));
                }
            }
            let [w, y0, y1, _] = speaker::PLATE;
            v.push(s.at([sx * w, if sy < 0.0 { y0 } else { y1 }, 0.0]));
        }
    }
    v
}

fn halton(mut i: u32, b: u32) -> f32 {
    let (mut f, mut r) = (1.0, 0.0);
    while i > 0 {
        f /= b as f32;
        r += f * (i % b) as f32;
        i /= b;
    }
    r
}

macro_rules! shader {
    ($n:literal) => {
        include_str!(concat!("../../shaders/", $n))
    };
}

unsafe fn bind(gl: &glow::Context, unit: u32, t: glow::Texture) {
    gl.active_texture(glow::TEXTURE0 + unit);
    gl.bind_texture(glow::TEXTURE_2D, Some(t));
}

impl SeatView {
    /// Compiles the shaders and unpacks the textures. Call once with the context current.
    ///
    /// # Safety
    /// `gl` must be current on this thread, here and in every later call.
    pub unsafe fn new(gl: &glow::Context) -> Result<SeatView, String> {
        let saved = Saved::take(gl);
        let v = Self::make(gl);
        saved.restore(gl);
        v
    }

    unsafe fn make(gl: &glow::Context) -> Result<SeatView, String> {
        let lit = |body: &str| format!("{}{}", shader!("common.glsl"), body);
        let vert = shader!("scene.vert").replace("FAR_LIMIT", &format!("{FAR:.1}"));
        let scene_p = Program::new(gl, "room", &vert, &lit(shader!("room.frag")))?;
        let speaker_p = Program::new(gl, "speaker", &vert, &lit(shader!("speaker.frag")))?;
        let copy_p = Program::new(gl, "copy", shader!("quad.vert"), shader!("copy.frag"))?;
        gl.active_texture(glow::TEXTURE0);
        gl.bind_buffer(glow::PIXEL_UNPACK_BUFFER, None);
        let picture = |data: &[u8], format: u32, wrap: u32| {
            let p = tex::unpack(data)?;
            texture(
                gl,
                &TexSpec {
                    format,
                    size: p.size,
                    mips: true,
                    wrap,
                },
                Some(&p.rgba),
            )
        };
        let (size, holes) = tex::holes();
        let tex = [
            picture(WOOD, glow::RGBA8, glow::REPEAT)?,
            texture(
                gl,
                &TexSpec {
                    format: glow::R8,
                    size,
                    mips: true,
                    wrap: glow::REPEAT,
                },
                Some(&holes),
            )?,
            texture(
                gl,
                &TexSpec {
                    format: glow::RGB8,
                    size: [32, 32],
                    mips: false,
                    wrap: glow::CLAMP_TO_EDGE,
                },
                Some(LIGHT),
            )?,
            picture(DESK, glow::SRGB8_ALPHA8, glow::CLAMP_TO_EDGE)?,
            picture(HALL, glow::SRGB8_ALPHA8, glow::CLAMP_TO_EDGE)?,
        ];
        let mut speaker = Buffers::new(gl)?;
        speaker.upload(gl, &speaker::build(), glow::STATIC_DRAW);
        let ver = gl.version();
        let timed = (ver.major, ver.minor) >= (3, 3)
            || gl.supported_extensions().contains("GL_ARB_timer_query");
        let mut clocks = Vec::new();
        for _ in 0..if timed { 4 } else { 0 } {
            clocks.push(Clock {
                q: [gl.create_query()?, gl.create_query()?],
                waiting: None,
                cpu_ms: 0.0,
            });
        }
        Ok(SeatView {
            quality: Quality::default(),
            scene_p,
            speaker_p,
            copy_p,
            empty: gl.create_vertex_array()?,
            room: Buffers::new(gl)?,
            speaker,
            scratch: mesh::Mesh::default(),
            tex,
            targets: Vec::new(),
            sum: None,
            size: [0; 2],
            last: None,
            step: 0,
            show: Show::Level(0),
            pace: Pace::default(),
            moved: std::time::Instant::now(),
            clocks,
            tick: 0,
            #[cfg(test)]
            paint_over: None,
        })
    }

    /// True when the graphics driver can time moving pictures. When false, call `report_ms`.
    pub fn times_itself(&self) -> bool {
        !self.clocks.is_empty()
    }

    /// For drivers without a GPU clock: tell the view how long a whole moving picture took.
    pub fn report_ms(&mut self, ms: f32) {
        self.pace
            .note(ms, self.pace.level(), self.quality.budget_ms);
    }

    unsafe fn drop_targets(&mut self, gl: &glow::Context) {
        for t in self.targets.drain(..) {
            gl.delete_framebuffer(t.draw);
            if let Some(c) = t.color {
                gl.delete_framebuffer(t.flat);
                gl.delete_renderbuffer(c);
            }
            gl.delete_renderbuffer(t.depth);
            gl.delete_texture(t.one);
        }
        if let Some((t, f)) = self.sum.take() {
            gl.delete_texture(t);
            gl.delete_framebuffer(f);
        }
    }

    /// The settings a level stands for, never better than what the host asked for.
    fn level(&self, i: usize) -> Level {
        let l = LEVELS[i];
        Level {
            msaa: l.msaa.min(self.quality.msaa.max(1)),
            scale: l.scale,
        }
    }

    /// Index of the buffers for level `i`, made on first use.
    unsafe fn target(&mut self, gl: &glow::Context, i: usize) -> Result<usize, String> {
        let level = self.level(i);
        if let Some(k) = self.targets.iter().position(|t| t.level == level) {
            return Ok(k);
        }
        let size = self
            .size
            .map(|s| ((s as f32 * level.scale).round() as i32).max(1));
        let samples = level
            .msaa
            .clamp(1, gl.get_parameter_i32(glow::MAX_SAMPLES).max(1));
        gl.active_texture(glow::TEXTURE0);
        let one = texture(
            gl,
            &TexSpec {
                format: glow::RGB10_A2,
                size,
                mips: false,
                wrap: glow::CLAMP_TO_EDGE,
            },
            None,
        )?;
        let flat = gl.create_framebuffer()?;
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(flat));
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(one),
            0,
        );
        let buffer = |fmt| -> Result<glow::Renderbuffer, String> {
            let r = gl.create_renderbuffer()?;
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(r));
            let n = if samples > 1 { samples } else { 0 };
            gl.renderbuffer_storage_multisample(glow::RENDERBUFFER, n, fmt, size[0], size[1]);
            Ok(r)
        };
        let (mut draw, mut color) = (flat, None);
        if samples > 1 {
            draw = gl.create_framebuffer()?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(draw));
            let c = buffer(glow::RGB10_A2)?;
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::RENDERBUFFER,
                Some(c),
            );
            color = Some(c);
        }
        let depth = buffer(glow::DEPTH_COMPONENT24)?;
        gl.framebuffer_renderbuffer(
            glow::FRAMEBUFFER,
            glow::DEPTH_ATTACHMENT,
            glow::RENDERBUFFER,
            Some(depth),
        );
        let ok = gl.check_framebuffer_status(glow::FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE;
        self.targets.push(Target {
            level,
            size,
            draw,
            color,
            depth,
            flat,
            one,
        });
        if ok {
            Ok(self.targets.len() - 1)
        } else {
            Err("scene target is not supported".into())
        }
    }

    unsafe fn common(
        gl: &glow::Context,
        p: &Program,
        pal: &Palette,
        cam: &Camera,
        jitter: [f32; 2],
    ) {
        gl.use_program(Some(p.raw));
        p.f4v(gl, "u_base", pal.base.as_flattened());
        p.f4(gl, "u_view", cam.view);
        p.f2(gl, "u_jitter", jitter);
        p.i1(gl, "u_wood", 0);
    }

    /// Draw the scene once into `t.one`. `shake` moves the pixel grid by part of a pixel.
    unsafe fn paint(
        &self,
        gl: &glow::Context,
        t: &Target,
        l: &Layout,
        pal: &Palette,
        cam: &Camera,
        shake: [f32; 2],
    ) {
        let [w, h] = t.size;
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(t.draw));
        gl.viewport(0, 0, w, h);
        gl.enable(glow::MULTISAMPLE);
        gl.enable(glow::DEPTH_TEST);
        gl.depth_mask(true);
        gl.depth_func(glow::LESS);
        gl.clear_color(0.0, 0.0, 0.0, 1.0);
        gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
        let jitter = [shake[0] * 2.0 / w as f32, shake[1] * 2.0 / h as f32];
        for (i, tex) in self.tex.iter().enumerate() {
            bind(gl, i as u32, *tex);
        }
        // Monitors first: they hide part of the room, which then costs nothing.
        let p = &self.speaker_p;
        Self::common(gl, p, pal, cam, jitter);
        p.f3(gl, "u_key", pal.key);
        p.f3(gl, "u_fill", pal.fill);
        p.f1(gl, "u_far", l.distance);
        gl.bind_vertex_array(Some(self.speaker.vao));
        for i in 0..2 {
            let s = l.speaker(i);
            p.f1(gl, "u_inner", 1.0 - 2.0 * i as f32);
            p.f3v(
                gl,
                "u_xf",
                [s.pos, mesh::mul(s.right, cam.squeeze), s.up, s.out].as_flattened(),
            );
            gl.draw_elements(glow::TRIANGLES, self.speaker.count, glow::UNSIGNED_INT, 0);
        }
        let p = &self.scene_p;
        Self::common(gl, p, pal, cam, jitter);
        for (i, n) in ["u_holes", "u_light", "u_desk", "u_hall"]
            .into_iter()
            .enumerate()
        {
            p.i1(gl, n, i as i32 + 1);
        }
        let [holes, fabric] = room::treatment(l.soft);
        // Distance between holes on the window wall, in pixels of the finished picture.
        let pitch = room::pitch(l.front) / l.front * 0.5 * self.size[0] as f32 / cam.view[0];
        let double = (2.6 / pitch).log2().clamp(0.0, 4.0);
        p.f4(gl, "u_treat", [holes, fabric, double, 0.0]);
        p.f4(gl, "u_day", pal.day);
        p.f4(gl, "u_desk_grade", pal.desk);
        p.f4(gl, "u_hall_grade", pal.hall);
        let spots = [0, 1].map(|i| {
            let c = l.speaker(i).at([0.0, speaker::BOTTOM, -0.11]);
            [c[0], c[2], 0.19, 0.75]
        });
        p.f4v(gl, "u_spot", spots.as_flattened());
        p.f4v(gl, "u_rail", room::rails(l).as_flattened());
        p.f3v(
            gl,
            "u_xf",
            &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        );
        gl.bind_vertex_array(Some(self.room.vao));
        gl.draw_elements(glow::TRIANGLES, self.room.count, glow::UNSIGNED_INT, 0);
        gl.disable(glow::DEPTH_TEST);
        if t.color.is_some() {
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(t.draw));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(t.flat));
            gl.blit_framebuffer(
                0,
                0,
                w,
                h,
                0,
                0,
                w,
                h,
                glow::COLOR_BUFFER_BIT,
                glow::NEAREST,
            );
        }
    }

    /// Fill the bound framebuffer from `src`.
    unsafe fn copy(&self, gl: &glow::Context, src: glow::Texture, mode: [f32; 3]) {
        gl.use_program(Some(self.copy_p.raw));
        bind(gl, 0, src);
        self.copy_p.i1(gl, "u_src", 0);
        self.copy_p.f3(gl, "u_mode", mode);
        gl.bind_vertex_array(Some(self.empty));
        gl.draw_arrays(glow::TRIANGLES, 0, 3);
    }

    /// Fold `t.one` into the running average as picture number `n` (from 1).
    unsafe fn accumulate(
        &mut self,
        gl: &glow::Context,
        src: glow::Texture,
        n: u32,
    ) -> Result<(), String> {
        let (_, fbo) = match self.sum {
            Some(s) => s,
            None => {
                gl.active_texture(glow::TEXTURE0);
                let spec = TexSpec {
                    format: glow::RGBA16F,
                    size: self.size,
                    mips: false,
                    wrap: glow::CLAMP_TO_EDGE,
                };
                let t = texture(gl, &spec, None)?;
                let f = gl.create_framebuffer()?;
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(f));
                gl.framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(t),
                    0,
                );
                self.sum = Some((t, f));
                (t, f)
            }
        };
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
        gl.viewport(0, 0, self.size[0], self.size[1]);
        if n > 1 {
            gl.enable(glow::BLEND);
            gl.blend_equation(glow::FUNC_ADD);
            gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
        }
        self.copy(gl, src, [1.0 / n as f32, 0.0, 0.0]);
        gl.disable(glow::BLEND);
        Ok(())
    }

    /// Hand finished GPU clock readings to the quality control.
    unsafe fn read_clocks(&mut self, gl: &glow::Context) {
        let get = |q, what| {
            let mut v = 0u64;
            gl.get_query_parameter_u64_with_offset(q, what, &mut v as *mut u64 as usize);
            v
        };
        for c in &mut self.clocks {
            let Some(level) = c.waiting else { continue };
            if get(c.q[1], glow::QUERY_RESULT_AVAILABLE) == 0 {
                continue;
            }
            let (a, b) = (
                get(c.q[0], glow::QUERY_RESULT),
                get(c.q[1], glow::QUERY_RESULT),
            );
            c.waiting = None;
            if b > a {
                let ms = ((b - a) as f64 * 1e-6) as f32;
                self.pace
                    .note(ms.max(c.cpu_ms), level, self.quality.budget_ms);
            }
        }
    }

    /// Draw `scene` into the bound framebuffer at `viewport` (x, y from the bottom, width, height).
    /// The scissor box, if enabled, still applies to the final copy. All other state is restored.
    ///
    /// # Safety
    /// The context given to `new` must be current.
    pub unsafe fn draw(
        &mut self,
        gl: &glow::Context,
        scene: &Scene,
        viewport: [i32; 4],
    ) -> Result<Frame, String> {
        let saved = Saved::take(gl);
        let r = self.draw_inner(gl, scene, viewport, &saved);
        saved.restore(gl);
        r
    }

    unsafe fn draw_inner(
        &mut self,
        gl: &glow::Context,
        scene: &Scene,
        viewport: [i32; 4],
        saved: &Saved,
    ) -> Result<Frame, String> {
        let begun = std::time::Instant::now();
        let size = [viewport[2].max(1), viewport[3].max(1)];
        let l = Layout::new(scene);
        let cam = Camera::new(&l, size);
        for f in [
            glow::SCISSOR_TEST,
            glow::BLEND,
            glow::DEPTH_TEST,
            glow::CULL_FACE,
            glow::STENCIL_TEST,
            glow::FRAMEBUFFER_SRGB,
        ] {
            gl.disable(f);
        }
        gl.color_mask(true, true, true, true);
        let refine = self.quality.refine.max(1);
        let old = self.last;
        if old.map(|o| (o.1, o.2)) != Some((size, self.quality)) {
            self.drop_targets(gl);
            self.size = size;
        }
        if old != Some((*scene, size, self.quality)) {
            self.last = None; // stays empty if anything below fails, so the next call starts over
            self.read_clocks(gl);
            let mut m = std::mem::take(&mut self.scratch);
            room::build(&l, cam.view[3], cam.squeeze, &mut m);
            self.room.upload(gl, &m, glow::STREAM_DRAW);
            self.scratch = m;
            self.step = 0;
        }
        if self.step <= refine {
            #[allow(unused_mut)]
            let mut pal = looks::palette(scene.look);
            #[cfg(test)]
            if let Some(f) = self.paint_over {
                f(&mut pal);
            }
            if self.step == 0 {
                self.pace.rested((begun - self.moved).as_secs_f32());
                self.moved = begun;
                let level = if self.quality.auto {
                    self.pace.level()
                } else {
                    0
                };
                let k = self.target(gl, level)?;
                let slot = (0..self.clocks.len())
                    .map(|i| (self.tick + i) % self.clocks.len())
                    .find(|i| self.clocks[*i].waiting.is_none());
                if let Some(i) = slot {
                    gl.query_counter(self.clocks[i].q[0], glow::TIMESTAMP);
                }
                self.paint(gl, &self.targets[k], &l, &pal, &cam, [0.0; 2]);
                if let Some(i) = slot {
                    let c = &mut self.clocks[i];
                    gl.query_counter(c.q[1], glow::TIMESTAMP);
                    c.waiting = Some(level);
                    c.cpu_ms = begun.elapsed().as_secs_f32() * 1e3;
                    self.tick = i + 1;
                }
                self.show = Show::Level(level);
            } else {
                let k = self.target(gl, 0)?;
                let n = self.step - 1;
                let shake = if n == 0 {
                    [0.0; 2]
                } else {
                    [halton(n, 2) - 0.5, halton(n, 3) - 0.5]
                };
                self.paint(gl, &self.targets[k], &l, &pal, &cam, shake);
                self.accumulate(gl, self.targets[k].one, n + 1)?;
                self.show = Show::Sum;
            }
            self.step += 1;
            self.last = Some((*scene, size, self.quality));
        }

        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, saved.target);
        gl.viewport(viewport[0], viewport[1], size[0], size[1]);
        Saved::flag(gl, glow::SCISSOR_TEST, saved.scissor_on());
        Saved::flag(gl, glow::FRAMEBUFFER_SRGB, saved.srgb);
        let src = match (self.show, self.sum) {
            (Show::Sum, Some((t, _))) => t,
            (Show::Level(i), _) => {
                let k = self.target(gl, i)?;
                self.targets[k].one
            }
            _ => return Err("no picture to show".into()),
        };
        self.copy(gl, src, [1.0, 1.0 / 255.0, saved.srgb as i32 as f32]);
        let [left, right] = Self::on_screen(&l, &cam, size);
        Ok(Frame {
            left,
            right,
            settled: self.step > refine,
            distance_m: l.distance,
            height_m: l.right.pos[1] - room::EAR,
            moved_off_wall: l.clamped,
            raised: l.raised,
            height_limited: l.height_limited,
            level: self.pace.level(),
        })
    }

    /// Screen positions only, without drawing.
    pub fn place(scene: &Scene, size: [i32; 2]) -> [OnScreen; 2] {
        let l = Layout::new(scene);
        Self::on_screen(&l, &Camera::new(&l, size), size)
    }

    fn on_screen(l: &Layout, cam: &Camera, size: [i32; 2]) -> [OnScreen; 2] {
        [0, 1].map(|i| {
            let s = l.speaker(i);
            let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
            for p in outline(&s, cam.squeeze) {
                let q = cam.project(p, size);
                b = [
                    b[0].min(q[0]),
                    b[1].min(q[1]),
                    b[2].max(q[0]),
                    b[3].max(q[1]),
                ];
            }
            OnScreen {
                center: cam.project(
                    s.at([0.0, (speaker::PLATE[1] + speaker::PLATE[2]) * 0.5, 0.0]),
                    size,
                ),
                label: [(b[0] + b[2]) * 0.5, b[1] - 10.0],
                cabinet: b,
            }
        })
    }

    /// Free every GL object. Call with the context current, before dropping.
    ///
    /// # Safety
    /// The context given to `new` must be current.
    pub unsafe fn destroy(mut self, gl: &glow::Context) {
        self.drop_targets(gl);
        self.room.delete(gl);
        self.speaker.delete(gl);
        gl.delete_vertex_array(self.empty);
        for t in self.tex {
            gl.delete_texture(t);
        }
        for c in &self.clocks {
            gl.delete_query(c.q[0]);
            gl.delete_query(c.q[1]);
        }
        for p in [&self.scene_p, &self.speaker_p, &self.copy_p] {
            gl.delete_program(p.raw);
        }
    }
}
