//! What the window shows, gathered on a thread of its own: the window itself never waits for a
//! disk, and it is drawn again only when something it shows has changed.

use crate::cpu::{Load, Meter};
use crate::dsp::FILM;
use crate::engine::{self, Output, Playing};
use crate::handle::Handle;
use crate::players;
use crate::rules::{Reason, Rules, Switch};
use crate::settings::Keeper;
use crate::worker::Kind;
use headstage_rooms::RoomFile;
use headstage_ui::{App, Films, Model, Player, PlayerHelp, Response, Room, RoomState};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};

/// Between two looks while sound plays, while none does, and while the user is elsewhere.
const PLAYING: Duration = Duration::from_millis(200);
/// Between two looks at the meters of the film page while it is open and a film plays.
const FILM_METERS: Duration = Duration::from_millis(33);
const QUIET: Duration = Duration::from_millis(250);
const AWAY: Duration = Duration::from_millis(1000);
/// Between two looks into the folder of the rooms.
const FOLDER: Duration = Duration::from_secs(2);
/// A window drawn this recently draws itself again if it has to, because its meters move.
const RECENT: u64 = 230;
/// The same while the user is elsewhere, when the meters move only once a second.
const RECENT_AWAY: u64 = 1030;
/// A smaller change of the processor's load, in percent of a core, is not worth a new picture.
const LOAD_STEP: f64 = 0.5;
/// Drawing changes the load. If nothing but the load has changed, wait this many milliseconds
/// after the last picture, until the load no longer contains it. Otherwise it never rests.
const LOAD_AFTER: u64 = 3000;
/// A room that takes longer than this to load is worth a word.
const BUSY_AFTER: Duration = Duration::from_millis(200);

/// Read from the engine and the disk.
#[derive(Clone, Default, PartialEq)]
pub struct Facts {
    pub rooms: Arc<[Room]>,
    /// The file of each room.
    pub files: Arc<[PathBuf]>,
    /// The room that plays.
    chosen: Option<PathBuf>,
    response: Option<Arc<Response>>,
    /// The same three for the film rooms.
    film_rooms: Arc<[Room]>,
    pub film_files: Arc<[PathBuf]>,
    film_chosen: Option<PathBuf>,
    /// The program that plays into the film output.
    playing: Option<Playing>,
    rules: Option<(Rules, Reason)>,
    /// The headphone correction rests. The page shows it, so the window must be drawn again.
    elsewhere: bool,
    /// Node name of each output, and what people call it.
    pub outputs: Arc<[String]>,
    titles: Arc<[String]>,
    pub inputs: Arc<[String]>,
    pub picked_input: Option<String>,
    pub transients: Arc<[String]>,
    picked: Option<String>,
    plays_to: Option<String>,
    feedback: bool,
    buffer_ms: f32,
    late: u64,
    limited: u64,
    load: Option<Load>,
}

impl Facts {
    /// Whether the load differs enough to be worth a new picture.
    fn other_load(&self, new: &Self) -> bool {
        let near = |a: f64, b: f64| (a - b).abs() < LOAD_STEP;
        match (self.load, new.load) {
            (Some(a), Some(b)) => !near(a.sound, b.sound) || !near(a.rest, b.rest),
            (a, b) => a != b,
        }
    }

    /// Whether anything apart from the load differs.
    fn outdated_by(&self, new: &Self) -> bool {
        let new = Self {
            load: self.load,
            ..new.clone()
        };
        *self != new
    }

    /// The output in this row of the window.
    pub fn output(&self, index: usize) -> Option<Output> {
        Some(Output {
            name: self.outputs.get(index)?.clone(),
            description: self.titles.get(index)?.clone(),
        })
    }

    fn outputs(&mut self, view: &engine::View) {
        let title = |name: &String| {
            let known = view.outputs.iter().find(|o| o.name == *name);
            known.map_or(name, |o| &o.description).clone()
        };
        self.outputs = view.outputs.iter().map(|o| o.name.clone()).collect();
        self.titles = view.outputs.iter().map(|o| o.description.clone()).collect();
        self.inputs = view.inputs.iter().map(|o| o.name.clone()).collect();
        self.picked_input = view.picked_input.clone();
        self.plays_to = view.current.as_ref().map(title);
        self.picked = view.picked.clone();
        self.feedback = view.feedback;
        self.playing = view.playing.clone();
    }

    /// The film room in this row of the window: its file, and the file name to remember.
    pub fn film_room(&self, index: usize) -> Option<(PathBuf, String)> {
        let file = self.film_files.get(index)?;
        Some((file.clone(), file.file_name()?.to_str()?.to_owned()))
    }
}

/// The room that the user wants, and what became of it.
#[derive(Default)]
struct Wish {
    room: Option<PathBuf>,
    /// The last one that was not refused. This is what the settings remember.
    kept: Option<PathBuf>,
    /// Rooms asked for so far, how many of them the engine has answered, and how many of the
    /// answers are in the facts.
    asked: u64,
    answered: u64,
    shown: u64,
    since: Option<Instant>,
}

impl Wish {
    /// The engine starts with this room and answers when it is there.
    fn first(room: Option<PathBuf>) -> Self {
        Self {
            kept: room.clone(),
            room,
            asked: 1,
            ..Self::default()
        }
    }
}

#[derive(Default)]
struct State {
    facts: Facts,
    wish: Wish,
    film_wish: Wish,
    /// The last thing that went wrong with the sound, and with the film room.
    problem: Option<String>,
    film_problem: Option<String>,
    /// About the settings file.
    remark: Option<String>,
    ready: bool,
    dead: bool,
}

pub struct Board {
    state: Mutex<State>,
    peaks: [AtomicU32; 2],
    /// The same for each speaker of a film and its bass channel.
    heard: [AtomicU32; FILM + 1],
    /// The window shows the page of the films.
    films_open: AtomicBool,
    help: Arc<[PlayerHelp]>,
    /// When the window was last drawn, in milliseconds after the start.
    drawn: AtomicU64,
    start: Instant,
    pub hidden: AtomicBool,
    /// There is no window, so nothing has to be looked at until [`Board::wake`].
    pub closed: AtomicBool,
    /// The window is hidden or another one has the keyboard.
    pub away: AtomicBool,
    wake: mpsc::Sender<()>,
    dir: PathBuf,
    film_dir: PathBuf,
    pub transients_dir: PathBuf,
}

impl Board {
    /// `room` and `film_room` are those the engine starts with. Hand the receiver to
    /// [`Watcher::new`].
    pub fn new(
        dir: PathBuf,
        room: Option<PathBuf>,
        film_room: Option<PathBuf>,
        remark: Option<String>,
    ) -> (Arc<Self>, mpsc::Receiver<()>) {
        let (wake, woken) = mpsc::channel();
        let state = State {
            wish: Wish::first(room),
            film_wish: film_room.map_or_else(Wish::default, |room| Wish::first(Some(room))),
            remark,
            ..State::default()
        };
        let board = Self {
            state: Mutex::new(state),
            peaks: [const { AtomicU32::new(0) }; 2],
            heard: [const { AtomicU32::new(0) }; FILM + 1],
            films_open: AtomicBool::new(false),
            help: players::help(),
            drawn: AtomicU64::new(0),
            start: Instant::now(),
            hidden: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            away: AtomicBool::new(false),
            wake,
            dir,
            film_dir: headstage_rooms::film_folder().unwrap_or_default(),
            transients_dir: crate::worker::default_transients_dir(),
        };
        (Arc::new(board), woken)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Makes the watcher look now.
    pub fn wake(&self) {
        let _ = self.wake.send(());
    }

    /// The sound runs. `problem` is why it does so without the room.
    pub fn ready(&self, problem: Option<String>) {
        let mut state = self.state();
        state.ready = true;
        state.problem =
            problem.map(|e| sentence(&format!("The sound passes through without a room: {e}")));
        state.wish.answered = state.wish.answered.max(1);
        drop(state);
        self.wake();
    }

    /// The film room of the start is in place, or was refused.
    pub fn film_ready(&self, result: Result<(), String>) {
        let mut state = self.state();
        let State {
            film_wish: wish,
            film_problem: problem,
            ..
        } = &mut *state;
        wish.answered = wish.answered.max(1);
        if let Err(e) = result {
            wish.kept = None;
            if wish.asked == 1 {
                wish.room = None;
                *problem = Some(sentence(&format!("Films are heard as a stereo mix: {e}")));
            }
        }
        drop(state);
        self.wake();
    }

    /// Whether the window shows the page of the films. Only then their meters are followed.
    pub fn show_films(&self, open: bool) {
        if self.films_open.swap(open, Relaxed) != open && open {
            self.wake();
        }
    }

    /// Notes the levels of a film. Returns whether they have changed.
    fn hear(&self, levels: [f32; FILM + 1]) -> bool {
        note(&self.heard, &levels)
    }

    /// The sound has stopped for good.
    pub fn dead(&self, reason: String) {
        let mut state = self.state();
        state.dead = true;
        state.problem = Some(sentence(&reason));
    }

    pub fn is_dead(&self) -> bool {
        self.state().dead
    }

    /// The user wants another room. Returns the number to give back to [`Board::answer`].
    pub fn ask(&self, kind: Kind, room: Option<PathBuf>) -> u64 {
        let mut state = self.state();
        let wish = match kind {
            Kind::Music => &mut state.wish,
            Kind::Films => &mut state.film_wish,
        };
        wish.room = room;
        wish.asked += 1;
        wish.since = Some(Instant::now());
        wish.asked
    }

    /// The engine has answered. Returns the room to remember if there is a new one.
    pub fn answer(
        &self,
        kind: Kind,
        number: u64,
        room: Option<PathBuf>,
        result: Result<(), String>,
    ) -> Option<Option<PathBuf>> {
        let mut state = self.state();
        let state_now = &mut *state;
        let (wish, problem) = match kind {
            Kind::Music => (&mut state_now.wish, &mut state_now.problem),
            Kind::Films => (&mut state_now.film_wish, &mut state_now.film_problem),
        };
        wish.answered = wish.answered.max(number);
        let news = result.is_ok().then(|| room.clone());
        if result.is_ok() {
            wish.kept = room;
        }
        if number == wish.asked {
            // A refused room leaves the one before it.
            wish.room = wish.kept.clone();
            *problem = result.err().map(|e| sentence(&e));
        }
        drop(state);
        self.wake();
        news
    }

    /// Reports a transient import or load error on the notice strip.
    pub fn set_problem(&self, msg: Option<String>) {
        self.state().problem = msg.map(|e| sentence(&e));
        self.wake();
    }

    /// The rooms and outputs that the last model showed.
    pub fn facts(&self) -> Facts {
        self.state().facts.clone()
    }

    /// Why the sound has stopped, or anything else the window would tell.
    pub fn notice(&self) -> String {
        self.model().notice.unwrap_or_default()
    }

    /// Adds the rules to what [`Board::model`] gives. They are read now, because a click must
    /// show at once.
    pub fn add_rules(&self, app: &mut App, switch: &Switch) {
        let rules = switch.rules();
        app.room = match switch.reason() {
            Reason::On => RoomState::On,
            Reason::Headphones => RoomState::NoHeadphones,
            Reason::Steam => RoomState::Steam,
            Reason::Manual => RoomState::ByHand,
        };
        app.off_for_steam = rules.off_for_steam;
        if let Some(headphones) = rules.only_with {
            let outputs = self.state().facts.outputs.clone();
            app.only_with_index = outputs.iter().position(|name| *name == headphones.name);
            app.only_with = Some(headphones.description);
        }
    }

    /// Everything the window shows, apart from the settings: view, look, bypass, volume and rules.
    pub fn model(&self) -> Model {
        self.drawn.store(self.now(), Relaxed);
        let state = self.state();
        let State { facts, wish, .. } = &*state;
        let waiting = wish.shown != wish.asked && !state.dead;
        let room = if waiting { &wish.room } else { &facts.chosen };
        let room = room.as_ref();
        let index = |file: &PathBuf| facts.files.iter().position(|f| f == file);
        let muted = "Muted: this output plays back into Open Headstage. Choose another.";
        let notices: Vec<&str> = [
            facts.feedback.then_some(muted),
            state.problem.as_deref(),
            state.film_problem.as_deref(),
            state.remark.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect();
        let late = |at: Instant| at.elapsed() > BUSY_AFTER;
        Model {
            rooms: facts.rooms.clone(),
            room: room.and_then(index),
            room_missing: !waiting && room.is_none() && wish.room.is_some(),
            response: facts.response.clone(),
            busy: waiting && wish.since.is_some_and(late),
            notice: (!notices.is_empty()).then(|| notices.join("\n")),
            peaks: [0, 1].map(|ear| f32::from_bits(self.peaks[ear].load(Relaxed))),
            app: Some(App {
                running: !state.dead,
                outputs: facts.titles.clone(),
                output: facts
                    .picked
                    .as_ref()
                    .and_then(|name| facts.outputs.iter().position(|o| o == name)),
                follows_system: facts.picked.is_none(),
                plays_to: facts.plays_to.clone(),
                load: facts.load.map(|l| [l.sound as f32, l.rest as f32]),
                buffer_ms: facts.buffer_ms,
                late_blocks: facts.late,
                limited: facts.limited,
                no_rooms: format!("No room files in {}", self.dir.display()),
                films: Some(self.films(&state)),
                ..App::default()
            }),
            ..Model::default()
        }
    }

    /// The page of the films.
    fn films(&self, state: &State) -> Films {
        let State {
            facts,
            film_wish: wish,
            ..
        } = state;
        let waiting = wish.shown != wish.asked && !state.dead;
        let room = if waiting {
            &wish.room
        } else {
            &facts.film_chosen
        };
        let mut files = facts.film_files.iter();
        let room = files.position(|file| Some(file) == room.as_ref());
        let mut films = Films {
            rooms: facts.film_rooms.clone(),
            room,
            folder: self.film_dir.display().to_string(),
            playing: facts.playing.as_ref().map(|p| Player {
                name: p.name.clone(),
                channels: p.channels,
            }),
            help: self.help.clone(),
            ..Films::default()
        };
        // Of the seven speakers, a room file tells only where the two in front stand.
        let front = room.and_then(|i| facts.film_rooms[i].speaker_angle_deg);
        if let Some(angle) = front {
            films.angles_deg[0] = -angle.abs();
            films.angles_deg[1] = angle.abs();
        }
        for (level, heard) in films.levels.iter_mut().zip(&self.heard) {
            *level = f32::from_bits(heard.load(Relaxed));
        }
        films.bass = f32::from_bits(self.heard[FILM].load(Relaxed));
        films
    }

    fn now(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }
}

/// Keeps the peaks for the next picture. Returns whether they differ from the last ones.
fn note(old: &[AtomicU32], new: &[f32]) -> bool {
    let mut changed = false;
    for (old, new) in old.iter().zip(new) {
        changed |= old.swap(new.to_bits(), Relaxed) != new.to_bits();
    }
    changed
}

/// The program's messages are written to follow its name. Here they stand alone.
fn sentence(message: &str) -> String {
    let mut chars = message.chars();
    let first = chars.next().map(char::to_uppercase);
    let end = if message.ends_with('.') { "" } else { "." };
    first.into_iter().flatten().chain(chars).collect::<String>() + end
}

/// Fills the board.
pub struct Watcher {
    board: Arc<Board>,
    handle: Handle,
    keeper: Arc<Keeper>,
    cpu: Meter,
    /// When the folder was last read.
    listed: Option<Instant>,
    found: Vec<(PathBuf, RoomFile)>,
    found_films: Vec<(PathBuf, RoomFile)>,
    /// The room whose response is in the facts.
    loaded: Option<PathBuf>,
    pace: Pace,
}

/// Decides when the window has to be drawn again.
#[derive(Default)]
struct Pace {
    /// What the window last showed, or was asked to show.
    seen: Facts,
    /// Something changed that the window has not been asked to show yet.
    owed: bool,
}

impl Pace {
    /// `peaks` are the loudest samples since the last call. Returns whether to draw now.
    fn due(&mut self, board: &Board, peaks: [f32; 2]) -> bool {
        self.owed |= note(&board.peaks, &peaks);
        let since = board.now().saturating_sub(board.drawn.load(Relaxed));
        let state = board.state();
        let load = since > LOAD_AFTER && self.seen.other_load(&state.facts);
        if load || self.seen.outdated_by(&state.facts) {
            self.seen = state.facts.clone();
            self.owed = true;
        }
        let recent = if board.away.load(Relaxed) {
            RECENT_AWAY
        } else {
            RECENT
        };
        let due = self.owed && since >= recent;
        self.owed &= !due;
        due
    }
}

impl Watcher {
    /// Looks once, so that the first picture is complete.
    pub fn new(board: Arc<Board>, handle: Handle, keeper: Arc<Keeper>) -> Self {
        let mut watcher = Self {
            board,
            handle,
            keeper,
            cpu: Meter::default(),
            listed: None,
            found: Vec::new(),
            found_films: Vec::new(),
            loaded: None,
            pace: Pace::default(),
        };
        watcher.look();
        watcher
    }

    /// Runs for as long as the program. `redraw` is called when the window has to be drawn again.
    pub fn run(mut self, woken: &mpsc::Receiver<()>, redraw: impl Fn()) {
        let mut looked = Instant::now();
        loop {
            let away = self.board.away.load(Relaxed) || self.board.is_dead();
            let film = self.handle.films.streaming.load(Relaxed);
            let playing = film || self.handle.shared.streaming.load(Relaxed);
            let films_open = self.board.films_open.load(Relaxed);
            let pause = match (away, playing) {
                (true, _) => AWAY,
                (false, true) if film && films_open => FILM_METERS,
                (false, true) => PLAYING,
                (false, false) => QUIET,
            };
            // Being woken only ends the pause early.
            if self.board.closed.load(Relaxed) && !self.keeper.waits() {
                if woken.recv().is_err() {
                    return;
                }
            } else {
                let woke = woken.recv_timeout(pause).is_ok();
                if pause == FILM_METERS && !woke && looked.elapsed() < PLAYING {
                    // Everything else can wait for the next full look.
                    if self.board.hear(self.handle.films.take_heard()) {
                        redraw();
                    }
                    continue;
                }
            }
            while woken.try_recv().is_ok() {}
            looked = Instant::now();

            self.keeper.note_bypass(self.handle.switch.off_by_hand());
            let corrected = self.handle.shared.corrected.load(Relaxed);
            self.keeper.note_corrected(corrected);
            if let Err(e) = self.keeper.save_when_calm() {
                eprintln!("headstage-live: {e}");
                self.board.state().remark = Some(e);
                redraw();
            }
            if self.board.hidden.load(Relaxed) {
                // Nobody sees it, but the peaks must not pile up.
                self.handle.take_peaks();
                self.handle.films.take_heard();
                continue;
            }
            self.look();
            let peaks = self.handle.take_peaks();
            let moved = self.board.hear(self.handle.films.take_heard());
            self.pace.owed |= moved && films_open;
            if self.pace.due(&self.board, peaks) {
                redraw();
            }
        }
    }

    fn look(&mut self) {
        let (answered, film_answered, mut facts) = {
            let state = self.board.state();
            let answered = (state.wish.answered, state.film_wish.answered);
            (answered.0, answered.1, state.facts.clone())
        };
        let [chosen, film_chosen] = [&self.handle.chosen, &self.handle.film_room]
            .map(|chosen| chosen.lock().unwrap_or_else(|e| e.into_inner()).clone());
        let other = chosen != facts.chosen || film_chosen != facts.film_chosen;
        if self.listed.is_none_or(|at| at.elapsed() > FOLDER) || other {
            self.listed = Some(Instant::now());
            if let Some(found) = list(&self.board.dir, &mut self.found, chosen.as_deref()) {
                (facts.files, facts.rooms) = found;
            }
            let films = &mut self.found_films;
            if let Some(found) = list(&self.board.film_dir, films, film_chosen.as_deref()) {
                (facts.film_files, facts.film_rooms) = found;
            }
            facts.transients = headstage_dsp::list_transients(&self.board.transients_dir).into();
        }
        if chosen != self.loaded {
            facts.response = chosen.as_deref().and_then(response);
            self.loaded.clone_from(&chosen);
        }
        facts.chosen = chosen;
        facts.film_chosen = film_chosen;
        facts.outputs(&self.handle.view());
        let switch = &self.handle.switch;
        facts.rules = Some((switch.rules(), switch.reason()));
        let (shared, films) = (&self.handle.shared, &self.handle.films);
        facts.elsewhere = shared.other_output.load(Relaxed);
        // The one that plays knows best.
        let only_film = films.streaming.load(Relaxed) && !shared.streaming.load(Relaxed);
        let (quantum, rate) = if only_film {
            (&films.quantum, &films.rate)
        } else {
            (&shared.quantum, &shared.rate)
        };
        let rate = rate.load(Relaxed).max(1) as f32;
        facts.buffer_ms = quantum.load(Relaxed) as f32 * 1000.0 / rate;
        let both = |music: &AtomicU64, film: &AtomicU64| music.load(Relaxed) + film.load(Relaxed);
        facts.late = both(&shared.late_blocks, &films.late_blocks)
            + both(&shared.missed_blocks, &films.missed_blocks);
        facts.limited = both(&shared.limited, &films.limited);
        facts.load = self.cpu.load();
        let mut state = self.board.state();
        state.facts = facts;
        state.wish.shown = answered;
        state.film_wish.shown = film_answered;
    }
}

/// The files and the facts of rooms.
type Listed = (Arc<[PathBuf]>, Arc<[Room]>);

/// Looks for the rooms in `dir`. `known` is what the last look found. Returns them if they have
/// changed.
fn list(dir: &Path, known: &mut Vec<(PathBuf, RoomFile)>, chosen: Option<&Path>) -> Option<Listed> {
    let mut found: Vec<(PathBuf, RoomFile)> = headstage_rooms::list(dir)
        .into_iter()
        .map(|room| (dir.join(&room.file), room))
        .collect();
    // It may come from another folder, or its file may have gone since.
    if let Some(path) = chosen.filter(|path| found.iter().all(|(file, _)| file != path)) {
        let kept = known.iter().find(|(file, _)| file == path);
        let room = kept.map(|(_, room)| room.clone());
        if let Some(room) = room.or_else(|| room_at(path)) {
            found.push((path.to_owned(), room));
        }
    }
    if found == *known {
        return None;
    }
    let files = found.iter().map(|(file, _)| file.clone()).collect();
    let rooms = found.iter().map(|(_, room)| room_facts(room)).collect();
    *known = found;
    Some((files, rooms))
}

fn room_at(path: &Path) -> Option<RoomFile> {
    let name = path.file_name()?;
    headstage_rooms::list(path.parent()?)
        .into_iter()
        .find(|room| *name == *room.file)
}

/// The sound of a room as it was measured, for the pictures.
fn response(path: &Path) -> Option<Arc<Response>> {
    let room = headstage_rooms::Room::open(path.parent()?, path.file_name()?.to_str()?).ok()?;
    let irs = room.at_rate(room.sample_rate.into()).ok()?;
    Some(Arc::new(Response {
        sample_rate: room.sample_rate as f32,
        paths: [irs.ll, irs.lr, irs.rl, irs.rr],
    }))
}

fn room_facts(room: &RoomFile) -> Room {
    let info = &room.info;
    Room {
        name: room.name().to_owned(),
        credit: info.credit.clone(),
        width_m: info.width_m,
        depth_m: info.depth_m,
        height_m: info.height_m,
        ear_height_m: info.ear_height_m,
        speaker_angle_deg: info.speaker_angle_deg,
        // Room files do not say it.
        speaker_height_deg: None,
        speaker_distance_m: info.speaker_distance_m,
        rough_size: info.is_approximate("width_m") || info.is_approximate("depth_m"),
        rough_angle: info.is_approximate("speaker_angle_deg"),
        note: info.notes.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::View;
    use crate::room::tests::{TempDir, write};

    fn facts(files: &[&str], chosen: Option<&str>) -> Facts {
        let room = |name: &&str| Room {
            name: (*name).into(),
            ..Room::default()
        };
        Facts {
            rooms: files.iter().map(room).collect(),
            files: files.iter().map(PathBuf::from).collect(),
            chosen: chosen.map(Into::into),
            ..Facts::default()
        }
    }

    /// Does what [`Watcher::look`] does with the wish.
    fn look(board: &Board, new: Facts) {
        let mut state = board.state();
        state.facts = new;
        state.wish.shown = state.wish.answered;
    }

    #[test]
    fn a_click_shows_at_once_and_a_refusal_goes_back() {
        let (board, _woken) = Board::new("rooms".into(), Some("a".into()), None, None);
        look(&board, facts(&["a", "b"], None));
        let m = board.model();
        assert_eq!(m.room, Some(0), "while the engine starts");
        assert!(!m.room_missing && !m.busy);
        board.ready(None);
        assert_eq!(board.model().room, Some(0), "answered, but not looked yet");
        look(&board, facts(&["a", "b"], Some("a")));
        assert_eq!(board.model().room, Some(0));

        let n = board.ask(Kind::Music, Some("b".into()));
        assert_eq!(board.model().room, Some(1));
        let news = board.answer(Kind::Music, n, Some("b".into()), Err("it is broken".into()));
        assert_eq!(news, None, "a refused room is not remembered");
        look(&board, facts(&["a", "b"], Some("a")));
        let m = board.model();
        assert_eq!((m.room, m.room_missing), (Some(0), false));
        assert_eq!(m.notice.as_deref(), Some("It is broken."));

        let n = board.ask(Kind::Music, Some("b".into()));
        let news = board.answer(Kind::Music, n, Some("b".into()), Ok(()));
        assert_eq!(news, Some(Some("b".into())));
        assert_eq!(board.model().room, Some(1), "no flash of the old one");
        look(&board, facts(&["a", "b"], Some("b")));
        let m = board.model();
        assert_eq!((m.room, m.notice), (Some(1), None));
    }

    #[test]
    fn of_several_quick_clicks_the_last_one_counts() {
        let (board, _woken) = Board::new("rooms".into(), None, None, None);
        board.ready(None);
        look(&board, facts(&["a", "b", "c"], None));
        let one = board.ask(Kind::Music, Some("a".into()));
        let two = board.ask(Kind::Music, Some("b".into()));
        let _ = board.answer(
            Kind::Music,
            one,
            Some("a".into()),
            Err("a is broken".into()),
        );
        look(&board, facts(&["a", "b", "c"], None));
        let m = board.model();
        assert_eq!((m.room, m.notice), (Some(1), None), "still on its way");
        assert!(!m.room_missing);
        let _ = board.answer(Kind::Music, two, Some("b".into()), Ok(()));
        look(&board, facts(&["a", "b", "c"], Some("b")));
        assert_eq!(board.model().room, Some(1));
    }

    #[test]
    fn a_missing_room_is_remembered_until_it_is_let_go() {
        let (board, _woken) = Board::new("rooms".into(), Some("gone".into()), None, None);
        board.ready(Some("there is no such file".into()));
        look(&board, facts(&["a"], None));
        let m = board.model();
        assert!(m.room_missing && m.room.is_none());
        let expected = "The sound passes through without a room: there is no such file.";
        assert_eq!(m.notice.as_deref(), Some(expected));
        // A refusal in between changes nothing.
        let n = board.ask(Kind::Music, Some("a".into()));
        let _ = board.answer(Kind::Music, n, Some("a".into()), Err("no".into()));
        look(&board, facts(&["a"], None));
        assert!(board.model().room_missing);
        let n = board.ask(Kind::Music, None);
        assert_eq!(board.answer(Kind::Music, n, None, Ok(())), Some(None));
        look(&board, facts(&["a"], None));
        let m = board.model();
        assert!(!m.room_missing && m.notice.is_none());
    }

    #[test]
    fn a_stopped_engine_shows_its_reason_and_waits_for_nothing() {
        let (board, _woken) = Board::new(
            "rooms".into(),
            Some("a".into()),
            None,
            Some("A remark.".into()),
        );
        board.dead("the sound server stopped".into());
        let m = board.model();
        assert!(!m.app.unwrap().running && !m.busy);
        let expected = "The sound server stopped.\nA remark.";
        assert_eq!(m.notice.as_deref(), Some(expected));
    }

    #[test]
    fn outputs_are_named_and_the_muting_is_explained() {
        let (board, _woken) = Board::new("rooms".into(), None, None, None);
        let output = |name: &str, description: &str| Output {
            name: name.into(),
            description: description.into(),
        };
        let mut view = View {
            outputs: vec![output("n1", "Speakers"), output("n2", "Headphones")],
            current: Some("n2".into()),
            ..View::default()
        };
        let show = |view: &View| {
            let mut facts = Facts::default();
            facts.outputs(view);
            look(&board, facts);
            let m = board.model();
            (m.app.unwrap(), m.notice)
        };
        let (app, notice) = show(&view);
        assert_eq!(*app.outputs, ["Speakers", "Headphones"]);
        assert_eq!(app.plays_to.as_deref(), Some("Headphones"));
        assert!(app.follows_system && app.output.is_none() && notice.is_none());
        view.picked = Some("n1".into());
        view.current = None;
        view.feedback = true;
        let (app, notice) = show(&view);
        assert!(!app.follows_system && app.plays_to.is_none());
        assert_eq!(app.output, Some(0));
        assert!(notice.unwrap().starts_with("Muted:"));
        view.picked = Some("unplugged".into());
        let (app, _) = show(&view);
        assert!(!app.follows_system && app.output.is_none());
    }

    #[test]
    fn the_rules_are_shown_in_the_words_of_the_window() {
        let (board, _woken) = Board::new("rooms".into(), None, None, None);
        let output = |name: &str, description: &str| Output {
            name: name.into(),
            description: description.into(),
        };
        let mut facts = Facts::default();
        facts.outputs(&View {
            outputs: vec![output("n1", "Speakers"), output("n2", "Headphones")],
            ..View::default()
        });
        assert_eq!(facts.output(1), Some(output("n2", "Headphones")));
        assert_eq!(facts.output(2), None);
        look(&board, facts);
        let shared = Arc::new(crate::dsp::Shared::new(48_000, 1024));
        let switch = Switch::new(shared, Rules::default(), false);
        let show = || {
            let mut app = App::default();
            board.add_rules(&mut app, &switch);
            app
        };
        assert_eq!(show(), App::default(), "no rule, and the room is on");
        let only_with = |name, description| Rules {
            only_with: Some(output(name, description)),
            ..Rules::default()
        };
        switch.set_rules(only_with("n2", "Headphones"));
        let app = show();
        assert_eq!(app.room, RoomState::NoHeadphones);
        assert_eq!(app.only_with.as_deref(), Some("Headphones"));
        assert_eq!(app.only_with_index, Some(1));
        switch.set_rules(only_with("n3", "Old headphones"));
        let app = show();
        assert_eq!(app.only_with.as_deref(), Some("Old headphones"));
        assert_eq!(app.only_with_index, None);
        switch.by_hand(false);
        assert_eq!(show().room, RoomState::ByHand);
        switch.by_hand(true);
        assert_eq!(show().room, RoomState::On);
    }

    #[test]
    fn the_film_page_shows_its_own_room_who_plays_and_every_level() {
        let (board, _woken) = Board::new("rooms".into(), None, Some("f/b.wav".into()), None);
        let films = || board.model().app.unwrap().films.unwrap();
        let room = |name: &str, angle| Room {
            name: name.into(),
            speaker_angle_deg: angle,
            ..Room::default()
        };
        let with = |chosen: Option<&str>| Facts {
            film_rooms: Arc::new([room("a", Some(25.0)), room("b", None)]),
            film_files: Arc::new(["f/a.wav".into(), "f/b.wav".into()]),
            film_chosen: chosen.map(Into::into),
            playing: Some(Playing {
                name: "mpv".into(),
                channels: Some(6),
            }),
            ..Facts::default()
        };
        let look = |chosen| {
            let mut state = board.state();
            state.facts = with(chosen);
            state.film_wish.shown = state.film_wish.answered;
        };
        look(None);
        assert_eq!(films().room, Some(1), "while it is loaded");
        board.film_ready(Err("it is broken".into()));
        look(None);
        assert_eq!(films().room, None);
        let notice = board.model().notice;
        let expected = "Films are heard as a stereo mix: it is broken.";
        assert_eq!(notice.as_deref(), Some(expected));

        let (file, name) = board.facts().film_room(0).unwrap();
        assert_eq!((name.as_str(), board.facts().film_room(2)), ("a.wav", None));
        let n = board.ask(Kind::Films, Some(file.clone()));
        assert_eq!(films().room, Some(0));
        let _ = board.answer(Kind::Films, n, Some(file), Ok(()));
        look(Some("f/a.wav"));
        assert!(board.hear([0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8]));
        assert!(!board.hear([0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8]));
        let page = films();
        assert_eq!(board.model().notice, None);
        assert_eq!(page.room, Some(0));
        assert_eq!(page.angles_deg[..3], [-25.0, 25.0, 0.0]);
        let mpv = Player {
            name: "mpv".into(),
            channels: Some(6),
        };
        assert_eq!(page.playing, Some(mpv));
        assert_eq!(page.levels, [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7]);
        assert_eq!(page.bass, 0.8);
        assert!(!page.help.is_empty());
        // The room for music is another matter.
        assert_eq!(board.model().room, None);
    }

    #[test]
    fn small_changes_of_the_load_are_not_drawn() {
        let with = |sound, rest| Facts {
            load: Some(Load { sound, rest }),
            ..Facts::default()
        };
        let old = with(3.0, 0.2);
        assert!(!old.other_load(&with(3.3, 0.6)));
        assert!(old.other_load(&with(3.6, 0.2)));
        assert!(old.other_load(&with(3.0, 0.8)));
        assert!(Facts::default().other_load(&old));
        assert!(!old.outdated_by(&with(9.0, 9.0)));
        let late = Facts {
            late: 1,
            ..old.clone()
        };
        assert!(old.outdated_by(&late));
        assert!(!old.outdated_by(&old.clone()));
    }

    #[test]
    fn the_window_is_drawn_only_for_news_and_none_is_lost() {
        let (board, _woken) = Board::new("rooms".into(), None, None, None);
        let mut pace = Pace::default();
        let long_ago = || std::thread::sleep(Duration::from_millis(RECENT + 20));
        long_ago();
        assert!(!pace.due(&board, [0.0; 2]), "nothing to tell");
        assert!(pace.due(&board, [0.5, 0.0]));
        assert!(!pace.due(&board, [0.5, 0.0]), "told already");
        assert!(pace.due(&board, [0.0; 2]), "the meter goes back to rest");
        assert_eq!(board.model().peaks, [0.0; 2]);
        look(&board, facts(&["a"], None));
        assert!(!pace.due(&board, [0.0; 2]), "it was drawn a moment ago");
        long_ago();
        assert!(pace.due(&board, [0.0; 2]), "but the news still goes out");
        assert!(!pace.due(&board, [0.0; 2]));

        // While the user is elsewhere the window draws itself only once a second.
        board.model();
        board.away.store(true, Relaxed);
        long_ago();
        assert!(!pace.due(&board, [0.5; 2]));
        board.away.store(false, Relaxed);
        assert!(pace.due(&board, [0.5; 2]), "back again, nothing is lost");
    }

    /// Otherwise drawing the load changes the load, and the window never rests.
    #[test]
    fn the_load_is_drawn_only_when_it_no_longer_holds_the_drawing() {
        let (mut board, _woken) = Board::new("rooms".into(), None, None, None);
        let mut pace = Pace::default();
        let new = Facts {
            load: Some(Load {
                sound: 1.0,
                rest: 5.0,
            }),
            ..Facts::default()
        };
        look(&board, new);
        let ago = |ms| Instant::now() - Duration::from_millis(ms);
        Arc::get_mut(&mut board).unwrap().start = ago(LOAD_AFTER - 500);
        assert!(!pace.due(&board, [0.0; 2]));
        Arc::get_mut(&mut board).unwrap().start = ago(LOAD_AFTER + 500);
        assert!(pace.due(&board, [0.0; 2]));
        assert!(!pace.due(&board, [0.0; 2]));
    }

    #[test]
    fn a_room_is_shown_as_it_was_measured() {
        let dir = TempDir::new("board-response");
        let path = dir.0.join("a.wav");
        let p: [&[f32]; 4] = [&[0.5, 0.1], &[0.2, 0.0], &[0.25, 0.0], &[0.4, 0.3]];
        write(&path, 44_100, p);
        let r = response(&path).unwrap();
        assert_eq!(r.sample_rate, 44_100.0);
        assert_eq!(r.paths, p.map(<[f32]>::to_vec));
        assert!(response(&dir.0.join("b.wav")).is_none());
        assert_eq!(room_at(&path).unwrap().name(), "a");
        assert!(room_at(&dir.0.join("b.wav")).is_none());
    }
}
