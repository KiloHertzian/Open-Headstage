//! Acceptance tests, written before the engine. The engine must satisfy them unchanged.
//!
//! Expected public API:
//!   Irs { ll, lr, rl, rr: Vec<f32> }          speaker -> ear: `lr` is left speaker, right ear
//!   FilterSet::prepare(&Irs) -> Result<FilterSet, FilterError>       allocates; never on audio thread
//!   Renderer::new(FilterSet, fade_samples: usize) -> Renderer
//!   Renderer::process(&mut self, in_l, in_r, out_l, out_r)            equal lengths, any length
//!   Renderer::swap(&mut self, Box<FilterSet>) -> Result<(), Box<FilterSet>>
//!                                             Err returns the set when a fade is still running
//!   Renderer::take_retired(&mut self) -> Option<Box<FilterSet>>       old set, once its fade ended
//!   Renderer::latency_samples(&self) -> usize
//!   Renderer::reset(&mut self)

use headstage_core::{FilterSet, Irs, Renderer};
use rand::{Rng, SeedableRng, rngs::StdRng};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::time::Instant;

/// Longest wait, in samples, before a fade starts when filters have a long tail.
/// Filters that fit the zero-delay head must start fading at once.
const MAX_SWAP_PREP: usize = 16_384;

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

fn noise(rng: &mut StdRng, n: usize, amp: f32) -> Vec<f32> {
    (0..n).map(|_| rng.gen_range(-amp..amp)).collect()
}

fn decaying(rng: &mut StdRng, n: usize) -> Vec<f32> {
    let k = 6.0 / n as f32;
    (0..n)
        .map(|i| rng.gen_range(-0.2f32..0.2) * (-k * i as f32).exp())
        .collect()
}

fn irs(rng: &mut StdRng, lens: [usize; 4]) -> Irs {
    Irs {
        ll: decaying(rng, lens[0]),
        lr: decaying(rng, lens[1]),
        rl: decaying(rng, lens[2]),
        rr: decaying(rng, lens[3]),
    }
}

fn naive(x: &[f32], h: &[f32], out: &mut [f64]) {
    for (i, o) in out.iter_mut().enumerate() {
        let m = h.len().min(i + 1);
        *o += (0..m).map(|k| h[k] as f64 * x[i - k] as f64).sum::<f64>();
    }
}

fn expected(i: &Irs, l: &[f32], r: &[f32]) -> (Vec<f64>, Vec<f64>) {
    let (mut a, mut b) = (vec![0.0; l.len()], vec![0.0; l.len()]);
    naive(l, &i.ll, &mut a);
    naive(r, &i.rl, &mut a);
    naive(l, &i.lr, &mut b);
    naive(r, &i.rr, &mut b);
    (a, b)
}

fn run(
    e: &mut Renderer,
    l: &[f32],
    r: &[f32],
    mut size: impl FnMut() -> usize,
) -> (Vec<f32>, Vec<f32>) {
    let (mut a, mut b) = (vec![9.0; l.len()], vec![9.0; l.len()]);
    let mut p = 0;
    while p < l.len() {
        let q = (p + size()).min(l.len());
        e.process(&l[p..q], &r[p..q], &mut a[p..q], &mut b[p..q]);
        p = q;
    }
    (a, b)
}

fn assert_close(got: &[f32], want: &[f64], tol: f64, what: &str) {
    let peak = want.iter().fold(1e-3f64, |m, v| m.max(v.abs()));
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        assert!(
            (*g as f64 - w).abs() <= tol * peak,
            "{what}: sample {i}: got {g}, want {w}"
        );
    }
}

#[test]
fn matches_direct_convolution_with_zero_delay() {
    let mut rng = StdRng::seed_from_u64(1);
    let cases = [
        [1, 1, 1, 1],
        [63, 64, 65, 127],
        [128, 129, 255, 257],
        [511, 512, 513, 1025],
        [2047, 2048, 2049, 4097],
        [1, 9000, 300, 20000],
    ];
    for lens in cases {
        let n = 26_000;
        let (l, r) = (noise(&mut rng, n, 1.0), noise(&mut rng, n, 1.0));
        let h = irs(&mut rng, lens);
        let (wa, wb) = expected(&h, &l, &r);
        let mut e = Renderer::new(FilterSet::prepare(&h).unwrap(), 256);
        assert_eq!(e.latency_samples(), 0);
        let mut s = StdRng::seed_from_u64(7);
        let (a, b) = run(&mut e, &l, &r, || s.gen_range(0..1500));
        assert_close(&a, &wa, 2e-5, &format!("left ear {lens:?}"));
        assert_close(&b, &wb, 2e-5, &format!("right ear {lens:?}"));
    }
}

#[test]
fn host_block_size_does_not_change_the_sound() {
    let mut rng = StdRng::seed_from_u64(2);
    let n = 40_000;
    let (l, r) = (noise(&mut rng, n, 1.0), noise(&mut rng, n, 1.0));
    let h = irs(&mut rng, [30_000, 25_000, 25_000, 30_000]);
    let mut reference = Renderer::new(FilterSet::prepare(&h).unwrap(), 256);
    let (a, _) = run(&mut reference, &l, &r, || 512);
    let want: Vec<f64> = a.iter().map(|v| *v as f64).collect();
    for size in [1, 17, 64, 480, 1024, 4096, 40_000] {
        let mut e = Renderer::new(FilterSet::prepare(&h).unwrap(), 256);
        let (b, _) = run(&mut e, &l, &r, || size);
        assert_close(&b, &want, 2e-5, &format!("block size {size}"));
    }
}

#[test]
fn audio_thread_never_touches_the_allocator() {
    let mut rng = StdRng::seed_from_u64(3);
    let (x, h1, h2) = (
        noise(&mut rng, 4096, 1.0),
        irs(&mut rng, [50_000; 4]),
        irs(&mut rng, [20_000; 4]),
    );
    let mut e = Renderer::new(FilterSet::prepare(&h1).unwrap(), 512);
    let mut next = Some(Box::new(FilterSet::prepare(&h2).unwrap()));
    let (mut a, mut b) = (vec![0.0; 4096], vec![0.0; 4096]);
    let mut retired = None;
    let before = CALLS.with(|c| c.get());
    for i in 0..200 {
        let n = [64, 512, 300, 4096, 1][i % 5];
        if i == 50 {
            assert!(e.swap(next.take().unwrap()).is_ok());
        }
        e.process(&x[..n], &x[..n], &mut a[..n], &mut b[..n]);
        if retired.is_none() {
            retired = e.take_retired();
        }
    }
    e.reset();
    let after = CALLS.with(|c| c.get());
    assert_eq!(after - before, 0, "allocator calls on the audio thread");
    assert!(
        retired.is_some(),
        "the old filters come back to be freed elsewhere"
    );
}

#[test]
fn swapping_identical_filters_is_inaudible() {
    let mut rng = StdRng::seed_from_u64(4);
    let n = 40_000;
    let (l, r) = (noise(&mut rng, n, 1.0), noise(&mut rng, n, 1.0));
    let h = irs(&mut rng, [20_000; 4]);
    let (want, _) = expected(&h, &l, &r);
    let mut e = Renderer::new(FilterSet::prepare(&h).unwrap(), 480);
    let mut got = vec![0.0; n];
    let mut other = vec![0.0; n];
    let (mut p, mut swaps) = (0, 0);
    while p < n {
        let q = (p + 200).min(n);
        if p % 3000 == 0 && e.swap(Box::new(FilterSet::prepare(&h).unwrap())).is_ok() {
            swaps += 1;
        }
        e.process(&l[p..q], &r[p..q], &mut got[p..q], &mut other[p..q]);
        drop(e.take_retired());
        p = q;
    }
    assert!(swaps >= 2, "only {swaps} swaps were accepted");
    assert_close(&got, &want, 4e-5, "identical swap");
}

#[test]
fn swap_fades_smoothly_and_settles_on_the_new_filters() {
    let mut rng = StdRng::seed_from_u64(5);
    let one = |g: f32| Irs {
        ll: vec![g],
        lr: vec![0.0],
        rl: vec![0.0],
        rr: vec![g],
    };
    let x = vec![1.0f32; 8000];
    let mut e = Renderer::new(FilterSet::prepare(&one(1.0)).unwrap(), 500);
    let (mut a, mut b) = (vec![0.0; 8000], vec![0.0; 8000]);
    e.process(&x[..1000], &x[..1000], &mut a[..1000], &mut b[..1000]);
    assert!(
        e.swap(Box::new(FilterSet::prepare(&one(0.0)).unwrap()))
            .is_ok()
    );
    let again = e.swap(Box::new(FilterSet::prepare(&one(0.5)).unwrap()));
    assert!(
        again.is_err(),
        "a second swap during a fade is refused, not dropped"
    );
    e.process(&x[1000..], &x[1000..], &mut a[1000..], &mut b[1000..]);
    let step = a
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0f32, f32::max);
    assert!(step < 0.01, "largest jump {step}");
    assert!(
        a[1510..].iter().all(|v| v.abs() < 1e-4),
        "settled on the new filters"
    );

    // Long filters: after the swap the tail must come from the new set, using the input already heard.
    let n = 40_000;
    let (l, r) = (noise(&mut rng, n, 1.0), noise(&mut rng, n, 1.0));
    let (h1, h2) = (
        irs(&mut rng, [20_000; 4]),
        irs(&mut rng, [24_000, 3, 9000, 24_000]),
    );
    let (want, _) = expected(&h2, &l, &r);
    let mut e = Renderer::new(FilterSet::prepare(&h1).unwrap(), 500);
    let (mut a, mut b) = (vec![0.0; n], vec![0.0; n]);
    e.process(
        &l[..12_345],
        &r[..12_345],
        &mut a[..12_345],
        &mut b[..12_345],
    );
    assert!(e.swap(Box::new(FilterSet::prepare(&h2).unwrap())).is_ok());
    e.process(
        &l[12_345..],
        &r[12_345..],
        &mut a[12_345..],
        &mut b[12_345..],
    );
    // Long tails may take time to prepare in the background before the fade starts.
    let settled = 12_345 + 501 + MAX_SWAP_PREP;
    assert_close(
        &a[settled..],
        &want[settled..],
        4e-5,
        "long filters after swap",
    );
}

#[test]
fn reset_forgets_old_sound_and_bad_filters_are_refused() {
    let mut rng = StdRng::seed_from_u64(6);
    let h = irs(&mut rng, [30_000; 4]);
    let x = noise(&mut rng, 30_000, 1.0);
    let zero = vec![0.0; 30_000];
    let mut e = Renderer::new(FilterSet::prepare(&h).unwrap(), 256);
    run(&mut e, &x, &x, || 777);
    e.reset();
    let (a, b) = run(&mut e, &zero, &zero, || 777);
    assert!(a.iter().chain(&b).all(|v| *v == 0.0));

    let mut bad = irs(&mut rng, [10; 4]);
    bad.rl[3] = f32::NAN;
    assert!(FilterSet::prepare(&bad).is_err());
    bad.rl.clear();
    let e = FilterSet::prepare(&bad);
    assert!(e.is_ok(), "an empty path means silence on that path");
}

/// `cargo test -p headstage-core --release -- --ignored --nocapture`
#[test]
#[ignore = "timing; run alone on a quiet machine"]
fn two_second_room_meets_the_deadline() {
    let mut rng = StdRng::seed_from_u64(8);
    let rate = 96_000.0;
    let h = irs(&mut rng, [192_000; 4]);
    for block in [64usize, 128, 512, 1024] {
        let x = noise(&mut rng, block, 0.5);
        let (mut a, mut b) = (vec![0.0; block], vec![0.0; block]);
        let mut e = Renderer::new(FilterSet::prepare(&h).unwrap(), 512);
        let budget = block as f64 / rate;
        let mut t: Vec<f64> = (0..(8.0 / budget) as usize)
            .map(|_| {
                let s = Instant::now();
                e.process(&x, &x, &mut a, &mut b);
                s.elapsed().as_secs_f64() / budget
            })
            .collect();
        let average = t.iter().sum::<f64>() / t.len() as f64;
        t.sort_by(f64::total_cmp);
        let p999 = t[t.len() * 999 / 1000];
        println!(
            "block {block}: average {:.2}%, 99.9th {:.2}%, worst {:.2}% of the time available",
            average * 100.0,
            p999 * 100.0,
            t[t.len() - 1] * 100.0
        );
        assert!(average < 0.05, "average load {average}");
        assert!(p999 < 0.25, "99.9th percentile load {p999}");
    }
}
