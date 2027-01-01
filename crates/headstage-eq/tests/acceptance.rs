//! Acceptance tests for `headstage-eq`, written before the implementation. Do not edit.
//!
//! ASSUMED PUBLIC API (crate `headstage_eq`; all items at the crate root; no dev-dependencies
//! are used; forbid unsafe with `#![forbid(unsafe_code)]` in lib.rs, NOT in Cargo `[lints]`,
//! because these tests need a counting allocator):
//!
//! ```ignore
//! #[derive(Clone, Copy, Debug, PartialEq)] pub enum FilterKind { Peak, LowShelf, HighShelf }
//! #[derive(Clone, Copy, Debug, PartialEq)] pub struct Band { pub kind: FilterKind, pub freq_hz: f32, pub q: f32, pub gain_db: f32 }
//! #[derive(Clone, Debug, Default, PartialEq)] pub struct EqProfile { pub preamp_db: f32, pub bands: Vec<Band> }
//! pub const MAX_BANDS: usize;                          // >= 10
//! #[derive(Debug)] pub struct ParseError;              // any shape; Display + std::error::Error
//! #[derive(Clone, Debug, PartialEq)] pub struct Curve { pub points: Vec<(f32, f32)> } // (Hz, dB), ascending Hz
//! impl Curve { pub fn value_db(&self, hz: f32) -> f32; }   // linear in log(Hz), held flat outside
//! pub fn parse_parametric_eq(text: &str) -> Result<EqProfile, ParseError>; // AutoEq "ParametricEQ.txt"; OFF filters skipped
//! // Header row with "frequency"; level column is "raw" if present, else the second column.
//! pub fn parse_measurement_csv(text: &str) -> Result<Curve, ParseError>;
//!
//! #[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum Form { OverEar, InEar, Earbud }
//! #[derive(Clone, Copy, Debug, PartialEq, Eq)]
//! pub enum Rig { Gras45, Gras43ag7, Iec711, GrasRa0045, Bk5128, Bk4620, HmsII3, Ears711, Unknown }
//! #[derive(Clone, Debug)] pub struct TargetCurve {
//!     pub name: String, pub curve: Curve, pub rig: Rig, pub form: Form,
//!     pub bass_shelf_db: f32, pub tilt_db_per_octave: f32,
//!     pub credit: String, pub licence: String,
//! }
//! impl TargetCurve {
//!     pub fn from_csv(name: &str, rig: Rig, form: Form, csv: &str) -> Result<Self, ParseError>; // shelf = tilt = 0
//!     pub fn value_db(&self, hz: f32) -> f32;          // curve + bass shelf + tilt
//!     pub fn mismatch(&self, rig: Rig, form: Form) -> Option<String>; // Some(warning) if not made for that rig and form
//!     pub fn bundled() -> Vec<TargetCurve>;            // each with non-empty credit and licence
//! }
//!
//! #[derive(Clone, Copy, Debug)] pub struct Limits { pub max_boost_db: f32, /* other fields free */ }
//! impl Default for Limits;                             // max_boost_db == 6.0
//! // Never panics. Boost limit applies to the combined response of the bands (preamp excluded).
//! // preamp_db cancels the largest boost, so preamp + bands never exceeds 0 dB.
//! // Above 8 kHz: peak Q <= 2.0, shelf Q <= 1.0.
//! pub fn fit(measurement: &Curve, target: &TargetCurve, bands: usize, limits: &Limits) -> EqProfile;
//! // Gain of the whole profile (preamp included), one value per frequency.
//! pub fn response_db(profile: &EqProfile, sample_rate: f32, freqs: &[f32]) -> Vec<f32>;
//! // Change in K-weighted pink-noise loudness, profile on minus off, in dB.
//! pub fn loudness_db(profile: &EqProfile, sample_rate: f32) -> f32;
//!
//! pub struct EqProcessor;                              // Send
//! impl EqProcessor {
//!     pub fn new(sample_rate: f32) -> Self;            // flat profile, enabled
//!     pub fn set_profile(&mut self, profile: &EqProfile); // no allocation; 20 ms click-free change
//!     pub fn set_enabled(&mut self, on: bool);         // no allocation; 20 ms click-free
//!     pub fn process(&mut self, l: &mut [f32], r: &mut [f32]); // no allocation, no delay
//! }
//! ```

use headstage_eq::*;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::f64::consts::PI;

// ---------- counting allocator (per thread) ----------

struct Counting;
thread_local! {
    static ARMED: Cell<bool> = const { Cell::new(false) };
    static COUNT: Cell<usize> = const { Cell::new(0) };
}
fn note() {
    let _ = ARMED.try_with(|armed| {
        if armed.get() {
            let _ = COUNT.try_with(|c| c.set(c.get() + 1));
        }
    });
}
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        note();
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        note();
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        note();
        unsafe { System.realloc(p, l, n) }
    }
}
#[global_allocator]
static ALLOCATOR: Counting = Counting;

// ---------- helpers ----------

const RATES: [f32; 3] = [44_100.0, 48_000.0, 96_000.0];

// Invented headphones, written by tools/eq_fixtures.py.
const SAMPLES: [(&str, &str, &str); 5] = [
    (
        "made-up-over-ear-a",
        include_str!("fixtures/made-up-over-ear-a_ParametricEQ.txt"),
        include_str!("fixtures/made-up-over-ear-a.csv"),
    ),
    (
        "made-up-over-ear-b",
        include_str!("fixtures/made-up-over-ear-b_ParametricEQ.txt"),
        include_str!("fixtures/made-up-over-ear-b.csv"),
    ),
    (
        "made-up-over-ear-c",
        include_str!("fixtures/made-up-over-ear-c_ParametricEQ.txt"),
        include_str!("fixtures/made-up-over-ear-c.csv"),
    ),
    (
        "made-up-over-ear-d",
        include_str!("fixtures/made-up-over-ear-d_ParametricEQ.txt"),
        include_str!("fixtures/made-up-over-ear-d.csv"),
    ),
    (
        "made-up-in-ear-a",
        include_str!("fixtures/made-up-in-ear-a_ParametricEQ.txt"),
        include_str!("fixtures/made-up-in-ear-a.csv"),
    ),
];

/// The gain of each correction in `SAMPLES` at 48 kHz, computed by the script itself.
const RESPONSES: [&str; 5] = [
    include_str!("fixtures/made-up-over-ear-a_response.csv"),
    include_str!("fixtures/made-up-over-ear-b_response.csv"),
    include_str!("fixtures/made-up-over-ear-c_response.csv"),
    include_str!("fixtures/made-up-over-ear-d_response.csv"),
    include_str!("fixtures/made-up-in-ear-a_response.csv"),
];

/// A target written for these tests (not a published curve).
const TEST_TARGET: &str = "frequency,raw\n20,4\n100,3\n200,1\n500,0\n1000,0\n2000,3\n3000,8\n5000,5\n8000,1\n10000,0\n20000,-6\n";

fn test_target() -> TargetCurve {
    TargetCurve::from_csv("test", Rig::Gras45, Form::OverEar, TEST_TARGET).unwrap()
}

fn flat_target() -> TargetCurve {
    TargetCurve::from_csv(
        "flat",
        Rig::Gras45,
        Form::OverEar,
        "frequency,raw\n20,0\n1000,0\n20000,0\n",
    )
    .unwrap()
}

fn log_freqs(lo: f32, hi: f32, n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| lo * (hi / lo).powf(i as f32 / (n - 1) as f32))
        .collect()
}

fn band(kind: FilterKind, freq_hz: f32, q: f32, gain_db: f32) -> Band {
    Band {
        kind,
        freq_hz,
        q,
        gain_db,
    }
}

fn profile(preamp_db: f32, bands: &[Band]) -> EqProfile {
    EqProfile {
        preamp_db,
        bands: bands.to_vec(),
    }
}

/// RBJ cookbook biquad, evaluated on the unit circle: gain in dB.
fn rbj_db(b: &Band, fs: f64, f: f64) -> f64 {
    let a = 10f64.powf(f64::from(b.gain_db) / 40.0);
    let w0 = 2.0 * PI * f64::from(b.freq_hz) / fs;
    let (s, c) = w0.sin_cos();
    let al = s / (2.0 * f64::from(b.q));
    let sq = 2.0 * a.sqrt() * al;
    let (num, den) = match b.kind {
        FilterKind::Peak => (
            [1.0 + al * a, -2.0 * c, 1.0 - al * a],
            [1.0 + al / a, -2.0 * c, 1.0 - al / a],
        ),
        FilterKind::LowShelf => (
            [
                a * ((a + 1.0) - (a - 1.0) * c + sq),
                2.0 * a * ((a - 1.0) - (a + 1.0) * c),
                a * ((a + 1.0) - (a - 1.0) * c - sq),
            ],
            [
                (a + 1.0) + (a - 1.0) * c + sq,
                -2.0 * ((a - 1.0) + (a + 1.0) * c),
                (a + 1.0) + (a - 1.0) * c - sq,
            ],
        ),
        FilterKind::HighShelf => (
            [
                a * ((a + 1.0) + (a - 1.0) * c + sq),
                -2.0 * a * ((a - 1.0) + (a + 1.0) * c),
                a * ((a + 1.0) + (a - 1.0) * c - sq),
            ],
            [
                (a + 1.0) - (a - 1.0) * c + sq,
                2.0 * ((a - 1.0) - (a + 1.0) * c),
                (a + 1.0) - (a - 1.0) * c - sq,
            ],
        ),
    };
    let w = 2.0 * PI * f / fs;
    let power = |k: [f64; 3]| {
        let re = k[0] + k[1] * w.cos() + k[2] * (2.0 * w).cos();
        let im = k[1] * w.sin() + k[2] * (2.0 * w).sin();
        re * re + im * im
    };
    10.0 * (power(num) / power(den)).log10()
}

fn formula_db(p: &EqProfile, fs: f32, f: f32) -> f64 {
    f64::from(p.preamp_db)
        + p.bands
            .iter()
            .map(|b| rbj_db(b, f64::from(fs), f64::from(f)))
            .sum::<f64>()
}

/// Gain in dB at `f` of an impulse response.
fn dft_db(ir: &[f32], fs: f32, f: f32) -> f64 {
    let w = 2.0 * PI * f64::from(f) / f64::from(fs);
    let (mut re, mut im) = (0.0, 0.0);
    for (n, &x) in ir.iter().enumerate() {
        let (s, c) = (w * n as f64).sin_cos();
        re += f64::from(x) * c;
        im -= f64::from(x) * s;
    }
    10.0 * (re * re + im * im).log10()
}

fn run(p: &mut EqProcessor, l: &mut [f32], r: &mut [f32], block: usize) {
    for (l, r) in l.chunks_mut(block).zip(r.chunks_mut(block)) {
        p.process(l, r);
    }
}

fn settle(p: &mut EqProcessor, fs: f32) {
    let n = (fs * 0.5) as usize;
    run(p, &mut vec![0.0; n], &mut vec![0.0; n], 512);
}

fn impulse_response(p: &EqProfile, fs: f32) -> (Vec<f32>, Vec<f32>) {
    let mut eq = EqProcessor::new(fs);
    eq.set_profile(p);
    settle(&mut eq, fs);
    let n = fs as usize;
    let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
    l[0] = 0.5;
    r[0] = -0.25;
    run(&mut eq, &mut l, &mut r, 480);
    let l = l.iter().map(|x| x / 0.5).collect();
    let r = r.iter().map(|x| x / -0.25).collect();
    (l, r)
}

fn mixed_profile() -> EqProfile {
    use FilterKind::*;
    profile(
        -6.5,
        &[
            band(LowShelf, 105.0, 0.7, 6.0),
            band(Peak, 37.0, 3.96, 2.0),
            band(Peak, 180.0, 0.5, -4.0),
            band(Peak, 1200.0, 2.5, -3.0),
            band(Peak, 3200.0, 4.0, 4.0),
            band(Peak, 8800.0, 1.4, 5.0),
            band(HighShelf, 10_000.0, 0.7, -3.0),
        ],
    )
}

// ---------- parsing ----------

#[test]
fn parses_parametric_eq_files_in_autoeqs_format() {
    for (name, peq, _) in SAMPLES {
        let p = parse_parametric_eq(peq).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(p.bands.len(), 10, "{name}");
        assert!(p.preamp_db < 0.0 && p.preamp_db > -20.0, "{name}");
    }
    let p = parse_parametric_eq(SAMPLES[0].1).unwrap();
    assert_eq!(p.preamp_db, -6.2);
    assert_eq!(p.bands[0], band(FilterKind::LowShelf, 105.0, 0.7, 5.8));
    assert_eq!(p.bands[1], band(FilterKind::Peak, 7600.0, 1.6, 3.7));
    assert_eq!(p.bands[5], band(FilterKind::HighShelf, 10_000.0, 0.7, -1.7));
    // Windows line ends.
    assert_eq!(
        parse_parametric_eq(&SAMPLES[0].1.replace('\n', "\r\n")).unwrap(),
        p
    );
}

#[test]
fn off_filters_are_skipped() {
    let p = parse_parametric_eq(
        "Preamp: -1.0 dB\nFilter 1: OFF PK Fc 100 Hz Gain 9.0 dB Q 1.00\nFilter 2: ON PK Fc 200 Hz Gain 1.0 dB Q 1.00\n",
    )
    .unwrap();
    assert_eq!(p.bands, vec![band(FilterKind::Peak, 200.0, 1.0, 1.0)]);
}

#[test]
fn parses_measurement_csv() {
    for (name, _, csv) in SAMPLES {
        let c = parse_measurement_csv(csv).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(c.points.len(), 695, "{name}");
        assert!(c.points.windows(2).all(|w| w[0].0 < w[1].0), "{name}");
    }
    // "raw" is picked by name, not by position.
    let c = parse_measurement_csv("frequency,error,raw\n100,9,1\n1000,9,3\n").unwrap();
    assert_eq!(c.points, vec![(100.0, 1.0), (1000.0, 3.0)]);
    // Log-frequency interpolation, flat outside.
    let mid = (100.0f32 * 1000.0).sqrt();
    assert!((c.value_db(mid) - 2.0).abs() < 1e-3);
    assert_eq!(c.value_db(10.0), 1.0);
    assert_eq!(c.value_db(20_000.0), 3.0);
}

#[test]
fn hostile_parametric_eq_is_rejected() {
    let line = |fc: &str, gain: &str, q: &str| {
        format!("Preamp: -1.0 dB\nFilter 1: ON PK Fc {fc} Hz Gain {gain} dB Q {q}\n")
    };
    let mut cases = vec![
        String::new(),
        "   \n\n".into(),
        "<!DOCTYPE html><html><body>Not found</body></html>".into(),
        "404: Not Found".into(),
        "\0\u{1}\u{2}\u{fffd}garbage".into(),
        "frequency,raw\n20,1\n".into(),
        line("NaN", "1.0", "1.0"),
        line("100", "NaN", "1.0"),
        line("100", "1.0", "NaN"),
        line("inf", "1.0", "1.0"),
        line("100", "inf", "1.0"),
        line("100", "1e30", "1.0"),
        line("100", "900", "1.0"),
        line("-100", "1.0", "1.0"),
        line("0", "1.0", "1.0"),
        line("1e12", "1.0", "1.0"),
        line("100", "1.0", "0"),
        line("100", "1.0", "-2"),
        line("100", "abc", "1.0"),
        "Preamp: NaN dB\nFilter 1: ON PK Fc 100 Hz Gain 1.0 dB Q 1.0\n".into(),
        "Preamp: 1e30 dB\nFilter 1: ON PK Fc 100 Hz Gain 1.0 dB Q 1.0\n".into(),
        "Preamp: -1.0 dB\nFilter 1: ON XX Fc 100 Hz Gain 1.0 dB Q 1.0\n".into(),
        "Preamp: -1.0 dB\nFilter 1: ON PK Fc\n".into(),
        "Preamp:".into(),
    ];
    let mut many = String::from("Preamp: -1.0 dB\n");
    for i in 0..200_000 {
        many.push_str(&format!("Filter {i}: ON PK Fc 100 Hz Gain 1.0 dB Q 1.0\n"));
    }
    cases.push(many);
    cases.push("x".repeat(20_000_000));
    for case in &cases {
        let head: String = case.chars().take(80).collect();
        assert!(parse_parametric_eq(case).is_err(), "accepted: {head:?}");
    }
}

#[test]
fn hostile_csv_is_rejected() {
    let mut huge = String::from("frequency,raw\n");
    for i in 1..2_000_000u32 {
        huge.push_str(&format!("{i},0\n"));
    }
    let cases = [
        String::new(),
        "frequency,raw\n".into(),
        "<html>nope</html>".into(),
        "frequency,raw\n100,NaN\n200,1\n".into(),
        "frequency,raw\nNaN,1\n200,1\n".into(),
        "frequency,raw\n100,inf\n200,1\n".into(),
        "frequency,raw\n100,1e30\n200,1\n".into(),
        "frequency,raw\n-100,1\n200,1\n".into(),
        "frequency,raw\n100\n200\n".into(),
        "frequency,raw\n100,abc\n".into(),
        format!("frequency,raw\n100,{}\n", "9".repeat(5_000_000)),
        huge,
    ];
    for case in &cases {
        let head: String = case.chars().take(60).collect();
        assert!(parse_measurement_csv(case).is_err(), "accepted: {head:?}");
        assert!(
            TargetCurve::from_csv("x", Rig::Gras45, Form::OverEar, case).is_err(),
            "target accepted: {head:?}"
        );
    }
}

#[test]
fn truncated_and_mutated_input_never_panics() {
    let (_, peq, csv) = SAMPLES[0];
    for i in 0..peq.len() {
        let _ = parse_parametric_eq(&peq[..i]);
        let _ = parse_parametric_eq(&peq[i..]);
        let _ = parse_parametric_eq(&format!("{}é,{}", &peq[..i], &peq[i..]));
    }
    for i in (0..csv.len()).step_by(37) {
        let _ = parse_measurement_csv(&csv[..i]);
        let _ = parse_measurement_csv(&csv[i..]);
    }
}

// ---------- response ----------

#[test]
fn response_db_matches_the_formula() {
    let mut profiles = vec![mixed_profile()];
    profiles.extend(SAMPLES.map(|s| parse_parametric_eq(s.1).unwrap()));
    let freqs = log_freqs(20.0, 20_000.0, 120);
    for p in &profiles {
        for fs in RATES {
            let got = response_db(p, fs, &freqs);
            assert_eq!(got.len(), freqs.len());
            for (&f, g) in freqs.iter().zip(got) {
                let want = formula_db(p, fs, f);
                assert!(
                    (f64::from(g) - want).abs() < 0.05,
                    "{fs} Hz, {f} Hz: {g} != {want}"
                );
            }
        }
    }
}

#[test]
fn processor_matches_the_formula_at_three_rates() {
    let freqs = [
        20.0, 37.0, 60.0, 105.0, 180.0, 400.0, 1000.0, 1200.0, 2500.0, 3200.0, 5000.0, 8800.0,
        12_000.0, 16_000.0, 19_500.0,
    ];
    let mut profiles = vec![mixed_profile()];
    profiles.extend(SAMPLES.map(|s| parse_parametric_eq(s.1).unwrap()));
    for p in &profiles {
        for fs in RATES {
            let (l, r) = impulse_response(p, fs);
            for f in freqs {
                let want = formula_db(p, fs, f);
                for ir in [&l, &r] {
                    let got = dft_db(ir, fs, f);
                    assert!(
                        (got - want).abs() < 0.05,
                        "{fs} Hz, {f} Hz: {got} != {want}"
                    );
                }
            }
        }
    }
}

#[test]
fn adds_no_delay_and_channels_stay_apart() {
    for fs in RATES {
        let mut eq = EqProcessor::new(fs);
        let mut l: Vec<f32> = (0..1000).map(|i| (i as f32 * 0.1).cos() * 0.3).collect();
        let mut r = vec![0.0; 1000];
        let original = l.clone();
        eq.process(&mut l, &mut r);
        for (a, b) in l.iter().zip(&original) {
            assert!((a - b).abs() < 1e-6, "flat profile changed the signal");
        }
        assert!(r.iter().all(|&x| x == 0.0));

        eq.set_profile(&mixed_profile());
        settle(&mut eq, fs);
        let (mut l, mut r) = ([1.0, 0.0, 0.0, 0.0], [0.0; 4]);
        eq.process(&mut l, &mut r);
        assert!(l[0].abs() > 0.1, "first sample is delayed: {l:?}");
        assert!(r.iter().all(|&x| x == 0.0), "crosstalk: {r:?}");
    }
}

#[test]
fn block_size_does_not_change_the_output() {
    let input: Vec<f32> = (0..20_000)
        .map(|i| ((i * 7919 % 2001) as f32 / 1000.0 - 1.0) * 0.2)
        .collect();
    let render = |block: usize| {
        let mut eq = EqProcessor::new(48_000.0);
        eq.set_profile(&mixed_profile());
        let (mut l, mut r) = (input.clone(), input.clone());
        run(&mut eq, &mut l, &mut r, block);
        l
    };
    let whole = render(20_000);
    for block in [1, 7, 64, 959, 961] {
        for (i, (a, b)) in render(block).iter().zip(&whole).enumerate() {
            assert!((a - b).abs() < 1e-5, "block {block}, sample {i}: {a} {b}");
        }
    }
    let mut eq = EqProcessor::new(48_000.0);
    eq.process(&mut [], &mut []);
}

// ---------- switching ----------

/// A sample index, and what to do there.
type Change = (usize, Box<dyn Fn(&mut EqProcessor)>);

/// Runs a 100 Hz sine, applies each change at its sample index, returns the left output.
fn sine_with_changes(fs: f32, start: &EqProfile, changes: &[Change], len: usize) -> Vec<f32> {
    let mut eq = EqProcessor::new(fs);
    eq.set_profile(start);
    settle(&mut eq, fs);
    let mut l: Vec<f32> = (0..len)
        .map(|i| (2.0 * PI * 100.0 * i as f64 / f64::from(fs)).sin() as f32 * 0.25)
        .collect();
    let mut r = l.clone();
    let mut at = 0;
    for (when, change) in changes {
        run(&mut eq, &mut l[at..*when], &mut r[at..*when], 64);
        change(&mut eq);
        at = *when;
    }
    run(&mut eq, &mut l[at..], &mut r[at..], 64);
    assert_eq!(l, r);
    l
}

fn assert_smooth(out: &[f32], fs: f32, peak: f32, from: usize, what: &str) {
    let step = peak * 2.0 * std::f32::consts::PI * 100.0 / fs;
    for i in from..out.len() - 1 {
        let d1 = (out[i + 1] - out[i]).abs();
        assert!(
            d1 < 1.5 * step,
            "{what} at {fs} Hz: step {d1} at sample {i}"
        );
        let d2 = (out[i + 1] - 2.0 * out[i] + out[i - 1]).abs();
        assert!(d2 < 0.002, "{what} at {fs} Hz: corner {d2} at sample {i}");
    }
}

fn boost() -> EqProfile {
    profile(0.0, &[band(FilterKind::Peak, 100.0, 1.0, 6.0)])
}
fn cut() -> EqProfile {
    profile(-3.0, &[band(FilterKind::Peak, 100.0, 1.0, -6.0)])
}

/// Sample index at a peak of the 100 Hz sine, about one second in.
fn at_peak(fs: f32) -> usize {
    (fs * 1.0025).round() as usize
}

#[test]
fn profile_change_does_not_click() {
    for fs in RATES {
        let when = at_peak(fs);
        let len = when + fs as usize;
        for (from, to) in [
            (boost(), cut()),
            (cut(), boost()),
            (boost(), EqProfile::default()),
            (EqProfile::default(), boost()),
        ] {
            let target = to.clone();
            let out = sine_with_changes(
                fs,
                &from,
                &[(when, Box::new(move |e| e.set_profile(&target)))],
                len,
            );
            assert_smooth(&out, fs, 0.5, when - 100, "profile change");
            // The new profile is in force afterwards.
            let steady = sine_with_changes(fs, &to, &[], len);
            for i in len - 1000..len {
                assert!((out[i] - steady[i]).abs() < 1e-3, "new profile not reached");
            }
        }
    }
}

#[test]
fn on_off_does_not_click_and_off_is_dry() {
    for fs in RATES {
        let off = at_peak(fs);
        let on = off + (fs as usize);
        let len = on + fs as usize;
        let out = sine_with_changes(
            fs,
            &boost(),
            &[
                (off, Box::new(|e| e.set_enabled(false))),
                (on, Box::new(|e| e.set_enabled(true))),
            ],
            len,
        );
        assert_smooth(&out, fs, 0.5, off - 100, "on/off");
        let dry = |i: usize| (2.0 * PI * 100.0 * i as f64 / f64::from(fs)).sin() as f32 * 0.25;
        let settled = off + (fs * 0.05) as usize;
        for (i, got) in out.iter().enumerate().take(on).skip(settled) {
            assert!((got - dry(i)).abs() < 1e-6, "off is not dry at {i}");
        }
        let steady = sine_with_changes(fs, &boost(), &[], len);
        for i in len - 1000..len {
            assert!((out[i] - steady[i]).abs() < 1e-3, "did not come back on");
        }
    }
}

#[test]
fn changes_during_a_fade_do_not_click_and_the_last_one_wins() {
    let fs = 48_000.0;
    let start = at_peak(fs);
    let mut changes: Vec<Change> = Vec::new();
    for k in 0..12 {
        let p = if k % 2 == 0 { cut() } else { boost() };
        changes.push((start + k * 240, Box::new(move |e| e.set_profile(&p))));
    }
    changes.push((start + 12 * 240, Box::new(|e| e.set_enabled(false))));
    changes.push((start + 12 * 240 + 100, Box::new(|e| e.set_enabled(true))));
    changes.push((start + 12 * 240 + 200, Box::new(|e| e.set_profile(&cut()))));
    let len = start + 48_000;
    let out = sine_with_changes(fs, &boost(), &changes, len);
    assert_smooth(&out, fs, 0.5, start - 100, "rapid changes");
    let steady = sine_with_changes(fs, &cut(), &[], len);
    for i in len - 1000..len {
        assert!((out[i] - steady[i]).abs() < 1e-3, "last change lost");
    }
}

#[test]
fn fade_takes_about_20_ms() {
    for fs in RATES {
        let ms = |t: f32| (fs * t / 1000.0) as usize;
        let mut eq = EqProcessor::new(fs);
        let (mut l, mut r) = (vec![0.5; ms(100.0)], vec![0.5; ms(100.0)]);
        eq.process(&mut l, &mut r);
        eq.set_profile(&profile(-12.0, &[]));
        let (mut l, mut r) = (vec![0.5; ms(100.0)], vec![0.5; ms(100.0)]);
        eq.process(&mut l, &mut r);
        let end = 0.5 * 10f32.powf(-12.0 / 20.0);
        assert!(l[ms(2.0)] > 0.38, "too fast at {fs}: {}", l[ms(2.0)]);
        assert!(
            (l[ms(10.0)] - end).abs() > 0.01,
            "over before 10 ms at {fs}"
        );
        assert!(
            (l[ms(35.0)] - end).abs() < 1e-3,
            "still fading at 35 ms at {fs}"
        );
    }
}

#[test]
fn process_and_changes_do_not_allocate() {
    let a = mixed_profile();
    let b = parse_parametric_eq(SAMPLES[1].1).unwrap();
    let empty = EqProfile::default();
    let mut eq = EqProcessor::new(48_000.0);
    let mut l = vec![0.1f32; 8192];
    let mut r = vec![-0.1f32; 8192];
    COUNT.with(|c| c.set(0));
    ARMED.with(|x| x.set(true));
    for i in 0..60 {
        match i % 6 {
            0 => eq.set_profile(&a),
            1 => eq.set_profile(&b),
            2 => eq.set_enabled(false),
            3 => eq.set_enabled(true),
            4 => eq.set_profile(&empty),
            _ => {}
        }
        for n in [0, 1, 17, 512, 8192] {
            eq.process(&mut l[..n], &mut r[..n]);
        }
    }
    ARMED.with(|x| x.set(false));
    assert_eq!(
        COUNT.with(Cell::get),
        0,
        "allocated or freed on the audio path"
    );
}

#[test]
fn processor_is_send_and_survives_hostile_profiles() {
    fn send<T: Send>() {}
    send::<EqProcessor>();
    const { assert!(MAX_BANDS >= 10) };
    let bad = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0, 1e30];
    for fs in RATES {
        for v in bad {
            for p in [
                profile(v, &[]),
                profile(0.0, &[band(FilterKind::Peak, v, 1.0, 3.0)]),
                profile(0.0, &[band(FilterKind::LowShelf, 100.0, v, 3.0)]),
                profile(0.0, &[band(FilterKind::HighShelf, 100.0, 1.0, v)]),
                profile(0.0, &vec![band(FilterKind::Peak, 100.0, 1.0, 1.0); 1000]),
            ] {
                let mut eq = EqProcessor::new(fs);
                eq.set_profile(&p);
                let (mut l, mut r) = (vec![0.1; 4096], vec![0.1; 4096]);
                eq.process(&mut l, &mut r);
                assert!(
                    l.iter().chain(&r).all(|x| x.is_finite() && x.abs() < 100.0),
                    "unsafe output for {v} at {fs}"
                );
            }
        }
    }
}

#[test]
fn response_matches_the_reference_from_the_fixture_script() {
    for ((name, peq, _), reference) in SAMPLES.into_iter().zip(RESPONSES) {
        let p = parse_parametric_eq(peq).unwrap();
        let want = parse_csv_column(reference, "response").unwrap().points;
        assert_eq!(want.len(), 695, "{name}");
        let freqs: Vec<f32> = want.iter().map(|w| w.0).collect();
        let got = response_db(&p, 48_000.0, &freqs);
        assert_eq!(got.len(), want.len(), "{name}");
        for (got, (f, want)) in got.into_iter().zip(want) {
            assert!(
                (got - want).abs() < 0.02,
                "{name} at {f} Hz: {got} != {want}"
            );
        }
    }
}

// ---------- loudness ----------

/// K-weighted pink-noise loudness change at 48 kHz, from the coefficients in ITU-R BS.1770.
fn own_loudness_db(p: &EqProfile) -> f64 {
    let fs = 48_000.0;
    let stages: [([f64; 3], [f64; 3]); 2] = [
        (
            [1.53512485958697, -2.69169618940638, 1.19839281085285],
            [1.0, -1.69065929318241, 0.73248077421585],
        ),
        ([1.0, -2.0, 1.0], [1.0, -1.99004745483398, 0.99007225036621]),
    ];
    let (mut on, mut off) = (0.0, 0.0);
    // Log-spaced points give every octave the same weight: pink noise.
    for f in log_freqs(20.0, 20_000.0, 2000) {
        let w = 2.0 * PI * f64::from(f) / fs;
        let power = |k: &[f64; 3]| {
            let re = k[0] + k[1] * w.cos() + k[2] * (2.0 * w).cos();
            let im = k[1] * w.sin() + k[2] * (2.0 * w).sin();
            re * re + im * im
        };
        let k: f64 = stages.iter().map(|(b, a)| power(b) / power(a)).product();
        off += k;
        on += k * 10f64.powf(formula_db(p, 48_000.0, f) / 10.0);
    }
    10.0 * (on / off).log10()
}

#[test]
fn loudness_figure() {
    for fs in RATES {
        assert!(loudness_db(&EqProfile::default(), fs).abs() < 0.01);
        assert!((loudness_db(&profile(-6.0, &[]), fs) + 6.0).abs() < 0.05);
    }
    let mut profiles = vec![mixed_profile()];
    profiles.extend(SAMPLES.map(|s| parse_parametric_eq(s.1).unwrap()));
    for p in &profiles {
        let want = own_loudness_db(p);
        let got = f64::from(loudness_db(p, 48_000.0));
        assert!((got - want).abs() < 0.3, "{got} != {want}");
    }
}

// ---------- fit ----------

/// RMS over 100 Hz to 8 kHz of (measurement + EQ - target), overall level ignored.
fn error_db(m: &Curve, t: &TargetCurve, p: Option<&EqProfile>) -> f64 {
    let freqs = log_freqs(100.0, 8000.0, 200);
    let eq: Vec<f64> = freqs
        .iter()
        .map(|&f| p.map_or(0.0, |p| formula_db(p, 48_000.0, f)))
        .collect();
    let d: Vec<f64> = freqs
        .iter()
        .zip(eq)
        .map(|(&f, e)| f64::from(m.value_db(f)) + e - f64::from(t.value_db(f)))
        .collect();
    let mean = d.iter().sum::<f64>() / d.len() as f64;
    (d.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / d.len() as f64).sqrt()
}

/// Largest gain of the bands alone, over three rates.
fn max_boost(p: &EqProfile) -> f32 {
    let bare = profile(0.0, &p.bands);
    RATES
        .iter()
        .flat_map(|&fs| response_db(&bare, fs, &log_freqs(20.0, 20_000.0, 1000)))
        .fold(f32::MIN, f32::max)
}

fn check_limits(p: &EqProfile, bands: usize, limit: f32, what: &str) {
    assert!(p.bands.len() <= bands, "{what}: too many bands");
    assert!(p.preamp_db.is_finite());
    for b in &p.bands {
        assert!(
            b.freq_hz.is_finite() && b.q.is_finite() && b.gain_db.is_finite(),
            "{what}: {b:?}"
        );
        assert!(b.freq_hz > 0.0 && b.q > 0.0, "{what}: {b:?}");
        if b.freq_hz > 8000.0 {
            let q = if b.kind == FilterKind::Peak { 2.0 } else { 1.0 };
            assert!(b.q <= q + 1e-3, "{what}: narrow above 8 kHz: {b:?}");
        }
    }
    let boost = max_boost(p);
    assert!(boost <= limit + 0.25, "{what}: boost {boost} dB");
    assert!(
        p.preamp_db + boost <= 0.25,
        "{what}: clips, preamp {} boost {boost}",
        p.preamp_db
    );
}

#[test]
fn default_boost_limit_is_6_db() {
    assert_eq!(Limits::default().max_boost_db, 6.0);
}

#[test]
fn fits_five_made_up_headphones() {
    let target = test_target();
    for (name, _, csv) in SAMPLES {
        let m = parse_measurement_csv(csv).unwrap();
        let p = fit(&m, &target, 10, &Limits::default());
        let (before, after) = (error_db(&m, &target, None), error_db(&m, &target, Some(&p)));
        assert!(
            after <= 0.9 && after <= 0.75 * before,
            "{name}: {before:.2} dB -> {after:.2} dB"
        );
        check_limits(&p, 10, 6.0, name);
    }
}

#[test]
fn fit_of_a_matching_headphone_is_flat() {
    let t = test_target();
    let p = fit(&t.curve, &t, 10, &Limits::default());
    for g in response_db(
        &profile(0.0, &p.bands),
        48_000.0,
        &log_freqs(20.0, 16_000.0, 100),
    ) {
        assert!(g.abs() < 0.5, "{g} dB of correction where none is needed");
    }
}

#[test]
fn fit_ignores_the_overall_level_of_a_measurement() {
    let m = parse_measurement_csv(SAMPLES[0].2).unwrap();
    let loud = Curve {
        points: m.points.iter().map(|&(f, d)| (f, d + 90.0)).collect(),
    };
    let t = test_target();
    let freqs = log_freqs(30.0, 8000.0, 100);
    let a = fit(&m, &t, 10, &Limits::default());
    let b = fit(&loud, &t, 10, &Limits::default());
    check_limits(&b, 10, 6.0, "90 dB offset");
    let a = response_db(&profile(0.0, &a.bands), 48_000.0, &freqs);
    let b = response_db(&profile(0.0, &b.bands), 48_000.0, &freqs);
    for ((f, a), b) in freqs.iter().zip(a).zip(b) {
        assert!((a - b).abs() < 0.5, "{f} Hz: {a} vs {b}");
    }
}

fn curve_of(f: impl Fn(f32) -> f32) -> Curve {
    Curve {
        points: log_freqs(20.0, 20_000.0, 600)
            .into_iter()
            .map(|x| (x, f(x)))
            .collect(),
    }
}

#[test]
fn boost_stays_limited_on_impossible_headphones() {
    let shapes = [
        ("no bass", curve_of(|f| if f < 200.0 { -30.0 } else { 0.0 })),
        (
            "deep hole",
            curve_of(|f| {
                if (900.0..1500.0).contains(&f) {
                    -25.0
                } else {
                    0.0
                }
            }),
        ),
        (
            "rolled off",
            curve_of(|f| if f > 4000.0 { -30.0 } else { 0.0 }),
        ),
        (
            "huge peak",
            curve_of(|f| {
                if (2000.0..3000.0).contains(&f) {
                    30.0
                } else {
                    0.0
                }
            }),
        ),
        ("sawtooth", curve_of(|f| (f.ln() * 9.0).sin() * 15.0)),
    ];
    for (name, m) in &shapes {
        for bands in [1, 5, 10] {
            check_limits(
                &fit(m, &flat_target(), bands, &Limits::default()),
                bands,
                6.0,
                name,
            );
        }
        let limits = Limits { max_boost_db: 3.0 };
        check_limits(&fit(m, &flat_target(), 10, &limits), 10, 3.0, name);
    }
}

#[test]
fn no_narrow_correction_above_8_khz() {
    let notch = |f: f32, at: f32| -12.0 * (-((f / at).log2() / 0.05).powi(2)).exp();
    let m = curve_of(|f| notch(f, 9000.0) - notch(f, 11_000.0) + notch(f, 14_000.0));
    let p = fit(&m, &flat_target(), 10, &Limits::default());
    check_limits(&p, 10, 6.0, "treble spikes");
    // A spike this narrow is left mostly alone.
    let g = response_db(
        &profile(0.0, &p.bands),
        48_000.0,
        &[9000.0, 11_000.0, 14_000.0],
    );
    assert!(g.iter().all(|g| g.abs() < 6.0), "{g:?}");
}

#[test]
fn fit_never_panics_on_bad_input() {
    let t = flat_target();
    let curves = [
        vec![],
        vec![(1000.0, 3.0)],
        vec![(f32::NAN, 1.0), (100.0, f32::NAN)],
        vec![(100.0, f32::INFINITY), (200.0, f32::NEG_INFINITY)],
        vec![(1000.0, 1.0), (100.0, 2.0), (100.0, 3.0)],
        vec![(-5.0, 1.0), (0.0, 2.0), (1e30, 1e30)],
    ];
    for points in curves {
        let m = Curve { points };
        for bands in [0, 1, 10, 1000] {
            let p = fit(&m, &t, bands, &Limits::default());
            check_limits(&p, bands.min(MAX_BANDS), 6.0, "bad input");
        }
    }
}

// ---------- targets and rigs ----------

#[test]
fn imported_target_with_shelf_and_tilt() {
    let mut t = flat_target();
    assert_eq!((t.bass_shelf_db, t.tilt_db_per_octave), (0.0, 0.0));
    assert!(t.value_db(30.0).abs() < 1e-4);

    t.bass_shelf_db = 6.0;
    assert!((t.value_db(20.0) - t.value_db(3000.0) - 6.0).abs() < 0.5);
    assert!((t.value_db(1500.0) - t.value_db(8000.0)).abs() < 0.3);

    t.bass_shelf_db = 0.0;
    t.tilt_db_per_octave = -1.0;
    for f in [100.0, 1000.0, 4000.0] {
        assert!((t.value_db(2.0 * f) - t.value_db(f) + 1.0).abs() < 1e-3);
    }
}

#[test]
fn shelf_and_tilt_change_the_fit() {
    let m = parse_measurement_csv(SAMPLES[0].2).unwrap();
    let mut t = test_target();
    let plain = fit(&m, &t, 10, &Limits::default());
    t.bass_shelf_db = 4.0;
    t.tilt_db_per_octave = -0.5;
    let shaped = fit(&m, &t, 10, &Limits::default());
    check_limits(&shaped, 10, 6.0, "shaped target");
    assert!(error_db(&m, &t, Some(&shaped)) < 0.9);
    let g = |p: &EqProfile, f| formula_db(p, 48_000.0, f) - formula_db(p, 48_000.0, 1000.0);
    assert!(g(&shaped, 150.0) > g(&plain, 150.0) + 1.0);
}

#[test]
fn rig_mismatch_is_reported() {
    let t = test_target();
    assert_eq!(t.mismatch(Rig::Gras45, Form::OverEar), None);
    for (rig, form) in [
        (Rig::Bk5128, Form::OverEar),
        (Rig::HmsII3, Form::OverEar),
        (Rig::Gras43ag7, Form::OverEar),
        (Rig::Iec711, Form::InEar),
        (Rig::Gras45, Form::InEar),
        (Rig::Gras45, Form::Earbud),
        (Rig::Unknown, Form::OverEar),
    ] {
        let warning = t.mismatch(rig, form);
        assert!(
            warning.is_some_and(|w| !w.trim().is_empty()),
            "no warning for {rig:?} {form:?}"
        );
    }
}

#[test]
fn bundled_targets_carry_credit_and_licence() {
    let licences =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../LICENSES.md"))
            .expect("LICENSES.md");
    assert!(licences.contains("AutoEq"), "AutoEq is not credited");
    assert!(
        licences.contains("Jaakko Pasanen"),
        "AutoEq licence not quoted"
    );
    let mut names = std::collections::HashSet::new();
    for t in TargetCurve::bundled() {
        assert!(names.insert(t.name.clone()), "duplicate {}", t.name);
        assert!(!t.credit.trim().is_empty(), "{}: no credit", t.name);
        assert!(!t.licence.trim().is_empty(), "{}: no licence", t.name);
        assert!(licences.contains(&t.name), "{} not in LICENSES.md", t.name);
        assert!(t.rig != Rig::Unknown, "{}: rig unknown", t.name);
        assert!(t.curve.points.len() >= 2, "{}", t.name);
        assert!(
            t.curve.points.windows(2).all(|w| w[0].0 < w[1].0),
            "{}",
            t.name
        );
        assert_eq!(t.mismatch(t.rig, t.form), None, "{}", t.name);
    }
}
