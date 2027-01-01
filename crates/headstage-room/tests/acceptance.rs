//! Acceptance tests for the computed room, written from the contract alone.
//!
//! Run with `cargo test -p headstage-room --release -- --nocapture` to see the measured numbers.
//!
//! Geometry the tests assume: speakers at ear height, the listener on the centre line of the width,
//! walls at most about 0.15 m off their nominal place, speed of sound about 343 m/s. The place of
//! the listener along the depth is not assumed; the front and back echoes are searched for it.
//! Times are measured from the direct arrival, so a render may keep or trim the direct delay.

use headstage_room::{EarSet, RoomFilters, RoomSpec, render};
use std::f64::consts::PI;
use std::sync::Mutex;
use std::time::Instant;

const SPEED: f64 = 343.0;
/// Radius of the sphere head, m.
const HEAD: f64 = 0.0875;
/// Latency of the ear set, s: room for the time difference and the pulse.
const BASE: f64 = 0.001;
/// Half width of the ear pulse, s.
const HALF: f64 = 0.0005;
/// Band limit of the ear pulse, Hz; the same at every rate, so that rates can be compared.
const CUTOFF: f64 = 19_800.0;
/// The longest filter `headstage-core` takes.
const MAX_TAPS: usize = 1 << 19;

// ---------------------------------------------------------------- the sphere head

/// Delays in seconds and gains of the two ears: left, right.
struct Ear {
    delay: [f64; 2],
    gain: [f64; 2],
}

/// Unit vector: ahead, left, up.
fn unit(azimuth: f64, elevation: f64) -> [f64; 3] {
    let (az, el) = (azimuth.to_radians(), elevation.to_radians());
    [el.cos() * az.cos(), el.cos() * az.sin(), el.sin()]
}

/// A sphere: Woodworth time difference, and a broadband level difference that keeps echoes sharp.
fn head(v: [f64; 3]) -> Ear {
    let lateral = v[1].clamp(-1.0, 1.0).asin();
    let itd = HEAD / SPEED * (lateral + lateral.sin());
    let front = 1.0 + 0.1 * v[0];
    Ear {
        delay: [BASE - itd / 2.0, BASE + itd / 2.0],
        gain: [(1.0 + 0.35 * v[1]) * front, (1.0 - 0.35 * v[1]) * front],
    }
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-9 {
        1.0
    } else {
        (PI * x).sin() / (PI * x)
    }
}

struct Sphere {
    rate: u32,
    /// Every direction asked for: azimuth, elevation.
    asked: Mutex<Vec<(f32, f32)>>,
}

impl Sphere {
    fn new(rate: u32) -> Self {
        Self {
            rate,
            asked: Mutex::new(Vec::new()),
        }
    }

    fn pulse(&self, delay: f64, gain: f64, out: &mut Vec<f32>) {
        let rate = f64::from(self.rate);
        out.clear();
        out.extend((0..(0.002 * rate).ceil() as usize).map(|n| {
            let t = n as f64 / rate - delay;
            if t.abs() >= HALF {
                return 0.0;
            }
            let window = 0.5 + 0.5 * (PI * t / HALF).cos();
            (gain * 2.0 * CUTOFF / rate * sinc(2.0 * CUTOFF * t) * window) as f32
        }));
    }
}

impl EarSet for Sphere {
    fn sample_rate(&self) -> u32 {
        self.rate
    }

    fn response(&self, azimuth: f32, elevation: f32, left: &mut Vec<f32>, right: &mut Vec<f32>) {
        self.asked.lock().unwrap().push((azimuth, elevation));
        let ear = head(unit(f64::from(azimuth), f64::from(elevation)));
        self.pulse(ear.delay[0], ear.gain[0], left);
        self.pulse(ear.delay[1], ear.gain[1], right);
    }
}

// ---------------------------------------------------------------- specs and renders

fn spec(edit: impl Fn(&mut RoomSpec)) -> RoomSpec {
    let mut s = RoomSpec::default();
    edit(&mut s);
    s
}

/// Lets a test call `clamp()` whether it changes in place or returns a new value.
trait Clamped {
    fn pick(self, changed_in_place: impl FnOnce() -> RoomSpec) -> RoomSpec;
}
impl Clamped for () {
    fn pick(self, changed_in_place: impl FnOnce() -> RoomSpec) -> RoomSpec {
        changed_in_place()
    }
}
impl Clamped for RoomSpec {
    fn pick(self, _: impl FnOnce() -> RoomSpec) -> RoomSpec {
        self
    }
}

fn clamped(edit: impl Fn(&mut RoomSpec)) -> RoomSpec {
    let s = spec(edit);
    let result = s.clamp();
    result.pick(|| s)
}

fn fields(s: &RoomSpec) -> [f32; 9] {
    [
        s.width_m,
        s.depth_m,
        s.height_m,
        s.ear_height_m,
        s.speaker_angle_deg,
        s.speaker_distance_m,
        s.decay_s,
        s.damping,
        s.liveliness,
    ]
}

fn set_field(s: &mut RoomSpec, field: usize, value: f32) {
    *[
        &mut s.width_m,
        &mut s.depth_m,
        &mut s.height_m,
        &mut s.ear_height_m,
        &mut s.speaker_angle_deg,
        &mut s.speaker_distance_m,
        &mut s.decay_s,
        &mut s.damping,
        &mut s.liveliness,
    ][field] = value;
}

fn room(s: &RoomSpec, ears: &Sphere) -> RoomFilters {
    match render(s, ears, ears.rate) {
        Ok(filters) => filters,
        Err(_) => panic!("render failed for {:?} at {} Hz", fields(s), ears.rate),
    }
}

/// `ll, lr, rl, rr` in double precision.
fn paths(f: &RoomFilters) -> [Vec<f64>; 4] {
    [&f.ll, &f.lr, &f.rl, &f.rr].map(|p| p.iter().map(|&v| f64::from(v)).collect())
}

/// Shortest and longest decay that `clamp()` lets through.
fn decay_range() -> (f64, f64) {
    let low = clamped(|s| s.decay_s = 0.0).decay_s;
    let high = clamped(|s| s.decay_s = 1e9).decay_s;
    assert!(low > 0.0 && high.is_finite() && low < high);
    (f64::from(low), f64::from(high))
}

/// A decay time inside the allowed range.
fn allowed(decay: f64) -> f32 {
    let (low, high) = decay_range();
    decay.clamp(low, high) as f32
}

// ---------------------------------------------------------------- signal measures

fn energy(x: &[f64]) -> f64 {
    x.iter().map(|v| v * v).sum()
}

fn db(ratio: f64) -> f64 {
    10.0 * ratio.max(1e-30).log10()
}

/// `x` between two times in seconds, cut to what exists.
fn span(x: &[f64], rate: u32, from: f64, to: f64) -> &[f64] {
    let at = |t: f64| ((t * f64::from(rate)).round().max(0.0) as usize).min(x.len());
    &x[at(from)..at(to).max(at(from))]
}

/// The value between samples, by windowed sinc.
fn between(x: &[f64], at: f64) -> f64 {
    let mid = at.floor() as isize;
    (mid - 15..=mid + 16)
        .filter(|&n| n >= 0 && (n as usize) < x.len())
        .map(|n| {
            let t = at - n as f64;
            x[n as usize] * sinc(t) * (0.5 + 0.5 * (PI * t / 16.5).cos())
        })
        .sum()
}

/// Largest magnitude of the band-limited signal between two times: (time in s, value).
fn peak(x: &[f64], rate: u32, from: f64, to: f64) -> (f64, f64) {
    let rate = f64::from(rate);
    let mut best = (from, 0.0);
    let mut at = (from * rate).max(0.0);
    while at <= to * rate {
        let v = between(x, at).abs();
        if v > best.1 {
            best = (at / rate, v);
        }
        at += 0.25;
    }
    best
}

/// Local maxima of the magnitude above `least` between two times, in s.
fn peaks(x: &[f64], rate: u32, from: f64, to: f64, least: f64) -> Vec<f64> {
    let rate = f64::from(rate);
    let first = (from * rate).max(0.0);
    let count = ((to * rate - first) / 0.25).max(0.0) as usize;
    let v: Vec<f64> = (0..count)
        .map(|i| between(x, first + 0.25 * i as f64).abs())
        .collect();
    (1..v.len().saturating_sub(1))
        .filter(|&i| v[i] >= least && v[i] >= v[i - 1] && v[i] > v[i + 1])
        .map(|i| (first + 0.25 * i as f64) / rate)
        .collect()
}

/// Radix-2 transform; the length is a power of two.
fn fft(re: &mut [f64], im: &mut [f64], inverse: bool) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let angle = 2.0 * PI / len as f64 * if inverse { 1.0 } else { -1.0 };
        let twiddles: Vec<(f64, f64)> = (0..len / 2)
            .map(|k| ((angle * k as f64).cos(), (angle * k as f64).sin()))
            .collect();
        for start in (0..n).step_by(len) {
            for (k, &(c, s)) in twiddles.iter().enumerate() {
                let (a, b) = (start + k, start + k + len / 2);
                let (r, i) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                (re[b], im[b]) = (re[a] - r, im[a] - i);
                (re[a], im[a]) = (re[a] + r, im[a] + i);
            }
        }
        len *= 2;
    }
    if inverse {
        for v in re.iter_mut().chain(im.iter_mut()) {
            *v /= n as f64;
        }
    }
}

fn spectrum(x: &[f64], size: usize) -> (Vec<f64>, Vec<f64>) {
    let mut re = vec![0.0; size];
    let mut im = vec![0.0; size];
    re[..x.len()].copy_from_slice(x);
    fft(&mut re, &mut im, false);
    (re, im)
}

fn size_for(length: usize) -> usize {
    (2 * length).next_power_of_two().max(1 << 14)
}

/// Zero-phase band pass with third-order Butterworth skirts.
fn band_pass(x: &[f64], rate: u32, low: f64, high: f64) -> Vec<f64> {
    let size = size_for(x.len());
    let (mut re, mut im) = spectrum(x, size);
    for k in 0..size {
        let f = k.min(size - k) as f64 * f64::from(rate) / size as f64;
        let gain = if f == 0.0 {
            0.0
        } else {
            let q = (f * f - low * high) / (f * (high - low));
            1.0 / (1.0 + q.powi(6)).sqrt()
        };
        re[k] *= gain;
        im[k] *= gain;
    }
    fft(&mut re, &mut im, true);
    re.truncate(x.len());
    re
}

/// T20 of one octave as a 60 dB time: Schroeder integral from `start` s, fit from -5 to -25 dB.
/// Sound before `start` is removed, so that the direct sound does not count.
fn t20(x: &[f64], rate: u32, centre: f64, start: f64) -> f64 {
    let first = ((start * f64::from(rate)) as usize).min(x.len());
    let mut gated = x.to_vec();
    gated[..first].fill(0.0);
    let root = std::f64::consts::SQRT_2;
    let band = band_pass(&gated, rate, centre / root, centre * root);
    let mut curve = vec![0.0; band.len() - first];
    let mut sum = 0.0;
    for i in (0..curve.len()).rev() {
        sum += band[first + i] * band[first + i];
        curve[i] = sum;
    }
    let points: Vec<(f64, f64)> = curve
        .iter()
        .enumerate()
        .map(|(i, &e)| (i as f64 / f64::from(rate), db(e / sum)))
        .skip_while(|&(_, l)| l > -5.0)
        .take_while(|&(_, l)| l >= -25.0)
        .collect();
    assert!(points.len() > 16, "no decay to measure at {centre} Hz");
    -60.0 / slope(&points).0
}

/// Least-squares line: (slope, value at zero).
fn slope(points: &[(f64, f64)]) -> (f64, f64) {
    let n = points.len() as f64;
    let x = points.iter().map(|p| p.0).sum::<f64>() / n;
    let y = points.iter().map(|p| p.1).sum::<f64>() / n;
    let top: f64 = points.iter().map(|p| (p.0 - x) * (p.1 - y)).sum();
    let bottom: f64 = points.iter().map(|p| (p.0 - x) * (p.0 - x)).sum();
    (top / bottom, y - top / bottom * x)
}

/// Mean squared magnitude response from `low` to `high` Hz.
fn band_power(x: &[f64], rate: u32, low: f64, high: f64) -> f64 {
    let size = size_for(x.len());
    let (re, im) = spectrum(x, size);
    let bin = f64::from(rate) / size as f64;
    let range = (low / bin).ceil() as usize..=(high / bin) as usize;
    let count = range.clone().count() as f64;
    range.map(|k| re[k] * re[k] + im[k] * im[k]).sum::<f64>() / count
}

/// When the direct sound of the left speaker is at the left ear, less the ear set's own delay.
/// This is the propagation delay that the render kept.
fn kept_delay(left_near: &[f64], rate: u32, angle: f64) -> f64 {
    let top = left_near.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    assert!(top > 0.0, "the response is silent");
    let first = left_near.iter().position(|v| v.abs() >= 0.3 * top).unwrap();
    let t = first as f64 / f64::from(rate);
    peak(left_near, rate, t, t + 0.0006).0 - head(unit(angle, 0.0)).delay[0]
}

/// Energy of all four paths in 10 ms windows from `from` s: (middle of window, dB).
fn envelope(p: &[Vec<f64>; 4], rate: u32, from: f64, to: f64) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let mut t = from;
    while t + 0.01 <= to {
        let e: f64 = p.iter().map(|x| energy(span(x, rate, t, t + 0.01))).sum();
        out.push((t + 0.005, db(e)));
        t += 0.01;
    }
    out
}

// ---------------------------------------------------------------- geometry

/// Two plain control rooms with different echo times.
fn room_a(s: &mut RoomSpec) {
    (s.width_m, s.depth_m, s.height_m, s.ear_height_m) = (4.2, 5.0, 2.8, 1.2);
    (s.speaker_angle_deg, s.speaker_distance_m) = (30.0, 1.5);
    (s.decay_s, s.damping, s.liveliness) = (0.3, 0.0, 1.0);
}

fn room_b(s: &mut RoomSpec) {
    (s.width_m, s.depth_m, s.height_m, s.ear_height_m) = (6.5, 7.0, 3.4, 1.25);
    (s.speaker_angle_deg, s.speaker_distance_m) = (30.0, 2.2);
    (s.decay_s, s.damping, s.liveliness) = (0.4, 0.0, 1.0);
}

/// Length and direction of the way from an image source at (ahead, left, up) from the listener.
fn way(v: [f64; 3]) -> (f64, [f64; 3]) {
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    (length, v.map(|c| c / length))
}

/// Great-circle angle in degrees.
fn apart(a: [f64; 3], b: [f64; 3]) -> f64 {
    (a[0] * b[0] + a[1] * b[1] + a[2] * b[2])
        .clamp(-1.0, 1.0)
        .acos()
        .to_degrees()
}

fn was_asked(asked: &[(f32, f32)], direction: [f64; 3], within: f64) -> bool {
    asked
        .iter()
        .any(|&(az, el)| apart(unit(f64::from(az), f64::from(el)), direction) <= within)
}

// ---------------------------------------------------------------- tests

#[test]
fn default_is_a_small_control_room_that_clamp_leaves_alone() {
    let s = RoomSpec::default();
    // Ordinary control-room figures.
    assert!((2.5..=10.0).contains(&s.width_m) && (2.5..=10.0).contains(&s.depth_m));
    assert!((2.2..=4.0).contains(&s.height_m) && (1.0..=1.5).contains(&s.ear_height_m));
    assert!((25.0..=35.0).contains(&s.speaker_angle_deg));
    assert!((1.0..=3.0).contains(&s.speaker_distance_m));
    assert!((0.15..=0.6).contains(&s.decay_s));
    assert!((0.0..=1.0).contains(&s.damping) && s.liveliness > 0.0 && s.liveliness <= 1.0);
    assert_eq!(fields(&clamped(|_| {})), fields(&s));
    for edit in [room_a, room_b] {
        assert_eq!(
            fields(&clamped(edit)),
            fields(&spec(edit)),
            "usual rooms are safe"
        );
    }
}

#[test]
fn direct_sound_has_the_time_level_and_side_of_each_speaker() {
    for (angle, distance) in [(30.0, 1.5), (45.0, 2.2)] {
        let s = spec(|s| {
            room_a(s);
            (s.speaker_angle_deg, s.speaker_distance_m, s.liveliness) = (angle, distance, 0.0);
        });
        let ears = Sphere::new(48_000);
        let [ll, lr, rl, rr] = paths(&room(&s, &ears));
        let angle = f64::from(angle);
        let ear = head(unit(angle, 0.0));
        let at = |x: &[f64]| peak(x, 48_000, 0.0, x.len() as f64 / 48_000.0).0;
        let delay = at(&ll) - ear.delay[0];
        // No added delay: at most the flight time, 1 ms spare; trimming may eat the ear's lead.
        assert!(
            delay > -0.001 && delay <= f64::from(distance) / SPEED + 0.001,
            "direct sound kept {delay} s of delay"
        );
        let itd = ear.delay[1] - ear.delay[0];
        // 0.05 ms is about two samples: peak reading and fractional-delay error.
        for (what, got, want) in [
            ("left speaker, right ear after left", at(&lr) - at(&ll), itd),
            (
                "right speaker, left ear after right",
                at(&rl) - at(&rr),
                itd,
            ),
            ("both speakers equally far", at(&rr) - at(&ll), 0.0),
        ] {
            assert!((got - want).abs() < 5e-5, "{what}: {got} s, want {want} s");
        }
        let level = 20.0 * (ear.gain[1] / ear.gain[0]).log10();
        // 1 dB: energy does not depend on where the pulse falls between samples.
        assert!((db(energy(&lr) / energy(&ll)) - level).abs() < 1.0);
        assert!((db(energy(&rl) / energy(&rr)) - level).abs() < 1.0);
        // 0.5 dB: the two speakers are mirror images for the direct sound.
        assert!(db(energy(&ll) / energy(&rr)).abs() < 0.5);
        // The contract fixes no absolute gain; this only excludes a wild one (-18 to +6 dB).
        let mut reference = (Vec::new(), Vec::new());
        ears.response(angle as f32, 0.0, &mut reference.0, &mut reference.1);
        let unit_energy: f64 = reference.0.iter().map(|&v| f64::from(v).powi(2)).sum();
        let gain = (energy(&ll) / unit_energy).sqrt();
        assert!((0.125..=2.0).contains(&gain), "direct gain {gain}");
    }
}

#[test]
fn liveliness_zero_leaves_only_the_direct_sound() {
    let ears = Sphere::new(48_000);
    for edit in [room_a, room_b] {
        let s = spec(|s| {
            edit(s);
            s.liveliness = 0.0;
        });
        let p = paths(&room(&s, &ears));
        let angle = f64::from(s.speaker_angle_deg);
        for (i, x) in p.iter().enumerate() {
            let (speaker, side) = ([angle, -angle][i / 2], i % 2);
            let t = peak(x, 48_000, 0.0, x.len() as f64 / 48_000.0).0;
            let inside = energy(span(x, 48_000, t - 0.0015, t + 0.0015));
            // -60 dB: the contract's own measure of nothing.
            assert!(
                energy(x) - inside <= 1e-6 * energy(x),
                "path {i} has more than the direct"
            );
            // The spectrum is the ear's own, apart from one gain: a desk or floor echo within the
            // window would comb it. 1 dB up to 12 kHz allows a fractional-delay filter.
            let mut ear = (Vec::new(), Vec::new());
            ears.response(speaker as f32, 0.0, &mut ear.0, &mut ear.1);
            let own: Vec<f64> = if side == 0 { &ear.0 } else { &ear.1 }
                .iter()
                .map(|&v| f64::from(v))
                .collect();
            let ratio: Vec<f64> = (0..24)
                .map(|b| {
                    let low = 200.0 * 60f64.powf(f64::from(b) / 24.0);
                    let high = 200.0 * 60f64.powf(f64::from(b + 1) / 24.0);
                    db(band_power(x, 48_000, low, high) / band_power(&own, 48_000, low, high))
                })
                .collect();
            let least = ratio.iter().copied().fold(f64::MAX, f64::min);
            let most = ratio.iter().copied().fold(f64::MIN, f64::max);
            assert!(
                most - least < 2.0,
                "path {i}: the direct sound is coloured {least}..{most} dB"
            );
        }
    }
}

/// The weakest first echo at either ear, against the direct sound at the same ear: -30.5 dB.
/// In the two measured control rooms the weakest one is at -29.8 dB, so a stricter limit
/// would refuse a real studio.
const WEAKEST_ECHO: f64 = 0.03;

#[test]
fn first_echoes_come_when_the_geometry_says() {
    for (name, edit) in [("A", room_a as fn(&mut RoomSpec)), ("B", room_b)] {
        let s = spec(edit);
        let ears = Sphere::new(48_000);
        let p = paths(&room(&s, &ears));
        let asked = ears.asked.lock().unwrap().clone();
        let [w, depth, h, ear_height] =
            [s.width_m, s.depth_m, s.height_m, s.ear_height_m].map(f64::from);
        let d = f64::from(s.speaker_distance_m);
        let angle = f64::from(s.speaker_angle_deg).to_radians();
        let (ahead, side) = (d * angle.cos(), d * angle.sin());
        let delay = kept_delay(&p[0], 48_000, f64::from(s.speaker_angle_deg));

        for (speaker, sign) in [(0usize, 1.0), (1, -1.0)] {
            let pair = [&p[2 * speaker], &p[2 * speaker + 1]];
            let near = speaker;
            let direct = head(unit(sign * f64::from(s.speaker_angle_deg), 0.0));
            let direct_t = delay + direct.delay[near];
            let direct_top = peak(pair[near], 48_000, direct_t - 2e-4, direct_t + 2e-4).1;
            // Side walls: the wall on the speaker's side, then the far one.
            let echoes = [
                (
                    "floor",
                    way([ahead, sign * side, -2.0 * ear_height]),
                    0.00025,
                ),
                (
                    "ceiling",
                    way([ahead, sign * side, 2.0 * (h - ear_height)]),
                    0.001,
                ),
                ("near wall", way([ahead, sign * (w - side), 0.0]), 0.001),
                ("far wall", way([ahead, -sign * (w + side), 0.0]), 0.001),
            ];
            for (what, (length, direction), within) in echoes {
                // 4 degrees: wall irregularity and a coarse direction grid.
                assert!(
                    was_asked(&asked, direction, 4.0),
                    "room {name}: the ear set was never asked for the {what} direction"
                );
                let ear = head(direction);
                for (e, x) in pair.iter().enumerate() {
                    let t = delay + (length - d) / SPEED + ear.delay[e];
                    let (found, top) = peak(x, 48_000, t - within, t + within);
                    println!(
                        "room {name} speaker {speaker} {what} ear {e}: want {:.2} ms, strongest {:.2} ms, {:.1} dB",
                        t * 1000.0,
                        found * 1000.0,
                        2.0 * db(top / direct_top)
                    );
                    assert!(
                        top >= WEAKEST_ECHO * direct_top,
                        "room {name}: no {what} echo at {t} s"
                    );
                }
            }
            // Nothing but a desk echo may come before the floor echo.
            let floor = (way([ahead, side, -2.0 * ear_height]).0 - d) / SPEED;
            for x in pair {
                let early = peak(x, 48_000, direct_t + 0.0025, direct_t + floor - 0.0006);
                assert!(
                    early.1 < 0.1 * direct_top,
                    "room {name}: sound at {} s",
                    early.0
                );
            }
        }

        // Front and back walls share one unknown, the listener's distance to the front wall.
        let t = delay + head(unit(f64::from(s.speaker_angle_deg), 0.0)).delay[0];
        let top = peak(&p[0], 48_000, t - 2e-4, t + 2e-4).1;
        let mut places = (0..)
            .map(|i| ahead + 0.2 + 0.05 * f64::from(i))
            .take_while(|&fw| fw < depth - 0.3);
        let found = places.find(|&fw| {
            [
                way([2.0 * fw - ahead, side, 0.0]),
                way([-(2.0 * (depth - fw) + ahead), side, 0.0]),
            ]
            .iter()
            .all(|&(length, direction)| {
                let t = delay + (length - d) / SPEED + head(direction).delay[0];
                was_asked(&asked, direction, 4.0)
                    && peak(&p[0], 48_000, t - 0.001, t + 0.001).1 >= WEAKEST_ECHO * top
            })
        });
        match found {
            Some(fw) => println!(
                "room {name}: front and back echoes fit a listener {fw:.2} m from the front wall"
            ),
            None => panic!("room {name}: no listener position explains a front and a back echo"),
        }
    }
}

#[test]
fn side_wall_echo_has_the_time_difference_of_its_own_direction() {
    let s = spec(room_b);
    let p = paths(&room(&s, &Sphere::new(48_000)));
    let d = f64::from(s.speaker_distance_m);
    let angle = f64::from(s.speaker_angle_deg);
    let (ahead, side) = (d * angle.to_radians().cos(), d * angle.to_radians().sin());
    let delay = kept_delay(&p[0], 48_000, angle);
    let (length, direction) = way([ahead, f64::from(s.width_m) - side, 0.0]);
    let ear = head(direction);
    let t = delay + (length - d) / SPEED;
    let top = p[0].iter().fold(0.0f64, |m, v| m.max(v.abs()));
    let near = peaks(
        &p[0],
        48_000,
        t + ear.delay[0] - 0.001,
        t + ear.delay[0] + 0.001,
        0.05 * top,
    );
    let far = peaks(
        &p[1],
        48_000,
        t + ear.delay[1] - 0.0013,
        t + ear.delay[1] + 0.0013,
        0.02 * top,
    );
    let want = ear.delay[1] - ear.delay[0];
    // 0.15 ms: a third of the gap between this direction's difference and the direct sound's.
    assert!(
        near.iter()
            .any(|a| far.iter().any(|b| (b - a - want).abs() < 1.5e-4)),
        "no echo pair {want} s apart near {t} s"
    );
}

#[test]
fn measured_decay_is_the_requested_one() {
    let (low, high) = decay_range();
    let (low, high) = (low.max(0.15), high.min(2.0));
    println!(
        "allowed decay {:?}, tested {low} to {high} s",
        decay_range()
    );
    let usual = f64::from(RoomSpec::default().decay_s);
    let mut cases: Vec<(&str, RoomSpec)> = [low, usual, 0.6, high]
        .iter()
        .map(|&t| {
            (
                "default room",
                spec(|s| (s.decay_s, s.damping) = (allowed(t), 0.0)),
            )
        })
        .collect();
    cases.push(("room A", spec(room_a)));
    cases.push(("room B", spec(room_b)));
    let mut wrong = Vec::new();
    for (name, s) in &cases {
        let p = paths(&room(s, &Sphere::new(48_000)));
        let want = f64::from(s.decay_s);
        let start = kept_delay(&p[0], 48_000, f64::from(s.speaker_angle_deg)) + 0.005;
        for centre in [125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0] {
            let got = p.iter().map(|x| t20(x, 48_000, centre, start)).sum::<f64>() / 4.0;
            println!("{name} asked {want:.2} s, {centre} Hz T20 {got:.3} s");
            // 15 % is the requirement. At 125 Hz the band holds few independent values
            // (bandwidth times time about 15 at the short end), so the reading itself scatters.
            let within = if centre < 200.0 { 0.25 } else { 0.15 };
            if (got / want - 1.0).abs() > within {
                wrong.push(format!("{name} {want} s at {centre} Hz: {got}"));
            }
        }
    }
    assert!(wrong.is_empty(), "decay off: {wrong:#?}");
}

#[test]
fn damping_makes_the_highs_die_faster() {
    let want = f64::from(allowed(0.6));
    let mut at_4k = Vec::new();
    for damping in [0.0, 0.5, 1.0] {
        let s = spec(|s| (s.decay_s, s.damping) = (want as f32, damping));
        let p = paths(&room(&s, &Sphere::new(48_000)));
        let start = kept_delay(&p[0], 48_000, f64::from(s.speaker_angle_deg)) + 0.005;
        let t = |centre| p.iter().map(|x| t20(x, 48_000, centre, start)).sum::<f64>() / 4.0;
        let (mid, high, top) = ((t(500.0) + t(1000.0)) / 2.0, t(4000.0), t(8000.0));
        println!("damping {damping}: mid {mid:.3} s, 4 kHz {high:.3} s, 8 kHz {top:.3} s");
        // The request is the mid-band time, whatever the damping.
        assert!(
            (mid / want - 1.0).abs() <= 0.15,
            "mid decay {mid} at damping {damping}"
        );
        // 10 % spare for the scatter of the reading.
        assert!(top <= high * 1.1, "8 kHz outlasts 4 kHz");
        if damping == 1.0 {
            // Full damping must be plainly audible: at least a fifth shorter at 4 kHz.
            assert!(high <= 0.8 * mid, "4 kHz {high} s against mid {mid} s");
        }
        at_4k.push(high);
    }
    assert!(at_4k[0] > at_4k[1] && at_4k[1] > at_4k[2], "{at_4k:?}");
}

#[test]
fn energy_falls_smoothly_from_the_echoes_into_the_tail() {
    for (name, s) in [
        (
            "default",
            spec(|s| (s.decay_s, s.damping, s.liveliness) = (allowed(0.5), 0.0, 1.0)),
        ),
        (
            "room B",
            spec(|s| {
                room_b(s);
                s.decay_s = allowed(0.6);
            }),
        ),
    ] {
        let p = paths(&room(&s, &Sphere::new(48_000)));
        let delay = kept_delay(&p[0], 48_000, f64::from(s.speaker_angle_deg));
        let levels = envelope(
            &p,
            48_000,
            delay + 0.025,
            delay + 0.7 * f64::from(s.decay_s),
        );
        let fall = slope(&levels).0;
        let mean = |w: &[(f64, f64)]| w.iter().map(|v| v.1).sum::<f64>() / w.len() as f64;
        let mut worst = (0.0, 0.0);
        for k in 3..=levels.len() - 3 {
            // 30 ms on each side, less the overall slope. Earlier than 25 ms single echoes
            // are meant to stand out.
            let step = mean(&levels[k..k + 3]) - mean(&levels[k - 3..k]) - fall * 0.03;
            if f64::abs(step) > f64::abs(worst.1) {
                worst = (levels[k].0, step);
            }
        }
        println!(
            "{name}: slope {fall:.1} dB/s, largest step {:.2} dB at {:.3} s",
            worst.1, worst.0
        );
        // 1.5 dB is the requirement.
        assert!(
            worst.1.abs() <= 1.5,
            "{name}: step of {} dB at {} s",
            worst.1,
            worst.0
        );
    }
}

#[test]
fn late_tail_is_as_alike_between_the_ears_as_a_diffuse_field() {
    let decay = f64::from(allowed(1.0));
    let s = spec(|s| (s.decay_s, s.damping, s.liveliness) = (decay as f32, 0.0, 1.0));
    let p = paths(&room(&s, &Sphere::new(48_000)));
    let delay = kept_delay(&p[0], 48_000, f64::from(s.speaker_angle_deg));
    // From 80 ms, past any mixing time of a small room; the decay is undone to steady the tail.
    let late: Vec<Vec<f64>> = p
        .iter()
        .map(|x| {
            span(x, 48_000, delay + 0.08, delay + 0.08 + 0.6 * decay)
                .iter()
                .enumerate()
                .map(|(i, v)| v * 10f64.powf(3.0 * i as f64 / 48_000.0 / decay))
                .collect()
        })
        .collect();
    let size = size_for(late[0].len());
    let spectra: Vec<_> = late.iter().map(|x| spectrum(x, size)).collect();
    // Directions spread evenly over the whole sphere.
    let sphere: Vec<Ear> = (0..4000)
        .map(|i| {
            let z = 1.0 - (2.0 * f64::from(i) + 1.0) / 4000.0;
            let turn = f64::from(i) * PI * (3.0 - 5f64.sqrt());
            let r = (1.0 - z * z).sqrt();
            head([r * turn.cos(), r * turn.sin(), z])
        })
        .collect();
    let left: f64 = sphere.iter().map(|e| e.gain[0] * e.gain[0]).sum();
    let right: f64 = sphere.iter().map(|e| e.gain[1] * e.gain[1]).sum();
    let mut wrong = Vec::new();
    for (low, high) in [
        (150.0, 350.0),
        (350.0, 650.0),
        (800.0, 1200.0),
        (1500.0, 3000.0),
        (3000.0, 8000.0),
    ] {
        let want = (0..50)
            .map(|i| {
                let f = low + (high - low) * (f64::from(i) + 0.5) / 50.0;
                sphere
                    .iter()
                    .map(|e| {
                        e.gain[0] * e.gain[1] * (2.0 * PI * f * (e.delay[1] - e.delay[0])).cos()
                    })
                    .sum::<f64>()
            })
            .sum::<f64>()
            / 50.0
            / (left * right).sqrt();
        let bins =
            (low * size as f64 / 48_000.0) as usize..(high * size as f64 / 48_000.0) as usize;
        let got = [(0, 1), (3, 2)]
            .map(|(a, b)| {
                let ((ar, ai), (br, bi)) = (&spectra[a], &spectra[b]);
                let cross: f64 = bins.clone().map(|k| ar[k] * br[k] + ai[k] * bi[k]).sum();
                let pa: f64 = bins.clone().map(|k| ar[k] * ar[k] + ai[k] * ai[k]).sum();
                let pb: f64 = bins.clone().map(|k| br[k] * br[k] + bi[k] * bi[k]).sum();
                cross / (pa * pb).sqrt()
            })
            .iter()
            .sum::<f64>()
            / 2.0;
        println!("likeness {low}-{high} Hz: {got:.2}, diffuse field {want:.2}");
        // 0.2: the reading scatters by about 0.05, and a tail made from a standard head curve
        // instead of this ear set is within 0.15. Unrelated ears would miss by 0.8 at the bottom.
        if (got - want).abs() > 0.2 {
            wrong.push(format!("{low}-{high} Hz: {got:.2} want {want:.2}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    // Each speaker has its own noise: the same ear must not hear the same tail from both.
    for (a, b) in [(0, 2), (1, 3)] {
        let cross: f64 = late[a].iter().zip(&late[b]).map(|(x, y)| x * y).sum();
        let r = cross / (energy(&late[a]) * energy(&late[b])).sqrt();
        // 0.15: unrelated noise of this length reads below 0.03.
        assert!(r.abs() < 0.15, "tails of the two speakers correlate {r}");
    }
}

#[test]
fn left_and_right_are_similar_but_not_identical() {
    let s = spec(|s| (s.decay_s, s.liveliness) = (allowed(0.4), 1.0));
    let p = paths(&room(&s, &Sphere::new(48_000)));
    let [ll, lr, rl, rr] = &p;
    // 1 and 1.5 dB: a slight irregularity must not tilt the stereo image.
    assert!(db(energy(ll) / energy(rr)).abs() < 1.0);
    assert!(db(energy(lr) / energy(rl)).abs() < 1.5);
    let delay = kept_delay(ll, 48_000, f64::from(s.speaker_angle_deg));
    for (a, b) in [(ll, rr), (lr, rl)] {
        let (a_early, b_early) = (
            span(a, 48_000, delay + 0.004, delay + 0.03),
            span(b, 48_000, delay + 0.004, delay + 0.03),
        );
        let apart: f64 = a_early
            .iter()
            .zip(b_early)
            .map(|(x, y)| (x - y).powi(2))
            .sum();
        let part = apart / energy(a_early);
        println!(
            "early echoes, left against right: difference {:.1} dB",
            db(part)
        );
        // -20 dB: exact mirror images would give nothing at all.
        assert!(part > 0.01, "left and right are mirror images");
        // 2 dB: the same kind of room on both sides.
        assert!(db(energy(a_early) / energy(b_early)).abs() < 2.0);
    }
    let start = delay + 0.005;
    let (a, b) = (
        t20(ll, 48_000, 1000.0, start),
        t20(rr, 48_000, 1000.0, start),
    );
    // 10 %: one room, one decay.
    assert!((a / b - 1.0).abs() < 0.10, "decay {a} left, {b} right");
}

#[test]
fn tail_has_no_flutter_and_no_ringing() {
    let cases = [
        (
            "default",
            spec(|s| (s.decay_s, s.damping, s.liveliness) = (allowed(0.6), 0.0, 1.0)),
        ),
        // Equal sides are the worst case for piled-up echoes.
        (
            "square",
            spec(|s| {
                (s.width_m, s.depth_m, s.height_m, s.speaker_distance_m) = (3.0, 3.0, 2.4, 1.2);
                (s.decay_s, s.damping, s.liveliness) = (allowed(0.8), 0.0, 1.0);
            }),
        ),
    ];
    for (name, s) in cases {
        let decay = f64::from(s.decay_s);
        let p = paths(&room(&s, &Sphere::new(48_000)));
        let delay = kept_delay(&p[0], 48_000, f64::from(s.speaker_angle_deg));
        let late: Vec<Vec<f64>> = p
            .iter()
            .map(|x| {
                span(x, 48_000, delay + 0.05, delay + 0.6 * decay)
                    .iter()
                    .enumerate()
                    .map(|(i, v)| v * 10f64.powf(3.0 * i as f64 / 48_000.0 / decay))
                    .collect()
            })
            .collect();
        for (i, x) in late.iter().enumerate() {
            let band = band_pass(x, 48_000, 300.0, 8000.0);
            let size = size_for(band.len());
            let (mut re, mut im) = spectrum(&band, size);
            for k in 0..size {
                re[k] = re[k] * re[k] + im[k] * im[k];
                im[k] = 0.0;
            }
            fft(&mut re, &mut im, true);
            let worst = (144..2880)
                .map(|lag| (re[lag] / re[0]).abs())
                .fold(0.0, f64::max);
            println!("{name} path {i}: strongest repetition 3-60 ms {worst:.3}");
            // 0.15: noise of this length stays near 0.05, an audible flutter exceeds 0.3.
            assert!(worst < 0.15, "{name} path {i}: flutter, {worst}");
        }
        let size = size_for(late[0].len());
        let mut power = vec![0.0; size / 2];
        for x in &late {
            let (re, im) = spectrum(x, size);
            for k in 0..size / 2 {
                power[k] += re[k] * re[k] + im[k] * im[k];
            }
        }
        let mean = |f: f64, octaves: f64| {
            let bin = 48_000.0 / size as f64;
            let low = (f * 2f64.powf(-octaves / 2.0) / bin) as usize;
            let high = (f * 2f64.powf(octaves / 2.0) / bin) as usize;
            power[low..=high].iter().sum::<f64>() / (high - low + 1) as f64
        };
        let mut worst = (0.0, 0.0);
        // From 600 Hz: below that a small room rightly has single modes.
        let mut f = 600.0;
        while f < 12_000.0 {
            let excess = db(mean(f, 1.0 / 12.0) / mean(f, 1.0));
            if excess > worst.1 {
                worst = (f, excess);
            }
            f *= 2f64.powf(1.0 / 48.0);
        }
        println!(
            "{name}: highest peak {:.1} dB at {:.0} Hz",
            worst.1, worst.0
        );
        // 8 dB over the octave around it: noise stays within a few dB, a ringing tone is far above.
        assert!(
            worst.1 < 8.0,
            "{name}: ringing at {} Hz, {} dB",
            worst.0,
            worst.1
        );
    }
}

fn check_sound(s: &RoomSpec, f: &RoomFilters) {
    let n = f.ll.len();
    assert!(n > 0 && n <= MAX_TAPS, "length {n} for {:?}", fields(s));
    for x in [&f.ll, &f.lr, &f.rl, &f.rr] {
        assert_eq!(x.len(), n, "paths differ in length");
        assert!(
            x.iter().all(|v| v.is_finite()),
            "not a number for {:?}",
            fields(s)
        );
        assert!(
            x.iter().all(|v| *v == 0.0 || v.abs() >= f32::MIN_POSITIVE),
            "denormal for {:?}",
            fields(s)
        );
        // A filter gain far above any passive room.
        assert!(
            x.iter().all(|v| v.abs() < 16.0),
            "huge sample for {:?}",
            fields(s)
        );
        assert!(
            x.iter().any(|v| *v != 0.0),
            "silent path for {:?}",
            fields(s)
        );
    }
}

#[test]
fn every_clamped_room_is_finite_without_denormals() {
    let mut cases = vec![spec(|_| {}), spec(room_a), spec(room_b)];
    cases.push(clamped(|s| (0..9).for_each(|i| set_field(s, i, -1e9))));
    cases.push(clamped(|s| (0..9).for_each(|i| set_field(s, i, 1e9))));
    for field in 0..9 {
        cases.push(clamped(|s| set_field(s, field, -1e9)));
        cases.push(clamped(|s| set_field(s, field, 1e9)));
    }
    for s in &cases {
        let f = room(s, &Sphere::new(48_000));
        assert_eq!(f.rate, 48_000);
        check_sound(s, &f);
    }
}

#[test]
fn rates_agree() {
    let s = spec(|s| s.decay_s = allowed(0.4));
    let measured = [44_100u32, 48_000, 96_000].map(|rate| {
        let f = room(&s, &Sphere::new(rate));
        assert_eq!(f.rate, rate);
        let p = paths(&f);
        let delay = kept_delay(&p[0], rate, f64::from(s.speaker_angle_deg));
        let decay = p
            .iter()
            .map(|x| t20(x, rate, 1000.0, delay + 0.005))
            .sum::<f64>()
            / 4.0;
        let levels: Vec<f64> = [250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0]
            .iter()
            .map(|&c| {
                let (low, high) = (c / std::f64::consts::SQRT_2, c * std::f64::consts::SQRT_2);
                db(p.iter().map(|x| band_power(x, rate, low, high)).sum())
            })
            .collect();
        (delay, decay, levels, f.ll.len() as f64 / f64::from(rate))
    });
    println!("delay, T20 at 1 kHz, octave levels, seconds at 44.1/48/96 kHz: {measured:?}");
    let base = &measured[1];
    for other in [&measured[0], &measured[2]] {
        // 0.1 ms: about four samples at the lowest rate.
        assert!((other.0 - base.0).abs() < 1e-4);
        // 10 %: the noise of the tail may differ between rates.
        assert!((other.1 / base.1 - 1.0).abs() < 0.10);
        // 1.5 dB: about three times the scatter of an octave of fresh noise.
        for (a, b) in other.2.iter().zip(&base.2) {
            assert!((a - b).abs() < 1.5, "octave level {a} dB against {b} dB");
        }
        assert!((other.3 / base.3 - 1.0).abs() < 0.10);
    }
}

#[test]
fn same_input_gives_the_same_bits() {
    let bits = |f: &RoomFilters| {
        [&f.ll, &f.lr, &f.rl, &f.rr].map(|p| p.iter().map(|v| v.to_bits()).collect::<Vec<_>>())
    };
    let s = spec(|_| {});
    let first = bits(&room(&s, &Sphere::new(48_000)));
    room(&spec(room_b), &Sphere::new(44_100));
    assert!(
        first == bits(&room(&s, &Sphere::new(48_000))),
        "render is not deterministic"
    );
    let elsewhere = std::thread::spawn(move || bits(&room(&spec(|_| {}), &Sphere::new(48_000))));
    assert!(
        first == elsewhere.join().unwrap(),
        "another thread gives other bits"
    );
}

/// An ear set that is broken in one way.
struct Broken(u8);

impl EarSet for Broken {
    fn sample_rate(&self) -> u32 {
        48_000
    }

    fn response(&self, _: f32, _: f32, left: &mut Vec<f32>, right: &mut Vec<f32>) {
        left.clear();
        right.clear();
        match self.0 {
            0 => {}
            1 => {
                left.resize(64, f32::NAN);
                right.resize(64, f32::NAN);
            }
            _ => {
                left.resize(64, 0.1);
                right.resize(7, 0.1);
            }
        }
    }
}

#[test]
fn bad_input_is_an_error_and_never_a_panic() {
    let ears = Sphere::new(48_000);
    for field in 0..9 {
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let s = spec(|s| set_field(s, field, value));
            assert!(
                render(&s, &ears, 48_000).is_err(),
                "field {field} = {value} was accepted"
            );
        }
        // Finite nonsense may be refused or repaired.
        for value in [-5.0, 0.0, 1e9, f32::MAX] {
            let s = spec(|s| set_field(s, field, value));
            if let Ok(f) = render(&s, &ears, 48_000) {
                check_sound_or_silent(&f);
            }
        }
    }
    let s = spec(|_| {});
    assert!(render(&s, &ears, 0).is_err(), "rate 0 was accepted");
    assert!(
        render(&s, &Sphere::new(48_000), u32::MAX).is_err(),
        "rate u32::MAX was accepted"
    );
    let _ = render(&s, &ears, 1);
    // An ear set at another rate may be refused or converted.
    if let Ok(f) = render(&s, &ears, 44_100) {
        assert_eq!(f.rate, 44_100);
        check_sound_or_silent(&f);
    }
    assert!(
        render(&s, &Broken(0), 48_000).is_err(),
        "empty ear responses were accepted"
    );
    assert!(
        render(&s, &Broken(1), 48_000).is_err(),
        "NaN ear responses were accepted"
    );
    if let Ok(f) = render(&s, &Broken(2), 48_000) {
        check_sound_or_silent(&f);
    }
}

fn check_sound_or_silent(f: &RoomFilters) {
    for x in [&f.ll, &f.lr, &f.rl, &f.rr] {
        assert_eq!(x.len(), f.ll.len());
        assert!(x.iter().all(|v| v.is_finite()));
    }
}

#[test]
fn response_lasts_to_minus_60_db_and_stops() {
    for decay in [0.2, 0.5, 1.5] {
        let decay = allowed(decay);
        let s = spec(|s| (s.decay_s, s.damping) = (decay, 0.0));
        let p = paths(&room(&s, &Sphere::new(48_000)));
        let decay = f64::from(decay);
        let seconds = p[0].len() as f64 / 48_000.0;
        let delay = kept_delay(&p[0], 48_000, f64::from(s.speaker_angle_deg));
        let line = slope(&envelope(&p, 48_000, delay + 0.025, delay + 0.6 * decay));
        let last = envelope(&p, 48_000, seconds - 0.01001, seconds);
        let end = last[0].1 - (line.1 + line.0 * delay);
        println!("decay {decay} s: {seconds:.3} s long, last 10 ms at {end:.1} dB");
        // -60 dB takes one decay time; 0.8 allows a fade, 1.3 and 0.1 s the delay and margin.
        assert!(
            seconds >= 0.8 * decay && seconds <= 1.3 * decay + 0.1,
            "{seconds} s for a decay of {decay} s"
        );
        // 10 dB spare for noise and for where the start of the decay is read.
        assert!(end <= -50.0, "cut off while still at {end} dB");
    }
}

#[test]
fn liveliness_and_distance_set_the_balance_of_room_and_direct() {
    let direct_to_room = |distance: f32, liveliness: f32| {
        let s = spec(|s| {
            (s.speaker_distance_m, s.liveliness, s.damping) = (distance, liveliness, 0.0);
        });
        let p = paths(&room(&s, &Sphere::new(48_000)));
        let delay = kept_delay(&p[0], 48_000, f64::from(s.speaker_angle_deg));
        let t = delay + head(unit(f64::from(s.speaker_angle_deg), 0.0)).delay[0];
        let direct = energy(span(&p[0], 48_000, t - 0.001, t + 0.0015));
        db(direct / (energy(&p[0]) - direct))
    };
    let (soft, full) = (direct_to_room(1.5, 0.3), direct_to_room(1.5, 1.0));
    let (near, far) = (direct_to_room(1.0, 1.0), direct_to_room(2.5, 1.0));
    println!(
        "direct to room: liveliness 0.3 {soft:.1} dB, 1.0 {full:.1} dB; 1 m {near:.1} dB, 2.5 m {far:.1} dB"
    );
    // 3 dB: liveliness more than triples.
    assert!(soft > full + 3.0);
    // Distance loss gives 8 dB from 1 to 2.5 m in a steady room; 3 dB at the least.
    assert!(near > far + 3.0);
}

#[test]
fn render_time_is_printed() {
    for (name, s) in [
        ("default", spec(|_| {})),
        (
            "longest",
            clamped(|s| (s.decay_s, s.width_m, s.depth_m) = (1e9, 1e9, 1e9)),
        ),
    ] {
        let ears = Sphere::new(48_000);
        let start = Instant::now();
        let f = room(&s, &ears);
        println!(
            "{name}: rendered {:.2} s of room in {:?}, {} ear responses asked",
            f.ll.len() as f64 / 48_000.0,
            start.elapsed(),
            ears.asked.lock().unwrap().len()
        );
    }
}
