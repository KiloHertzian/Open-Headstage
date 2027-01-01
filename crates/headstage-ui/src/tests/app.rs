//! The window of an app: only what the app can do, and everything it has to say.

use super::*;
use Control::Volume;

fn app() -> App {
    App {
        running: true,
        outputs: Arc::new([
            "Built-in Audio Analog Stereo".into(),
            "Adapter Analog Stereo".into(),
            // Two of the same kind are not rare.
            "Adapter Analog Stereo".into(),
        ]),
        follows_system: true,
        plays_to: Some("Adapter Analog Stereo".into()),
        load: Some([3.12, 0.26]),
        buffer_ms: 1024.0 / 48.0,
        late_blocks: 7,
        limited: 1234,
        no_rooms: "No room files in the rooms folder, which has a name as long as a real one: \
                   ~/.local/share/open-headstage/rooms/presets"
            .into(),
        ..App::default()
    }
}

pub fn model() -> Model {
    Model {
        room: Some(1),
        app: Some(app()),
        ear_file: None,
        ..super::model()
    }
}

fn with(change: impl FnOnce(&mut Model)) -> Model {
    let mut m = model();
    change(&mut m);
    m
}

fn by_hand(m: &mut Model) {
    m.headphones_only = true;
    m.app.as_mut().unwrap().room = RoomState::ByHand;
}

/// Off because the chosen headphones are not there.
fn unplugged(m: &mut Model) {
    m.headphones_only = true;
    let app = m.app.as_mut().unwrap();
    app.room = RoomState::NoHeadphones;
    app.only_with = Some("Studio Headphones Analog Stereo".into());
    app.background = true;
}

fn states() -> Vec<(&'static str, Model)> {
    let gone = "Could not play the last room: the file is not there. The sound passes through.";
    vec![
        ("room", with(|_| {})),
        (
            "bypass, updating, with a notice",
            with(|m| {
                by_hand(m);
                m.busy = true;
                m.notice = Some("The settings could not be saved: the disk is full.".into());
                m.level_db = -60.0;
            }),
        ),
        ("no room", with(|m| m.room = None)),
        ("no headphones", with(unplugged)),
        (
            "Steam, with a notice",
            with(|m| {
                unplugged(m);
                m.notice = Some("The settings could not be saved: the disk is full.".into());
                let app = m.app.as_mut().unwrap();
                app.room = RoomState::Steam;
                app.off_for_steam = true;
                app.only_with_index = Some(1);
            }),
        ),
        (
            "no rooms, nothing known",
            with(|m| {
                m.room = None;
                m.response = None;
                m.rooms = Arc::new([]);
                m.app = Some(App {
                    running: true,
                    no_rooms: app().no_rooms,
                    ..App::default()
                });
            }),
        ),
        (
            "room gone",
            with(|m| {
                m.room = None;
                m.response = None;
                m.room_missing = true;
                m.notice = Some(gone.into());
            }),
        ),
        (
            "many",
            with(|m| {
                let app = m.app.as_mut().unwrap();
                app.follows_system = false;
                app.plays_to = None;
                app.background = true;
                app.only_with = Some("Headphones whose name is much longer than any row".into());
                app.outputs = (0..30)
                    .map(|i| format!("Output {i} with a name that is much longer than any column"))
                    .collect();
                app.load = Some([103.4, 100.0]);
                app.late_blocks = 4_000_000_000;
                app.limited = 4_000_000_000_000;
            }),
        ),
        (
            "stopped",
            with(|m| {
                m.app.as_mut().unwrap().running = false;
                m.notice = Some("Lost the connection to PipeWire.".into());
            }),
        ),
    ]
}

fn names(rig: &Rig) -> Vec<String> {
    rig.spots().iter().map(|s| s.name.clone()).collect()
}

#[test]
fn nothing_overlaps_or_leaves_the_window() {
    for (state, model) in states() {
        for size in SIZES {
            for scale in [1.0, 1.5] {
                for view in View::ALL {
                    let mut rig = Rig::sized(view, model.clone(), size, scale);
                    rig.check(&format!("{state}, {view:?}, {size:?} x {scale}"));
                    rig.window.use_simple_picture("test");
                    rig.frames(2);
                    rig.check(&format!("{state}, {view:?}, {size:?} x {scale}, simple"));
                }
                for sheet in [Sheet::Rooms, Sheet::Outputs, Sheet::Rules] {
                    let mut rig = Rig::sized(View::Seat, model.clone(), size, scale);
                    rig.window.sheet = Some(sheet);
                    rig.frames(3);
                    rig.check(&format!("{state}, {sheet:?}, {size:?} x {scale}"));
                }
            }
        }
    }
}

/// No control may be there that does nothing in the app.
#[test]
fn only_what_the_app_can_do_is_offered() {
    let sounds = ["Room", "Bypass", "Volume", "To"];
    for (state, model) in states() {
        let running = model.app.as_ref().unwrap().running;
        for view in View::ALL {
            let mut r = Rig::new(view, model.clone());
            let seen = names(&r);
            for gone in [
                "Angle",
                "Height",
                "Level",
                "Headphones",
                "Speakers",
                "Headphones only",
                "Choose ear file",
                "Angle value",
                "Level value",
            ] {
                assert!(!seen.iter().any(|s| s == gone), "{state} {view:?}: {gone}");
            }
            if matches!(view, View::Seat | View::Plan) {
                // Elsewhere this chooses whose sound the ears show.
                let handle = |s: &String| s == "Left speaker" || s == "Right speaker";
                assert!(!seen.iter().any(handle), "{state} {view:?}");
            }
            // "Ears" is only the name of a view here.
            assert_eq!(seen.iter().filter(|s| *s == "Ears").count(), 1, "{state}");
            for name in sounds {
                let there = seen.iter().any(|s| s == name);
                assert_eq!(there, running, "{state} {view:?}: {name}");
            }
            assert!(!r.says("ear file") && !r.says("correction"), "{state}");
            for name in ["Graphite", "Green", "Paper", "Seat", "Plan", "Knobs"] {
                assert!(seen.iter().any(|s| s == name), "{state}: {name}");
            }
            if running {
                r.click("Room");
                assert!(!r.says("ear file"), "{state}, rooms");
            }
        }
    }
}

/// Everything the plain window said is still said, in every view.
#[test]
fn the_app_says_how_it_is_doing() {
    for view in View::ALL {
        for size in [LEAST_SIZE, DEFAULT_SIZE] {
            let r = Rig::sized(view, with(|_| {}), size, 1.0);
            for part in [
                "3.1% of one core",
                "0.3% of one core",
                "21.3 ms",
                "Late blocks",
                "7",
                "Held back 1234 samples",
                "Adapter Analog Stereo",
                "if this program stops, sound goes straight there",
            ] {
                assert!(r.says(part), "{view:?} {size:?}: {part}");
            }
            let cut: Vec<_> = r.texts().into_iter().filter(|t| t.2).collect();
            assert!(cut.is_empty(), "{view:?} {size:?}: {cut:?}");
        }
        let quiet = with(|m| m.app.as_mut().unwrap().limited = 0);
        assert!(Rig::new(view, quiet).says("Not needed"));
        let stopped = states().pop().unwrap().1;
        let r = Rig::new(view, stopped);
        assert!(r.says("Stopped") && r.says("No sound goes through this window."));
        assert!(r.says("Lost the connection"), "{view:?}");
        let r = Rig::new(view, with(|m| m.room = None));
        assert!(r.says("On") && r.says("No room is chosen"), "{view:?}");
    }
}

#[test]
fn the_volume_reaches_all_the_way_down_and_never_jumps_up() {
    for view in [View::Seat, View::Knobs] {
        for handle in ["Volume", "Volume value"] {
            let mut r = Rig::new(view, with(|m| m.level_db = -45.0));
            assert!(r.says("−45.0 dB"), "{view:?}");
            let at = r.at(handle);
            let mut out = r.click_at(at);
            out.extend(r.click_at(at));
            out.extend(r.rest());
            // The bar of the slider goes to where it is clicked, here its middle.
            let loud = |a: &Action| matches!(a, Action::Set(_, v) if *v > -30.0);
            assert!(!out.iter().any(loud), "{view:?} {handle}: {out:?}");
            assert!(out.is_empty() || view == View::Seat && handle == "Volume");
            r.press(Key::Escape);
            r.frames(2);
            r.focus(handle);
            let mut out = r.press(Key::Delete);
            out.extend(r.rest());
            assert!(out.is_empty(), "{view:?} {handle}: Delete: {out:?}");
        }
        // Without a sign, too, a number is that much quieter than full.
        let mut r = Rig::new(view, with(|m| m.level_db = -45.0));
        r.focus("Volume value");
        for (typed, value) in [("20", -20.0), ("-33", -33.0), ("99", -60.0)] {
            r.press(Key::Enter);
            r.frames(2);
            assert_eq!(type_number(&mut r, typed), value, "{view:?}: {typed}");
        }
    }
    for odd in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let tidy = with(|m| m.level_db = odd).tidy();
        assert_eq!(tidy.level_db, -60.0);
    }
    assert_eq!(with(|m| m.level_db = -45.0).tidy().level_db, -45.0);
}

/// Types into the open field of the volume and returns what that sets.
fn type_number(r: &mut Rig, number: &str) -> f32 {
    r.typed(number);
    r.frame(vec![]);
    let mut out = r.press(Key::Enter);
    out.extend(r.rest());
    whole(&out, Volume, 1)
}

/// A stray wheel or key must not make everything on the computer louder.
#[test]
fn the_volume_moves_only_when_it_is_meant() {
    let scroll = |unit, x, y| Event::MouseWheel {
        unit,
        delta: vec2(x, y),
        modifiers: Modifiers::NONE,
    };
    for view in [View::Seat, View::Knobs] {
        for handle in ["Volume", "Volume value"] {
            let what = format!("{view:?} {handle}");
            let mut r = Rig::new(view, with(|m| m.level_db = -30.0));
            let at = r.at(handle);
            r.frame(vec![Event::PointerMoved(at)]);
            for turn in [
                scroll(MouseWheelUnit::Line, 0.0, 3.0),
                scroll(MouseWheelUnit::Line, 3.0, 0.0),
                scroll(MouseWheelUnit::Line, 0.0, -3.0),
                scroll(MouseWheelUnit::Point, 0.0, 200.0),
                scroll(MouseWheelUnit::Page, 0.0, 1.0),
            ] {
                let mut out = r.frame(vec![turn.clone()]);
                out.extend(r.rest());
                assert!(out.is_empty(), "{what}: {turn:?}: {out:?}");
            }
            // On the thumb, so that the click alone changes nothing.
            r.focus(handle);
            let elsewhere = pos2(5.0, r.size[1] - 5.0);
            for digit in ["0", "1", "-"] {
                let mut out = r.typed(digit);
                assert!(!r.window.hands.editing(), "{what}: {digit} opens a field");
                out.extend(r.click_at(elsewhere));
                out.extend(r.rest());
                assert!(out.is_empty(), "{what}: {digit}: {out:?}");
                r.focus(handle);
            }
            let mut out = r.press(Key::ArrowDown);
            out.extend(r.rest());
            assert!(whole(&out, Volume, 1) < -30.0, "{what}: {out:?}");
        }

        // An open field counts only with the Enter key.
        let mut r = Rig::new(view, with(|m| m.level_db = -30.0));
        for leave in [None, Some(Key::Escape), Some(Key::Tab)] {
            r.click("Volume value");
            assert!(r.window.hands.editing(), "{view:?}");
            r.typed("1");
            let mut out = match leave {
                Some(key) => r.press(key),
                None => r.click_at(pos2(5.0, r.size[1] - 5.0)),
            };
            out.extend(r.rest());
            assert!(out.is_empty(), "{view:?} {leave:?}: {out:?}");
            assert!(!r.window.hands.editing(), "{view:?} {leave:?}");
        }
        r.click("Volume value");
        assert_eq!(type_number(&mut r, "12"), -12.0, "{view:?}");
    }
}

#[test]
fn bypass_and_room_are_one_click_away() {
    for view in View::ALL {
        let mut r = Rig::new(view, with(|_| {}));
        assert_eq!(whole(&r.click("Bypass"), HeadphonesOnly, 1), 1.0);
        let back = egui::Id::new("headstage").with(("segment", "Room"));
        let spot = r.spots().iter().find(|s| s.id == back).unwrap().clone();
        let mut out = r.click_at(spot.rect.center());
        out.extend(r.rest());
        assert_eq!(whole(&out, HeadphonesOnly, 1), 0.0);
        r.click("Room");
        assert_eq!(r.window.sheet, Some(Sheet::Rooms));
        let name = "WDR Control Room 7 (50 ms)";
        assert_eq!(r.click(name), [Action::ChooseRoom(Some(3))]);
        assert_eq!(r.click("No room"), [Action::ChooseRoom(None)]);
    }
}

#[test]
fn outputs_are_chosen_by_place_also_with_equal_names() {
    for view in [View::Seat, View::Knobs] {
        let mut r = Rig::new(view, with(|_| {}));
        r.click("To");
        assert_eq!(r.window.sheet, Some(Sheet::Outputs));
        let same: Vec<Pos2> = r
            .spots()
            .iter()
            .filter(|s| s.name == "Adapter Analog Stereo")
            .map(|s| s.rect.center())
            .collect();
        assert_eq!(same.len(), 2, "both are there");
        for (at, index) in same.into_iter().zip([1, 2]) {
            let mut out = r.click_at(at);
            out.extend(r.rest());
            assert_eq!(out, [Action::ChooseOutput(Some(index))]);
        }
        assert!(r.click("Follow the system").is_empty(), "it already does");
        let app = r.model.app.as_mut().unwrap();
        app.follows_system = false;
        app.output = Some(1);
        r.frames(2);
        assert!(!r.says("is not there now"));
        assert_eq!(r.click("Follow the system"), [Action::ChooseOutput(None)]);
        r.model.app.as_mut().unwrap().output = None;
        r.frames(2);
        assert!(r.says("The output you chose is not there now."));
        r.click("Done");
        assert_eq!(r.window.sheet, None);
    }
}

#[test]
fn the_window_says_whether_the_room_is_on_and_why_not() {
    let states = [
        (RoomState::On, "On"),
        (RoomState::NoHeadphones, "Off: headphones not plugged in"),
        (RoomState::Steam, "Off: Steam is open"),
        (RoomState::ByHand, "Off: you turned it off"),
    ];
    for view in View::ALL {
        for size in SIZES {
            for (state, words) in states {
                let r = Rig::sized(
                    view,
                    with(|m| {
                        m.headphones_only = state != RoomState::On;
                        m.app.as_mut().unwrap().room = state;
                    }),
                    size,
                    1.0,
                );
                let there = r.texts().into_iter().any(|t| t.0 == words && !t.2);
                assert!(there, "{view:?} {size:?}: {words}");
                let original = r.says("You hear the original sound");
                assert_eq!(original, state != RoomState::On, "{view:?}: {words}");
            }
        }
    }
}

#[test]
fn the_rules_are_set_on_their_page() {
    let mut r = Rig::new(View::Seat, with(|_| {}));
    r.click("When the room plays");
    assert_eq!(r.window.sheet, Some(Sheet::Rules));
    assert!(r.click("Any output").is_empty(), "it is already so");
    let name = "Built-in Audio Analog Stereo";
    assert_eq!(r.click(name), [Action::OnlyWith(Some(0))]);
    let steam = "Off while Steam is open";
    assert_eq!(r.click(steam), [Action::OffForSteam(true)]);
    let app = r.model.app.as_mut().unwrap();
    app.only_with = Some(name.into());
    app.only_with_index = Some(0);
    app.off_for_steam = true;
    r.frames(2);
    assert!(!r.says("Not plugged in"));
    assert!(r.click(name).is_empty());
    assert_eq!(r.click(steam), [Action::OffForSteam(false)]);
    assert_eq!(r.click("Any output"), [Action::OnlyWith(None)]);
    // Unplugged, they stay in the list and can still be let go.
    let app = r.model.app.as_mut().unwrap();
    app.only_with = Some("Studio Headphones".into());
    app.only_with_index = None;
    r.frames(2);
    assert!(r.says("Studio Headphones") && r.says("Not plugged in"));
    assert!(r.click("Studio Headphones").is_empty());
    assert_eq!(r.click("Any output"), [Action::OnlyWith(None)]);
    r.click("Done");
    assert_eq!(r.window.sheet, None);
}

#[test]
fn only_a_window_over_a_running_sound_offers_to_quit() {
    let r = Rig::new(View::Seat, with(|_| {}));
    assert!(!names(&r).iter().any(|s| s == "Quit"));
    let mut r = Rig::new(
        View::Seat,
        with(|m| m.app.as_mut().unwrap().background = true),
    );
    assert_eq!(r.click("Quit"), [Action::Quit]);
}

#[test]
fn a_page_closes_when_the_sound_stops() {
    let mut r = Rig::new(View::Seat, with(|_| {}));
    r.click("Room");
    r.model.app.as_mut().unwrap().running = false;
    r.frames(3);
    assert_eq!(r.window.sheet, None);
}

#[test]
fn the_window_rests_and_its_meters_are_slow() {
    for view in View::ALL {
        for (state, model) in states() {
            let mut r = Rig::new(view, model);
            r.frames(5);
            assert_eq!(r.again, Duration::MAX, "{view:?} {state}");
        }
        let mut r = Rig::new(view, with(|_| {}));
        r.model.peaks = [0.7, 0.5];
        r.frames(3);
        assert_eq!(r.again, Duration::MAX, "{view:?}: a steady sound");
        r.model.peaks = [0.3, 0.5];
        r.frame(vec![]);
        // egui takes off the time that one frame lasts.
        let slow = Duration::from_millis(180)..=Duration::from_millis(200);
        assert!(slow.contains(&r.again), "{view:?}: {:?}", r.again);
        // While the user works in another window, once a second, and no slower to fall.
        r.focused = false;
        r.model.peaks = [0.01; 2];
        r.frame(vec![]);
        let away = Duration::from_millis(980)..=Duration::from_secs(1);
        assert!(away.contains(&r.again), "{view:?}: {:?}", r.again);
        for _ in 0..3 {
            r.time += 1.0;
            r.frame(vec![]);
        }
        assert_eq!(r.again, Duration::MAX, "{view:?}: fallen in three pictures");
        r.focused = true;
        r.model.peaks = [0.0; 2];
        r.frames(60 * 5);
        assert_eq!(r.again, Duration::MAX, "{view:?}: silence");
    }
}

/// The plugin has no words for speakers that cannot be heard without a room, the app needs them.
#[test]
fn without_a_room_the_pictures_name_no_speakers() {
    for view in [View::Seat, View::Plan] {
        let r = Rig::new(view, with(|m| m.room = None));
        assert!(!r.says("30°") && !r.says("You hear"), "{view:?}");
    }
    assert!(Rig::new(View::Plan, with(|_| {})).says("30°"));
}

#[test]
fn tips_fit() {
    for view in [View::Seat, View::Knobs] {
        let spots = Rig::sized(view, with(|_| {}), LEAST_SIZE, 1.0)
            .spots()
            .to_vec();
        for s in spots {
            let mut r = Rig::sized(view, with(|_| {}), LEAST_SIZE, 1.0);
            r.frame(vec![Event::PointerMoved(pos2(1.0, 1.0))]);
            r.frame(vec![Event::PointerMoved(s.rect.center())]);
            r.frames(45);
            let window = Rect::from_min_size(Pos2::ZERO, r.size.into());
            let shown = r.tip(&s.tip).expect(&s.tip);
            assert!(window.contains_rect(shown), "{}: {shown}", s.name);
        }
    }
}

/// A tap on a touchpad can press and let go between two pictures.
#[test]
fn a_quick_tap_moves_the_slider_once() {
    let mut r = Rig::new(View::Seat, with(|m| m.level_db = -45.0));
    let at = r.at("Volume");
    r.frame(vec![Event::PointerMoved(at)]);
    let mut out = r.frame(vec![button(at, true), button(at, false)]);
    out.extend(r.rest());
    assert_eq!(whole(&out, Volume, 1), -30.0);
    // On the thumb it changes nothing, and a slow click still counts once.
    let mut out = r.frame(vec![button(at, true), button(at, false)]);
    out.extend(r.rest());
    assert!(out.is_empty(), "{out:?}");
    r.model.level_db = -45.0;
    let mut out = r.click_at(at);
    out.extend(r.rest());
    assert_eq!(whole(&out, Volume, 1), -30.0);
}

#[test]
fn chain_row_and_sheet_fit_with_headphones_and_films() {
    let m = with(|m| {
        let app = m.app.as_mut().unwrap();
        app.headphones = Some(Headphones::default());
        app.films = Some(Films::default());
        app.chain = Some(Chain {
            transients: Arc::new(["Speaker-A.irs".into(), "Speaker-B.wav".into()]),
            transient: Some(0),
            transient_on: true,
            ears: Arc::new(["Recorded".into(), "Ears 1".into(), "Ears 2".into()]),
            ear: 1,
            safety_notice: "Hearing safety notice.".into(),
            ..Chain::default()
        });
    });
    for size in SIZES {
        for view in View::ALL {
            let rig = Rig::sized(view, m.clone(), size, 1.0);
            rig.check(&format!("all 4 rows, {view:?}, {size:?}"));
        }
    }
    let mut rig = Rig::new(View::Seat, m);
    rig.click("Chain");
    assert_eq!(rig.window.sheet, Some(Sheet::Chain));
    rig.click("Add .irs / .wav…");
    assert_eq!(rig.window.chain_actions(), vec![ChainAction::ImportTransient]);
}
