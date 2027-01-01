//! Writes a computed room as files that `headstage-rooms` can load: a WAV file with four
//! channels of 32-bit float samples at 48 kHz, and a JSON file with the facts.
//!
//! ```text
//! cargo run --release -p headstage-room --example write_room -- \
//!     --ears ears.wav --out folder/name --name "Computed: my room" --width 4.2 --decay 0.25
//! ```
//!
//! `tools/ears.py` makes the ear file from a SOFA file. What is not given keeps its default.

use headstage_room::{MeasuredEars, RoomSpec, render};
use std::error::Error;
use std::fs;
use std::path::Path;
use std::time::Instant;

const RATE: u32 = 48_000;
const USAGE: &str = "--ears FILE.wav --out PATH_WITHOUT_EXTENSION [--name TEXT] [--notes TEXT] \
[--width M] [--depth M] [--height M] [--ear-height M] [--angle DEG] [--distance M] [--decay S] \
[--damping 0..1] [--liveliness 0..1]";

fn main() -> Result<(), Box<dyn Error>> {
    let mut spec = RoomSpec::default();
    let (mut ears, mut out, mut name, mut notes) = (None, None, None, None);
    let mut arguments = std::env::args().skip(1);
    while let Some(option) = arguments.next() {
        let value = arguments
            .next()
            .ok_or(format!("{option} needs a value. Usage: {USAGE}"))?;
        let field = match option.as_str() {
            "--ears" => {
                ears = Some(value);
                continue;
            }
            "--out" => {
                out = Some(value);
                continue;
            }
            "--name" => {
                name = Some(value);
                continue;
            }
            "--notes" => {
                notes = Some(value);
                continue;
            }
            "--width" => &mut spec.width_m,
            "--depth" => &mut spec.depth_m,
            "--height" => &mut spec.height_m,
            "--ear-height" => &mut spec.ear_height_m,
            "--angle" => &mut spec.speaker_angle_deg,
            "--distance" => &mut spec.speaker_distance_m,
            "--decay" => &mut spec.decay_s,
            "--damping" => &mut spec.damping,
            "--liveliness" => &mut spec.liveliness,
            _ => return Err(format!("unknown option {option}. Usage: {USAGE}").into()),
        };
        *field = value
            .parse()
            .map_err(|_| format!("{option}: {value} is not a number"))?;
    }
    let (Some(ears), Some(out)) = (ears, out) else {
        return Err(format!("Usage: {USAGE}").into());
    };
    let asked = spec;
    let spec = spec.clamp();
    if spec != asked {
        eprintln!("Changed to what fits: {spec:?}");
    }
    let (ears, credit) = read_ears(Path::new(&ears))?;

    let start = Instant::now();
    let room = render(&spec, &ears, RATE)?;
    let took = start.elapsed();

    let mut wav = hound::WavWriter::create(
        format!("{out}.wav"),
        hound::WavSpec {
            channels: 4,
            sample_rate: RATE,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        },
    )?;
    for i in 0..room.ll.len() {
        for path in [&room.ll, &room.lr, &room.rl, &room.rr] {
            wav.write_sample(path[i])?;
        }
    }
    wav.finalize()?;

    // Written as they were typed, not with the digits that f32 adds.
    let number = |value: f32| (f64::from(value) * 1000.0).round() / 1000.0;
    let mut facts = serde_json::json!({
        "name": name.unwrap_or_else(|| "Computed room".to_owned()),
        "width_m": number(spec.width_m),
        "depth_m": number(spec.depth_m),
        "height_m": number(spec.height_m),
        "ear_height_m": number(spec.ear_height_m),
        "speaker_angle_deg": number(spec.speaker_angle_deg),
        "speaker_distance_m": number(spec.speaker_distance_m),
        "approximate": [],
        "notes": format!(
            "{}Computed, not measured. Decay {} s, damping {}, liveliness {}.",
            notes.map(|text: String| text + " ").unwrap_or_default(),
            number(spec.decay_s),
            number(spec.damping),
            number(spec.liveliness)
        ),
    });
    if let Some(credit) = credit {
        facts["credit"] = credit.into();
    }
    fs::write(
        format!("{out}.json"),
        serde_json::to_string_pretty(&facts)? + "\n",
    )?;
    println!(
        "{out}.wav: {:.2} s of sound, computed in {:.0} ms",
        room.ll.len() as f32 / RATE as f32,
        took.as_secs_f64() * 1000.0
    );
    Ok(())
}

/// Reads the two files that `tools/ears.py` writes.
fn read_ears(path: &Path) -> Result<(MeasuredEars, Option<String>), Box<dyn Error>> {
    let facts: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(path.with_extension("json"))?)?;
    let taps = facts["taps"]
        .as_u64()
        .ok_or("the ear file has no \"taps\"")? as usize;
    let directions = facts["directions"]
        .as_array()
        .ok_or("the ear file has no \"directions\"")?
        .iter()
        .map(|pair| Some((pair[0].as_f64()? as f32, pair[1].as_f64()? as f32)))
        .collect::<Option<Vec<_>>>()
        .ok_or("a direction in the ear file is not a pair of numbers")?;
    let mut wav = hound::WavReader::open(path)?;
    if wav.spec().channels != 2 || wav.spec().sample_format != hound::SampleFormat::Float {
        return Err("the ear file needs two channels of float samples".into());
    }
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for (i, sample) in wav.samples::<f32>().enumerate() {
        if i % 2 == 0 { &mut left } else { &mut right }.push(sample?);
    }
    let rate = wav.spec().sample_rate;
    let ears = MeasuredEars::new(rate, taps, &directions, left, right)?;
    Ok((ears, facts["credit"].as_str().map(str::to_owned)))
}
