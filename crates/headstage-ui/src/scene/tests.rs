//! Checks on where things are, done with the same meshes that get drawn.

use crate::scene::mesh::{Mesh, V3, cross, dot, mul, sub};
use crate::scene::room::{self, EAR, Layout, Scene, Spot};
use crate::scene::{Camera, SeatView, desk, speaker};

const SIZE: [i32; 2] = [928, 688];

/// Every mix of slider settings worth trying. Rooms are 2.4 m wide or more.
fn sweep(mut f: impl FnMut(Scene, &Layout)) {
    for (w, d) in [
        (2.4, 2.6),
        (3.0, 4.0),
        (4.2, 5.4),
        (4.2, 9.0),
        (8.0, 4.0),
        (8.0, 10.0),
    ] {
        for h in [2.0, 2.5, 3.6] {
            for angle in [10.0, 20.0, 30.0, 45.0, 60.0, 70.0, 80.0] {
                for dist in [0.8, 1.0, 1.25, 1.5, 2.2, 4.0] {
                    for rise in [-0.4, 0.0, 0.4, 0.8] {
                        let s = Scene {
                            angle_deg: angle,
                            distance_m: dist,
                            height_m: rise,
                            room_width: w,
                            room_depth: d,
                            room_height: h,
                            ..Scene::default()
                        };
                        f(s, &Layout::new(&s));
                    }
                }
            }
        }
    }
}

/// Does a triangle pass through the cabinet's box? `skin` shaves the box to allow touching.
fn cuts(t: [V3; 3], s: &Spot, skin: f32) -> bool {
    let half = [
        speaker::HALF_WIDTH - skin,
        0.5 * (speaker::TOP - speaker::BOTTOM) - skin,
        0.5 * speaker::DEPTH - skin,
    ];
    let mid = s.at([
        0.0,
        0.5 * (speaker::TOP + speaker::BOTTOM),
        -0.5 * speaker::DEPTH,
    ]);
    let ax = [s.right, s.up, s.out];
    let v = t.map(|p| {
        let d = sub(p, mid);
        [dot(d, ax[0]), dot(d, ax[1]), dot(d, ax[2])]
    });
    let e = [sub(v[1], v[0]), sub(v[2], v[1]), sub(v[0], v[2])];
    let unit = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let mut lines: Vec<V3> = unit.to_vec();
    lines.push(cross(e[0], e[1]));
    for a in unit {
        lines.extend(e.map(|b| cross(a, b)));
    }
    lines.iter().all(|n| {
        let r = (0..3).map(|i| half[i] * n[i].abs()).sum::<f32>();
        let p = v.map(|q| dot(q, *n));
        let (lo, hi) = (p[0].min(p[1]).min(p[2]), p[0].max(p[1]).max(p[2]));
        dot(*n, *n) < 1e-14 || (lo <= r && hi >= -r)
    })
}

#[test]
fn fronts_face_the_ear() {
    sweep(|s, l| {
        for i in 0..2 {
            let q = l.speaker(i);
            let to_ear = sub([0.0, EAR, 0.0], q.pos);
            let d = dot(to_ear, to_ear).sqrt();
            assert!(
                (d - l.distance).abs() < 1e-3,
                "{s:?}: {d} against {}",
                l.distance
            );
            let miss = cross(mul(to_ear, 1.0 / d), q.out);
            assert!(
                dot(miss, miss).sqrt() < 1e-3 && dot(to_ear, q.out) > 0.0,
                "{s:?}"
            );
            let flat = (q.pos[0] * q.pos[0] + q.pos[2] * q.pos[2]).sqrt();
            let angle = (q.pos[0].abs() / flat).asin().to_degrees();
            assert!((angle - s.angle_deg).abs() < 0.05, "{s:?}: angle {angle}");
            assert!((q.pos[0] > 0.0) == (i == 1));
        }
    });
}

#[test]
fn asked_for_numbers_are_kept_when_there_is_room() {
    let s = Scene {
        angle_deg: 35.0,
        distance_m: 1.7,
        height_m: 0.15,
        ..Scene::default()
    };
    let l = Layout::new(&s);
    assert!(!l.clamped && !l.raised);
    assert!((l.distance - 1.7).abs() < 1e-5 && (l.right.pos[1] - EAR - 0.15).abs() < 1e-5);
}

/// The boxes from `place` against every corner of the speaker mesh, sent through the same sums
/// as the shader (shaders/scene.vert).
#[test]
fn place_matches_the_drawn_mesh() {
    let mesh = speaker::build();
    let mut n = 0;
    sweep(|s, l| {
        n += 1;
        if n % 13 != 0 {
            return;
        }
        let cam = Camera::new(l, SIZE);
        let [hw, hh, shift, k] = cam.view;
        for (i, seen) in SeatView::place(&s, SIZE).iter().enumerate() {
            let q = l.speaker(i);
            let right = mul(q.right, cam.squeeze);
            let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
            for v in &mesh.verts {
                let e: Vec<f32> = (0..3)
                    .map(|a| {
                        q.pos[a] + right[a] * v.pos[0] + q.up[a] * v.pos[1] + q.out[a] * v.pos[2]
                            - [0.0, EAR, 0.0][a]
                    })
                    .collect();
                let w = (k * e[0].hypot(e[2]) + e[2]) / (k + 1.0);
                assert!(w > 0.0, "{s:?}: behind the eye");
                let x = (e[0] / w / hw * 0.5 + 0.5) * SIZE[0] as f32;
                let y = (0.5 - (e[1] / w + shift) / hh * 0.5) * SIZE[1] as f32;
                b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
            }
            for (a, c) in b.iter().zip(&seen.cabinet) {
                assert!(
                    (a - c).abs() < 2.5,
                    "{s:?}: drawn {b:?}, place says {:?}",
                    seen.cabinet
                );
            }
            assert!(
                b[0] > 0.0 && b[2] < SIZE[0] as f32 && b[1] > 0.0,
                "{s:?}: outside the picture {b:?}"
            );
            assert!(seen.label[1] > 0.0, "{s:?}: label above the picture");
            let c = seen.center;
            assert!(c[0] > b[0] && c[0] < b[2] && c[1] > b[1] && c[1] < b[3]);
        }
    });
}

/// Console, stands, walls, ceiling, window and floor: no triangle of them enters a cabinet.
#[test]
fn nothing_cuts_through_a_speaker() {
    let mut m = Mesh::default();
    let mut bad = Vec::new();
    sweep(|s, l| {
        room::build(l, 0.0, 1.0, &mut m);
        let q = l.speaker(1);
        let c = q.corners();
        let lo = [0, 1, 2].map(|a| c.iter().map(|p| p[a]).fold(f32::MAX, f32::min));
        let hi = [0, 1, 2].map(|a| c.iter().map(|p| p[a]).fold(f32::MIN, f32::max));
        assert!(lo[0] > 0.0, "{s:?}: the pair touches in the middle");
        assert!(
            lo[1] > l.floor && l.wall_gap(&q) > 0.0,
            "{s:?}: gap {}",
            l.wall_gap(&q)
        );
        for t in m.idx.chunks(3) {
            let t = [t[0], t[1], t[2]].map(|i| m.verts[i as usize]);
            let p = t.map(|v| v.pos);
            let near =
                (0..3).all(|a| p.iter().any(|v| v[a] >= lo[a]) && p.iter().any(|v| v[a] <= hi[a]));
            // 5 mm, because the rubber foot under the cabinet reaches up to its curved belly.
            if near && cuts(p, &q, 0.005) {
                bad.push(format!("material {} in {s:?}", t[0].tag[0]));
                return;
            }
        }
    });

    assert!(bad.is_empty(), "{} settings, first: {}", bad.len(), bad[0]);
}

#[test]
fn stands_and_console_keep_clear() {
    sweep(|s, l| {
        let foot = l
            .right
            .foot(room::BASE[0], room::BASE[1])
            .map(|p| [p[0] + l.stand_off, p[1]]);
        let desk = l.desk_outline();
        if !l.on_console {
            assert!(
                foot.iter().all(|p| l.inside(*p) > 0.0),
                "{s:?}: stand inside a wall"
            );
            assert!(
                !room::overlap(&foot, &desk),
                "{s:?}: stand inside the console"
            );
        }
        for p in desk {
            assert!(
                l.inside(p) > 0.02,
                "{s:?}: console corner {p:?} is {} from a wall",
                l.inside(p)
            );
        }
    });
}

/// The check above must be able to fail: push a speaker into the console and the wall.
#[test]
fn the_cutting_check_can_fail() {
    let l = Layout::new(&Scene::default());
    let mut m = Mesh::default();
    room::build(&l, 0.0, 1.0, &mut m);
    let hit = |q: &Spot| {
        m.idx.chunks(3).any(|t| {
            cuts(
                [t[0], t[1], t[2]].map(|i| m.verts[i as usize].pos),
                q,
                0.005,
            )
        })
    };
    assert!(!hit(&l.right));
    assert!(hit(&Spot::aimed(0.4, 1.0, desk::BRIDGE_TOP - EAR)));
    assert!(hit(&Spot::aimed(0.5, 1.05 * l.front, 0.0)));
}

#[test]
fn odd_numbers_do_not_break_anything() {
    for v in [f32::NAN, f32::INFINITY, -5.0, 0.0, 1e9] {
        let s = Scene {
            angle_deg: v,
            distance_m: v,
            height_m: v,
            room_width: v,
            room_depth: v,
            room_height: v,
            ear_height: v,
            softness: v,
            ..Scene::default()
        };
        for p in SeatView::place(&s, SIZE) {
            assert!(
                p.cabinet.iter().chain(&p.label).all(|x| x.is_finite()),
                "{v}"
            );
        }
        let mut m = Mesh::default();
        room::build(&Layout::new(&s), 0.95, 1.0, &mut m);
        assert!(
            m.verts.iter().all(|q| q.pos.iter().all(|x| x.is_finite())),
            "{v}"
        );
    }
}

const WIDE_ROOM: Scene = Scene {
    angle_deg: 30.0,
    distance_m: 1.5,
    height_m: 0.0,
    room_width: 8.0,
    room_depth: 9.0,
    room_height: 3.6,
    ear_height: EAR,
    softness: 0.5,
    look: crate::scene::Look::Graphite,
};

/// The picture must answer the angle slider all the way: a wider angle is further out on screen.
#[test]
fn a_wider_angle_always_moves_the_speakers_outwards() {
    for (room, distance_m) in [
        (Scene::default(), 1.0),
        (Scene::default(), 1.5),
        (WIDE_ROOM, 1.2),
        (WIDE_ROOM, 1.5),
        (WIDE_ROOM, 2.4),
    ] {
        let x = |a: i32| {
            let s = Scene {
                angle_deg: a as f32,
                distance_m,
                ..room
            };
            SeatView::place(&s, SIZE)[1].center[0]
        };
        for a in (10..80).step_by(5) {
            let step = x(a + 5) - x(a);
            assert!(
                step >= 2.0,
                "{distance_m} m, {a} to {} degrees: {step:.2} pixels",
                a + 5
            );
        }
    }
}

/// Small slider steps give small moves, everywhere: no jumps.
#[test]
fn small_steps_make_small_moves() {
    let rooms = [
        Scene::default(),
        WIDE_ROOM,
        Scene {
            room_width: 3.0,
            room_depth: 4.0,
            room_height: 2.2,
            ..Scene::default()
        },
    ];
    // Which number is moved, how far a step goes, and how many pixels one step may move a speaker.
    type Slide = (fn(&mut Scene, f32), f32, f32, f32, f32);
    let slides: [Slide; 3] = [
        (|s, v| s.angle_deg = v, 10.0, 80.0, 0.125, 3.5),
        (|s, v| s.distance_m = v, 0.8, 4.0, 0.01, 10.0),
        (|s, v| s.height_m = v, -0.4, 0.8, 0.005, 6.0),
    ];
    let mut worst = [
        (0.0f32, String::new()),
        (0.0, String::new()),
        (0.0, String::new()),
    ];
    for room in rooms {
        for angle_deg in [15.0, 30.0, 45.0, 53.0, 60.0, 75.0] {
            for distance_m in [0.8, 1.0, 1.3, 2.0] {
                for height_m in [-0.3, -0.15, 0.0, 0.3] {
                    for (k, (set, from, to, step, _)) in slides.iter().enumerate() {
                        let mut s = Scene {
                            angle_deg,
                            distance_m,
                            height_m,
                            ..room
                        };
                        let mut before: Option<[f32; 2]> = None;
                        for i in 0..=((to - from) / step).round() as i32 {
                            set(&mut s, from + i as f32 * step);
                            let c = SeatView::place(&s, SIZE)[1].center;
                            if let Some(b) = before {
                                let d = (c[0] - b[0]).hypot(c[1] - b[1]);
                                if d > worst[k].0 {
                                    worst[k] = (d, format!("{s:?}"));
                                }
                            }
                            before = Some(c);
                        }
                    }
                }
            }
        }
    }
    for (w, (.., most)) in worst.iter().zip(&slides) {
        println!("{:.2} of {most} pixels at {}", w.0, w.1);
    }
    for (w, (.., most)) in worst.iter().zip(&slides) {
        assert!(w.0 < *most, "{} pixels in one step at {}", w.0, w.1);
    }
}

#[test]
fn a_higher_speaker_is_higher_on_the_screen() {
    for (angle_deg, distance_m) in [(30.0, 1.5), (45.0, 1.5), (30.0, 1.0), (60.0, 2.0)] {
        let mut before = None;
        for i in -3..=5 {
            let s = Scene {
                angle_deg,
                distance_m,
                height_m: i as f32 * 0.1,
                ..WIDE_ROOM
            };
            let l = Layout::new(&s);
            let y = SeatView::place(&s, SIZE)[1].center[1];
            // A lifted speaker is not at the height asked for, so it says nothing here.
            let kept = !l.raised && !l.height_limited;
            if let (true, Some(b)) = (kept, before) {
                assert!(y < b - 4.0, "{s:?}: {b} then {y}");
            }
            before = kept.then_some(y);
        }
    }
}

/// A height that is not the one asked for is always owned up to.
#[test]
fn a_changed_height_is_reported() {
    let mut limited = 0;
    sweep(|s, l| {
        let drawn = l.right.pos[1] - EAR;
        if (drawn - s.height_m).abs() > 2e-3 {
            assert!(l.height_limited || l.raised, "{s:?}: drawn at {drawn}");
        }
        limited += l.height_limited as usize;
    });
    assert!(limited > 100, "the sweep should reach the ceiling");
}

/// The far end of the hall stays inside the drawing distance in the largest rooms.
#[test]
fn the_hall_ends_before_the_drawing_distance() {
    for (w, d, h) in [
        (14.0, 20.0, 6.0),
        (2.4, 20.0, 6.0),
        (14.0, 18.0, 2.0),
        (8.0, 3.0, 2.4),
    ] {
        let mut m = Mesh::default();
        let l = Layout::new(&Scene {
            room_width: w,
            room_depth: d,
            room_height: h,
            ..Scene::default()
        });
        room::build(&l, 0.0, 1.0, &mut m);
        let far = m.verts.iter().map(|v| v.pos[2]).fold(0.0, f32::max);
        assert!(far < 0.8 * crate::scene::FAR, "{w} x {d} x {h}: {far} m");
    }
}

/// Look from the ear through the corners of the glass: the photo of the hall must reach that far,
/// or its edge would show. Above and below, the dark edge of the photo may carry on a little.
#[test]
fn the_photo_of_the_hall_fills_the_window() {
    for w in [1.6f32, 2.4, 4.2, 7.0, 8.0, 14.0] {
        for d in [2.0f32, 3.0, 4.0, 5.4, 9.0, 20.0] {
            for h in [1.9f32, 2.4, 3.6, 6.0] {
                let l = Layout::new(&Scene {
                    room_width: w,
                    room_depth: d,
                    room_height: h,
                    ..Scene::default()
                });
                let mut m = Mesh::default();
                room::build(&l, 0.0, 1.0, &mut m);
                let [x1, y0, y1] = l.window;
                // Lower down, the console is in the way.
                let over = (EAR - desk::BRIDGE_TOP) / desk::BACK * (l.front + 0.17);
                let low = (y0 + 0.09).max(EAR - over);
                for (x, y) in [
                    (x1 - 0.09, low),
                    (x1 - 0.09, y1 - 0.13),
                    (0.0, low),
                    (0.0, y1 - 0.13),
                ] {
                    let dir = [x, y - EAR, l.front + 0.17];
                    let px = seen_in_hall(&m, dir)
                        .unwrap_or_else(|| panic!("{w} x {d} x {h}: no hall behind the glass"));
                    assert!(
                        (-0.02..=1.02).contains(&px[0]) && (-0.15..=1.05).contains(&px[1]),
                        "{w} x {d} x {h}: {px:?} of the photo at {x}, {y}"
                    );
                }
            }
        }
    }
}

/// Which place of the hall photo is seen along `dir` from the ear, as shares of its size.
/// Same sums as shaders/room.frag.
fn seen_in_hall(m: &Mesh, dir: V3) -> Option<[f32; 2]> {
    let eye = [0.0, EAR, 0.0];
    let mut best: Option<(f32, [f32; 2])> = None;
    for t in m.idx.chunks(3) {
        let v = [t[0], t[1], t[2]].map(|i| m.verts[i as usize]);
        if v[0].tag[0] != crate::scene::mat::HALL {
            continue;
        }
        let (a, b) = (sub(v[1].pos, v[0].pos), sub(v[2].pos, v[0].pos));
        let p = cross(dir, b);
        let det = dot(a, p);
        if det.abs() < 1e-9 {
            continue;
        }
        let s = sub(eye, v[0].pos);
        let u = dot(s, p) / det;
        let q = cross(s, a);
        let w = dot(dir, q) / det;
        let far = dot(b, q) / det;
        if u < -1e-4 || w < -1e-4 || u + w > 1.0001 || far <= 0.0 {
            continue;
        }
        let mix = |f: fn(&crate::scene::mesh::Vertex) -> f32| {
            f(&v[0]) * (1.0 - u - w) + f(&v[1]) * u + f(&v[2]) * w
        };
        let deep = mix(|v| v.luv[0]);
        let at = [
            (352.0 + 969.0 * mix(|v| v.uv[0]) / deep) / 704.0,
            (137.0 + 969.0 * mix(|v| v.uv[1]) / deep) / 312.0,
        ];
        if best.is_none_or(|b| far < b.0) {
            best = Some((far, at));
        }
    }
    best.map(|b| b.1)
}

/// Another ear height moves the floor and the ceiling and leaves the eye where it was.
#[test]
fn the_ear_is_as_high_above_the_floor_as_asked() {
    let s = Scene {
        room_height: 2.47,
        ear_height: 1.27,
        ..Scene::default()
    };
    let l = Layout::new(&s);
    let mut m = Mesh::default();
    room::build(&l, 0.0, 1.0, &mut m);
    let lowest = m
        .verts
        .iter()
        .filter(|v| v.tag[0] != crate::scene::mat::HALL);
    let lowest = lowest.map(|v| v.pos[1]).fold(f32::MAX, f32::min);
    assert!((EAR - lowest - 1.27).abs() < 1e-4, "{lowest}");
    assert!((l.height - l.floor - 2.47).abs() < 1e-4);
    assert_eq!(l.eye(), Layout::new(&Scene::default()).eye());
}
