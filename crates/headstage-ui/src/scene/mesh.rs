//! A small mesh builder: flat and bevelled boxes, lofted outlines and turned profiles.
//!
//! Coordinates are metres. Texture coordinates are metres too, with `v` running along the
//! grain, so one texture scale per material works for every part.

pub type V3 = [f32; 3];

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Vertex {
    pub pos: V3,
    pub nrm: V3,
    pub uv: [f32; 2],
    /// Where to look up the light falling on walls and ceiling.
    pub luv: [f32; 2],
    /// Material number, ambient openness, a per-part random value, spare.
    pub tag: [u8; 4],
}

#[derive(Default)]
pub struct Mesh {
    pub verts: Vec<Vertex>,
    pub idx: Vec<u32>,
}

pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn mul(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub fn norm(a: V3) -> V3 {
    let l = dot(a, a).sqrt().max(1e-9);
    mul(a, 1.0 / l)
}
pub fn ramp(x: f32, a: f32, b: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How finely flat parts are cut up, as a share of their distance from the eye. The wide view
/// bends straight lines, and the wall light is looked up at the corners, so both need short edges.
#[derive(Clone, Copy)]
pub struct Cut {
    pub eye: V3,
    pub share: f32,
}

impl Cut {
    /// Only looks at the edge itself, so two parts that share an edge always split it alike.
    fn too_long(&self, a: V3, b: V3) -> f32 {
        let (e, m) = (sub(b, a), sub(mul(add(a, b), 0.5), self.eye));
        let limit = self.share * dot(m, m).sqrt().max(0.4);
        dot(e, e).sqrt() / limit
    }
}

/// Texture and light coordinates for a point.
pub type Map<'a> = &'a dyn Fn(V3) -> ([f32; 2], [f32; 2]);

/// Move every side of a flat convex shape inwards by `d`. None when nothing would be left.
pub fn inset(poly: &[V3], n: V3, d: f32) -> Option<Vec<V3>> {
    let k = poly.len();
    let mid = mul(
        poly.iter().fold([0.0; 3], |a, q| add(a, *q)),
        1.0 / k as f32,
    );
    // Inward direction and distance of each side.
    let sides: Vec<(V3, f32)> = (0..k)
        .map(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % k]);
            let mut w = norm(cross(n, sub(b, a)));
            if dot(w, sub(mid, a)) < 0.0 {
                w = mul(w, -1.0);
            }
            (w, dot(w, a) + d)
        })
        .collect();
    if sides.iter().any(|s| dot(s.0, mid) - s.1 < 0.25 * d) {
        return None;
    }
    let c = dot(n, poly[0]);
    (0..k)
        .map(|i| {
            // The corner is where two moved sides meet in the plane of the shape.
            let ((a, da), (b, db)) = (sides[(i + k - 1) % k], sides[i]);
            let det = dot(a, cross(b, n));
            if det.abs() < 1e-5 {
                return None;
            }
            let p = add(
                add(mul(cross(b, n), da), mul(cross(n, a), db)),
                mul(cross(a, b), c),
            );
            Some(mul(p, 1.0 / det))
        })
        .collect()
}

/// Surface settings shared by the vertices of one part.
#[derive(Clone, Copy)]
pub struct Part {
    pub mat: u8,
    pub ao: f32,
    pub rand: f32,
}

impl Part {
    pub fn new(mat: u8) -> Self {
        Part {
            mat,
            ao: 1.0,
            rand: 0.5,
        }
    }
    pub fn rand(mut self, r: f32) -> Self {
        self.rand = r;
        self
    }
    pub fn ao(mut self, a: f32) -> Self {
        self.ao = a;
        self
    }
    fn tag(&self) -> [u8; 4] {
        [
            self.mat,
            (self.ao.clamp(0.0, 1.0) * 255.0) as u8,
            (self.rand.clamp(0.0, 1.0) * 255.0) as u8,
            0,
        ]
    }
}

impl Mesh {
    pub fn clear(&mut self) {
        self.verts.clear();
        self.idx.clear();
    }

    pub fn vert(&mut self, pos: V3, nrm: V3, uv: [f32; 2], p: Part) -> u32 {
        self.verts.push(Vertex {
            pos,
            nrm,
            uv,
            luv: [0.0; 2],
            tag: p.tag(),
        });
        (self.verts.len() - 1) as u32
    }

    pub fn tri(&mut self, a: u32, b: u32, c: u32) {
        self.idx.extend_from_slice(&[a, b, c]);
    }

    pub fn quad_idx(&mut self, a: u32, b: u32, c: u32, d: u32) {
        self.idx.extend_from_slice(&[a, b, c, a, c, d]);
    }

    fn cut_tri(&mut self, t: [V3; 3], n: V3, map: Map, cut: &Cut, p: Part) {
        let long = [0, 1, 2].map(|i| cut.too_long(t[i], t[(i + 1) % 3]));
        let i = (0..3).fold(0, |b, i| if long[i] > long[b] { i } else { b });
        if long[i] <= 1.0 {
            let base = self.verts.len() as u32;
            for q in t {
                let (uv, luv) = map(q);
                self.verts.push(Vertex {
                    pos: q,
                    nrm: n,
                    uv,
                    luv,
                    tag: p.tag(),
                });
            }
            self.tri(base, base + 1, base + 2);
            return;
        }
        let (a, b, c) = (t[i], t[(i + 1) % 3], t[(i + 2) % 3]);
        let m = mul(add(a, b), 0.5);
        self.cut_tri([a, m, c], n, map, cut, p);
        self.cut_tri([m, b, c], n, map, cut, p);
    }

    /// A flat convex shape.
    pub fn poly(&mut self, pts: &[V3], n: V3, map: Map, cut: &Cut, p: Part) {
        for i in 1..pts.len() - 1 {
            self.cut_tri([pts[0], pts[i], pts[i + 1]], n, map, cut, p);
        }
    }

    /// The band between a flat shape and the same shape moved inwards.
    pub fn border(&mut self, outer: &[V3], inner: &[V3], n: V3, map: Map, cut: &Cut, p: Part) {
        let k = outer.len();
        for i in 0..k {
            let j = (i + 1) % k;
            self.poly(&[outer[i], outer[j], inner[j], inner[i]], n, map, cut, p);
        }
    }

    /// A bevelled box standing at `c`, turned to the given axes. `half` is its half size.
    pub fn turned_box(&mut self, c: V3, axes: [V3; 3], half: V3, bevel: f32, seg: f32, p: Part) {
        let first = self.verts.len();
        self.bevel_box(mul(half, -1.0), half, bevel, 1, seg, p);
        let turn = |q: V3| {
            add(
                add(mul(axes[0], q[0]), mul(axes[1], q[1])),
                mul(axes[2], q[2]),
            )
        };
        for v in &mut self.verts[first..] {
            v.pos = add(c, turn(v.pos));
            v.nrm = norm(turn(v.nrm));
        }
    }

    /// A flat parallelogram `o`, `o+u`, `o+u+v`, `o+v`, cut into cells no longer than `seg`.
    /// Texture `v` follows the edge `v`.
    #[allow(clippy::too_many_arguments)]
    pub fn patch(&mut self, o: V3, u: V3, v: V3, n: V3, uv0: [f32; 2], seg: f32, p: Part) {
        let (lu, lv) = (dot(u, u).sqrt(), dot(v, v).sqrt());
        let nu = ((lu / seg).ceil() as u32).clamp(1, 96);
        let nv = ((lv / seg).ceil() as u32).clamp(1, 96);
        let base = self.verts.len() as u32;
        for j in 0..=nv {
            let tj = j as f32 / nv as f32;
            for i in 0..=nu {
                let ti = i as f32 / nu as f32;
                let pos = add(o, add(mul(u, ti), mul(v, tj)));
                self.vert(pos, n, [uv0[0] + lu * ti, uv0[1] + lv * tj], p);
            }
        }
        for j in 0..nv {
            for i in 0..nu {
                let a = base + j * (nu + 1) + i;
                self.quad_idx(a, a + 1, a + nu + 2, a + nu + 1);
            }
        }
    }

    /// An axis-aligned box with small bevelled edges. The bevel normals run smoothly from one
    /// face to the next, so an edge catches a thin line of light like a real one.
    /// `grain` is the axis the texture runs along (0, 1 or 2).
    pub fn bevel_box(&mut self, lo: V3, hi: V3, bevel: f32, grain: usize, seg: f32, p: Part) {
        let b = bevel.min(0.45 * (0..3).map(|k| hi[k] - lo[k]).fold(f32::MAX, f32::min));
        let shift = [p.rand * 7.3, p.rand * 13.7];
        for axis in 0..3 {
            let (mut ua, mut va) = ((axis + 1) % 3, (axis + 2) % 3);
            if ua == grain {
                std::mem::swap(&mut ua, &mut va);
            }
            for side in 0..2 {
                let mut o = [0.0; 3];
                o[axis] = if side == 0 { lo[axis] } else { hi[axis] };
                o[ua] = lo[ua] + b;
                o[va] = lo[va] + b;
                let (mut u, mut v, mut n) = ([0.0; 3], [0.0; 3], [0.0; 3]);
                u[ua] = hi[ua] - lo[ua] - 2.0 * b;
                v[va] = hi[va] - lo[va] - 2.0 * b;
                n[axis] = if side == 0 { -1.0 } else { 1.0 };
                self.patch(o, u, v, n, [shift[0] + o[ua], shift[1] + o[va]], seg, p);
            }
        }
        if b <= 0.0 {
            return;
        }
        // Twelve edge strips.
        for axis in 0..3 {
            let (a1, a2) = ((axis + 1) % 3, (axis + 2) % 3);
            let len = hi[axis] - lo[axis] - 2.0 * b;
            let steps = ((len / seg).ceil() as u32).clamp(1, 96);
            for s1 in 0..2 {
                for s2 in 0..2 {
                    let sg = |s: usize| if s == 0 { -1.0f32 } else { 1.0 };
                    let base = self.verts.len() as u32;
                    for i in 0..=steps {
                        let t = lo[axis] + b + len * i as f32 / steps as f32;
                        let mut p1 = [0.0; 3];
                        p1[axis] = t;
                        p1[a1] = if s1 == 0 { lo[a1] } else { hi[a1] };
                        p1[a2] = if s2 == 0 { lo[a2] + b } else { hi[a2] - b };
                        let mut n1 = [0.0; 3];
                        n1[a1] = sg(s1);
                        let mut p2 = p1;
                        p2[a1] = if s1 == 0 { lo[a1] + b } else { hi[a1] - b };
                        p2[a2] = if s2 == 0 { lo[a2] } else { hi[a2] };
                        let mut n2 = [0.0; 3];
                        n2[a2] = sg(s2);
                        self.vert(p1, n1, [shift[0], shift[1] + t], p);
                        self.vert(p2, n2, [shift[0] + b, shift[1] + t], p);
                    }
                    for i in 0..steps {
                        let k = base + i * 2;
                        self.quad_idx(k, k + 1, k + 3, k + 2);
                    }
                }
            }
        }
        // Eight corner triangles.
        for c in 0..8 {
            let s = [c & 1, (c >> 1) & 1, (c >> 2) & 1];
            let mut ids = [0u32; 3];
            for (k, id) in ids.iter_mut().enumerate() {
                let mut q = [0.0; 3];
                for m in 0..3 {
                    let inset = if m == k { 0.0 } else { b };
                    q[m] = if s[m] == 0 {
                        lo[m] + inset
                    } else {
                        hi[m] - inset
                    };
                }
                let mut n = [0.0; 3];
                n[k] = if s[k] == 0 { -1.0 } else { 1.0 };
                *id = self.vert(q, n, shift, p);
            }
            self.tri(ids[0], ids[1], ids[2]);
        }
    }

    /// A shape turned on a lathe around the z axis through `(cx, cy)`.
    /// Each ring is radius, height, normal (radial, axial), material and openness.
    pub fn lathe(&mut self, cx: f32, cy: f32, rings: &[Ring], segs: u32) {
        for w in rings.windows(2) {
            if w[0].mat != w[1].mat {
                continue;
            }
            let base = self.verts.len() as u32;
            for r in w {
                for s in 0..=segs {
                    let a = s as f32 / segs as f32 * std::f32::consts::TAU;
                    let (sn, cs) = a.sin_cos();
                    self.vert(
                        [cx + r.r * cs, cy + r.r * sn, r.z],
                        norm([r.n[0] * cs, r.n[0] * sn, r.n[1]]),
                        [a * 0.05, r.r],
                        Part {
                            mat: r.mat,
                            ao: r.ao,
                            rand: 0.5,
                        },
                    );
                }
            }
            for s in 0..segs {
                self.quad_idx(
                    base + s,
                    base + s + 1,
                    base + segs + 2 + s,
                    base + segs + 1 + s,
                );
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Ring {
    pub r: f32,
    pub z: f32,
    pub n: [f32; 2],
    pub mat: u8,
    pub ao: f32,
}

/// Turn runs of `(radius, height)` points into rings with smooth normals inside each run,
/// and measure how open each ring is to the front by sampling rays over the profile itself.
pub fn profile(runs: &[(u8, Vec<[f32; 2]>)]) -> Vec<Ring> {
    let mut rings = Vec::new();
    for (mat, pts) in runs {
        for i in 0..pts.len() {
            let a = pts[i.saturating_sub(1)];
            let b = pts[(i + 1).min(pts.len() - 1)];
            // The surface faces +z, so the normal is the tangent turned a quarter turn.
            let (dr, dz) = (b[0] - a[0], b[1] - a[1]);
            let s = if dr < 0.0 { -1.0 } else { 1.0 };
            let l = (dr * dr + dz * dz).sqrt().max(1e-9);
            rings.push(Ring {
                r: pts[i][0],
                z: pts[i][1],
                n: [-dz * s / l, dr * s / l],
                mat: *mat,
                ao: 1.0,
            });
        }
    }
    // Height of the turned surface at a radius; the baffle plane (z = 0) lies outside it.
    let mut hs: Vec<[f32; 2]> = rings.iter().map(|r| [r.r, r.z]).collect();
    hs.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap());
    let height = |r: f32| -> f32 {
        if r >= hs[hs.len() - 1][0] {
            return 0.0;
        }
        let k = hs.partition_point(|h| h[0] < r);
        if k == 0 {
            return hs[0][1];
        }
        let (a, b) = (hs[k - 1], hs[k]);
        a[1] + (b[1] - a[1]) * ((r - a[0]) / (b[0] - a[0]).max(1e-6))
    };
    let rmax = hs[hs.len() - 1][0];
    for ring in rings.iter_mut() {
        let n = norm([ring.n[0], 0.0, ring.n[1]]);
        let t = norm(cross([0.0, 1.0, 0.0], n));
        let (mut open, mut total) = (0.0, 0.0);
        for i in 0..160 {
            // Cosine-weighted directions on a Fibonacci spiral.
            let u = (i as f32 + 0.5) / 160.0;
            let ph = i as f32 * 2.399_963;
            let (sr, cz) = (u.sqrt(), (1.0 - u).sqrt());
            let d = add(
                add(mul(t, sr * ph.cos()), [0.0, sr * ph.sin(), 0.0]),
                mul(n, cz),
            );
            total += 1.0;
            let mut hit = d[2] <= 0.0 && ring.r > rmax * 0.98;
            let mut s = 0.0008;
            while !hit && s < 0.2 {
                let q = add([ring.r, 0.0, ring.z + 0.0004], mul(d, s));
                if q[2] > 0.008 {
                    break;
                }
                let r = (q[0] * q[0] + q[1] * q[1]).sqrt();
                hit = q[2] < height(r) - 0.0003;
                s += 0.0012 + s * 0.05;
            }
            if !hit {
                open += 1.0;
            }
        }
        ring.ao = open / total;
    }
    rings
}
