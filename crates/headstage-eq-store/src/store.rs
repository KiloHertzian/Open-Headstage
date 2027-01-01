//! The folder on the device: corrections that were downloaded, the user's own targets, and what
//! was chosen.

use crate::record::{self, Record};
use crate::{Catalogue, Fetch, Headphone, names};
use headstage_eq::{
    Curve, EqProfile, Limits, TargetCurve, fit, parse_csv_column, parse_measurement_csv,
    parse_parametric_eq,
};
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime};

/// Room for about a thousand headphones.
pub const DEFAULT_SIZE_CAP: u64 = 50_000_000;

const SOURCE: &str = "https://raw.githubusercontent.com/jaakkopasanen/AutoEq";
/// More than any file that is asked for.
const MAX_DOWNLOAD: usize = 4 << 20;
const MAX_PATH: usize = 500;
/// As many filters as AutoEq uses.
const BANDS: usize = 10;

const ENTRY: &str = "eq-";
const TARGET: &str = "target-";
const CHOICE: &str = "choice";
const TEMPORARY: &str = ".tmp";
/// Nobody is still writing a file this old.
const ABANDONED: Duration = Duration::from_secs(600);

/// What went wrong, in sentences for the user.
#[derive(Clone, Debug)]
pub struct StoreError(String);

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StoreError {}

/// What is kept for one headphone.
#[derive(Clone, Debug)]
pub struct Entry {
    /// AutoEq's own correction, for the target AutoEq chose.
    pub profile: EqProfile,
    /// For fitting to another target. Empty where [`Catalogue::has_measurement`] is false.
    pub measurement: Curve,
    /// The target AutoEq used, if the file has it.
    pub target: Option<Curve>,
    /// The state of the AutoEq repository it came from.
    pub source_commit: String,
}

/// What the user chose.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Choice {
    /// No correction, "my headphone amp already corrects this". Two corrections on top of each
    /// other sound wrong, so this is the default.
    #[default]
    None,
    Headphone {
        headphone: Headphone,
        /// The name of a target from [`Store::targets`], or `None` for AutoEq's own correction.
        target: Option<String>,
    },
}

/// Two programs can use the same folder at the same time. Every file is written under another name
/// first and then renamed, so it is there as a whole or not at all.
pub struct Store<F: Fetch> {
    dir: PathBuf,
    fetch: F,
    catalogue: Catalogue,
    size_cap: u64,
}

impl<F: Fetch> Store<F> {
    /// `dir` is for the store alone and is made if it is not there. The system may empty a cache
    /// folder (Android does), and then nothing is there offline, so a folder for files is better.
    pub fn open(dir: impl Into<PathBuf>, fetch: F) -> Result<Self, StoreError> {
        let dir = dir.into();
        fs::create_dir_all(&dir).map_err(|error| {
            StoreError(format!(
                "The folder for headphone corrections could not be made: {error}."
            ))
        })?;
        Ok(Self {
            dir,
            fetch,
            catalogue: Catalogue::bundled(),
            size_cap: DEFAULT_SIZE_CAP,
        })
    }

    pub fn catalogue(&self) -> &Catalogue {
        &self.catalogue
    }

    /// The correction and the measurement of a headphone: from the device if they are there and
    /// undamaged, else downloaded and kept. A download takes as long as [`Fetch`] takes.
    pub fn get(&self, headphone: &Headphone) -> Result<Entry, StoreError> {
        check(headphone)?;
        match self.cached(headphone) {
            Some(entry) => Ok(entry),
            None => self.refresh(headphone),
        }
    }

    /// Whether [`get`](Self::get) needs no network for this headphone.
    pub fn is_cached(&self, headphone: &Headphone) -> bool {
        check(headphone).is_ok() && self.cached(headphone).is_some()
    }

    /// Downloads a headphone again, from the state of AutoEq that this version of the app knows.
    /// If that fails, what was there stays.
    pub fn refresh(&self, headphone: &Headphone) -> Result<Entry, StoreError> {
        check(headphone)?;
        let name = &headphone.name;
        let correction = self.download(headphone, " ParametricEQ.txt")?;
        let measurement = if self.catalogue.has_measurement(headphone) {
            Some(self.download(headphone, ".csv")?)
        } else {
            None
        };
        let commit = &self.catalogue.commit;
        let entry = entry(&correction, measurement.as_deref(), commit).map_err(|problem| {
            StoreError(format!(
                "What was downloaded for {name} is not a headphone correction: {problem}. Some \
                 networks answer with their own page until you sign in to them."
            ))
        })?;
        let file = entry_file(headphone);
        let mut fields = vec![
            ("path", headphone.path.as_str()),
            ("commit", commit),
            ("correction", &correction),
        ];
        fields.extend(measurement.as_deref().map(|csv| ("measurement", csv)));
        self.write(&file, &fields)?;
        self.trim(Some(&file));
        Ok(entry)
    }

    /// The correction of a headphone for a target from [`targets`](Self::targets), or AutoEq's own
    /// correction without one. Fitting to a target takes a good part of a second. Ask
    /// [`TargetCurve::mismatch`] whether the target suits the headphone.
    pub fn correction(
        &self,
        headphone: &Headphone,
        target: Option<&str>,
    ) -> Result<EqProfile, StoreError> {
        let entry = self.get(headphone)?;
        let Some(wanted) = target else {
            return Ok(entry.profile);
        };
        if entry.measurement.points.is_empty() {
            return Err(StoreError(format!(
                "AutoEq has its own correction for the {} as measured by {}, and not the \
                 measurement, so it cannot be fitted to another target. Another measurement of \
                 the same headphone may be in the list.",
                headphone.name, headphone.measurer
            )));
        }
        let target = self.targets().into_iter().find(|t| t.name == wanted);
        let target =
            target.ok_or_else(|| StoreError(format!("There is no target named \"{wanted}\".")))?;
        Ok(fit(&entry.measurement, &target, BANDS, &Limits::default()))
    }

    fn download(&self, headphone: &Headphone, ending: &str) -> Result<String, StoreError> {
        let Headphone { name, path, .. } = headphone;
        let place = encode(&format!("{path}/{name}{ending}"));
        let url = format!("{SOURCE}/{}/results/{place}", self.catalogue.commit);
        let bytes = self.fetch.fetch(&url).map_err(|error| {
            let kept = if self.cached(headphone).is_some() {
                "The one on this device is still there."
            } else {
                "Connect to the internet and try again."
            };
            StoreError(format!(
                "The correction for {name} could not be downloaded: {error}. {kept}"
            ))
        })?;
        if bytes.len() > MAX_DOWNLOAD {
            return Err(StoreError(format!(
                "What was downloaded for {name} is far too large for a headphone correction."
            )));
        }
        String::from_utf8(bytes).map_err(|_| {
            StoreError(format!(
                "What was downloaded for {name} is not a text file."
            ))
        })
    }

    fn cached(&self, headphone: &Headphone) -> Option<Entry> {
        let file = entry_file(headphone);
        let record = self.read(&file)?;
        if record.get("path")? != headphone.path {
            return None;
        }
        let entry = entry(
            record.get("correction")?,
            record.get("measurement"),
            record.get("commit")?,
        );
        let entry = entry.ok()?;
        // Those not used for longest go first when room is needed. Failing to note it is no harm.
        if let Ok(file) = File::options().append(true).open(self.dir.join(file)) {
            let _ = file.set_modified(SystemTime::now());
        }
        Some(entry)
    }

    /// The targets that come with the app, then the user's own by name.
    pub fn targets(&self) -> Vec<TargetCurve> {
        let mut own: Vec<TargetCurve> = self
            .files()
            .into_iter()
            .filter(|file| file.name.starts_with(TARGET) && !file.is_temporary())
            .filter_map(|file| read_target(&self.read(&file.name)?))
            .collect();
        own.sort_by(|a, b| a.name.cmp(&b.name));
        let mut targets = TargetCurve::bundled();
        targets.extend(own);
        targets
    }

    /// Keeps a target of the user's, usually from [`TargetCurve::from_csv`]. One with the same
    /// name is replaced, but not one that comes with the app.
    pub fn import_target(&self, target: &TargetCurve) -> Result<(), StoreError> {
        let name = target.name.as_str();
        if name.trim().is_empty() {
            return Err(StoreError("The target needs a name.".into()));
        }
        if TargetCurve::bundled().iter().any(|t| t.name == name) {
            return Err(StoreError(format!(
                "\"{name}\" is the name of a target that comes with the app. Choose another name."
            )));
        }
        let mut points = String::from("frequency,raw\n");
        for (hz, db) in &target.curve.points {
            points += &format!("{hz},{db}\n");
        }
        let shelf = target.bass_shelf_db.to_string();
        let tilt = target.tilt_db_per_octave.to_string();
        let fields = [
            ("name", name),
            ("rig", names::of_rig(target.rig)),
            ("form", names::of_form(target.form)),
            ("shelf", &shelf),
            ("tilt", &tilt),
            ("credit", &target.credit),
            ("licence", &target.licence),
            ("points", &points),
        ];
        // What is written must read back, or the target would be gone without a word.
        let again = record::read(&record::write(&fields)).and_then(|r| read_target(&r));
        if again.is_none() {
            return Err(StoreError(format!(
                "The target \"{name}\" has values that cannot be used."
            )));
        }
        self.write(&target_file(name), &fields)?;
        self.trim(None);
        Ok(())
    }

    /// Removes a target of the user's. It is no error if there is none of that name.
    pub fn remove_target(&self, name: &str) -> Result<(), StoreError> {
        self.remove(&target_file(name))
    }

    /// What was chosen last. If that cannot be read: no correction.
    pub fn choice(&self) -> Choice {
        self.read(CHOICE)
            .and_then(|record| read_choice(&record))
            .unwrap_or_default()
    }

    /// There is a choice, and [`Store::choice`] cannot read it.
    pub fn choice_is_damaged(&self) -> bool {
        let none = |record: Record| record.get("headphone") == Some("none");
        self.dir.join(CHOICE).exists()
            && self.choice() == Choice::None
            && !self.read(CHOICE).is_some_and(none)
    }

    pub fn set_choice(&self, choice: &Choice) -> Result<(), StoreError> {
        let Choice::Headphone { headphone, target } = choice else {
            return self.write(CHOICE, &[("headphone", "none")]);
        };
        check(headphone)?;
        let mut fields = vec![
            ("headphone", headphone.name.as_str()),
            ("measurer", &headphone.measurer),
            ("rig", names::of_rig(headphone.rig)),
            ("form", names::of_form(headphone.form)),
            ("path", &headphone.path),
        ];
        fields.extend(target.as_deref().map(|target| ("target", target)));
        self.write(CHOICE, &fields)?;
        self.trim(None);
        Ok(())
    }

    /// At most this much is kept. The headphones not used for longest go first; the chosen one and
    /// the user's own targets stay, even if they alone are more.
    pub fn set_size_cap(&mut self, bytes: u64) {
        self.size_cap = bytes;
        self.trim(None);
    }

    pub fn size_bytes(&self) -> u64 {
        self.files().iter().map(|file| file.size).sum()
    }

    /// Forgets all downloaded headphones and the choice. The user's own targets stay, because they
    /// cannot be downloaded again; [`remove_target`](Self::remove_target) removes them.
    pub fn clear(&self) -> Result<(), StoreError> {
        let files = self.files();
        let mut result = Ok(());
        for file in files {
            if !file.name.starts_with(TARGET) || file.is_temporary() {
                result = result.and(self.remove(&file.name));
            }
        }
        result
    }

    fn trim(&self, newest: Option<&str>) {
        let mut files = self.files();
        let old = |file: &Stored| file.used.elapsed().is_ok_and(|age| age > ABANDONED);
        files.retain(|file| {
            let abandoned = file.is_temporary() && old(file);
            !(abandoned && self.remove(&file.name).is_ok())
        });
        let mut total: u64 = files.iter().map(|file| file.size).sum();
        if total <= self.size_cap {
            return;
        }
        let chosen = match self.choice() {
            Choice::Headphone { headphone, .. } => entry_file(&headphone),
            Choice::None => String::new(),
        };
        files.retain(|f| f.name.starts_with(ENTRY) && !f.is_temporary() && f.name != chosen);
        files.sort_by_key(|file| (Some(file.name.as_str()) == newest, file.used));
        for file in files {
            if total <= self.size_cap {
                break;
            }
            if self.remove(&file.name).is_ok() {
                total -= file.size;
            }
        }
    }

    /// The store's own files; anything else in the folder is left alone.
    fn files(&self) -> Vec<Stored> {
        let Ok(files) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let own = |name: &str| {
            name.starts_with(ENTRY) || name.starts_with(TARGET) || name.starts_with(CHOICE)
        };
        files
            .flatten()
            .filter_map(|file| {
                let name = file.file_name().into_string().ok().filter(|n| own(n))?;
                let about = file.metadata().ok().filter(|about| about.is_file())?;
                Some(Stored {
                    name,
                    size: about.len(),
                    used: about.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                })
            })
            .collect()
    }

    /// `None` if the file is not there or is damaged.
    fn read(&self, file: &str) -> Option<Record> {
        record::read(&fs::read(self.dir.join(file)).ok()?)
    }

    fn write(&self, file: &str, fields: &[(&str, &str)]) -> Result<(), StoreError> {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let process = std::process::id();
        let temporary = self
            .dir
            .join(format!("{file}-{process}-{count}{TEMPORARY}"));
        let result = write_whole(&temporary, &self.dir.join(file), &record::write(fields));
        result.map_err(|error| {
            let _ = fs::remove_file(&temporary);
            StoreError(format!(
                "The headphone settings could not be saved on this device: {error}."
            ))
        })
    }

    fn remove(&self, file: &str) -> Result<(), StoreError> {
        match fs::remove_file(self.dir.join(file)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(StoreError(format!(
                "A stored headphone file could not be removed: {error}."
            ))),
            _ => Ok(()),
        }
    }
}

struct Stored {
    name: String,
    size: u64,
    /// When it was written or read last.
    used: SystemTime,
}

impl Stored {
    fn is_temporary(&self) -> bool {
        self.name.ends_with(TEMPORARY)
    }
}

fn write_whole(temporary: &Path, file: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        // Someone may have emptied the folder while the app was running.
        fs::create_dir_all(dir)?;
    }
    let mut out = File::create(temporary)?;
    out.write_all(bytes)?;
    // Without this the new name could reach the disk before what is in the file.
    out.sync_all()?;
    drop(out);
    fs::rename(temporary, file)
}

/// The path goes into a web address, and may come from a file, so it is checked every time.
fn check(headphone: &Headphone) -> Result<(), StoreError> {
    let Headphone { name, path, .. } = headphone;
    let good = |part: &str| {
        !["", ".", ".."].contains(&part) && !part.contains(|c: char| c == '\\' || c.is_control())
    };
    let whole = path.len() <= MAX_PATH && path.split('/').all(good);
    if whole && path.rsplit('/').next() == Some(name) {
        Ok(())
    } else {
        Err(StoreError(
            "This is not a headphone from the list. Choose one from the list.".into(),
        ))
    }
}

fn entry_file(headphone: &Headphone) -> String {
    format!("{ENTRY}{:016x}", record::hash(headphone.path.as_bytes()))
}

fn target_file(name: &str) -> String {
    format!("{TARGET}{:016x}", record::hash(name.as_bytes()))
}

/// `measurement` is `None` where AutoEq has none. An empty file is not that: it is an error.
fn entry(correction: &str, measurement: Option<&str>, commit: &str) -> Result<Entry, String> {
    let profile = parse_parametric_eq(correction).map_err(|error| error.to_string())?;
    if profile.bands.is_empty() {
        return Err("there are no filters in it".into());
    }
    let (curve, target) = match measurement {
        Some(csv) => {
            let curve = parse_measurement_csv(csv).map_err(|error| error.to_string())?;
            (curve, parse_csv_column(csv, "target").ok())
        }
        None => (Curve { points: Vec::new() }, None),
    };
    Ok(Entry {
        profile,
        measurement: curve,
        target,
        source_commit: commit.to_owned(),
    })
}

fn read_target(record: &Record) -> Option<TargetCurve> {
    let number = |key: &str| {
        let number: f32 = record.get(key)?.parse().ok()?;
        (number.abs() <= 60.0).then_some(number)
    };
    let rig = names::rig(record.get("rig")?)?;
    let form = names::form(record.get("form")?)?;
    Some(TargetCurve {
        name: record.get("name")?.to_owned(),
        curve: parse_measurement_csv(record.get("points")?).ok()?,
        rig,
        form,
        bass_shelf_db: number("shelf")?,
        tilt_db_per_octave: number("tilt")?,
        credit: record.get("credit")?.to_owned(),
        licence: record.get("licence")?.to_owned(),
    })
}

fn read_choice(record: &Record) -> Option<Choice> {
    let headphone = Headphone {
        name: record.get("headphone")?.to_owned(),
        measurer: record.get("measurer")?.to_owned(),
        rig: names::rig(record.get("rig")?)?,
        form: names::form(record.get("form")?)?,
        path: record.get("path")?.to_owned(),
    };
    check(&headphone).ok()?;
    Some(Choice::Headphone {
        headphone,
        target: record.get("target").map(str::to_owned),
    })
}

fn encode(path: &str) -> String {
    let mut out = String::new();
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out += &format!("%{byte:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FetchError;
    use headstage_eq::{Form, Rig};
    use std::cell::RefCell;

    const EQ: &str = "Preamp: -2.7 dB\nFilter 1: ON LSC Fc 105 Hz Gain 2.5 dB Q 0.70\n";
    const CSV: &str = "frequency,raw,target\n20,-5,0\n100,0,0\n1000,0,0\n20000,3,0\n";

    /// A server in memory. `None` is no network.
    struct Fake(RefCell<Option<(&'static str, &'static str)>>, RefCell<u32>);

    impl Fetch for Fake {
        fn fetch(&self, url: &str) -> Result<Vec<u8>, FetchError> {
            *self.1.borrow_mut() += 1;
            let Some((eq, csv)) = *self.0.borrow() else {
                return Err(FetchError("there is no connection to the server".into()));
            };
            Ok(if url.ends_with(".csv") { csv } else { eq }.into())
        }
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("headstage-eq-store-unit-{}-{name}", std::process::id());
            Self(std::env::temp_dir().join(name))
        }

        fn store(&self) -> Store<Fake> {
            let fake = Fake(RefCell::new(Some((EQ, CSV))), RefCell::new(0));
            Store::open(&self.0, fake).unwrap()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn found(store: &Store<Fake>, measurer: &str, name: &str) -> Headphone {
        let all = store.catalogue().entries().iter();
        let mut fits = all.filter(|h| h.measurer == measurer && h.name == name);
        fits.next().unwrap().clone()
    }

    #[test]
    fn a_headphone_without_a_measurement_has_only_the_published_correction() {
        let folder = Folder::new("correction-only");
        let store = folder.store();
        let headphone = found(&store, "crinacle", "Sennheiser HD 650");
        let entry = store.get(&headphone).unwrap();
        assert!(entry.measurement.points.is_empty() && entry.target.is_none());
        assert_eq!(*store.fetch.1.borrow(), 1);
        let own = store.correction(&headphone, None).unwrap();
        assert_eq!(own, entry.profile);
        let error = store
            .correction(&headphone, Some("AutoEq in-ear"))
            .unwrap_err();
        assert!(error.to_string().contains("not the measurement"), "{error}");
        *store.fetch.0.borrow_mut() = None;
        assert!(store.is_cached(&headphone) && store.get(&headphone).is_ok());
    }

    #[test]
    fn an_empty_measurement_is_refused_and_one_already_kept_is_fetched_again() {
        let folder = Folder::new("empty-measurement");
        let store = folder.store();
        let headphone = found(&store, "oratory1990", "Sennheiser HD 650");
        for empty in ["", "\n", "\u{feff}", "frequency,raw\n"] {
            *store.fetch.0.borrow_mut() = Some((EQ, empty));
            let error = store.get(&headphone).unwrap_err().to_string();
            assert!(error.contains("not a headphone correction"), "{error}");
            assert!(!store.is_cached(&headphone) && store.size_bytes() == 0);
        }

        // An earlier build kept such a file, with a check value that is right.
        let fields = [
            ("path", headphone.path.as_str()),
            ("commit", &store.catalogue.commit),
            ("correction", EQ),
            ("measurement", ""),
        ];
        store.write(&entry_file(&headphone), &fields).unwrap();
        assert!(!store.is_cached(&headphone));
        *store.fetch.0.borrow_mut() = Some((EQ, CSV));
        assert_eq!(store.get(&headphone).unwrap().measurement.points.len(), 4);

        // A later empty answer does not replace the good one.
        *store.fetch.0.borrow_mut() = Some((EQ, ""));
        assert!(store.refresh(&headphone).is_err());
        assert!(store.correction(&headphone, Some("AutoEq in-ear")).is_ok());
    }

    #[test]
    fn a_target_changes_the_correction() {
        let folder = Folder::new("target");
        let store = folder.store();
        let headphone = found(&store, "oratory1990", "Sennheiser HD 650");
        let entry = store.get(&headphone).unwrap();
        assert_eq!(entry.target.unwrap().points.len(), 4);
        let fitted = store.correction(&headphone, Some("AutoEq in-ear")).unwrap();
        assert_ne!(fitted, entry.profile);
        let error = store.correction(&headphone, Some("Nothing")).unwrap_err();
        assert!(error.to_string().contains("no target named"), "{error}");
    }

    #[test]
    fn own_targets_are_kept_replaced_and_removed() {
        let folder = Folder::new("own-targets");
        let store = folder.store();
        let bundled = store.targets().len();
        let csv = "frequency,raw\n20,0.1\n20000,-3.7\n";
        let mut mine = TargetCurve::from_csv("My: \"t\u{e4}rget\"", Rig::Bk5128, Form::InEar, csv);
        let mine = mine.as_mut().unwrap();
        store.import_target(mine).unwrap();
        mine.bass_shelf_db = 4.5;
        store.import_target(mine).unwrap();
        store.clear().unwrap();
        let targets = folder.store().targets();
        assert_eq!(targets.len(), bundled + 1);
        let kept = targets.last().unwrap();
        assert_eq!((kept.rig, kept.form), (mine.rig, mine.form));
        assert_eq!((&kept.name, &kept.curve), (&mine.name, &mine.curve));
        assert_eq!(kept.bass_shelf_db, 4.5);
        store.remove_target(&mine.name).unwrap();
        store.remove_target(&mine.name).unwrap();
        assert_eq!(store.targets().len(), bundled);
    }

    #[test]
    fn a_target_that_would_be_lost_or_hide_another_is_refused() {
        let folder = Folder::new("refused-targets");
        let store = folder.store();
        let good = TargetCurve::bundled().remove(0);
        for (name, shelf) in [("AutoEq in-ear", 0.0), (" ", 0.0), ("Mine", f32::NAN)] {
            let target = TargetCurve {
                name: name.into(),
                bass_shelf_db: shelf,
                ..good.clone()
            };
            assert!(store.import_target(&target).is_err(), "{name:?}");
        }
    }

    #[test]
    fn a_failed_download_says_what_is_still_there() {
        let folder = Folder::new("messages");
        let store = folder.store();
        let headphone = found(&store, "oratory1990", "AKG K371");
        *store.fetch.0.borrow_mut() = None;
        let error = store.get(&headphone).unwrap_err().to_string();
        assert_eq!(
            error,
            "The correction for AKG K371 could not be downloaded: there is no connection to the \
             server. Connect to the internet and try again."
        );
        *store.fetch.0.borrow_mut() = Some((EQ, CSV));
        store.get(&headphone).unwrap();
        *store.fetch.0.borrow_mut() = None;
        let error = store.refresh(&headphone).unwrap_err().to_string();
        assert!(error.ends_with("on this device is still there."), "{error}");
        *store.fetch.0.borrow_mut() = Some(("<html>", CSV));
        let error = store.refresh(&headphone).unwrap_err().to_string();
        assert!(error.contains("sign in"), "{error}");
        *store.fetch.0.borrow_mut() = Some(("Preamp: -1 dB", CSV));
        assert!(store.refresh(&headphone).is_err());
        assert_eq!(store.get(&headphone).unwrap().profile.preamp_db, -2.7);
    }

    #[test]
    fn a_folder_emptied_from_outside_is_made_again() {
        let folder = Folder::new("emptied");
        let store = folder.store();
        let headphone = found(&store, "oratory1990", "AKG K371");
        store.get(&headphone).unwrap();
        fs::remove_dir_all(&folder.0).unwrap();
        assert_eq!(store.size_bytes(), 0);
        assert!(!store.is_cached(&headphone));
        store.get(&headphone).unwrap();
        assert!(store.is_cached(&headphone));
    }

    #[test]
    fn abandoned_files_go_and_strange_files_stay() {
        let folder = Folder::new("abandoned");
        let store = folder.store();
        let headphone = found(&store, "oratory1990", "AKG K371");
        let old = folder.0.join("eq-0-1-2.tmp");
        let new = folder.0.join("eq-0-1-3.tmp");
        let strange = folder.0.join("notes.txt");
        for file in [&old, &new, &strange] {
            fs::write(file, "half").unwrap();
        }
        let hour_ago = SystemTime::now() - Duration::from_secs(3600);
        let file = File::options().append(true).open(&old).unwrap();
        file.set_modified(hour_ago).unwrap();
        store.get(&headphone).unwrap();
        assert!(!old.exists() && new.exists() && strange.exists());
        store.clear().unwrap();
        assert!(!new.exists() && strange.exists());
    }

    #[test]
    fn addresses_have_no_bare_special_characters() {
        assert_eq!(encode("a b/c#%\u{e9}+(1)"), "a%20b/c%23%25%C3%A9%2B%281%29");
    }
}
