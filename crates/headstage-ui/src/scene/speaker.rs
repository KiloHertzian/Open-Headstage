//! The monitor: a graphite front plate on a curved walnut body, two woofers with a mid/tweeter
//! between them. Everything about its shape lives in this file.
//!
//! Local axes: the origin is the tweeter centre on the front plate, x to the viewer's right,
//! y up, z out of the front towards the listener. Metres.

use crate::scene::mat;
use crate::scene::mesh::{Mesh, Part, Ring, V3, cross, dot, norm, profile, sub};

pub const TOP: f32 = 0.200;
pub const BOTTOM: f32 = -0.196;
pub const HALF_WIDTH: f32 = 0.110;
pub const DEPTH: f32 = 0.245;

/// Front plate: half width, bottom, top, thickness.
pub const PLATE: [f32; 4] = [0.0885, -0.1795, 0.1845, 0.013];
const WOOFERS: [f32; 2] = [0.108, -0.106];
const SEGS: u32 = 64;

/// Body outline from front to back: depth, half width, half height. Its middle is `BODY_Y` up.
pub const BODY: [[f32; 3]; 9] = [
    [-0.0120, 0.0870, 0.1800],
    [-0.0122, 0.0975, 0.1865],
    [-0.0150, 0.1005, 0.1885],
    [-0.0260, 0.1020, 0.1900],
    [-0.0600, 0.1060, 0.1940],
    [-0.1000, 0.1095, 0.1975],
    [-0.1600, 0.1060, 0.1950],
    [-0.2200, 0.0920, 0.1800],
    [-0.2430, 0.0780, 0.1660],
];
pub const BODY_Y: f32 = 0.0022;
/// Radius of the body's rounded corners, seen from the front.
pub const ROUND: f32 = 0.020;

fn arc(c: [f32; 2], r: [f32; 2], a0: f32, a1: f32, n: usize) -> Vec<[f32; 2]> {
    (0..=n)
        .map(|i| {
            let a = (a0 + (a1 - a0) * i as f32 / n as f32).to_radians();
            [c[0] + r[0] * a.cos(), c[1] + r[1] * a.sin()]
        })
        .collect()
}

fn curve(from: [f32; 2], ctrl: [f32; 2], to: [f32; 2], n: usize) -> Vec<[f32; 2]> {
    (0..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            let (a, b, c) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t);
            [
                a * from[0] + b * ctrl[0] + c * to[0],
                a * from[1] + b * ctrl[1] + c * to[1],
            ]
        })
        .collect()
}

/// Dome in a wide, shallow waveguide that starts flush with the plate, so it has no ring.
fn tweeter() -> Vec<Ring> {
    profile(&[
        (
            mat::GUIDE,
            curve([0.0390, 0.0], [0.0290, -0.0080], [0.0125, -0.0135], 14),
        ),
        (mat::GAP, vec![[0.0125, -0.0135], [0.0120, -0.0150]]),
        (
            mat::DOME,
            arc([0.0, -0.0140], [0.0116, 0.0112], 0.0, 90.0, 10),
        ),
    ])
}

/// Radius of the shallow seat a woofer is screwed into, and of the ring of screws.
const SEAT: f32 = 0.0655;
const SCREWS: f32 = 0.0608;

/// Woofer: shallow seat, thin bright rim, rubber roll, matte cone and dust cap.
fn woofer() -> Vec<Ring> {
    profile(&[
        (
            mat::FLANGE,
            curve([SEAT, 0.0], [0.0610, -0.0050], [0.0565, -0.0060], 8),
        ),
        (
            mat::GAP,
            vec![[0.0565, -0.0060], [0.0560, -0.0090], [0.0548, -0.0090]],
        ),
        (
            mat::RIM,
            arc([0.0529, -0.0072], [0.0017, 0.0022], 0.0, 180.0, 6),
        ),
        (
            mat::ROLL,
            arc([0.0484, -0.0092], [0.0028, 0.0022], 0.0, 180.0, 10),
        ),
        (
            mat::CONE,
            curve([0.0456, -0.0094], [0.0330, -0.0200], [0.0157, -0.0250], 14),
        ),
        (
            mat::CAP,
            arc([0.0, -0.0243], [0.0157, 0.0125], 0.0, 90.0, 12),
        ),
    ])
}

/// Fill between a driver's hole and the straight outline of the front around it.
fn front_cell(m: &mut Mesh, cy: f32, hole: f32, poly: &[[f32; 2]], p: Part) {
    let mut angles: Vec<f32> = (0..SEGS)
        .map(|s| s as f32 / SEGS as f32 * std::f32::consts::TAU)
        .collect();
    for q in poly {
        angles.push((q[1] - cy).atan2(q[0]).rem_euclid(std::f32::consts::TAU));
    }
    angles.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let edge = |a: f32| -> [f32; 2] {
        let (dy, dx) = a.sin_cos();
        let mut best = f32::MAX;
        for i in 0..poly.len() {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            let (ex, ey) = (b[0] - a[0], b[1] - a[1]);
            let den = dx * ey - dy * ex;
            if den.abs() < 1e-9 {
                continue;
            }
            let (ax, ay) = (a[0], a[1] - cy);
            let t = (ax * ey - ay * ex) / den;
            let u = (ax * dy - ay * dx) / den;
            if t > 0.0 && (-1e-3..=1.001).contains(&u) {
                best = best.min(t);
            }
        }
        [dx * best, cy + dy * best]
    };
    let n = [0.0, 0.0, 1.0];
    let base = m.verts.len() as u32;
    let count = angles.len() as u32;
    for a in angles.iter().chain(angles.first()) {
        let (s, c) = a.sin_cos();
        let e = edge(*a);
        m.vert(
            [hole * c, cy + hole * s, 0.0],
            n,
            [hole * c, cy + hole * s],
            p,
        );
        m.vert([e[0], e[1], 0.0], n, e, p);
    }
    for i in 0..count {
        let k = base + i * 2;
        m.quad_idx(k, k + 1, k + 3, k + 2);
    }
}

/// Points round a rectangle with rounded corners, anticlockwise.
fn outline(hw: f32, hh: f32, cy: f32, r: f32, steps: usize) -> Vec<[f32; 2]> {
    let mut v = Vec::new();
    for (q, (sx, sy)) in [(1.0f32, 1.0f32), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)]
        .into_iter()
        .enumerate()
    {
        for i in 0..=steps {
            let a = (q as f32 + i as f32 / steps as f32) * std::f32::consts::FRAC_PI_2;
            v.push([
                sx * (hw - r) + r * a.cos(),
                cy + sy * (hh - r) + r * a.sin(),
            ]);
        }
    }
    v
}

/// Skin over a row of outlines, with smooth normals. Grain follows the outline.
/// The first ring may be darker, for the shadow in a corner.
fn skin(m: &mut Mesh, rings: &[(f32, Vec<[f32; 2]>)], first: f32, p: Part) {
    let k = rings[0].1.len();
    let at = |i: usize, j: usize| -> V3 {
        let q = rings[i].1[j % k];
        [q[0], q[1], rings[i].0]
    };
    let base = m.verts.len() as u32;
    let mut deep = 0.0;
    for i in 0..rings.len() {
        if i > 0 {
            let d = sub(at(i, 0), at(i - 1, 0));
            deep += dot(d, d).sqrt();
        }
        let mut round = 0.0;
        for j in 0..=k {
            let along = sub(at(i, j + 1), at(i, j + k - 1));
            let back = sub(
                at((i + 1).min(rings.len() - 1), j),
                at(i.saturating_sub(1), j),
            );
            let mut n = norm(cross(along, back));
            let q = at(i, j);
            if n[0] * q[0] + n[1] * (q[1] - BODY_Y) < 0.0 {
                n = [-n[0], -n[1], -n[2]];
            }
            if j > 0 {
                let d = sub(q, at(i, j - 1));
                round += dot(d, d).sqrt();
            }
            m.vert(q, n, [deep, round], if i == 0 { p.ao(first) } else { p });
        }
    }
    let row = k as u32 + 1;
    for i in 0..rings.len() as u32 - 1 {
        for j in 0..k as u32 {
            let a = base + i * row + j;
            m.quad_idx(a, a + 1, a + row + 1, a + row);
        }
    }
}

/// Flat lid over an outline.
fn lid(m: &mut Mesh, ring: &[[f32; 2]], z: f32, n: V3, p: Part) {
    let base = m.verts.len() as u32;
    for q in ring {
        m.vert([q[0], q[1], z], n, *q, p);
    }
    for i in 1..ring.len() as u32 - 1 {
        m.tri(base, base + i, base + i + 1);
    }
}

pub fn build() -> Mesh {
    let mut m = Mesh::default();
    let [hw, y0, y1, thick] = PLATE;
    let slab = Part::new(mat::SLAB);
    let e = 0.0014; // width of the soft edge round the plate
    let (iw, ib, it) = (hw - e, y0 + e, y1 - e);
    let cell = |a: f32, b: f32| [[iw, b], [-iw, b], [-iw, a], [iw, a]];
    front_cell(&mut m, WOOFERS[0], SEAT, &cell(0.0408, it), slab);
    front_cell(&mut m, 0.0, 0.039, &cell(-0.0398, 0.0408), slab);
    front_cell(&mut m, WOOFERS[1], SEAT, &cell(ib, -0.0398), slab);
    let (cy, hh) = ((y0 + y1) * 0.5, (y1 - y0) * 0.5);
    let ring = |d: f32| outline(hw - d, hh - d, cy, 0.0015, 2);
    skin(
        &mut m,
        &[(0.0, ring(e)), (-0.35 * e, ring(0.35 * e)), (-e, ring(0.0))],
        1.0,
        slab,
    );
    skin(
        &mut m,
        &[(-e, ring(0.0)), (-thick, ring(0.0))],
        0.5,
        slab.ao(0.2),
    );

    let body: Vec<_> = BODY
        .iter()
        .map(|b| (b[0], outline(b[1], b[2], BODY_Y, ROUND, 6)))
        .collect();
    skin(&mut m, &body, 0.0, Part::new(mat::WALNUT));
    // The shadow line between the plate and the wood.
    let line = |w: f32, h: f32| outline(w, h, BODY_Y, 0.008, 6);
    skin(
        &mut m,
        &[
            (-0.0118, line(0.0870, 0.1800)),
            (-0.0118, line(0.0922, 0.1838)),
        ],
        1.0,
        Part::new(mat::GAP),
    );
    let last = &body[BODY.len() - 1];
    lid(
        &mut m,
        &last.1,
        last.0,
        [0.0, 0.0, -1.0],
        Part::new(mat::WALNUT).ao(0.4),
    );

    for y in WOOFERS {
        m.lathe(0.0, y, &woofer(), SEGS);
        for i in 0..8 {
            let a = (i as f32 * 45.0).to_radians();
            let head = [(0.0018, -0.0040), (0.0, -0.0036)].map(|(r, z)| Ring {
                r,
                z,
                n: [0.0, 1.0],
                mat: mat::SCREW,
                ao: 1.0,
            });
            m.lathe(SCREWS * a.cos(), y + SCREWS * a.sin(), &head, 10);
        }
    }
    m.lathe(0.0, 0.0, &tweeter(), SEGS);
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mesh_stays_inside_the_box_used_for_clearances() {
        for v in &build().verts {
            let p = v.pos;
            assert!(p[0].abs() <= HALF_WIDTH + 1e-4 && p[1] <= TOP + 1e-4 && p[1] >= BOTTOM - 1e-4);
            assert!(p[2] <= 1e-3 && p[2] >= -DEPTH);
            assert!((dot(v.nrm, v.nrm) - 1.0).abs() < 1e-3);
        }
    }
}
