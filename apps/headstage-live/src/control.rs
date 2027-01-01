//! Running without a window: commands on stdin, answers on stdout, one line each.

use crate::engine::{Event, Output, is_ours};
use crate::handle::{Handle, Threads};
use crate::rules::Rules;
use crate::worker::{Chosen, Kind};
use headstage_core::HEADROOM_DB;
use headstage_dsp::{Ear, RoomSpec, ToneSettings};
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc;

/// Runs until told to quit. Returns the reason if the engine stopped by itself.
///
/// # Errors
///
/// The reason the engine could not start or had to stop.
pub fn run(
    handle: &Handle,
    threads: Threads,
    events: &mpsc::Receiver<Event>,
) -> Result<(), String> {
    let mut result = Ok(());
    while let Ok(event) = events.recv() {
        match event {
            Event::Ready(problem) => {
                let mut line = status(handle);
                line["event"] = "ready".into();
                if let Some(problem) = problem {
                    eprintln!("headstage-live: {problem}");
                    line["error"] = problem.into();
                }
                print(&line);
                let handle = handle.clone();
                // Ends with the program: it may be waiting for input forever.
                std::thread::spawn(move || read_commands(&handle));
            }
            Event::FilmRoom(Ok(())) => {}
            Event::FilmRoom(Err(e)) => {
                eprintln!("headstage-live: {e}; films are heard as a stereo mix");
            }
            Event::Closed(reason) => {
                if let Some(reason) = reason {
                    print(&json!({"event": "error", "error": reason}));
                    result = Err(reason);
                }
                break;
            }
        }
    }
    threads.finish(handle);
    result
}

fn read_commands(handle: &Handle) {
    for line in std::io::stdin().lock().split(b'\n') {
        let Ok(line) = line else { return };
        let line = String::from_utf8_lossy(&line);
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        print(&answer(handle, line));
        if line == "quit" {
            handle.quit();
            return;
        }
    }
}

fn print(line: &Value) {
    // Nobody may be listening; the sound goes on regardless.
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}").and_then(|()| out.flush());
}

fn answer(handle: &Handle, line: &str) -> Value {
    match command(handle, line) {
        Ok(mut answer) => {
            answer["ok"] = true.into();
            answer
        }
        Err(e) => json!({"ok": false, "error": e}),
    }
}

fn command(handle: &Handle, line: &str) -> Result<Value, String> {
    let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let rest = rest.trim();
    match (word, rest) {
        ("room", "") => Err("room needs the path of a preset, or none".into()),
        ("room", path) => {
            let path = (path != "none").then(|| PathBuf::from(path));
            enter(handle, Kind::Music, path)?;
            Ok(json!({"room": room(&handle.chosen)}))
        }
        ("film-room", "") => {
            Err("film-room needs the path or the name of a film room, or none".into())
        }
        ("film-room", name) => {
            // Without a folder in it, it is one of the installed rooms.
            let folder = headstage_rooms::film_folder().filter(|_| !name.contains('/'));
            let path = (name != "none").then(|| folder.unwrap_or_default().join(name));
            enter(handle, Kind::Films, path)?;
            Ok(json!({"film_room": room(&handle.film_room)}))
        }
        ("bypass", "on" | "off") => {
            handle.set_bypass(rest == "on");
            Ok(json!({"bypass": rest == "on"}))
        }
        ("bypass", _) => Err("bypass is on or off".into()),
        ("volume", _) => {
            let db: f64 = rest
                .parse()
                .map_err(|_| "volume needs a number of dB from -60 to 0".to_owned())?;
            handle.set_volume_db(db)?;
            Ok(json!({"volume_db": db}))
        }
        ("only-with", "") => Err("only-with needs the name of an output, or off".into()),
        ("only-with", name) if is_ours(name) => Err(format!("{name} is Open Headstage itself")),
        ("only-with", name) => {
            let only_with = (name != "off").then(|| {
                let known = handle.view().outputs.into_iter().find(|o| o.name == name);
                known.unwrap_or_else(|| Output {
                    name: name.into(),
                    description: name.into(),
                })
            });
            let rules = handle.switch.rules();
            handle.switch.set_rules(Rules { only_with, ..rules });
            Ok(rules_now(handle))
        }
        ("off-for-steam", "on" | "off") => {
            let off_for_steam = rest == "on";
            let rules = handle.switch.rules();
            handle.switch.set_rules(Rules {
                off_for_steam,
                ..rules
            });
            Ok(rules_now(handle))
        }
        ("off-for-steam", _) => Err("off-for-steam is on or off".into()),
        ("transient", "") => Err("transient needs a file path/name in transients/, or none".into()),
        ("transient", name) => {
            let path = (name != "none").then(|| {
                let p = PathBuf::from(name);
                if p.is_absolute() || p.exists() {
                    p
                } else {
                    crate::worker::default_transients_dir().join(name)
                }
            });
            let (tx, rx) = mpsc::channel();
            handle.set_transient(
                path.clone(),
                path.is_some(),
                1.0,
                Some(Box::new(move |r| {
                    let _ = tx.send(r);
                })),
            );
            rx.recv().map_err(|_| "the program is closing".to_owned())??;
            Ok(json!({"transient": path.map(|p| p.to_string_lossy().into_owned())}))
        }
        ("ear", "") => Err("ear needs recorded or an ear id (e.g. H6)".into()),
        ("ear", "recorded" | "none") => {
            handle.set_ear(None);
            Ok(json!({"ear": "recorded"}))
        }
        ("ear", id) => {
            let ear = Ear::from_id(id)
                .ok_or_else(|| format!("unknown ear id {id}; use recorded or SADIE id"))?;
            handle.set_ear(Some(ear));
            Ok(json!({"ear": ear.id()}))
        }
        ("computed", "on" | "off") => {
            let on = rest == "on";
            handle.set_computed(on, RoomSpec::default());
            Ok(json!({"computed": on}))
        }
        ("tone", args) => {
            let mut parts = args.split_whitespace();
            let bass: f32 = parts
                .next()
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| "tone needs <bass_db> <treble_db> [iem]".to_owned())?;
            let treble: f32 = parts
                .next()
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| "tone needs <bass_db> <treble_db> [iem]".to_owned())?;
            let iem = parts.next().is_some_and(|s| s == "iem" || s == "true");
            handle.set_tone(ToneSettings {
                bass_db: bass,
                treble_db: treble,
                in_ear_pinna: iem,
            });
            Ok(json!({"bass_db": bass, "treble_db": treble, "in_ear_pinna": iem}))
        }
        ("head-tracking", "on" | "off" | "center") => {
            if rest == "center" {
                handle.recenter_head();
            } else {
                handle.set_head_tracking(rest == "on")?;
            }
            let (on, live, deg) = handle.head_status();
            Ok(json!({"head_tracking": on, "live": live, "turn_deg": deg}))
        }
        ("input", name) => {
            let input = (!name.is_empty() && name != "auto").then(|| name.to_owned());
            handle.set_input(input.clone());
            Ok(json!({"input": input}))
        }
        ("status", "") => Ok(status(handle)),
        ("quit", "") => Ok(json!({})),
        _ => Err(format!(
            "unknown command: {line}; there is room <path>, film-room <name>, bypass on, \
             bypass off, volume <dB>, only-with <output>, only-with off, off-for-steam on, \
             off-for-steam off, status and quit"
        )),
    }
}

fn rules_now(handle: &Handle) -> Value {
    let rules = handle.switch.rules();
    json!({
        "only_with": rules.only_with.map(|o| o.name),
        "off_for_steam": rules.off_for_steam,
    })
}

fn enter(handle: &Handle, kind: Kind, path: Option<PathBuf>) -> Result<(), String> {
    let answer = handle.set_room(kind, path).recv();
    answer.map_err(|_| "the program is closing".to_owned())?
}

fn room(chosen: &Chosen) -> Option<String> {
    let chosen = chosen.lock().unwrap_or_else(|e| e.into_inner());
    chosen.as_ref().map(|p| p.to_string_lossy().into_owned())
}

fn status(handle: &Handle) -> Value {
    let (shared, films) = (&handle.shared, &handle.films);
    let view = handle.view();
    let reason = handle.switch.reason();
    json!({
        "rate": shared.rate.load(Relaxed),
        "quantum": shared.quantum.load(Relaxed),
        "room": room(&handle.chosen),
        "bypass": !reason.room_on(),
        "room_on": reason.room_on(),
        "reason": reason.word(),
        "volume_db": handle.volume_db(),
        "output": view.current,
        "feedback": view.feedback,
        "late_blocks": shared.late_blocks.load(Relaxed),
        "missed_blocks": shared.missed_blocks.load(Relaxed),
        "limited": shared.limited.load(Relaxed),
        "headroom_db": -HEADROOM_DB,
        "delay_samples": shared.delay.load(Relaxed),
        "films": {
            "rate": films.rate.load(Relaxed),
            "quantum": films.quantum.load(Relaxed),
            "room": room(&handle.film_room),
            "player": view.playing.as_ref().map(|p| &p.name),
            "channels": view.playing.as_ref().and_then(|p| p.channels),
            // Front left and right, centre, side left and right, back left and right, bass:
            // the highest sample since the last status.
            "peaks": films.take_heard(),
            "late_blocks": films.late_blocks.load(Relaxed),
            "missed_blocks": films.missed_blocks.load(Relaxed),
            "limited": films.limited.load(Relaxed),
            "delay_samples": films.delay.load(Relaxed),
        },
    })
}
