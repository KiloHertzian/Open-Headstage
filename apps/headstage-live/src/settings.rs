//! What the window remembers from one start to the next.

use crate::engine::Output;
use crate::handle::VOLUME_DB;
use crate::rules::Rules;
use headstage_dsp::{RoomSpec, ToneSettings};
use headstage_ui::{Look, View};
use serde_json::{Value, json};
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Where the volume starts if the file does not tell it. Missing the saved one must not make the
/// sound jump to full loudness.
const CAREFUL_DB: f64 = -30.0;
/// No settings file is longer than this many bytes.
const MOST: u64 = 65_536;
/// A change is saved when nothing else has changed for this long.
const CALM: Duration = Duration::from_millis(500);

const LOOKS: [(Look, &str); 3] = [
    (Look::Graphite, "graphite"),
    (Look::Green, "green"),
    (Look::Paper, "paper"),
];

#[derive(Clone, Debug, PartialEq)]
pub struct ChainSettings {
    pub input: Option<String>,
    pub transient: Option<String>,
    pub transient_on: bool,
    pub transient_mix: f32,
    pub ear: Option<String>,
    pub computed_on: bool,
    pub width_m: f32,
    pub depth_m: f32,
    pub distance_m: f32,
    pub angle_deg: f32,
    pub decay_s: f32,
    pub liveliness: f32,
    pub bass_db: f32,
    pub treble_db: f32,
    pub in_ear_pinna: bool,
    pub head_tracking: bool,
}

impl Default for ChainSettings {
    fn default() -> Self {
        let spec = RoomSpec::default();
        Self {
            input: None,
            transient: None,
            transient_on: false,
            transient_mix: 1.0,
            ear: None,
            computed_on: false,
            width_m: spec.width_m,
            depth_m: spec.depth_m,
            distance_m: spec.speaker_distance_m,
            angle_deg: spec.speaker_angle_deg,
            decay_s: spec.decay_s,
            liveliness: spec.liveliness,
            bass_db: 0.0,
            treble_db: 0.0,
            in_ear_pinna: false,
            head_tracking: false,
        }
    }
}

impl ChainSettings {
    pub fn room_spec(&self) -> RoomSpec {
        RoomSpec {
            width_m: self.width_m,
            depth_m: self.depth_m,
            speaker_distance_m: self.distance_m,
            speaker_angle_deg: self.angle_deg,
            decay_s: self.decay_s,
            liveliness: self.liveliness,
            ..RoomSpec::default()
        }
        .clamp()
    }

    pub fn tone(&self) -> ToneSettings {
        ToneSettings {
            bass_db: self.bass_db,
            treble_db: self.treble_db,
            in_ear_pinna: self.in_ear_pinna,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub room: Option<PathBuf>,
    /// The file name of the film room in its folder, or `None` for the usual one.
    pub film_room: Option<String>,
    /// The node name of the output to play on, or `None` to follow the system.
    pub output: Option<String>,
    /// The person turned the room off. What a rule does is never saved here.
    pub bypass: bool,
    pub rules: Rules,
    pub volume_db: f64,
    /// The headphone correction is heard, if there is one, and not the plain sound beside it.
    /// Which one there is the folder of the corrections remembers.
    pub corrected: bool,
    pub view: View,
    pub look: Look,
    pub chain: ChainSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            room: None,
            film_room: None,
            output: None,
            bypass: false,
            rules: Rules::default(),
            volume_db: 0.0,
            corrected: true,
            view: View::Seat,
            look: Look::Graphite,
            chain: ChainSettings::default(),
        }
    }
}

impl Settings {
    /// Whatever `value` does not say, or says wrongly, stays as usual, only the volume is low.
    /// The second value is false if the volume is not the saved one.
    fn read(value: &Value) -> (Self, bool) {
        let usual = Self::default();
        let volume = value["volume_db"]
            .as_f64()
            .filter(|db| *db <= *VOLUME_DB.end())
            .map(|db| db.max(*VOLUME_DB.start()));
        let view = value["view"].as_str();
        let look = value["look"].as_str();
        let headphones = &value["only_with"];
        let only_with = headphones["name"].as_str().map(|name| Output {
            name: name.to_owned(),
            description: headphones["title"].as_str().unwrap_or(name).to_owned(),
        });
        let ch = &value["chain"];
        let f32_at = |k: &str, d: f32, lo: f32, hi: f32| {
            ch[k]
                .as_f64()
                .map(|v| (v as f32).clamp(lo, hi))
                .unwrap_or(d)
        };
        let def_c = ChainSettings::default();
        let chain = ChainSettings {
            input: ch["input"].as_str().map(str::to_owned),
            transient: ch["transient"].as_str().map(str::to_owned),
            transient_on: ch["transient_on"].as_bool().unwrap_or(false),
            transient_mix: f32_at("transient_mix", def_c.transient_mix, 0.0, 1.0),
            ear: ch["ear"].as_str().map(str::to_owned),
            computed_on: ch["computed_on"].as_bool().unwrap_or(false),
            width_m: f32_at("width_m", def_c.width_m, 2.0, 20.0),
            depth_m: f32_at("depth_m", def_c.depth_m, 2.0, 20.0),
            distance_m: f32_at("distance_m", def_c.distance_m, 0.4, 8.0),
            angle_deg: f32_at("angle_deg", def_c.angle_deg, 5.0, 90.0),
            decay_s: f32_at("decay_s", def_c.decay_s, 0.08, 2.0),
            liveliness: f32_at("liveliness", def_c.liveliness, 0.0, 1.0),
            bass_db: f32_at("bass_db", 0.0, -12.0, 12.0),
            treble_db: f32_at("treble_db", 0.0, -12.0, 12.0),
            in_ear_pinna: ch["in_ear_pinna"].as_bool().unwrap_or(false),
            head_tracking: ch["head_tracking"].as_bool().unwrap_or(false),
        };
        let settings = Self {
            room: value["room"].as_str().map(PathBuf::from),
            film_room: value["film_room"].as_str().map(str::to_owned),
            output: value["output"].as_str().map(str::to_owned),
            bypass: value["bypass"].as_bool().unwrap_or(usual.bypass),
            rules: Rules {
                only_with,
                off_for_steam: value["off_for_steam"].as_bool().unwrap_or(false),
            },
            volume_db: volume.unwrap_or(CAREFUL_DB),
            corrected: value["corrected"].as_bool().unwrap_or(usual.corrected),
            view: View::ALL
                .into_iter()
                .find(|v| view == Some(v.name()))
                .unwrap_or(usual.view),
            look: LOOKS
                .into_iter()
                .find(|(_, name)| look == Some(name))
                .map_or(usual.look, |(look, _)| look),
            chain,
        };
        (settings, volume.is_some())
    }

    fn write(&self) -> String {
        let look = LOOKS.iter().find(|(look, _)| *look == self.look);
        let headphones = self.rules.only_with.as_ref();
        let c = &self.chain;
        let value = json!({
            // A path that is not Unicode cannot be written down, so it is forgotten.
            "room": self.room.as_deref().and_then(Path::to_str),
            "film_room": self.film_room,
            "output": self.output,
            "bypass": self.bypass,
            "only_with": headphones.map(|o| json!({"name": o.name, "title": o.description})),
            "off_for_steam": self.rules.off_for_steam,
            "volume_db": self.volume_db,
            "corrected": self.corrected,
            "view": self.view.name(),
            "look": look.map(|(_, name)| name),
            "chain": {
                "input": c.input,
                "transient": c.transient,
                "transient_on": c.transient_on,
                "transient_mix": c.transient_mix,
                "ear": c.ear,
                "computed_on": c.computed_on,
                "width_m": c.width_m,
                "depth_m": c.depth_m,
                "distance_m": c.distance_m,
                "angle_deg": c.angle_deg,
                "decay_s": c.decay_s,
                "liveliness": c.liveliness,
                "bass_db": c.bass_db,
                "treble_db": c.treble_db,
                "in_ear_pinna": c.in_ear_pinna,
                "head_tracking": c.head_tracking,
            }
        });
        format!("{value:#}\n")
    }
}

/// The settings file, or `None` if the system does not say where settings belong.
pub fn path() -> Option<PathBuf> {
    let folder = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(dirs::config_dir)
        .or_else(|| std::env::home_dir().map(|h| h.join(".config")))
        .filter(|p| p.is_absolute())?;
    Some(folder.join("open-headstage/live.json"))
}

/// Optional explicit snapshot preset file (`Save preset` / `Load saved preset`).
pub fn preset_path() -> Option<PathBuf> {
    path().map(|p| p.with_file_name("saved-preset.json"))
}

pub fn save_preset(settings: &Settings) -> std::io::Result<()> {
    let Some(p) = preset_path() else {
        return Err(std::io::Error::new(ErrorKind::NotFound, "no config directory"));
    };
    save(&p, settings)
}

pub fn load_preset() -> Option<Settings> {
    let p = preset_path()?;
    if !p.is_file() {
        return None;
    }
    Some(load(Some(&p)).0)
}

/// The saved settings, and what the user must know about them.
pub fn load(path: Option<&Path>) -> (Settings, Option<String>) {
    let Some(path) = path else {
        return (Settings::default(), None);
    };
    let mut text = String::new();
    let read = File::open(path).and_then(|file| file.take(MOST).read_to_string(&mut text));
    let result = match read {
        Err(e) if e.kind() == ErrorKind::NotFound => return (Settings::default(), None),
        Err(e) => Err(e.to_string()),
        Ok(_) => serde_json::from_str(&text).map_err(|e| e.to_string()),
    };
    let (value, why) = match result {
        Ok(value) => (value, "the volume is missing".into()),
        Err(e) => (Value::Null, e),
    };
    let (settings, whole) = Settings::read(&value);
    let notice = format!("The saved settings cannot be read ({why}), so the volume starts low.");
    (settings, (!whole).then_some(notice))
}

/// Writes the settings beside the file first, so that a crash leaves the old or the new ones.
fn save(path: &Path, settings: &Settings) -> std::io::Result<()> {
    // The file may be a link to where the user really keeps it.
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let new = path.with_extension(format!("json.{}", std::process::id()));
    let written = File::create(&new).and_then(|mut file| {
        file.write_all(settings.write().as_bytes())?;
        file.sync_all()
    });
    let done = written.and_then(|()| fs::rename(&new, &path));
    if done.is_err() {
        let _ = fs::remove_file(&new);
    }
    done
}

/// Holds the settings of the running program and saves them some time after they change.
pub struct Keeper {
    path: Option<PathBuf>,
    state: Mutex<State>,
    /// Held while the file is written.
    disk: Mutex<()>,
}

struct State {
    now: Settings,
    saved: Settings,
    /// When something last changed that is not saved yet.
    changed: Option<Instant>,
    /// Whether this program may write the file.
    allowed: bool,
}

impl Keeper {
    /// `saved` is what the file says. Only what the user changes in the window is added to it, not
    /// what the command line says for one run.
    pub fn new(path: Option<PathBuf>, saved: Settings) -> Self {
        let state = State {
            changed: None,
            now: saved.clone(),
            saved,
            allowed: false,
        };
        Self {
            path,
            state: Mutex::new(state),
            disk: Mutex::new(()),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Nothing is written before this. Call it when the sound runs through this program: a
    /// second copy that is about to leave must not write over the settings of the first.
    pub fn allow(&self) {
        self.state().allowed = true;
    }

    pub fn now(&self) -> Settings {
        self.state().now.clone()
    }

    /// Whether something still waits to be saved.
    pub fn waits(&self) -> bool {
        self.state().changed.is_some()
    }

    /// `off` tells whether the person has turned the room off. A rule can end that choice.
    pub fn note_bypass(&self, off: bool) {
        if self.now().bypass != off {
            self.change(|s| s.bypass = off);
        }
    }

    pub fn note_corrected(&self, corrected: bool) {
        if self.now().corrected != corrected {
            self.change(|s| s.corrected = corrected);
        }
    }

    pub fn change(&self, change: impl FnOnce(&mut Settings)) {
        let mut state = self.state();
        change(&mut state.now);
        state.changed = Some(Instant::now());
    }

    /// Saves if the last change is some time ago. Call it now and then.
    ///
    /// # Errors
    ///
    /// A sentence for the user, once for every change that cannot be saved.
    pub fn save_when_calm(&self) -> Result<(), String> {
        let calm = |at: Instant| at.elapsed() >= CALM;
        if self.state().changed.is_some_and(calm) {
            self.save()
        } else {
            Ok(())
        }
    }

    /// Saves at once whatever is not saved yet.
    ///
    /// # Errors
    ///
    /// A sentence for the user.
    pub fn save(&self) -> Result<(), String> {
        let _disk = self.disk.lock().unwrap_or_else(|e| e.into_inner());
        let mut state = self.state();
        if !state.allowed {
            return Ok(());
        }
        state.changed = None;
        let now = state.now.clone();
        if now == state.saved {
            return Ok(());
        }
        // The window must not wait for the disk.
        drop(state);
        if let Some(path) = &self.path {
            save(path, &now).map_err(|e| format!("The settings could not be saved: {e}."))?;
        }
        self.state().saved = now;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::room::tests::TempDir;

    fn some() -> Settings {
        Settings {
            room: Some("/rooms/Zürich \"A\".wav".into()),
            film_room: Some("Kino \"B\".wav".into()),
            output: Some("alsa_output.usb \"B\"".into()),
            bypass: true,
            rules: Rules {
                only_with: Some(Output {
                    name: "alsa_output.usb \"B\"".into(),
                    description: "Kopfhörer".into(),
                }),
                off_for_steam: true,
            },
            volume_db: -23.5,
            corrected: false,
            view: View::Knobs,
            look: Look::Paper,
            chain: ChainSettings::default(),
        }
    }

    #[test]
    fn everything_comes_back() {
        let dir = TempDir::new("settings-back");
        let file = dir.0.join("not yet there/live.json");
        for view in View::ALL {
            for (look, _) in LOOKS {
                let settings = Settings {
                    view,
                    look,
                    ..some()
                };
                save(&file, &settings).unwrap();
                assert_eq!(load(Some(&file)), (settings, None));
            }
        }
        let all = fs::read_dir(file.parent().unwrap()).unwrap().count();
        assert_eq!(all, 1, "nothing is left beside it");
    }

    /// The version before this one saved nothing: no file is no fault, and all is as it was.
    #[test]
    fn no_file_is_the_usual_start() {
        let dir = TempDir::new("settings-none");
        let usual = Settings {
            room: None,
            film_room: None,
            output: None,
            bypass: false,
            rules: Rules {
                only_with: None,
                off_for_steam: false,
            },
            volume_db: 0.0,
            corrected: true,
            view: View::Seat,
            look: Look::Graphite,
            chain: ChainSettings::default(),
        };
        assert_eq!(load(Some(&dir.0.join("live.json"))), (usual.clone(), None));
        assert_eq!(load(None), (usual, None));
    }

    #[test]
    fn a_volume_that_is_lost_is_never_loud() {
        let dir = TempDir::new("settings-odd");
        let file = dir.0.join("live.json");
        for text in [
            "",
            "{",
            "[]",
            "null",
            "{}",
            r#"{"volume_db": null}"#,
            r#"{"volume_db": "-20"}"#,
            r#"{"volume_db": 12}"#,
            r#"{"volume_db": 1e999}"#,
        ] {
            fs::write(&file, text).unwrap();
            let (settings, notice) = load(Some(&file));
            assert_eq!(settings.volume_db, -30.0, "{text}");
            assert!(notice.is_some(), "{text}");
        }
        fs::write(&file, [0xff, 0xfe, 0]).unwrap();
        assert_eq!(load(Some(&file)).0.volume_db, -30.0);
        assert_eq!(load(Some(&dir.0)).0.volume_db, -30.0, "a folder");
        fs::write(&file, r#"{"volume_db": -99}"#).unwrap();
        assert_eq!(load(Some(&file)).0.volume_db, -60.0);
    }

    #[test]
    fn one_wrong_entry_does_not_spoil_the_others() {
        let text = r#"{"room": 7, "film_room": 7, "output": [1], "bypass": "yes", "volume_db": -20, "view": "Attic",
                       "look": "paper", "later": [1], "only_with": "x", "off_for_steam": 1}"#;
        let (settings, whole) = Settings::read(&serde_json::from_str(text).unwrap());
        assert!(whole);
        let expected = Settings {
            volume_db: -20.0,
            look: Look::Paper,
            ..Settings::default()
        };
        assert_eq!(settings, expected);
    }

    fn keeper(dir: &TempDir) -> (Keeper, PathBuf) {
        let file = dir.0.join("live.json");
        let keeper = Keeper::new(Some(file.clone()), Settings::default());
        (keeper, file)
    }

    #[test]
    fn changes_are_saved_once_they_come_to_rest() {
        let dir = TempDir::new("settings-calm");
        let (keeper, file) = keeper(&dir);
        keeper.allow();
        keeper.save().unwrap();
        assert!(!file.exists(), "nothing has changed");
        keeper.change(|s| s.volume_db = -10.0);
        keeper.save_when_calm().unwrap();
        assert!(!file.exists(), "too early");
        std::thread::sleep(CALM + Duration::from_millis(30));
        keeper.save_when_calm().unwrap();
        assert_eq!(load(Some(&file)).0.volume_db, -10.0);
        fs::remove_file(&file).unwrap();
        keeper.save_when_calm().unwrap();
        keeper.save().unwrap();
        assert!(!file.exists(), "saved only once");
        keeper.change(|s| s.bypass = true);
        keeper.save().unwrap();
        assert!(load(Some(&file)).0.bypass, "leaving does not wait");
    }

    #[test]
    fn the_end_of_a_choice_is_saved_and_nothing_else() {
        let dir = TempDir::new("settings-bypass");
        let (keeper, file) = keeper(&dir);
        keeper.allow();
        keeper.note_bypass(false);
        assert!(!keeper.waits(), "it was so");
        keeper.note_bypass(true);
        assert!(keeper.waits());
        keeper.save().unwrap();
        assert!(load(Some(&file)).0.bypass && !keeper.waits());
        keeper.note_bypass(false);
        assert!(!keeper.now().bypass);
        keeper.save().unwrap();
        keeper.note_corrected(true);
        assert!(!keeper.waits(), "it was so");
        keeper.note_corrected(false);
        keeper.save().unwrap();
        assert!(!load(Some(&file)).0.corrected);
    }

    #[test]
    fn a_copy_without_sound_writes_nothing() {
        let dir = TempDir::new("settings-second");
        let (keeper, file) = keeper(&dir);
        keeper.change(|s| s.volume_db = -1.0);
        keeper.save().unwrap();
        assert!(!file.exists());
        keeper.allow();
        keeper.save().unwrap();
        assert_eq!(load(Some(&file)).0.volume_db, -1.0);
    }

    #[test]
    fn a_failure_is_told_and_leaves_nothing_behind() {
        let dir = TempDir::new("settings-fail");
        let file = dir.0.join("live.json");
        // A folder in its place cannot be replaced by a file.
        fs::create_dir(&file).unwrap();
        fs::write(file.join("x"), "").unwrap();
        let keeper = Keeper::new(Some(file), Settings::default());
        keeper.allow();
        keeper.change(|s| *s = some());
        assert!(keeper.save().unwrap_err().contains("could not be saved"));
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
        assert_eq!(keeper.save_when_calm(), Ok(()), "told once");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_stays_a_link() {
        let dir = TempDir::new("settings-link");
        let real = dir.0.join("real.json");
        let link = dir.0.join("live.json");
        save(&real, &Settings::default()).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        save(&link, &some()).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(load(Some(&real)).0, some());
    }
}
