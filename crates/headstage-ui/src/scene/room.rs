//! The scene numbers, everything worked out from them, and the shape of the control room.
//!
//! World axes: the origin is on the floor under the listener, x to the right, y up and z
//! forwards to the window. Metres.

use crate::scene::desk;
use crate::scene::mat;
use crate::scene::mesh::{Cut, Mesh, Part, V3, add, cross, dot, inset, mul, norm, ramp, sub};
use crate::scene::speaker;
use crate::scene::tex::HOLES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Graphite,
    Green,
    Paper,
}

/// Everything the picture depends on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scene {
    /// Speaker angle from the centre line, degrees, 10 to 80 each side.
    pub angle_deg: f32,
    /// Ear to tweeter, metres, 0.8 to 4.
    pub distance_m: f32,
    /// Tweeter above (or below) the ear, metres. The speaker tips so it still faces the ear.
    pub height_m: f32,
    pub room_width: f32,
    pub room_depth: f32,
    pub room_height: f32,
    /// Ear above the floor. The eye stays where the console was photographed from, so another ear
    /// height moves the floor and the ceiling instead.
    pub ear_height: f32,
    /// 0 is plain wood panels, 1 is fully treated.
    pub softness: f32,
    pub look: Look,
}

impl Default for Scene {
    fn default() -> Self {
        Scene {
            angle_deg: 30.0,
            distance_m: 1.5,
            height_m: 0.0,
            room_width: 4.2,
            room_depth: 5.4,
            room_height: 2.5,
            ear_height: EAR,
            softness: 0.55,
            look: Look::Graphite,
        }
    }
}

/// Ear and eye, above the floor of the default room.
pub const EAR: f32 = 1.2;
/// Air kept between a speaker or its stand and any wall.
pub const CLEARANCE: f32 = 0.09;
/// Room kept between a speaker and the console top for the tray under it.
const TRAY: f32 = 0.022;
/// Closest a speaker is ever drawn, and the furthest above and below the ear.
const LEAST: f32 = 0.45;
const HIGHEST: f32 = 0.80;
const LOWEST: f32 = 0.40;
/// Steepest a speaker may look down or up, as height over distance: about 37 degrees.
const STEEPEST: f32 = 0.60;
/// A low speaker is lifted over the console within this distance of its edge.
const LIFT_BAND: f32 = 0.22;
/// How wide and how high the window may be, as a share of its distance: the hall picture
/// does not reach further.
const WINDOW_WIDE: f32 = 0.52;
const WINDOW_HIGH: f32 = 0.26;
/// The hall picture ends this far to the side, as a share of the distance it was taken from.
const HALL_EDGE: f32 = 0.355;
/// Distance between holes in the panels at the default room size. Larger rooms get larger
/// holes, or they would be too small to see.
const PITCH: f32 = 0.0138;
/// The hall picture was taken from this far in front of a window of the default size.
const HALL_FROM: f32 = 3.3;

/// A speaker's place: tweeter position, then its own right, up and front axes.
#[derive(Clone, Copy, Debug)]
pub struct Spot {
    pub pos: V3,
    pub right: V3,
    pub up: V3,
    pub out: V3,
}

impl Spot {
    /// The right-hand speaker at `angle` (radians), facing the ear exactly.
    pub fn aimed(angle: f32, distance: f32, rise: f32) -> Spot {
        let (sa, ca) = angle.sin_cos();
        let sp = (rise / distance).clamp(-0.9, 0.9);
        let cp = (1.0 - sp * sp).sqrt();
        Spot {
            pos: [distance * cp * sa, EAR + distance * sp, distance * cp * ca],
            right: [ca, 0.0, -sa],
            up: [-sa * sp, cp, -ca * sp],
            out: [-sa * cp, -sp, -ca * cp],
        }
    }
    pub fn at(&self, p: V3) -> V3 {
        add(
            self.pos,
            add(
                mul(self.right, p[0]),
                add(mul(self.up, p[1]), mul(self.out, p[2])),
            ),
        )
    }
    /// The same speaker on the other side of the room.
    fn mirrored(&self) -> Spot {
        let flip = |v: V3| [-v[0], v[1], v[2]];
        Spot {
            pos: flip(self.pos),
            right: mul(flip(self.right), -1.0),
            up: flip(self.up),
            out: flip(self.out),
        }
    }
    /// The eight corners of the box around the cabinet.
    pub fn corners(&self) -> [V3; 8] {
        let mut c = [[0.0; 3]; 8];
        for (i, q) in c.iter_mut().enumerate() {
            let x = if i & 1 == 0 {
                -speaker::HALF_WIDTH
            } else {
                speaker::HALF_WIDTH
            };
            let y = if i & 2 == 0 {
                speaker::BOTTOM
            } else {
                speaker::TOP
            };
            let z = if i & 4 == 0 { 0.0 } else { -speaker::DEPTH };
            *q = self.at([x, y, z]);
        }
        c
    }
    /// Middle of the space under the cabinet, in plan, and the direction it faces in plan.
    fn under(&self) -> ([f32; 2], [f32; 2]) {
        let c = self.at([0.0, speaker::BOTTOM, -0.5 * speaker::DEPTH]);
        let l = (self.out[0] * self.out[0] + self.out[2] * self.out[2])
            .sqrt()
            .max(1e-6);
        ([c[0], c[2]], [self.out[0] / l, self.out[2] / l])
    }
    /// Corners of a turned rectangle under the cabinet, as x and z.
    pub fn foot(&self, half_wide: f32, half_deep: f32) -> [[f32; 2]; 4] {
        let (c, f) = self.under();
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(a, b)| {
            let (w, d) = (a * half_wide, b * half_deep);
            [c[0] - f[1] * w + f[0] * d, c[1] + f[0] * w + f[1] * d]
        })
    }
}

/// How far `x` is above zero, starting gently over a width of `soft`.
fn soft_over(x: f32, soft: f32) -> f32 {
    0.5 * (x + (x * x + 0.25 * soft * soft).sqrt())
}

/// Do two convex outlines overlap in plan?
pub fn overlap(a: &[[f32; 2]], b: &[[f32; 2]]) -> bool {
    let apart = |p: &[[f32; 2]], q: &[[f32; 2]]| {
        (0..p.len()).any(|i| {
            let (s, e) = (p[i], p[(i + 1) % p.len()]);
            let n = [e[1] - s[1], s[0] - e[0]];
            let span = |v: &[[f32; 2]]| {
                v.iter().fold((f32::MAX, f32::MIN), |(lo, hi), c| {
                    let d = c[0] * n[0] + c[1] * n[1];
                    (lo.min(d), hi.max(d))
                })
            };
            let (x, y) = (span(p), span(q));
            x.1 <= y.0 || y.1 <= x.0
        })
    };
    !apart(a, b) && !apart(b, a)
}

/// Space between two convex outlines in plan, metres. 0 when they overlap.
pub fn gap(a: &[[f32; 2]], b: &[[f32; 2]]) -> f32 {
    if overlap(a, b) {
        return 0.0;
    }
    let from = |p: &[[f32; 2]], q: &[[f32; 2]]| {
        let mut g = f32::MAX;
        for c in p {
            for i in 0..q.len() {
                let (s, e) = (q[i], q[(i + 1) % q.len()]);
                let (u, v) = ([e[0] - s[0], e[1] - s[1]], [c[0] - s[0], c[1] - s[1]]);
                let t = (u[0] * v[0] + u[1] * v[1]) / (u[0] * u[0] + u[1] * u[1]).max(1e-9);
                let t = t.clamp(0.0, 1.0);
                g = g.min((v[0] - u[0] * t).hypot(v[1] - u[1] * t));
            }
        }
        g
    };
    from(a, b).min(from(b, a))
}

/// Stand base: half width and half depth.
pub const BASE: [f32; 2] = [0.110, 0.120];

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub half_w: f32,
    /// Where the floor and the ceiling lie on the y axis.
    pub floor: f32,
    pub height: f32,
    /// Listener to window wall.
    pub front: f32,
    /// Walls are drawn back to here, just behind the listener.
    pub rear: f32,
    pub soft: f32,
    /// Window: outer half width, bottom and top of the frame.
    pub window: [f32; 3],
    /// How much closer the walls are at the side than beside the window.
    pub splay: f32,
    /// Where the wood walls meet the leaning ceiling, and how far that reaches into the room.
    pub wall_top: f32,
    pub run: f32,
    pub band: f32,
    pub desk_half: f32,
    pub angle: f32,
    pub distance: f32,
    pub right: Spot,
    /// Moved closer because a wall was in the way.
    pub clamped: bool,
    /// Lifted because the console was in the way.
    pub raised: bool,
    /// The height asked for did not fit under the ceiling, or was past what can be drawn.
    pub height_limited: bool,
    /// On the console rather than on a floor stand.
    pub on_console: bool,
    /// How far outwards the floor stand is set to clear the end of the console, metres.
    pub stand_off: f32,
}

impl Layout {
    pub fn new(s: &Scene) -> Layout {
        let finite = |v: f32, or: f32| if v.is_finite() { v } else { or };
        let half_w = finite(s.room_width, 4.2).clamp(1.6, 14.0) * 0.5;
        let floor = EAR - finite(s.ear_height, EAR).clamp(1.0, 1.4);
        let tall = finite(s.room_height, 2.5).clamp(1.9, 6.0);
        let height = floor + tall;
        let depth = finite(s.room_depth, 5.4).clamp(2.0, 20.0);
        let front = (0.611 * depth).max((depth - 0.5).min(1.75));
        let wall_top = floor + 0.777 * tall;
        let x1 = (0.612 * half_w).clamp(0.5, 2.4);
        let x1 = x1 - soft_over(x1 - WINDOW_WIDE * front, 0.1);
        let splay = (0.63 * (half_w - x1)).min(0.45 * (front - 1.2).max(0.0));
        let soft = finite(s.softness, 0.5).clamp(0.0, 1.0);
        let full = wall_top - floor - 0.10;
        let band = if soft < 0.55 {
            1.07 * soft / 0.55
        } else {
            1.07 + (full - 1.07) * (soft - 0.55) / 0.45
        };
        let mut l = Layout {
            half_w,
            floor,
            height,
            front,
            rear: -(0.8f32).max(0.30 * half_w),
            soft,
            window: [
                x1,
                0.548,
                (wall_top - 0.153)
                    .min(2.35)
                    .min(EAR + 0.11 + WINDOW_HIGH * front),
            ],
            splay,
            wall_top,
            run: (1.8 * (height - wall_top)).min(0.42 * front),
            band: floor + band.min(full),
            desk_half: desk::half_width(half_w),
            angle: finite(s.angle_deg, 30.0).clamp(10.0, 85.0).to_radians(),
            distance: 0.0,
            right: Spot::aimed(0.5, 1.5, 0.0),
            clamped: false,
            raised: false,
            height_limited: false,
            on_console: false,
            stand_off: 0.0,
        };
        l.put_speakers(finite(s.distance_m, 1.5), finite(s.height_m, 0.0));
        l
    }

    /// The walls as "stay on this side" planes in plan: normal x, normal z, limit.
    fn walls(&self) -> [[f32; 3]; 3] {
        let (dx, dz) = (self.half_w - self.window[0], self.splay);
        let l = (dx * dx + dz * dz).sqrt();
        let n = [-dz / l, -dx / l];
        [
            [0.0, -1.0, -self.front],
            [n[0], n[1], n[0] * self.window[0] + n[1] * self.front],
            [-1.0, 0.0, -self.half_w],
        ]
    }

    /// Smallest gap between any wall and the right speaker with its stand.
    pub fn wall_gap(&self, s: &Spot) -> f32 {
        let box_pts = s.corners().map(|c| [c[0], c[2]]);
        let foot = s.foot(BASE[0], BASE[1]);
        let mut gap = f32::MAX;
        for p in box_pts.iter().chain(&foot) {
            gap = gap.min(self.inside(*p));
        }
        gap
    }

    /// Distance from a place on the plan (x, z) to the nearest wall; below zero is outside.
    pub fn inside(&self, p: [f32; 2]) -> f32 {
        self.walls().iter().fold(f32::MAX, |g, w| {
            g.min(w[0] * p[0].abs() + w[1] * p[1] - w[2])
        })
    }

    pub fn desk_outline(&self) -> [[f32; 2]; 4] {
        let h = self.desk_half + 0.03;
        [
            [-h, desk::FRONT],
            [h, desk::FRONT],
            [h, desk::BACK],
            [-h, desk::BACK],
        ]
    }

    /// Height of the ceiling over a place on the plan (x, z). It leans down towards the window.
    fn ceiling(&self, p: [f32; 2]) -> f32 {
        let xs = 0.848 * self.window[0];
        let back = self.splay * ((p[0].abs() - xs) / (self.half_w - xs).max(0.05)).clamp(0.0, 1.0);
        let up = ((self.front - back - p[1]) / self.run).clamp(0.0, 1.0);
        self.wall_top + (self.height - self.wall_top) * up
    }

    fn put_speakers(&mut self, wanted: f32, rise: f32) {
        self.try_speakers(LEAST, wanted, rise);
        // At narrow angles a close pair would touch in the middle: move out until it does not.
        let apart = |l: &Layout| l.right.corners().iter().all(|c| c[0] > 0.004);
        if apart(self) {
            return;
        }
        let (mut lo, mut hi) = (LEAST, 3.0);
        for _ in 0..22 {
            let mid = 0.5 * (lo + hi);
            self.try_speakers(mid, wanted, rise);
            if apart(self) { hi = mid } else { lo = mid }
        }
        self.try_speakers(hi, wanted, rise);
    }

    /// The largest value in `lo..hi` that passes, for a test that passes below some value.
    fn most(lo: f32, hi: f32, ok: impl Fn(f32) -> bool) -> f32 {
        if ok(hi) {
            return hi;
        }
        let (mut lo, mut hi) = (lo, hi);
        for _ in 0..22 {
            let mid = 0.5 * (lo + hi);
            if ok(mid) { lo = mid } else { hi = mid }
        }
        lo
    }

    fn try_speakers(&mut self, least: f32, wanted: f32, asked: f32) {
        let a = self.angle;
        let wanted = wanted.clamp(least, 8.0);
        let (mut d, mut rise) = (wanted, asked);
        // Under the ceiling and off the walls. Each of the two limits moves the other a little.
        for _ in 0..3 {
            let below = |r: f32| {
                let c = Spot::aimed(a, d, r).corners();
                c.iter().all(|c| c[1] < self.ceiling([c[0], c[2]]) - 0.06)
            };
            let low = -LOWEST.min(STEEPEST * d);
            rise = Self::most(low, asked.clamp(low, HIGHEST.min(STEEPEST * d)), below);
            d = Self::most(least, wanted, |d| {
                self.wall_gap(&Spot::aimed(a, d, rise)) >= CLEARANCE
            });
        }
        // Over the console, stay clear of its meter bridge. Coming in from outside, the speaker
        // is lifted bit by bit over the last `LIFT_BAND`, so it never jumps.
        let desk = self.desk_outline();
        let space = [BASE[0] + 0.02, BASE[1] + 0.02];
        let lifted = |r: f32| {
            let spot = Spot::aimed(a, d, r);
            let low = spot.corners().iter().map(|c| c[1]).fold(f32::MAX, f32::min);
            let need = desk::BRIDGE_TOP + TRAY + 0.001 - low + spot.pos[1] - EAR;
            let near = 1.0 - ramp(gap(&spot.foot(space[0], space[1]), &desk), 0.0, LIFT_BAND);
            rise + near * (need - rise).max(0.0)
        };
        let before = rise;
        if lifted(rise) > rise {
            // Lifting also swings it outwards, so look for the height that agrees with itself.
            let (mut lo, mut hi) = (rise, rise + 0.6);
            for _ in 0..24 {
                let mid = 0.5 * (lo + hi);
                if lifted(mid) > mid {
                    lo = mid
                } else {
                    hi = mid
                }
            }
            rise = hi;
        }
        let spot = Spot::aimed(a, d, rise);
        self.distance = d;
        self.right = spot;
        self.clamped = d < wanted - 1e-4;
        self.raised = rise > before + 1e-3;
        self.height_limited = (before - asked).abs() > 1e-3;
        // Straight down is best; next a floor stand just past the end of the console with an
        // arm to the speaker; else the speaker rests on the console.
        let clear = |off: f32| {
            let aside = |p: [f32; 2]| [p[0] + off, p[1]];
            !overlap(&spot.foot(space[0], space[1]).map(aside), &desk)
                && (off == 0.0
                    || spot
                        .foot(BASE[0], BASE[1])
                        .iter()
                        .all(|p| self.inside(aside(*p)) > 0.02))
        };
        let off = (0..15).map(|i| i as f32 * 0.02).find(|o| clear(*o));
        self.on_console = off.is_none();
        self.stand_off = off.unwrap_or(0.0);
    }

    /// 0 is the left speaker, 1 the right one.
    pub fn speaker(&self, i: usize) -> Spot {
        if i == 0 {
            self.right.mirrored()
        } else {
            self.right
        }
    }

    /// Place on the meter bridge nearest to a speaker held over the console at `c`.
    fn puck(&self, c: [f32; 2]) -> [f32; 2] {
        let limit = self.desk_half - 0.06;
        [c[0].clamp(-limit, limit), desk::BRIDGE_Z]
    }

    pub fn eye(&self) -> V3 {
        [0.0, EAR, 0.0]
    }
}

/// Rows of the measured light table.
const L_WALL: f32 = 0.0;
const L_BAND: f32 = 1.0;
const L_CENTRE: f32 = 2.0;
const L_SIDE: f32 = 3.0;

/// Light table address: `u` along the panel, `v` up it. `u` above 1 fades out behind the listener.
fn lit(row: f32, u: f32, v: f32) -> [f32; 2] {
    [u, (row + 0.0625 + 0.875 * v.clamp(0.0, 1.0)) * 0.25]
}

struct Builder<'a> {
    m: &'a mut Mesh,
    cut: Cut,
    pitch: f32,
}

/// Dark joint around a panel, and the plain wood edge inside that.
const JOINT: f32 = 0.007;
const EDGE: f32 = 0.024;

impl Builder<'_> {
    /// A panel with a dark joint, a plain edge and holes in the middle. `u` runs along the
    /// panel's first edge. `light` gives the light table address.
    fn panel(
        &mut self,
        poly: &[V3],
        n: V3,
        mats: [u8; 2],
        rand: f32,
        light: &dyn Fn(V3) -> [f32; 2],
    ) {
        let (o, u) = (poly[0], norm(sub(poly[1], poly[0])));
        let v = cross(u, n);
        let v = if dot(v, sub(poly[2], poly[1])) < 0.0 {
            mul(v, -1.0)
        } else {
            v
        };
        let local = |p: V3| {
            let d = sub(p, o);
            [dot(d, u) - JOINT - EDGE, dot(d, v) - JOINT - EDGE]
        };
        let plain = |p: V3| {
            let q = local(p);
            ([q[0] + rand * 5.0, q[1] + rand * 9.0], light(p))
        };
        let part = Part::new(mats[0]).rand(rand);
        let Some(inner) = inset(poly, n, JOINT) else {
            self.m.poly(poly, n, &plain, &self.cut, part);
            return;
        };
        self.m
            .border(poly, &inner, n, &plain, &self.cut, Part::new(mat::JOINT));
        // Rectangles end on a whole hole; the edge takes up what is left over.
        let holes = inset(&inner, n, EDGE).map(|mut h| {
            if poly.len() == 4
                && dot(sub(poly[2], poly[1]), u).abs() < 1e-4
                && dot(sub(poly[3], poly[0]), u).abs() < 1e-4
            {
                for q in &mut h {
                    let l = local(*q);
                    let s = [snap(l[0], self.pitch) - l[0], snap(l[1], self.pitch) - l[1]];
                    *q = add(*q, add(mul(u, s[0]), mul(v, s[1])));
                }
            }
            h
        });
        let Some(holes) = holes else {
            self.m.poly(&inner, n, &plain, &self.cut, part);
            return;
        };
        self.m.border(&inner, &holes, n, &plain, &self.cut, part);
        let tile = 1.0 / (self.pitch * HOLES as f32);
        let drilled = |p: V3| {
            let q = local(p);
            ([q[0] * tile, q[1] * tile], light(p))
        };
        self.m.poly(
            &holes,
            n,
            &drilled,
            &self.cut,
            Part::new(mats[1]).rand(rand),
        );
    }

    /// Several panels side by side along a wall from `a` to `b`, between two heights.
    #[allow(clippy::too_many_arguments)]
    fn wall(
        &mut self,
        a: V3,
        b: V3,
        y: [f32; 2],
        n: V3,
        mats: [u8; 2],
        seed: f32,
        light: &dyn Fn(f32, f32) -> [f32; 2],
    ) {
        if y[1] - y[0] < 0.004 {
            return;
        }
        let along = sub(b, a);
        let len = dot(along, along).sqrt();
        let count = (len / 1.25).ceil().max(1.0) as usize;
        for i in 0..count {
            let at = |t: f32, y: f32| {
                let p = add(a, mul(along, t));
                [p[0], y, p[2]]
            };
            let (t0, t1) = (i as f32 / count as f32, (i + 1) as f32 / count as f32);
            let q = [at(t0, y[0]), at(t1, y[0]), at(t1, y[1]), at(t0, y[1])];
            let f = |p: V3| {
                light(
                    dot(sub(p, a), along) / (len * len),
                    (p[1] - y[0]) / (y[1] - y[0]),
                )
            };
            self.panel(&q, n, mats, (seed + i as f32 * 0.37).fract(), &f);
        }
    }
}

fn snap(x: f32, pitch: f32) -> f32 {
    if x <= pitch * 0.5 {
        return 0.0;
    }
    ((x + 0.002) / pitch).floor() * pitch
}

/// Distance between holes in a room this long from listener to window.
pub fn pitch(front: f32) -> f32 {
    PITCH * (front / 3.3).clamp(1.0, 2.2)
}

/// Fill `m` with the console, the stands and the room, nearest things first. `curve` is how far
/// the picture bends, 0 to 1; a bent picture needs flat things cut into shorter pieces.
pub fn build(l: &Layout, curve: f32, squeeze: f32, m: &mut Mesh) {
    m.clear();
    let cut = Cut {
        eye: l.eye(),
        share: 0.35 - 0.16 * curve,
    };
    let seg = if curve > 0.0 { 0.28 } else { 9.0 };
    desk::build(l.desk_half, l.floor, &cut, m);
    for i in 0..2 {
        support(l, &l.speaker(i), squeeze, seg, m);
    }
    let (w, h, f, s, y0) = (l.half_w, l.height, l.front, l.splay, l.wall_top);
    let low = l.floor;
    let [x1, wb, wt] = l.window;
    let (xs, xc, zc) = (0.848 * x1, 0.731 * x1, f - l.run);
    let zd = zc - s * (w - xc) / (w - xs).max(0.05);
    let zb = l.rear.min(zd - 0.2);
    let zs = f - s;

    window(l, &cut, seg, m);

    let mut b = Builder {
        m,
        cut,
        pitch: pitch(f),
    };
    let wood = [mat::WOOD, mat::PERF];
    let dark = [mat::BAND, mat::BAND_PERF];
    let ceil = [mat::CEIL, mat::CEIL_PERF];
    for sg in [-1.0f32, 1.0] {
        let p = |x: f32, y: f32, z: f32| [sg * x, y, z];
        let seed = if sg < 0.0 { 0.13 } else { 0.58 };
        // Splayed wall beside the window, then the side wall.
        let len = ((w - x1) * (w - x1) + s * s).sqrt();
        let n = [-sg * s / len, 0.0, -(w - x1) / len];
        let (a, c, e) = (p(x1, 0.0, f), p(w, 0.0, zs), p(w, 0.0, zb));
        let fade = |t: f32| 1.0 + t * (zs - zb) / 2.5;
        b.wall(a, c, [low, l.band], n, dark, seed, &|u, v| {
            lit(L_BAND, u, v)
        });
        b.wall(a, c, [l.band, y0], n, wood, seed + 0.2, &|u, v| {
            lit(L_WALL, u, v)
        });
        let ns = [-sg, 0.0, 0.0];
        b.wall(c, e, [low, l.band], ns, dark, seed + 0.3, &|u, v| {
            lit(L_BAND, fade(u), v)
        });
        b.wall(c, e, [l.band, y0], ns, wood, seed + 0.4, &|u, v| {
            lit(L_WALL, fade(u), v)
        });
        let upper = [p(w, y0, zs), p(w, h, zd), p(w, h, zb), p(w, y0, zb)];
        let to_u = |q: V3| lit(L_WALL, 1.0 + (zs - q[2]) / 2.5, 1.0);
        b.panel(&upper, ns, wood, 0.3, &to_u);
        // Leaning ceiling panel over the splayed wall, and the shadow gap where it oversails it.
        let side = [p(xs, y0, f), p(w, y0, zs), p(w, h, zd), p(xc, h, zc)];
        let mut nc = norm(cross(sub(side[1], side[0]), sub(side[3], side[0])));
        if nc[1] > 0.0 {
            nc = mul(nc, -1.0);
        }
        b.panel(&side, nc, ceil, seed + 0.1, &|q| {
            let t = (q[1] - y0) / (h - y0);
            lit(
                L_SIDE,
                (q[0].abs() - (xs + (xc - xs) * t)) / (w - (xs + (xc - xs) * t)).max(0.05),
                t,
            )
        });
        let gap = [p(xs, y0, f), p(x1, y0, f), p(w, y0, zs)];
        b.m.poly(
            &gap,
            [0.0, -1.0, 0.0],
            &|q| ([q[0], q[2]], lit(L_WALL, 0.5, 1.0)),
            &cut,
            Part::new(mat::JOINT),
        );
        // Flat ceiling behind: a side strip here, the middle one below.
        let to_l = |q: V3| lit(L_CENTRE, 1.0 + ((zc - q[2]) / 2.5).max(0.0), 1.0);
        let down = [0.0, -1.0, 0.0];
        let wedge = [p(xc, h, zc), p(w, h, zd), p(xc, h, zd)];
        b.m.poly(
            &wedge,
            down,
            &|q| ([q[0], q[2]], to_l(q)),
            &cut,
            Part::new(mat::CEIL).rand(0.4),
        );
        let rows = ((zd - zb) / 1.3).ceil().max(1.0) as usize;
        for i in 0..rows {
            let z = |i: usize| zd + (zb - zd) * i as f32 / rows as f32;
            let r = (seed + 0.23 * i as f32).fract();
            b.panel(
                &[
                    p(xc, h, z(i)),
                    p(w, h, z(i)),
                    p(w, h, z(i + 1)),
                    p(xc, h, z(i + 1)),
                ],
                down,
                ceil,
                r,
                &to_l,
            );
            if sg > 0.0 {
                let z0 = if i == 0 { zc } else { z(i) };
                b.panel(
                    &[
                        [-xc, h, z0],
                        [xc, h, z0],
                        [xc, h, z(i + 1)],
                        [-xc, h, z(i + 1)],
                    ],
                    down,
                    ceil,
                    1.0 - r,
                    &to_l,
                );
            }
        }
        // Floor.
        let floor = [
            p(0.0, low, f),
            p(x1, low, f),
            p(w, low, zs),
            p(w, low, zb),
            p(0.0, low, zb),
        ];
        b.m.poly(
            &floor,
            [0.0, 1.0, 0.0],
            &|q| ([q[0], q[2]], [0.0; 2]),
            &cut,
            Part::new(mat::FLOOR),
        );
        // Window wall between the frame and the splayed wall's top corner.
        let post = [p(xs, wt, f), p(x1, wt, f), p(x1, y0, f), p(xs, y0, f)];
        b.panel(&post, [0.0, 0.0, -1.0], wood, seed + 0.5, &|q| {
            lit(L_WALL, 0.0, (q[1] - l.band) / (y0 - l.band).max(0.1))
        });
    }
    let lean = [[-xs, y0, f], [xs, y0, f], [xc, h, zc], [-xc, h, zc]];
    let nl = norm([0.0, -(f - zc), -(h - y0)]);
    b.panel(&lean, nl, ceil, 0.33, &|q| {
        let t = (q[1] - y0) / (h - y0);
        lit(L_CENTRE, 0.5 + 0.5 * q[0] / (xs + (xc - xs) * t), t)
    });
    // Above the window: a dark recess, then wood in a tall room.
    let ys = (wt + 0.153).min(y0);
    let n = [0.0, 0.0, -1.0];
    let slot = [[-xs, wt, f], [xs, wt, f], [xs, ys, f], [-xs, ys, f]];
    b.m.poly(
        &slot,
        n,
        &|q| ([0.0; 2], [0.0, (q[1] - wt) / (ys - wt)]),
        &cut,
        Part::new(mat::SLOT),
    );
    if y0 - ys > 0.05 {
        b.wall(
            [-xs, 0.0, f],
            [xs, 0.0, f],
            [ys, y0],
            n,
            wood,
            0.44,
            &|_, v| lit(L_WALL, 0.0, v),
        );
    }
    b.wall(
        [-x1, 0.0, f],
        [x1, 0.0, f],
        [low, wb],
        n,
        dark,
        0.71,
        &|_, v| lit(L_BAND, 0.2, v),
    );
}

/// Timber frame, dark lining and the recording hall behind the glass.
fn window(l: &Layout, cut: &Cut, seg: f32, m: &mut Mesh) {
    let f = l.front;
    let [x1, y0, y1] = l.window;
    let (side, low, top) = (0.036, 0.066, 0.110);
    let p = |r| Part::new(mat::TIMBER).rand(r);
    let (z0, z1) = (f - 0.05, f + 0.02);
    m.bevel_box([-x1, y1 - top, z0], [x1, y1, z1], 0.004, 0, seg, p(0.2));
    m.bevel_box([-x1, y0, z0], [x1, y0 + low, z1], 0.004, 0, seg, p(0.5));
    for s in [-1.0f32, 1.0] {
        let (a, b) = (s * x1, s * (x1 - side));
        m.bevel_box(
            [a.min(b), y0 + low, z0],
            [a.max(b), y1 - top, z1],
            0.004,
            1,
            seg,
            p(0.5 + 0.3 * s),
        );
    }
    // Lining: four faces going back to the glass, with a thin timber bead at the end.
    let (xi, yb, yt, zg) = (x1 - 0.069, y0 + low, y1 - top, f + 0.17);
    let k = Part::new(mat::LINING);
    let map = |q: V3| ([q[0] + q[1], q[2]], [0.0; 2]);
    let ring = |x: f32, a: f32, b: f32, z: f32| [[-x, a, z], [x, a, z], [x, b, z], [-x, b, z]];
    let (r0, r1) = (ring(x1 - side, yb, yt, z1), ring(xi, yb, yt, zg));
    let (r2, r3) = (
        ring(xi - 0.012, yb + 0.010, yt - 0.012, zg),
        ring(xi - 0.020, yb + 0.018, yt - 0.020, zg),
    );
    let normals = [
        [0.0, 1.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, -1.0, 0.0],
        [1.0, 0.0, 0.0],
    ];
    for i in 0..4 {
        let j = (i + 1) % 4;
        // The sides are timber too, deep in shade.
        let face = if i % 2 == 1 {
            Part::new(mat::TIMBER).ao(0.3)
        } else {
            k
        };
        m.poly(&[r0[i], r0[j], r1[j], r1[i]], normals[i], &map, cut, face);
        m.poly(
            &[r1[i], r1[j], r2[j], r2[i]],
            [0.0, 0.0, -1.0],
            &map,
            cut,
            k,
        );
        m.poly(
            &[r2[i], r2[j], r3[j], r3[i]],
            [0.0, 0.0, -1.0],
            &map,
            cut,
            Part::new(mat::TIMBER).ao(0.35),
        );
    }

    // The hall: a big box. The picture of it is thrown onto the box from the spot it was taken,
    // so moving the window shifts near and far parts by different amounts.
    // A larger window gets a larger hall, so the picture always reaches past its edges.
    // In a shallow room it is larger still, or the window would show past the picture's sides.
    let across = xi / zg;
    let reach = f / (2.7 / across + HALL_FROM - 2.7 / HALL_EDGE).max(0.2);
    let k = (x1 / 1.285)
        .max((y1 - top - EAR) / 0.48)
        .max(reach)
        .max(1.0);
    let from = f - HALL_FROM * k;
    let (hw, fl, back, start) = (2.7 * k, EAR - 1.9 * k, from + 16.7 * k, zg + 0.001);
    let c = |z: f32| {
        EAR + k * if z < 7.6 {
            1.6 - (z - 3.5) * 0.1512
        } else {
            0.98 - (z - 7.6) * 0.155
        }
    };
    let hall = Part::new(mat::HALL);
    let thrown = |q: V3| ([q[0], EAR - q[1]], [q[2] - from, 0.0]);
    let zs = [3.471, 7.6, 16.7];
    for i in 0..2 {
        let (za, zb) = ((from + zs[i] * k).max(start), from + zs[i + 1] * k);
        let (ca, cb) = (c(zs[i]), c(zs[i + 1]));
        m.poly(
            &[[-hw, ca, za], [hw, ca, za], [hw, cb, zb], [-hw, cb, zb]],
            [0.0, -1.0, 0.0],
            &thrown,
            cut,
            hall,
        );
        for s in [-1.0f32, 1.0] {
            let x = s * hw;
            m.poly(
                &[[x, fl, za], [x, fl, zb], [x, cb, zb], [x, ca, za]],
                [-s, 0.0, 0.0],
                &thrown,
                cut,
                hall,
            );
        }
        m.poly(
            &[[-hw, fl, za], [hw, fl, za], [hw, fl, zb], [-hw, fl, zb]],
            [0.0, 1.0, 0.0],
            &thrown,
            cut,
            hall,
        );
    }
    let top = c(16.7);
    m.poly(
        &[
            [-hw, fl, back],
            [hw, fl, back],
            [hw, top, back],
            [-hw, top, back],
        ],
        [0.0, 0.0, -1.0],
        &thrown,
        cut,
        hall,
    );
}

/// What holds a speaker up: a floor stand, or a tray and rail on the console.
fn support(l: &Layout, s: &Spot, squeeze: f32, seg: f32, m: &mut Mesh) {
    let p = Part::new(mat::STEEL);
    let (c, f) = s.under();
    let (right, out): (V3, V3) = ([-f[1], 0.0, f[0]], [f[0], 0.0, f[1]]);
    let up: V3 = [0.0, 1.0, 0.0];
    let level = [right, up, out];
    let tilted = [s.right, s.up, s.out];
    // Tray right under the cabinet, tipped with it.
    let tray = s.at([0.0, speaker::BOTTOM - 0.0065, -0.112]);
    let wide = 0.098 * squeeze;
    m.turned_box(tray, tilted, [wide, 0.0060, 0.100], 0.002, seg, p.ao(0.9));
    m.turned_box(
        s.at([0.0, speaker::BOTTOM - 0.001, -0.030]),
        tilted,
        [0.012, 0.0045, 0.012],
        0.001,
        9.0,
        p.ao(0.5),
    );
    let below = tray[1] - 0.010;
    // Posts stand upright, so their tops are cut at a slant to meet the underside of the tray.
    let slope = s.out[1] / (s.out[0] * s.out[0] + s.out[2] * s.out[2]).sqrt().max(1e-6);
    let slant = |m: &mut Mesh, first: usize, middle: f32| {
        for v in &mut m.verts[first..] {
            if v.pos[1] > middle {
                v.pos[1] += slope * ((v.pos[0] - tray[0]) * f[0] + (v.pos[2] - tray[2]) * f[1]);
            }
        }
    };
    if l.on_console {
        // Nearest point of the meter bridge, a puck on it, and a rail from there to the speaker.
        let a = l.puck(c);
        let y = desk::BRIDGE_TOP + 0.0055;
        m.turned_box(
            [a[0], y - 0.002, a[1]],
            [[1.0, 0.0, 0.0], up, [0.0, 0.0, 1.0]],
            [0.075, 0.0035, 0.032],
            0.0015,
            seg,
            p,
        );
        let d = [c[0] - a[0], c[1] - a[1]];
        let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
        if len > 0.02 {
            let dir = [d[0] / len, d[1] / len];
            let mid = [a[0] + d[0] * 0.5, y, a[1] + d[1] * 0.5];
            let axes = [[-dir[1], 0.0, dir[0]], up, [dir[0], 0.0, dir[1]]];
            m.turned_box(
                mid,
                axes,
                [0.024, 0.0045, len * 0.5 + 0.024],
                0.0015,
                seg,
                p,
            );
        }
        let post = below - (y + 0.004);
        if post > 0.002 {
            let (first, middle) = (m.verts.len(), y + 0.004 + post * 0.5);
            m.turned_box(
                [c[0], middle, c[1]],
                level,
                [0.024, post * 0.5 + 0.003, 0.024],
                0.002,
                seg,
                p,
            );
            slant(m, first, middle);
        }
        return;
    }
    let (mut c, mut below) = (c, below);
    if l.stand_off > 0.0 {
        let side = l.stand_off * s.pos[0].signum();
        let arm = [side, slope * side * f[0], 0.0];
        let long = dot(arm, arm).sqrt();
        let dir = mul(arm, 1.0 / long);
        let mid = add(tray, add(mul(arm, 0.5), mul(s.up, -0.0095)));
        let axes = [dir, s.up, cross(dir, s.up)];
        m.turned_box(
            mid,
            axes,
            [long * 0.5 + 0.07, 0.0045, 0.045],
            0.0015,
            seg,
            p,
        );
        c[0] += side;
        below -= 0.006;
    }
    let plate = 0.014;
    m.turned_box(
        [c[0], l.floor + plate * 0.5 + 0.004, c[1]],
        level,
        [BASE[0], plate * 0.5, BASE[1]],
        0.003,
        seg,
        p,
    );
    let tall = (below - l.floor - plate) * 0.5 + 0.004;
    for x in [-0.0535f32, 0.0535] {
        let q = add(
            [c[0], l.floor + plate + tall, c[1]],
            mul(right, x * squeeze),
        );
        let first = m.verts.len();
        m.turned_box(
            q,
            level,
            [0.034 * squeeze, tall, 0.040],
            0.004,
            seg,
            p.ao(0.55),
        );
        slant(m, first, q[1]);
    }
}

/// Where the rail under each speaker runs over the console, as x, z to x, z. Far off if none.
pub fn rails(l: &Layout) -> [[f32; 4]; 2] {
    [0, 1].map(|i| {
        if !l.on_console {
            return [0.0, -99.0, 0.0, -99.0];
        }
        let (c, _) = l.speaker(i).under();
        let a = l.puck(c);
        [a[0], a[1], c[0], c[1]]
    })
}

/// How strongly the panel holes show, and how far the ceiling has turned to fabric.
pub fn treatment(soft: f32) -> [f32; 2] {
    [ramp(soft, 0.05, 0.40), ramp(soft, 0.70, 1.0)]
}
