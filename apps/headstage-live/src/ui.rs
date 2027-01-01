//! The window.

use crate::board::{Board, Watcher};
use crate::desk::{self, Desk};
use crate::door::Door;
use crate::engine::Event;
use crate::handle::{Handle, Threads};
use crate::rules::Rules;
use crate::settings::{Keeper, Settings};
use crate::worker::Kind;
use eframe::egui::{self, Key, Modifiers, ViewportBuilder, ViewportCommand};
use egui_file_dialog::{DialogState, FileDialog};
use headstage_dsp::{EARS_CREDIT, Ear, Head, RoomSpec, SAFETY_AND_WARRANTY_NOTICE, import_transient};
use headstage_eq_store::HttpFetch;
use headstage_ui::{
    Action, Chain, ChainAction, Control, DEFAULT_SIZE, FilmAction, HeadphoneAction, LEAST_SIZE,
    Look, Window,
};
#[cfg(target_os = "linux")]
use std::ffi::OsString;
#[cfg(target_os = "linux")]
use std::os::unix::fs::MetadataExt;
#[cfg(target_os = "linux")]
use std::os::unix::net::UnixStream;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, mpsc};
use std::time::Duration;

const TITLE: &str = "Open Headstage";
/// How long after a picture of a hidden window it is checked that it still is hidden.
const LOOK_AGAIN: Duration = Duration::from_millis(100);
/// Longest wait for a window before a second start is told that it opens.
const SOON: Duration = Duration::from_secs(3);

/// What the window starts with.
pub struct Start {
    /// The folder of the rooms.
    pub dir: PathBuf,
    /// What the program starts with, which is not saved.
    pub room: Option<PathBuf>,
    pub film_room: Option<PathBuf>,
    /// The settings file and what it says.
    pub path: Option<PathBuf>,
    pub saved: Settings,
    /// What the user must know about the settings.
    pub remark: Option<String>,
    /// The remembered output if it is not there now. The sound moves to it when it comes.
    pub absent: Option<String>,
    /// Start without a window, and keep the sound when a window is closed.
    pub background: bool,
    pub door: Option<Door>,
    /// Dropped when the headphone correction of last time is on its way to the sound.
    pub loaded: mpsc::Sender<()>,
}

/// Shows the window until it is closed or the program is told to end. In the background it waits
/// for a wish to see the window, and the sound goes on when the window is closed. If there is a
/// screen but no window can be drawn on it, the sound goes on without one.
///
/// # Errors
///
/// If there is no screen, or if the sound stops while there is no window.
pub fn run(
    handle: Handle,
    threads: Threads,
    events: mpsc::Receiver<Event>,
    start: Start,
) -> Result<(), String> {
    let Start {
        dir,
        room,
        film_room,
        path,
        saved,
        remark,
        absent,
        background,
        door,
        loaded,
    } = start;
    let keeper = Arc::new(Keeper::new(path, saved));
    let (board, woken) = Board::new(dir, room, film_room, remark);
    board.closed.store(background, Relaxed);
    let watcher = Watcher::new(board.clone(), handle.clone(), keeper.clone());
    let stage = Arc::new(Stage::default());
    let redraw = {
        let stage = stage.clone();
        move || stage.redraw()
    };
    let (files, sound) = (desk::default_dir(), handle.sound());
    let desk = Desk::open(files, HttpFetch::new(), sound, loaded, redraw);
    let key = door.as_ref().map(Door::key);
    std::thread::spawn({
        let stage = stage.clone();
        move || watcher.run(&woken, || stage.redraw())
    });
    std::thread::spawn({
        let (stage, board) = (stage.clone(), board.clone());
        let (handle, keeper, key) = (handle.clone(), keeper.clone(), key.clone());
        move || {
            listen(&events, absent, &stage, &board, &handle, &keeper);
            // A hidden window may not be drawn, and then it never closes by itself.
            // Our nodes are gone, so leaving now is clean.
            std::thread::sleep(Duration::from_secs(1));
            let _ = keeper.save();
            if let Some(key) = key {
                key.remove();
            }
            std::process::exit(0);
        }
    });
    if let Some(door) = door {
        let (stage, handle) = (stage.clone(), handle.clone());
        std::thread::spawn(move || {
            door.serve(|| {
                if handle.shared.closing.load(Relaxed) {
                    return None;
                }
                stage.ask()
            });
        });
    }

    let app = App {
        window: Window::new(keeper.now().view),
        look: keeper.now().look,
        handle: handle.clone(),
        board: board.clone(),
        desk,
        dialog: None,
        blind: None,
        blind_summary: None,
        keeper: keeper.clone(),
        stage: stage.clone(),
        background,
        looked_again: false,
    };
    let result = windows(&app, background);
    stage.leave_now();
    app.note();
    threads.finish(&handle);
    if let Err(e) = keeper.save() {
        eprintln!("headstage-live: {e}");
    }
    result
}

/// Shows one window after the other, for as long as the program runs.
fn windows(app: &App, background: bool) -> Result<(), String> {
    let App { board, stage, .. } = app;
    let mut go_on = background;
    let mut wanted = !background;
    let mut screen = Screen::default();
    loop {
        if wanted {
            app.handle.take_peaks();
            app.handle.films.take_heard();
            board.closed.store(false, Relaxed);
            board.wake();
            let shown = show(app.again(), &mut screen);
            stage.closed();
            board.closed.store(true, Relaxed);
            board.show_films(false);
            match shown {
                Ok(()) => {}
                Err(Trouble::Screen(e)) if !go_on => return Err(e),
                Err(Trouble::Screen(e)) => {
                    eprintln!("headstage-live: {e}");
                    stage.failed(format!(
                        "the running Open Headstage {e}. It can only use the screen that it was \
                         started on. Its sound goes on. To see the window, end headstage-live and \
                         start it again."
                    ));
                }
                Err(Trouble::Drawing(e)) => {
                    go_on = true;
                    if !board.is_dead() {
                        tell_there_is_no_window(&e, &app.handle);
                    }
                    stage.failed(NO_OPENGL.into());
                }
            }
            app.note();
            if let Err(e) = app.keeper.save() {
                eprintln!("headstage-live: {e}");
            }
        }
        if app.handle.shared.closing.load(Relaxed) || (!go_on && stage.leave()) {
            return Ok(());
        }
        if board.is_dead() {
            return Err(board.notice());
        }
        wanted = stage.wait();
    }
}

enum Trouble {
    Screen(String),
    Drawing(String),
}

fn show(app: App, screen: &mut Screen) -> Result<(), Trouble> {
    screen.check().map_err(Trouble::Screen)?;
    let run_window = move || {
        #[allow(unused_mut)]
        let mut options = eframe::NativeOptions {
            viewport: ViewportBuilder::default()
                .with_title(TITLE)
                .with_app_id("open-headstage")
                .with_inner_size(DEFAULT_SIZE)
                .with_min_inner_size(LEAST_SIZE),
            ..Default::default()
        };
        #[cfg(target_os = "linux")]
        {
            // Run each window on its own short-lived thread so eframe's thread-local EventLoop
            // drops when the window closes, disconnecting from Wayland/KWin cleanly instead of
            // leaving an idle Wayland socket that triggers "not responding" dialogs in --background.
            options.event_loop_builder = Some(Box::new(|builder| {
                use winit::platform::wayland::EventLoopBuilderExtWayland;
                use winit::platform::x11::EventLoopBuilderExtX11;
                EventLoopBuilderExtWayland::with_any_thread(builder, true);
                EventLoopBuilderExtX11::with_any_thread(builder, true);
            }));
        }
        // Convert eframe::Error (!Send) into a Send tuple inside the window thread.
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            eframe::run_native(
                TITLE,
                options,
                Box::new(move |cc| {
                    headstage_ui::setup(&cc.egui_ctx);
                    // The looks bring their own colours.
                    cc.egui_ctx.set_theme(egui::Theme::Dark);
                    app.stage.opened(&cc.egui_ctx);
                    Ok(Box::new(app))
                }),
            )
        }));
        match outcome {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e @ (eframe::Error::Winit(_) | eframe::Error::WinitEventLoop(_)))) => {
                eprintln!("headstage-live: {e}");
                Err((true, "cannot open a window: the screen cannot be used".to_owned()))
            }
            Ok(Err(e)) => Err((false, e.to_string())),
            Err(_) => Err((false, "the graphics driver failed".to_owned())),
        }
    };
    #[cfg(target_os = "linux")]
    let result = std::thread::Builder::new()
        .name("window".into())
        .spawn(run_window)
        .map_err(|e| Trouble::Screen(format!("cannot start window thread: {e}")))?
        .join()
        .unwrap_or_else(|_| Err((false, "the graphics driver failed".to_owned())));
    #[cfg(not(target_os = "linux"))]
    let result = run_window();
    match result {
        Ok(()) => Ok(()),
        Err((true, e)) => {
            screen.trouble = Some(e.clone());
            Err(Trouble::Screen(e))
        }
        Err((false, e)) => Err(Trouble::Drawing(e)),
    }
}

/// The screen of the first window. The window library can be started only once, even if that
/// fails, so all windows need the same one.
#[derive(Default)]
struct Screen {
    #[cfg(target_os = "linux")]
    socket: Option<Option<Socket>>,
    /// Why the library did not start or ended.
    trouble: Option<String>,
}

/// Device, number and time of a socket file. A screen that is started again makes a new one.
#[cfg(target_os = "linux")]
type Socket = (u64, u64, i64, i64);

impl Screen {
    fn check(&mut self) -> Result<(), String> {
        if let Some(trouble) = &self.trouble {
            return Err(trouble.clone());
        }
        #[cfg(target_os = "linux")]
        {
            let set = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
            let names = ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY"];
            if !names.into_iter().any(|name| set(name).is_some()) {
                return Err("cannot open a window: there is no screen".into());
            }
            if !self.is_still_there(screen_socket(set).as_deref()) {
                return Err("cannot open a window: its screen was closed or restarted".into());
            }
        }
        Ok(())
    }

    /// Whether the screen at `path` is the one of the first call.
    #[cfg(target_os = "linux")]
    fn is_still_there(&mut self, path: Option<&Path>) -> bool {
        let now = path.and_then(|path| {
            let m = std::fs::metadata(path).ok()?;
            Some((m.dev(), m.ino(), m.mtime(), m.mtime_nsec()))
        });
        let Some(first) = self.socket else {
            self.socket = Some(now);
            return true;
        };
        let answers = || path.is_some_and(|path| UnixStream::connect(path).is_ok());
        first == now && (now.is_none() || answers())
    }
}

/// Where the screen listens, if that is a file: the window library takes Wayland first.
#[cfg(target_os = "linux")]
fn screen_socket(set: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    if let Some(name) = set("WAYLAND_DISPLAY") {
        return Some(Path::new(&set("XDG_RUNTIME_DIR")?).join(name));
    }
    if set("WAYLAND_SOCKET").is_some() {
        return None;
    }
    let display = set("DISPLAY")?.into_string().ok()?;
    let number = display.strip_prefix("unix").unwrap_or(&display);
    let number = number.strip_prefix(':')?.split('.').next()?;
    Some(Path::new("/tmp/.X11-unix").join(format!("X{number}")))
}

const NO_OPENGL: &str = "The window cannot be shown: OpenGL is missing or too old.";

fn tell_there_is_no_window(reason: &str, handle: &Handle) {
    let volume = handle.volume_db();
    let text = format!(
        "{NO_OPENGL} The sound still runs through Open Headstage, with its own volume at \
         {volume:.1} dB. To stop it, end the program headstage-live."
    );
    eprintln!("headstage-live: {text}\n{reason}");
    if let Some(mut message) = desktop_message(&text) {
        std::thread::spawn(move || message.wait());
    }
}

/// For a program started from the menu, which has no terminal to write to.
pub fn desktop_message(text: &str) -> Option<Child> {
    #[cfg(target_os = "linux")]
    {
        return Command::new("notify-send")
            .args(["--app-name=Open Headstage", "--", TITLE, text])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok();
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (text, Stdio::null);
        let _ = Command::new("true");
        None
    }
}

/// Follows the engine until it has ended and the program is told to go.
fn listen(
    events: &mpsc::Receiver<Event>,
    mut absent: Option<String>,
    stage: &Stage,
    board: &Board,
    handle: &Handle,
    keeper: &Keeper,
) {
    while let Ok(event) = events.recv() {
        match event {
            Event::Ready(problem) => {
                keeper.allow();
                // Before this the sound server does not know our nodes, and would forget it.
                if absent.is_some() {
                    handle.set_output(absent.take());
                }
                board.ready(problem);
            }
            Event::FilmRoom(result) => board.film_ready(result),
            Event::Closed(Some(reason)) => {
                board.dead(reason);
                stage.end();
            }
            Event::Closed(None) => break,
        }
        stage.redraw();
    }
    // After a failure the window stays to show the reason, until told to go.
    while !handle.shared.closing.load(Relaxed) {
        std::thread::sleep(Duration::from_millis(100));
    }
    stage.end();
    stage.close();
}

/// The window that is open, if there is one, and the wish for one.
#[derive(Default)]
struct Stage {
    state: Mutex<OnStage>,
    news: Condvar,
}

#[derive(Default)]
struct OnStage {
    window: Option<egui::Context>,
    asked: bool,
    /// Why the window that was asked for did not open.
    trouble: Option<String>,
    ended: bool,
    /// The program goes, and no window comes any more.
    leaving: bool,
}

impl Stage {
    fn lock(&self) -> MutexGuard<'_, OnStage> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn opened(&self, window: &egui::Context) {
        let mut state = self.lock();
        state.window = Some(window.clone());
        state.asked = false;
        self.news.notify_all();
    }

    /// No window comes, until someone asks again.
    fn failed(&self, reason: String) {
        let mut state = self.lock();
        state.trouble = Some(reason);
        state.asked = false;
        self.news.notify_all();
    }

    fn closed(&self) {
        self.lock().window = None;
    }

    /// Someone wants to see the window. Waits for it, and returns `None` if the program is going.
    fn ask(&self) -> Option<Result<(), String>> {
        let mut state = self.lock();
        if let Some(window) = &state.window {
            window.send_viewport_cmd(ViewportCommand::Minimized(false));
            window.send_viewport_cmd(ViewportCommand::Focus);
            let gently = egui::UserAttentionType::Informational;
            window.send_viewport_cmd(ViewportCommand::RequestUserAttention(gently));
            window.request_repaint();
            return (!state.leaving).then_some(Ok(()));
        }
        state.asked = !state.leaving;
        state.trouble = None;
        self.news.notify_all();
        let going = |state: &OnStage| state.leaving || state.ended;
        let waits = |state: &mut OnStage| {
            state.window.is_none() && state.trouble.is_none() && !going(state)
        };
        let waited = self.news.wait_timeout_while(state, SOON, waits);
        let mut state = waited.unwrap_or_else(|e| e.into_inner()).0;
        if state.window.is_none() && going(&state) {
            return None;
        }
        Some(state.trouble.take().map_or(Ok(()), Err))
    }

    fn leave_now(&self) {
        self.lock().leaving = true;
        self.news.notify_all();
    }

    /// Goes, unless someone has just asked for the window.
    fn leave(&self) -> bool {
        let mut state = self.lock();
        state.leaving = !state.asked || state.ended;
        state.leaving
    }

    fn redraw(&self) {
        if let Some(window) = &self.lock().window {
            window.request_repaint();
        }
    }

    fn close(&self) {
        if let Some(window) = &self.lock().window {
            window.send_viewport_cmd(ViewportCommand::Close);
            window.request_repaint();
        }
    }

    /// The sound has stopped, so there is nothing more to wait for.
    fn end(&self) {
        self.lock().ended = true;
        self.news.notify_all();
    }

    /// Waits until the window is wanted, or returns false when the sound has stopped.
    fn wait(&self) -> bool {
        let mut state = self.lock();
        while !state.asked && !state.ended {
            state = self.news.wait(state).unwrap_or_else(|e| e.into_inner());
        }
        !state.ended
    }
}

#[derive(Clone, Copy, PartialEq)]
enum DialogKind {
    Target,
    Transient,
}

#[derive(Clone)]
struct BlindAb {
    /// Ear indices in `ear_choices` (`0` = Recorded, `1..` = SADIE ears).
    cand_a: usize,
    cand_b: usize,
    playing_b: bool,
}

struct App {
    window: Window,
    look: Look,
    handle: Handle,
    board: Arc<Board>,
    desk: Arc<Desk>,
    /// Asks for a target CSV or custom transient IRS/WAV file.
    dialog: Option<(DialogKind, FileDialog)>,
    blind: Option<BlindAb>,
    blind_summary: Option<String>,
    keeper: Arc<Keeper>,
    stage: Arc<Stage>,
    background: bool,
    looked_again: bool,
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().close_requested()) {
            // Whoever wants a window from now on gets a new one.
            self.stage.closed();
        }
        let (hidden, focused) = ctx.input(|i| {
            // On Wayland nobody knows whether the window is minimised.
            (i.viewport().minimized == Some(true), i.focused)
        });
        self.board.hidden.store(hidden, Relaxed);
        let away = hidden || !focused;
        if self.board.away.swap(away, Relaxed) && !away {
            self.board.wake();
        }
        if hidden {
            // The system may say so a little longer than it is true, so look again, once.
            self.looked_again = !self.looked_again;
            if self.looked_again {
                ctx.request_repaint_after(LOOK_AGAIN);
            }
            return;
        }
        self.poll_file_dialog(ctx);
        let mut model = self.board.model();
        model.look = self.look;
        model.headphones_only = self.handle.shared.bypass.load(Relaxed);
        model.level_db = self.handle.volume_db() as f32;
        model.output_guard = headstage_ui::OutputGuard {
            max_true_peak: self.handle.shared.max_true_peak(),
            limiting: self.handle.shared.limiting_active(),
            clipped: self.handle.shared.clip_latched(),
        };
        self.window.set_plugin_guide(headstage_ui::PluginGuide {
            has_saved_preset: crate::settings::preset_path().is_some_and(|p| p.is_file()),
            ..headstage_ui::PluginGuide::default()
        });
        let (page, shown) = self.desk.page();
        let facts = self.board.facts();
        let chain_model = self.chain_model(&facts, model.room);
        if let Some(app) = &mut model.app {
            app.background = self.background;
            self.board.add_rules(app, &self.handle.switch);
            app.headphones = Some(page);
            app.chain = Some(chain_model);
        }
        for action in self.window.show(ctx, &model) {
            self.act(ctx, action);
        }
        for action in self.window.headphone_actions() {
            if action == HeadphoneAction::ImportTarget {
                self.dialog = Some((DialogKind::Target, target_dialog()));
                if let Some(id) = ctx.memory(|m| m.focused()) {
                    ctx.memory_mut(|m| m.surrender_focus(id));
                }
            }
            self.desk.act(&shown, action);
            ctx.request_repaint();
        }
        for FilmAction::ChooseRoom(index) in self.window.film_actions() {
            if let Some((file, name)) = self.board.facts().film_room(index) {
                self.enter(ctx, Kind::Films, Some(file), move |s, _| {
                    s.film_room = Some(name);
                });
            }
        }
        for action in self.window.chain_actions() {
            self.act_chain(ctx, &facts, action);
            ctx.request_repaint();
        }
        for guide_action in self.window.guide_actions() {
            match guide_action {
                headstage_ui::GuideAction::ClearOutputClip => {
                    self.handle.shared.clear_output_clip();
                    ctx.request_repaint();
                }
                headstage_ui::GuideAction::SavePreset => {
                    self.note();
                    let snap = self.keeper.now();
                    if let Err(e) = crate::settings::save_preset(&snap) {
                        self.board.set_problem(Some(format!("Could not save preset: {e}")));
                    }
                    ctx.request_repaint();
                }
                headstage_ui::GuideAction::LoadSavedPreset => {
                    if let Some(preset) = crate::settings::load_preset() {
                        self.apply_loaded_preset(ctx, preset);
                    }
                    ctx.request_repaint();
                }
                headstage_ui::GuideAction::LoadFlagshipPreset => {
                    // `facts.files` is already sorted by `headstage_rooms::list` priority (#1 = KU100 Listening Room),
                    // paired with SADIE II Subject H12 ears when available.
                    let h12 = Ear::from_id("H12");
                    if let Some(file) = facts.files.first().cloned() {
                        self.handle.switch.by_hand(false);
                        self.keeper.change(|s| {
                            s.bypass = false;
                            s.chain.computed_on = false;
                            if let Some(ear) = h12 {
                                s.chain.ear = Some(ear.id().to_owned());
                            }
                        });
                        if h12.is_some() {
                            self.handle.set_ear(h12);
                        }
                        self.handle.set_computed(false, self.keeper.now().chain.room_spec());
                        self.enter(ctx, Kind::Music, Some(file.clone()), move |s, _| {
                            s.room = Some(file);
                        });
                    }
                    ctx.request_repaint();
                }
                _ => {}
            }
        }
        self.board.show_films(self.window.films_open());
    }
}

fn target_dialog() -> FileDialog {
    let mut dialog = FileDialog::new()
        .title("Import a target")
        .add_file_filter_extensions("CSV files", vec!["csv"])
        .default_file_filter("CSV files")
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show_devices(false);
    dialog.pick_file();
    dialog
}

fn transient_dialog() -> FileDialog {
    let mut dialog = FileDialog::new()
        .title("Add custom transient response (.irs / .wav)")
        .add_file_filter_extensions("Impulse responses (.irs, .wav)", vec!["irs", "wav"])
        .default_file_filter("Impulse responses (.irs, .wav)")
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show_devices(false);
    dialog.pick_file();
    dialog
}

fn ear_choices() -> Vec<(Option<Ear>, String)> {
    let mut out = vec![(None, "Recorded".to_owned())];
    for ear in Ear::all() {
        out.push((Some(ear), ear.label()));
    }
    out
}

impl App {
    /// What was changed where the keeper does not see it.
    fn note(&self) {
        self.keeper.note_bypass(self.handle.switch.off_by_hand());
        let corrected = self.handle.shared.corrected.load(Relaxed);
        self.keeper.note_corrected(corrected);
    }

    fn poll_file_dialog(&mut self, ctx: &egui::Context) {
        let Some((kind, mut dialog)) = self.dialog.take() else {
            return;
        };
        dialog.update(ctx);
        ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        if let Some(path) = dialog.take_picked() {
            match kind {
                DialogKind::Target => self.desk.import(path),
                DialogKind::Transient => self.import_transient_file(&path),
            }
        } else if matches!(dialog.state(), DialogState::Open) {
            self.dialog = Some((kind, dialog));
        }
    }

    fn import_transient_file(&self, src: &Path) {
        let dest_dir = &self.board.transients_dir;
        match import_transient(src, dest_dir) {
            Ok(clean_name) => {
                let mix = self.keeper.now().chain.transient_mix;
                self.keeper.change(|s| {
                    s.chain.transient = Some(clean_name.clone());
                    s.chain.transient_on = true;
                });
                let board = self.board.clone();
                let stage = self.stage.clone();
                self.handle.set_transient(
                    Some(dest_dir.join(clean_name)),
                    true,
                    mix,
                    Some(Box::new(move |res| {
                        board.set_problem(res.err());
                        stage.redraw();
                    })),
                );
                self.board.wake();
            }
            Err(e) => self.board.set_problem(Some(e)),
        }
    }

    fn chain_model(&self, facts: &crate::board::Facts, room_idx: Option<usize>) -> Chain {
        let c = self.keeper.now().chain;
        let choices = ear_choices();
        let ear_names: Arc<[String]> = choices.iter().map(|(_, n)| n.clone()).collect();
        let ear_idx = c
            .ear
            .as_deref()
            .and_then(|id| {
                choices
                    .iter()
                    .position(|(e, _)| e.map(Ear::id) == Some(id))
            })
            .unwrap_or(0);
        let ear_supported = room_idx
            .and_then(|i| facts.files.get(i))
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .and_then(Head::of_room)
            .is_some();
        let tr_idx = c
            .transient
            .as_ref()
            .and_then(|name| facts.transients.iter().position(|t| t == name));
        let in_idx = c
            .input
            .as_ref()
            .or(facts.picked_input.as_ref())
            .and_then(|name| facts.inputs.iter().position(|t| t == name));
        let (ht_on, ht_live, ht_turn) = self.handle.head_status();
        Chain {
            transients: facts.transients.clone(),
            transient: tr_idx,
            transient_on: c.transient_on,
            transient_mix: c.transient_mix,
            transients_folder: self.board.transients_dir.display().to_string(),
            ears: ear_names,
            ear: ear_idx,
            ear_supported,
            blind_active: self.blind.is_some(),
            blind_b: self.blind.as_ref().is_some_and(|b| b.playing_b),
            blind_summary: self.blind_summary.clone(),
            ear_credit: EARS_CREDIT.trim().into(),
            computed_on: c.computed_on,
            width_m: c.width_m,
            depth_m: c.depth_m,
            distance_m: c.distance_m,
            angle_deg: c.angle_deg,
            decay_s: c.decay_s,
            liveliness: c.liveliness,
            bass_db: c.bass_db,
            treble_db: c.treble_db,
            in_ear_pinna: c.in_ear_pinna,
            head_tracking_on: ht_on,
            head_live: ht_live,
            head_turn_deg: ht_turn,
            inputs: facts.inputs.clone(),
            input: in_idx,
            safety_notice: SAFETY_AND_WARRANTY_NOTICE.into(),
        }
    }

    fn apply_loaded_preset(&mut self, ctx: &egui::Context, preset: crate::settings::Settings) {
        self.look = preset.look;
        self.window.set_view(preset.view);
        let _ = self.handle.set_volume_db(preset.volume_db);
        self.handle.switch.by_hand(preset.bypass);
        self.handle.shared.corrected.store(preset.corrected, Relaxed);
        let ear = preset.chain.ear.as_deref().and_then(Ear::from_id);
        self.handle.set_ear(ear);
        self.handle.set_tone(preset.chain.tone());
        self.handle
            .set_computed(preset.chain.computed_on, preset.chain.room_spec());
        let tr_path = preset
            .chain
            .transient
            .as_ref()
            .map(|n| self.board.transients_dir.join(n));
        self.handle
            .set_transient(tr_path, preset.chain.transient_on, preset.chain.transient_mix, None);
        let room = preset.room.clone();
        self.keeper.change(|s| *s = preset);
        self.enter(ctx, Kind::Music, room.clone(), move |s, _| {
            s.room = room;
        });
    }

    fn act_chain(&mut self, ctx: &egui::Context, facts: &crate::board::Facts, action: ChainAction) {
        let choices = ear_choices();
        match action {
            ChainAction::ImportTransient => {
                self.dialog = Some((DialogKind::Transient, transient_dialog()));
                if let Some(id) = ctx.memory(|m| m.focused()) {
                    ctx.memory_mut(|m| m.surrender_focus(id));
                }
            }
            ChainAction::ChooseTransient(idx) => {
                let chosen = idx.and_then(|i| facts.transients.get(i).cloned());
                let on = chosen.is_some();
                let mix = self.keeper.now().chain.transient_mix;
                self.keeper.change(|s| {
                    s.chain.transient = chosen.clone();
                    if chosen.is_some() {
                        s.chain.transient_on = true;
                    }
                });
                let path = chosen.map(|n| self.board.transients_dir.join(n));
                let board = self.board.clone();
                let stage = self.stage.clone();
                self.handle.set_transient(
                    path,
                    on,
                    mix,
                    Some(Box::new(move |res| {
                        board.set_problem(res.err());
                        stage.redraw();
                    })),
                );
            }
            ChainAction::SetTransientOn(on) => {
                self.keeper.change(|s| s.chain.transient_on = on);
                let c = self.keeper.now().chain;
                let path = c.transient.map(|n| self.board.transients_dir.join(n));
                self.handle.set_transient(path, on, c.transient_mix, None);
            }
            ChainAction::SetTransientMix(mix) => {
                self.keeper.change(|s| s.chain.transient_mix = mix);
                let c = self.keeper.now().chain;
                let path = c.transient.map(|n| self.board.transients_dir.join(n));
                self.handle.set_transient(path, c.transient_on, mix, None);
            }
            ChainAction::ChooseEar(idx) => {
                self.blind = None;
                if let Some((ear_opt, _)) = choices.get(idx) {
                    let id = ear_opt.map(|e| e.id().to_owned());
                    self.keeper.change(|s| s.chain.ear = id);
                    self.handle.set_ear(*ear_opt);
                }
            }
            ChainAction::StartBlindAb => {
                if choices.len() > 1 {
                    let cur = self
                        .keeper
                        .now()
                        .chain
                        .ear
                        .as_deref()
                        .and_then(|id| choices.iter().position(|(e, _)| e.map(Ear::id) == Some(id)))
                        .unwrap_or(0);
                    let other = (cur + 2) % choices.len();
                    let swap = (std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.subsec_nanos())
                        & 1)
                        == 1;
                    let (cand_a, cand_b) = if swap { (other, cur) } else { (cur, other) };
                    self.blind = Some(BlindAb {
                        cand_a,
                        cand_b,
                        playing_b: false,
                    });
                    self.blind_summary = None;
                    self.handle.set_ear(choices[cand_a].0);
                }
            }
            ChainAction::ListenBlind(play_b) => {
                if let Some(ab) = &mut self.blind {
                    ab.playing_b = play_b;
                    let idx = if play_b { ab.cand_b } else { ab.cand_a };
                    if let Some((ear_opt, _)) = choices.get(idx) {
                        self.handle.set_ear(*ear_opt);
                    }
                }
            }
            ChainAction::PickBlind(picked_b) => {
                if let Some(ab) = self.blind.take() {
                    let (win_i, lose_i) = if picked_b {
                        (ab.cand_b, ab.cand_a)
                    } else {
                        (ab.cand_a, ab.cand_b)
                    };
                    if let Some((ear_opt, win_name)) = choices.get(win_i) {
                        let lose_name = &choices[lose_i].1;
                        let id = ear_opt.map(|e| e.id().to_owned());
                        self.keeper.change(|s| s.chain.ear = id);
                        self.handle.set_ear(*ear_opt);
                        self.blind_summary = Some(format!("Kept {win_name} over {lose_name}."));
                    }
                }
            }
            ChainAction::CancelBlindAb => {
                self.blind = None;
                let saved_ear = self
                    .keeper
                    .now()
                    .chain
                    .ear
                    .as_deref()
                    .and_then(Ear::from_id);
                self.handle.set_ear(saved_ear);
            }
            ChainAction::SetComputedStudio(on) => {
                self.keeper.change(|s| s.chain.computed_on = on);
                let spec = self.keeper.now().chain.room_spec();
                self.handle.set_computed(on, spec);
            }
            ChainAction::SetRoomWidth(v) => self.update_computed(|c| c.width_m = v),
            ChainAction::SetRoomDepth(v) => self.update_computed(|c| c.depth_m = v),
            ChainAction::SetSpeakerDistance(v) => self.update_computed(|c| c.distance_m = v),
            ChainAction::SetSpeakerAngle(v) => self.update_computed(|c| c.angle_deg = v),
            ChainAction::SetRoomDecay(v) => self.update_computed(|c| c.decay_s = v),
            ChainAction::SetRoomLiveliness(v) => self.update_computed(|c| c.liveliness = v),
            ChainAction::ResetComputedStudio => {
                let d = RoomSpec::default();
                self.update_computed(|c| {
                    c.width_m = d.width_m;
                    c.depth_m = d.depth_m;
                    c.distance_m = d.speaker_distance_m;
                    c.angle_deg = d.speaker_angle_deg;
                    c.decay_s = d.decay_s;
                    c.liveliness = d.liveliness;
                });
            }
            ChainAction::SetBassDb(v) => {
                self.keeper.change(|s| s.chain.bass_db = v);
                self.handle.set_tone(self.keeper.now().chain.tone());
            }
            ChainAction::SetTrebleDb(v) => {
                self.keeper.change(|s| s.chain.treble_db = v);
                self.handle.set_tone(self.keeper.now().chain.tone());
            }
            ChainAction::SetInEarPinna(on) => {
                self.keeper.change(|s| s.chain.in_ear_pinna = on);
                self.handle.set_tone(self.keeper.now().chain.tone());
            }
            ChainAction::SetHeadTracking(on) => match self.handle.set_head_tracking(on) {
                Ok(()) => self.keeper.change(|s| s.chain.head_tracking = on),
                Err(e) => self.board.set_problem(Some(e)),
            },
            ChainAction::RecenterHead => self.handle.recenter_head(),
            ChainAction::ChooseInput(idx) => {
                let picked = idx.and_then(|i| facts.inputs.get(i).cloned());
                self.keeper.change(|s| s.chain.input = picked.clone());
                self.handle.set_input(picked);
            }
        }
    }

    fn update_computed(&self, edit: impl FnOnce(&mut crate::settings::ChainSettings)) {
        self.keeper.change(|s| edit(&mut s.chain));
        let c = self.keeper.now().chain;
        if c.computed_on {
            self.handle.set_computed(true, c.room_spec());
        }
    }

    /// The same for a new window, as it was left.
    fn again(&self) -> Self {
        let now = self.keeper.now();
        Self {
            window: Window::new(now.view),
            look: now.look,
            handle: self.handle.clone(),
            board: self.board.clone(),
            desk: self.desk.clone(),
            dialog: None,
            blind: self.blind.clone(),
            blind_summary: self.blind_summary.clone(),
            keeper: self.keeper.clone(),
            stage: self.stage.clone(),
            background: self.background,
            looked_again: false,
        }
    }

    fn set_rules(&self, rules: Rules) {
        self.handle.switch.set_rules(rules.clone());
        self.keeper.change(|s| s.rules = rules);
    }

    fn act(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::Set(Control::Volume, db) => {
                // In hundredths, as a number that reads well in the file.
                let db = (f64::from(db) * 100.0).round() / 100.0;
                if self.handle.set_volume_db(db).is_ok() {
                    self.keeper.change(|s| s.volume_db = db);
                }
            }
            Action::Set(Control::HeadphonesOnly, on) => {
                let on = on >= 0.5;
                self.handle.set_bypass(on);
                self.keeper.change(|s| s.bypass = on);
            }
            Action::ChooseRoom(index) => {
                let file = index.and_then(|i| self.board.facts().files.get(i).cloned());
                if file.is_some() == index.is_some() {
                    self.enter(ctx, Kind::Music, file, |s, room| s.room = room);
                }
            }
            Action::ChooseOutput(index) => {
                let name = index.and_then(|i| self.board.facts().outputs.get(i).cloned());
                if name.is_some() == index.is_some() {
                    self.handle.set_output(name.clone());
                    self.keeper.change(|s| s.output = name);
                }
            }
            Action::OnlyWith(index) => {
                let only_with = index.and_then(|i| self.board.facts().output(i));
                if only_with.is_some() == index.is_some() {
                    // The sound must go there for the room to be on.
                    if let Some(output) = &only_with {
                        self.handle.set_output(Some(output.name.clone()));
                        self.keeper.change(|s| s.output = Some(output.name.clone()));
                    }
                    let rules = self.handle.switch.rules();
                    self.set_rules(Rules { only_with, ..rules });
                }
            }
            Action::OffForSteam(off_for_steam) => {
                let rules = self.handle.switch.rules();
                self.set_rules(Rules {
                    off_for_steam,
                    ..rules
                });
            }
            Action::Quit => {
                let handle = self.handle.clone();
                // It fades out first, and the window must not wait for that.
                std::thread::spawn(move || handle.quit());
            }
            Action::ChooseLook(look) => {
                self.look = look;
                self.keeper.change(|s| s.look = look);
                ctx.request_repaint();
            }
            Action::ChooseView(view) => self.keeper.change(|s| s.view = view),
            // The window of an app offers no other control.
            Action::Begin(_)
            | Action::End(_)
            | Action::Set(..)
            | Action::OpenEarFile
            | Action::ImportCorrection => {}
        }
    }

    /// Changes the room for music or for films. `remember` puts it into the settings once it is
    /// there.
    fn enter(
        &self,
        ctx: &egui::Context,
        kind: Kind,
        room: Option<PathBuf>,
        remember: impl FnOnce(&mut Settings, Option<PathBuf>) + Send + 'static,
    ) {
        let number = self.board.ask(kind, room.clone());
        let (board, keeper) = (self.board.clone(), self.keeper.clone());
        let stage = self.stage.clone();
        self.handle.enter(
            kind,
            room.clone(),
            Box::new(move |result| {
                if let Some(room) = board.answer(kind, number, room, result) {
                    keeper.change(|s| remember(s, room));
                }
                stage.redraw();
            }),
        );
        ctx.request_repaint();
        // For the word that it takes a while.
        ctx.request_repaint_after(Duration::from_millis(220));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::room::tests::TempDir;
    #[cfg(target_os = "linux")]
    use std::os::unix::net::UnixListener;

    #[test]
    fn who_asks_for_a_window_hears_whether_it_opened() {
        let stage = Stage::default();
        let answer = |then: &dyn Fn()| {
            std::thread::scope(|scope| {
                let asked = scope.spawn(|| stage.ask());
                assert!(stage.wait());
                then();
                asked.join().unwrap()
            })
        };
        for _ in 0..2 {
            let answer = answer(&|| stage.failed("no screen".into()));
            assert_eq!(answer, Some(Err("no screen".into())));
            // Or the program would try again and again.
            assert!(!stage.lock().asked);
        }
        assert_eq!(
            answer(&|| stage.opened(&egui::Context::default())),
            Some(Ok(()))
        );
        assert_eq!(stage.ask(), Some(Ok(())));
        stage.closed();
        assert_eq!(answer(&|| stage.end()), None);
        stage.leave_now();
        assert_eq!(stage.ask(), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_screen_that_was_restarted_is_noticed() {
        let dir = TempDir::new("screen");
        let path = dir.0.join("X1");
        let x = UnixListener::bind(&path).unwrap();
        let mut screen = Screen::default();
        assert!(screen.is_still_there(Some(&path)));
        assert!(screen.is_still_there(Some(&path)));
        // It was killed and left its socket behind.
        drop(x);
        assert!(!screen.is_still_there(Some(&path)));
        std::fs::remove_file(&path).unwrap();
        assert!(!screen.is_still_there(Some(&path)));
        std::thread::sleep(Duration::from_millis(20));
        let _x = UnixListener::bind(&path).unwrap();
        assert!(!screen.is_still_there(Some(&path)));

        // One without a file cannot be watched.
        let mut remote = Screen::default();
        assert!(remote.is_still_there(None) && remote.is_still_there(None));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_socket_of_a_screen_is_found() {
        let of = |all: &[(&str, &str)]| {
            let found = screen_socket(|name| {
                let var = all.iter().find(|var| var.0 == name)?;
                Some(var.1.into())
            });
            found.map(|path| path.to_str().unwrap().to_owned())
        };
        let x = Some("/tmp/.X11-unix/X12".to_owned());
        for name in [":12", ":12.0", "unix:12"] {
            assert_eq!(of(&[("DISPLAY", name)]), x);
        }
        assert_eq!(of(&[("DISPLAY", "host:10.0")]), None);
        let both = [
            ("DISPLAY", ":12"),
            ("WAYLAND_DISPLAY", "w-0"),
            ("XDG_RUNTIME_DIR", "/run/u"),
        ];
        assert_eq!(of(&both).as_deref(), Some("/run/u/w-0"));
        assert_eq!(of(&[("WAYLAND_SOCKET", "5"), ("DISPLAY", ":12")]), None);
    }
}
