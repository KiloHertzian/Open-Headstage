//! `N` speakers to two ears, and stereo held to the same arithmetic as before.
//!
//! Timing: `cargo test -p headstage-core --release --test surround -- --ignored --nocapture`

use headstage_core::{FilterSet, Renderer};
use rand::{Rng, SeedableRng, rngs::StdRng};
use realfft::{RealFftPlanner, num_complex::Complex};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::time::Instant;

struct Counting;
thread_local!(static CALLS: Cell<usize> = const { Cell::new(0) });
fn count() {
    let _ = CALLS.try_with(|c| c.set(c.get() + 1));
}
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        count();
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        count();
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        count();
        unsafe { System.realloc(p, l, n) }
    }
}
#[global_allocator]
static A: Counting = Counting;

/// `[speaker][ear]`.
type Paths<const N: usize> = [[Vec<f32>; 2]; N];

fn noise(rng: &mut StdRng, n: usize) -> Vec<f32> {
    (0..n).map(|_| rng.gen_range(-1.0..1.0)).collect()
}

fn decaying(rng: &mut StdRng, n: usize) -> Vec<f32> {
    let k = 6.0 / n.max(1) as f32;
    (0..n)
        .map(|i| rng.gen_range(-0.2f32..0.2) * (-k * i as f32).exp())
        .collect()
}

fn paths<const N: usize>(rng: &mut StdRng, lens: [[usize; 2]; N]) -> Paths<N> {
    lens.map(|ears| ears.map(|n| decaying(rng, n)))
}

/// Responses that end in every level, one of them empty.
const LENS: [[usize; 2]; 7] = [
    [18_000, 17_000],
    [16_500, 19_000],
    [1, 127],
    [129, 2049],
    [9000, 0],
    [20_000, 18_500],
    [3000, 16_385],
];

/// Random block sizes, with 1 and 4096 among them.
fn blocks(seed: u64) -> impl FnMut() -> usize {
    let mut rng = StdRng::seed_from_u64(seed);
    let mut i = 0usize;
    move || {
        i += 1;
        match i % 7 {
            1 => 1,
            4 => 4096,
            _ => rng.gen_range(0..1500),
        }
    }
}

fn run<const N: usize>(
    e: &mut Renderer<N>,
    inputs: &[Vec<f32>; N],
    from: usize,
    to: usize,
    mut size: impl FnMut() -> usize,
) -> [Vec<f32>; 2] {
    let (mut l, mut r) = (vec![9.0; to - from], vec![9.0; to - from]);
    let mut p = from;
    while p < to {
        let q = (p + size()).min(to);
        e.render_speakers(
            std::array::from_fn(|s| &inputs[s][p..q]),
            &mut l[p - from..q - from],
            &mut r[p - from..q - from],
        );
        p = q;
    }
    [l, r]
}

/// Adds `h` convolved with `x` into `out`.
fn convolve(x: &[f32], h: &[f32], out: &mut [f64]) {
    for (at, &v) in x.iter().enumerate().filter(|(_, v)| **v != 0.0) {
        if at >= out.len() {
            break;
        }
        for (o, &t) in out[at..].iter_mut().zip(h) {
            *o += v as f64 * t as f64;
        }
    }
}

fn assert_close(got: &[f32], want: &[f64], what: &str) {
    let peak = want.iter().fold(1e-3f64, |m, v| m.max(v.abs()));
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        assert!(
            (*g as f64 - w).abs() <= 2e-5 * peak,
            "{what}: sample {i}: got {g}, want {w}"
        );
    }
}

#[test]
fn each_speaker_alone_and_all_together_match_direct_convolution() {
    let mut rng = StdRng::seed_from_u64(21);
    let h = paths(&mut rng, LENS);
    // A burst longer than the largest partition, then room for the tails.
    let (burst, n) = (9000, 30_000);
    let x: [Vec<f32>; 7] = std::array::from_fn(|_| {
        let mut x = noise(&mut rng, burst);
        x.resize(n, 0.0);
        x
    });
    let silent: Vec<f32> = vec![0.0; n];
    let mut all = [vec![0.0f64; n], vec![0.0f64; n]];

    for speaker in 0..7 {
        let mut want = [vec![0.0f64; n], vec![0.0f64; n]];
        for ear in 0..2 {
            convolve(&x[speaker], &h[speaker][ear], &mut want[ear]);
            for (sum, v) in all[ear].iter_mut().zip(&want[ear]) {
                *sum += v;
            }
        }
        let alone = std::array::from_fn(|s| {
            if s == speaker {
                x[s].clone()
            } else {
                silent.clone()
            }
        });
        let mut e = Renderer::new(FilterSet::from_paths(&h).unwrap(), 256);
        assert_eq!(e.latency_samples(), 0);
        let got = run::<7>(&mut e, &alone, 0, n, blocks(speaker as u64));
        for ear in 0..2 {
            assert_close(
                &got[ear],
                &want[ear],
                &format!("speaker {speaker} ear {ear}"),
            );
        }
    }

    let mut e = Renderer::new(FilterSet::from_paths(&h).unwrap(), 256);
    let got = run(&mut e, &x, 0, n, blocks(99));
    for ear in 0..2 {
        assert_close(&got[ear], &all[ear], &format!("all speakers, ear {ear}"));
    }
}

/// The engine's own arithmetic written out in the plainest way: the head tap by
/// tap in 16 lanes, then each level's partitions in turn, speaker by speaker.
fn reference<const N: usize>(h: &Paths<N>, x: &[Vec<f32>; N]) -> [Vec<f32>; 2] {
    const HEAD: usize = 128;
    let n = x[0].len();
    let len = h.iter().flatten().map(Vec::len).max().unwrap_or(0);
    let mut out = [vec![0.0f32; n], vec![0.0f32; n]];
    for (ear, out) in out.iter_mut().enumerate() {
        for (t, o) in out.iter_mut().enumerate() {
            for (x, h) in x.iter().zip(h) {
                let mut lanes = [0.0f32; 16];
                for i in 0..HEAD {
                    // Oldest sample first; its tap is the latest one.
                    let back = HEAD - 1 - i;
                    let tap = h[ear].get(back).copied().unwrap_or(0.0);
                    let v = if t >= back { x[t - back] } else { 0.0 };
                    lanes[i % 16] += tap * v;
                }
                *o += lanes.iter().sum::<f32>();
            }
        }
    }

    let mut planner = RealFftPlanner::<f32>::new();
    // Partition size, partitions of delay, one past the last tap.
    for (size, lead, end) in [(128, 1, 2048), (1024, 2, 16_384), (8192, 2, 1 << 19)] {
        let partitions = len.min(end).saturating_sub(size * lead).div_ceil(size);
        if partitions == 0 {
            continue;
        }
        let forward = planner.plan_fft_forward(2 * size);
        let inverse = planner.plan_fft_inverse(2 * size);
        let spectrum = |time: &mut Vec<f32>| {
            let mut freq = forward.make_output_vec();
            forward.process(time, &mut freq).unwrap();
            freq
        };
        let filters: Vec<[[Vec<Complex<f32>>; 2]; N]> = (0..partitions)
            .map(|p| {
                std::array::from_fn(|s| {
                    std::array::from_fn(|ear| {
                        let path = &h[s][ear];
                        let from = (size * (lead + p)).min(path.len());
                        let to = (from + size).min(path.len()).min(end);
                        let mut time = vec![0.0; 2 * size];
                        for (t, v) in time.iter_mut().zip(&path[from..to]) {
                            *t = v * (1.0 / (2 * size) as f32);
                        }
                        spectrum(&mut time)
                    })
                })
            })
            .collect();
        // Spectrum of the input block ending at `(frame + 1) * size`, with the one before.
        let frames: Vec<[Vec<Complex<f32>>; N]> = (0..n / size)
            .map(|frame| {
                std::array::from_fn(|s| {
                    let mut time: Vec<f32> = (0..2 * size)
                        .map(|i| {
                            (((frame + 1) * size + i).checked_sub(2 * size))
                                .map_or(0.0, |j| x[s][j])
                        })
                        .collect();
                    spectrum(&mut time)
                })
            })
            .collect();
        for block in lead..n.div_ceil(size) {
            let newest = block - lead;
            for (ear, out) in out.iter_mut().enumerate() {
                let mut sum = vec![Complex::<f32>::default(); size + 1];
                for (p, filter) in filters.iter().enumerate().take(newest + 1) {
                    for (input, filter) in frames[newest - p].iter().zip(filter) {
                        for ((a, x), h) in sum.iter_mut().zip(input).zip(&filter[ear]) {
                            a.re += x.re * h.re - x.im * h.im;
                            a.im += x.re * h.im + x.im * h.re;
                        }
                    }
                }
                sum[0].im = 0.0;
                sum[size].im = 0.0;
                let mut time = inverse.make_output_vec();
                inverse.process(&mut sum, &mut time).unwrap();
                for (o, v) in out[block * size..].iter_mut().zip(&time[size..]) {
                    *o += v;
                }
            }
        }
    }
    out
}

fn assert_same_bits(got: &[f32], want: &[f32], what: &str) {
    assert_eq!(got.len(), want.len());
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        assert!(
            g.to_bits() == w.to_bits(),
            "{what}: sample {i}: got {g}, want {w}"
        );
    }
}

#[test]
fn stereo_bits_are_those_of_the_plain_arithmetic() {
    let mut rng = StdRng::seed_from_u64(22);
    let h = paths(&mut rng, [[20_000, 700], [9000, 18_000]]);
    let n = 30_000;
    let x: [Vec<f32>; 2] = std::array::from_fn(|_| noise(&mut rng, n));
    let want = reference(&h, &x);

    let irs = headstage_core::Irs {
        ll: h[0][0].clone(),
        lr: h[0][1].clone(),
        rl: h[1][0].clone(),
        rr: h[1][1].clone(),
    };
    let mut e = Renderer::new(FilterSet::prepare(&irs).unwrap(), 256);
    let (mut l, mut r) = (vec![9.0; n], vec![9.0; n]);
    let mut size = blocks(5);
    let mut p = 0;
    while p < n {
        let q = (p + size()).min(n);
        e.process(&x[0][p..q], &x[1][p..q], &mut l[p..q], &mut r[p..q]);
        p = q;
    }
    assert_same_bits(&l, &want[0], "process, left ear");
    assert_same_bits(&r, &want[1], "process, right ear");

    let mut e = Renderer::new(FilterSet::from_paths(&h).unwrap(), 256);
    let got = run(&mut e, &x, 0, n, blocks(6));
    assert_same_bits(&got[0], &want[0], "from_paths, left ear");
    assert_same_bits(&got[1], &want[1], "from_paths, right ear");
}

#[test]
fn seven_speakers_swap_and_reset() {
    let mut rng = StdRng::seed_from_u64(23);
    let first = paths(&mut rng, LENS);
    let mut lens = LENS;
    lens.reverse();
    let second = paths(&mut rng, lens);
    let n = 60_000;
    let x: [Vec<f32>; 7] = std::array::from_fn(|_| noise(&mut rng, n));
    let set = |h: &Paths<7>| FilterSet::from_paths(h).unwrap();
    let fresh = |h: &Paths<7>| run(&mut Renderer::new(set(h), 1), &x, 0, n, || 512);
    let (old, new) = (fresh(&first), fresh(&second));

    // A swap: the old filters until the fade starts, the new ones once it ends.
    let (at, fade) = (20_000, 500);
    let mut e = Renderer::new(set(&first), fade);
    let before = run(&mut e, &x, 0, at, blocks(1));
    assert!(e.swap(Box::new(set(&second))).is_ok());
    assert!(e.swap(Box::new(set(&first))).is_err());
    let after = run(&mut e, &x, at, n, blocks(2));
    let settled = at + 16_384 + fade + 1;
    for ear in 0..2 {
        assert_same_bits(&before[ear], &old[ear][..at], "before the swap");
        assert_same_bits(
            &after[ear][settled - at..],
            &new[ear][settled..],
            "after the swap",
        );
    }
    assert!(e.take_retired().is_some());

    // A reset is like new, also in the middle of a swap, which it completes.
    assert!(e.swap(Box::new(set(&first))).is_ok());
    run(&mut e, &x, 0, 3000, blocks(3));
    e.reset();
    assert!(e.take_retired().is_some());
    let again = run(&mut e, &x, 0, n, blocks(4));
    for ear in 0..2 {
        assert_same_bits(&again[ear], &old[ear], "after reset");
    }
    e.reset();
    let silent: [Vec<f32>; 7] = std::array::from_fn(|_| vec![0.0; 30_000]);
    let got = run(&mut e, &silent, 0, 30_000, blocks(5));
    assert!(got.iter().flatten().all(|v| *v == 0.0));
}

#[test]
fn seven_speakers_never_touch_the_allocator() {
    let mut rng = StdRng::seed_from_u64(24);
    let first = paths(&mut rng, [[50_000; 2]; 7]);
    let second = paths(&mut rng, [[20_000; 2]; 7]);
    let x = noise(&mut rng, 4096);
    let mut e = Renderer::new(FilterSet::from_paths(&first).unwrap(), 512);
    let mut next = Some(Box::new(FilterSet::from_paths(&second).unwrap()));
    let (mut a, mut b) = (vec![0.0; 4096], vec![0.0; 4096]);
    let mut retired = None;
    let before = CALLS.with(|c| c.get());
    for i in 0..200 {
        let n = [64, 512, 300, 4096, 1][i % 5];
        if i == 50 {
            assert!(e.swap(next.take().unwrap()).is_ok());
        }
        e.render_speakers([&x[..n]; 7], &mut a[..n], &mut b[..n]);
        if retired.is_none() {
            retired = e.take_retired();
        }
    }
    e.reset();
    let after = CALLS.with(|c| c.get());
    assert_eq!(after - before, 0, "allocator calls on the audio thread");
    assert!(retired.is_some());
}

/// Load of `N` speakers over 30 seconds of noise at 48 kHz in blocks of 256.
///
/// Every pass does the same work block for block, so each block's shortest time
/// over the passes leaves out most of what other programs took.
fn cost<const N: usize>(seconds: f64) {
    const RATE: f64 = 48_000.0;
    const BLOCK: usize = 256;
    const PASSES: usize = 7;
    let mut rng = StdRng::seed_from_u64(25);
    let h = paths(&mut rng, [[(seconds * RATE) as usize; 2]; N]);
    let x: [Vec<f32>; N] = std::array::from_fn(|_| noise(&mut rng, 188 * BLOCK));
    let (mut a, mut b) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    let mut times = vec![f64::INFINITY; (30.0 * RATE) as usize / BLOCK];
    let mut slowest = 0.0f64;
    for _ in 0..PASSES {
        let mut e = Renderer::new(FilterSet::from_paths(&h).unwrap(), 512);
        for (i, best) in times.iter_mut().enumerate() {
            let from = (i % 188) * BLOCK;
            let inputs = std::array::from_fn(|s| &x[s][from..from + BLOCK]);
            let start = Instant::now();
            e.render_speakers(inputs, &mut a, &mut b);
            let time = start.elapsed().as_secs_f64();
            std::hint::black_box((&a, &b));
            *best = best.min(time);
            slowest = slowest.max(time);
        }
    }
    let average = times.iter().sum::<f64>() / times.len() as f64;
    let worst = times.iter().fold(0.0f64, |m, &t| m.max(t));
    println!(
        "N = {N}, {seconds} s room: average {:.2}% of one core, worst block {:.0} us \
         (slowest seen, other programs included: {:.0} us; a block lasts {:.0} us)",
        100.0 * average / (BLOCK as f64 / RATE),
        1e6 * worst,
        1e6 * slowest,
        1e6 * BLOCK as f64 / RATE,
    );
}

#[test]
#[ignore = "timing; run in release, alone on a quiet machine"]
fn seven_speakers_against_stereo_cost() {
    for seconds in [0.35, 1.0] {
        cost::<2>(seconds);
        cost::<7>(seconds);
    }
}
