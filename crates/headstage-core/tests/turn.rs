//! Head tracking held to direct convolution, and searched for clicks.
//!
//! The room is made up here. To run everything with measured rooms too, put `CR1.wav` and
//! `CR1-turn.wav` (`tools/make_rooms.py`, `tools/make_turn_rooms.py`) or those of `CR7` in one
//! folder and name it in `HEADSTAGE_TURN_ROOMS`.
//!
//! `cargo test -p headstage-core --release --test turn -- --nocapture` prints every number.
//! Timing: the same with `--ignored`.

use headstage_core::{DIRECTIONS, FilterSet, Renderer, TurnError, TurnRenderer, TurnSet};
use rand::{Rng, SeedableRng, rngs::StdRng};
use realfft::RealFftPlanner;
use realfft::num_complex::Complex;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::f64::consts::{PI, TAU};
use std::time::Instant;

struct Counting;
thread_local! {
    static CALLS: Cell<usize> = const { Cell::new(0) };
    static BYTES: Cell<isize> = const { Cell::new(0) };
}
fn count(bytes: isize) {
    let _ = CALLS.try_with(|c| c.set(c.get() + 1));
    let _ = BYTES.try_with(|b| b.set(b.get() + bytes));
}
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        count(l.size() as isize);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        count(-(l.size() as isize));
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        count(n as isize - l.size() as isize);
        unsafe { System.realloc(p, l, n) }
    }
}
#[global_allocator]
static A: Counting = Counting;

const RATE: f64 = 48_000.0;
const BLOCK: usize = 128;
/// Turned samples per direction, and the length of the fade at their end.
const TURNED: usize = 2048;
const JOIN: usize = 256;

/// `[speaker][ear]`.
type Paths<const N: usize> = [[Vec<f32>; 2]; N];

struct Room<const N: usize> {
    name: String,
    front: Paths<N>,
    turned: Paths<N>,
}

impl<const N: usize> Room<N> {
    fn set(&self) -> TurnSet<N> {
        TurnSet::new(&self.front, &self.turned).unwrap()
    }

    /// What is to be heard at one whole degree: the recording, then a linear
    /// fade into the front direction.
    fn path(&self, direction: usize, speaker: usize, ear: usize) -> Vec<f64> {
        let front = &self.front[speaker][ear];
        let turned = &self.turned[speaker][ear][direction * TURNED..][..TURNED];
        (0..front.len().max(TURNED))
            .map(|i| {
                let front = front.get(i).map_or(0.0, |v| *v as f64);
                let turned = turned.get(i).map_or(0.0, |v| *v as f64);
                let share = (TURNED.saturating_sub(i) as f64 / JOIN as f64).min(1.0);
                share * turned + (1.0 - share) * front
            })
            .collect()
    }
}

/// Adds a sound arriving `at` seconds from `azimuth` degrees (left positive, seen
/// from the head) at both ears: later, weaker and duller at the far one.
fn arrive(ears: [&mut [f32]; 2], azimuth: f64, at: f64, gain: f64) {
    let side = azimuth.to_radians().sin();
    for (ear, out) in ears.into_iter().enumerate() {
        let near = if ear == 0 { side } else { -side };
        let time = (at - 0.000_33 * near) * RATE;
        let level = gain * 10f64.powf(near * 6.0 / 20.0);
        // A windowed sinc whose cutoff falls towards the shadow side.
        let cutoff = 0.6 + 0.3 * near;
        let first = time.ceil() as isize - 16;
        for i in first.max(0)..first + 32 {
            let t = i as f64 - time;
            let x = PI * t * cutoff;
            let sinc = if x.abs() < 1e-9 { 1.0 } else { x.sin() / x };
            if let Some(o) = out.get_mut(i as usize) {
                *o += (level * cutoff * sinc * (0.5 + 0.5 * (PI * t / 16.0).cos())) as f32;
            }
        }
    }
}

/// A made-up room: a direct sound and 40 echoes for each speaker, over a noise tail.
fn made_up<const N: usize>(azimuths: [f64; N], len: usize) -> Room<N> {
    let mut rng = StdRng::seed_from_u64(31);
    let echoes: [Vec<[f64; 3]>; N] = std::array::from_fn(|speaker| {
        let mut all = vec![[azimuths[speaker], 0.001, 0.5]];
        all.extend((0..40).map(|_| {
            let at: f64 = rng.gen_range(0.002..0.04);
            [rng.gen_range(-180.0..180.0), at, 0.2 * (-at * 60.0).exp()]
        }));
        all
    });
    let tail: Paths<N> = std::array::from_fn(|_| {
        std::array::from_fn(|_| {
            (0..len)
                .map(|i| {
                    let t = i as f64 / RATE;
                    rng.gen_range(-0.004..0.004) * ((-t * 20.0).exp() * (t * 100.0).min(1.0)) as f32
                })
                .collect()
        })
    });
    let heard = |direction: usize, len: usize| -> Paths<N> {
        std::array::from_fn(|speaker| {
            let [mut l, mut r] = tail[speaker].clone().map(|path| path[..len].to_vec());
            for &[azimuth, at, gain] in &echoes[speaker] {
                arrive([&mut l, &mut r], azimuth - direction as f64, at, gain);
            }
            [l, r]
        })
    };
    let mut turned: Paths<N> = std::array::from_fn(|_| [Vec::new(), Vec::new()]);
    for direction in 0..DIRECTIONS {
        for (all, one) in turned
            .iter_mut()
            .flatten()
            .zip(heard(direction, TURNED).iter().flatten())
        {
            all.extend(one);
        }
    }
    Room {
        name: "made up".into(),
        front: heard(0, len),
        turned,
    }
}

/// Four channels of 32-bit float samples as `[speaker][ear]`.
fn read_wav(path: &std::path::Path) -> Paths<2> {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut at = 12;
    loop {
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        if &bytes[at..at + 4] == b"data" {
            let samples: Vec<f32> = bytes[at + 8..at + 8 + size]
                .chunks_exact(4)
                .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
                .collect();
            return std::array::from_fn(|s| {
                std::array::from_fn(|e| {
                    let channel = samples.iter().skip(2 * s + e);
                    channel.step_by(4).copied().collect()
                })
            });
        }
        at += 8 + size + size % 2;
    }
}

/// The made-up room, and the measured ones if there are any.
fn rooms() -> Vec<Room<2>> {
    let mut rooms = vec![made_up([30.0, -30.0], 7000)];
    if let Some(folder) = std::env::var_os("HEADSTAGE_TURN_ROOMS") {
        let folder = std::path::PathBuf::from(folder);
        for name in ["CR1", "CR7"] {
            if folder.join(format!("{name}-turn.wav")).is_file() {
                rooms.push(Room {
                    name: name.into(),
                    front: read_wav(&folder.join(format!("{name}.wav"))),
                    turned: read_wav(&folder.join(format!("{name}-turn.wav"))),
                });
            }
        }
        assert!(rooms.len() > 1, "no rooms in HEADSTAGE_TURN_ROOMS");
    }
    rooms
}

fn noise(rng: &mut StdRng, n: usize) -> Vec<f32> {
    (0..n).map(|_| rng.gen_range(-0.5..0.5)).collect()
}

/// Noise that falls by 3 dB per octave (Paul Kellet's filter).
fn pink(rng: &mut StdRng, n: usize) -> Vec<f32> {
    let mut b = [0.0f64; 3];
    (0..n)
        .map(|_| {
            let white: f64 = rng.gen_range(-0.5..0.5);
            b[0] = 0.99765 * b[0] + white * 0.0990460;
            b[1] = 0.96300 * b[1] + white * 0.2965164;
            b[2] = 0.57000 * b[2] + white * 1.0526913;
            (0.2 * (b[0] + b[1] + b[2] + white * 0.1848)) as f32
        })
        .collect()
}

fn sine(hz: f64, n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| (0.5 * (TAU * hz * i as f64 / RATE).sin()) as f32)
        .collect()
}

/// Pulses at a gliding voice pitch through three resonances, in syllables with
/// silence between them.
fn speech_like(n: usize) -> Vec<f32> {
    let mut phase = 0.0;
    let mut out: Vec<f64> = (0..n)
        .map(|i| {
            let t = i as f64 / RATE;
            phase += (120.0 + 20.0 * (TAU * 1.5 * t).sin()) / RATE;
            let pulse = if phase >= 1.0 { 1.0 } else { 0.0 };
            phase %= 1.0;
            pulse * (TAU * 6.0 * t).sin().max(0.0)
        })
        .collect();
    for (hz, width) in [(600.0, 80.0), (1300.0, 100.0), (2600.0, 150.0)] {
        let r = (-PI * width / RATE).exp();
        let (a1, a2) = (2.0 * r * (TAU * hz / RATE).cos(), -r * r);
        let (mut y1, mut y2) = (0.0, 0.0);
        for v in &mut out {
            let y = *v + a1 * y1 + a2 * y2;
            (y2, y1) = (y1, y);
            *v = y;
        }
    }
    let peak = out.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    out.iter().map(|v| (0.5 * v / peak) as f32).collect()
}

/// `inputs` through the room held at each of `wanted` whole degrees, by plain
/// convolution in double precision: `[direction][ear][sample]`, empty if not wanted.
fn held(
    room: &Room<2>,
    inputs: &[Vec<f32>; 2],
    wanted: impl Iterator<Item = usize>,
) -> Vec<[Vec<f64>; 2]> {
    let n = inputs[0].len();
    let size = (n + room.front[0][0].len().max(TURNED)).next_power_of_two();
    let mut planner = RealFftPlanner::<f64>::new();
    let forward = planner.plan_fft_forward(size);
    let inverse = planner.plan_fft_inverse(size);
    let spectrum = |x: &mut dyn Iterator<Item = f64>| {
        let mut time = vec![0.0; size];
        time.iter_mut().zip(x).for_each(|(t, v)| *t = v);
        let mut freq = forward.make_output_vec();
        forward.process(&mut time, &mut freq).unwrap();
        freq
    };
    let sounds: [_; 2] =
        std::array::from_fn(|s| spectrum(&mut inputs[s].iter().map(|v| *v as f64 / size as f64)));
    let mut all = vec![[Vec::new(), Vec::new()]; DIRECTIONS];
    for direction in wanted {
        let direction = direction % DIRECTIONS;
        if !all[direction][0].is_empty() {
            continue;
        }
        all[direction] = std::array::from_fn(|ear| {
            let mut sum = vec![Complex::default(); size / 2 + 1];
            for (speaker, sound) in sounds.iter().enumerate() {
                let filter = spectrum(&mut room.path(direction, speaker, ear).into_iter());
                for ((sum, x), h) in sum.iter_mut().zip(sound).zip(filter) {
                    *sum += x * h;
                }
            }
            sum[0].im = 0.0;
            sum[size / 2].im = 0.0;
            let mut time = inverse.make_output_vec();
            inverse.process(&mut sum, &mut time).unwrap();
            time.truncate(n);
            time
        });
    }
    all
}

/// The mix of the two whole degrees beside `angle` (0 or more), at sample `t`.
fn between(held: &[[Vec<f64>; 2]], ear: usize, t: usize, angle: f64) -> f64 {
    let (low, share) = (angle.floor(), angle - angle.floor());
    let at = |direction: usize| held[direction % DIRECTIONS][ear].get(t).copied();
    let mut sum = (1.0 - share) * at(low as usize).unwrap();
    if share > 0.0 {
        sum += share * at(low as usize + 1).unwrap();
    }
    sum
}

/// Runs `inputs` in calls of the given sizes; `angle` tells where the head is
/// after so many samples.
fn run<const N: usize>(
    e: &mut TurnRenderer<N>,
    inputs: &[Vec<f32>; N],
    angle: impl Fn(usize) -> f64,
    mut size: impl FnMut() -> usize,
) -> [Vec<f32>; 2] {
    let n = inputs[0].len();
    let (mut l, mut r) = (vec![9.0; n], vec![9.0; n]);
    let mut p = 0;
    while p < n {
        let q = (p + size()).min(n);
        e.render(
            angle(q) as f32,
            std::array::from_fn(|s| &inputs[s][p..q]),
            &mut l[p..q],
            &mut r[p..q],
        );
        p = q;
    }
    [l, r]
}

/// Random call sizes, with 0, 1 and 4096 among them.
fn sizes(seed: u64) -> impl FnMut() -> usize {
    let mut rng = StdRng::seed_from_u64(seed);
    let mut i = 0usize;
    move || {
        i += 1;
        match i % 7 {
            1 => 1,
            4 => 4096,
            5 => 0,
            _ => rng.gen_range(0..1500),
        }
    }
}

fn db(ratio: f64) -> f64 {
    20.0 * ratio.max(1e-15).log10()
}

fn rms(x: impl Iterator<Item = f64>) -> f64 {
    let (sum, n) = x.fold((0.0, 0), |(sum, n), v| (sum + v * v, n + 1));
    (sum / n.max(1) as f64).sqrt()
}

/// The largest error against the largest sample wanted, in dB.
fn error(got: &[f32], want: &[f64]) -> f64 {
    assert_eq!(got.len(), want.len());
    let peak = want.iter().fold(1e-9f64, |m, v| m.max(v.abs()));
    let worst = got.iter().zip(want);
    db(worst.fold(0.0f64, |m, (g, w)| m.max((*g as f64 - w).abs())) / peak)
}

#[test]
fn facing_forward_is_the_still_renderer_bit_for_bit() {
    let mut rng = StdRng::seed_from_u64(1);
    for room in rooms() {
        let x: [Vec<f32>; 2] = std::array::from_fn(|_| noise(&mut rng, 60_000));
        let mut still = Renderer::new(FilterSet::from_paths(&room.front).unwrap(), 1);
        let mut want = [vec![0.0; 60_000], vec![0.0; 60_000]];
        let [l, r] = &mut want;
        still.process(&x[0], &x[1], l, r);
        let mut e = TurnRenderer::new(room.set());
        assert_eq!(e.latency_samples(), 0);
        for angle in [0.0, 720.0] {
            let got = run(&mut e, &x, |_| angle, sizes(2));
            for (got, want) in got.iter().flatten().zip(want.iter().flatten()) {
                assert_eq!(got.to_bits(), want.to_bits(), "{}: {got} {want}", room.name);
            }
            e.reset();
        }
    }
}

#[test]
fn held_angles_are_the_recordings_and_their_mixes() {
    let mut rng = StdRng::seed_from_u64(3);
    for room in rooms() {
        let x: [Vec<f32>; 2] = std::array::from_fn(|_| noise(&mut rng, 25_000));
        // What is asked for, and the same angle from 0 to 360.
        let angles = [
            (1.0, 1.0),
            (37.0, 37.0),
            (90.0, 90.0),
            (180.0, 180.0),
            (359.0, 359.0),
            (-30.0, 330.0),
            (370.0, 10.0),
            (12.5, 12.5),
            (200.25, 200.25),
            (359.5, 359.5),
            (-0.5, 359.5),
        ];
        let wanted = angles
            .iter()
            .flat_map(|&(_, a)| [a as usize, a as usize + 1]);
        let held = held(&room, &x, wanted);
        for (i, (asked, angle)) in angles.into_iter().enumerate() {
            let mut e = TurnRenderer::new(room.set());
            let got = run(&mut e, &x, |_| asked, sizes(i as u64));
            for (ear, mine) in got.iter().enumerate() {
                let want: Vec<f64> = (0..x[0].len())
                    .map(|t| between(&held, ear, t, angle))
                    .collect();
                let off = error(mine, &want);
                println!(
                    "{}: {asked} degrees, ear {ear}: error {off:.0} dB",
                    room.name
                );
                assert!(off < -100.0, "{}: {asked} degrees: {off} dB", room.name);
            }
        }
    }
}

/// Head turned left: the right ear is nearer to both front speakers, so sound
/// comes there first and louder. Turned right, the left ear.
#[test]
fn turning_left_brings_the_right_ear_nearer() {
    for room in rooms() {
        for (angle, near, far) in [(90.0, 1, 0), (-90.0, 0, 1)] {
            for speaker in 0..2 {
                let mut x = [vec![0.0; 2048], vec![0.0; 2048]];
                x[speaker][0] = 1.0;
                let got = run(&mut TurnRenderer::new(room.set()), &x, |_| angle, || 2048);
                let first = |ear: usize| {
                    let peak = got[ear].iter().fold(0.0f32, |m, v| m.max(v.abs()));
                    got[ear].iter().position(|v| v.abs() > 0.3 * peak).unwrap()
                };
                let loud = |ear: usize| rms(got[ear].iter().map(|v| *v as f64));
                assert!(first(near) + 5 < first(far), "{}: {angle}", room.name);
                assert!(loud(near) > 1.2 * loud(far), "{}: {angle}", room.name);
            }
        }
    }
}

/// Highest level in any window of 1 ms, against the level of the whole sound.
fn worst_burst(x: &[f64], whole: f64) -> f64 {
    let windows = x.windows(48).step_by(12);
    db(windows.map(|w| rms(w.iter().copied())).fold(0.0, f64::max) / whole)
}

/// A windowed-sinc low-pass at `hz`.
fn low_pass(hz: f64) -> Vec<f64> {
    (-256..=256)
        .map(|i| {
            let (t, w) = (i as f64, PI * i as f64 / 257.0);
            let sinc = if i == 0 {
                2.0 * hz / RATE
            } else {
                (TAU * hz / RATE * t).sin() / (PI * t)
            };
            sinc * (0.42 + 0.5 * w.cos() + 0.08 * (2.0 * w).cos())
        })
        .collect()
}

fn filtered(x: &[f64], taps: &[f64]) -> Vec<f64> {
    let dot = |w: &[f64]| w.iter().zip(taps).map(|(a, b)| a * b).sum();
    x.windows(taps.len()).map(dot).collect()
}

/// Only what is above 5 kHz.
fn high_part(x: &[f64]) -> Vec<f64> {
    let mut taps = low_pass(5000.0);
    taps.iter_mut().for_each(|v| *v = -*v);
    taps[256] += 1.0;
    filtered(x, &taps)
}

fn wide(x: &[f32]) -> Vec<f64> {
    x.iter().map(|v| *v as f64).collect()
}

/// `make` cut to what is below 3.5 kHz and started softly.
fn soft(n: usize, make: impl FnOnce(usize) -> Vec<f32>) -> Vec<f32> {
    let low = filtered(&wide(&make(n + 512)), &low_pass(3500.0));
    let rise = |i: usize| 0.5 - 0.5 * (PI * (i as f64 / 2400.0).min(1.0)).cos();
    let shaped = low.iter().enumerate().map(|(i, v)| (v * rise(i)) as f32);
    shaped.collect()
}

/// Turning heads are searched for clicks in two ways, all the way round.
///
/// 1. What is heard above 5 kHz of sounds that have nothing above 4 kHz, in the
///    worst millisecond, against the level of the sound. A click reaches all
///    frequencies; a smooth change adds next to nothing there.
/// 2. The difference to an ideal turn, whose filters change with every sample,
///    in its worst millisecond. This also covers the treble.
///
/// Both are also taken of a turn with a planted fault: the same angles, but the
/// filters switched hard at each block instead of moved. The measures must see it.
///
/// Even an ideal turn is not silent above 5 kHz, because the recordings of
/// neighbouring degrees differ. So the limits are set against the ideal turn.
#[test]
fn turning_makes_no_clicks() {
    // Skips the start of the sound itself.
    const START: usize = 7000;
    // At 400 degrees per second, a little more than the whole circle after START.
    // All of it takes minutes in a debug build: there only a part, with one sound.
    let short = cfg!(debug_assertions);
    let n = if short { 14_976 } else { 50_304 };
    let mut rng = StdRng::seed_from_u64(4);
    for room in rooms() {
        let signals = [
            ("sine", [0, 1].map(|_| soft(n, |n| sine(1000.0, n)))),
            ("pink noise", [0, 1].map(|_| soft(n, |n| pink(&mut rng, n)))),
            ("speech-like", [0, 1].map(|_| soft(n, speech_like))),
            ("full pink noise", [0, 1].map(|_| pink(&mut rng, n))),
            ("full speech-like", [0, 1].map(|_| speech_like(n))),
        ];
        println!(
            "\n{}: dB, the worse ear. Error to the promise | above 5 kHz: turning in calls of \
             128, of 32/480/1024, ideal, planted | difference to ideal: turning, planted",
            room.name
        );
        for (signal, x) in signals {
            if short && signal != "sine" {
                continue;
            }
            // Passes 0 on the way.
            let begin = 330.0;
            let degrees = (400.0 * n as f64 / RATE) as usize + 3;
            let held = held(&room, &x, 330..330 + degrees.min(DIRECTIONS));
            let steady = [0.0, 30.0, 90.0, 200.0, 400.0].map(|speed| (speed, false));
            for (speed, reversing) in steady.into_iter().chain([(400.0, true)]) {
                let angle = |t: usize| {
                    let way = speed * t as f64 / RATE;
                    // To and fro over 80 degrees, while the middle goes round once.
                    let swing = 80.0 * (way / 80.0 - 2.0 * (way / 160.0).round()).abs();
                    begin + if reversing { swing + way / 2.0 } else { way }
                };
                let [got, others @ ..] = [BLOCK, 32, 480, 1024].map(|size| {
                    let mut e = TurnRenderer::new(room.set());
                    run(&mut e, &x, angle, || size).map(|ear| wide(&ear))
                });
                let mut worst = [f64::MIN; 7];
                for (ear, mine) in got.iter().enumerate() {
                    let turn = |filters: &dyn Fn(usize) -> f64| -> Vec<f64> {
                        (0..n).map(filters).collect()
                    };
                    let at = |t: usize, angle: f64| between(&held, ear, t, angle);
                    let end = |t: usize| angle((t / BLOCK + 1) * BLOCK);
                    let ideal = turn(&|t| at(t, angle(t + 1)));
                    let planted = turn(&|t| at(t, end(t)));
                    // The engine's promise: a straight line between the block's ends.
                    let promised = turn(&|t| {
                        let share = (t % BLOCK + 1) as f64 / BLOCK as f64;
                        let begin = end(t.saturating_sub(BLOCK));
                        (1.0 - share) * at(t, begin) + share * at(t, end(t))
                    });

                    let whole = rms(ideal[START..].iter().copied());
                    let high = |x: &[f64]| worst_burst(&high_part(&x[START..]), whole);
                    let apart = |x: &[f64]| {
                        let gap: Vec<f64> = x.iter().zip(&ideal).map(|(a, b)| a - b).collect();
                        worst_burst(&gap[START..], whole)
                    };
                    let single: Vec<f32> = mine.iter().map(|v| *v as f32).collect();
                    let other = others.iter().map(|other| high(&other[ear]));
                    for (worst, now) in worst.iter_mut().zip([
                        error(&single, &promised),
                        high(mine),
                        other.fold(f64::MIN, f64::max),
                        high(&ideal),
                        high(&planted),
                        apart(mine),
                        apart(&planted),
                    ]) {
                        *worst = worst.max(now);
                    }
                }
                let [off, high, other, ideal, planted, apart, apart_planted] = worst;
                let how = if reversing { "to and fro" } else { "" };
                println!(
                    "{signal:16} {speed:3} deg/s: {off:4.0} | {high:4.0} {other:4.0} {ideal:4.0} \
                     {planted:4.0} | {apart:4.0} {apart_planted:4.0} {how}"
                );
                assert!(off < -100.0, "not what was promised");
                if speed == 0.0 {
                    assert!(apart < -100.0, "not still");
                    continue;
                }
                // Both are worst where the recordings of two neighbours differ most.
                assert!(apart < apart_planted - 3.0, "no better than the fault");
                if !signal.starts_with("full") {
                    assert!(high < (ideal + 8.0).max(-105.0), "a click");
                    assert!(
                        other < (ideal + 8.0).max(-80.0),
                        "a click with other call sizes"
                    );
                    assert!(planted > high.max(other) + 30.0, "the fault goes unseen");
                }
            }
        }
    }
}

/// The head tracker may jump, for example when the centre is set again.
#[test]
fn a_jump_in_the_angle_becomes_a_quick_turn() {
    const N: usize = 30_000;
    for room in rooms() {
        let x = [0, 1].map(|_| soft(N, |n| sine(1000.0, n)));
        for jump in [5.0, 180.0] {
            for size in [64, 1024] {
                let angle = |t: usize| if t > 15_360 { jump } else { 0.0 };
                let mut e = TurnRenderer::new(room.set());
                let got = run(&mut e, &x, angle, || size).map(|ear| wide(&ear));
                let held = held(&room, &x, [0, jump as usize].into_iter());
                for (ear, mine) in got.iter().enumerate() {
                    let hard: Vec<f64> = (0..N)
                        .map(|t| between(&held, ear, t, angle(t + 1)))
                        .collect();
                    let whole = rms(hard[7000..].iter().copied());
                    let high = |x: &[f64]| worst_burst(&high_part(&x[7000..]), whole);
                    let single: Vec<f32> = mine[24_000..].iter().map(|v| *v as f32).collect();
                    let (turned, switched) = (high(mine), high(&hard));
                    let off = error(&single, &hard[24_000..]);
                    println!(
                        "{}: jump by {jump}, calls of {size}, ear {ear}: above 5 kHz \
                         {turned:.0} dB, switched hard {switched:.0} dB, settled within {off:.0} dB",
                        room.name
                    );
                    assert!(turned < switched - 30.0 && off < -100.0);
                }
            }
        }
    }
}

#[test]
fn seven_speakers_turn_too() {
    let mut rng = StdRng::seed_from_u64(5);
    let room = made_up([30.0, -30.0, 0.0, 100.0, -100.0, 145.0, -145.0], 5000);
    let x: [Vec<f32>; 7] = std::array::from_fn(|_| noise(&mut rng, 20_000));
    for direction in [0, 37, 300] {
        let paths: Paths<7> = std::array::from_fn(|speaker| {
            std::array::from_fn(|ear| {
                let path = room.path(direction, speaker, ear);
                path.iter().map(|v| *v as f32).collect()
            })
        });
        let mut still = Renderer::new(FilterSet::from_paths(&paths).unwrap(), 1);
        let (mut l, mut r) = (vec![0.0; 20_000], vec![0.0; 20_000]);
        still.render_speakers(std::array::from_fn(|s| &x[s][..]), &mut l, &mut r);
        let mut e = TurnRenderer::new(room.set());
        let got = run(&mut e, &x, |_| direction as f64, sizes(6));
        for (got, want) in got.iter().zip([l, r]) {
            assert!(error(got, &wide(&want)) < -100.0, "{direction} degrees");
        }
    }
}

#[test]
fn bad_input_is_refused_or_ignored() {
    let mut rng = StdRng::seed_from_u64(7);
    let room = made_up([30.0, -30.0], 3000);
    let shape = |turned: &Paths<2>| TurnSet::new(&room.front, turned).err();
    let mut turned = room.turned.clone();
    turned[1][0].pop();
    assert_eq!(shape(&turned), Some(TurnError::Shape));
    assert_eq!(shape(&Default::default()), Some(TurnError::Shape));
    let mut turned = room.turned.clone();
    turned[1][0][70_000] = f32::NAN;
    assert!(matches!(shape(&turned), Some(TurnError::Filter(_))));

    // An angle that is no number changes nothing.
    let x: [Vec<f32>; 2] = std::array::from_fn(|_| noise(&mut rng, 5000));
    let mut e = TurnRenderer::new(room.set());
    let want = run(&mut e, &x, |_| 20.0, || BLOCK);
    e.reset();
    let odd = |t: usize| match t / BLOCK % 3 {
        1 => 20.0,
        2 => f64::NAN,
        _ => f64::INFINITY,
    };
    assert_eq!(run(&mut e, &x, odd, || BLOCK), want);

    // After a reset, silence in is silence out.
    e.reset();
    let silent = [vec![0.0; 5000], vec![0.0; 5000]];
    let got = run(&mut e, &silent, |_| 50.0, || BLOCK);
    assert!(got.iter().flatten().all(|v| *v == 0.0));
}

fn allocator_calls<const N: usize>(azimuths: [f64; N]) -> usize {
    let mut rng = StdRng::seed_from_u64(8);
    let room = made_up(azimuths, 24_000);
    let x = noise(&mut rng, 4096);
    let mut e = TurnRenderer::new(room.set());
    let (mut l, mut r) = (vec![0.0; 4096], vec![0.0; 4096]);
    let before = CALLS.with(|c| c.get());
    for i in 0..300 {
        let n = [64, 512, 300, 4096, 1, 0][i % 6];
        let angle = [0.0, 7.3, 200.0, -90.0, f32::NAN][i / 7 % 5];
        e.render(angle, [&x[..n]; N], &mut l[..n], &mut r[..n]);
        if i == 200 {
            e.reset();
        }
    }
    CALLS.with(|c| c.get()) - before
}

#[test]
fn turning_never_touches_the_allocator() {
    assert_eq!(allocator_calls([30.0, -30.0]), 0);
    assert_eq!(
        allocator_calls([30.0, -30.0, 0.0, 100.0, -100.0, 145.0, -145.0]),
        0
    );
}

/// Average load and dearest block of `render`, in shares of one core. Each
/// block's shortest time over the passes leaves out most of what other programs
/// took.
fn load(mut render: impl FnMut(usize)) -> (f64, f64) {
    let mut times = vec![f64::INFINITY; 4000];
    for _ in 0..7 {
        for (i, best) in times.iter_mut().enumerate() {
            let start = Instant::now();
            render(i);
            *best = best.min(start.elapsed().as_secs_f64());
        }
    }
    let budget = BLOCK as f64 / RATE;
    let worst = times.iter().fold(0.0f64, |m, t| m.max(*t));
    (times.iter().sum::<f64>() / 4000.0 / budget, worst / budget)
}

fn cost<const N: usize>(azimuths: [f64; N]) {
    let mut rng = StdRng::seed_from_u64(9);
    let room = made_up(azimuths, 24_000);
    let x: [Vec<f32>; N] = std::array::from_fn(|_| noise(&mut rng, BLOCK));
    let inputs: [&[f32]; N] = std::array::from_fn(|s| &x[s][..]);
    let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);

    let bytes = || BYTES.with(|b| b.get()) as f64 / 1e6;
    let before = bytes();
    let mut still = Renderer::new(FilterSet::from_paths(&room.front).unwrap(), 1);
    let still_size = bytes() - before;
    let (average, worst) = load(|_| still.render_speakers(inputs, &mut l, &mut r));
    let percent = |v: f64| 100.0 * v;
    println!(
        "N = {N}, 0.5 s room, blocks of 128: still renderer {:.2}% of one core on average, \
         dearest block {:.1}%, {still_size:.1} MB",
        percent(average),
        percent(worst)
    );

    let before = bytes();
    let start = Instant::now();
    let set = room.set();
    let made = start.elapsed().as_secs_f64();
    let mut e = TurnRenderer::new(set);
    println!(
        "  turning renderer {:.1} MB, prepared in {made:.2} s",
        bytes() - before
    );
    for (what, speed, from) in [
        ("forward", 0.0, 0.0),
        ("held at a half degree", 0.0, 10.5),
        ("turning at 90 deg/s", 90.0, 0.0),
        ("turning at 400 deg/s", 400.0, 0.0),
    ] {
        let (average, worst) = load(|i| {
            let angle = from + speed * (i * BLOCK) as f64 / RATE;
            e.render(angle as f32, inputs, &mut l, &mut r);
        });
        println!(
            "  {what}: {:.2}% on average, dearest block {:.1}%",
            percent(average),
            percent(worst)
        );
        e.reset();
    }
}

#[test]
#[ignore = "timing; run in release, alone on a quiet machine"]
fn turning_against_still_cost() {
    cost([30.0, -30.0]);
    cost([30.0, -30.0, 0.0, 100.0, -100.0, 145.0, -145.0]);
}
