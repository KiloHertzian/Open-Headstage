//! Measured studio rooms for the convolution engine.
//!
//! A room is a WAV file with 32-bit float samples and four channels: left speaker to left ear,
//! left to right, right to left, right to right. A JSON file of the same name may stand beside
//! it and hold the facts in [`RoomInfo`].
//!
//! A film room, for 7.1 sound, is the same with 14 channels: for each of the speakers FL, FR, FC,
//! SL, SR, BL and BR, the left ear and then the right one. Film rooms live in the folder `film`
//! inside the rooms folder.
//!
//! Everything here reads files or allocates, so none of it is for the audio thread. Errors are
//! texts for the user, written to follow "Could not play room X: ".

mod resample;

use headstage_core::{Irs, MAX_TAPS};
use realfft::RealFftPlanner;
use serde::Deserialize;
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

/// Names the folder to use instead of the usual one.
pub const FOLDER_VARIABLE: &str = "OPEN_HEADSTAGE_ROOMS";
/// Longest room accepted, in seconds.
pub const MAX_SECONDS: f64 = 10.0;

/// Sample rates of files and hosts that make sense, in Hz.
const RATES: RangeInclusive<f64> = 8_000.0..=768_000.0;
/// Peaks below this, -120 dB, are silence.
const SILENCE: f32 = 1e-6;
/// No info file is longer than this many bytes.
const MAX_INFO: u64 = 65_536;

/// The folder that holds the rooms, whether or not it exists.
pub fn folder() -> Option<PathBuf> {
    match std::env::var_os(FOLDER_VARIABLE) {
        Some(folder) if !folder.is_empty() => Some(folder.into()),
        _ => Some(dirs::data_dir()?.join("open-headstage/rooms/presets")),
    }
}

/// The folder that holds the film rooms, whether or not it exists. [`list`] of [`folder`] does not
/// look into it.
pub fn film_folder() -> Option<PathBuf> {
    Some(folder()?.join("film"))
}

/// What the JSON file beside a room says. A missing fact is unknown and stays `None`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RoomInfo {
    /// Name to display.
    pub name: Option<String>,
    /// Who made the measurement and under which licence. Show it wherever the room is shown.
    pub credit: Option<String>,
    pub width_m: Option<f32>,
    pub depth_m: Option<f32>,
    pub height_m: Option<f32>,
    /// Height of the listener's ears above the floor.
    pub ear_height_m: Option<f32>,
    /// Angle of each speaker from straight ahead, in degrees.
    pub speaker_angle_deg: Option<f32>,
    /// From the listener to each speaker.
    pub speaker_distance_m: Option<f32>,
    /// Names of the fields above that hold a rough value, such as `width_m`.
    pub approximate: Vec<String>,
    /// Anything else worth knowing, such as why a value is rough.
    pub notes: Option<String>,
    /// Optional curated quality sort rank (lower comes first, e.g. 10..90 for reference rooms).
    pub priority: Option<u16>,
}

impl RoomInfo {
    /// Whether the field called `field` holds a rough value.
    pub fn is_approximate(&self, field: &str) -> bool {
        self.approximate.iter().any(|name| name == field)
    }

    /// `Ok` with nothing known if there is no such file.
    fn read(path: &Path) -> Result<Self, String> {
        if !path.is_file() {
            return Ok(Self::default());
        }
        let mut text = String::new();
        File::open(path)
            .and_then(|file| file.take(MAX_INFO).read_to_string(&mut text))
            .map_err(|e| e.to_string())?;
        let info: Self = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        info.check()?;
        Ok(info)
    }

    fn check(&self) -> Result<(), String> {
        for (field, value, most) in [
            ("width_m", self.width_m, 1000.0),
            ("depth_m", self.depth_m, 1000.0),
            ("height_m", self.height_m, 1000.0),
            ("ear_height_m", self.ear_height_m, 1000.0),
            ("speaker_angle_deg", self.speaker_angle_deg, 180.0),
            ("speaker_distance_m", self.speaker_distance_m, 1000.0),
        ] {
            if value.is_some_and(|value| !(value > 0.0 && value <= most)) {
                return Err(format!("{field} must be above 0 and at most {most}"));
            }
        }
        Ok(())
    }
}

/// A room file and its facts, without the sound.
#[derive(Clone, Debug, PartialEq)]
pub struct RoomFile {
    /// File name with extension, without the folder. This is what a project saves.
    pub file: String,
    pub info: RoomInfo,
    /// Why the JSON file was ignored, if it was.
    pub info_error: Option<String>,
}

impl RoomFile {
    fn new(folder: &Path, file: String) -> Self {
        let (info, info_error) = match RoomInfo::read(&folder.join(&file).with_extension("json")) {
            Ok(info) => (info, None),
            Err(error) => (RoomInfo::default(), Some(error)),
        };
        Self {
            file,
            info,
            info_error,
        }
    }

    /// The name from the JSON file, or else the file name without its extension.
    pub fn name(&self) -> &str {
        let stem = self.file.rsplit_once('.').map_or(&*self.file, |(s, _)| s);
        self.info.name.as_deref().unwrap_or(stem)
    }
}

/// Curated acoustic quality rank: sidecar `priority` when present, else reference listening rooms
/// and LF-tightened control studios first, user-added files in the middle (500), large reverberant
/// halls/classrooms (700+), and shortened battery-saver copies last (900).
fn room_rank(room: &RoomFile) -> (u16, &str) {
    let file = room.file.as_str();
    if let Some(p) = room.info.priority {
        return (p, file);
    }
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    if let Some((_, ms)) = stem.rsplit_once('-') {
        if ms.ends_with("ms") && ms[..ms.len() - 2].chars().all(|c| c.is_ascii_digit()) {
            return (900, file);
        }
    }
    const TOP: &[&str] = &[
        "CR7-Tight",
        "CR1-Tight",
        "Hannover-IML",
        "Surrey-LR",
        "TU-Studio-Small",
        "CR1",
        "CR7",
    ];
    if let Some(idx) = TOP.iter().position(|&k| k == stem) {
        return (10 + idx as u16 * 5, file);
    }
    const HALLS: &[&str] = &[
        "Surrey-office",
        "Surrey-office-soft",
        "Spirit",
        "Surrey-classroom",
        "Surrey-classroom-soft",
        "Surrey-theatre",
        "Auditorium3",
        "Surrey-seminar",
        "Surrey-seminar-soft",
        "WDR-SBS",
    ];
    if let Some(idx) = HALLS.iter().position(|&k| k == stem) {
        return (700 + idx as u16, file);
    }
    (500, file)
}

/// The rooms in `folder`, ordered with the best reference listening and control rooms first.
/// Empty if there is no such folder. The sound is not checked: a broken file is listed too,
/// and [`Room::open`] tells what is wrong with it.
pub fn list(folder: &Path) -> Vec<RoomFile> {
    let mut rooms: Vec<RoomFile> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().is_file())
        // A name that is not Unicode could not be saved in a project.
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| is_wav(name))
        .map(|name| RoomFile::new(folder, name))
        .collect();
    rooms.sort_by(|a, b| room_rank(a).cmp(&room_rank(b)));
    rooms
}

fn is_wav(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("wav"))
}

/// A loaded room, as measured.
#[derive(Debug)]
pub struct Room {
    pub file: RoomFile,
    /// Of the file, in Hz.
    pub sample_rate: u32,
    /// Largest gain of any path at any frequency.
    pub peak_gain: f32,
    /// `ll, lr, rl, rr`, all of the same length.
    paths: [Vec<f32>; 4],
}

impl Room {
    /// Loads a room by its file name. The extension `.wav` may be left out.
    pub fn open(folder: &Path, file: &str) -> Result<Self, String> {
        let (file, sample_rate, paths) = open(folder, file)?;
        Ok(Self {
            file,
            sample_rate,
            peak_gain: peak_gain(&paths),
            paths,
        })
    }

    /// Length of the measurement.
    pub fn seconds(&self) -> f64 {
        self.paths[0].len() as f64 / f64::from(self.sample_rate)
    }

    /// The four responses at `sample_rate`, with the gain they have in the file. At the file's
    /// own rate they are the file's samples.
    pub fn at_rate(&self, sample_rate: f64) -> Result<Irs, String> {
        let [ll, lr, rl, rr] = fit(&self.paths, self.sample_rate, sample_rate)?;
        Ok(Irs { ll, lr, rl, rr })
    }
}

/// A loaded film room of seven speakers.
#[derive(Debug)]
pub struct FilmRoom {
    pub file: RoomFile,
    /// Of the file, in Hz.
    pub sample_rate: u32,
    /// Largest gain of any path at any frequency.
    pub peak_gain: f32,
    /// In the order of the file's channels, all of the same length.
    paths: [Vec<f32>; 14],
}

impl FilmRoom {
    /// Loads a film room by its file name. The extension `.wav` may be left out.
    pub fn open(folder: &Path, file: &str) -> Result<Self, String> {
        let (file, sample_rate, paths) = open(folder, file)?;
        Ok(Self {
            file,
            sample_rate,
            peak_gain: peak_gain(&paths),
            paths,
        })
    }

    /// Length of the measurement.
    pub fn seconds(&self) -> f64 {
        self.paths[0].len() as f64 / f64::from(self.sample_rate)
    }

    /// The responses at `sample_rate` as `[speaker][ear]`, ear 0 the left one, with the gain they
    /// have in the file. Speakers are FL, FR, FC, SL, SR, BL and BR. At the file's own rate they
    /// are the file's samples.
    pub fn at_rate(&self, sample_rate: f64) -> Result<[[Vec<f32>; 2]; 7], String> {
        let mut paths = fit(&self.paths, self.sample_rate, sample_rate)?.into_iter();
        Ok(std::array::from_fn(|_| {
            std::array::from_fn(|_| paths.next().expect("two paths for each speaker"))
        }))
    }
}

/// The facts, sample rate and responses of a room file with `N` channels.
fn open<const N: usize>(
    folder: &Path,
    file: &str,
) -> Result<(RoomFile, u32, [Vec<f32>; N]), String> {
    // The name comes from a project, which must not point outside the folder.
    if Path::new(file).file_name() != Some(file.as_ref()) {
        return Err("this is not a plain file name".to_owned());
    }
    let file = if is_wav(file) {
        file.to_owned()
    } else {
        format!("{file}.wav")
    };
    let path = folder.join(&file);
    if !path.exists() {
        return Err(format!("there is no file {file} in {}", folder.display()));
    }
    // Reading a pipe or a device might never end.
    if !path.is_file() {
        return Err("this is not a file".to_owned());
    }
    let (sample_rate, paths) = read_wav(&path)?;
    Ok((RoomFile::new(folder, file), sample_rate, paths))
}

/// The responses, measured at `from` Hz, at `to` Hz.
fn fit<const N: usize>(paths: &[Vec<f32>; N], from: u32, to: f64) -> Result<[Vec<f32>; N], String> {
    if !RATES.contains(&to) {
        return Err(format!("rooms cannot play at {to} Hz"));
    }
    let from = f64::from(from);
    let seconds = paths[0].len() as f64 / from;
    if seconds * to > (MAX_TAPS - resample::EXTRA) as f64 {
        return Err(format!(
            "it is {seconds:.1} seconds long, and at {} kHz only {:.1} seconds fit",
            to / 1000.0,
            (MAX_TAPS - resample::EXTRA) as f64 / to
        ));
    }
    Ok(resample::convert(paths, from, to))
}

/// What a file with the wrong number of channels for a room of `wanted` channels is told.
fn wrong_channels(found: u16, wanted: usize) -> String {
    let kind = match found {
        1 => "mono".to_owned(),
        2 => "stereo".to_owned(),
        4 if wanted == 14 => "a stereo room".to_owned(),
        14 if wanted == 4 => "a film room".to_owned(),
        n => format!("a file with {n} channels"),
    };
    let needs = if wanted == 4 {
        "a room needs 4 channels (left speaker to left ear, left to right, right to left, right \
         to right)"
    } else {
        "a film room needs 14 channels (for each of FL, FR, FC, SL, SR, BL and BR, the left ear \
         and then the right one)"
    };
    format!("it is {kind}, and {needs}")
}

fn read_wav<const N: usize>(path: &Path) -> Result<(u32, [Vec<f32>; N]), String> {
    let file = File::open(path).map_err(|e| format!("it cannot be opened ({e})"))?;
    let mut wav = hound::WavReader::new(BufReader::new(file))
        .map_err(|e| format!("it is not a readable WAV file ({e})"))?;
    let spec = wav.spec();
    if usize::from(spec.channels) != N {
        return Err(wrong_channels(spec.channels, N));
    }
    if spec.sample_format != hound::SampleFormat::Float || spec.bits_per_sample != 32 {
        return Err("its samples are not 32-bit float".to_owned());
    }
    let rate = f64::from(spec.sample_rate);
    if !RATES.contains(&rate) {
        return Err(format!("its sample rate of {rate} Hz is not usable"));
    }
    let length = wav.duration() as usize;
    let seconds = length as f64 / rate;
    if seconds > MAX_SECONDS {
        return Err(format!(
            "it is {seconds:.1} seconds long, and a room may have {MAX_SECONDS} at most"
        ));
    }

    // Not reserved in advance: the length is only what the file claims.
    let mut paths: [Vec<f32>; N] = std::array::from_fn(|_| Vec::new());
    for (i, sample) in wav.samples::<f32>().enumerate() {
        let sample = sample.map_err(|e| format!("it is damaged or cut short ({e})"))?;
        if !sample.is_finite() {
            return Err("it holds values that are not numbers".to_owned());
        }
        paths[i % N].push(sample);
    }
    if paths.iter().any(|path| path.len() != length) {
        return Err("it is damaged or cut short".to_owned());
    }
    if !paths.iter().flatten().any(|sample| sample.abs() > SILENCE) {
        return Err("it is silent".to_owned());
    }
    Ok((spec.sample_rate, paths))
}

fn peak_gain(paths: &[Vec<f32>]) -> f32 {
    // Padded to at least twice the length, so that no narrow peak falls between two bins.
    let size = (2 * paths[0].len()).next_power_of_two();
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(size);
    let mut spectrum = fft.make_output_vec();
    let mut peak = 0.0f32;
    for path in paths {
        let mut input = fft.make_input_vec();
        input[..path.len()].copy_from_slice(path);
        fft.process(&mut input, &mut spectrum)
            .expect("buffer lengths match the plan");
        peak = spectrum.iter().map(|bin| bin.norm()).fold(peak, f32::max);
    }
    peak
}

#[cfg(test)]
mod tests {
    use super::*;
    use hound::{SampleFormat, WavSpec, WavWriter};

    /// A folder that is deleted at the end of the test.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("rooms-{name}-{}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn wav(&self, name: &str, channels: u16, rate: u32, samples: &[f32]) {
            let spec = WavSpec {
                channels,
                sample_rate: rate,
                bits_per_sample: 32,
                sample_format: SampleFormat::Float,
            };
            let mut wav = WavWriter::create(self.0.join(name), spec).unwrap();
            for &sample in samples {
                wav.write_sample(sample).unwrap();
            }
            wav.finalize().unwrap();
        }

        fn text(&self, name: &str, text: &str) {
            fs::write(self.0.join(name), text).unwrap();
        }

        fn error(&self, name: &str) -> String {
            Room::open(&self.0, name).expect_err(name)
        }

        fn film_error(&self, name: &str) -> String {
            FilmRoom::open(&self.0, name).expect_err(name)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn channels_and_samples_are_kept() {
        let folder = Folder::new("order");
        folder.wav("a.wav", 4, 48_000, &[1., 2., 3., 4., 5., 6., 7., 8.]);
        for name in ["a.wav", "a"] {
            let room = Room::open(&folder.0, name).unwrap();
            assert_eq!(room.file.file, "a.wav");
            assert_eq!(room.seconds(), 2.0 / 48_000.0);
            assert_eq!(room.peak_gain, 12.0);
            let irs = room.at_rate(48_000.0).unwrap();
            assert_eq!(
                [irs.ll, irs.lr, irs.rl, irs.rr],
                [[1., 5.], [2., 6.], [3., 7.], [4., 8.]]
            );
        }
    }

    #[test]
    fn a_film_room_keeps_speakers_and_ears() {
        let folder = Folder::new("film");
        let samples: Vec<f32> = (1..=28u8).map(f32::from).collect();
        folder.wav("a.wav", 14, 48_000, &samples);
        folder.text("a.json", r#"{"name": "Film"}"#);
        let room = FilmRoom::open(&folder.0, "a").unwrap();
        assert_eq!((room.file.name(), room.seconds()), ("Film", 2.0 / 48_000.0));
        assert_eq!(room.peak_gain, 14.0 + 28.0);
        let paths = room.at_rate(48_000.0).unwrap();
        for (speaker, ears) in paths.iter().enumerate() {
            for (ear, path) in ears.iter().enumerate() {
                let first = (2 * speaker + ear + 1) as f32;
                assert_eq!(path[..], [first, first + 14.0]);
            }
        }
        for rate in [44_100.0, 96_000.0] {
            let paths = room.at_rate(rate).unwrap();
            let length = paths[0][0].len();
            assert!(paths.iter().flatten().all(|path| path.len() == length));
        }
        assert!(room.at_rate(0.0).is_err());
        assert_eq!(list(&folder.0)[0].name(), "Film");
    }

    #[test]
    fn stereo_and_film_rooms_are_told_apart() {
        let folder = Folder::new("kinds");
        folder.wav("stereo.wav", 4, 48_000, &[0.5; 8]);
        folder.wav("film.wav", 14, 48_000, &[0.5; 28]);
        folder.wav("two.wav", 2, 48_000, &[0.5; 8]);
        for (error, reason) in [
            (folder.error("film.wav"), "it is a film room"),
            (folder.film_error("stereo.wav"), "it is a stereo room"),
            (folder.film_error("two.wav"), "it is stereo, and a film"),
        ] {
            assert!(error.contains(reason), "{error}");
        }
        assert!(folder.film_error("../a.wav").contains("plain file name"));
    }

    #[test]
    fn unusable_files_give_a_reason() {
        let folder = Folder::new("bad");
        for (name, channels, samples, reason) in [
            ("mono.wav", 1, vec![0.5; 8], "it is mono"),
            ("stereo.wav", 2, vec![0.5; 8], "it is stereo"),
            ("three.wav", 3, vec![0.5; 9], "3 channels"),
            ("empty.wav", 4, vec![], "silent"),
            ("silent.wav", 4, vec![0.0; 400], "silent"),
            ("faint.wav", 4, vec![1e-9; 400], "silent"),
            ("nan.wav", 4, vec![0.5, 0.5, f32::NAN, 0.5], "not numbers"),
            (
                "inf.wav",
                4,
                vec![0.5, f32::INFINITY, 0.5, 0.5],
                "not numbers",
            ),
            ("long.wav", 4, vec![0.5; 4 * 80_001], "10.0 seconds long"),
        ] {
            folder.wav(name, channels, 8000, &samples);
            let error = folder.error(name);
            assert!(error.contains(reason), "{name}: {error}");
        }
        folder.wav("rate.wav", 4, 100, &[0.5; 4]);
        assert!(folder.error("rate.wav").contains("sample rate"));

        folder.text("text.wav", "not a sound file");
        assert!(folder.error("text.wav").contains("not a readable WAV"));
        fs::create_dir(folder.0.join("folder.wav")).unwrap();
        assert!(folder.error("folder.wav").contains("not a file"));
        assert!(folder.error("absent.wav").contains("there is no file"));
        for name in ["", "..", "../a.wav", "/etc/passwd", "sub/a.wav"] {
            assert!(folder.error(name).contains("plain file name"), "{name}");
        }

        let int = WavSpec {
            channels: 4,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        let mut wav = WavWriter::create(folder.0.join("int.wav"), int).unwrap();
        for _ in 0..4 {
            wav.write_sample(1i16).unwrap();
        }
        wav.finalize().unwrap();
        assert!(folder.error("int.wav").contains("32-bit float"));
    }

    /// Every cut and every damaged header byte gives a room or a reason, never a panic.
    #[test]
    fn damaged_files_do_not_panic() {
        let folder = Folder::new("damaged");
        folder.wav("whole.wav", 4, 48_000, &[0.5; 64]);
        let whole = fs::read(folder.0.join("whole.wav")).unwrap();
        let path = folder.0.join("x.wav");
        for length in 0..whole.len() {
            fs::write(&path, &whole[..length]).unwrap();
            folder.error("x.wav");
        }
        let header = whole.len() - 64 * 4;
        for at in 0..header {
            for value in [0, 1, 2, 3, 5, 8, 16, 64, 127, 128, 254, 255] {
                let mut bytes = whole.clone();
                bytes[at] = value;
                fs::write(&path, &bytes).unwrap();
                let _ = Room::open(&folder.0, "x.wav");
            }
        }
    }

    #[test]
    fn lists_rooms_with_their_facts() {
        let folder = Folder::new("list");
        for name in ["b.wav", "A.WAV", "c.d.wav", "notes.txt"] {
            folder.text(name, "");
        }
        fs::create_dir(folder.0.join("folder.wav")).unwrap();
        folder.text(
            "b.json",
            r#"{"name": "Room B", "width_m": 6.5, "approximate": ["width_m"], "new": 1}"#,
        );
        folder.text("c.d.json", r#"{"height_m": -2}"#);

        let rooms = list(&folder.0);
        let names: Vec<_> = rooms.iter().map(|r| (r.file.as_str(), r.name())).collect();
        assert_eq!(
            names,
            [("A.WAV", "A"), ("b.wav", "Room B"), ("c.d.wav", "c.d")]
        );
        let info = &rooms[1].info;
        assert_eq!((info.width_m, info.depth_m), (Some(6.5), None));
        assert!(info.is_approximate("width_m") && !info.is_approximate("depth_m"));
        assert_eq!(rooms[1].info_error, None);
        // A wrong fact is reported, and none of the file is believed.
        assert_eq!(rooms[2].info, RoomInfo::default());
        assert!(rooms[2].info_error.as_ref().unwrap().contains("height_m"));
        assert!(list(&folder.0.join("absent")).is_empty());

        for broken in [
            "",
            "[1]",
            "{",
            r#"{"width_m": 1e39}"#,
            r#"{"width_m": "6"}"#,
        ] {
            folder.text("b.json", broken);
            assert!(
                RoomInfo::read(&folder.0.join("b.json")).is_err(),
                "{broken}"
            );
        }
    }

    /// The files for the five known rooms parse, and carry the credit.
    #[test]
    fn supplied_info_files_are_valid() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/room-info");
        for name in ["CR1", "CR1-100ms", "CR7", "CR7-100ms", "CR7-50ms"] {
            let info = RoomInfo::read(&folder.join(name).with_extension("json")).unwrap();
            assert!(info.name.is_some(), "{name}");
            assert!(info.credit.unwrap().contains("Zenodo 3930833, CC BY 4.0"));
            assert_eq!(info.ear_height_m, Some(1.27));
        }
    }

    #[test]
    fn supplied_film_info_files_are_valid() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/room-info/film");
        for name in ["CR1", "CR7"] {
            let info = RoomInfo::read(&folder.join(name).with_extension("json")).unwrap();
            assert!(info.name.unwrap().ends_with("(7.1)"), "{name}");
            let credit = info.credit.unwrap();
            assert!(credit.contains("Zenodo 3930833, CC BY 4.0"));
            assert!(credit.ends_with("Converted room files: CC BY-SA 4.0."));
            assert_eq!(info.ear_height_m, Some(1.27));
        }
    }

    #[test]
    fn a_room_too_long_for_the_rate_gives_a_reason() {
        let room = Room {
            file: RoomFile::new(Path::new("/nonexistent"), "x.wav".to_owned()),
            sample_rate: 48_000,
            peak_gain: 1.0,
            paths: std::array::from_fn(|_| vec![0.5; 480_000]),
        };
        assert_eq!(room.at_rate(48_000.0).unwrap().ll.len(), 480_000);
        let error = room.at_rate(192_000.0).err().unwrap();
        assert!(error.contains("only 2.6 seconds fit"), "{error}");
        assert!(room.at_rate(f64::NAN).is_err() && room.at_rate(0.0).is_err());
    }

    #[test]
    fn best_listening_and_control_rooms_come_before_halls_and_shortened_copies() {
        let folder = Folder::new("ranked");
        for name in [
            "WDR-SBS.wav",
            "Auditorium3.wav",
            "CR7-50ms.wav",
            "CustomRef.wav",
            "CR7-Tight.wav",
            "Surrey-LR.wav",
        ] {
            folder.text(name, "");
        }
        folder.text("CustomRef.json", r#"{"name": "Reference Room", "priority": 18}"#);
        let ordered: Vec<_> = list(&folder.0).into_iter().map(|r| r.file).collect();
        assert_eq!(
            ordered,
            [
                "CR7-Tight.wav",
                "CustomRef.wav",
                "Surrey-LR.wav",
                "Auditorium3.wav",
                "WDR-SBS.wav",
                "CR7-50ms.wav",
            ]
        );
    }
}
