//! The headphone correction as the window sees it. The disk and the network are used on threads
//! of their own: one makes and loads corrections, the other searches the list and reads target
//! files. Neither the window nor the sound ever waits for them.

use crate::dsp::Shared;
use crate::worker;
use headstage_eq::{EqProfile, Form, Rig, TargetCurve, loudness_db, response_db};
use headstage_eq_store::{Choice, Fetch, FetchError, Headphone, Store};
use headstage_ui::{self as window, HeadphoneAction, Headphones, Import};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::Duration;

/// The licence that asks to go wherever AutoEq's corrections go.
const LICENCE: &str = include_str!("../../../crates/headstage-eq-store/data/AutoEq-LICENSE.txt");
/// Results of a search.
const RESULTS: usize = 50;
/// Points of the curve that the window draws.
const POINTS: usize = 200;
/// No target file is longer than this many bytes.
const MOST: u64 = 4 << 20;
/// A longer name of a target does not fit the window.
const LONGEST_NAME: usize = 60;
/// Between two looks whether a download is still wanted.
const LOOK: Duration = Duration::from_millis(50);

/// What a target can be made for, the one for "I do not know" last.
const RIGS: [Rig; 9] = [
    Rig::Gras45,
    Rig::Gras43ag7,
    Rig::Iec711,
    Rig::GrasRa0045,
    Rig::Bk5128,
    Rig::Bk4620,
    Rig::HmsII3,
    Rig::Ears711,
    Rig::Unknown,
];

/// The folder of the downloads. It is not a cache: what is in it must be there without a network.
pub fn default_dir() -> PathBuf {
    worker::data_dir().join("eq")
}

/// Where corrections go to be heard.
#[derive(Clone)]
pub struct Sound {
    pub shared: Arc<Shared>,
    pub jobs: mpsc::Sender<worker::Job>,
}

impl Sound {
    fn correct(&self, profile: Option<EqProfile>) {
        let _ = self.jobs.send(worker::Job::Correct(profile));
    }

    fn rate(&self) -> f32 {
        self.shared.rate.load(Relaxed) as f32
    }
}

enum Job {
    Pick(Headphone),
    None,
    Use,
    Target(Option<String>),
    Refresh,
    Clear,
}

enum Errand {
    /// The words are in the state, because only the newest ones count.
    Search,
    Open(PathBuf),
    Keep {
        file: TargetFile,
        rig: Rig,
        form: Form,
    },
}

/// A target file that waits for the answers about it.
struct TargetFile {
    name: String,
    csv: String,
}

#[derive(Default)]
struct State {
    page: Headphones,
    /// What `page.found`, `page.picked` and `page.target` stand for.
    found: Arc<[Headphone]>,
    picked: Option<Headphone>,
    target: Option<String>,
    /// Words to search for next.
    words: Option<String>,
    file: Option<TargetFile>,
}

impl State {
    fn offer(&mut self, targets: Arc<[window::Target]>) {
        if self.page.targets != targets {
            self.page.targets = targets;
        }
        let place = |name: &String| self.page.targets.iter().position(|t| t.name == *name);
        self.page.target = self.target.as_ref().and_then(place);
    }
}

/// What the last page showed, to know what a click on it means.
pub struct Shown {
    found: Arc<[Headphone]>,
    targets: Arc<[window::Target]>,
}

/// Every click gets a number. Only the newest one counts.
#[derive(Default)]
struct Turn {
    newest: AtomicU64,
    /// The one being worked on. 0 is the start of the program, which downloads nothing.
    now: AtomicU64,
}

impl Turn {
    fn is_over(&self) -> bool {
        self.now.load(Relaxed) != self.newest.load(Relaxed)
    }
}

pub struct Desk {
    state: Mutex<State>,
    turn: Arc<Turn>,
    jobs: mpsc::Sender<(u64, Job)>,
    errands: mpsc::Sender<Errand>,
    sound: Sound,
    redraw: Box<dyn Fn() + Send + Sync>,
}

impl Desk {
    /// Brings back the correction of last time from `dir`. `loaded` is dropped as soon as it is
    /// on its way to the sound, or there is none. `redraw` is called when the page has changed.
    pub fn open<F: Fetch + Send + Sync + 'static>(
        dir: PathBuf,
        fetch: F,
        sound: Sound,
        loaded: mpsc::Sender<()>,
        redraw: impl Fn() + Send + Sync + 'static,
    ) -> Arc<Self> {
        let (jobs, inbox) = mpsc::channel();
        let (errands, errand_inbox) = mpsc::channel();
        let page = Headphones {
            licence: LICENCE.into(),
            ..Headphones::default()
        };
        let desk = Arc::new(Self {
            state: Mutex::new(State {
                page,
                ..State::default()
            }),
            turn: Arc::default(),
            jobs,
            errands,
            sound,
            redraw: Box::new(redraw),
        });
        let fetch = Patient {
            inner: Arc::new(fetch),
            turn: desk.turn.clone(),
        };
        let clerk = desk.clone();
        let started = std::thread::Builder::new()
            .name("headphones".into())
            .spawn(move || clerk.serve(&dir, fetch, loaded, &inbox, errand_inbox));
        if let Err(e) = started {
            desk.fail(format!("Headphones cannot be corrected: {e}."));
        }
        desk
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What the window shows, and what to give to [`Desk::act`] with a click on it.
    pub fn page(&self) -> (Headphones, Shown) {
        let state = self.state();
        let page = Headphones {
            corrected: self.sound.shared.corrected.load(Relaxed),
            elsewhere: self.sound.shared.other_output.load(Relaxed),
            ..state.page.clone()
        };
        let shown = Shown {
            found: state.found.clone(),
            targets: page.targets.clone(),
        };
        (page, shown)
    }

    pub fn act(&self, shown: &Shown, action: HeadphoneAction) {
        match action {
            HeadphoneAction::Search(words) => {
                self.state().words = Some(words);
                self.run(Errand::Search);
            }
            HeadphoneAction::Pick(index) => {
                if let Some(headphone) = shown.found.get(index) {
                    self.order(Job::Pick(headphone.clone()));
                }
            }
            HeadphoneAction::None => self.order(Job::None),
            HeadphoneAction::Use => self.order(Job::Use),
            HeadphoneAction::Compare(on) => self.sound.shared.corrected.store(on, Relaxed),
            HeadphoneAction::ChooseTarget(index) => {
                let name = index.and_then(|i| shown.targets.get(i).map(|t| t.name.clone()));
                if name.is_some() == index.is_some() {
                    self.order(Job::Target(name));
                }
            }
            HeadphoneAction::FinishImport { device, form } => {
                let mut state = self.state();
                state.page.import = None;
                let file = state.file.take();
                drop(state);
                if let (Some(file), Some(rig)) = (file, RIGS.get(device)) {
                    let (rig, form) = (*rig, form_of(form));
                    self.run(Errand::Keep { file, rig, form });
                }
            }
            HeadphoneAction::CancelImport => {
                let mut state = self.state();
                (state.page.import, state.file) = (None, None);
            }
            HeadphoneAction::Refresh => self.order(Job::Refresh),
            HeadphoneAction::RemoveDownloads => self.order(Job::Clear),
            // The window asks for the file first, and then calls `import`.
            HeadphoneAction::ImportTarget => {}
        }
    }

    /// The user wants this file as a target.
    pub fn import(&self, path: PathBuf) {
        self.run(Errand::Open(path));
    }

    fn order(&self, job: Job) {
        let number = self.turn.newest.fetch_add(1, Relaxed) + 1;
        let _ = self.jobs.send((number, job));
    }

    fn run(&self, errand: Errand) {
        let _ = self.errands.send(errand);
    }

    fn change(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.state());
        (self.redraw)();
    }

    fn fail(&self, error: String) {
        self.change(|s| s.page.error = Some(error));
    }

    fn serve<F: Fetch + Send + Sync + 'static>(
        self: Arc<Self>,
        dir: &Path,
        fetch: Patient<F>,
        loaded: mpsc::Sender<()>,
        inbox: &mpsc::Receiver<(u64, Job)>,
        errands: mpsc::Receiver<Errand>,
    ) {
        if !dir.is_absolute() {
            let e = "Headphones cannot be corrected: the system does not say where files belong.";
            return self.fail(e.into());
        }
        let store = match Store::open(dir, fetch) {
            Ok(store) => Arc::new(store),
            Err(e) => return self.fail(e.to_string()),
        };
        let clerk = Clerk {
            desk: self,
            store,
            dir: dir.into(),
        };
        clerk.start();
        drop(loaded);
        let started = std::thread::Builder::new().name("search".into()).spawn({
            let clerk = clerk.clone();
            move || errands.iter().for_each(|errand| clerk.run(errand))
        });
        if let Err(e) = started {
            clerk
                .desk
                .fail(format!("The list cannot be searched: {e}."));
        }
        for (number, job) in inbox {
            clerk.desk.turn.now.store(number, Relaxed);
            // Turning it off and removing files are never overtaken: if what came after them
            // fails, they must still have happened.
            if clerk.desk.turn.is_over() && !matches!(job, Job::None | Job::Clear) {
                continue;
            }
            clerk.work(job);
        }
    }
}

/// The desk together with the files.
struct Clerk<F: Fetch> {
    desk: Arc<Desk>,
    store: Arc<Store<F>>,
    dir: Arc<Path>,
}

impl<F: Fetch> Clone for Clerk<F> {
    fn clone(&self) -> Self {
        Self {
            desk: self.desk.clone(),
            store: self.store.clone(),
            dir: self.dir.clone(),
        }
    }
}

impl<F: Fetch> Clerk<F> {
    /// What was chosen last time, from the disk alone.
    fn start(&self) {
        let listed = self.store.catalogue().entries().len();
        self.desk.state().page.listed = listed;
        let Choice::Headphone { headphone, target } = self.store.choice() else {
            if self.store.choice_is_damaged() {
                let error = "The file with your choice of headphones is damaged, so they are not \
                             corrected now. Pick them again.";
                self.refuse(error.into());
                // Once is enough.
                let _ = self.store.set_choice(&Choice::None);
            }
            self.tidy();
            return;
        };
        let mut remark = None;
        let there = |name: &String| self.store.targets().iter().any(|t| t.name == *name);
        let target = target.filter(|name| {
            let there = there(name);
            if !there {
                remark = Some(format!(
                    "The target \"{name}\" is no longer on this computer, so AutoEq's own \
                     correction plays."
                ));
            }
            there
        });
        let result = if self.store.is_cached(&headphone) {
            let made = self.store.correction(&headphone, target.as_deref());
            made.map_err(|e| e.to_string())
        } else {
            Err(format!(
                "The correction for {} is no longer whole on this computer, so your headphones \
                 are not corrected now. Press \"Correct my headphones\" to download it again.",
                headphone.name
            ))
        };
        let profile = result.map_err(|e| remark = Some(e)).ok();
        self.show(headphone, target, profile, remark);
        self.tidy();
    }

    fn work(&self, job: Job) {
        let state = self.desk.state();
        let (picked, target) = (state.picked.clone(), state.target.clone());
        let on = state.page.on;
        drop(state);
        match job {
            Job::Pick(headphone) => {
                let target = target.filter(|name| self.suits(name, &headphone));
                self.choose(headphone, target);
            }
            Job::Use => match picked {
                Some(headphone) => self.choose(headphone, target),
                None => self.on_its_way(None),
            },
            Job::Target(target) => match picked {
                Some(headphone) => self.choose(headphone, target),
                None => self.on_its_way(None),
            },
            Job::Refresh => {
                let Some(headphone) = picked else {
                    return self.on_its_way(None);
                };
                self.on_its_way(Some(&headphone));
                match self.store.refresh(&headphone) {
                    _ if self.desk.turn.is_over() => return,
                    Err(e) => self.refuse(e.to_string()),
                    Ok(_) if on => self.choose(headphone, target),
                    Ok(_) => self.on_its_way(None),
                }
            }
            Job::None => {
                self.desk.sound.correct(None);
                let kept = match self.store.choice() {
                    Choice::None => Ok(()),
                    Choice::Headphone { .. } => self.store.set_choice(&Choice::None),
                };
                self.desk.change(|s| {
                    silence(&mut s.page);
                    s.page.error = kept.err().map(|e| e.to_string());
                });
            }
            Job::Clear => {
                self.desk.sound.correct(None);
                let removed = self.store.clear();
                self.desk.change(|s| {
                    silence(&mut s.page);
                    s.page.error = removed.err().map(|e| e.to_string());
                    (s.page.picked, s.page.no_targets, s.page.target) = (None, None, None);
                    (s.picked, s.target) = (None, None);
                });
            }
        }
        self.tidy();
    }

    /// Corrects for `headphone`, and downloads it first if it is not there. Until all has worked,
    /// the sound, the choice and the page stay as they were.
    fn choose(&self, headphone: Headphone, target: Option<String>) {
        let here = self.store.is_cached(&headphone);
        self.on_its_way((!here).then_some(&headphone));
        let made = self.store.correction(&headphone, target.as_deref());
        if self.desk.turn.is_over() {
            return;
        }
        let profile = match made {
            Ok(profile) => profile,
            Err(e) => return self.refuse(e.to_string()),
        };
        let choice = Choice::Headphone {
            headphone: headphone.clone(),
            target: target.clone(),
        };
        // If it cannot be kept, it still plays today.
        let error = self.store.set_choice(&choice).err().map(|e| e.to_string());
        self.desk.sound.shared.corrected.store(true, Relaxed);
        self.show(headphone, target, Some(profile), error);
    }

    fn on_its_way(&self, headphone: Option<&Headphone>) {
        self.desk.change(|s| {
            s.page.error = None;
            s.page.downloading = headphone.map(|h| h.name.clone());
        });
    }

    fn refuse(&self, error: String) {
        self.desk.change(|s| {
            s.page.downloading = None;
            s.page.error = Some(error);
        });
    }

    /// Whether the target of the last headphone is right for this one too.
    fn suits(&self, target: &str, headphone: &Headphone) -> bool {
        self.store.catalogue().has_measurement(headphone)
            && self
                .store
                .targets()
                .iter()
                .any(|t| t.name == target && t.mismatch(headphone.rig, headphone.form).is_none())
    }

    /// Plays `profile`, if there is one, and shows it.
    fn show(
        &self,
        headphone: Headphone,
        target: Option<String>,
        profile: Option<EqProfile>,
        error: Option<String>,
    ) {
        let rate = self.desk.sound.rate();
        let curve = profile.as_ref().map(|p| curve(p, rate));
        let level = profile.as_ref().map(|p| loudness_db(p, rate));
        let on = profile.is_some();
        if on {
            self.desk.sound.correct(profile);
        }
        let measured = self.store.catalogue().has_measurement(&headphone);
        let targets = self.targets(Some(&headphone));
        let row = self.row(&headphone);
        let why = "AutoEq has its own correction for this one, and not the measurement, so it \
                   cannot be fitted to another target. Another measurement of the same headphone \
                   may be in the list.";
        self.desk.change(|s| {
            s.page.on = on;
            s.page.picked = Some(row);
            s.page.downloading = None;
            s.page.error = error;
            s.page.curve = curve.unwrap_or_default();
            // The louder of the two sounds is turned down, so nothing gets louder.
            s.page.level_change_db = level.unwrap_or(0.0).min(0.0);
            s.page.no_targets = (!measured).then(|| why.into());
            s.picked = Some(headphone);
            s.target = target;
            s.offer(targets);
        });
    }

    fn row(&self, headphone: &Headphone) -> window::Headphone {
        window::Headphone {
            name: headphone.name.clone(),
            form: match headphone.form {
                Form::OverEar => window::Form::OverEar,
                Form::InEar => window::Form::InEar,
                Form::Earbud => window::Form::Earbud,
            },
            measurer: headphone.measurer.clone(),
            device: headphone.rig.to_string(),
            here: self.store.is_cached(headphone),
        }
    }

    fn rows(&self, found: &[Headphone]) -> Arc<[window::Headphone]> {
        found.iter().map(|headphone| self.row(headphone)).collect()
    }

    /// Reads again what depends on the files.
    fn tidy(&self) {
        let state = self.desk.state();
        let (found, picked) = (state.found.clone(), state.picked.clone());
        drop(state);
        let rows = self.rows(&found);
        let targets = self.targets(picked.as_ref());
        let stored = self.downloaded();
        self.desk.change(|s| {
            if Arc::ptr_eq(&s.found, &found) && s.page.found != rows {
                s.page.found = rows;
            }
            if s.picked == picked {
                s.offer(targets);
            }
            s.page.stored_bytes = stored;
        });
    }

    /// Bytes that removing the downloads frees. The store counts the user's own targets too, and
    /// those stay.
    fn downloaded(&self) -> u64 {
        let files = std::fs::read_dir(&*self.dir)
            .into_iter()
            .flatten()
            .flatten();
        files
            .filter(|file| file.file_name().as_encoded_bytes().starts_with(b"eq-"))
            .filter_map(|file| Some(file.metadata().ok()?.len()))
            .sum()
    }

    fn targets(&self, picked: Option<&Headphone>) -> Arc<[window::Target]> {
        let target = |t: TargetCurve| window::Target {
            warning: picked.and_then(|h| t.mismatch(h.rig, h.form)),
            credit: format!("{}. {}", t.credit, t.licence),
            name: t.name,
        };
        self.store.targets().into_iter().map(target).collect()
    }

    fn run(&self, errand: Errand) {
        match errand {
            Errand::Search => {
                let Some(words) = self.desk.state().words.take() else {
                    return;
                };
                let found = self.store.catalogue().search(&words, RESULTS);
                let found: Arc<[Headphone]> = found.into_iter().cloned().collect();
                let rows = self.rows(&found);
                self.desk.change(|s| {
                    s.page.searched = words;
                    if s.found != found {
                        (s.found, s.page.found) = (found, rows);
                    }
                });
            }
            Errand::Open(path) => match open(&path) {
                Ok(file) => self.desk.change(|s| {
                    let device = |rig: &Rig| match rig {
                        Rig::Unknown => "I do not know".to_owned(),
                        rig => rig.to_string(),
                    };
                    s.page.error = None;
                    s.page.import = Some(Import {
                        name: file.name.clone(),
                        devices: RIGS.iter().map(device).collect(),
                    });
                    s.file = Some(file);
                }),
                Err(e) => self.desk.fail(e),
            },
            Errand::Keep { file, rig, form } => {
                let made = TargetCurve::from_csv(&file.name, rig, form, &file.csv);
                let kept = made
                    .map_err(|e| e.to_string())
                    .and_then(|t| self.store.import_target(&t).map_err(|e| e.to_string()));
                if let Err(e) = kept {
                    return self.desk.fail(e);
                }
                self.tidy();
                let state = self.desk.state();
                let wanted = state.page.on && state.page.no_targets.is_none();
                drop(state);
                if wanted {
                    self.desk.order(Job::Target(Some(file.name)));
                }
            }
        }
    }
}

/// No correction: only the headphone stays known.
fn silence(page: &mut Headphones) {
    page.on = false;
    page.downloading = None;
    page.curve = Arc::default();
    page.level_change_db = 0.0;
}

fn form_of(form: window::Form) -> Form {
    match form {
        window::Form::OverEar => Form::OverEar,
        window::Form::InEar => Form::InEar,
        window::Form::Earbud => Form::Earbud,
    }
}

/// What the correction does from 20 Hz to 20 kHz, without the gain that only makes room for it.
fn curve(profile: &EqProfile, rate: f32) -> Arc<[f32]> {
    let step = |i| 20.0 * 1000f32.powf(i as f32 / (POINTS - 1) as f32);
    let hz: Vec<f32> = (0..POINTS).map(step).collect();
    let profile = EqProfile {
        preamp_db: 0.0,
        ..profile.clone()
    };
    response_db(&profile, rate, &hz).into()
}

/// Reads a target file. Whether it can be used is known before any question is asked about it.
fn open(path: &Path) -> Result<TargetFile, String> {
    let title = path.file_name().unwrap_or_default().to_string_lossy();
    let read = || {
        let file = File::open(path)?;
        let mut bytes = Vec::new();
        file.take(MOST + 1).read_to_end(&mut bytes)?;
        std::io::Result::Ok(bytes)
    };
    let refuse = |why: String| format!("\"{title}\" cannot be used as a target: {why}.");
    let bytes = read().map_err(|e| refuse(e.to_string()))?;
    if bytes.len() as u64 > MOST {
        return Err(refuse("it is far too long".into()));
    }
    let csv = String::from_utf8(bytes).map_err(|_| refuse("it is not a text file".into()))?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let clean = stem.chars().map(|c| if c.is_control() { ' ' } else { c });
    let mut name: String = clean.take(LONGEST_NAME).collect();
    name = name.trim().to_owned();
    if name.is_empty() {
        name = "My target".into();
    }
    if TargetCurve::bundled().iter().any(|t| t.name == name) {
        name += " (mine)";
    }
    TargetCurve::from_csv(&name, Rig::Unknown, Form::OverEar, &csv)
        .map_err(|e| refuse(e.to_string()))?;
    Ok(TargetFile { name, csv })
}

/// Gives up waiting for a download as soon as something else is wanted.
struct Patient<F> {
    inner: Arc<F>,
    turn: Arc<Turn>,
}

impl<F: Fetch + Send + Sync + 'static> Fetch for Patient<F> {
    fn fetch(&self, url: &str) -> Result<Vec<u8>, FetchError> {
        let no = |why: &str| Err(FetchError(why.into()));
        // Whoever starts the program has not asked for a download.
        if self.turn.now.load(Relaxed) == 0 {
            return no("nothing is downloaded before you ask for it");
        }
        let (tell, answer) = mpsc::channel();
        let (inner, url) = (self.inner.clone(), url.to_owned());
        let started = std::thread::Builder::new()
            .name("download".into())
            .spawn(move || tell.send(inner.fetch(&url)));
        if let Err(e) = started {
            return no(&e.to_string());
        }
        loop {
            match answer.recv_timeout(LOOK) {
                Ok(answer) => return answer,
                Err(mpsc::RecvTimeoutError::Disconnected) => return no("it broke off"),
                Err(mpsc::RecvTimeoutError::Timeout) if self.turn.is_over() => {
                    return no("something else was chosen");
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::Processor;
    use crate::engine::Output;
    use crate::room::tests::TempDir;
    use crate::rules::{Rules, Switch};
    use std::sync::atomic::AtomicU32;
    use std::time::Instant;

    const EQ: &str = "Preamp: -2.7 dB\nFilter 1: ON LSC Fc 105 Hz Gain 2.5 dB Q 0.70\n";
    const CSV: &str = "frequency,raw,target\n20,-5,0\n100,0,0\n1000,0,0\n20000,3,0\n";
    const TARGET: &str = "frequency,raw\n20,4\n1000,0\n20000,-4\n";

    /// A server in memory.
    #[derive(Default)]
    struct Fake {
        offline: Mutex<bool>,
        /// Files with this in their address do not come until it is taken away.
        slow: Mutex<Option<&'static str>>,
        asked: AtomicU32,
    }

    struct Net(Arc<Fake>);

    impl Fetch for Net {
        fn fetch(&self, url: &str) -> Result<Vec<u8>, FetchError> {
            self.0.asked.fetch_add(1, Relaxed);
            while self.0.slow.lock().unwrap().is_some_and(|s| url.contains(s)) {
                std::thread::sleep(Duration::from_millis(5));
            }
            if *self.0.offline.lock().unwrap() {
                return Err(FetchError("there is no connection to the server".into()));
            }
            Ok(if url.ends_with(".csv") { CSV } else { EQ }.into())
        }
    }

    /// The program without a window and without a sound server.
    struct Program {
        desk: Arc<Desk>,
        sound: Sound,
        net: Arc<Fake>,
    }

    impl Program {
        fn start(dir: &TempDir, offline: bool) -> Self {
            let shared = Arc::new(Shared::new(48_000, 1024));
            let (jobs, inbox) = mpsc::channel();
            std::thread::spawn({
                let films = (Arc::new(shared.films()), worker::Chosen::default());
                let music = (shared.clone(), worker::Chosen::default());
                move || worker::run(music, films, inbox)
            });
            let sound = Sound { shared, jobs };
            let net = Arc::new(Fake::default());
            *net.offline.lock().unwrap() = offline;
            let (loaded, first) = mpsc::channel();
            let files = dir.0.join("eq");
            let desk = Desk::open(files, Net(net.clone()), sound.clone(), loaded, || {});
            // As the engine does before the first sound.
            assert!(first.recv_timeout(Duration::from_secs(20)).is_err());
            let program = Self { desk, sound, net };
            program.settle();
            program
        }

        /// Waits until the worker has done all it was told.
        fn settle(&self) {
            let (reply, answer) = mpsc::channel();
            let reply = Box::new(move |r| {
                let _ = reply.send(r);
            });
            self.sound
                .jobs
                .send(worker::Job::Enter(worker::Kind::Music, None, reply))
                .unwrap();
            let soon = Duration::from_secs(1);
            assert_eq!(answer.recv_timeout(soon), Ok(Ok(())), "a room never waits");
        }

        fn act(&self, action: HeadphoneAction) {
            self.desk.act(&self.desk.page().1, action);
        }

        fn wait(&self, what: impl Fn(&Headphones) -> bool) -> Headphones {
            let start = Instant::now();
            loop {
                let page = self.desk.page().0;
                if what(&page) {
                    self.settle();
                    return page;
                }
                assert!(start.elapsed() < Duration::from_secs(20), "{page:?}");
                std::thread::sleep(Duration::from_millis(2));
            }
        }

        fn find(&self, name: &str, measurer: &str) -> usize {
            self.act(HeadphoneAction::Search(name.into()));
            let page = self.wait(|page| page.searched == name);
            let one = |h: &window::Headphone| h.name == name && h.measurer == measurer;
            page.found.iter().position(one).unwrap()
        }

        fn pick(&self, name: &str) {
            let index = self.find(name, "oratory1990");
            self.act(HeadphoneAction::Pick(index));
        }

        fn wait_for(&self, name: &str) -> Headphones {
            self.wait(|page| page.on && page.picked.as_ref().is_some_and(|h| h.name == name))
        }

        /// A second of noise as it is heard.
        fn hear(&self, p: &mut Processor) -> Vec<u32> {
            let mut seed = 1u32;
            let x: Vec<f32> = (0..48_000)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    seed as f32 / u32::MAX as f32 * 0.4 - 0.2
                })
                .collect();
            let (mut l, mut r) = (vec![0.0; x.len()], vec![0.0; x.len()]);
            for ((x, l), r) in x.chunks(960).zip(l.chunks_mut(960)).zip(r.chunks_mut(960)) {
                p.process(&self.sound.shared, [x, x], [l, r]);
            }
            l.into_iter().map(f32::to_bits).collect()
        }

        fn is_silent_about_corrections(&self) -> bool {
            self.sound.shared.incoming_correction.is_empty()
        }
    }

    const HD: &str = "Sennheiser HD 650";
    const K: &str = "AKG K371";

    #[test]
    fn the_headphones_of_last_time_are_back_without_a_network() {
        let dir = TempDir::new("desk-back");
        let program = Program::start(&dir, false);
        let page = program.desk.page().0;
        assert!(!page.on && page.picked.is_none() && page.error.is_none());
        assert_eq!((page.listed, page.stored_bytes), (8054, 0));
        assert!(page.licence.contains("Jaakko Pasanen"));
        assert!(program.is_silent_about_corrections());
        let plain = program.hear(&mut Processor::new(&program.sound.shared));
        assert_eq!(
            program.net.asked.load(Relaxed),
            0,
            "nothing goes out unasked"
        );

        program.pick(HD);
        let page = program.wait_for(HD);
        assert_eq!(
            (page.downloading, page.error, page.target),
            (None, None, None)
        );
        assert_eq!(page.curve.len(), POINTS);
        assert!(page.curve[0] > 2.0 && page.curve[POINTS - 1].abs() < 0.1);
        assert!(page.level_change_db < -1.0);
        assert_eq!(program.net.asked.load(Relaxed), 2);
        let page = program.wait(|page| page.stored_bytes > 0 && page.found[0].here);
        assert!(page.corrected && !page.targets.is_empty());
        let corrected = program.hear(&mut Processor::new(&program.sound.shared));
        assert_ne!(corrected, plain);

        // Another target, and then the flight.
        program.act(HeadphoneAction::ChooseTarget(Some(0)));
        let fitted = program.wait(|page| page.target == Some(0));
        assert!(fitted.targets[0].warning.is_some(), "made for in-ears");
        let fitted_sound = program.hear(&mut Processor::new(&program.sound.shared));
        assert_ne!(fitted_sound, corrected);
        let later = Program::start(&dir, true);
        let page = later.wait(|page| page.stored_bytes > 0);
        assert!(page.on && page.error.is_none());
        assert_eq!((&page.picked, page.target), (&fitted.picked, Some(0)));
        assert_eq!(page.curve, fitted.curve);
        let first = later.hear(&mut Processor::new(&later.sound.shared));
        assert_eq!(first, fitted_sound, "from the first sample on");

        // No correction and back, still without a network.
        let mut p = Processor::new(&later.sound.shared);
        later.act(HeadphoneAction::None);
        let page = later.wait(|page| !page.on);
        assert!(page.picked.is_some() && page.curve.is_empty() && page.error.is_none());
        later.hear(&mut p);
        assert_eq!(
            later.hear(&mut p)[4800..],
            plain_after_a_second(&plain, &later)[4800..]
        );
        let none = Program::start(&dir, true);
        assert!(!none.desk.page().0.on && none.is_silent_about_corrections());
        later.act(HeadphoneAction::Use);
        assert_eq!(later.wait_for(HD).target, Some(0));
        assert_eq!(later.net.asked.load(Relaxed), 0);
    }

    /// The second second of the same noise with no correction.
    fn plain_after_a_second(first: &[u32], program: &Program) -> Vec<u32> {
        let shared = Shared::new(48_000, 1024);
        let other = Program {
            desk: program.desk.clone(),
            sound: Sound {
                shared: Arc::new(shared),
                jobs: program.sound.jobs.clone(),
            },
            net: program.net.clone(),
        };
        let mut p = Processor::new(&other.sound.shared);
        assert_eq!(other.hear(&mut p), first);
        other.hear(&mut p)
    }

    #[test]
    fn a_failed_download_leaves_the_sound_and_the_choice() {
        let dir = TempDir::new("desk-failed");
        let program = Program::start(&dir, false);
        program.pick(K);
        program.wait_for(K);
        let mut p = Processor::new(&program.sound.shared);
        let before = program.hear(&mut p);
        let choice = std::fs::read(dir.0.join("eq/choice")).unwrap();
        *program.net.offline.lock().unwrap() = true;
        for action in [None, Some(HeadphoneAction::Refresh)] {
            let old = program.desk.page().0;
            match action {
                None => program.pick(HD),
                Some(action) => program.act(action),
            }
            let page = program.wait(|page| page.error.is_some() && page.error != old.error);
            let error = page.error.unwrap();
            assert!(error.contains("could not be downloaded"), "{error}");
            assert!(page.on && page.downloading.is_none());
            assert_eq!((page.picked, page.curve), (old.picked, old.curve));
            assert!(program.is_silent_about_corrections());
            assert_eq!(std::fs::read(dir.0.join("eq/choice")).unwrap(), choice);
        }
        // The same filters go on: a new start would sound the same.
        let mut again = Processor::new(&program.sound.shared);
        assert_ne!(
            program.hear(&mut again),
            before,
            "this one has no correction"
        );
        let later = Program::start(&dir, true);
        let page = later.desk.page().0;
        assert!(page.on && page.picked.unwrap().name == K);
        assert_eq!(later.hear(&mut Processor::new(&later.sound.shared)), before);
    }

    #[test]
    fn only_the_newest_pick_counts_and_nothing_waits_for_a_slow_one() {
        let dir = TempDir::new("desk-slow");
        let program = Program::start(&dir, false);
        *program.net.slow.lock().unwrap() = Some("HD%20650");
        program.pick(HD);
        let page = program.wait(|page| page.downloading.is_some());
        assert_eq!(page.downloading.as_deref(), Some(HD));
        assert!(!page.on && page.picked.is_none());
        // Rooms and searches go on.
        program.settle();
        program.pick(K);
        let page = program.wait_for(K);
        assert_eq!((page.downloading, page.error), (None, None));
        *program.net.slow.lock().unwrap() = None;
        std::thread::sleep(Duration::from_millis(200));
        let page = program.desk.page().0;
        assert_eq!(page.picked.unwrap().name, K);
        assert!(!dir.0.join("eq").read_dir().unwrap().flatten().any(|f| {
            std::fs::read(f.path())
                .unwrap()
                .windows(6)
                .any(|w| w == b"HD 650")
        }));

        // "None" ends a download too, though the last word came later.
        *program.net.slow.lock().unwrap() = Some("HD%20650");
        program.pick(HD);
        program.wait(|page| page.downloading.is_some());
        program.act(HeadphoneAction::None);
        let page = program.wait(|page| !page.on);
        assert!(page.downloading.is_none() && page.error.is_none());
        *program.net.slow.lock().unwrap() = None;
    }

    #[test]
    fn a_damaged_download_is_told_and_not_played() {
        let dir = TempDir::new("desk-damaged");
        let program = Program::start(&dir, false);
        program.pick(HD);
        program.wait_for(HD);
        let files = dir.0.join("eq").read_dir().unwrap().flatten();
        let mut entries = files.filter(|f| f.file_name().to_str().unwrap().starts_with("eq-"));
        let file = entries.next().unwrap().path();
        let mut bytes = std::fs::read(&file).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle] ^= 1;
        std::fs::write(&file, bytes).unwrap();
        for _ in 0..2 {
            let later = Program::start(&dir, false);
            let page = later.desk.page().0;
            let error = page.error.unwrap();
            assert!(
                error.contains("no longer whole on this computer"),
                "{error}"
            );
            assert!(!page.on && page.picked.unwrap().name == HD);
            assert!(later.is_silent_about_corrections());
            assert_eq!(later.net.asked.load(Relaxed), 0, "even with a network");
        }
        let later = Program::start(&dir, false);
        later.act(HeadphoneAction::Use);
        let page = later.wait_for(HD);
        assert!(page.error.is_none() && !later.is_silent_about_corrections());
    }

    #[test]
    fn a_damaged_choice_is_told_once() {
        let dir = TempDir::new("desk-choice");
        let program = Program::start(&dir, false);
        program.pick(HD);
        program.wait_for(HD);
        let file = dir.0.join("eq/choice");
        let whole = std::fs::read(&file).unwrap();
        for bytes in [&whole[..whole.len() / 2], b"", b"\0\xffnothing"] {
            std::fs::write(&file, bytes).unwrap();
            let page = Program::start(&dir, true).desk.page().0;
            assert!(!page.on && page.picked.is_none());
            let error = page.error.unwrap();
            assert!(error.contains("choice of headphones is damaged"), "{error}");
            assert_eq!(Program::start(&dir, true).desk.page().0.error, None);
        }
    }

    #[test]
    fn the_page_knows_when_the_sound_goes_to_another_output() {
        let dir = TempDir::new("desk-elsewhere");
        let program = Program::start(&dir, false);
        program.pick(HD);
        assert!(!program.wait_for(HD).elsewhere);
        let output = |name: &str| Output {
            name: name.into(),
            description: name.into(),
        };
        let rules = Rules {
            only_with: Some(output("headphones")),
            ..Rules::default()
        };
        let switch = Switch::new(program.sound.shared.clone(), rules, false);
        for (name, away) in [
            ("headphones", false),
            ("other", true),
            ("headphones", false),
        ] {
            switch.set_output(Some(name.into()));
            let page = program.desk.page().0;
            assert_eq!(page.elsewhere, away, "{name}");
            assert!(page.on && page.corrected, "the choice stays");
        }
    }

    #[test]
    fn a_target_of_the_users_is_asked_about_kept_and_played() {
        let dir = TempDir::new("desk-target");
        let program = Program::start(&dir, false);
        program.pick(HD);
        let own = program.wait_for(HD);
        for (name, bytes) in [("empty.csv", &b""[..]), ("odd.csv", &[0xff, 0xfe, 0])] {
            std::fs::write(dir.0.join(name), bytes).unwrap();
            program.desk.import(dir.0.join(name));
            let page = program.wait(|p| p.error.as_ref().is_some_and(|e| e.contains(name)));
            assert!(page.import.is_none());
        }
        let file = dir.0.join("My target.csv");
        std::fs::write(&file, TARGET).unwrap();
        program.desk.import(file.clone());
        let page = program.wait(|page| page.import.is_some());
        assert!(page.error.is_none());
        let import = page.import.unwrap();
        assert_eq!(import.name, "My target");
        assert_eq!(import.devices.last().unwrap(), "I do not know");
        program.act(HeadphoneAction::CancelImport);
        assert!(program.desk.page().0.import.is_none());

        program.desk.import(file.clone());
        let import = program.wait(|page| page.import.is_some()).import.unwrap();
        let device = import.devices.iter().position(|d| d == "GRAS 45").unwrap();
        let form = window::Form::OverEar;
        program.act(HeadphoneAction::FinishImport { device, form });
        let page = program.wait(|page| page.target.is_some());
        let target = &page.targets[page.target.unwrap()];
        assert_eq!(
            (target.name.as_str(), &target.warning),
            ("My target", &None)
        );
        assert!(target.credit.contains("Imported by you"));
        assert!(page.import.is_none() && page.curve != own.curve);

        // It fits the next headphone of the same kind, but not one without a measurement.
        program.pick(K);
        assert!(program.wait_for(K).target.is_some());
        let index = program.find(HD, "crinacle");
        program.act(HeadphoneAction::Pick(index));
        let page = program.wait(|page| page.no_targets.is_some());
        assert!(page.on && page.target.is_none() && page.error.is_none());

        // Downloads go, the user's own target stays.
        program.act(HeadphoneAction::RemoveDownloads);
        let page = program.wait(|page| page.stored_bytes == 0);
        assert!(!page.on && page.picked.is_none() && page.curve.is_empty());
        assert!(page.targets.iter().any(|t| t.name == "My target"));
        assert!(page.found.iter().all(|h| !h.here));
        let later = Program::start(&dir, true);
        let page = later.desk.page().0;
        assert!(page.picked.is_none() && page.error.is_none());
        assert_eq!(page.stored_bytes, 0);
    }

    #[test]
    fn a_target_that_is_gone_leaves_the_published_correction() {
        let dir = TempDir::new("desk-gone");
        let program = Program::start(&dir, false);
        program.pick(HD);
        let own = program.wait_for(HD);
        let file = dir.0.join("AutoEq in-ear.csv");
        std::fs::write(&file, TARGET).unwrap();
        program.desk.import(file);
        program.wait(|page| page.import.is_some());
        let form = window::Form::OverEar;
        program.act(HeadphoneAction::FinishImport { device: 0, form });
        let page = program.wait(|page| page.target.is_some());
        assert_eq!(
            page.targets[page.target.unwrap()].name,
            "AutoEq in-ear (mine)"
        );
        for file in dir.0.join("eq").read_dir().unwrap().flatten() {
            if file.file_name().to_str().unwrap().starts_with("target-") {
                std::fs::remove_file(file.path()).unwrap();
            }
        }
        let later = Program::start(&dir, true);
        let page = later.desk.page().0;
        assert!(page.on && page.target.is_none() && page.curve == own.curve);
        assert!(
            page.error
                .unwrap()
                .contains("\"AutoEq in-ear (mine)\" is no longer")
        );
    }

    #[test]
    fn searching_follows_the_typing_and_comparing_is_at_once() {
        let dir = TempDir::new("desk-search");
        let program = Program::start(&dir, true);
        for end in 1..=HD.len() {
            program.act(HeadphoneAction::Search(HD[..end].into()));
        }
        let page = program.wait(|page| page.searched == HD);
        assert_eq!(page.found[0].name, HD);
        assert!(page.found.len() <= RESULTS && !page.found[0].here);
        let same = program.desk.page().0.found;
        assert!(
            Arc::ptr_eq(&same, &page.found),
            "the window compares it every time"
        );
        program.act(HeadphoneAction::Search(String::new()));
        assert!(
            program
                .wait(|page| page.searched.is_empty())
                .found
                .is_empty()
        );
        for on in [false, true] {
            program.act(HeadphoneAction::Compare(on));
            assert_eq!(program.desk.page().0.corrected, on);
        }
        // Clicks that mean nothing here do no harm.
        for action in [
            HeadphoneAction::Pick(3),
            HeadphoneAction::ChooseTarget(Some(9)),
            HeadphoneAction::ChooseTarget(None),
            HeadphoneAction::Use,
            HeadphoneAction::Refresh,
            HeadphoneAction::FinishImport {
                device: 99,
                form: window::Form::Earbud,
            },
        ] {
            program.act(action);
        }
        std::thread::sleep(Duration::from_millis(100));
        let page = program.desk.page().0;
        assert!(!page.on && page.downloading.is_none() && page.error.is_none());
        assert_eq!(program.net.asked.load(Relaxed), 0);
    }

    #[test]
    fn a_folder_that_cannot_be_used_is_told() {
        let dir = TempDir::new("desk-folder");
        std::fs::write(dir.0.join("eq"), "a file").unwrap();
        let program = Program::start(&dir, true);
        let error = program.desk.page().0.error.unwrap();
        assert!(error.contains("could not be made"), "{error}");
        let (sound, (loaded, _)) = (program.sound.clone(), mpsc::channel());
        let desk = Desk::open("eq".into(), Net(program.net.clone()), sound, loaded, || {});
        while desk.page().0.error.is_none() {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}
