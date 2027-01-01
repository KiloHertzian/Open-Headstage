//! Times the engine per mode and checks it against a slow direct convolution,
//! with no sound. `bench <folder of room files>`

use headstage_android::mixer::{Mixer, Shared};
use headstage_android::room;
use headstage_core::{Irs, Renderer};
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;

/// Frames per simulated callback.
const BLOCK: usize = 192;
const SECONDS: usize = 20;

fn noise(n: usize, seed: u32) -> Vec<f32> {
    let mut x = seed;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x as f32 / u32::MAX as f32 - 0.5) * 0.5
        })
        .collect()
}

/// Error of the engine against direct convolution in f64, in dB.
fn check(irs: &Irs) -> Result<f64, String> {
    let n = irs.ll.len() + 40_000;
    let input = [noise(n, 1), noise(n, 2)];
    let mut got = [vec![0.0; n], vec![0.0; n]];
    let mut renderer = Renderer::new(room::prepare(irs)?, 1);
    let [l, r] = &mut got;
    let mut at = 0;
    for size in [1, 96, 192, 481].into_iter().cycle() {
        let end = n.min(at + size);
        renderer.process(
            &input[0][at..end],
            &input[1][at..end],
            &mut l[at..end],
            &mut r[at..end],
        );
        at = end;
        if at == n {
            break;
        }
    }
    let (mut error, mut level) = (0.0f64, 0.0f64);
    for (ear, paths) in [[&irs.ll, &irs.rl], [&irs.lr, &irs.rr]].iter().enumerate() {
        // Every 7th sample: all of the engine's levels, in a seventh of the time.
        for i in (0..n).step_by(7) {
            let mut want = 0.0f64;
            for (h, x) in paths.iter().zip(&input) {
                let taps = h.len().min(i + 1);
                for (k, &tap) in h[..taps].iter().enumerate() {
                    want += f64::from(tap) * f64::from(x[i - k]);
                }
            }
            error += (f64::from(got[ear][i]) - want).powi(2);
            level += want * want;
        }
    }
    Ok(10.0 * (error / level).log10())
}

/// Percent of one core: in the engine, and in the whole callback work.
fn time(irs: &Irs, bypass: bool) -> Result<(f64, f64), String> {
    let shared = Shared::default();
    shared.playing.store(true, Relaxed);
    shared.bypass.store(bypass, Relaxed);
    let mut mixer = Mixer::new(room::prepare(irs)?, &shared);
    let input = [noise(BLOCK, 3), noise(BLOCK, 4)];
    let mut out = [0.0; 2 * BLOCK];
    let start = std::time::Instant::now();
    for _ in 0..SECONDS * 48_000 / BLOCK {
        for (&l, &r) in input[0].iter().zip(&input[1]) {
            let _ = shared.queue.push([l, r]);
        }
        mixer.render(&shared, &mut out);
        std::hint::black_box(&out);
    }
    let all = start.elapsed().as_secs_f64();
    let engine = shared.stats.engine_ns.load(Relaxed) as f64 * 1e-9;
    let audio = SECONDS as f64 / 100.0;
    Ok((engine / audio, all / audio))
}

fn main() -> Result<(), String> {
    let folder: PathBuf = std::env::args()
        .nth(1)
        .ok_or("usage: bench <folder of room files>")?
        .into();
    let mut files: Vec<PathBuf> = std::fs::read_dir(&folder)
        .map_err(|e| e.to_string())?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "wav"))
        .collect();
    files.sort_by_key(|p| p.file_stem().map(|s| s.to_owned()));
    let mut modes = vec![("No room".to_string(), room::unity(), false)];
    for file in &files {
        let name = file.file_stem().unwrap_or_default().to_string_lossy();
        modes.push((name.into_owned(), room::load(Some(file), None)?, false));
    }
    if let Some((name, irs, _)) = modes.get(1) {
        let irs = Irs {
            ll: irs.ll.clone(),
            lr: irs.lr.clone(),
            rl: irs.rl.clone(),
            rr: irs.rr.clone(),
        };
        modes.push((format!("Bypass ({name} loaded)"), irs, true));
    }
    println!("{SECONDS} s of audio per mode, {BLOCK} frames per callback, run as fast as");
    println!("possible: percent of one core at whatever clock speed it reaches now.\n");
    println!(
        "{:<28} {:>7} {:>9} {:>11}",
        "mode", "engine", "callback", "error"
    );
    let mut worst = f64::NEG_INFINITY;
    for (name, irs, bypass) in &modes {
        let (engine, all) = time(irs, *bypass)?;
        let error = check(irs)?;
        worst = worst.max(error);
        println!("{name:<28} {engine:>6.2}% {all:>8.2}% {error:>8.1} dB");
    }
    if worst < -100.0 {
        println!("\nPASS: every mode is within -100 dB of direct convolution.");
        Ok(())
    } else {
        Err(format!("FAIL: worst error {worst:.1} dB"))
    }
}
