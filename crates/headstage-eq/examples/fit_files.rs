//! Compares this crate's fit with AutoEq's own, for result files on disk:
//! `cargo run --release --example fit_files -- <name>.csv <name>_ParametricEQ.txt ...`

use headstage_eq::*;
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let files: Vec<String> = std::env::args().skip(1).collect();
    let hz: Vec<f32> = (0..=479)
        .map(|i| 20.0 * 1000f32.powf(i as f32 / 479.0))
        .collect();
    let rms = |v: &[f32], from: f32, to: f32| {
        let at = |r: std::ops::RangeInclusive<f32>| {
            let picked = v.iter().zip(&hz).filter(move |(_, hz)| r.contains(hz));
            picked.map(|(v, _)| *v).collect::<Vec<_>>()
        };
        let middle = at(100.0..=10_000.0);
        let mean = middle.iter().sum::<f32>() / middle.len() as f32;
        let v = at(from..=to);
        (v.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / v.len() as f32).sqrt()
    };
    println!("rms error to target, dB: before / AutoEq / this crate (20-10k), same for 20-20k,");
    println!("rms difference between the two corrections (20-10k), preamps, time");
    let mut sums = [0f32; 7];
    for pair in files.chunks(2) {
        let csv = std::fs::read_to_string(&pair[0])?;
        let measurement = parse_measurement_csv(&csv)?;
        let mut target = TargetCurve::from_csv("AutoEq", Rig::Gras45, Form::OverEar, &csv)?;
        target.curve = parse_csv_column(&csv, "target")?;
        let theirs = parse_parametric_eq(&std::fs::read_to_string(&pair[1])?)?;
        let start = Instant::now();
        let ours = fit(
            &measurement,
            &target,
            theirs.bands.len(),
            &Limits::default(),
        );
        let time = start.elapsed();
        let left = |profile: &EqProfile| -> Vec<f32> {
            let gains = response_db(profile, 48_000.0, &hz);
            (hz.iter().zip(gains))
                .map(|(&hz, gain)| measurement.value_db(hz) + gain - target.value_db(hz))
                .collect()
        };
        let (none, a, b) = (left(&EqProfile::default()), left(&theirs), left(&ours));
        let apart: Vec<f32> = a.iter().zip(&b).map(|(a, b)| a - b).collect();
        let row = [
            rms(&none, 20.0, 10_000.0),
            rms(&a, 20.0, 10_000.0),
            rms(&b, 20.0, 10_000.0),
            rms(&none, 20.0, 20_000.0),
            rms(&a, 20.0, 20_000.0),
            rms(&b, 20.0, 20_000.0),
            rms(&apart, 20.0, 10_000.0),
        ];
        let name = pair[0].rsplit('/').next().unwrap_or("");
        println!(
            "{name:32.32} {:5.2} {:5.2} {:5.2} | {:5.2} {:5.2} {:5.2} | {:5.2} | {:5.1} {:5.1} | {time:.0?}",
            row[0],
            row[1],
            row[2],
            row[3],
            row[4],
            row[5],
            row[6],
            theirs.preamp_db,
            ours.preamp_db
        );
        for (sum, value) in sums.iter_mut().zip(row) {
            *sum += value / (files.len() / 2) as f32;
        }
    }
    println!("{:32} {sums:.2?}", "mean");
    Ok(())
}
