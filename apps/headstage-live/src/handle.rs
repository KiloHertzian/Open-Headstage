//! What the window and the command line use to steer the program.

use crate::desk::Sound;
use crate::dsp::{FILM, Shared};
use crate::engine::{self, Command, Event, Setup, View};
use crate::rules::{Rules, Switch};
use crate::settings::ChainSettings;
use crate::worker::{self, Chosen, Job, Kind, Reply};
use headstage_dsp::{Ear, RoomSpec, ToneSettings};
use headstage_head::{HeadSettings, Tracking, UdpTracker};
#[cfg(target_os = "linux")]
use pipewire::channel::Sender as CmdSender;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
#[cfg(not(target_os = "linux"))]
use std::sync::mpsc::Sender as CmdSender;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Volume range in dB.
pub const VOLUME_DB: std::ops::RangeInclusive<f64> = -60.0..=0.0;

#[derive(Clone)]
pub struct Handle {
    pub shared: Arc<Shared>,
    pub films: Arc<Shared<FILM>>,
    pub chosen: Chosen,
    pub film_room: Chosen,
    pub switch: Arc<Switch>,
    volume_db: Arc<Mutex<f64>>,
    view: Arc<Mutex<View>>,
    jobs: mpsc::Sender<Job>,
    commands: CmdSender<Command>,
    tracker: Arc<Mutex<Option<Tracking>>>,
    tracker_stop: Arc<AtomicBool>,
}

/// The threads behind a [`Handle`].
pub struct Threads {
    engine: JoinHandle<()>,
    worker: JoinHandle<()>,
    watch: JoinHandle<()>,
    head_pump: JoinHandle<()>,
}

/// What the program starts with. The first sound is already so.
#[derive(Debug, PartialEq)]
pub struct Start {
    pub output: Option<String>,
    pub input: Option<String>,
    pub room: Option<PathBuf>,
    pub film_room: Option<PathBuf>,
    /// The person turned the room off.
    pub bypass: bool,
    pub rules: Rules,
    pub volume_db: f64,
    /// The headphone correction is heard, if there is one.
    pub corrected: bool,
    pub chain: ChainSettings,
}

/// Starts the program's threads.
pub fn start(
    start: Start,
    first: Option<mpsc::Receiver<()>>,
) -> std::io::Result<(Handle, Threads, mpsc::Receiver<Event>)> {
    let volume_db = start.volume_db.clamp(*VOLUME_DB.start(), *VOLUME_DB.end());
    let shared = Arc::new(Shared::new(48_000, 1024));
    shared.set_volume_db(volume_db);
    shared.corrected.store(start.corrected, Relaxed);
    let switch = Arc::new(Switch::new(shared.clone(), start.rules, start.bypass));
    let films = Arc::new(shared.films());
    let (chosen, film_room) = (Chosen::default(), Chosen::default());
    let view = Arc::new(Mutex::new(View::default()));
    let (jobs, inbox) = mpsc::channel();
    #[cfg(target_os = "linux")]
    let (commands, command_inbox) = pipewire::channel::channel();
    #[cfg(not(target_os = "linux"))]
    let (commands, command_inbox) = mpsc::channel();
    let (events, event_inbox) = mpsc::channel();

    // Seed initial chain DSP stages onto worker queue before engine begins.
    if let Some(ear_id) = &start.chain.ear {
        if let Some(ear) = Ear::from_id(ear_id) {
            let _ = jobs.send(Job::SetEar(Some(ear)));
        }
    }
    if start.chain.computed_on {
        let _ = jobs.send(Job::SetComputed {
            on: true,
            spec: start.chain.room_spec(),
        });
    }
    let tone = start.chain.tone();
    if !tone.is_neutral() {
        let _ = jobs.send(Job::SetTone(tone));
    }
    if let Some(tr_name) = &start.chain.transient {
        let tr_path = worker::default_transients_dir().join(tr_name);
        let _ = jobs.send(Job::SetTransient {
            path: Some(tr_path),
            on: start.chain.transient_on,
            mix: start.chain.transient_mix,
            reply: None,
        });
    }

    let worker = std::thread::Builder::new().name("rooms".into()).spawn({
        let music = (shared.clone(), chosen.clone());
        let films = (films.clone(), film_room.clone());
        move || worker::run(music, films, inbox)
    })?;
    let watch = std::thread::Builder::new().name("rules".into()).spawn({
        let switch = switch.clone();
        move || switch.watch()
    })?;

    let tracker: Arc<Mutex<Option<Tracking>>> = Arc::new(Mutex::new(None));
    let tracker_stop = Arc::new(AtomicBool::new(false));
    let head_pump = std::thread::Builder::new()
        .name("head-pump".into())
        .spawn({
            let tracker = tracker.clone();
            let stop = tracker_stop.clone();
            let shared = shared.clone();
            move || {
                while !stop.load(Relaxed) {
                    let angle = tracker
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .as_ref()
                        .map_or(0.0, |t| t.turn_handle().get());
                    shared.set_head_turn_deg(angle);
                    std::thread::sleep(Duration::from_millis(8));
                }
            }
        })?;

    let setup = Setup {
        output: start.output,
        input: start.input.or(start.chain.input),
        room: start.room,
        film_room: start.film_room,
        first,
        shared: shared.clone(),
        films: films.clone(),
        view: view.clone(),
        switch: switch.clone(),
        jobs: jobs.clone(),
    };
    let engine = std::thread::Builder::new()
        .name("audio-engine".into())
        .spawn(move || {
            let result = engine::run(setup, command_inbox, &events);
            let _ = events.send(Event::Closed(result.err()));
        })?;
    let handle = Handle {
        shared,
        films,
        chosen,
        film_room,
        switch,
        volume_db: Arc::new(Mutex::new(volume_db)),
        view,
        jobs,
        commands,
        tracker,
        tracker_stop,
    };
    if start.chain.head_tracking {
        let _ = handle.set_head_tracking(true);
    }
    let threads = Threads {
        engine,
        worker,
        watch,
        head_pump,
    };
    Ok((handle, threads, event_inbox))
}

impl Threads {
    /// Waits until the nodes are gone and every thread has ended.
    pub fn finish(self, handle: &Handle) {
        handle.quit();
        let _ = self.engine.join();
        let _ = handle.jobs.send(Job::Stop);
        let _ = self.worker.join();
        handle.switch.stop();
        let _ = self.watch.join();
        handle.tracker_stop.store(true, Relaxed);
        *handle.tracker.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let _ = self.head_pump.join();
    }
}

impl Handle {
    /// Changes the room for music or for films; `None` is no room.
    pub fn set_room(
        &self,
        kind: Kind,
        path: Option<PathBuf>,
    ) -> mpsc::Receiver<Result<(), String>> {
        let (reply, answer) = mpsc::channel();
        self.enter(
            kind,
            path,
            Box::new(move |r| {
                let _ = reply.send(r);
            }),
        );
        answer
    }

    pub fn enter(&self, kind: Kind, path: Option<PathBuf>, reply: Reply) {
        let _ = self.jobs.send(Job::Enter(kind, path, reply));
    }

    pub fn set_transient(&self, path: Option<PathBuf>, on: bool, mix: f32, reply: Option<Reply>) {
        let _ = self.jobs.send(Job::SetTransient {
            path,
            on,
            mix,
            reply,
        });
    }

    pub fn set_ear(&self, ear: Option<Ear>) {
        let _ = self.jobs.send(Job::SetEar(ear));
    }

    pub fn set_computed(&self, on: bool, spec: RoomSpec) {
        let _ = self.jobs.send(Job::SetComputed { on, spec });
    }

    pub fn set_tone(&self, tone: ToneSettings) {
        let _ = self.jobs.send(Job::SetTone(tone));
    }

    pub fn set_head_tracking(&self, on: bool) -> Result<(), String> {
        let mut slot = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
        if !on {
            *slot = None;
            self.shared.head_tracking_on.store(false, Relaxed);
            self.shared.set_head_turn_deg(0.0);
            return Ok(());
        }
        if slot.is_some() {
            self.shared.head_tracking_on.store(true, Relaxed);
            return Ok(());
        }
        let open_udp = || {
            UdpTracker::bind(("0.0.0.0", headstage_head::OPENTRACK_PORT))
                .or_else(|_| UdpTracker::new())
        };
        #[cfg(target_os = "linux")]
        {
            struct DualSource {
                midi: headstage_head::MidiTracker,
                udp: Option<UdpTracker>,
            }
            impl headstage_head::Source for DualSource {
                fn read(&mut self, wait: Duration, each: &mut dyn FnMut(headstage_head::Reading)) {
                    let half = (wait / 2).max(Duration::from_millis(1));
                    self.midi.read(half, each);
                    if let Some(udp) = &mut self.udp {
                        udp.read(half, each);
                    }
                }
            }
            let src = DualSource {
                midi: headstage_head::MidiTracker::new(),
                udp: open_udp().ok(),
            };
            let tr = Tracking::start(src, HeadSettings::default())
                .map_err(|e| format!("cannot start head tracker: {e}"))?;
            self.shared.head_tracking_on.store(true, Relaxed);
            *slot = Some(tr);
            return Ok(());
        }
        #[cfg(not(target_os = "linux"))]
        {
            let udp = open_udp()
                .map_err(|e| format!("cannot bind OpenTrack UDP :4242: {e}"))?;
            let tr = Tracking::start(udp, HeadSettings::default())
                .map_err(|e| format!("cannot start head tracker thread: {e}"))?;
            self.shared.head_tracking_on.store(true, Relaxed);
            *slot = Some(tr);
            Ok(())
        }
    }

    pub fn recenter_head(&self) {
        if let Some(t) = self.tracker.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            t.set_centre();
        }
    }

    pub fn head_status(&self) -> (bool, bool, f32) {
        let slot = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
        match slot.as_ref() {
            None => (false, false, 0.0),
            Some(t) => (true, t.is_live(), t.pose().turn),
        }
    }

    /// The highest samples at each ear since the last call, of music and of films.
    pub fn take_peaks(&self) -> [f32; 2] {
        let (music, films) = (self.shared.take_peaks(), self.films.take_peaks());
        std::array::from_fn(|ear| music[ear].max(films[ear]))
    }

    pub fn set_bypass(&self, on: bool) {
        self.switch.by_hand(!on);
    }

    pub fn set_volume_db(&self, db: f64) -> Result<(), String> {
        if !VOLUME_DB.contains(&db) {
            return Err("the volume goes from -60 to 0 dB".into());
        }
        *self.volume_db.lock().unwrap_or_else(|e| e.into_inner()) = db;
        self.shared.set_volume_db(db);
        Ok(())
    }

    pub fn volume_db(&self) -> f64 {
        *self.volume_db.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `None` follows the system's default output.
    pub fn set_output(&self, name: Option<String>) {
        let _ = self.commands.send(Command::Output(name));
    }

    /// `None` auto-selects loopback / virtual cable.
    pub fn set_input(&self, name: Option<String>) {
        let _ = self.commands.send(Command::Input(name));
    }

    pub fn sound(&self) -> Sound {
        Sound {
            shared: self.shared.clone(),
            jobs: self.jobs.clone(),
        }
    }

    pub fn view(&self) -> View {
        self.view.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Fades out and takes the nodes away.
    pub fn quit(&self) {
        self.shared.closing.store(true, Relaxed);
        let start = Instant::now();
        while !(self.shared.at_rest() && self.films.at_rest())
            && start.elapsed() < Duration::from_millis(600)
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = self.commands.send(Command::Quit);
    }
}
