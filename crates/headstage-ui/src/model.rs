//! What the caller tells the window, and what the window tells the caller.

use crate::chain::Chain;
use crate::films::Films;
use crate::headphones::Headphones;
use crate::scene::Look;
use std::sync::Arc;

/// Post-output 4x oversampled True-Peak (dBTP) and look-ahead limiter status.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OutputGuard {
    /// Highest post-output 4x oversampled True Peak since last reset (`1.0` = `0.0 dBTP`).
    pub max_true_peak: f32,
    /// True while the look-ahead peak limiter (or hot-output warning) is actively shaving peaks.
    pub limiting: bool,
    /// Latched true when post-output 4x True Peak reached `-0.1 dBTP` (`0.98855`, DAC/codec clip risk).
    pub clipped: bool,
}

/// Everything the window shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    /// Where the speakers are set to be while no room is chosen.
    pub left: Place,
    pub right: Place,
    /// Output level, -30 to 0 dB. With [`Model::app`], its volume, -60 to 0 dB.
    pub level_db: f32,
    /// The speaker simulation is off. Correction and level still work.
    pub headphones_only: bool,
    pub rooms: Arc<[Room]>,
    /// Index into `rooms` of the room that plays.
    pub room: Option<usize>,
    /// A room is chosen but cannot be played.
    pub room_missing: bool,
    /// The responses that play now, or `None` if the sound passes through.
    pub response: Option<Arc<Response>>,
    pub correction: Correction,
    /// File name of the chosen ear file, also while a room plays instead of it.
    pub ear_file: Option<String>,
    /// The ear file could not be loaded.
    pub ear_file_failed: bool,
    /// New filters are being made.
    pub busy: bool,
    /// Something the user must know, such as why a file could not be loaded.
    pub notice: Option<String>,
    /// Highest output sample of the left and right ear since the last frame, 1.0 is full scale.
    /// Before the limiter, if there is one.
    pub peaks: [f32; 2],
    /// Post-output 4x True-Peak (dBTP) and peak-limiter warning state.
    pub output_guard: OutputGuard,
    pub look: Look,
    /// `None` in the plugin. An app that all sound of the computer goes through sets it: it only
    /// has measured rooms, so the window leaves out what moves speakers, reads ear files or
    /// corrects headphones, and shows this instead.
    pub app: Option<App>,
}

/// What an app shows that a plugin leaves to its host.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    /// The sound has not stopped for good. When it has, the window shows no controls for it, and
    /// [`Model::notice`] should say why.
    pub running: bool,
    /// Names of the outputs to choose from.
    pub outputs: Arc<[String]>,
    /// Index into `outputs` of the one the user chose, if it is there.
    pub output: Option<usize>,
    /// The user chose no output, so the sound goes where the system sends it.
    pub follows_system: bool,
    /// Where the sound goes now.
    pub plays_to: Option<String>,
    /// Processor time of the sound and of the rest of the app, in percent of one core.
    pub load: Option<[f32; 2]>,
    pub buffer_ms: f32,
    /// Blocks that came too late to be heard, since the start.
    pub late_blocks: u64,
    /// Samples that the limiter had to hold back, since the start.
    pub limited: u64,
    /// What to say while there are no rooms, such as where they belong.
    pub no_rooms: String,
    pub room: RoomState,
    /// Name of the output that the room is tied to, if it is tied to one.
    pub only_with: Option<String>,
    /// The same as an index into `outputs`, while it is there.
    pub only_with_index: Option<usize>,
    pub off_for_steam: bool,
    /// The headphone correction, or `None` for an app without one. What the user does with it
    /// comes from [`Window::headphone_actions`](crate::Window::headphone_actions).
    pub headphones: Option<Headphones>,
    /// The second output, for films in 5.1 and 7.1, or `None` for an app without one. What the
    /// user does on its page comes from [`Window::film_actions`](crate::Window::film_actions).
    pub films: Option<Films>,
    /// Sound chain controls (custom transient IRS, SADIE ears, computed studio, tone, head tracking).
    pub chain: Option<Chain>,
    /// The sound goes on when the window is closed, so the window offers to stop it.
    pub background: bool,
}

/// Whether an app plays the room, and if not, why.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RoomState {
    #[default]
    On,
    NoHeadphones,
    Steam,
    ByHand,
}

impl RoomState {
    pub fn words(self) -> &'static str {
        match self {
            Self::On => "On",
            Self::NoHeadphones => "Off: headphones not plugged in",
            Self::Steam => "Off: Steam is open",
            Self::ByHand => "Off: you turned it off",
        }
    }
}

impl Default for Model {
    fn default() -> Self {
        Self {
            left: Place {
                azimuth_deg: -30.0,
                height_deg: 0.0,
            },
            right: Place {
                azimuth_deg: 30.0,
                height_deg: 0.0,
            },
            level_db: 0.0,
            headphones_only: false,
            rooms: Arc::new([]),
            room: None,
            room_missing: false,
            response: None,
            correction: Correction::default(),
            ear_file: None,
            ear_file_failed: false,
            busy: false,
            notice: None,
            peaks: [0.0; 2],
            output_guard: OutputGuard::default(),
            look: Look::Graphite,
            app: None,
        }
    }
}

impl Model {
    /// Puts values that cannot be drawn back into their range. Room facts come from files that
    /// people write by hand, so a size that cannot be true counts as not known.
    pub(crate) fn tidy(mut self) -> Self {
        let put = |v: &mut f32, lo: f32, hi: f32, home: f32| {
            *v = if v.is_finite() { v.clamp(lo, hi) } else { home };
        };
        put(&mut self.left.azimuth_deg, -90.0, 90.0, -30.0);
        put(&mut self.right.azimuth_deg, -90.0, 90.0, 30.0);
        for place in [&mut self.left, &mut self.right] {
            put(&mut place.height_deg, -45.0, 45.0, 0.0);
        }
        if self.app.is_some() {
            // No number is no reason to be loud.
            put(&mut self.level_db, -60.0, 0.0, -60.0);
        } else {
            put(&mut self.level_db, -30.0, 0.0, 0.0);
        }
        for (i, band) in self.correction.bands.iter_mut().enumerate() {
            let i = i as u8;
            for (v, control) in [
                (&mut band.frequency_hz, Control::BandFrequency(i)),
                (&mut band.gain_db, Control::BandGain(i)),
                (&mut band.q, Control::BandQ(i)),
            ] {
                let (lo, hi, home) = control.range();
                put(v, lo, hi, home);
            }
        }
        if let Some(cans) = self.app.as_mut().and_then(|app| app.headphones.as_mut()) {
            cans.tidy();
        }
        if let Some(films) = self.app.as_mut().and_then(|app| app.films.as_mut()) {
            films.tidy();
        }
        if let Some(chain) = self.app.as_mut().and_then(|app| app.chain.as_mut()) {
            chain.tidy();
        }
        if !self.rooms.iter().all(Room::is_sane) {
            self.rooms = self.rooms.iter().map(Room::sane).collect();
        }
        self
    }

    /// The room that plays.
    pub fn playing(&self) -> Option<&Room> {
        self.rooms.get(self.room?)
    }

    /// The speakers cannot be moved: they belong to the measurement, or the app has no others.
    pub(crate) fn fixed(&self) -> bool {
        self.app.is_some() || self.playing().is_some()
    }

    /// No speakers are heard, so the pictures must not look as if they were.
    pub(crate) fn silent_speakers(&self) -> bool {
        self.headphones_only || (self.app.is_some() && self.playing().is_none())
    }

    /// The control for the loudness.
    pub(crate) fn loudness(&self) -> Control {
        if self.app.is_some() {
            Control::Volume
        } else {
            Control::Level
        }
    }

    /// Angle of each speaker away from the middle, in degrees: left, right.
    pub(crate) fn angles(&self) -> [f32; 2] {
        match self.playing() {
            Some(room) => [room.speaker_angle_deg.unwrap_or(30.0); 2],
            None => [-self.left.azimuth_deg, self.right.azimuth_deg],
        }
    }

    /// Height of each speaker above the ears, in degrees: left, right.
    pub(crate) fn heights(&self) -> [f32; 2] {
        match self.playing() {
            Some(room) => [room.speaker_height_deg.unwrap_or(0.0); 2],
            None => [self.left.height_deg, self.right.height_deg],
        }
    }

    pub(crate) fn value(&self, control: Control) -> f32 {
        let mean = |[a, b]: [f32; 2]| (a + b) * 0.5;
        let band = |i: u8| &self.correction.bands[usize::from(i)];
        match control {
            Control::Angle => mean([-self.left.azimuth_deg, self.right.azimuth_deg]),
            Control::Height => mean([self.left.height_deg, self.right.height_deg]),
            Control::Level | Control::Volume => self.level_db,
            Control::HeadphonesOnly => f32::from(self.headphones_only),
            Control::Correction => f32::from(self.correction.on),
            Control::BandOn(i) => f32::from(band(i).on),
            Control::BandKind(i) => band(i).kind as u8 as f32,
            Control::BandFrequency(i) => band(i).frequency_hz,
            Control::BandGain(i) => band(i).gain_db,
            Control::BandQ(i) => band(i).q,
        }
    }

    /// Does to a model what a caller should do on [`Action::Set`].
    pub fn set(&mut self, control: Control, value: f32) {
        let on = value >= 0.5;
        let bands = &mut self.correction.bands;
        match control {
            Control::Angle => {
                self.left.azimuth_deg = -value;
                self.right.azimuth_deg = value;
            }
            Control::Height => {
                self.left.height_deg = value;
                self.right.height_deg = value;
            }
            Control::Level | Control::Volume => self.level_db = value,
            Control::HeadphonesOnly => self.headphones_only = on,
            Control::Correction => self.correction.on = on,
            Control::BandOn(i) => bands[usize::from(i)].on = on,
            Control::BandKind(i) => bands[usize::from(i)].kind = BandKind::from_value(value),
            Control::BandFrequency(i) => bands[usize::from(i)].frequency_hz = value,
            Control::BandGain(i) => bands[usize::from(i)].gain_db = value,
            Control::BandQ(i) => bands[usize::from(i)].q = value,
        }
    }
}

/// Direction of one speaker, seen from the listener.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    /// Negative is to the left.
    pub azimuth_deg: f32,
    /// Positive is above the ears.
    pub height_deg: f32,
}

/// A measured studio. What is not known stays `None` and is not shown as a number.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Room {
    pub name: String,
    /// Who measured it and under which licence.
    pub credit: Option<String>,
    pub width_m: Option<f32>,
    pub depth_m: Option<f32>,
    pub height_m: Option<f32>,
    /// Ears above the floor.
    pub ear_height_m: Option<f32>,
    /// Each speaker away from the middle.
    pub speaker_angle_deg: Option<f32>,
    /// Each speaker above the ears.
    pub speaker_height_deg: Option<f32>,
    pub speaker_distance_m: Option<f32>,
    /// The size is a rough one.
    pub rough_size: bool,
    /// The angle is a rough one.
    pub rough_angle: bool,
    /// Anything else worth reading.
    pub note: Option<String>,
}

impl Room {
    fn facts(&mut self) -> [(&mut Option<f32>, f32, f32); 7] {
        [
            (&mut self.width_m, 1.0, 60.0),
            (&mut self.depth_m, 1.0, 60.0),
            (&mut self.height_m, 1.0, 30.0),
            (&mut self.ear_height_m, 0.3, 10.0),
            (&mut self.speaker_angle_deg, 0.0, 90.0),
            (&mut self.speaker_height_deg, -90.0, 90.0),
            (&mut self.speaker_distance_m, 0.1, 60.0),
        ]
    }

    pub(crate) fn sane(&self) -> Self {
        let mut room = self.clone();
        for (fact, lo, hi) in room.facts() {
            *fact = fact.filter(|v| (lo..=hi).contains(v));
        }
        room
    }

    pub(crate) fn is_sane(&self) -> bool {
        self.sane() == *self
    }
}

/// The four speaker to ear responses. Two of them are equal only if they are the same object,
/// so keep handing over the same `Arc` until the responses change.
#[derive(Clone, Debug)]
pub struct Response {
    pub sample_rate: f32,
    /// Left speaker to left ear, left to right, right to left, right to right.
    pub paths: [Vec<f32>; 4],
}

impl PartialEq for Response {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

/// The headphone correction. Off means the headphones need none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Correction {
    pub on: bool,
    /// What the curve is for, if it was imported.
    pub name: Option<String>,
    pub bands: [Band; 10],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    pub on: bool,
    pub kind: BandKind,
    pub frequency_hz: f32,
    pub gain_db: f32,
    pub q: f32,
}

impl Default for Band {
    fn default() -> Self {
        Self {
            on: false,
            kind: BandKind::Peak,
            frequency_hz: 1000.0,
            gain_db: 0.0,
            q: 0.7,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BandKind {
    #[default]
    Peak,
    LowShelf,
    HighShelf,
    LowPass,
    HighPass,
    BandPass,
    Notch,
    AllPass,
}

impl BandKind {
    pub const ALL: [Self; 8] = [
        Self::Peak,
        Self::LowShelf,
        Self::HighShelf,
        Self::LowPass,
        Self::HighPass,
        Self::BandPass,
        Self::Notch,
        Self::AllPass,
    ];

    /// The kind that a value of [`Action::Set`] stands for.
    pub fn from_value(value: f32) -> Self {
        Self::ALL[(value.round().max(0.0) as usize).min(Self::ALL.len() - 1)]
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Peak => "Peak",
            Self::LowShelf => "Low shelf",
            Self::HighShelf => "High shelf",
            Self::LowPass => "Low pass",
            Self::HighPass => "High pass",
            Self::BandPass => "Band pass",
            Self::Notch => "Notch",
            Self::AllPass => "All pass",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Seat,
    Plan,
    Ears,
    Knobs,
}

impl View {
    pub const ALL: [Self; 4] = [Self::Seat, Self::Plan, Self::Ears, Self::Knobs];

    pub fn name(self) -> &'static str {
        match self {
            Self::Seat => "Seat",
            Self::Plan => "Plan",
            Self::Ears => "Ears",
            Self::Knobs => "Knobs",
        }
    }
}

/// Something a host can automate. Bands count from 0 to 9.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Control {
    /// Both speakers, degrees away from the middle: a value of 30 means -30 and +30.
    Angle,
    /// Both speakers, degrees above the ears.
    Height,
    /// In dB.
    Level,
    /// In dB. Takes the place of `Level` with [`Model::app`], and reaches further down.
    Volume,
    /// 0 or 1.
    HeadphonesOnly,
    /// 0 or 1.
    Correction,
    /// 0 or 1.
    BandOn(u8),
    /// Position in [`BandKind::ALL`].
    BandKind(u8),
    /// In Hz.
    BandFrequency(u8),
    /// In dB.
    BandGain(u8),
    BandQ(u8),
}

impl Control {
    /// Lowest and highest value, and the one a double click goes back to.
    pub fn range(self) -> (f32, f32, f32) {
        match self {
            Self::Angle => (0.0, 90.0, 30.0),
            Self::Height => (-45.0, 45.0, 0.0),
            Self::Level => (-30.0, 0.0, 0.0),
            Self::Volume => (-60.0, 0.0, 0.0),
            Self::HeadphonesOnly | Self::Correction | Self::BandOn(_) => (0.0, 1.0, 0.0),
            Self::BandKind(_) => (0.0, 7.0, 0.0),
            Self::BandFrequency(_) => (20.0, 20_000.0, 1000.0),
            Self::BandGain(_) => (-16.0, 16.0, 0.0),
            Self::BandQ(_) => (0.1, 10.0, 0.7),
        }
    }

    /// Moves only when the user clearly means it: a double click, the wheel or a stray digit does
    /// nothing. It is the loudness of everything on the computer.
    pub(crate) fn careful(self) -> bool {
        self == Self::Volume
    }

    /// Where a double click puts it.
    pub(crate) fn home(self) -> Option<f32> {
        (!self.careful()).then(|| self.range().2)
    }
}

/// What the user did. Changes of one control always come as `Begin`, any number of `Set`, `End`,
/// possibly over several frames, so that a host can record them as one movement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Begin(Control),
    Set(Control, f32),
    End(Control),
    /// Index into [`Model::rooms`], or `None` to go back to the ear file.
    ChooseRoom(Option<usize>),
    /// Index into [`App::outputs`], or `None` to follow the system.
    ChooseOutput(Option<usize>),
    /// Play the room only with this one of [`App::outputs`], or with any.
    OnlyWith(Option<usize>),
    OffForSteam(bool),
    /// Stop the sound and end the app.
    Quit,
    ChooseLook(Look),
    /// The user went to another view. Remember it and hand it to `Window::new` next time.
    ChooseView(View),
    /// Ask the user for an ear file (SOFA). Choosing one also leaves the room.
    OpenEarFile,
    /// Ask the user for a headphone correction curve.
    ImportCorrection,
}
