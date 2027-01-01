//! Open Headstage as a system-wide sound output across Linux (PipeWire), macOS (CoreAudio), and
//! Windows (WASAPI): studio rooms, custom speaker transient responses, SADIE II ear profiles, and
//! headphone correction.

mod board;
mod control;
mod cpu;
mod desk;
mod door;
mod dsp;
#[cfg(target_os = "linux")]
mod engine;
#[cfg(not(target_os = "linux"))]
#[path = "engine_cpal.rs"]
mod engine;
mod handle;
mod mailbox;
mod players;
mod room;
mod rules;
mod settings;
mod ui;
mod worker;

use settings::{ChainSettings, Settings};
#[cfg(unix)]
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "\
Usage: headstage-live [options]

  --room <preset.wav>   start in this room, this time only (default: the room of last
                        time; without a window, none: the original sound)
  --rooms-dir <dir>     folder the window lists presets from
  --output <node.name>  output to play on, this time only (default: the one chosen in
                        the window, otherwise the system's default output)
  --input <device.name> capture / loopback input (macOS CoreAudio / Windows WASAPI)
  --background          start with sound but no window; start the program again to open the
                        window, close it to go on without, use its Quit button to stop
  --no-window           no window; read commands on stdin, answer in JSON
  --list-outputs        list the outputs and exit
  --help                show this text and exit
";

#[derive(Debug, Default, PartialEq)]
struct Options {
    room: Option<PathBuf>,
    rooms_dir: Option<PathBuf>,
    output: Option<String>,
    input: Option<String>,
    no_window: bool,
    background: bool,
    list_outputs: bool,
    help: bool,
}

impl Options {
    fn parse(args: impl Iterator<Item = OsString>) -> Result<Self, String> {
        let mut options = Self::default();
        let mut args = args;
        while let Some(arg) = args.next() {
            let arg = arg.to_string_lossy().into_owned();
            let (name, inline) = match arg.split_once('=') {
                Some((name, value)) if name.starts_with("--") => {
                    (name.to_owned(), Some(OsString::from(value)))
                }
                _ => (arg, None),
            };
            let takes_value = matches!(&*name, "--room" | "--rooms-dir" | "--output" | "--input");
            if !takes_value && inline.is_some() {
                return Err(format!("{name} takes no value"));
            }
            let mut value = || {
                inline
                    .clone()
                    .or_else(|| args.next())
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| format!("{name} needs a value"))
            };
            match &*name {
                "--room" => options.room = Some(value()?.into()),
                "--rooms-dir" => options.rooms_dir = Some(value()?.into()),
                "--output" => options.output = Some(value()?.to_string_lossy().into_owned()),
                "--input" => options.input = Some(value()?.to_string_lossy().into_owned()),
                "--no-window" => options.no_window = true,
                "--background" => options.background = true,
                "--list-outputs" => options.list_outputs = true,
                "--help" | "-h" => options.help = true,
                _ => return Err(format!("unknown option: {name}\n\n{USAGE}")),
            }
        }
        if options.no_window && options.background {
            return Err("--no-window and --background do not go together".into());
        }
        Ok(options)
    }
}

fn main() -> ExitCode {
    let result = Options::parse(std::env::args_os().skip(1)).and_then(run);
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("headstage-live: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(options: Options) -> Result<(), String> {
    if options.help {
        print!("{USAGE}");
        return Ok(());
    }
    if options.list_outputs {
        return list_outputs();
    }
    let mut door = None;
    if !options.no_window {
        match door::path().map(|path| door::knock_or_open(&path)) {
            Some(Ok(door::Found::Running)) => {
                println!("Open Headstage is already running. Its window opens.");
                return Ok(());
            }
            Some(Ok(door::Found::Door(new))) => door = Some(new),
            Some(Err(e)) => {
                ui::desktop_message(&e);
                return Err(e);
            }
            None => {}
        }
    }
    let key = door.as_ref().map(door::Door::key);
    let result = play(options, door);
    if let Some(key) = key {
        key.remove();
    }
    result
}

fn watch_signals(handle: handle::Handle) -> Result<(), String> {
    #[cfg(unix)]
    {
        let mut signals = signal_hook::iterator::Signals::new([SIGINT, SIGTERM, SIGHUP])
            .map_err(|e| format!("cannot watch for signals: {e}"))?;
        std::thread::spawn(move || {
            for _ in signals.forever() {
                handle.quit();
            }
        });
        Ok(())
    }
    #[cfg(not(unix))]
    {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        let flag = Arc::new(AtomicBool::new(false));
        let _ = signal_hook::flag::register(signal_hook::consts::SIGINT, flag.clone());
        let _ = signal_hook::flag::register(signal_hook::consts::SIGTERM, flag.clone());
        std::thread::spawn(move || {
            while !handle.shared.closing.load(Relaxed) {
                if flag.load(Relaxed) {
                    handle.quit();
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        });
        Ok(())
    }
}

fn play(options: Options, door: Option<door::Door>) -> Result<(), String> {
    let mut first = None;
    let (start, window) = if options.no_window {
        let start = handle::Start {
            output: options.output,
            input: options.input,
            room: options.room,
            film_room: room::film_room(None),
            bypass: false,
            rules: rules::Rules::default(),
            volume_db: 0.0,
            corrected: true,
            chain: ChainSettings::default(),
        };
        (start, None)
    } else {
        let path = settings::path();
        let had_saved_file = path.as_deref().is_some_and(std::path::Path::is_file);
        let (mut saved, remark) = settings::load(path.as_deref());
        let rooms_dir = options
            .rooms_dir
            .clone()
            .unwrap_or_else(worker::default_rooms_dir);
        if !had_saved_file && saved.room.is_none() {
            saved.room = default_flagship_room(&rooms_dir);
        }
        let named = options.output.is_some();
        let now = starting_with(saved.clone(), options.room, options.output);
        let there = named || now.output.as_deref().is_some_and(is_there);
        let (output, absent) = if there {
            (now.output, None)
        } else {
            (None, now.output)
        };
        let input = options.input.or_else(|| now.chain.input.clone());
        let film_room = room::film_room(now.film_room.as_deref());
        let (loaded, corrected) = std::sync::mpsc::channel();
        first = Some(corrected);
        let window = ui::Start {
            room: now.room.clone(),
            film_room: film_room.clone(),
            dir: rooms_dir,
            path,
            saved,
            remark,
            absent,
            background: options.background,
            door,
            loaded,
        };
        let start = handle::Start {
            output,
            input,
            room: now.room,
            film_room,
            bypass: now.bypass,
            rules: now.rules,
            volume_db: now.volume_db,
            corrected: now.corrected,
            chain: now.chain,
        };
        (start, Some(window))
    };
    let (handle, threads, events) =
        handle::start(start, first).map_err(|e| format!("cannot start a thread: {e}"))?;
    watch_signals(handle.clone())?;
    match window {
        Some(window) => ui::run(handle, threads, events, window),
        None => control::run(&handle, threads, &events),
    }
}

fn default_flagship_room(rooms_dir: &std::path::Path) -> Option<PathBuf> {
    // Picks the #1 priority room from `headstage_rooms::list` (KU100 Listening Room at priority 5
    // when present, otherwise CR7-Tight at priority 10).
    headstage_rooms::list(rooms_dir)
        .into_iter()
        .next()
        .map(|r| rooms_dir.join(r.file))
}

fn starting_with(saved: Settings, room: Option<PathBuf>, output: Option<String>) -> Settings {
    let room = room.map(|room| std::path::absolute(&room).unwrap_or(room));
    Settings {
        room: room.or(saved.room),
        output: output.or(saved.output),
        ..saved
    }
}

fn is_there(output: &str) -> bool {
    engine::list_outputs().is_ok_and(|(all, _)| all.iter().any(|o| o.name == output))
}

fn list_outputs() -> Result<(), String> {
    use std::io::Write;
    let (outputs, default) = engine::list_outputs()?;
    let mut out = std::io::stdout().lock();
    for o in outputs {
        let mark = if default.as_ref() == Some(&o.name) {
            " (default)"
        } else {
            ""
        };
        let _ = writeln!(out, "{}\t{}{mark}", o.name, o.description);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Options, String> {
        Options::parse(args.iter().map(OsString::from))
    }

    #[test]
    fn options_are_read() {
        let o = parse(&["--room", "a b.wav", "--output=x", "--input=BlackHole 2ch", "--no-window"]).unwrap();
        assert_eq!(o.room, Some("a b.wav".into()));
        assert_eq!(o.output.as_deref(), Some("x"));
        assert_eq!(o.input.as_deref(), Some("BlackHole 2ch"));
        assert!(o.no_window && !o.list_outputs);
        assert!(parse(&["--background"]).unwrap().background);
        assert_eq!(parse(&[]).unwrap(), Options::default());
    }

    #[test]
    fn the_command_line_wins_over_what_is_saved() {
        let saved = Settings {
            room: Some("/rooms/a.wav".into()),
            output: Some("speakers".into()),
            bypass: true,
            volume_db: -20.0,
            ..Settings::default()
        };
        assert_eq!(starting_with(saved.clone(), None, None), saved);
        let expected = Settings {
            room: Some(std::env::current_dir().unwrap().join("b.wav")),
            output: Some("headphones".into()),
            ..saved.clone()
        };
        let start = starting_with(saved, Some("b.wav".into()), Some("headphones".into()));
        assert_eq!(start, expected);
    }

    #[test]
    fn wrong_options_are_refused() {
        for bad in [
            &["--room"][..],
            &["--output", ""],
            &["--loud"],
            &["x"],
            &["--no-window=1"],
            &["--no-window", "--background"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }
}
