//! Other ears for a measured room.
//!
//! A room is recorded with a dummy head, and everybody who listens to it hears through the ears of
//! that head. [`apply`] gives the early sound of a room the ears of a person instead. For each
//! speaker and ear it takes the difference between the person's ear and the dummy head's ear for
//! sound from the speaker's direction. Of both, the average over all directions has been removed
//! before, so the tone of the head, the microphones and the headphones is not in it. The difference
//! is smoothed over a third of an octave and held within [`LIMIT_DB`]. The time between the two
//! ears changes as well.
//!
//! What this cannot do: the early reflections come from other directions and still get the filter
//! of the speaker's direction, and the sound after [`EARLY_MS`] keeps the ears of the recording.
//! None of the ears is the listener's own.
//!
//! The choice `None`, "Recorded", leaves every bit of the room as it is.
//!
//! The ears are measurements from the SADIE II database, prepared by `tools/make_ears.py`. Every
//! program that contains them has to carry [`CREDIT`] and [`LICENCES`].
//!
//! Everything here allocates, so none of it is for the audio thread. Errors are texts for the user.

mod data;
mod filter;

use data::Curve;
use filter::Pair;
use headstage_core::Irs;
use std::fmt;

/// No frequency becomes louder or softer than this, in dB.
pub const LIMIT_DB: f32 = 9.0;
/// Only the sound before this many milliseconds changes: 2048 samples at 48 kHz.
pub const EARLY_MS: f64 = 1000.0 * 2048.0 / 48_000.0;
/// Where the seven speakers of a film room stand, in degrees, left positive: FL, FR, FC, SL, SR,
/// BL, BR.
pub const FILM_ANGLES: [f32; 7] = [30.0, -30.0, 0.0, 100.0, -100.0, 145.0, -145.0];

/// Whose work the ears are. Show it where the ears are chosen or among the credits.
pub const CREDIT: &str = include_str!("../data/CREDIT.txt");
/// The licences of the ears: Apache 2.0 for the SADIE II database, MIT for the Surrey recordings.
pub const LICENCES: &str = concat!(
    include_str!("../data/SADIE-LICENSE.txt"),
    "\n\n",
    include_str!("../data/Surrey-LICENSE.txt")
);

/// The dummy head that a room was recorded with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Head {
    /// Neumann KU100.
    Ku100,
    /// KEMAR by GRAS.
    Kemar,
    /// Cortex Mk.2 head and torso. Known only for speakers in front, up to 90 degrees to a side.
    CortexMk2,
}

impl Head {
    /// The head in one of the rooms this project knows, by the room's file name with or without
    /// `.wav`. For any other room the ears cannot be exchanged.
    pub fn of_room(file: &str) -> Option<Self> {
        let stem = file.strip_suffix(".wav").unwrap_or(file);
        // Reject malformed double-extension names (e.g. "CR1.wav.wav") and native human-ear rooms ("H12").
        if stem.ends_with(".wav") || stem.contains("H12") {
            return None;
        }
        Some(match stem {
            "CR1" | "CR1-Tight" | "CR1-100ms" | "CR7" | "CR7-Tight" | "CR7-100ms"
            | "CR7-50ms" | "WDR-SBS" | "Hannover-IML" => Self::Ku100,
            "Spirit" | "Auditorium3" | "TU-Studio-Small" => Self::Kemar,
            "Surrey-LR" | "Surrey-office" | "Surrey-classroom" | "Surrey-theatre"
            | "Surrey-seminar" | "Surrey-office-soft" | "Surrey-classroom-soft"
            | "Surrey-seminar-soft" => Self::CortexMk2,
            _ if stem.contains("KU100")
                || stem.contains("Listening-Room")
                || stem.contains("CR1")
                || stem.contains("CR7")
                || stem.contains("Studio-A")
                || stem.contains("Studio-B") =>
            {
                Self::Ku100
            }
            _ if stem.contains("Rostock") || stem.contains("KEMAR") => Self::Kemar,
            _ => return None,
        })
    }

    fn curve(self) -> Curve {
        data::curve(match self {
            Self::Ku100 => 0,
            Self::Kemar => 1,
            Self::CortexMk2 => 2,
        })
    }
}

/// One person's ears. They are numbered from the ones most like the KU100 to the ones least like
/// it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ear(usize);

impl Ear {
    /// All ears that there are to choose from.
    pub fn all() -> impl ExactSizeIterator<Item = Self> {
        (0..data::people()).map(Self)
    }

    /// What settings are to save: the name of the person in the SADIE II database, such as `H6`.
    pub fn id(self) -> &'static str {
        data::name(data::DUMMIES + self.0)
    }

    /// The ears with this [`id`](Self::id).
    pub fn from_id(id: &str) -> Option<Self> {
        Self::all().find(|ear| ear.id() == id)
    }

    /// The name to display.
    pub fn name(self) -> String {
        format!("Ears {}", self.0 + 1)
    }

    /// Display name including the SADIE II subject identifier (e.g. `"Ears 3 (SADIE H12)"`).
    pub fn label(self) -> String {
        format!("Ears {} (SADIE {})", self.0 + 1, self.id())
    }

    fn curve(self) -> Curve {
        data::curve(data::DUMMIES + self.0)
    }
}

/// Why the ears of a room cannot be exchanged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EarsError {
    /// The dummy head was not measured for a speaker at this angle.
    Angle(f32),
    /// The sample rate, in Hz, is not between 44,100 and 192,000.
    Rate(f64),
    /// There is not one angle for each speaker.
    Speakers,
}

impl fmt::Display for EarsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Angle(angle) => write!(
                f,
                "nothing is known about the dummy head of this room for a speaker at {angle} degrees"
            ),
            Self::Rate(rate) => write!(f, "the ears cannot be exchanged at {rate} Hz"),
            Self::Speakers => f.write_str("every speaker needs one angle"),
        }
    }
}

impl std::error::Error for EarsError {}

/// Gives a room other ears. `paths` holds for each speaker the response at the left and at the
/// right ear, at `rate` Hz; `angles` says where each speaker stands, in degrees, left positive;
/// `head` is the one that the room was recorded with.
///
/// `None` is the recording: nothing changes, whatever the other arguments are. Nothing changes
/// after an error either. The responses keep their length, sound does not arrive later at the ear
/// that is nearer to the speaker, and from [`EARLY_MS`] on every sample stays the same.
///
/// The loudness may change by a few dB. Match it afterwards as for any room.
pub fn apply(
    paths: &mut [[Vec<f32>; 2]],
    angles: &[f32],
    rate: f64,
    head: Head,
    ear: Option<Ear>,
) -> Result<(), EarsError> {
    let Some(ear) = ear else {
        return Ok(());
    };
    if !(44_100.0..=192_000.0).contains(&rate) {
        return Err(EarsError::Rate(rate));
    }
    if paths.len() != angles.len() {
        return Err(EarsError::Speakers);
    }
    let pairs: Vec<Pair> = angles
        .iter()
        .map(|&angle| Pair::new(&difference(head, ear, angle)?, rate))
        .collect::<Result<_, _>>()?;
    for (path, pair) in paths.iter_mut().zip(&pairs) {
        pair.apply(path);
    }
    Ok(())
}

/// [`apply`] for a room of two speakers that stand `angle` degrees to the left and to the right.
pub fn apply_stereo(
    irs: &mut Irs,
    angle: f32,
    rate: f64,
    head: Head,
    ear: Option<Ear>,
) -> Result<(), EarsError> {
    if ear.is_none() {
        return Ok(());
    }
    let take = std::mem::take::<Vec<f32>>;
    let mut paths = [
        [take(&mut irs.ll), take(&mut irs.lr)],
        [take(&mut irs.rl), take(&mut irs.rr)],
    ];
    let result = apply(&mut paths, &[angle, -angle], rate, head, ear);
    [[irs.ll, irs.lr], [irs.rl, irs.rr]] = paths;
    result
}

/// What [`apply`] is to change for one speaker.
#[derive(Clone, Debug, PartialEq)]
pub struct Difference {
    /// For the left and for the right ear: dB at [`Difference::hz`].
    pub db: [Vec<f32>; 2],
    /// How much later the sound reaches the right ear than in the recording, in microseconds.
    pub right_later: f32,
    /// Whether the left ear is the one nearer to the speaker.
    pub left_is_near: bool,
}

impl Difference {
    /// The frequencies of [`Difference::db`]: 200 Hz to 16 kHz in steps of 1/12 octave.
    pub fn hz() -> impl ExactSizeIterator<Item = f32> {
        (0..data::BANDS).map(data::hz)
    }
}

/// The change from the ears of `head` to `ear` for a speaker at `angle` degrees, left positive.
pub fn difference(head: Head, ear: Ear, angle: f32) -> Result<Difference, EarsError> {
    let unknown = EarsError::Angle(angle);
    if !(-180.0..=180.0).contains(&angle) {
        return Err(unknown);
    }
    let (old, new) = (head.curve(), ear.curve());
    let side = |angle: f32| -> Option<Vec<f32>> {
        (0..data::BANDS)
            .map(|band| {
                Some((new.db(angle, band)? - old.db(angle, band)?).clamp(-LIMIT_DB, LIMIT_DB))
            })
            .collect()
    };
    let time = |curve: &Curve| Some(curve.time(angle.abs())?.copysign(angle));
    let change = || {
        Some(Difference {
            // The two ears are mirror images.
            db: [side(angle)?, side(-angle)?],
            right_later: time(&new)? - time(&old)?,
            left_is_near: angle >= 0.0,
        })
    };
    change().ok_or(unknown)
}
