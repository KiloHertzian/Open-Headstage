//! The mixing console. It never moves, and the eye never moves, so its face is a picture seen
//! from exactly the right spot; the shape below only decides what it hides and what hides it.

use crate::scene::mat;
use crate::scene::mesh::{Cut, Mesh, Part, V3, cross, norm, sub};

/// Console sections repeat every `BAY` metres, starting `MIDDLE` from the centre line.
pub const MIDDLE: f32 = 0.143;
pub const BAY: f32 = 0.332;
/// Front edge of the armrest, and the back of the console.
pub const FRONT: f32 = 0.664;
pub const BACK: f32 = 1.130;
/// Top of the meter bridge, where close speakers rest, and its middle.
pub const BRIDGE_TOP: f32 = 0.979;
pub const BRIDGE_Z: f32 = 1.078;

/// Side view as z and y, from the back of the bridge round to the floor under the armrest.
const PROFILE: [[f32; 2]; 16] = [
    [BACK, 0.0],
    [BACK, 0.966],
    [1.115, BRIDGE_TOP],
    [1.034, BRIDGE_TOP],
    [1.000, 0.900],
    [0.775, 0.848],
    [0.720, 0.850],
    [0.700, 0.848],
    [0.684, 0.841],
    [0.672, 0.828],
    [0.666, 0.812],
    [FRONT, 0.790],
    [FRONT, 0.772],
    [0.700, 0.764],
    [0.730, 0.764],
    [0.730, 0.0],
];
/// Index of the first point past the photographed face.
const FACE_END: usize = 12;

/// Half the console's width: seven sections, or as much of them as a narrow room can hold.
/// The ends slide in with the walls, so sections never come and go.
pub fn half_width(half_room: f32) -> f32 {
    (half_room - 0.25).clamp(MIDDLE + BAY, MIDDLE + 3.0 * BAY)
}

/// Wood panels under the armrest, one to each section, with dark gaps and a dark foot.
fn front_panels(half: f32, floor: f32, m: &mut Mesh, cut: &Cut) {
    let z = PROFILE[PROFILE.len() - 1][0];
    let top = PROFILE[PROFILE.len() - 2][1];
    let n = [0.0, 0.0, -1.0];
    let mut edges = vec![-MIDDLE, MIDDLE];
    let mut x = MIDDLE + BAY;
    while x < half - 0.02 {
        edges.insert(0, -x);
        edges.push(x);
        x += BAY;
    }
    edges.insert(0, -half);
    edges.push(half);
    for (i, w) in edges.windows(2).enumerate() {
        let quad = |x0: f32, x1: f32, y0: f32, y1: f32| {
            [[x0, y0, z], [x1, y0, z], [x1, y1, z], [x0, y1, z]]
        };
        let (outer, inner) = (
            quad(w[0], w[1], floor, top),
            quad(w[0] + 0.004, w[1] - 0.004, floor + 0.09, top - 0.03),
        );
        let map = |p: V3| ([p[1], p[0]], [0.0; 2]);
        m.border(&outer, &inner, n, &map, cut, Part::new(mat::LINING).ao(0.2));
        m.poly(
            &inner,
            n,
            &map,
            cut,
            Part::new(mat::DESK_BODY).rand((i as f32 * 0.37).fract()),
        );
    }
}

pub fn build(half: f32, floor: f32, cut: &Cut, m: &mut Mesh) {
    let profile = PROFILE.map(|[z, y]| [z, if y == 0.0 { floor } else { y }]);
    for (i, w) in profile.windows(2).enumerate().skip(1) {
        let (a, b) = (w[0], w[1]);
        let q: [V3; 4] = [
            [-half, a[1], a[0]],
            [half, a[1], a[0]],
            [half, b[1], b[0]],
            [-half, b[1], b[0]],
        ];
        let n = norm(cross(sub(q[3], q[0]), sub(q[1], q[0])));
        if i + 2 == PROFILE.len() {
            front_panels(half, floor, m, cut);
        } else {
            let part = if i < FACE_END {
                Part::new(mat::DESK)
            } else {
                Part::new(mat::LINING)
            };
            m.poly(&q, n, &|p| ([p[0], p[1]], [0.0; 2]), cut, part);
        }
    }
    // A walnut cheek closes each end, a finger higher than the console itself.
    for s in [-1.0f32, 1.0] {
        let (x0, x1) = (s * half, s * (half + 0.028));
        for w in profile.windows(2).skip(1) {
            let lift = |p: [f32; 2]| [p[0] - 0.004, p[1] + if p[1] > floor { 0.008 } else { 0.0 }];
            let (a, b) = (lift(w[0]), lift(w[1]));
            let q: [V3; 4] = [
                [x0.min(x1), a[1], a[0]],
                [x0.max(x1), a[1], a[0]],
                [x0.max(x1), b[1], b[0]],
                [x0.min(x1), b[1], b[0]],
            ];
            let n = norm(cross(sub(q[3], q[0]), sub(q[1], q[0])));
            m.poly(
                &q,
                n,
                &|p| ([p[0], p[2] + p[1]], [0.0; 2]),
                cut,
                Part::new(mat::TIMBER).ao(0.45),
            );
        }
    }
}
