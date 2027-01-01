//! The headphone correction, and the bass and treble sliders that come after
//! it: what the screen asks for and what it shows. The calls come from any
//! background thread. Those that only read never wait for a download or a fit.

use crate::mixer::{Correction, Shared};
use crate::names;
use crate::room::RATE;
use headstage_eq::{
    Band, EqProfile, FilterKind, Form, MAX_BANDS, TargetCurve, loudness_db, response_db,
};
use headstage_eq_store::{Choice, Fetch, FetchError, Headphone, Store};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex, MutexGuard};

const LICENCE: &str = include_str!("../../../../crates/headstage-eq-store/data/AutoEq-LICENSE.txt");
const RESULTS: usize = 60;
const POINTS: usize = 96;
/// No target file is longer than this many bytes.
const LONGEST: usize = 4 << 20;
const LONGEST_NAME: usize = 60;
/// This file is there while the correction is switched off for comparing. The
/// store leaves files with such a name alone.
const OFF: &str = "not-corrected";
/// This file is there while only in-ear models and targets are shown.
const IN_EAR: &str = "in-ear";
/// Where the sliders are, one line for each headphone that has them off zero.
const TONES: &str = "tone";
/// How many steps of half a dB a slider goes to either side.
const STEPS: i32 = 12;

/// Bass and treble, in steps of half a dB.
type Tone = [i8; 2];

/// Every order gets a number, and only the newest one counts.
type Turn = Arc<AtomicU64>;

thread_local! {
    /// The order this thread works on. 0 may not download.
    static ORDER: Cell<u64> = const { Cell::new(0) };
}

/// Downloads only for the newest order.
struct Asked<F> {
    inner: F,
    turn: Turn,
}

impl<F: Fetch> Fetch for Asked<F> {
    fn fetch(&self, url: &str) -> Result<Vec<u8>, FetchError> {
        if ORDER.get() == 0 {
            return Err(FetchError("nobody asked for it".into()));
        }
        let answer = self.inner.fetch(url);
        if ORDER.get() != self.turn.load(Relaxed) {
            return Err(FetchError("something else was chosen".into()));
        }
        answer
    }
}

struct Picked {
    headphone: Headphone,
    /// `None` is AutoEq's own correction.
    target: Option<String>,
    /// `None` if nothing plays because of what the note says.
    profile: Option<EqProfile>,
}

#[derive(Default)]
struct State {
    picked: Option<Picked>,
    note: String,
    /// By the name of the headphone, so that another measurement of it keeps
    /// them. The empty name is for no headphone.
    tones: BTreeMap<String, Tone>,
}

impl State {
    fn name(&self) -> &str {
        self.picked.as_ref().map_or("", |p| &p.headphone.name)
    }

    fn tone(&self) -> Tone {
        self.tones.get(self.name()).copied().unwrap_or_default()
    }

    fn profile(&self) -> Option<EqProfile> {
        self.picked.as_ref().and_then(|p| p.profile.clone())
    }
}

pub struct Eq<F: Fetch> {
    store: Store<Asked<F>>,
    dir: PathBuf,
    turn: Turn,
    state: Mutex<State>,
    /// Only in-ear models and targets are shown. The sound does not change.
    in_ear: AtomicBool,
    shared: Arc<Shared>,
}

impl<F: Fetch> Eq<F> {
    /// Knows what was chosen last, and plays nothing yet: see [`Eq::resume`].
    pub fn open(dir: PathBuf, fetch: F, shared: Arc<Shared>) -> Result<Self, String> {
        let turn = Turn::default();
        let fetch = Asked {
            inner: fetch,
            turn: turn.clone(),
        };
        let store = Store::open(&dir, fetch).map_err(text)?;
        shared.corrected.store(!dir.join(OFF).exists(), Relaxed);
        let mut state = State {
            tones: read_tones(&dir.join(TONES)),
            ..State::default()
        };
        if let Choice::Headphone { headphone, target } = store.choice() {
            state.picked = Some(Picked {
                headphone,
                target,
                profile: None,
            });
        } else if store.choice_is_damaged() {
            state.note = "The file with your choice of headphones is damaged, so they are not \
                          corrected now. Pick them again."
                .into();
            // Once is enough.
            let _ = store.set_choice(&Choice::None);
        }
        let in_ear = AtomicBool::new(dir.join(IN_EAR).exists());
        Ok(Self {
            store,
            dir,
            turn,
            state: Mutex::new(state),
            in_ear,
            shared,
        })
    }

    /// Plays what was chosen last, without a network. A fit takes a moment, and
    /// anything chosen in the meantime counts more.
    pub fn resume(&self) {
        let waiting = |state: &State| {
            let picked = state.picked.as_ref().filter(|p| p.profile.is_none());
            picked.map(|p| (p.headphone.clone(), p.target.clone()))
        };
        let chosen = waiting(&self.state());
        let Some(chosen) = chosen else {
            // Without a correction there are still the sliders.
            self.apply(&self.state());
            return;
        };
        let (headphone, target) = chosen.clone();
        let (picked, note) = self.without_a_download(headphone, target);
        let mut state = self.state();
        if waiting(&state).as_ref() == Some(&chosen) {
            self.play(&mut state, Some(picked), note);
        }
    }

    pub fn search(&self, words: &str) -> String {
        let catalogue = self.store.catalogue();
        let found = catalogue.search_where(words, RESULTS, |h| self.offered(h.form));
        rows(found.into_iter().map(|h| {
            row(&[
                &h.path,
                &h.name,
                &h.form.to_string(),
                &h.measurer,
                &h.rig.to_string(),
                flag(self.store.is_cached(h)),
            ])
        }))
    }

    /// AutoEq's own first, with an empty name.
    pub fn targets(&self, path: Option<&str>) -> String {
        let state = self.state();
        let picked = state.picked.as_ref();
        let headphone = match path {
            Some(path) => self.find(path),
            None => picked.map(|p| p.headphone.clone()),
        };
        let chosen = picked
            .filter(|p| Some(&p.headphone) == headphone.as_ref())
            .map(|p| p.target.clone().unwrap_or_default());
        drop(state);
        let is_chosen = |name: &str| flag(chosen.as_deref() == Some(name));
        let bundled = TargetCurve::bundled();
        let (credit, licence) = bundled
            .first()
            .map_or(("", ""), |t| (t.credit.as_str(), t.licence.as_str()));
        let own = row(&["", credit, licence, "0", is_chosen(""), ""]);
        let measured = |h: &Headphone| self.store.catalogue().has_measurement(h);
        let others = if headphone.as_ref().is_some_and(measured) {
            self.store.targets()
        } else {
            Vec::new()
        };
        // The one in use stays in sight, whatever its kind.
        let listed = others
            .iter()
            .filter(|t| self.offered(t.form) || chosen.as_deref() == Some(&t.name));
        rows(std::iter::once(own).chain(listed.map(|t| {
            let warning = headphone.as_ref().and_then(|h| t.mismatch(h.rig, h.form));
            row(&[
                &t.name,
                &t.credit,
                &t.licence,
                flag(!bundled.iter().any(|b| b.name == t.name)),
                is_chosen(&t.name),
                &warning.unwrap_or_default(),
            ])
        })))
    }

    /// Corrects for a headphone, and downloads it first if it is not there.
    /// Until all has worked, sound and choice stay as they were. No path: no
    /// correction.
    pub fn choose(&self, path: Option<&str>, target: Option<&str>) -> Result<(), String> {
        let Some(path) = path else {
            let mut state = self.state();
            self.turn.fetch_add(1, Relaxed);
            self.play(&mut state, None, String::new());
            return self.store.set_choice(&Choice::None).map_err(text);
        };
        let headphone = self
            .find(path)
            .ok_or("This is not a headphone from the list. Choose one from the list.")?;
        let target = target.filter(|name| !name.is_empty()).map(str::to_owned);
        self.correct(headphone, target, false)
    }

    /// Downloads the picked headphone again.
    pub fn refresh(&self) -> Result<(), String> {
        let state = self.state();
        let picked = state.picked.as_ref();
        let (headphone, target) = picked
            .map(|p| (p.headphone.clone(), p.target.clone()))
            .ok_or("Pick a headphone first.")?;
        drop(state);
        self.correct(headphone, target, true)
    }

    /// `again` downloads even what is there, and leaves the switch alone.
    fn correct(
        &self,
        headphone: Headphone,
        target: Option<String>,
        again: bool,
    ) -> Result<(), String> {
        let order = self.turn.fetch_add(1, Relaxed) + 1;
        ORDER.set(order);
        let ready = if again {
            self.store.refresh(&headphone).map(drop)
        } else {
            Ok(())
        };
        let made = ready.and_then(|()| self.store.correction(&headphone, target.as_deref()));
        ORDER.set(0);
        let mut state = self.state();
        // Overtaken by a newer choice, or the target has been removed meanwhile.
        let gone = |name: &String| self.store.targets().iter().all(|t| t.name != *name);
        if self.turn.load(Relaxed) != order || (made.is_ok() && target.as_ref().is_some_and(gone)) {
            return Ok(());
        }
        let profile = Some(made.map_err(text)?);
        let choice = Choice::Headphone {
            headphone: headphone.clone(),
            target: target.clone(),
        };
        let switched = if again { Ok(()) } else { self.switch(true) };
        let picked = Picked {
            headphone,
            target,
            profile,
        };
        self.play(&mut state, Some(picked), String::new());
        // If it cannot be kept, it still plays today.
        self.store.set_choice(&choice).map_err(text).and(switched)
    }

    /// With the correction, or the plain sound just as loud.
    pub fn compare(&self, on: bool) -> Result<(), String> {
        let _state = self.state();
        self.switch(on)
    }

    fn switch(&self, on: bool) -> Result<(), String> {
        self.shared.corrected.store(on, Relaxed);
        self.mark(OFF, !on)
    }

    /// Shows only in-ear models and targets, or all. Changes nothing that is
    /// heard or chosen.
    pub fn show_in_ear(&self, on: bool) -> Result<(), String> {
        let _state = self.state();
        self.in_ear.store(on, Relaxed);
        self.mark(IN_EAR, on)
    }

    /// Whether headphones and targets of this kind are listed.
    fn offered(&self, form: Form) -> bool {
        !self.in_ear.load(Relaxed) || form != Form::OverEar
    }

    /// Makes an empty file be there or not, which is how a switch is kept.
    fn mark(&self, name: &str, there: bool) -> Result<(), String> {
        let file = self.dir.join(name);
        let kept = if there {
            std::fs::write(file, "")
        } else {
            std::fs::remove_file(file)
        };
        match kept {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(text(format!(
                "The switch could not be saved on this device: {e}."
            ))),
            _ => Ok(()),
        }
    }

    /// Moves the sliders of the picked headphone, in steps of half a dB.
    pub fn tone(&self, bass: i32, treble: i32) -> Result<(), String> {
        let tone = [bass, treble].map(|v| v.clamp(-STEPS, STEPS) as i8);
        let mut state = self.state();
        let name = state.name().to_owned();
        if tone == Tone::default() {
            state.tones.remove(&name);
        } else {
            state.tones.insert(name, tone);
        }
        self.apply(&state);
        write_tones(&self.dir.join(TONES), &state.tones).map_err(|e| {
            text(format!(
                "Bass and treble could not be saved on this device: {e}."
            ))
        })
    }

    /// Removes the downloads and the choice. The user's own targets stay.
    pub fn clear(&self) -> Result<(), String> {
        let mut state = self.state();
        self.turn.fetch_add(1, Relaxed);
        self.play(&mut state, None, String::new());
        self.store.clear().map_err(text).and(self.switch(true))
    }

    /// Keeps a target of the user's, and uses it if a headphone is picked.
    pub fn import(&self, name: &str, rig: &str, form: &str, csv: &str) -> Result<(), String> {
        let name = clean(name);
        let mut name: String = name.trim().chars().take(LONGEST_NAME).collect();
        let refuse = |why: String| format!("\"{name}\" cannot be used as a target: {why}.");
        if csv.len() > LONGEST {
            return Err(refuse("it is far too long".into()));
        }
        let rig = names::rig(rig).ok_or_else(|| refuse("the device is not known".into()))?;
        let form = names::form(form).ok_or_else(|| refuse("the kind is not known".into()))?;
        let mut target =
            TargetCurve::from_csv(&name, rig, form, csv).map_err(|e| refuse(e.to_string()))?;
        if name.is_empty() {
            name = "My target".into();
        }
        if TargetCurve::bundled().iter().any(|t| t.name == name) {
            name += " (mine)";
        }
        target.name.clone_from(&name);
        self.store.import_target(&target).map_err(text)?;
        let state = self.state();
        let picked = state.picked.as_ref().map(|p| p.headphone.clone());
        drop(state);
        match picked {
            Some(h) if self.store.catalogue().has_measurement(&h) => {
                self.correct(h, Some(name), false)
            }
            _ => Ok(()),
        }
    }

    /// Removes a target of the user's. If it was in use, AutoEq's own
    /// correction plays from then on.
    pub fn forget(&self, target: &str) -> Result<(), String> {
        let mut state = self.state();
        self.store.remove_target(target).map_err(text)?;
        let used = |p: &Picked| p.target.as_deref() == Some(target);
        let Some(p) = state.picked.take_if(|p| used(p)) else {
            return Ok(());
        };
        let choice = Choice::Headphone {
            headphone: p.headphone.clone(),
            target: None,
        };
        let (picked, note) = self.without_a_download(p.headphone, None);
        self.play(&mut state, Some(picked), note);
        self.store.set_choice(&choice).map_err(text)
    }

    pub fn state_row(&self) -> String {
        let state = self.state();
        let corrected = flag(self.shared.corrected.load(Relaxed));
        let catalogue = self.store.catalogue();
        let entries = catalogue.entries().iter();
        let size = entries.filter(|h| self.offered(h.form)).count().to_string();
        let bytes = self.downloaded().to_string();
        let plays = flag(state.profile().is_some());
        let [bass, treble] = state.tone().map(|v| v.to_string());
        let in_ear = flag(self.in_ear.load(Relaxed));
        let Some(p) = &state.picked else {
            return row(&[
                "",
                "",
                "",
                "",
                "",
                "",
                corrected,
                "0.0",
                &bytes,
                &size,
                "0",
                &state.note,
                plays,
                &bass,
                &treble,
                in_ear,
            ]);
        };
        // How much the correction turns everything down, sliders or not.
        let level = p.profile.as_ref().map_or(0.0, |profile| {
            let sliders = mix(None, state.tone()).map_or(0.0, |[_, off]| off.preamp_db);
            mix(Some(profile.clone()), state.tone()).map_or(0.0, |[_, off]| off.preamp_db - sliders)
        });
        row(&[
            &p.headphone.path,
            &p.headphone.name,
            &p.headphone.form.to_string(),
            &p.headphone.measurer,
            &p.headphone.rig.to_string(),
            p.target.as_deref().unwrap_or_default(),
            corrected,
            // Adding 0 makes a minus zero a zero.
            &format!("{:.1}", (level * 10.0).round() / 10.0 + 0.0),
            &bytes,
            &size,
            flag(catalogue.has_measurement(&p.headphone)),
            &state.note,
            plays,
            &bass,
            &treble,
            in_ear,
        ])
    }

    /// What correction and sliders do to the sound that is heard now, without
    /// the gain that only makes room for them.
    pub fn curve(&self) -> Vec<f32> {
        let state = self.state();
        let heard = mix(state.profile(), state.tone()).map(|[on, off]| {
            if self.shared.corrected.load(Relaxed) {
                on
            } else {
                off
            }
        });
        drop(state);
        let hz: Vec<f32> = (0..POINTS)
            .map(|i| 20.0 * 1000f32.powf(i as f32 / (POINTS - 1) as f32))
            .collect();
        let profile = EqProfile {
            preamp_db: 0.0,
            bands: heard.map_or_else(Vec::new, |p| p.bands),
        };
        response_db(&profile, RATE as f32, &hz)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Makes this what is heard and shown.
    fn play(&self, state: &mut State, picked: Option<Picked>, note: String) {
        state.picked = picked;
        state.note = note;
        self.apply(state);
    }

    /// Makes this what is heard.
    fn apply(&self, state: &State) {
        self.shared.correct(mix(state.profile(), state.tone()));
    }

    /// The correction and a note if it is not all as it was. Downloads nothing.
    fn without_a_download(&self, headphone: Headphone, wanted: Option<String>) -> (Picked, String) {
        let mut note = String::new();
        let mut target = wanted;
        if let Some(name) = &target {
            if !self.store.targets().iter().any(|t| t.name == *name) {
                note = format!(
                    "The target \"{name}\" is no longer on this phone, so AutoEq's own \
                     correction plays."
                );
                target = None;
            }
        }
        let made = if self.store.is_cached(&headphone) {
            let made = self.store.correction(&headphone, target.as_deref());
            made.map_err(text)
        } else {
            Err(format!(
                "The correction for {} is no longer whole on this phone, so your headphones are \
                 not corrected now. Download it again.",
                headphone.name
            ))
        };
        let profile = made.map_err(|e| note = e).ok();
        let picked = Picked {
            headphone,
            target,
            profile,
        };
        (picked, note)
    }

    fn find(&self, path: &str) -> Option<Headphone> {
        let all = self.store.catalogue().entries();
        all.iter().find(|h| h.path == path).cloned()
    }

    /// Bytes that [`Eq::clear`] frees. The store counts the user's own targets
    /// too, and those stay.
    fn downloaded(&self) -> u64 {
        let files = std::fs::read_dir(&self.dir).into_iter().flatten().flatten();
        files
            .filter(|file| file.file_name().as_encoded_bytes().starts_with(b"eq-"))
            .filter_map(|file| Some(file.metadata().ok()?.len()))
            .sum()
    }
}

/// The credit in one line, then the licence that asks to go with the files.
pub fn about() -> String {
    format!("Headphone corrections: AutoEq by Jaakko Pasanen (MIT)\n\n{LICENCE}")
}

/// What to play with the correction and without it, equally loud. Neither is
/// louder than the profile or the plain sound.
#[cfg(test)]
pub(crate) fn pair(on: EqProfile) -> [EqProfile; 2] {
    matched(on, EqProfile::default())
}

/// The two sounds to play: the correction, if any, then the sliders, and the
/// sliders alone. `None` changes nothing.
pub(crate) fn mix(correction: Option<EqProfile>, tone: Tone) -> Correction {
    let sliders = sliders(tone);
    let Some(mut on) = correction else {
        return (!sliders.bands.is_empty()).then(|| [sliders.clone(), sliders]);
    };
    if !sliders.bands.is_empty() {
        on.bands.truncate(MAX_BANDS - sliders.bands.len());
        on.preamp_db += sliders.preamp_db;
        on.bands.extend_from_slice(&sliders.bands);
    }
    Some(matched(on, sliders))
}

/// The two shelves of the sliders, and a preamp that takes away as much as they
/// add at most, so that a boost needs no room that was not there.
fn sliders([bass, treble]: Tone) -> EqProfile {
    let shelves = [
        (FilterKind::LowShelf, 105.0, bass),
        (FilterKind::HighShelf, 4000.0, treble),
    ];
    let bands = shelves.into_iter().filter(|(_, _, steps)| *steps != 0);
    let mut profile = EqProfile {
        preamp_db: 0.0,
        bands: bands
            .map(|(kind, freq_hz, steps)| Band {
                kind,
                freq_hz,
                q: 0.7,
                gain_db: f32::from(steps) / 2.0,
            })
            .collect(),
    };
    // From 0 Hz to half the sample rate: a shelf is highest at one end.
    let hz: Vec<f32> = std::iter::once(0.0)
        .chain((0..=120).map(|i| 10.0 * 2400f32.powf(i as f32 / 120.0)))
        .collect();
    let highest = response_db(&profile, RATE as f32, &hz)
        .into_iter()
        .fold(0.0, f32::max);
    profile.preamp_db -= highest;
    profile
}

/// Turns the louder one down to the other.
fn matched(mut on: EqProfile, mut off: EqProfile) -> [EqProfile; 2] {
    let louder = [&on, &off].map(|p| loudness_db(p, RATE as f32));
    let quieter = louder[0].min(louder[1]);
    on.preamp_db -= louder[0] - quieter;
    off.preamp_db -= louder[1] - quieter;
    [on, off]
}

/// Lines that cannot be read are dropped.
fn read_tones(file: &Path) -> BTreeMap<String, Tone> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let line = |line: &str| {
        let mut fields = line.splitn(3, '\t');
        let mut step = || {
            let step: i8 = fields.next()?.parse().ok()?;
            (i32::from(step).abs() <= STEPS).then_some(step)
        };
        let tone = [step()?, step()?];
        Some((fields.next()?.to_owned(), tone))
    };
    text.lines().filter_map(line).collect()
}

/// Written whole under another name first, so that there is never half a file.
fn write_tones(file: &Path, tones: &BTreeMap<String, Tone>) -> std::io::Result<()> {
    let lines = tones
        .iter()
        .map(|(name, [bass, treble])| format!("{bass}\t{treble}\t{}\n", clean(name)));
    let new = file.with_extension("new");
    std::fs::write(&new, lines.collect::<String>())?;
    std::fs::rename(new, file)
}

/// An error as the screen shows it, without the system's own words.
fn text(error: impl ToString) -> String {
    let text = error.to_string();
    if let (Some(at), true) = (text.rfind(": "), text.contains("(os error ")) {
        let full = text.contains("(os error 28)");
        let why = if full { ": the phone is full" } else { "" };
        return format!("{}{why}.", &text[..at]);
    }
    // There can be a network that is too slow, or an answer that is no file.
    text.replace("Connect to the internet", "Check the internet connection")
}

fn flag(on: bool) -> &'static str {
    if on { "1" } else { "0" }
}

/// No tab or line end is left to be taken for the end of a field or row.
fn clean(field: &str) -> String {
    field.replace(|c: char| c.is_control(), " ")
}

fn row(fields: &[&str]) -> String {
    let fields: Vec<String> = fields.iter().map(|f| clean(f)).collect();
    fields.join("\t")
}

fn rows(rows: impl Iterator<Item = String>) -> String {
    rows.collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mixer::Mixer;
    use crate::room;
    use std::sync::atomic::{AtomicBool, AtomicU32};
    use std::time::Duration;

    const A: (&str, &str) = (
        include_str!(
            "../../../../crates/headstage-eq/tests/fixtures/made-up-over-ear-a_ParametricEQ.txt"
        ),
        include_str!("../../../../crates/headstage-eq/tests/fixtures/made-up-over-ear-a.csv"),
    );
    const B: (&str, &str) = (
        include_str!(
            "../../../../crates/headstage-eq/tests/fixtures/made-up-over-ear-b_ParametricEQ.txt"
        ),
        include_str!("../../../../crates/headstage-eq/tests/fixtures/made-up-over-ear-b.csv"),
    );
    const TARGET: &str = "frequency,raw\n20,6\n200,0\n1000,0\n20000,-6\n";

    /// A server in memory: K371 gets B, everything else A.
    #[derive(Default)]
    struct Server {
        offline: AtomicBool,
        broken: AtomicBool,
        /// Holds the answer for the HD 650 back.
        slow: AtomicBool,
        asked: AtomicU32,
    }

    struct Web(Arc<Server>);

    impl Fetch for Web {
        fn fetch(&self, url: &str) -> Result<Vec<u8>, FetchError> {
            let server = &self.0;
            server.asked.fetch_add(1, Relaxed);
            while server.slow.load(Relaxed) && url.contains("650") {
                std::thread::sleep(Duration::from_millis(1));
            }
            if server.offline.load(Relaxed) {
                return Err(FetchError("there is no connection to the server".into()));
            }
            if server.broken.load(Relaxed) {
                return Ok("<html>Sign in</html>".into());
            }
            let (eq, csv) = if url.contains("K371") { B } else { A };
            Ok(if url.ends_with(".csv") { csv } else { eq }.into())
        }
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("headstage-android-eq-{}-{name}", std::process::id());
            Self(std::env::temp_dir().join(name))
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct App {
        eq: Eq<Web>,
        server: Arc<Server>,
        shared: Arc<Shared>,
    }

    impl App {
        /// The app as it is started, resumed or not.
        fn opened(folder: &Folder) -> Self {
            let server = Arc::new(Server::default());
            let shared = Arc::new(Shared::default());
            let eq = Eq::open(folder.0.clone(), Web(server.clone()), shared.clone()).unwrap();
            Self { eq, server, shared }
        }

        fn start(folder: &Folder) -> Self {
            let app = Self::opened(folder);
            app.eq.resume();
            app
        }

        /// A restart in flight mode. Nothing may even be asked for.
        fn restart(folder: &Folder) -> Self {
            let app = Self::opened(folder);
            app.server.offline.store(true, Relaxed);
            app.eq.resume();
            assert_eq!(app.server.asked.load(Relaxed), 0);
            app
        }

        /// What an output would play now, bit for bit.
        fn hear(&self) -> Vec<u32> {
            self.shared.set_playing(true);
            let set = room::prepare(&room::unity()).unwrap();
            let mut mixer = Mixer::new(set, &self.shared);
            let mut out = vec![0.0; 2 * 4800];
            for i in 0..4800u32 {
                let v = (i * i % 997) as f32 / 9970.0;
                self.shared.queue.push([v, -v]).unwrap();
            }
            mixer.render(&self.shared, &mut out);
            out.iter().map(|v| v.to_bits()).collect()
        }

        fn path(&self, name: &str, measurer: &str) -> String {
            let all = self.eq.store.catalogue().entries();
            let mut fits = all
                .iter()
                .filter(|h| h.name == name && h.measurer == measurer);
            fits.next().unwrap().path.clone()
        }

        fn hd650(&self) -> String {
            self.path("Sennheiser HD 650", "oratory1990")
        }

        fn k371(&self) -> String {
            self.path("AKG K371", "oratory1990")
        }

        fn row(&self) -> Vec<String> {
            let row = self.eq.state_row();
            assert!(!row.contains('\n'));
            let fields: Vec<String> = row.split('\t').map(str::to_owned).collect();
            assert_eq!(fields.len(), 16, "{row}");
            fields
        }
    }

    fn plain() -> Vec<u32> {
        App::start(&Folder::new("plain")).hear()
    }

    #[test]
    fn everything_chosen_is_back_after_a_restart_in_flight_mode() {
        let folder = Folder::new("restart");
        let app = App::start(&folder);
        assert_eq!(app.hear(), plain());
        assert_eq!(
            app.row(),
            [
                "", "", "", "", "", "", "1", "0.0", "0", "8054", "0", "", "0", "0", "0", "0"
            ]
        );
        assert_eq!(app.eq.curve(), vec![0.0; 96]);
        assert_eq!(app.server.asked.load(Relaxed), 0);

        app.eq.choose(Some(&app.hd650()), None).unwrap();
        let own = app.hear();
        assert_ne!(own, plain());
        let again = App::restart(&folder);
        assert_eq!((again.hear(), again.row()), (own.clone(), app.row()));

        app.eq
            .choose(Some(&app.hd650()), Some("AutoEq in-ear"))
            .unwrap();
        let fitted = app.hear();
        assert!(fitted != own && fitted != plain());
        app.eq.compare(false).unwrap();
        let off = app.hear();
        assert!(off != fitted);
        let again = App::restart(&folder);
        assert_eq!((again.hear(), again.row()), (off, app.row()));
        assert_eq!((&*again.row()[5], &*again.row()[6]), ("AutoEq in-ear", "0"));
        again.eq.compare(true).unwrap();
        assert_eq!(again.hear(), fitted);
        assert_eq!(App::restart(&folder).hear(), fitted);

        app.eq.choose(None, None).unwrap();
        assert_eq!(app.hear(), plain());
        let again = App::restart(&folder);
        assert_eq!((again.hear(), &*again.row()[0]), (plain(), ""));
    }

    #[test]
    fn a_failed_download_leaves_the_sound_and_the_choice() {
        let folder = Folder::new("failed");
        let app = App::start(&folder);
        app.eq.choose(Some(&app.hd650()), None).unwrap();
        app.eq.compare(false).unwrap();
        let (sound, row) = (app.hear(), app.row());
        for flag in [&app.server.offline, &app.server.broken] {
            flag.store(true, Relaxed);
            for path in [Some(&*app.k371()), Some("oratory1990/no such thing")] {
                let error = app.eq.choose(path, None).unwrap_err();
                assert!(error.ends_with('.'), "{error}");
            }
            assert!(app.eq.refresh().is_err());
            flag.store(false, Relaxed);
            assert_eq!((app.hear(), app.row()), (sound.clone(), row.clone()));
        }
        let again = App::restart(&folder);
        assert_eq!((again.hear(), again.row()), (sound, row));

        // Also while the choice of last time is not playing yet.
        let app = App::opened(&folder);
        app.server.offline.store(true, Relaxed);
        assert!(app.eq.choose(Some(&app.k371()), None).is_err());
        app.eq.resume();
        assert_eq!(app.hear(), again.hear());
    }

    #[test]
    fn only_the_newest_choice_counts_and_nothing_waits_for_a_slow_one() {
        let folder = Folder::new("newest");
        let app = App::start(&folder);
        let newest: [&dyn Fn(); 3] = [
            &|| app.eq.choose(Some(&app.k371()), None).unwrap(),
            &|| app.eq.choose(None, None).unwrap(),
            &|| app.eq.clear().unwrap(),
        ];
        for act in newest {
            app.eq.clear().unwrap();
            app.server.slow.store(true, Relaxed);
            let asked = app.server.asked.load(Relaxed);
            std::thread::scope(|s| {
                let slow = s.spawn(|| app.eq.choose(Some(&app.hd650()), None));
                while app.server.asked.load(Relaxed) == asked {
                    std::thread::yield_now();
                }
                // None of these waits, or this test would never end.
                app.eq.search("sennheiser");
                app.eq.targets(None);
                app.eq.curve();
                app.row();
                app.eq.compare(true).unwrap();
                act();
                let after = (app.hear(), app.row());
                app.server.slow.store(false, Relaxed);
                assert_eq!(slow.join().unwrap(), Ok(()));
                assert_eq!((app.hear(), app.row()), after);
            });
            assert!(app.eq.search("sennheiser hd 650").contains("\t0"));
            assert!(!app.eq.search("sennheiser hd 650").contains("\t1"));
        }
    }

    #[test]
    fn damage_is_told_and_not_played() {
        let folder = Folder::new("damage");
        let app = App::start(&folder);
        app.eq.choose(Some(&app.hd650()), None).unwrap();
        let sound = app.hear();
        let files = std::fs::read_dir(&folder.0).unwrap().flatten();
        let mut stored = files.filter(|f| f.file_name().to_string_lossy().starts_with("eq-"));
        std::fs::write(stored.next().unwrap().path(), "half").unwrap();
        let again = App::restart(&folder);
        assert_eq!(again.hear(), plain());
        assert_eq!(again.row()[1], "Sennheiser HD 650");
        assert!(again.row()[11].contains("no longer whole"));
        again.server.offline.store(false, Relaxed);
        again.eq.refresh().unwrap();
        assert_eq!((again.hear(), &*again.row()[11]), (sound, ""));

        std::fs::write(folder.0.join("choice"), "half").unwrap();
        let again = App::restart(&folder);
        assert_eq!((again.hear(), &*again.row()[0]), (plain(), ""));
        assert!(again.row()[11].contains("damaged"));
        // Told once.
        assert_eq!(App::restart(&folder).row()[11], "");
    }

    #[test]
    fn a_target_of_the_users_is_kept_played_and_forgotten() {
        let folder = Folder::new("target");
        let app = App::start(&folder);
        let import = |name: &str| app.eq.import(name, "gras-45", "over-ear", TARGET);
        // Without a headphone it is only kept.
        import("Mine").unwrap();
        assert_eq!(app.row()[0], "");
        app.eq.choose(Some(&app.hd650()), None).unwrap();
        let own = app.hear();
        import("My\ttarget\n").unwrap();
        assert_eq!(app.row()[5], "My target");
        let mine = app.hear();
        assert_ne!(mine, own);
        let again = App::restart(&folder);
        assert_eq!((again.hear(), again.row()), (mine, app.row()));

        // A name that comes with the app is not taken over.
        let bundled = TargetCurve::bundled().remove(0).name;
        import(&bundled).unwrap();
        assert_eq!(app.row()[5], format!("{bundled} (mine)"));
        let row = app.row();
        assert!(import("").is_ok() && app.row()[5] == "My target");
        app.eq.forget("My target").unwrap();
        assert_eq!((app.hear(), &*app.row()[5]), (own.clone(), ""));
        assert_eq!(App::restart(&folder).hear(), own);
        for (rig, form, csv) in [
            ("gras-45", "over-ear", "nothing"),
            ("gras", "over-ear", TARGET),
            ("gras-45", "on-ear", TARGET),
        ] {
            let error = app.eq.import("Bad", rig, form, csv).unwrap_err();
            assert!(error.starts_with("\"Bad\" cannot be used"), "{error}");
        }
        assert!(
            app.eq
                .import("Bad", "bk-5128", "in-ear", &" ".repeat(LONGEST + 1))
                .is_err()
        );

        // One that is gone without having been forgotten here.
        app.eq.choose(Some(&app.hd650()), Some(&row[5])).unwrap();
        app.eq.store.remove_target(&row[5]).unwrap();
        let again = App::restart(&folder);
        assert_eq!((again.hear(), &*again.row()[5]), (own, ""));
        assert!(again.row()[11].contains("no longer on this phone"));
    }

    #[test]
    fn a_target_removed_while_it_is_fitted_is_not_chosen() {
        let folder = Folder::new("removed");
        let app = App::start(&folder);
        app.eq
            .import("Mine", "gras-45", "over-ear", TARGET)
            .unwrap();
        app.server.slow.store(true, Relaxed);
        std::thread::scope(|s| {
            let slow = s.spawn(|| app.eq.choose(Some(&app.hd650()), Some("Mine")));
            while app.server.asked.load(Relaxed) == 0 {
                std::thread::yield_now();
            }
            app.server.slow.store(false, Relaxed);
            // The target is read when the download is there: remove it in the fit.
            while !app.eq.search("sennheiser hd 650").contains("\t1") {
                std::thread::yield_now();
            }
            std::thread::sleep(Duration::from_millis(5));
            app.eq.forget("Mine").unwrap();
            let _ = slow.join().unwrap();
        });
        assert_eq!((app.hear(), &*app.row()[0]), (plain(), ""));
        // Removing a target that is not wanted does not stop a choice.
        app.eq.clear().unwrap();
        app.eq
            .import("Mine", "gras-45", "over-ear", TARGET)
            .unwrap();
        app.server.slow.store(true, Relaxed);
        let asked = app.server.asked.load(Relaxed);
        std::thread::scope(|s| {
            let slow = s.spawn(|| app.eq.choose(Some(&app.hd650()), None));
            while app.server.asked.load(Relaxed) == asked {
                std::thread::yield_now();
            }
            app.eq.forget("Mine").unwrap();
            app.server.slow.store(false, Relaxed);
            slow.join().unwrap().unwrap();
        });
        assert_eq!(app.row()[1], "Sennheiser HD 650");
    }

    #[test]
    fn errors_have_no_words_of_the_system() {
        for (code, words) in [(13, "It broke."), (28, "It broke: the phone is full.")] {
            let error = std::io::Error::from_raw_os_error(code);
            assert_eq!(text(format!("It broke: {error}.")), words);
        }
        assert_eq!(text("A: b. No."), "A: b. No.");
    }

    #[test]
    fn clearing_removes_the_downloads_and_the_choice() {
        let folder = Folder::new("clear");
        let app = App::start(&folder);
        app.eq
            .import("Mine", "gras-45", "over-ear", TARGET)
            .unwrap();
        app.eq.choose(Some(&app.hd650()), None).unwrap();
        app.eq.compare(false).unwrap();
        assert!(app.row()[8].parse::<u64>().unwrap() > 1000);
        app.eq.clear().unwrap();
        for app in [&app, &App::restart(&folder)] {
            assert_eq!(app.hear(), plain());
            let row = app.row();
            assert_eq!((&*row[0], &*row[6], &*row[8]), ("", "1", "0"));
            assert_eq!(app.eq.store.targets().last().unwrap().name, "Mine");
        }
        assert_eq!(app.eq.refresh().unwrap_err(), "Pick a headphone first.");
    }

    #[test]
    fn rows_are_as_the_screen_reads_them() {
        let folder = Folder::new("rows");
        let app = App::start(&folder);
        let (hd650, k371) = (app.hd650(), app.k371());
        app.eq.choose(Some(&hd650), None).unwrap();
        let row = app.row();
        assert_eq!(
            row[..7],
            [
                &*hd650,
                "Sennheiser HD 650",
                "over-ear",
                "oratory1990",
                &*row[4],
                "",
                "1"
            ]
        );
        let level: f32 = row[7].parse().unwrap();
        assert!((-20.0..=0.0).contains(&level) && row[7].contains('.') && row[7] != "-0.0");
        assert_eq!(&row[9..], ["8054", "1", "", "1", "0", "0", "0"]);
        let curve = app.eq.curve();
        assert_eq!(curve.len(), 96);
        assert!(curve.iter().any(|db| db.abs() > 1.0));

        let found = app.eq.search("sennheiser");
        assert_eq!(found.lines().count(), 60);
        assert!(found.lines().all(|l| l.split('\t').count() == 6));
        let found = app.eq.search("sennheiser hd 650");
        let first = found.lines().find(|l| l.starts_with(&format!("{hd650}\t")));
        assert!(first.unwrap().ends_with("\t1"));
        assert_eq!(app.eq.search("no such headphone at all"), "");

        let targets = app.eq.targets(None);
        assert_eq!(targets, app.eq.targets(Some(&hd650)));
        assert!(targets.lines().count() > 1);
        assert!(targets.lines().all(|l| l.split('\t').count() == 6));
        let own: Vec<&str> = targets.lines().next().unwrap().split('\t').collect();
        assert_eq!((own[0], own[3], own[4], own[5]), ("", "0", "1", ""));
        // An in-ear target does not fit.
        let in_ear = targets
            .lines()
            .find(|l| l.starts_with("AutoEq in-ear\t"))
            .unwrap();
        assert!(!in_ear.ends_with('\t'));
        let other = app.eq.targets(Some(&k371));
        assert!(other.lines().all(|l| l.split('\t').nth(4) == Some("0")));
        let unmeasured = app.path("Sennheiser HD 650", "crinacle");
        assert_eq!(app.eq.targets(Some(&unmeasured)).lines().count(), 1);
        app.eq.choose(Some(&unmeasured), None).unwrap();
        assert_eq!(app.row()[10], "0");
        assert!(about().contains("Permission is hereby granted"));
    }

    fn sliders_of(app: &App) -> (String, String) {
        let row = app.row();
        (row[13].clone(), row[14].clone())
    }

    fn at(bass: &str, treble: &str) -> (String, String) {
        (bass.into(), treble.into())
    }

    #[test]
    fn the_sliders_are_kept_for_each_headphone() {
        let folder = Folder::new("sliders");
        let app = App::start(&folder);
        app.eq.tone(4, -3).unwrap();
        let bare = app.hear();
        assert_ne!(bare, plain());
        assert_eq!((sliders_of(&app), &*app.row()[12]), (at("4", "-3"), "0"));
        // What is there after a restart is heard without a headphone too.
        let again = App::restart(&folder);
        assert_eq!((again.hear(), again.row()), (bare.clone(), app.row()));

        app.eq.choose(Some(&app.hd650()), None).unwrap();
        assert_eq!(sliders_of(&app), at("0", "0"));
        let corrected = app.hear();
        app.eq.tone(-6, 8).unwrap();
        let both = app.hear();
        assert!(both != corrected && both != bare);
        app.eq.choose(Some(&app.k371()), None).unwrap();
        assert_eq!(sliders_of(&app), at("0", "0"));
        app.eq.tone(2, 0).unwrap();
        // Another measurement of the same model keeps them.
        let other = app.path("Sennheiser HD 650", "crinacle");
        app.eq.choose(Some(&other), None).unwrap();
        assert_eq!(sliders_of(&app), at("-6", "8"));
        app.eq.choose(Some(&app.hd650()), None).unwrap();
        assert_eq!(
            (app.hear(), sliders_of(&app)),
            (both.clone(), at("-6", "8"))
        );
        let again = App::restart(&folder);
        assert_eq!((again.hear(), again.row()), (both, app.row()));

        // Back to zero is back to the correction alone, bit for bit.
        app.eq.tone(0, 0).unwrap();
        assert_eq!(app.hear(), corrected);
        assert_eq!(App::restart(&folder).hear(), corrected);
        app.eq.choose(None, None).unwrap();
        assert_eq!(
            (app.hear(), sliders_of(&app)),
            (bare.clone(), at("4", "-3"))
        );
        app.eq.tone(0, 0).unwrap();
        assert_eq!(app.hear(), plain());
        assert_eq!(App::restart(&folder).hear(), plain());

        // Never past the ends of the sliders.
        app.eq.tone(40, -40).unwrap();
        assert_eq!(sliders_of(&app), at("12", "-12"));
        // Removing the downloads leaves them.
        app.eq.choose(Some(&app.k371()), None).unwrap();
        app.eq.clear().unwrap();
        assert_eq!(sliders_of(&app), at("12", "-12"));
        app.eq.choose(Some(&app.k371()), None).unwrap();
        assert_eq!(sliders_of(&app), at("2", "0"));

        // Lines that are damaged are dropped, the others stay.
        let file = folder.0.join(TONES);
        std::fs::write(&file, "half\n99\t0\tAKG K371\n1\n3\t-1\t\n").unwrap();
        let again = App::restart(&folder);
        assert_eq!(sliders_of(&again), at("0", "0"));
        again.eq.choose(None, None).unwrap();
        assert_eq!(sliders_of(&again), at("3", "-1"));
    }

    #[test]
    fn the_curve_is_what_is_heard() {
        let folder = Folder::new("curve");
        let app = App::start(&folder);
        app.eq.tone(12, 0).unwrap();
        let bass = app.eq.curve();
        assert!(
            (bass[0] - 6.0).abs() < 0.1 && bass[95].abs() < 0.1,
            "{bass:?}"
        );
        app.eq.tone(0, -12).unwrap();
        let treble = app.eq.curve();
        assert!(
            treble[0].abs() < 0.1 && (treble[95] + 6.0).abs() < 0.2,
            "{treble:?}"
        );

        app.eq.choose(Some(&app.hd650()), None).unwrap();
        let corrected = app.eq.curve();
        app.eq.tone(0, -12).unwrap();
        let both = app.eq.curve();
        for i in 0..96 {
            assert!(
                (both[i] - corrected[i] - treble[i]).abs() < 0.01,
                "point {i}"
            );
        }
        app.eq.compare(false).unwrap();
        assert_eq!(app.eq.curve(), treble);
    }

    /// A correction that fills every band must not cost a slider its shelf.
    #[test]
    fn a_full_correction_still_hears_the_sliders() {
        let flat = Band {
            kind: FilterKind::Peak,
            freq_hz: 1000.0,
            q: 1.0,
            gain_db: 0.0,
        };
        let full = EqProfile {
            preamp_db: 0.0,
            bands: vec![flat; MAX_BANDS],
        };
        for (tone, low, high) in [
            ([12, 0], 6.0, 0.0),
            ([0, 12], 0.0, 6.0),
            ([-12, -12], -6.0, -6.0),
        ] {
            for profile in mix(Some(full.clone()), tone).unwrap() {
                let db = response_db(&profile, RATE as f32, &[20.0, 700.0, 20000.0]);
                assert!((db[0] - db[1] - low).abs() < 0.3, "{tone:?}: {db:?}");
                assert!((db[2] - db[1] - high).abs() < 0.3, "{tone:?}: {db:?}");
                assert!(profile.bands.len() <= MAX_BANDS);
            }
        }
    }

    #[test]
    fn a_boost_takes_its_own_room() {
        let flat = EqProfile::default();
        let peak = |p: &EqProfile| {
            let hz: Vec<f32> = (0..=2400).map(|i| i as f32 * 10.0).collect();
            let db = response_db(p, RATE as f32, &hz);
            db.into_iter().fold(f32::MIN, f32::max)
        };
        let full = EqProfile {
            preamp_db: -6.0,
            bands: vec![
                Band {
                    kind: FilterKind::Peak,
                    freq_hz: 100.0,
                    q: 1.0,
                    gain_db: 6.0,
                };
                MAX_BANDS
            ],
        };
        let made = headstage_eq::parse_parametric_eq(A.0).unwrap();
        let [bass, treble] = [0, 1].map(|i| sliders([[12, 0], [0, 12]][i]).bands[0]);
        assert_eq!(
            (bass.kind, bass.freq_hz, bass.q, bass.gain_db),
            (FilterKind::LowShelf, 105.0, 0.7, 6.0)
        );
        assert_eq!(
            (treble.kind, treble.freq_hz, treble.q, treble.gain_db),
            (FilterKind::HighShelf, 4000.0, 0.7, 6.0)
        );
        assert!(mix(None, [0, 0]).is_none());
        for correction in [None, Some(made), Some(full)] {
            let before = correction.as_ref().map_or(0.0, |p| peak(p).max(0.0));
            for tone in [[12, 0], [0, 12], [12, 12], [1, 1], [12, -12], [-12, -12]] {
                let both = mix(correction.clone(), tone).unwrap();
                for (i, profile) in both.iter().enumerate() {
                    let after = peak(profile);
                    assert!(
                        after <= before + 0.01,
                        "{tone:?} {i}: {after} over {before}"
                    );
                    assert!(profile.bands.len() <= MAX_BANDS);
                    assert!(profile.bands.ends_with(&sliders(tone).bands));
                }
            }
            // And the plain sound never comes out louder than it went in.
            let [_, off] = mix(correction, [12, 12]).unwrap_or([flat.clone(), flat.clone()]);
            assert!(loudness_db(&off, RATE as f32) <= 0.0);
        }
    }

    #[test]
    fn in_ear_only_changes_the_lists_and_nothing_heard() {
        let folder = Folder::new("in-ear");
        let app = App::start(&folder);
        let kinds = |app: &App| {
            let found = app.eq.search("sennheiser");
            let over = found
                .lines()
                .filter(|l| l.split('\t').nth(2) == Some("over-ear"));
            (over.count(), found.lines().count())
        };
        let names = |app: &App| -> Vec<String> {
            let targets = app.eq.targets(None);
            let name = |l: &str| l.split('\t').next().unwrap().to_owned();
            targets.lines().map(name).collect()
        };
        assert!(kinds(&app).0 > 0);
        app.eq.choose(Some(&app.hd650()), None).unwrap();
        app.eq
            .import("Over", "gras-45", "over-ear", TARGET)
            .unwrap();
        let (sound, row) = (app.hear(), app.row());

        app.eq.show_in_ear(true).unwrap();
        assert_eq!(app.hear(), sound);
        let now = app.row();
        // The over-ear headphone stays picked and named, with the same curve.
        assert_eq!((&now[..9], &*now[15]), (&row[..9], "1"));
        assert!(now[9].parse::<u32>().unwrap() < row[9].parse::<u32>().unwrap());
        let (over, all) = kinds(&app);
        assert_eq!(over, 0);
        assert!(all > 0);
        // Earbuds are listed with the in-ear models.
        let buds = app.eq.search("earpods");
        assert!(buds.lines().any(|l| l.split('\t').nth(2) == Some("earbud")));
        // The target in use stays in sight; another over-ear one does not.
        assert!(names(&app).contains(&"Over".to_owned()));
        assert!(names(&app).contains(&"AutoEq in-ear".to_owned()));
        app.eq.choose(Some(&app.hd650()), None).unwrap();
        assert!(!names(&app).contains(&"Over".to_owned()));
        assert_eq!(names(&app)[0], "");

        let again = App::restart(&folder);
        assert_eq!((&*again.row()[15], kinds(&again).0), ("1", 0));
        again.eq.clear().unwrap();
        assert_eq!(again.row()[15], "1");
        again.eq.show_in_ear(false).unwrap();
        assert!(kinds(&again).0 > 0);
        assert_eq!(App::restart(&folder).row()[15], "0");
    }
}
