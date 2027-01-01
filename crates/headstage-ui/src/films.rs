//! Films in 5.1 and 7.1: what the caller tells the window about its second output, the one for
//! films, and what the user did on its page.

use crate::Room;
use std::sync::Arc;

/// Speakers around the listener, always in the order front left, front right, centre, side left,
/// side right, back left, back right. The bass channel comes apart from them.
pub const FILM_SPEAKERS: usize = 7;

/// Where the speakers stand unless the film room says otherwise. Negative is to the left.
const ANGLES: [f32; FILM_SPEAKERS] = [-30.0, 30.0, 0.0, -100.0, 100.0, -145.0, 145.0];

/// What an app shows about films in 5.1 and 7.1.
#[derive(Clone, Debug, PartialEq)]
pub struct Films {
    /// The film rooms to choose from, with their facts and credit. While there is none, films
    /// play as a plain stereo mix.
    pub rooms: Arc<[Room]>,
    /// Index into `rooms` of the chosen one, also while the room is off.
    pub room: Option<usize>,
    /// The folder where film rooms are expected, in words for the user.
    pub folder: String,
    /// Direction of each speaker of the chosen room in degrees, in the order of
    /// [`FILM_SPEAKERS`]. Negative is to the left, as in [`Place`](crate::Place).
    pub angles_deg: [f32; FILM_SPEAKERS],
    /// The program that plays into the film output, if one does.
    pub playing: Option<Player>,
    /// Highest sample of each speaker's channel as it came in since the last frame, 1.0 is full
    /// scale, in the order of [`FILM_SPEAKERS`].
    pub levels: [f32; FILM_SPEAKERS],
    /// The same for the bass channel.
    pub bass: f32,
    /// How to set up players, shown in this order.
    pub help: Arc<[PlayerHelp]>,
}

/// The program that plays into the film output.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Player {
    pub name: String,
    /// How many channels it sends, if that is known.
    pub channels: Option<u32>,
}

/// How to set up one player.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlayerHelp {
    pub player: String,
    pub text: String,
}

/// What the user did on the page of the films. The caller answers with a new [`Films`]; the
/// window changes nothing by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilmAction {
    /// Index into [`Films::rooms`].
    ChooseRoom(usize),
}

impl Default for Films {
    fn default() -> Self {
        Self {
            rooms: Arc::new([]),
            room: None,
            folder: String::new(),
            angles_deg: ANGLES,
            playing: None,
            levels: [0.0; FILM_SPEAKERS],
            bass: 0.0,
            help: Arc::new([]),
        }
    }
}

impl Films {
    /// Puts values that cannot be drawn back into their range.
    pub(crate) fn tidy(&mut self) {
        let level = |v: &mut f32| {
            *v = if v.is_nan() { 0.0 } else { v.clamp(0.0, 8.0) };
        };
        self.levels.iter_mut().for_each(level);
        level(&mut self.bass);
        for (angle, home) in self.angles_deg.iter_mut().zip(ANGLES) {
            *angle = if angle.is_finite() {
                angle.clamp(-180.0, 180.0)
            } else {
                home
            };
        }
        self.room = self.room.filter(|i| *i < self.rooms.len());
        if !self.rooms.iter().all(Room::is_sane) {
            self.rooms = self.rooms.iter().map(Room::sane).collect();
        }
    }
}
