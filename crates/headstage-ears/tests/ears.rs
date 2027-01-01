//! What a listener and a program can count on when the ears of a room are exchanged.

use headstage_core::Irs;
use headstage_ears::{
    CREDIT, Difference, Ear, EarsError, FILM_ANGLES, Head, LICENCES, LIMIT_DB, apply, apply_stereo,
    difference,
};

const RATE: f64 = 48_000.0;
const HEADS: [Head; 3] = [Head::Ku100, Head::Kemar, Head::CortexMk2];
const EARLY: usize = 2048;

/// The same numbers each time, between -1 and 1.
fn noise(seed: u32, length: usize) -> Vec<f32> {
    let mut state = seed.wrapping_mul(2_654_435_761) | 1;
    (0..length)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as f32 / u32::MAX as f32 * 2.0 - 1.0
        })
        .collect()
}

/// A click at sample 24 at the near ear and 14 samples later, softer, at the far ear; then a noisy
/// decay.
fn room(length: usize) -> Irs {
    let path = |seed, at: usize, gain: f32| {
        let mut path = noise(seed, length);
        for (i, value) in path.iter_mut().enumerate() {
            *value *= if i > at + 200 {
                0.05 * (-(i as f32) / 3000.0).exp()
            } else {
                0.0
            };
        }
        path[at] = gain;
        path
    };
    Irs {
        ll: path(1, 24, 1.0),
        lr: path(2, 38, 0.5),
        rl: path(3, 38, 0.5),
        rr: path(4, 24, 1.0),
    }
}

/// Clicks only.
fn clicks(speakers: usize) -> Vec<[Vec<f32>; 2]> {
    let mut click = vec![0.0; 4096];
    click[100] = 1.0;
    vec![[click.clone(), click]; speakers]
}

fn bits(path: &[f32]) -> Vec<u32> {
    path.iter().map(|sample| sample.to_bits()).collect()
}

fn all_bits(irs: &Irs) -> [Vec<u32>; 4] {
    [bits(&irs.ll), bits(&irs.lr), bits(&irs.rl), bits(&irs.rr)]
}

/// Gain (dB) and phase at a frequency.
fn response(path: &[f32], hz: f64) -> (f64, f64) {
    let (mut re, mut im) = (0.0, 0.0);
    for (i, &value) in path.iter().enumerate() {
        let turn = -2.0 * std::f64::consts::PI * hz * i as f64 / RATE;
        re += f64::from(value) * turn.cos();
        im += f64::from(value) * turn.sin();
    }
    (10.0 * (re * re + im * im).log10(), im.atan2(re))
}

/// How many microseconds later 200 Hz to 1.5 kHz arrives in `second`, from the best match.
fn later(first: &[f32], second: &[f32]) -> f64 {
    let bands: Vec<_> = (0..=26)
        .map(|i| {
            let hz = 200.0 + 50.0 * f64::from(i);
            let ((a, p), (b, q)) = (response(first, hz), response(second, hz));
            (hz, 10f64.powf((a + b) / 20.0), q - p)
        })
        .collect();
    let matching = |time: f64| -> f64 {
        (bands.iter())
            .map(|(hz, both, turn)| both * (turn + 2.0 * std::f64::consts::PI * hz * time).cos())
            .sum()
    };
    (-10_000..=10_000)
        .map(|i| f64::from(i) * 1e-7)
        .max_by(|&a, &b| matching(a).total_cmp(&matching(b)))
        .unwrap()
        * 1e6
}

#[test]
fn recorded_changes_no_bit() {
    let odd = || {
        let mut odd = room(5000);
        odd.ll[7] = -0.0;
        odd.lr[9] = f32::MIN_POSITIVE / 2.0;
        odd
    };
    for head in HEADS {
        let mut irs = odd();
        apply_stereo(&mut irs, 30.0, RATE, head, None).unwrap();
        assert_eq!(all_bits(&irs), all_bits(&odd()));
        let mut paths = [[odd().ll, odd().lr]];
        apply(&mut paths, &[30.0], RATE, head, None).unwrap();
        assert_eq!(
            paths[0].each_ref().map(|path| bits(path)),
            [odd().ll, odd().lr].map(|p| bits(&p))
        );
        // Not even with arguments that make no sense otherwise.
        apply_stereo(&mut irs, 999.0, 1.0, head, None).unwrap();
        assert_eq!(all_bits(&irs), all_bits(&odd()));
    }
}

#[test]
fn the_late_sound_keeps_every_bit() {
    let before = room(9000);
    for head in HEADS {
        for ear in Ear::all() {
            let mut after = room(9000);
            apply_stereo(&mut after, 30.0, RATE, head, Some(ear)).unwrap();
            for (a, b) in [
                (&after.ll, &before.ll),
                (&after.lr, &before.lr),
                (&after.rl, &before.rl),
                (&after.rr, &before.rr),
            ] {
                assert_eq!(a.len(), b.len());
                assert_eq!(bits(&a[EARLY..]), bits(&b[EARLY..]));
                assert!(a[..EARLY] != b[..EARLY], "{head:?} {}: no change", ear.id());
            }
        }
    }
}

/// Sound 25 ms into the room is exchanged as fully as the first sound.
#[test]
fn the_exchange_lasts_as_long_as_told() {
    for head in HEADS {
        for ear in Ear::all() {
            let [first, later] = [100, 1200].map(|at| {
                let mut click = vec![0.0; 4096];
                click[at] = 1.0;
                let mut paths = [[click.clone(), click]];
                apply(&mut paths, &[30.0], RATE, head, Some(ear)).unwrap();
                paths[0]
                    .each_ref()
                    .map(|path| path[at - 50..][..500].to_vec())
            });
            for (a, b) in first.iter().flatten().zip(later.iter().flatten()) {
                assert!((a - b).abs() < 1e-5, "{head:?} {}: {a} {b}", ear.id());
            }
        }
    }
}

/// The limit is 9 dB, and there are ears that reach it.
#[test]
fn the_limit_is_nine_db() {
    let most = (HEADS.into_iter())
        .flat_map(|head| Ear::all().map(move |ear| difference(head, ear, 30.0).unwrap()))
        .flat_map(|change| change.db.into_iter().flatten())
        .fold(0.0f32, |most, db| most.max(db.abs()));
    assert_eq!(most, 9.0);
}

/// A slow tone in place of the room: the join must not show as a jump.
#[test]
fn the_join_has_no_step() {
    let tone: Vec<f32> = (0..6000).map(|i| (0.02 * i as f32).sin()).collect();
    let steepest = 0.02;
    for head in HEADS {
        for ear in Ear::all() {
            let mut paths = [[tone.clone(), tone.clone()], [tone.clone(), tone.clone()]];
            apply(&mut paths, &[30.0, -30.0], RATE, head, Some(ear)).unwrap();
            for path in paths.iter().flatten() {
                // Not at the start, where the tone itself begins.
                for (i, pair) in path.windows(2).enumerate().skip(600) {
                    let step = (pair[1] - pair[0]).abs();
                    assert!(
                        step < 1.5 * steepest,
                        "{head:?} {} at {i}: {step}",
                        ear.id()
                    );
                }
            }
        }
    }
}

#[test]
fn levels_change_as_told_and_within_the_limit() {
    for head in HEADS {
        for ear in Ear::all() {
            for angle in [30.0f32, -33.0, 0.0, 77.0] {
                let wanted = difference(head, ear, angle).unwrap();
                let mut paths = clicks(1);
                apply(&mut paths, &[angle], RATE, head, Some(ear)).unwrap();
                for (path, wanted) in paths[0].iter().zip(&wanted.db) {
                    assert!(wanted.iter().all(|db| db.abs() <= LIMIT_DB));
                    for (hz, db) in Difference::hz().zip(wanted) {
                        let got = response(path, hz.into()).0 as f32;
                        assert!(got.abs() < LIMIT_DB + 0.5, "{hz}: {got}");
                        // Above, moving by a part of a sample costs some treble.
                        if hz < 14_000.0 {
                            let id = ear.id();
                            assert!(
                                (got - db).abs() < 1.0,
                                "{head:?} {id} {angle} {hz}: {got} not {db}"
                            );
                        }
                    }
                    assert!(response(path, 50.0).0.abs() < 0.5);
                }
            }
        }
    }
}

#[test]
fn the_time_between_the_ears_changes_as_told() {
    for head in HEADS {
        for ear in Ear::all() {
            for angle in [30.0, -30.0, 10.0, 60.0] {
                let wanted = difference(head, ear, angle).unwrap().right_later;
                let mut paths = clicks(1);
                apply(&mut paths, &[angle], RATE, head, Some(ear)).unwrap();
                let got = later(&paths[0][0], &paths[0][1]);
                let id = ear.id();
                assert!(
                    (got - f64::from(wanted)).abs() < 4.0,
                    "{head:?} {id} {angle}: {got:.1} not {wanted} us"
                );
            }
        }
    }
}

/// The first sample of the near ear is where it was, with nothing before it and nearly all of its
/// sharpness.
#[test]
fn no_delay_is_added() {
    for head in HEADS {
        for ear in Ear::all() {
            let mut irs = room(4000);
            apply_stereo(&mut irs, 30.0, RATE, head, Some(ear)).unwrap();
            for near in [&irs.ll, &irs.rr] {
                assert!(near[..24].iter().all(|&sample| sample == 0.0));
                assert!(near[24] > 0.5, "{}", near[24]);
                let loudest = near
                    .iter()
                    .fold(0.0f32, |most, sample| most.max(sample.abs()));
                assert_eq!(near[24], loudest);
            }
            // The far ear moves by less than a third of a millisecond and never comes first.
            for far in [&irs.lr, &irs.rl] {
                let most = far
                    .iter()
                    .fold(0.0f32, |most, sample| most.max(sample.abs()));
                let first = far
                    .iter()
                    .position(|sample| sample.abs() > 0.3 * most)
                    .unwrap();
                assert!((26..50).contains(&first), "{first}");
            }
        }
    }
}

/// The left speaker at the left ear is what the right speaker is at the right ear.
#[test]
fn left_and_right_are_mirror_images() {
    for head in HEADS {
        for ear in Ear::all() {
            let mut paths = clicks(2);
            apply(&mut paths, &[30.0, -30.0], RATE, head, Some(ear)).unwrap();
            assert_eq!(bits(&paths[0][0]), bits(&paths[1][1]));
            assert_eq!(bits(&paths[0][1]), bits(&paths[1][0]));
            assert_ne!(bits(&paths[0][0]), bits(&paths[0][1]));
            // Straight ahead both ears hear the same.
            let mut centre = clicks(1);
            apply(&mut centre, &[0.0], RATE, head, Some(ear)).unwrap();
            assert_eq!(bits(&centre[0][0]), bits(&centre[0][1]));
        }
    }
}

#[test]
fn a_film_room_has_all_seven_speakers() {
    for head in [Head::Ku100, Head::Kemar] {
        for ear in Ear::all() {
            let mut paths = clicks(7);
            apply(&mut paths, &FILM_ANGLES, RATE, head, Some(ear)).unwrap();
            // Pairs are mirror images, and no two speakers of a side are alike.
            for (left, right) in [(0, 1), (3, 4), (5, 6)] {
                assert_eq!(paths[left][0], paths[right][1]);
            }
            assert!(paths[0][0] != paths[3][0] && paths[3][0] != paths[5][0]);
        }
    }
}

#[test]
fn what_cannot_be_done_is_said_and_changes_nothing() {
    let ear = Ear::all().next();
    let before = clicks(7);
    let mut paths = before.clone();
    let film = apply(&mut paths, &FILM_ANGLES, RATE, Head::CortexMk2, ear);
    assert_eq!(film, Err(EarsError::Angle(100.0)));
    let few = apply(&mut paths, &[30.0], RATE, Head::Ku100, ear);
    assert_eq!(few, Err(EarsError::Speakers));
    for rate in [0.0, 22_050.0, 400_000.0, f64::NAN, f64::INFINITY] {
        let wrong = apply(&mut paths, &FILM_ANGLES, rate, Head::Ku100, ear);
        assert!(matches!(wrong, Err(EarsError::Rate(_))), "{rate}");
    }
    for angle in [181.0, -200.0, f32::NAN, f32::INFINITY] {
        let wrong = apply(&mut paths[..1], &[angle], RATE, Head::Ku100, ear);
        assert!(matches!(wrong, Err(EarsError::Angle(_))), "{angle}");
    }
    assert_eq!(paths, before);

    let mut irs = room(3000);
    assert!(apply_stereo(&mut irs, 120.0, RATE, Head::CortexMk2, ear).is_err());
    assert_eq!(all_bits(&irs), all_bits(&room(3000)));
}

#[test]
fn short_silent_and_uneven_responses_are_fine() {
    let ear = Ear::all().last();
    for length in [0, 1, 2, 23, 255, 256, 1279, 1763, 1764, 2047, 2048, 2049] {
        let mut paths = [[vec![0.0; length], noise(5, length)]];
        apply(&mut paths, &[30.0], RATE, Head::Ku100, ear).unwrap();
        assert_eq!(paths[0].each_ref().map(Vec::len), [length; 2]);
        assert!(paths[0][0].iter().all(|&sample| sample == 0.0));
        assert!(paths[0][1].iter().all(|sample| sample.is_finite()));
    }
}

/// Two differences worked out from the measurements by other means, so that ears, sides or signs
/// that are swapped everywhere at once do not go unseen.
#[test]
fn the_differences_are_those_of_the_measurements() {
    let ear = |id| Ear::from_id(id).unwrap();
    let four = Difference::hz()
        .position(|hz| (hz - 4031.7).abs() < 1.0)
        .unwrap();
    // At 4 kHz, H10 hears a speaker at 30 degrees 1.2 dB softer than the KU100 does at the near
    // ear and 4.2 dB louder at the far ear.
    let left = difference(Head::Ku100, ear("H10"), 30.0).unwrap();
    assert!((left.db[0][four] + 1.2).abs() < 0.3, "{}", left.db[0][four]);
    assert!((left.db[1][four] - 4.2).abs() < 0.3, "{}", left.db[1][four]);
    // From the side, H14 hears it 697 microseconds later at the far ear, and the KU100 794.
    for (angle, wanted) in [(90.0, -97.0f32), (-90.0, 97.0)] {
        let time = difference(Head::Ku100, ear("H14"), angle)
            .unwrap()
            .right_later;
        assert!((time - wanted).abs() < 2.0, "{angle}: {time}");
    }
}

/// The change is the same sound at every rate, and the part that changes lasts as long.
#[test]
fn other_sample_rates_sound_the_same() {
    let ear = Ear::all().next();
    let wanted = difference(Head::Ku100, ear.unwrap(), 30.0).unwrap();
    for rate in [44_100.0, 96_000.0, 192_000.0] {
        let mut paths = clicks(1);
        apply(&mut paths, &[30.0], rate, Head::Ku100, ear).unwrap();
        for (path, wanted) in paths[0].iter().zip(&wanted.db) {
            for (hz, db) in Difference::hz()
                .zip(wanted)
                .filter(|(hz, _)| *hz < 14_000.0)
            {
                let got = response(path, f64::from(hz) * RATE / rate).0 as f32;
                assert!((got - db).abs() < 1.0, "{rate} {hz}: {got} not {db}");
            }
        }
        let long = noise(6, 12_000);
        let mut paths = [[long.clone(), long.clone()]];
        apply(&mut paths, &[30.0], rate, Head::Ku100, ear).unwrap();
        let late = (EARLY as f64 * rate / RATE) as usize;
        assert_eq!(bits(&paths[0][1][late..]), bits(&long[late..]));
    }
}

/// Six choices with names of their own, each clearly different from the others at 30 degrees.
#[test]
fn there_are_six_different_ears() {
    assert_eq!(Ear::all().len(), 6);
    let ears: Vec<Ear> = Ear::all().collect();
    for (i, &ear) in ears.iter().enumerate() {
        assert_eq!(ear.name(), format!("Ears {}", i + 1));
        assert_eq!(Ear::from_id(ear.id()), Some(ear));
        // Whoever is in the file has to be in the credit.
        assert!(CREDIT.contains(ear.id()), "{}", ear.id());
        for &other in &ears[..i] {
            assert_ne!(ear.id(), other.id());
            let [a, b] = [ear, other].map(|ear| difference(Head::Kemar, ear, 30.0).unwrap().db);
            let apart: f32 = (a.iter().flatten().zip(b.iter().flatten()))
                .map(|(a, b)| (a - b).powi(2) / 154.0)
                .sum();
            assert!(
                apart.sqrt() > 1.5,
                "{} {}: {}",
                ear.id(),
                other.id(),
                apart.sqrt()
            );
        }
    }
    assert_eq!(Ear::from_id("D1"), None);
    assert_eq!(Ear::from_id(""), None);
}

#[test]
fn the_rooms_of_this_project_have_heads() {
    let rooms = [
        (
            Head::Ku100,
            "CR1 CR1-Tight CR1-100ms CR7 CR7-Tight CR7-100ms CR7-50ms WDR-SBS Hannover-IML",
        ),
        (Head::Kemar, "Spirit Auditorium3"),
        (
            Head::CortexMk2,
            "Surrey-LR Surrey-office Surrey-classroom Surrey-theatre Surrey-seminar \
             Surrey-office-soft Surrey-classroom-soft Surrey-seminar-soft",
        ),
    ];
    for (head, names) in rooms {
        for name in names.split(' ') {
            assert_eq!(Head::of_room(name), Some(head), "{name}");
            assert_eq!(Head::of_room(&format!("{name}.wav")), Some(head), "{name}");
        }
    }
    for other in ["", "my room", "cr1", "medium-control.wav", "CR1.wav.wav"] {
        assert_eq!(Head::of_room(other), None, "{other}");
    }
}

#[test]
fn credit_and_licences_are_there() {
    assert!(CREDIT.contains("Copyright 2018 The University of York"));
    assert!(CREDIT.contains("Copyright (c) 2016 Institute of Sound Recording"));
    assert!(LICENCES.contains("Version 2.0, January 2004"));
    assert!(LICENCES.contains("The MIT License (MIT)"));
}
