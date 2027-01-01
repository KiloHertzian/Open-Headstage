//! The page of an app where headphones are found and corrected.

use super::*;
use crate::cans::Part;

fn headphone(name: &str, form: Form, here: bool) -> Headphone {
    Headphone {
        name: name.into(),
        form,
        measurer: "Example Lab".into(),
        device: "GRAS 45".into(),
        here,
    }
}

fn all() -> Vec<Headphone> {
    let mut all = vec![
        headphone("Aria 300", Form::OverEar, true),
        headphone("Aria 300", Form::InEar, false),
        headphone("Bud 2", Form::Earbud, false),
        headphone(
            "Meadow with a name that is much longer than any row in the list of a small window \
             can ever hold",
            Form::OverEar,
            true,
        ),
    ];
    all[3].measurer = "Somebody whose own name is just as long as that of the headphone".into();
    all.extend((0..46).map(|i| headphone(&format!("Row {i}"), Form::InEar, i % 3 == 0)));
    all
}

fn empty() -> Headphones {
    Headphones {
        listed: 8054,
        corrected: true,
        licence: "Permission is hereby granted, free of charge, to any person. "
            .repeat(40)
            .into(),
        ..Headphones::default()
    }
}

fn picked() -> Headphones {
    let target = |name: &str, warning: Option<&str>| Target {
        name: name.into(),
        credit: "Made by a lab with a long name, published under CC BY 4.0.".into(),
        warning: warning.map(Into::into),
    };
    Headphones {
        on: true,
        picked: Some(all().remove(0)),
        curve: (0..200).map(|i| (i as f32 * 0.05).sin() * 5.0).collect(),
        level_change_db: -5.3,
        targets: Arc::new([
            target(
                "In-ear target",
                Some("Made for in-ear headphones, so it will sound wrong."),
            ),
            target("My own", None),
        ]),
        stored_bytes: 41_200,
        ..empty()
    }
}

/// The sound goes to another output now.
fn resting() -> Headphones {
    Headphones {
        elsewhere: true,
        ..picked()
    }
}

fn asking() -> Headphones {
    Headphones {
        import: Some(Import {
            name: "My target".into(),
            devices: (0..9).map(|i| format!("Device {i}")).collect(),
        }),
        ..picked()
    }
}

fn model(h: Headphones) -> Model {
    let mut m = app::model();
    m.app.as_mut().unwrap().headphones = Some(h);
    m
}

const FAILED: &str = "Could not download Bud 2: no connection. Your choice stays as it was. \
                      Check the network and pick it again.";

fn states() -> Vec<(&'static str, Headphones)> {
    let long = all().remove(3);
    vec![
        ("empty", empty()),
        ("picked", picked()),
        (
            "off again",
            Headphones {
                on: false,
                ..picked()
            },
        ),
        (
            "failed first",
            Headphones {
                error: Some(FAILED.into()),
                ..empty()
            },
        ),
        (
            "everything at once",
            Headphones {
                picked: Some(long.clone()),
                downloading: Some(long.name.clone()),
                error: Some(FAILED.into()),
                target: Some(0),
                level_change_db: 1.0,
                corrected: false,
                ..picked()
            },
        ),
        (
            "no measurement",
            Headphones {
                no_targets: Some(
                    "There is no measurement of this headphone, only the finished correction. So \
                     no other target can be chosen."
                        .into(),
                ),
                curve: Arc::new([]),
                ..picked()
            },
        ),
        ("import", asking()),
        ("unplugged", resting()),
        (
            "unplugged, everything at once",
            Headphones {
                error: Some(FAILED.into()),
                target: Some(0),
                corrected: false,
                ..resting()
            },
        ),
    ]
}

impl Rig {
    fn page(&self) -> &Headphones {
        self.model
            .app
            .as_ref()
            .unwrap()
            .headphones
            .as_ref()
            .unwrap()
    }

    fn page_mut(&mut self) -> &mut Headphones {
        self.model
            .app
            .as_mut()
            .unwrap()
            .headphones
            .as_mut()
            .unwrap()
    }

    fn done(&mut self) -> Vec<HeadphoneAction> {
        std::mem::take(&mut self.cans)
    }

    /// Clicks and returns only what the page reported.
    fn tap(&mut self, name: &str) -> Vec<HeadphoneAction> {
        self.done();
        // As in life, the pointer is there before the button goes down. A jump would be a drag.
        self.frame(vec![Event::PointerMoved(self.at(name))]);
        let out = self.click(name);
        assert!(out.is_empty(), "{name}: {out:?}");
        self.done()
    }

    /// Goes there with the Tab key; the page follows.
    fn tab_to(&mut self, name: &str) {
        for _ in 0..70 {
            self.press(Key::Tab);
            self.frames(30);
            let id = self.ctx.memory(|m| m.focused());
            if id == Some(self.spot(name).id) {
                let spot = self.spot(name);
                assert!(!spot.cut, "{name} is out of sight: {spot:?}");
                return;
            }
        }
        panic!("the Tab key does not reach {name}");
    }

    /// What a host does with a search.
    fn answer(&mut self) {
        for action in self.done() {
            if let HeadphoneAction::Search(text) = action {
                let word = text.trim().to_lowercase();
                let fits = |h: &Headphone| h.name.to_lowercase().contains(&word);
                let found = all().into_iter().filter(|h| !word.is_empty() && fits(h));
                self.page_mut().found = found.collect();
                self.page_mut().searched = text;
            }
        }
        self.frames(2);
    }

    fn search(&mut self, text: &str) {
        self.click("Search");
        self.typed(text);
        self.frames(2);
        self.answer();
    }

    /// What a host does once the download is there.
    fn arrive(&mut self, one: Headphone) {
        let old = self.page().clone();
        *self.page_mut() = Headphones {
            picked: Some(Headphone { here: true, ..one }),
            searched: old.searched,
            found: old.found,
            ..picked()
        };
        self.frames(3);
    }
}

fn open(size: [f32; 2], h: Headphones) -> Rig {
    let mut r = Rig::sized(View::Seat, model(h), size, 1.0);
    r.click("Headphones");
    assert_eq!(r.window.sheet, Some(Sheet::Headphones));
    r
}

const BOTH: [[f32; 2]; 2] = [LEAST_SIZE, DEFAULT_SIZE];

#[test]
fn nothing_overlaps_or_leaves_the_window() {
    for (state, h) in states() {
        for size in SIZES {
            for view in View::ALL {
                let r = Rig::sized(view, model(h.clone()), size, 1.0);
                r.check(&format!("{state}, {view:?}, {size:?}"));
                assert!(r.spots().iter().any(|s| s.name == "Headphones"), "{view:?}");
                if view != View::Ears {
                    let row = r.spot("Headphones");
                    assert!(!row.cut, "{state}, {view:?}, {size:?}: out of sight");
                }
            }
            for scale in [1.0, 1.5] {
                for part in [Part::Main, Part::Targets, Part::Licence, Part::Remove] {
                    let what = format!("{state}, {part:?}, {size:?} x {scale}");
                    let mut r = Rig::sized(View::Seat, model(h.clone()), size, scale);
                    r.window.sheet = Some(Sheet::Headphones);
                    r.window.cans.part = part;
                    r.frames(3);
                    r.check(&what);
                    r.window.cans.part = Part::Main;
                    for text in ["a", "meadow", "no such thing"] {
                        r.window.cans.text = text.into();
                        r.cans.push(HeadphoneAction::Search(text.into()));
                        r.answer();
                        r.check(&format!("{what}, {text:?}"));
                    }
                }
            }
        }
    }
}

#[test]
fn the_row_says_what_is_corrected() {
    let row = |h: Headphones, words: &str| {
        for view in View::ALL {
            let r = Rig::new(view, model(h.clone()));
            assert!(r.says(words), "{view:?}: {words}");
        }
    };
    row(empty(), "No correction");
    row(picked(), "Aria 300");
    row(
        Headphones {
            on: false,
            ..picked()
        },
        "No correction",
    );
    let coming = Headphones {
        downloading: Some("Bud 2".into()),
        ..empty()
    };
    row(coming, "Downloading");
    // Without it, the window is as it was.
    let r = Rig::new(View::Seat, app::model());
    assert!(!r.spots().iter().any(|s| s.name == "Headphones"));
}

#[test]
fn typing_searches_at_once_and_a_click_picks() {
    for size in BOTH {
        let mut r = open(size, empty());
        assert!(r.says("Search 8,054 headphones"));
        assert!(r.done().is_empty(), "opening the page asks for nothing");
        assert!(r.tap("Search").is_empty());
        r.typed("ar");
        r.typed("ia");
        let asked = ["ar", "aria"].map(|s| HeadphoneAction::Search(s.into()));
        assert_eq!(r.cans, asked);
        assert!(!r.says("Nothing found"), "the answer is not there yet");
        r.answer();
        assert!(r.says("Over-ear, measured by Example Lab on GRAS 45"));
        assert!(r.says("In-ear, measured by Example Lab on GRAS 45"));
        assert!(r.says("On this computer"));
        // Both have the same name.
        let second = r
            .spots()
            .iter()
            .rfind(|s| s.name == "Aria 300")
            .unwrap()
            .rect;
        r.click_at(second.center());
        r.rest();
        assert_eq!(r.done(), [HeadphoneAction::Pick(1)]);
        assert_eq!(r.window.cans.text, "aria", "until it is there");
        // On its way, then in use: the field is empty again.
        r.page_mut().downloading = Some("Aria 300".into());
        r.frames(3);
        assert!(r.says("Downloading the correction for Aria 300"));
        assert!(r.done().is_empty());
        r.arrive(all().remove(1));
        assert_eq!(r.done(), [HeadphoneAction::Search(String::new())]);
        assert!(r.window.cans.text.is_empty() && r.says("In use"));
    }
}

#[test]
fn a_failed_download_says_why_and_changes_nothing() {
    for size in BOTH {
        let mut r = open(size, picked());
        r.search("bud");
        assert_eq!(r.tap("Bud 2"), [HeadphoneAction::Pick(0)]);
        r.page_mut().error = Some(FAILED.into());
        r.frames(3);
        assert!(r.says(FAILED), "{size:?}");
        assert!(r.done().is_empty());
        assert_eq!(r.window.cans.text, "bud", "to try once more");
        assert_eq!(r.tap("Bud 2"), [HeadphoneAction::Pick(0)]);
    }
}

#[test]
fn the_keyboard_is_enough() {
    for size in BOTH {
        let mut r = open(size, empty());
        // With nothing picked, this leads to the search.
        assert!(r.tap("Correct my headphones").is_empty());
        r.typed("row");
        r.answer();
        r.press(Key::ArrowUp);
        for _ in 0..9 {
            r.press(Key::ArrowDown);
        }
        r.press(Key::ArrowUp);
        // The list follows.
        r.frames(30);
        let row = r.spot("Row 8");
        assert!(!row.cut, "{size:?}: {row:?}");
        assert!(r.done().is_empty());
        r.press(Key::Enter);
        assert_eq!(r.done(), [HeadphoneAction::Pick(8)]);
        // New words start at the top, and Enter waits for their results.
        r.typed(" 4");
        r.press(Key::Enter);
        assert_eq!(r.cans, [HeadphoneAction::Search("row 4".into())]);
        r.answer();
        assert_eq!(r.done(), [HeadphoneAction::Pick(0)]);
        // Escape empties the field, then closes.
        r.press(Key::Escape);
        assert_eq!(r.done(), [HeadphoneAction::Search(String::new())]);
        r.frames(3);
        assert_eq!(r.window.sheet, Some(Sheet::Headphones));
        r.typed("b");
        assert_eq!(r.window.cans.text, "b", "the cursor stays");
        r.press(Key::Escape);
        r.frames(2);
        r.press(Key::Escape);
        r.frames(2);
        assert_eq!(r.window.sheet, None);
    }
    // Enter with nothing found, or nothing typed, does nothing.
    let mut r = open(DEFAULT_SIZE, empty());
    r.search("xyz");
    r.press(Key::Enter);
    r.frames(3);
    assert!(r.done().is_empty());
    assert!(r.says("Nothing found for \"xyz\". Try a shorter name"));
    assert!(
        r.tap("Clear")
            .contains(&HeadphoneAction::Search(String::new()))
    );
    r.press(Key::Enter);
    r.frames(3);
    assert!(r.done().is_empty());
}

/// Every control can be reached with the Tab key alone.
#[test]
fn tab_reaches_everything() {
    for size in BOTH {
        for (state, h) in states() {
            let mut r = open(size, h);
            r.click_at(pos2(5.0, r.size[1] - 5.0));
            let mut seen = std::collections::HashSet::new();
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
fn the_two_choices_do_what_they_say() {
    let none = "None, my headphones or amp already correct this";
    let mut r = open(DEFAULT_SIZE, picked());
    assert!(
        r.tap("Correct my headphones").is_empty(),
        "it is already so"
    );
    assert_eq!(r.tap(none), [HeadphoneAction::None]);
    r.page_mut().on = false;
    r.frames(3);
    assert!(r.tap(none).is_empty());
    let gone = ["Corrected", "Not corrected", "Target", "Download again"];
    assert!(!r.spots().iter().any(|s| gone.contains(&s.name.as_str())));
    assert_eq!(r.tap("Correct my headphones"), [HeadphoneAction::Use]);
    // So does the headphone itself.
    assert_eq!(r.tap("Aria 300"), [HeadphoneAction::Use]);
}

#[test]
fn the_switch_and_the_target() {
    let mut r = open(DEFAULT_SIZE, picked());
    assert!(r.says("Both equally loud. Everything is 5.3 dB quieter than with no correction."));
    assert!(r.tap("Corrected").is_empty());
    assert_eq!(r.tap("Not corrected"), [HeadphoneAction::Compare(false)]);
    r.page_mut().corrected = false;
    r.frames(3);
    assert_eq!(r.tap("Corrected"), [HeadphoneAction::Compare(true)]);

    assert!(r.tap("Target").is_empty());
    assert!(r.says("No over-ear target comes with the app"));
    assert!(r.says("CC BY 4.0") && r.says("so it will sound wrong"));
    assert_eq!(
        r.tap("In-ear target"),
        [HeadphoneAction::ChooseTarget(Some(0))]
    );
    r.page_mut().target = Some(0);
    r.frames(3);
    assert!(r.says("so it will sound wrong"), "also after it is chosen");
    r.tap("Target");
    assert_eq!(r.tap("AutoEq's own"), [HeadphoneAction::ChooseTarget(None)]);
    r.tap("Target");
    assert_eq!(r.tap("Import from a file"), [HeadphoneAction::ImportTarget]);
    r.press(Key::Escape);
    r.frames(2);
    assert_eq!(r.window.cans.part, Part::Main);
    assert_eq!(r.window.sheet, Some(Sheet::Headphones));

    let why = "There is no measurement.";
    r.page_mut().no_targets = Some(why.into());
    r.frames(3);
    assert!(r.says(why) && !r.spots().iter().any(|s| s.name == "Target"));
    r.page_mut().no_targets = None;
    r.page_mut().picked = Some(all().remove(1));
    r.frames(3);
    r.tap("Target");
    assert!(!r.says("No over-ear target"), "this one is in-ear");
}

#[test]
fn a_correction_that_rests_is_not_shown_as_playing() {
    const LOUD: &str = "at the same loudness";
    const ALSO: &str = "with your headphone correction";
    let unplugged = |h: Headphones| {
        let mut m = model(h);
        let app = m.app.as_mut().unwrap();
        app.room = RoomState::NoHeadphones;
        app.only_with = Some("Studio Headphones Analog Stereo".into());
        m
    };
    for corrected in [true, false] {
        for size in SIZES {
            for view in View::ALL {
                let h = Headphones {
                    corrected,
                    ..resting()
                };
                let mut r = Rig::sized(view, unplugged(h), size, 1.0);
                assert!(r.says("without your headphone correction") && !r.says(LOUD));
                assert!(r.says("Not used now") && !r.says("Aria 300"));
                r.click("Headphones");
                assert!(r.says("Not used now: your headphones are unplugged."));
                assert!(!r.says("In use") && !r.says("equally loud"));
                let switch = ["Corrected", "Not corrected"];
                assert!(!r.spots().iter().any(|s| switch.contains(&s.name.as_str())));
                // They are there, but the sound was sent to another output.
                r.model.app.as_mut().unwrap().only_with_index = Some(1);
                r.frames(3);
                assert!(r.says("Not used now: the sound goes to another output"));
                // Plugged in again.
                r.page_mut().elsewhere = false;
                r.frames(3);
                assert!(r.says("In use") && !r.says("goes to another output"));
                // A lower window has to be scrolled for it.
                assert!(r.says("Both equally loud") || size != DEFAULT_SIZE);
                assert!(!r.says("Not used now"));
                assert!(r.says(LOUD));
                assert_eq!(r.says(ALSO), corrected, "the original sound has it too");
            }
        }
    }
    // Nothing rests where nothing is corrected.
    let off = Headphones {
        on: false,
        ..resting()
    };
    for h in [off, empty()] {
        let r = Rig::new(View::Seat, unplugged(h));
        assert!(r.says("No correction") && r.says(LOUD));
        assert!(!r.says("Not used now") && !r.says(ALSO));
    }
    // Without a room, the sound does not pass "as it is" either.
    let mut m = model(picked());
    m.room = None;
    assert!(Rig::new(View::Seat, m).says(ALSO));
}

#[test]
fn an_opened_target_asks_what_it_does_not_say() {
    for size in [DEFAULT_SIZE, [900.0, 1050.0]] {
        let mut r = open(size, asking());
        assert!(!r.spots().iter().any(|s| s.name == "Use this target"));
        assert!(r.tap("Device 3").is_empty());
        let done = |form| HeadphoneAction::FinishImport { device: 3, form };
        assert_eq!(r.tap("Use this target"), [done(Form::OverEar)]);
        r.tap("Earbud");
        assert_eq!(r.tap("Use this target"), [done(Form::Earbud)]);
        assert_eq!(r.tap("Cancel"), [HeadphoneAction::CancelImport]);
        r.page_mut().import = None;
        r.frames(3);
        *r.page_mut() = asking();
        r.frames(3);
        assert!(!r.says("Use this target"), "the next file starts afresh");
    }
}

#[test]
fn removing_asks_once_more() {
    for size in SIZES {
        let mut r = open(size, picked());
        // In a small window the buttons are further down.
        r.tab_to("Remove downloads (42 kB)");
        r.press(Key::Enter);
        r.frames(3);
        assert!(r.says("Remove all downloads and your choice?"));
        r.press(Key::Enter);
        r.frames(3);
        assert!(
            r.done().is_empty() && r.says("Remove downloads"),
            "{size:?}: kept"
        );
        r.tap("Remove downloads (42 kB)");
        let spot = r.spot("Remove");
        assert!(!spot.cut, "{size:?}: {spot:?}");
        assert_eq!(r.tap("Remove"), [HeadphoneAction::RemoveDownloads]);
        *r.page_mut() = empty();
        r.frames(3);
        assert!(!r.says("Remove"), "{size:?}: nothing is left to remove");
    }
    let mut r = open(DEFAULT_SIZE, picked());
    assert_eq!(r.tap("Download again"), [HeadphoneAction::Refresh]);
    r.page_mut().downloading = Some("Aria 300".into());
    r.frames(3);
    assert!(!r.says("Download again") && !r.says("Remove downloads"));
}

#[test]
fn whose_work_it_is_can_be_read() {
    let mut r = open(DEFAULT_SIZE, picked());
    assert!(r.says("AutoEq by Jaakko Pasanen (MIT)"));
    assert!(r.says("Measured by Example Lab."));
    assert!(r.says("Downloads come from GitHub, when you pick a headphone."));
    r.tap("Licence");
    assert!(r.says("Permission is hereby granted"));
    r.tap("Back");
    assert!(r.says("Search 8,054 headphones"));
}

#[test]
fn leaving_the_page_forgets_what_was_typed() {
    let mut r = open(DEFAULT_SIZE, empty());
    r.search("bud");
    assert_eq!(r.tap("Done"), [HeadphoneAction::Search(String::new())]);
    assert_eq!(r.window.sheet, None);
    r.frames(5);
    assert!(r.done().is_empty(), "said once");
    r.click("Headphones");
    assert!(r.window.cans.text.is_empty());
}

#[test]
fn an_open_page_costs_nothing() {
    for (state, h) in states() {
        let mut r = open(DEFAULT_SIZE, h);
        r.frames(60);
        assert_eq!(r.again, Duration::MAX, "{state}");
        r.search("a");
        r.frames(60);
        assert_eq!(
            r.again,
            Duration::MAX,
            "{state}, with the cursor in the field"
        );
    }
}

#[test]
fn odd_numbers_are_harmless() {
    let odd = Headphones {
        curve: Arc::new([f32::NAN, f32::INFINITY, 900.0]),
        level_change_db: f32::NAN,
        target: Some(99),
        ..picked()
    };
    for curve in [odd.curve.clone(), Arc::new([1.0]), Arc::new([])] {
        let r = open(
            DEFAULT_SIZE,
            Headphones {
                curve,
                ..odd.clone()
            },
        );
        r.check("odd");
        assert!(r.says("as loud as with no correction") && r.says("AutoEq's own"));
    }
}

#[test]
fn tips_fit() {
    for h in [picked(), asking()] {
        let spots = open(LEAST_SIZE, h.clone()).spots().to_vec();
        for s in spots.iter().filter(|s| !s.cut && s.name != "Search") {
            let mut r = open(LEAST_SIZE, h.clone());
            r.frame(vec![Event::PointerMoved(pos2(1.0, 1.0))]);
            r.frame(vec![Event::PointerMoved(s.rect.center())]);
            r.frames(45);
            let window = Rect::from_min_size(Pos2::ZERO, r.size.into());
            let shown = r.tip(&s.tip).expect(&s.tip);
            assert!(window.contains_rect(shown), "{}: {shown}", s.name);
        }
    }
}
