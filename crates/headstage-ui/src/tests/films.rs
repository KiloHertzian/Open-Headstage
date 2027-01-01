//! The row and the page of an app for films in 5.1 and 7.1.

use super::*;
use crate::side::QUIETEST;
use std::collections::HashSet;

const ONE: &str = "Film room 1 (7.1)";
const TWO: &str = "Film room 2 (7.1)";
const FOLDER: &str = "~/.local/share/example/film-rooms";
const OFF: &str = "The room is off: you hear a plain stereo mix.";

fn rooms() -> Arc<[Room]> {
    let room = |name: &str| Room {
        name: name.into(),
        credit: Some("Made by a lab with a long name, published under CC BY 4.0.".into()),
        width_m: Some(5.6),
        depth_m: Some(6.9),
        height_m: Some(2.5),
        note: Some("The speakers stood at 0, 30, 100 and 145 degrees.".into()),
        ..Room::default()
    };
    Arc::new([room(ONE), room(TWO)])
}

fn idle() -> Films {
    let help = |player: &str, text: &str| PlayerHelp {
        player: player.into(),
        text: text.into(),
    };
    Films {
        rooms: rooms(),
        room: Some(0),
        folder: FOLDER.into(),
        help: Arc::new([
            help("VLC", "Choose the films output in the Audio menu."),
            help("mpv", "Name the films output and ask for 7.1."),
            help("Jellyfin Media Player", "Choose the films output and 7.1."),
        ]),
        ..Films::default()
    }
}

fn playing(channels: Option<u32>) -> Films {
    Films {
        playing: Some(Player {
            name: "VLC".into(),
            channels,
        }),
        levels: [0.5, 0.2, 0.7, 0.1, 0.02, 0.3, 0.004],
        bass: 0.4,
        ..idle()
    }
}

fn no_rooms() -> Films {
    Films {
        rooms: Arc::new([]),
        room: None,
        ..idle()
    }
}

/// Every name and text as long as they might come.
fn long() -> Films {
    let mut films = playing(Some(8));
    let mut all = rooms().to_vec();
    all[0].name = "A film room with a name that is much longer than any row of the list".into();
    all.extend(all.clone());
    films.rooms = all.into();
    films.playing = Some(Player {
        name: "A player whose own name is longer than the picture of the room is wide".into(),
        channels: Some(8),
    });
    films.folder = "/a/folder/with/a/long/name".repeat(5);
    films.help = films
        .help
        .iter()
        .map(|h| PlayerHelp {
            text: format!("{} ", h.text).repeat(6),
            ..h.clone()
        })
        .collect();
    films
}

fn quad() -> Films {
    Films {
        angles_deg: [-45.0, 45.0, 0.0, -90.0, 90.0, -135.0, 135.0],
        ..playing(Some(8))
    }
}

fn states() -> Vec<(&'static str, Films)> {
    vec![
        ("idle", idle()),
        ("7.1", playing(Some(8))),
        ("5.1", playing(Some(6))),
        ("no rooms", no_rooms()),
        ("quad", quad()),
        ("long", long()),
        (
            "nothing loaded",
            Films {
                room: None,
                ..playing(Some(8))
            },
        ),
    ]
}

/// An app with films, and with the headphones too: the most there is in the side column.
fn model(films: Films) -> Model {
    let mut m = app::model();
    let app = m.app.as_mut().unwrap();
    app.films = Some(films);
    app.headphones = Some(Headphones {
        listed: 8054,
        ..Headphones::default()
    });
    m
}

fn off(films: Films, why: RoomState) -> Model {
    let mut m = model(films);
    m.headphones_only = true;
    m.app.as_mut().unwrap().room = why;
    m
}

impl Rig {
    fn film_page(&mut self) -> &mut Films {
        self.model.app.as_mut().unwrap().films.as_mut().unwrap()
    }

    fn chosen(&mut self) -> Vec<FilmAction> {
        std::mem::take(&mut self.films)
    }

    /// Goes there with the Tab key; the page follows.
    fn tab_to_film(&mut self, name: &str) {
        for _ in 0..70 {
            self.press(Key::Tab);
            self.frames(30);
            if self.ctx.memory(|m| m.focused()) == Some(self.spot(name).id) {
                let spot = self.spot(name);
                assert!(!spot.cut, "{name} is out of sight: {spot:?}");
                return;
            }
        }
        panic!("the Tab key does not reach {name}");
    }
}

fn open(size: [f32; 2], m: Model) -> Rig {
    let mut r = Rig::sized(View::Seat, m, size, 1.0);
    r.click("Films");
    assert_eq!(r.window.sheet, Some(Sheet::Films));
    r
}

const BOTH: [[f32; 2]; 2] = [LEAST_SIZE, DEFAULT_SIZE];

#[test]
fn nothing_overlaps_or_leaves_the_window() {
    let mut all: Vec<(&str, Model)> = states().into_iter().map(|(n, f)| (n, model(f))).collect();
    all.push(("off", off(playing(Some(8)), RoomState::ByHand)));
    all.push(("off for Steam", off(long(), RoomState::Steam)));
    // Without the headphones, one row less.
    let mut alone = model(playing(Some(6)));
    alone.app.as_mut().unwrap().headphones = None;
    all.push(("films alone", alone));
    for (state, m) in all {
        for size in SIZES {
            for view in View::ALL {
                let r = Rig::sized(view, m.clone(), size, 1.0);
                r.check(&format!("{state}, {view:?}, {size:?}"));
                let row = r.spot("Films");
                if view != View::Ears {
                    assert!(!row.cut, "{state}, {view:?}, {size:?}: out of sight");
                }
            }
            for scale in [1.0, 1.5] {
                let what = format!("{state}, page, {size:?} x {scale}");
                let mut r = Rig::sized(View::Seat, m.clone(), size, scale);
                r.window.sheet = Some(Sheet::Films);
                r.frames(3);
                r.check(&what);
                // Further down. The pointer lies on the page and never rests, so that no tip
                // comes in between.
                let inside = pos2(size[0] * 0.3, size[1] * 0.5);
                for step in 0..4 {
                    r.frame(vec![Event::PointerMoved(inside), wheel(-6.0)]);
                    for i in 0..30 {
                        let at = inside + vec2((i % 2) as f32 * 3.0, 0.0);
                        r.frame(vec![Event::PointerMoved(at)]);
                    }
                    r.check(&format!("{what}, scrolled {step}"));
                }
            }
        }
    }
}

#[test]
fn the_row_says_what_films_do() {
    let row = |films: Films, words: &str| {
        for view in View::ALL {
            let r = Rig::new(view, model(films.clone()));
            assert!(r.says("Films") && r.says(words), "{view:?}: {words}");
        }
    };
    row(idle(), "Ready");
    row(playing(Some(6)), "Playing 5.1");
    row(playing(Some(8)), "Playing 7.1");
    row(playing(Some(3)), "Playing");
    row(playing(None), "Playing");
    row(no_rooms(), "No film rooms");
    // Without films, and in a plugin, there is no row.
    for m in [app::model(), super::model()] {
        for view in View::ALL {
            let r = Rig::new(view, m.clone());
            assert!(!r.spots().iter().any(|s| s.name == "Films"), "{view:?}");
        }
    }
}

#[test]
fn the_page_says_how_and_what_plays() {
    let mut r = open(DEFAULT_SIZE, model(idle()));
    for words in [
        "Films in 5.1 and 7.1",
        "Pick \"Open Headstage films (7.1)\" as the sound output in your player.",
        "Nothing is playing here yet",
        "Film room",
        "5.6 m wide, 6.9 m deep, 2.5 m high",
        "In use",
        "How to set your player",
        "Jellyfin Media Player",
        "Name the films output and ask for 7.1.",
        "Height channels are not decoded. The bass channel plays through both front speakers.",
        "The speakers stood at 0, 30, 100 and 145 degrees.",
        "CC BY 4.0",
        "Front left",
        "Centre",
        "Side left",
        "Back right",
        "Bass",
    ] {
        assert!(r.says(words), "{words}");
    }
    assert!(!r.says(OFF) && !r.says("No film room"));
    for (channels, words) in [
        (Some(8), "VLC is playing, 8 channels"),
        (Some(6), "VLC is playing, 6 channels"),
        (Some(1), "VLC is playing, 1 channel"),
        (None, "VLC is playing"),
    ] {
        *r.film_page() = playing(channels);
        r.frames(3);
        assert!(r.says(words), "{words}");
    }
    r.film_page().help = Arc::new([]);
    r.frames(3);
    assert!(!r.says("How to set your player"));
    assert!(r.chosen().is_empty(), "looking asks for nothing");
    r.click("Done");
    assert_eq!(r.window.sheet, None);
    // The row opens and shuts it.
    r.click("Films");
    r.click("Films");
    assert_eq!(r.window.sheet, None);
}

#[test]
fn the_page_says_when_nobody_hears_the_speakers() {
    for size in BOTH {
        for why in [RoomState::ByHand, RoomState::Steam, RoomState::NoHeadphones] {
            let r = open(size, off(playing(Some(8)), why));
            assert!(r.says(OFF), "{why:?}");
            assert!(r.says(why.words()), "{why:?}: {}", why.words());
        }
        let r = open(
            size,
            model(Films {
                room: None,
                ..idle()
            }),
        );
        assert!(r.says("No film room is loaded: you hear a plain stereo mix."));
        assert!(!r.says("In use") && !r.says(OFF));
        let r = open(size, model(no_rooms()));
        assert!(r.says("films play as a plain stereo mix"));
        assert!(r.says(FOLDER), "where they belong");
        assert!(
            r.says("python3 tools/make_rooms.py --film"),
            "how to make them"
        );
        assert!(!r.says("In use"));
    }
}

/// With the room off, a film is a mix, and only music is the original sound.
#[test]
fn the_line_below_the_pictures_knows_a_film_from_music() {
    let film = "You hear the film in stereo";
    for size in SIZES {
        for why in [RoomState::ByHand, RoomState::Steam] {
            let r = Rig::sized(View::Seat, off(playing(Some(8)), why), size, 1.0);
            assert!(r.says(film) && !r.says("original sound"), "{size:?}");
            let r = Rig::sized(View::Seat, off(idle(), why), size, 1.0);
            assert!(!r.says(film) && r.says("You hear the original sound"));
        }
        let r = Rig::sized(View::Seat, model(playing(Some(8))), size, 1.0);
        assert!(!r.says(film), "the room is on");
    }
}

#[test]
fn a_click_chooses_the_room() {
    for size in BOTH {
        let mut r = open(size, model(idle()));
        r.tab_to_film(TWO);
        let at = r.at(TWO);
        r.frame(vec![Event::PointerMoved(at)]);
        let out = r.click_at(at);
        assert!(out.is_empty(), "not a room for music: {out:?}");
        r.rest();
        assert_eq!(r.chosen(), [FilmAction::ChooseRoom(1)]);
        // What a host does.
        r.film_page().room = Some(1);
        r.frames(3);
        r.click(TWO);
        assert!(r.chosen().is_empty(), "it is already so");
        assert_eq!(r.window.sheet, Some(Sheet::Films));
    }
}

#[test]
fn the_keyboard_is_enough() {
    for size in BOTH {
        let mut r = Rig::sized(View::Seat, model(idle()), size, 1.0);
        r.tab_to_film("Films");
        r.press(Key::Enter);
        r.frames(3);
        assert_eq!(r.window.sheet, Some(Sheet::Films));
        r.tab_to_film(TWO);
        r.press(Key::Enter);
        r.frames(3);
        assert_eq!(r.chosen(), [FilmAction::ChooseRoom(1)]);
        r.tab_to_film(ONE);
        r.press(Key::Space);
        r.frames(3);
        assert!(r.chosen().is_empty(), "it is already so");
        // The texts about the players come into view as the focus passes them.
        let last = "Choose the films output and 7.1.";
        let mut seen = false;
        for _ in 0..40 {
            r.press(Key::Tab);
            r.frames(30);
            seen |= r.says(last);
        }
        assert!(seen, "{size:?}");
        r.press(Key::Escape);
        r.frames(2);
        assert_eq!(r.window.sheet, None);
    }
}

/// Every control can be reached with the Tab key alone.
#[test]
fn tab_reaches_everything() {
    for size in BOTH {
        for (state, films) in states() {
            let mut r = open(size, model(films));
            r.click_at(pos2(5.0, r.size[1] - 5.0));
            let mut seen = HashSet::new();
            for _ in 0..70 {
                r.press(Key::Tab);
                r.frame(vec![]);
                seen.extend(r.ctx.memory(|m| m.focused()));
            }
            for s in r.spots() {
                assert!(seen.contains(&s.id), "{state} {size:?}: {}", s.name);
            }
        }
    }
}

#[test]
fn a_speaker_that_plays_is_lit_and_says_so() {
    let films = Films {
        levels: [0.5, 0.2, 0.7, 0.1, 0.0, 0.3, 0.0],
        ..playing(Some(6))
    };
    let mut r = open(DEFAULT_SIZE, model(films));
    r.frames(3);
    let lit = r.window.films.db.map(|db| db > QUIETEST);
    assert_eq!(lit, [true, true, true, true, false, true, false, true]);
    // The pointer on a cabinet tells where it stands.
    let under = |r: &Rig, name: &str, down: f32| {
        let texts = r.texts();
        let label = texts.iter().find(|t| t.0 == name).expect(name);
        label.1.center() + vec2(0.0, down)
    };
    for (name, down, tip) in [
        (
            "Front left",
            25.0,
            "Front left speaker, 30° to the left, playing",
        ),
        ("Centre", 25.0, "Centre speaker, straight ahead, playing"),
        ("Side right", -20.0, "Side right speaker, 100° to the right"),
    ] {
        let at = under(&r, name, down);
        r.frame(vec![Event::PointerMoved(at)]);
        r.frames(45);
        assert!(r.tip(tip).is_some(), "{tip}: {:?}", r.texts());
    }
}

#[test]
fn levels_cost_nothing_unless_the_page_is_open() {
    let mut r = Rig::new(View::Seat, model(playing(Some(8))));
    r.frames(60);
    assert_eq!(r.again, Duration::MAX);
    r.film_page().levels = [0.9; 7];
    r.frame(vec![]);
    assert_eq!(r.again, Duration::MAX, "the page is shut");
    assert!(!r.window.films_open());

    r.click("Films");
    assert!(r.window.films_open());
    r.frames(120);
    assert_eq!(r.again, Duration::MAX, "nothing moves");
    // Falling meters are drawn, at most 30 times a second.
    r.film_page().levels = [0.0; 7];
    r.film_page().bass = 0.0;
    r.frame(vec![]);
    r.frame(vec![]);
    assert!(r.again < Duration::MAX);
    assert!(r.again >= Duration::from_millis(15), "{:?}", r.again);
    r.frames(600);
    assert_eq!(r.window.films.db, [QUIETEST; 8]);
    assert_eq!(r.again, Duration::MAX, "they lie still");

    // Away from the window, less often still.
    r.focused = false;
    r.film_page().levels = [0.9; 7];
    r.frame(vec![]);
    r.frame(vec![]);
    assert!(r.again >= Duration::from_millis(100), "{:?}", r.again);

    // Shutting the page forgets the levels.
    r.focused = true;
    r.click("Done");
    r.frames(120);
    assert_eq!(r.window.films.db, [QUIETEST; 8]);
    assert_eq!(r.again, Duration::MAX);
}

#[test]
fn odd_numbers_are_harmless() {
    let odd = Films {
        room: Some(99),
        angles_deg: [
            f32::NAN,
            f32::INFINITY,
            900.0,
            -900.0,
            f32::NEG_INFINITY,
            0.0,
            -0.0,
        ],
        levels: [f32::NAN, f32::INFINITY, -1.0, 900.0, 0.0, 1e-30, 1.0],
        bass: f32::NAN,
        ..playing(Some(u32::MAX))
    };
    for size in BOTH {
        let mut r = open(size, model(odd.clone()));
        r.frames(10);
        assert!(!r.says("NaN") && !r.says("inf") && !r.says("In use"));
        assert!(r.window.films.db.iter().all(|db| db.is_finite()));
    }
}

#[test]
fn tips_fit() {
    let spots = open(LEAST_SIZE, model(long())).spots().to_vec();
    for s in spots.iter().filter(|s| !s.cut) {
        let mut r = open(LEAST_SIZE, model(long()));
        r.frame(vec![Event::PointerMoved(pos2(1.0, 1.0))]);
        r.frame(vec![Event::PointerMoved(s.rect.center())]);
        r.frames(45);
        let window = Rect::from_min_size(Pos2::ZERO, r.size.into());
        let shown = r.tip(&s.tip).expect(&s.tip);
        assert!(window.contains_rect(shown), "{}: {shown}", s.name);
    }
}
