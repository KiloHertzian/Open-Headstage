//! The thread that builds rooms, computed studios, custom transient responses, and corrections,
//! and frees the ones the audio thread is done with.

use crate::dsp::{Correction, FILM, Guard, Package, Shared};
use crate::room::{Cinema, Room, computed_package, speaker_angle_for};
use headstage_dsp::{Ear, RoomSpec, ToneSettings, TransientResponse};
use headstage_eq::EqProfile;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

/// Called with the result once a room or transient response is on its way, or refused.
pub type Reply = Box<dyn FnOnce(Result<(), String>) + Send>;

/// One of the two sound paths.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Music,
    Films,
}

pub enum Job {
    /// Enter a room, or for films a film room; `None` is no room.
    Enter(Kind, Option<PathBuf>, Reply),
    /// Correct the headphones so; `None` is no correction.
    Correct(Option<EqProfile>),
    /// Update tone shelves / IEM pinna layer on top of headphone correction.
    SetTone(ToneSettings),
    /// Swap SADIE II human ear profile (`None` = `"Recorded"`).
    SetEar(Option<Ear>),
    /// Enable/update live adjustable computed studio room.
    SetComputed { on: bool, spec: RoomSpec },
    /// Load/toggle/mix custom speaker transient response (`.irs` / `.wav`).
    SetTransient {
        path: Option<PathBuf>,
        on: bool,
        mix: f32,
        reply: Option<Reply>,
    },
    /// The graph now runs at this rate.
    Rate(Kind, u32),
    Stop,
}

/// Name of the chosen room, for display.
pub type Chosen = Arc<Mutex<Option<PathBuf>>>;

/// A room for `N` speakers.
trait Place<const N: usize>: Sized {
    fn load(path: &Path) -> Result<Self, String>;
    fn path(&self) -> &Path;
    fn package_ear(&self, rate: u32, ear: Option<Ear>) -> Result<Package<N>, String>;
}

impl Place<2> for Room {
    fn load(path: &Path) -> Result<Self, String> {
        Self::load(path)
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn package_ear(&self, rate: u32, ear: Option<Ear>) -> Result<Package, String> {
        self.package_with_ear(rate, ear, speaker_angle_for(&self.path))
    }
}

impl Place<FILM> for Cinema {
    fn load(path: &Path) -> Result<Self, String> {
        Self::load(path)
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn package_ear(&self, rate: u32, ear: Option<Ear>) -> Result<Package<FILM>, String> {
        self.package_with_ear(rate, ear)
    }
}

struct TransientState {
    loaded: Option<(PathBuf, TransientResponse)>,
    on: bool,
    mix: f32,
}

impl Default for TransientState {
    fn default() -> Self {
        Self {
            loaded: None,
            on: false,
            mix: 1.0,
        }
    }
}

impl TransientState {
    fn update(&mut self, path: Option<PathBuf>, on: bool, mix: f32) -> Result<(), String> {
        self.mix = if mix.is_finite() { mix.clamp(0.0, 1.0) } else { 1.0 };
        match path {
            None => {
                self.loaded = None;
                self.on = on;
                Ok(())
            }
            Some(p) => {
                let reuse = self.loaded.as_ref().is_some_and(|(old, _)| *old == p);
                if !reuse {
                    let tr = TransientResponse::load(&p)?;
                    self.loaded = Some((p, tr));
                }
                self.on = on;
                Ok(())
            }
        }
    }

    fn package(&self, rate: u32) -> Result<Package<2>, String> {
        if !self.on || self.mix <= 0.0 {
            return Ok(Package::identity());
        }
        let Some((_, tr)) = &self.loaded else {
            return Ok(Package::identity());
        };
        let rate = rate.max(8_000);
        let filters = tr.prepare(rate, self.mix)?;
        Ok(Package {
            filters: Some(Box::new(filters)),
            turn: None,
            rate,
        })
    }
}

/// What the worker keeps for one sound path.
struct Bench<R, const N: usize> {
    shared: Arc<Shared<N>>,
    chosen: Chosen,
    room: Option<R>,
    /// Rate of the newest package, 0 when it fits every rate.
    built_for: u32,
    /// Rate of the newest correction, 0 when it fits every rate.
    corrected_for: u32,
    /// Rate of the newest transient filter, 0 when identity.
    transient_for: u32,
}

/// Runs until [`Job::Stop`] or until every sender is gone.
pub fn run(
    (shared, chosen): (Arc<Shared>, Chosen),
    (films, film_room): (Arc<Shared<FILM>>, Chosen),
    jobs: mpsc::Receiver<Job>,
) {
    let mut music = Bench::<Room, 2>::new(shared, chosen);
    let mut films = Bench::<Cinema, FILM>::new(films, film_room);
    let mut base_eq: Option<EqProfile> = None;
    let mut tone = ToneSettings::default();
    let mut ear: Option<Ear> = None;
    let mut computed: Option<RoomSpec> = None;
    let mut transient = TransientState::default();
    let mut looks = 0;

    let merged_eq = |base: Option<&EqProfile>, tone: &ToneSettings| tone.merge_onto(base);

    loop {
        let job = if looks > 0 {
            looks -= 1;
            match jobs.recv_timeout(Duration::from_millis(100)) {
                Ok(job) => Some(job),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match jobs.recv() {
                Ok(job) => Some(job),
                Err(mpsc::RecvError) => return,
            }
        };
        music.free_old();
        films.free_old();
        let Some(job) = job else { continue };
        looks = 100;
        match job {
            Job::Enter(Kind::Music, path, reply) => {
                let res = music.enter(path, ear, computed.as_ref());
                reply(res);
            }
            Job::Enter(Kind::Films, path, reply) => reply(films.enter(path, ear, None)),
            Job::Correct(profile) => {
                base_eq = profile;
                let eff = merged_eq(base_eq.as_ref(), &tone);
                music.correct(eff.as_ref());
                films.correct(eff.as_ref());
            }
            Job::SetTone(new_tone) => {
                tone = new_tone;
                let eff = merged_eq(base_eq.as_ref(), &tone);
                music.correct(eff.as_ref());
                films.correct(eff.as_ref());
            }
            Job::SetEar(new_ear) => {
                if ear != new_ear {
                    ear = new_ear;
                    music.rebuild(ear, computed.as_ref());
                    films.rebuild(ear, None);
                }
            }
            Job::SetComputed { on, spec } => {
                let next = on.then(|| spec.clamp());
                if computed != next {
                    computed = next;
                    music.rebuild(ear, computed.as_ref());
                }
            }
            Job::SetTransient {
                path,
                on,
                mix,
                reply,
            } => {
                let res = transient.update(path, on, mix).and_then(|()| {
                    music.send_transient(&transient)?;
                    films.send_transient(&transient)?;
                    Ok(())
                });
                if let Some(reply) = reply {
                    reply(res);
                } else if let Err(e) = res {
                    eprintln!("headstage-live: {e}");
                }
            }
            Job::Rate(Kind::Music, rate) => {
                let eff = merged_eq(base_eq.as_ref(), &tone);
                music.follow_rate(rate, eff.as_ref(), ear, computed.as_ref(), &transient);
            }
            Job::Rate(Kind::Films, rate) => {
                let eff = merged_eq(base_eq.as_ref(), &tone);
                films.follow_rate(rate, eff.as_ref(), ear, None, &transient);
            }
            Job::Stop => return,
        }
    }
}

impl<R: Place<N>, const N: usize> Bench<R, N> {
    fn new(shared: Arc<Shared<N>>, chosen: Chosen) -> Self {
        Self {
            shared,
            chosen,
            room: None,
            built_for: 0,
            corrected_for: 0,
            transient_for: 0,
        }
    }

    fn enter(
        &mut self,
        path: Option<PathBuf>,
        ear: Option<Ear>,
        computed: Option<&RoomSpec>,
    ) -> Result<(), String> {
        let rate = self.shared.rate.load(Relaxed);
        let loaded_room = match path {
            None => None,
            Some(path) => Some(R::load(&path)?),
        };
        let package = if N == 2 {
            if let Some(spec) = computed {
                // Computed studio overrides the stereo room while keeping `self.room` remembered.
                let pkg2 = computed_package(spec, ear, rate)?;
                // SAFETY of type: N == 2 here, convert via filter paths or helper
                Self::cast_stereo_package(pkg2)
            } else {
                match &loaded_room {
                    None => Package::identity(),
                    Some(r) => r.package_ear(rate, ear)?,
                }
            }
        } else {
            match &loaded_room {
                None => Package::identity(),
                Some(r) => r.package_ear(rate, ear)?,
            }
        };
        let chosen_path = loaded_room.as_ref().map(|r| r.path().to_owned());
        self.room = loaded_room;
        self.send(package);
        *self.chosen.lock().unwrap_or_else(|e| e.into_inner()) = chosen_path;
        Ok(())
    }

    fn rebuild(&mut self, ear: Option<Ear>, computed: Option<&RoomSpec>) {
        let rate = self.shared.rate.load(Relaxed);
        let built = if N == 2 && computed.is_some() {
            computed_package(computed.unwrap(), ear, rate).map(Self::cast_stereo_package)
        } else {
            match &self.room {
                None => Ok(Package::identity()),
                Some(room) => room.package_ear(rate, ear),
            }
        };
        match built {
            Ok(pkg) => self.send(pkg),
            Err(e) => eprintln!("headstage-live: {e}"),
        }
    }

    fn cast_stereo_package(pkg: Package<2>) -> Package<N> {
        assert_eq!(N, 2);
        // Safe zero-overhead conversion when N == 2 without unsafe: only called on Music bench.
        let ptr = Box::into_raw(Box::new(pkg)) as *mut Package<N>;
        // SAFETY: asserted `N == 2` immediately above, so `Package<2>` and `Package<N>` are identical types.
        unsafe { *Box::from_raw(ptr) }
    }

    fn free_old(&mut self) {
        let shared = &self.shared;
        drop((shared.retired.take(), shared.retired_guard.take()));
        drop(shared.retired_correction.take());
        drop(shared.retired_transient.take());
    }

    fn correct(&mut self, profile: Option<&EqProfile>) {
        self.send_correction(profile, self.shared.rate.load(Relaxed));
    }

    fn send_correction(&mut self, profile: Option<&EqProfile>, rate: u32) {
        let correction = Correction::new(profile, rate);
        self.corrected_for = correction.rate;
        drop(self.shared.incoming_correction.put(Box::new(correction)));
    }

    fn send_transient(&mut self, transient: &TransientState) -> Result<(), String> {
        let rate = self.shared.rate.load(Relaxed);
        let pkg = transient.package(rate)?;
        self.transient_for = pkg.rate;
        drop(self.shared.incoming_transient.put(Box::new(pkg)));
        Ok(())
    }

    fn follow_rate(
        &mut self,
        rate: u32,
        profile: Option<&EqProfile>,
        ear: Option<Ear>,
        computed: Option<&RoomSpec>,
        transient: &TransientState,
    ) {
        drop(self.shared.incoming_guard.put(Box::new(Guard::new(rate))));
        if self.corrected_for != 0 && self.corrected_for != rate {
            self.send_correction(profile, rate);
        }
        if self.transient_for != 0 && self.transient_for != rate {
            if let Ok(pkg) = transient.package(rate) {
                self.transient_for = pkg.rate;
                drop(self.shared.incoming_transient.put(Box::new(pkg)));
            }
        }
        if self.built_for == 0 || self.built_for == rate {
            return;
        }
        self.rebuild_at(rate, ear, computed);
    }

    fn rebuild_at(&mut self, rate: u32, ear: Option<Ear>, computed: Option<&RoomSpec>) {
        let built = if N == 2 && computed.is_some() {
            computed_package(computed.unwrap(), ear, rate).map(Self::cast_stereo_package)
        } else {
            let Some(room) = &self.room else { return };
            room.package_ear(rate, ear)
        };
        match built {
            Ok(package) => self.send(package),
            Err(e) => eprintln!("headstage-live: {e}"),
        }
    }

    fn send(&mut self, package: Package<N>) {
        self.built_for = package.rate;
        drop(self.shared.incoming.put(Box::new(package)));
    }
}

/// The folder presets are kept in by default.
pub fn default_rooms_dir() -> PathBuf {
    data_dir().join("rooms/presets")
}

/// The folder custom transient `.irs` / `.wav` files are kept in locally.
pub fn default_transients_dir() -> PathBuf {
    headstage_dsp::transients_folder().unwrap_or_else(|| data_dir().join("transients"))
}

/// The folder for the program's files across Linux, macOS, and Windows.
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(dirs::data_dir)
        .or_else(|| std::env::home_dir().map(|h| h.join(".local/share")))
        .unwrap_or_default();
    base.join("open-headstage")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::room::tests::{TempDir, write, write_film};

    #[test]
    fn a_bad_room_leaves_the_current_one() {
        let dir = TempDir::new("worker");
        let good = dir.0.join("good.wav");
        write(&good, 44_100, [&[0.5; 9]; 4]);
        let shared = Arc::new(Shared::new(48_000, 1024));
        let chosen = Chosen::default();
        let mut w = Bench::<Room, 2>::new(shared.clone(), chosen.clone());
        let no_tr = TransientState::default();
        w.enter(Some(good.clone()), None, None).unwrap();
        assert_eq!(shared.incoming.take().unwrap().rate, 48_000);
        assert!(w.enter(Some(dir.0.join("none.wav")), None, None).is_err());
        assert!(shared.incoming.is_empty());
        assert_eq!(*chosen.lock().unwrap(), Some(good));

        w.follow_rate(48_000, None, None, None, &no_tr);
        assert!(shared.incoming.is_empty());
        w.follow_rate(96_000, None, None, None, &no_tr);
        assert_eq!(shared.incoming.take().unwrap().rate, 96_000);

        w.enter(None, None, None).unwrap();
        assert_eq!(shared.incoming.take().unwrap().rate, 0);
        assert_eq!(*chosen.lock().unwrap(), None);
        w.follow_rate(44_100, None, None, None, &no_tr);
        assert!(shared.incoming.is_empty());

        assert!(shared.incoming_correction.is_empty());
        let flat = EqProfile::default();
        let flat = Some(&flat);
        w.correct(flat);
        let sent = || shared.incoming_correction.take().map(|c| c.rate);
        assert_eq!(sent(), Some(48_000));
        w.follow_rate(48_000, flat, None, None, &no_tr);
        assert_eq!(sent(), None);
        w.follow_rate(96_000, flat, None, None, &no_tr);
        assert_eq!(sent(), Some(96_000));
        w.correct(None);
        assert_eq!(sent(), Some(0));
        w.follow_rate(44_100, None, None, None, &no_tr);
        assert_eq!(sent(), None);
    }

    #[test]
    fn music_and_films_have_a_room_each() {
        let dir = TempDir::new("two");
        let (music, film) = (dir.0.join("music.wav"), dir.0.join("film.wav"));
        write(&music, 48_000, [&[0.5; 9]; 4]);
        write_film(&film, 48_000, &[[0.05; 14]; 9]);
        let shared = Arc::new(Shared::new(48_000, 1024));
        let films = Arc::new(shared.films());
        let (chosen, film_room) = (Chosen::default(), Chosen::default());
        let (jobs, inbox) = mpsc::channel();
        let (answers, answer) = mpsc::channel();
        let enter = |kind, path: Option<&PathBuf>| {
            let answers = answers.clone();
            let reply = Box::new(move |r| answers.send(r).unwrap());
            jobs.send(Job::Enter(kind, path.cloned(), reply)).unwrap();
        };
        enter(Kind::Films, Some(&film));
        enter(Kind::Music, Some(&music));
        enter(Kind::Films, Some(&music));
        enter(Kind::Music, Some(&film));
        jobs.send(Job::Correct(Some(EqProfile::default()))).unwrap();
        jobs.send(Job::Rate(Kind::Films, 96_000)).unwrap();
        jobs.send(Job::Stop).unwrap();
        run(
            (shared.clone(), chosen.clone()),
            (films.clone(), film_room.clone()),
            inbox,
        );
        let answers: Vec<bool> = answer.try_iter().map(|r| r.is_ok()).collect();
        assert_eq!(answers, [true, true, false, false]);
        assert_eq!(*chosen.lock().unwrap(), Some(music));
        assert_eq!(*film_room.lock().unwrap(), Some(film));
        assert_eq!(shared.incoming.take().unwrap().rate, 48_000);
        assert_eq!(films.incoming.take().unwrap().rate, 96_000);
        assert_eq!(shared.incoming_correction.take().unwrap().rate, 48_000);
        assert_eq!(films.incoming_correction.take().unwrap().rate, 96_000);
        assert!(shared.incoming_guard.is_empty() && !films.incoming_guard.is_empty());
    }
}
