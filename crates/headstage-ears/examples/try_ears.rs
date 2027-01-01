//! Writes a room file once for every pair of ears, to compare them, and prints what changed.
//!
//! ```text
//! cargo run --release -p headstage-ears --example try_ears -- ROOM.wav OUTPUT-FOLDER [ANGLE]
//! ```
//!
//! The room is one of those this project knows, with two or seven speakers. ANGLE is that of its
//! speaker pair, 30 degrees unless given. The files keep the level that comes out, so match the
//! loudness before judging the sound.

use headstage_ears::{Difference, Ear, FILM_ANGLES, Head, apply, difference};
use std::path::{Path, PathBuf};

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let result = match arguments.as_slice() {
        [room, folder] => run(room.as_ref(), folder.as_ref(), "30"),
        [room, folder, angle] => run(room.as_ref(), folder.as_ref(), angle),
        _ => Err("give a room file, a folder for the results and, if you like, an angle".into()),
    };
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

fn run(room: &Path, folder: &Path, angle: &str) -> Result<(), Box<dyn std::error::Error>> {
    let name = (room.file_stem().and_then(|name| name.to_str())).ok_or("the room has no name")?;
    let head = Head::of_room(name).ok_or("the dummy head of this room is not known")?;
    let mut file = hound::WavReader::open(room)?;
    let spec = file.spec();
    if spec.sample_format != hound::SampleFormat::Float {
        return Err("the room file has to hold 32-bit floating point samples".into());
    }
    let angle: f32 = angle.parse()?;
    let angles = match spec.channels {
        4 => vec![angle, -angle],
        14 => FILM_ANGLES.to_vec(),
        other => return Err(format!("a room has 4 or 14 channels, not {other}").into()),
    };
    let samples: Vec<f32> = file.samples().collect::<Result<_, _>>()?;
    let channel = |c: usize| -> Vec<f32> {
        (samples
            .iter()
            .skip(c)
            .step_by(spec.channels.into())
            .copied())
        .collect()
    };
    let recorded: Vec<[Vec<f32>; 2]> = (0..angles.len())
        .map(|speaker| [channel(2 * speaker), channel(2 * speaker + 1)])
        .collect();

    std::fs::create_dir_all(folder)?;
    let choices = std::iter::once(None).chain(Ear::all().map(Some));
    println!("{name}, {head:?}. Change in dB over a third of an octave, and in microseconds.");
    println!("ears speaker ear    500   1k   2k   3k   4k   5k   6k   8k  10k  12k  time");
    for ear in choices {
        let mut paths = recorded.clone();
        apply(&mut paths, &angles, spec.sample_rate.into(), head, ear)?;
        let id = ear.map_or("Recorded", Ear::id);
        write(&folder.join(format!("{name}-{id}.wav")), spec, &paths)?;
        for &angle in ear.iter().flat_map(|_| &angles) {
            let change = difference(head, ear.ok_or("no ears")?, angle)?;
            for (side, db) in ["left ", "right"].iter().zip(&change.db) {
                let at = |hz: f32| {
                    let near = |a: &(f32, &f32)| (a.0 / hz).ln().abs();
                    (Difference::hz()
                        .zip(db)
                        .min_by(|a, b| near(a).total_cmp(&near(b))))
                    .map_or(0.0, |(_, db)| *db)
                };
                let row: String = [500., 1e3, 2e3, 3e3, 4e3, 5e3, 6e3, 8e3, 1e4, 1.2e4]
                    .iter()
                    .map(|&hz| format!("{:5.1}", at(hz)))
                    .collect();
                println!("{id:4} {angle:7} {side} {row} {:5.0}", change.right_later);
            }
        }
    }
    Ok(())
}

fn write(path: &PathBuf, spec: hound::WavSpec, paths: &[[Vec<f32>; 2]]) -> hound::Result<()> {
    let mut file = hound::WavWriter::create(path, spec)?;
    for i in 0..paths[0][0].len() {
        for channel in paths.iter().flatten() {
            file.write_sample(channel[i])?;
        }
    }
    file.finalize()
}
