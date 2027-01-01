//! Checks on the drawn picture itself: pixels are read back and measured.
//!
//! They need OpenGL without a window. On a machine that has none, set `SEAT_NO_GL=1` to leave
//! them out; without that they fail, so they can never be skipped by accident.

use crate::scene::looks::Palette;
use crate::scene::room::{EAR, Layout, Scene};
use crate::scene::{Camera, Frame, Quality, SeatView, mat, speaker};
use glow::HasContext;

#[path = "../../examples/support/mod.rs"]
pub(crate) mod support;

const SIZE: [i32; 2] = [928, 688];

struct Studio {
    o: support::Offscreen,
    v: SeatView,
}

impl Studio {
    fn open() -> Option<Studio> {
        if std::env::var_os("SEAT_NO_GL").is_some() {
            eprintln!("left out: SEAT_NO_GL is set");
            return None;
        }
        unsafe {
            let o = support::Offscreen::new(SIZE)
                .expect("no OpenGL here; set SEAT_NO_GL=1 to leave these checks out");
            let mut v = SeatView::new(&o.gl).unwrap();
            v.quality = Quality {
                auto: false,
                ..Quality::default()
            };
            Some(Studio { o, v })
        }
    }

    /// Draw one moving picture and read it back, top row first.
    fn shoot(&mut self, s: &Scene) -> (Frame, Vec<[u8; 4]>) {
        let [w, h] = SIZE;
        let mut raw = vec![0u8; (w * h * 4) as usize];
        let f = unsafe {
            let f = self.v.draw(&self.o.gl, s, [0, 0, w, h]).unwrap();
            self.o.gl.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
            self.o.gl.read_pixels(
                0,
                0,
                w,
                h,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut raw)),
            );
            assert_eq!(self.o.gl.get_error(), 0);
            f
        };
        let px = raw
            .chunks((w * 4) as usize)
            .rev()
            .flat_map(|row| row.chunks(4).map(|p| [p[0], p[1], p[2], p[3]]))
            .collect();
        (f, px)
    }

    fn close(self) {
        unsafe { self.v.destroy(&self.o.gl) }
    }
}

/// Everything black except one thing.
fn dark(p: &mut Palette) {
    for b in &mut p.base {
        *b = [0.0; 4];
    }
    p.desk = [0.0, 0.0, 0.0, 1.0];
    p.hall = [0.0, 0.0, 0.0, 1.0];
}

/// Box around the bright pixels between two columns: left, top, right, bottom, in pixel edges.
fn bright(px: &[[u8; 4]], from: i32, to: i32) -> Option<[f32; 4]> {
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for y in 0..SIZE[1] {
        for x in from..to {
            if px[(y * SIZE[0] + x) as usize][1] > 127 {
                let (x, y) = (x as f32, y as f32);
                b = [
                    b[0].min(x),
                    b[1].min(y),
                    b[2].max(x + 1.0),
                    b[3].max(y + 1.0),
                ];
            }
        }
    }
    (b[0] < b[2]).then_some(b)
}

/// Find both front plates in the picture. They must be where `Frame` says, and as large as a
/// plate looks at the distance `Frame` says.
#[test]
fn speakers_are_drawn_where_the_numbers_say() {
    let Some(mut st) = Studio::open() else { return };
    st.v.paint_over = Some(|p| {
        dark(p);
        p.base[mat::SLAB as usize] = [1000.0, 1000.0, 1000.0, 0.0];
    });
    let d = Scene::default();
    for (angle_deg, distance_m, height_m) in [
        (10.0, 2.0, 0.0),
        (20.0, 1.5, 0.0),
        (30.0, 1.0, 0.0),
        (30.0, 1.5, 0.0),
        (30.0, 3.0, 0.0),
        (30.0, 1.5, 0.3),
        (45.0, 1.5, 0.0),
        (60.0, 1.2, 0.0),
        (60.0, 2.5, -0.1),
        (80.0, 1.5, 0.0),
    ] {
        let s = Scene {
            angle_deg,
            distance_m,
            height_m,
            room_width: 7.0,
            room_depth: 8.0,
            room_height: 3.4,
            ..d
        };
        let (f, px) = st.shoot(&s);
        let half = SIZE[0] / 2;
        let cam = Camera::new(&Layout::new(&s), SIZE);
        for (on, from, to) in [(f.left, 0, half), (f.right, half, SIZE[0])] {
            let b = bright(&px, from, to).unwrap_or_else(|| panic!("{s:?}: no speaker"));
            let c = [0.5 * (b[0] + b[2]), 0.5 * (b[1] + b[3])];
            // The near side of a turned plate looks larger, so its middle is a few pixels off the
            // middle of the box around it.
            assert!(
                (c[0] - on.center[0]).abs() < 6.5 && (c[1] - on.center[1]).abs() < 6.5,
                "{s:?}: drawn at {c:?}, reported at {:?}",
                on.center
            );
            if height_m != 0.0 {
                continue;
            }
            // Turned towards the ear and level with it, the plate is upright, so its height on
            // screen gives the distance. Measured at its middle, for the same reason as above.
            let mid = on.center[0].round() as i32;
            let b = bright(&px, mid - 1, mid + 1).unwrap();
            let tall = (b[3] - b[1]) / SIZE[1] as f32 * 2.0 * cam.view[1];
            let k = cam.view[3];
            let bend = (k + angle_deg.to_radians().cos()) / (k + 1.0);
            let seen = (speaker::PLATE[2] - speaker::PLATE[1]) / (tall * bend);
            println!("{angle_deg} degrees, {distance_m} m: looks {seen:.3} m away");
            assert!(
                (seen / f.distance_m - 1.0).abs() < 0.015,
                "{s:?}: looks {seen:.3} m away, reported {:.3}",
                f.distance_m
            );
            assert!((f.distance_m - distance_m).abs() < 0.01 && !f.moved_off_wall);
            assert!(f.height_m.abs() < 1e-3 && !f.height_limited);
        }
    }
    st.close();
}

/// Behind the glass there is hall everywhere, also in the deepest rooms.
#[test]
fn the_hall_has_no_black_holes() {
    let Some(mut st) = Studio::open() else { return };
    st.v.paint_over = Some(|p| {
        dark(p);
        // Any part of the photo, dark or light, comes out white.
        p.hall = [1000.0, 1000.0, 1000.0, 0.01];
    });
    for (w, d, h) in [
        (4.2, 5.4, 2.5),
        (8.0, 3.0, 2.4),
        (14.0, 18.0, 6.0),
        (14.0, 20.0, 6.0),
        (5.0, 20.0, 3.0),
    ] {
        let s = Scene {
            angle_deg: 70.0,
            distance_m: 1.5,
            room_width: w,
            room_depth: d,
            room_height: h,
            ..Scene::default()
        };
        let (_, px) = st.shoot(&s);
        let l = Layout::new(&s);
        let cam = Camera::new(&l, SIZE);
        let [x1, y0, y1] = l.window;
        // Inside the frame, and above the console, whose top edge is just under the eye.
        let (x, z) = (x1 - 0.11, l.front + 0.17);
        let lo = cam.project([0.0, (y0 + 0.1).max(EAR - 0.14 * z), z], SIZE);
        let hi = [
            cam.project([0.0, y1 - 0.13, z], SIZE),
            cam.project([0.0, y1 - 0.11, l.front - 0.05], SIZE),
        ];
        let top = hi[0][1].max(hi[1][1]) + 2.0;
        let side = [-x, x].map(|x| cam.project([x, EAR, z], SIZE)[0]);
        let (mut n, mut black) = (0, 0);
        for y in top.ceil() as i32..lo[1].floor() as i32 {
            for x in side[0].ceil() as i32..side[1].floor() as i32 {
                n += 1;
                black += (px[(y * SIZE[0] + x) as usize][0] < 128) as i32;
            }
        }
        assert!(n > 1000, "{s:?}: only {n} pixels looked at");
        assert!(black * 200 < n, "{s:?}: {black} of {n} pixels are black");
    }
    st.close();
}

/// Average change in each tile of 32 by 32 pixels, in levels out of 255.
fn tiles(a: &[[u8; 4]], b: &[[u8; 4]]) -> Vec<f32> {
    let wide = SIZE[0] as usize;
    let across = wide.div_ceil(32);
    let mut sum = vec![0u32; across * (SIZE[1] as usize).div_ceil(32)];
    for (i, (a, b)) in a.iter().zip(b).enumerate() {
        let k = i / wide / 32 * across + i % wide / 32;
        sum[k] += (0..3).map(|c| a[c].abs_diff(b[c]) as u32).sum::<u32>();
    }
    sum.iter()
        .map(|s| *s as f32 / (32.0 * 32.0 * 3.0))
        .collect()
}

/// Neighbouring settings give neighbouring pictures: nothing pops in or out while dragging.
#[test]
fn nothing_pops_while_a_slider_moves() {
    let Some(mut st) = Studio::open() else { return };
    let d = Scene::default();
    // Name, starting point, which number moves, from where, by how much, how many times.
    type Run = (&'static str, Scene, fn(&mut Scene, f32), f32, f32, i32);
    let runs: [Run; 5] = [
        (
            "room width",
            Scene {
                angle_deg: 45.0,
                distance_m: 1.2,
                ..d
            },
            |s, v| s.room_width = v,
            2.40,
            0.01,
            200,
        ),
        ("room depth", d, |s, v| s.room_depth = v, 3.0, 0.02, 120),
        ("softness", d, |s, v| s.softness = v, 0.0, 0.01, 100),
        ("angle", d, |s, v| s.angle_deg = v, 10.0, 0.5, 140),
        (
            "low and close, angle",
            Scene {
                distance_m: 0.8,
                height_m: -0.3,
                ..d
            },
            |s, v| s.angle_deg = v,
            45.0,
            0.125,
            120,
        ),
    ];
    for (name, scene, set, from, step, n) in runs {
        let mut last: Option<Vec<[u8; 4]>> = None;
        let mut moves = Vec::new();
        for i in 0..=n {
            let mut s = scene;
            set(&mut s, from + step * i as f32);
            let (_, px) = st.shoot(&s);
            if let Some(b) = &last {
                moves.push(tiles(&px, b));
            }
            last = Some(px);
        }
        // Compare each step with the ones around it: the whole picture, then tile by tile.
        let middle = |mut v: Vec<f32>| {
            v.sort_by(f32::total_cmp);
            v[v.len() / 2]
        };
        let whole = |m: &Vec<f32>| m.iter().sum::<f32>() / m.len() as f32;
        let (mut most, mut tile) = ((0.0f32, 0), (0.0f32, 0));
        for i in 0..moves.len() {
            let near = &moves[i.saturating_sub(6)..(i + 7).min(moves.len())];
            let times = whole(&moves[i]) / middle(near.iter().map(whole).collect()).max(0.3);
            if times > most.0 {
                most = (times, i);
            }
            for t in 0..moves[i].len() {
                let more = moves[i][t] - middle(near.iter().map(|m| m[t]).collect());
                if more > tile.0 {
                    tile = (more, i);
                }
            }
        }
        let at = |i: usize| from + step * (i + 1) as f32;
        println!(
            "{name}: at most {:.2} times the usual change, at {}; one tile {:.1} levels more, at {}",
            most.0,
            at(most.1),
            tile.0,
            at(tile.1)
        );
        assert!(
            most.0 < 1.7,
            "{name}: {:.2} times the usual change at {}",
            most.0,
            at(most.1)
        );
        // The angle turns the whole picture, so single tiles say nothing there.
        assert!(
            name.contains("angle") || tile.0 < 14.0,
            "{name}: part of the picture jumps at {}",
            at(tile.1)
        );
    }
    st.close();
}
