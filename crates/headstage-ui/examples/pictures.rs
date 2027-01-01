//! Draws the real window without a screen and saves pictures of it.
//!
//! `cargo run --release -p headstage-ui --example pictures -- some/folder`
//!
//! Everything the window shows here is made up: the ear file, the headphones, the levels and the
//! responses. The names say so, and every file name ends in `example-data`.

#[path = "support/mod.rs"]
mod support;

use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, ViewportId};
use headstage_ui::*;
use std::path::PathBuf;
use std::sync::Arc;
use support::Offscreen;

const CREDIT: &str = "WDR Control Room 1 & Control Room 7 impulse responses captured by Philipp \
    Stade, Benjamin Bernschütz, and Maximilian Rühl (TH Köln — Institute of Communication \
    Systems, in cooperation with Westdeutscher Rundfunk Köln, 2012; Zenodo 3930833, CC BY 4.0).";

/// A direct sound, a few reflections and a fading tail of noise. Not a measurement.
fn made_up_response(seconds: f32, loud_room: f32) -> Arc<Response> {
    let sample_rate = 48_000.0;
    let n = (seconds * sample_rate) as usize;
    let mut seed = 7u32;
    let mut noise = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1 << 23) as f32 - 1.0
    };
    let paths = [(45, 1.0), (57, 0.45), (57, 0.45), (45, 1.0)].map(|(start, gain)| {
        let mut path = vec![0.0; n];
        for (i, s) in path.iter_mut().enumerate().skip(start) {
            let t = (i - start) as f32 / sample_rate;
            *s = gain * noise() * (-t * 2600.0).exp();
            if t > 0.0015 {
                *s += loud_room * 0.09 * noise() * noise() * (-t * 16.0).exp();
            }
        }
        path[start] = gain;
        if loud_room > 0.0 {
            for k in 1..9 {
                let at = start + (k as f32 * 78.0 * (1.0 + 0.4 * noise())) as usize;
                if at < n {
                    path[at] = gain * 0.55 * 0.8f32.powi(k);
                }
            }
        }
        path
    });
    Arc::new(Response { sample_rate, paths })
}

fn rooms() -> Arc<[Room]> {
    let room = |name: &str, [w, d, h]: [f32; 3], note: &str| Room {
        name: name.into(),
        credit: Some(CREDIT.into()),
        width_m: Some(w),
        depth_m: Some(d),
        height_m: Some(h),
        ear_height_m: Some(1.27),
        speaker_angle_deg: Some(30.0),
        rough_angle: true,
        note: Some(note.into()),
        ..Room::default()
    };
    let one = [5.57, 6.85, 2.47];
    let seven = [7.26, 7.33, 2.9];
    let note = "The speaker angle comes from photos of the room.";
    Arc::new([
        room("WDR Control Room 1 (100 ms)", one, note),
        room("WDR Control Room 1 (full, 0.35 s)", one, note),
        room("WDR Control Room 7 (100 ms)", seven, note),
        room("WDR Control Room 7 (50 ms)", seven, note),
        room("WDR Control Room 7 (full, 0.4 s)", seven, note),
    ])
}

fn made_up_model() -> Model {
    let mut correction = Correction {
        on: true,
        name: Some("Example headphones".into()),
        ..Correction::default()
    };
    let bands = [
        (BandKind::LowShelf, 105.0, 5.5, 0.7),
        (BandKind::Peak, 180.0, -2.4, 0.6),
        (BandKind::Peak, 620.0, 1.1, 1.2),
        (BandKind::Peak, 1350.0, -1.8, 1.9),
        (BandKind::Peak, 2400.0, 2.2, 2.6),
        (BandKind::Peak, 3900.0, -3.1, 3.4),
        (BandKind::Peak, 5400.0, 4.0, 4.2),
        (BandKind::HighShelf, 10_000.0, -2.0, 0.7),
    ];
    for (band, (kind, frequency_hz, gain_db, q)) in correction.bands.iter_mut().zip(bands) {
        *band = Band {
            on: true,
            kind,
            frequency_hz,
            gain_db,
            q,
        };
    }
    Model {
        level_db: -3.0,
        rooms: rooms(),
        response: Some(made_up_response(0.0107, 0.0)),
        correction,
        ear_file: Some("example_ears.sofa".into()),
        peaks: [0.13, 0.09],
        ..Model::default()
    }
}

/// The window of an app that plays through its own output.
fn made_up_app(room: RoomState, only_with: Option<usize>) -> Model {
    let outputs = [
        "Example Speakers Analog Stereo",
        "Example Headphones Analog Stereo",
        "Example Screen Digital Stereo",
    ];
    let on = room == RoomState::On;
    Model {
        level_db: -3.0,
        headphones_only: !on,
        rooms: rooms(),
        room: Some(1),
        response: Some(made_up_response(0.35, 1.0)),
        peaks: [0.13, 0.09],
        app: Some(App {
            running: true,
            outputs: outputs.map(String::from).into(),
            output: only_with,
            follows_system: only_with.is_none(),
            plays_to: Some(outputs[only_with.unwrap_or(0)].into()),
            load: Some([1.4, 0.2]),
            buffer_ms: 1024.0 / 48.0,
            room,
            only_with: only_with.map(|i| outputs[i].into()),
            only_with_index: only_with,
            off_for_steam: true,
            background: true,
            ..App::default()
        }),
        ..Model::default()
    }
}

fn made_up_headphone(
    name: &str,
    form: Form,
    measurer: &str,
    device: &str,
    here: bool,
) -> Headphone {
    Headphone {
        name: name.into(),
        form,
        measurer: measurer.into(),
        device: device.into(),
        here,
    }
}

/// The page for the headphones, with nothing picked. No headphone here exists.
fn made_up_headphones() -> Headphones {
    let target = |name: &str, credit: &str, warning: Option<&str>| Target {
        name: name.into(),
        credit: credit.into(),
        warning: warning.map(Into::into),
    };
    let warning = "Made for in-ear headphones. This one is over-ear, so the result will sound \
                   wrong in the treble.";
    Headphones {
        listed: 8054,
        corrected: true,
        targets: Arc::new([
            target(
                "Example in-ear target",
                "Made up by Example Lab (CC BY 4.0).",
                Some(warning),
            ),
            target(
                "My own target",
                "Imported from a file on this computer.",
                None,
            ),
        ]),
        licence: "MIT License\n\nCopyright (c) Example Person\n\nThis is an example and not a \
                  licence. The page shows the whole text of the real one here."
            .into(),
        ..Headphones::default()
    }
}

fn found() -> Headphones {
    let over = |name, who, on, here| made_up_headphone(name, Form::OverEar, who, on, here);
    Headphones {
        searched: "example".into(),
        found: Arc::new([
            over("Example Aria 300", "Example Lab", "GRAS 45", true),
            over("Example Aria 300", "Another Lab", "HMS II.3", false),
            over(
                "Example Aria 300 S (worn pads)",
                "Example Lab",
                "GRAS 45",
                false,
            ),
            made_up_headphone("Example Bud 2", Form::Earbud, "Example Lab", "711", false),
            made_up_headphone("Example Drop", Form::InEar, "Another Lab", "711", false),
            over(
                "Example Grand Closed Edition with a long name",
                "Example Lab",
                "GRAS 45",
                false,
            ),
            over("Example Meadow", "Third Lab", "Example rig", false),
            over("Example Meadow Pro", "Third Lab", "Example rig", false),
        ]),
        ..made_up_headphones()
    }
}

fn picked() -> Headphones {
    let hump = |x: f32, at: f32, width: f32, gain: f32| gain * (-((x - at) / width).powi(2)).exp();
    let curve = (0..200).map(|i| {
        let x = i as f32 / 199.0;
        hump(x, 0.0, 0.22, 5.5)
            + hump(x, 0.35, 0.1, -2.4)
            + hump(x, 0.62, 0.05, 1.8)
            + hump(x, 0.78, 0.03, -4.0)
            + hump(x, 0.83, 0.03, 4.4)
            + hump(x, 0.93, 0.05, -2.5)
    });
    Headphones {
        on: true,
        picked: Some(found().found[0].clone()),
        curve: curve.collect(),
        level_change_db: -5.3,
        stored_bytes: 41_200,
        ..made_up_headphones()
    }
}

/// With a target that does not fit.
fn targeted() -> Headphones {
    Headphones {
        target: Some(0),
        ..picked()
    }
}

/// Rooms for films. None of them exists.
fn film_rooms() -> Arc<[Room]> {
    let room = |name: &str, [w, d, h]: [f32; 3], note: &str| Room {
        name: name.into(),
        credit: Some("Example film rooms, made up for this picture. No licence.".into()),
        width_m: Some(w),
        depth_m: Some(d),
        height_m: Some(h),
        speaker_angle_deg: Some(30.0),
        rough_angle: true,
        note: Some(note.into()),
        ..Room::default()
    };
    let note = "Example: the speakers stood at 0, 30, 100 and 145 degrees.";
    Arc::new([
        room("Example film room 1 (7.1)", [5.6, 6.9, 2.5], note),
        room("Example film room 2 (7.1)", [7.3, 7.3, 2.9], note),
    ])
}

fn player_help() -> Arc<[PlayerHelp]> {
    [
        ("VLC", "Audio, Audio Device, Open Headstage films (7.1)."),
        (
            "mpv",
            "Start it with the films output as its audio device, and ask for all seven \
             channels and the bass channel.",
        ),
        (
            "Jellyfin Media Player",
            "Settings, Audio: choose the films output as the device and 7.1 as the channels.",
        ),
    ]
    .map(|(player, text)| PlayerHelp {
        player: player.into(),
        text: text.into(),
    })
    .into()
}

/// Films as they are while nothing plays.
fn made_up_films() -> Films {
    Films {
        rooms: film_rooms(),
        room: Some(0),
        folder: "~/.local/share/open-headstage/rooms/presets/film".into(),
        help: player_help(),
        ..Films::default()
    }
}

/// VLC plays a film with so many channels. The levels are made up.
fn playing(channels: u32) -> Films {
    let back = if channels == 8 { [0.02, 0.1] } else { [0.0; 2] };
    Films {
        playing: Some(Player {
            name: "VLC".into(),
            channels: Some(channels),
        }),
        levels: [0.35, 0.1, 0.6, 0.04, 0.012, back[0], back[1]],
        bass: 0.3,
        ..made_up_films()
    }
}

struct Shot {
    name: &'static str,
    view: View,
    size: [f32; 2],
    scale: f32,
    model: Model,
    /// Points to click before the picture is taken.
    clicks: Vec<[f32; 2]>,
    /// Typed after the clicks.
    types: &'static str,
    refuse: Option<&'static str>,
}

fn shot(name: &'static str, view: View, model: Model) -> Shot {
    Shot {
        name,
        view,
        size: DEFAULT_SIZE,
        scale: 1.0,
        model,
        clicks: Vec::new(),
        types: "",
        refuse: None,
    }
}

fn take(shot: &Shot, to: &std::path::Path) -> Result<(), String> {
    let px = shot.size.map(|v| (v * shot.scale) as i32);
    // SAFETY: the context is made here, is current on this thread, and nothing else uses OpenGL.
    let screen = unsafe { Offscreen::new(px)? };
    let mut painter = egui_glow::Painter::new(Arc::clone(&screen.gl), "", None, false)
        .map_err(|e| e.to_string())?;
    let ctx = egui::Context::default();
    setup(&ctx);
    let mut window = Window::new(shot.view);
    if let Some(why) = shot.refuse {
        window.use_simple_picture(why);
    }
    let mut frame = 0;
    let mut one = |events: Vec<Event>| {
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, shot.size.into())),
            time: Some(f64::from(frame) / 60.0),
            events,
            focused: true,
            ..RawInput::default()
        };
        frame += 1;
        if let Some(v) = input.viewports.get_mut(&ViewportId::ROOT) {
            v.native_pixels_per_point = Some(shot.scale);
        }
        let out = ctx.run(input, |ctx| {
            window.show(ctx, &shot.model);
        });
        let shapes = ctx.tessellate(out.shapes, out.pixels_per_point);
        painter.clear(px.map(|v| v as u32), [0.0; 4]);
        painter.paint_and_update_textures(
            px.map(|v| v as u32),
            out.pixels_per_point,
            &shapes,
            &out.textures_delta,
        );
    };
    one(vec![]);
    for (i, at) in shot.clicks.iter().enumerate() {
        if i > 0 {
            // What the click before has opened must be there first.
            one(vec![]);
        }
        let pos = Pos2::from(*at);
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        one(vec![Event::PointerMoved(pos), button(true)]);
        one(vec![button(false), Event::PointerGone]);
    }
    if !shot.types.is_empty() {
        one(vec![Event::Text(shot.types.into())]);
    }
    // A key that does nothing, so that no picture depends on the pointer.
    one(vec![Event::Key {
        key: Key::F20,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]);
    for _ in 0..18 {
        one(vec![]);
    }
    let file = to.join(format!("{}-example-data.png", shot.name));
    // SAFETY: as above.
    unsafe { screen.save(&file) };
    painter.destroy();
    println!("{}", file.display());
    Ok(())
}

fn main() {
    let to: PathBuf = std::env::args_os()
        .nth(1)
        .map_or_else(|| "target/pictures".into(), Into::into);
    let only = std::env::args().nth(2);
    std::fs::create_dir_all(&to).expect("the folder for the pictures cannot be made");

    let plain = made_up_model();
    let measured = Model {
        room: Some(1),
        response: Some(made_up_response(0.35, 1.0)),
        ..plain.clone()
    };
    let look = |look| Model {
        look,
        ..plain.clone()
    };
    let mut apart = plain.clone();
    apart.left.azimuth_deg = -24.0;
    apart.right = Place {
        azimuth_deg: 41.0,
        height_deg: 12.0,
    };
    let sized = |name, view, size, model: &Model| Shot {
        size,
        ..shot(name, view, model.clone())
    };
    let mut unplugged = made_up_app(RoomState::NoHeadphones, None);
    if let Some(app) = &mut unplugged.app {
        app.outputs = ["Example Speakers Analog Stereo".into()].into();
        app.only_with = Some("Example Headphones Analog Stereo".into());
    }
    let app = |room| made_up_app(room, Some(1));
    let rules = vec![[664.0, 659.0]];
    let small = LEAST_SIZE;
    let large = [1700.0, 1050.0];
    let night = Look::Graphite;
    let page = |headphones, look| {
        let mut m = made_up_app(RoomState::On, None);
        if let Some(app) = &mut m.app {
            app.headphones = Some(headphones);
        }
        Model { look, ..m }
    };
    let elsewhere = |look| Model {
        look,
        app: unplugged.app.clone().map(|app| App {
            headphones: Some(Headphones {
                elsewhere: true,
                ..picked()
            }),
            ..app
        }),
        ..unplugged.clone()
    };
    let mut bypassed = page(picked(), night);
    bypassed.headphones_only = true;
    if let Some(app) = &mut bypassed.app {
        app.room = RoomState::ByHand;
    }
    let failed = Headphones {
        error: Some(
            "Could not download the correction for Example Bud 2: no connection to \
             raw.githubusercontent.com. Your choice stays as it was."
                .into(),
        ),
        ..picked()
    };
    let mut failed_first = found();
    failed_first.error.clone_from(&failed.error);
    let coming = Headphones {
        downloading: Some("Example Bud 2".into()),
        ..picked()
    };
    let asking = Headphones {
        import: Some(Import {
            name: "my_target".into(),
            devices: [
                "GRAS 45",
                "HMS II.3",
                "711 coupler",
                "Example rig",
                "I do not know",
            ]
            .map(String::from)
            .into(),
        }),
        ..picked()
    };
    // The row in the side column, and the choice on its page that leads to the search field.
    let row = [1000.0, 255.0];
    let field = [300.0, 174.0];
    let low_row = [740.0, 221.0];
    let low_field = [250.0, 174.0];
    let open = |name, model: Model| Shot {
        clicks: vec![row],
        ..shot(name, View::Seat, model)
    };
    let search = |name, model: Model| Shot {
        clicks: vec![row, field],
        types: "example",
        ..shot(name, View::Seat, model)
    };
    let low = |name, model: Model| Shot {
        clicks: vec![low_row],
        ..sized(name, View::Seat, small, &model)
    };
    // An app with both extra rows, and its films.
    let film = |films: Films, look| {
        let mut m = page(picked(), look);
        if let Some(app) = &mut m.app {
            app.films = Some(films);
        }
        m
    };
    // The row for the films in the side column, under the one for the headphones.
    let film_row = [1000.0, 295.0];
    let low_film_row = [740.0, 255.0];
    let films = |name, model: Model| Shot {
        clicks: vec![film_row],
        ..shot(name, View::Seat, model)
    };
    let low_films = |name, model: Model| Shot {
        clicks: vec![low_film_row],
        ..sized(name, View::Seat, small, &model)
    };
    let mut film_off = film(playing(8), night);
    film_off.headphones_only = true;
    if let Some(app) = &mut film_off.app {
        app.room = RoomState::ByHand;
    }
    let none = Films {
        rooms: Arc::new([]),
        room: None,
        ..made_up_films()
    };
    let quad = Films {
        angles_deg: [-45.0, 45.0, 0.0, -90.0, 90.0, -135.0, 135.0],
        room: Some(1),
        ..playing(8)
    };
    // Films, but no headphone correction: one row less.
    let mut only_films = made_up_app(RoomState::On, None);
    if let Some(app) = &mut only_films.app {
        app.films = Some(made_up_films());
    }
    let shots = [
        shot("films-row", View::Seat, film(made_up_films(), night)),
        shot("films-row-knobs", View::Knobs, film(playing(8), night)),
        sized(
            "films-row-smallest",
            View::Seat,
            small,
            &film(playing(6), night),
        ),
        sized(
            "films-row-smallest-knobs",
            View::Knobs,
            small,
            &film(none.clone(), night),
        ),
        shot("films-row-alone-knobs", View::Knobs, only_films),
        films("films-idle", film(made_up_films(), night)),
        films("films-playing-71", film(playing(8), night)),
        films("films-playing-71-green", film(playing(8), Look::Green)),
        films("films-playing-71-paper", film(playing(8), Look::Paper)),
        films("films-playing-51", film(playing(6), night)),
        films("films-no-rooms", film(none.clone(), night)),
        films("films-room-off", film_off.clone()),
        films("films-quad", film(quad, night)),
        Shot {
            size: [1700.0, 1050.0],
            clicks: vec![[1540.0, 299.0]],
            ..shot("films-largest", View::Seat, film(playing(8), night))
        },
        low_films("films-smallest", film(playing(8), night)),
        low_films("films-smallest-no-rooms", film(none, Look::Paper)),
        low_films("films-smallest-room-off", film_off),
        shot("seat", View::Seat, plain.clone()),
        shot("plan", View::Plan, plain.clone()),
        shot("ears", View::Ears, plain.clone()),
        shot("knobs", View::Knobs, plain.clone()),
        shot("seat-green", View::Seat, look(Look::Green)),
        shot("seat-paper", View::Seat, look(Look::Paper)),
        shot("knobs-paper", View::Knobs, look(Look::Paper)),
        shot("studio-seat", View::Seat, measured.clone()),
        shot("studio-plan", View::Plan, measured.clone()),
        shot("studio-ears", View::Ears, measured.clone()),
        shot("studio-knobs", View::Knobs, measured.clone()),
        sized("smallest-seat", View::Seat, small, &measured),
        sized("smallest-knobs", View::Knobs, small, &plain),
        sized("smallest-ears", View::Ears, small, &measured),
        sized("largest-seat", View::Seat, large, &plain),
        sized("largest-plan", View::Plan, large, &plain),
        sized("largest-knobs", View::Knobs, large, &measured),
        Shot {
            scale: 2.0,
            ..shot("scale-2-seat", View::Seat, plain.clone())
        },
        Shot {
            refuse: Some("OpenGL 2.1 is too old"),
            ..shot("fallback", View::Seat, plain.clone())
        },
        Shot {
            clicks: vec![[220.0, 30.0]],
            ..shot("rooms", View::Seat, measured.clone())
        },
        Shot {
            clicks: vec![[1000.0, 325.0]],
            ..shot("correction", View::Seat, plain.clone())
        },
        Shot {
            clicks: vec![[750.0, 300.0]],
            ..sized("smallest-correction", View::Seat, small, &plain)
        },
        shot("apart", View::Plan, apart),
        shot(
            "headphones-only",
            View::Seat,
            Model {
                headphones_only: true,
                ..plain.clone()
            },
        ),
        shot("app-on", View::Seat, app(RoomState::On)),
        shot("app-off-headphones", View::Seat, unplugged.clone()),
        shot("app-off-steam", View::Seat, app(RoomState::Steam)),
        shot("app-off-by-hand", View::Seat, app(RoomState::ByHand)),
        Shot {
            clicks: rules.clone(),
            ..shot("app-rules", View::Seat, app(RoomState::On))
        },
        Shot {
            clicks: rules,
            ..shot("app-rules-unplugged", View::Seat, unplugged.clone())
        },
        sized("app-smallest", View::Seat, small, &unplugged),
        shot("headphones-row", View::Seat, page(picked(), night)),
        shot("headphones-row-knobs", View::Knobs, page(picked(), night)),
        sized(
            "headphones-row-smallest",
            View::Seat,
            small,
            &page(picked(), night),
        ),
        sized(
            "headphones-row-smallest-knobs",
            View::Knobs,
            small,
            &page(picked(), night),
        ),
        open("headphones-empty", page(made_up_headphones(), night)),
        search("headphones-results", page(found(), night)),
        search("headphones-results-green", page(found(), Look::Green)),
        search("headphones-results-paper", page(found(), Look::Paper)),
        open("headphones-picked", page(picked(), night)),
        open("headphones-picked-green", page(picked(), Look::Green)),
        open("headphones-picked-paper", page(picked(), Look::Paper)),
        open("headphones-failed", page(failed.clone(), night)),
        search("headphones-failed-first", page(failed_first, night)),
        open("headphones-downloading", page(coming, night)),
        open("headphones-bypass", bypassed),
        open("headphones-unplugged", elsewhere(night)),
        open("headphones-unplugged-green", elsewhere(Look::Green)),
        open("headphones-unplugged-paper", elsewhere(Look::Paper)),
        shot("headphones-unplugged-row", View::Seat, elsewhere(night)),
        sized(
            "headphones-unplugged-row-smallest",
            View::Seat,
            small,
            &elsewhere(night),
        ),
        low("headphones-smallest-unplugged", elsewhere(night)),
        Shot {
            clicks: vec![row, [620.0, 404.0]],
            ..shot("headphones-targets", View::Seat, page(targeted(), night))
        },
        Shot {
            clicks: vec![row, [380.0, 610.0]],
            ..shot("headphones-remove", View::Seat, page(targeted(), night))
        },
        Shot {
            clicks: vec![row, [80.0, 610.0]],
            ..shot("headphones-licence", View::Seat, page(picked(), night))
        },
        open("headphones-import", page(asking.clone(), night)),
        low(
            "headphones-smallest-empty",
            page(made_up_headphones(), night),
        ),
        low("headphones-smallest-picked", page(picked(), night)),
        low("headphones-smallest-failed", page(failed, Look::Paper)),
        low("headphones-smallest-import", page(asking, night)),
        Shot {
            clicks: vec![low_row, low_field],
            types: "example",
            ..low("headphones-smallest-results", page(found(), night))
        },
        shot("nothing-loaded", View::Ears, Model::default()),
    ];
    for shot in shots {
        if only.as_ref().is_some_and(|o| !shot.name.contains(o)) {
            continue;
        }
        if let Err(e) = take(&shot, &to) {
            eprintln!("{}: {e}", shot.name);
            std::process::exit(1);
        }
    }
}
