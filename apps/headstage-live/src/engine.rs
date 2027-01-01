//! The PipeWire side: two pairs of streams that each work as one filter, one for music and one
//! for films, and the watch on which output the sound should go to.
//!
//! The design is that of PipeWire's own `module-filter-chain`: a capture stream
//! that is a sink for other programs, and a playback stream in the same link
//! group. The capture stream only triggers the playback stream, which renders
//! in the same graph cycle, so nothing is buffered between the two. A pair that
//! nothing plays into does not run.

use crate::dsp::{FILM, Processor, Shared};
use crate::rules::Switch;
use crate::worker::{Job, Kind};
use pipewire as pw;
use pw::metadata::{Metadata, MetadataListener};
use pw::node::NodeListener;
use pw::properties::PropertiesBox;
use pw::registry::GlobalObject;
use pw::spa::param::ParamType;
use pw::spa::param::audio::{AudioFormat, AudioInfoRaw};
use pw::spa::pod::{Object, Pod, Value, serialize::PodSerializer};
use pw::spa::utils::{Direction, Id, SpaTypes, dict::DictRef};
use pw::stream::{Stream, StreamFlags, StreamListener, StreamRc, StreamState};
use pw::sys as pw_sys;
use pw::types::ObjectType;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashSet};
use std::io::{Error, ErrorKind};
use std::mem::MaybeUninit;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::Ordering::{Relaxed, Release};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

pub const SINK: &str = "open_headstage_sink";
pub const FILM_SINK: &str = "open_headstage_films_sink";
const DESCRIPTION: &str = "Open Headstage";
/// PipeWire's name for the first of its audio threads. There is one unless the
/// person configured more, and then our streams must not be spread over them.
const LOOP: &str = "data-loop.0";
const ALREADY_RUNNING: &str = "Open Headstage is already running";

/// Longest wait for the headphone correction of last time. One that comes later fades in.
const FIRST: Duration = Duration::from_secs(2);

/// Longest wait for the sound server to answer.
const PATIENCE: Duration = Duration::from_secs(5);

pub enum Command {
    /// Send the sound to this output; `None` follows the system default.
    Output(Option<String>),
    /// Select a capture input (used on CoreAudio / WASAPI; PipeWire uses its own virtual sinks).
    #[allow(dead_code)]
    Input(Option<String>),
    Quit,
}

/// Whether an output of this name is one of our own.
pub fn is_ours(name: &str) -> bool {
    name == SINK || name == FILM_SINK
}

/// How a pair of streams for `N` speakers looks from outside.
struct Layout<const N: usize> {
    kind: Kind,
    sink: &'static str,
    description: &'static str,
    output: &'static str,
    output_description: &'static str,
    /// Tells the session manager which two streams belong together.
    group: &'static str,
    /// The channels of the sink in PipeWire's words, and the same as numbers.
    position: &'static str,
    channels: &'static [u32],
    /// The channel of each speaker in the order of the engine, and that of the bass.
    speakers: [usize; N],
    bass: Option<usize>,
}

const MUSIC: Layout<2> = Layout {
    kind: Kind::Music,
    sink: SINK,
    description: DESCRIPTION,
    output: "open_headstage_output",
    output_description: "Open Headstage output",
    group: "open-headstage",
    position: "FL,FR",
    channels: &[
        pw::spa::sys::SPA_AUDIO_CHANNEL_FL,
        pw::spa::sys::SPA_AUDIO_CHANNEL_FR,
    ],
    speakers: [0, 1],
    bass: None,
};

/// The order of the channels is the one players and sound cards use for 7.1.
const FILMS: Layout<FILM> = Layout {
    kind: Kind::Films,
    sink: FILM_SINK,
    description: "Open Headstage films (7.1)",
    output: "open_headstage_films_output",
    output_description: "Open Headstage films output",
    group: "open-headstage-films",
    position: "FL,FR,FC,LFE,RL,RR,SL,SR",
    channels: &[
        pw::spa::sys::SPA_AUDIO_CHANNEL_FL,
        pw::spa::sys::SPA_AUDIO_CHANNEL_FR,
        pw::spa::sys::SPA_AUDIO_CHANNEL_FC,
        pw::spa::sys::SPA_AUDIO_CHANNEL_LFE,
        pw::spa::sys::SPA_AUDIO_CHANNEL_RL,
        pw::spa::sys::SPA_AUDIO_CHANNEL_RR,
        pw::spa::sys::SPA_AUDIO_CHANNEL_SL,
        pw::spa::sys::SPA_AUDIO_CHANNEL_SR,
    ],
    speakers: [0, 1, 2, 6, 7, 4, 5],
    bass: Some(3),
};

pub enum Event {
    /// All four nodes exist. Carries a start-up problem that did not stop us.
    Ready(Option<String>),
    /// The film room of the start is in place, or was refused.
    FilmRoom(Result<(), String>),
    /// The engine is gone, with the reason if it was not asked to stop.
    Closed(Option<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub name: String,
    pub description: String,
}

/// What the rest of the program may know about the sound system.
#[derive(Clone, Default)]
pub struct View {
    pub outputs: Vec<Output>,
    /// Capture inputs (empty on PipeWire, populated on CoreAudio / WASAPI).
    pub inputs: Vec<Output>,
    /// Output the person picked; `None` follows the system default.
    pub picked: Option<String>,
    /// Capture input the person picked; `None` auto-picks loopback / virtual cable.
    pub picked_input: Option<String>,
    /// Output the sound goes to now.
    pub current: Option<String>,
    /// The output leads back into our own input, so the sound is muted.
    pub feedback: bool,
    /// The program that plays into the film output now.
    pub playing: Option<Playing>,
}

/// A program that plays into the film output.
#[derive(Clone, Debug, PartialEq)]
pub struct Playing {
    pub name: String,
    /// The channels it sends, once the server knows.
    pub channels: Option<u32>,
}

pub struct Setup {
    pub output: Option<String>,
    #[allow(dead_code)]
    pub input: Option<String>,
    pub room: Option<PathBuf>,
    pub film_room: Option<PathBuf>,
    /// Ends when the first headphone correction is on its way to the worker.
    pub first: Option<mpsc::Receiver<()>>,
    pub shared: Arc<Shared>,
    pub films: Arc<Shared<FILM>>,
    pub view: Arc<Mutex<View>>,
    pub switch: Arc<Switch>,
    pub jobs: mpsc::Sender<Job>,
}

// ---------------------------------------------------------------------------
// What the server has
// ---------------------------------------------------------------------------

struct Node {
    /// Counts up over the server's life; ids are used again.
    serial: u64,
    name: String,
    description: String,
    class: String,
    client: Option<u32>,
    /// The name of the program, if this is the sound of one.
    program: String,
}

/// What the server says about a stream into the film output.
#[derive(Default)]
struct Player {
    running: bool,
    channels: Option<u32>,
}

#[derive(Default)]
struct Graph {
    nodes: BTreeMap<u32, Node>,
    /// Our own nodes, once the server lists them: those for music, then those for films.
    sinks: [Option<u32>; 2],
    outputs: [Option<u32>; 2],
    /// The streams into the film output.
    players: BTreeMap<u32, Player>,
    /// Link id to the nodes it runs from and to.
    links: BTreeMap<u32, (u32, u32)>,
    /// The last default output that was not ours.
    system_output: Option<String>,
    /// The default output, whichever it is.
    default_name: Option<String>,
    /// `clock.*` settings of the server.
    clock: BTreeMap<String, u32>,
}

impl Graph {
    fn outputs(&self) -> Vec<Output> {
        self.nodes
            .values()
            .filter(|n| n.class == "Audio/Sink" && !is_ours(&n.name))
            .map(|n| Output {
                name: n.name.clone(),
                description: n.description.clone(),
            })
            .collect()
    }

    fn id_of(&self, name: &str) -> Option<u32> {
        let found = self.nodes.iter().find(|(_, n)| n.name == name);
        found.map(|(id, _)| *id)
    }

    /// Whether another copy of this program made its sink before ours.
    fn is_second_copy(&self) -> bool {
        let Some(ours) = self.sinks[0].and_then(|id| self.nodes.get(&id)) else {
            return false;
        };
        self.nodes
            .values()
            .any(|n| n.name == SINK && n.serial < ours.serial)
    }

    /// The outputs our playback streams are linked to.
    fn current_outputs(&self) -> impl Iterator<Item = u32> {
        self.outputs.iter().flatten().filter_map(|ours| {
            let (_, to) = self.links.values().find(|(from, _)| from == ours)?;
            self.nodes.contains_key(to).then_some(*to)
        })
    }

    /// The program that plays into the film output. Of several, the one with the most channels.
    fn playing(&self) -> Option<Playing> {
        let running = self.players.iter().filter(|(_, player)| player.running);
        let (id, player) = running.max_by_key(|(_, player)| player.channels)?;
        Some(Playing {
            name: short_name(&self.nodes.get(id)?.program),
            channels: player.channels,
        })
    }

    /// Whether sound sent to a current output comes back into one of our sinks: some
    /// outputs are programs that play what they receive somewhere else.
    fn feeds_back(&self) -> bool {
        let mut todo: Vec<u32> = self.current_outputs().collect();
        let mut seen: HashSet<u32> = todo.iter().copied().collect();
        while let Some(id) = todo.pop() {
            let client = self.nodes.get(&id).and_then(|n| n.client);
            let inside = self.nodes.iter().filter(|(_, n)| {
                client.is_some() && n.client == client && n.class.starts_with("Stream/Output/Audio")
            });
            let linked = self.links.values().filter(|(from, _)| *from == id);
            for next in inside.map(|(id, _)| *id).chain(linked.map(|(_, to)| *to)) {
                if self.sinks.contains(&Some(next)) {
                    return true;
                }
                if seen.insert(next) {
                    todo.push(next);
                }
            }
        }
        false
    }

    fn set_clock(&mut self, key: Option<&str>, value: Option<&str>) {
        let Some(key) = key.filter(|k| k.starts_with("clock.")) else {
            return;
        };
        match value.and_then(|v| v.parse().ok()) {
            Some(v) => self.clock.insert(key.to_owned(), v),
            None => self.clock.remove(key),
        };
    }

    fn clock(&self, forced: &str, usual: &str, fallback: u32) -> u32 {
        let read = |key| self.clock.get(key).copied().filter(|v| *v > 0);
        read(forced).or_else(|| read(usual)).unwrap_or(fallback)
    }

    /// Notes the server's default output.
    fn set_default(&mut self, key: Option<&str>, value: Option<&str>) {
        if key.is_some_and(|k| k != "default.audio.sink") {
            return;
        }
        self.default_name = value
            .and_then(|v| serde_json::from_str::<serde_json::Value>(v).ok())
            .and_then(|v| v["name"].as_str().map(str::to_owned));
        if let Some(name) = self.default_name.as_deref().filter(|n| !is_ours(n)) {
            self.system_output = Some(name.to_owned());
        }
    }
}

/// The name of a program without what only its makers care about: "VLC media player (LibVLC 3)"
/// is VLC.
fn short_name(program: &str) -> String {
    let name = program.split(" (").next().unwrap_or(program).trim();
    let name = name.strip_suffix(" media player").unwrap_or(name);
    if name.is_empty() { program } else { name }.to_owned()
}

struct Session {
    graph: RefCell<Graph>,
    metadata: RefCell<BTreeMap<u32, (Metadata, MetadataListener, bool)>>,
    /// Every program's sound, to look closer at those that play into the film output.
    programs: RefCell<BTreeMap<u32, GlobalObject<PropertiesBox>>>,
    // Listeners go before what they listen to.
    players: RefCell<BTreeMap<u32, (NodeListener, pw::node::Node)>>,
    /// Set once the streams run: what to do when something changed.
    on_change: RefCell<Option<Box<dyn Fn()>>>,
    /// The connection failed; the reason.
    failure: RefCell<Option<String>>,
}

impl Session {
    fn changed(&self) {
        if let Some(f) = &*self.on_change.borrow() {
            f();
        }
    }
}

/// The connection to the server and the listeners that fill [`Session`].
struct Connection {
    // Dropped in this order: listeners before what they listen to.
    _registry_listener: pw::registry::Listener,
    _core_listener: pw::core::Listener,
    _registry: pw::registry::RegistryRc,
    session: Rc<Session>,
    core: pw::core::CoreRc,
    mainloop: pw::main_loop::MainLoopRc,
    synced: Rc<Cell<Option<i32>>>,
}

impl Connection {
    fn open() -> Result<Self, String> {
        let text = |e: pw::Error| format!("cannot reach the PipeWire sound server: {e}");
        pw::init();
        let mainloop = pw::main_loop::MainLoopRc::new(None).map_err(text)?;
        let context = pw::context::ContextRc::new(&mainloop, None).map_err(text)?;
        let core = context.connect_rc(None).map_err(text)?;
        let registry = core.get_registry_rc().map_err(text)?;
        let session = Rc::new(Session {
            graph: RefCell::default(),
            metadata: RefCell::default(),
            programs: RefCell::default(),
            players: RefCell::default(),
            on_change: RefCell::default(),
            failure: RefCell::default(),
        });
        let synced = Rc::new(Cell::new(None));

        let core_listener = core
            .add_listener_local()
            .done({
                let (synced, mainloop) = (synced.clone(), mainloop.clone());
                move |id, seq| {
                    if id == pw::core::PW_ID_CORE && synced.get() == Some(seq.seq()) {
                        synced.set(None);
                        mainloop.quit();
                    }
                }
            })
            .error({
                let (session, mainloop) = (session.clone(), mainloop.clone());
                move |id, _, res, message| {
                    // The program on the other side of an object may leave at the moment we let
                    // go of it. The server then says that there is no such object any more.
                    let gone = Error::from_raw_os_error(-res).kind() == ErrorKind::NotFound;
                    if id == pw::core::PW_ID_CORE && !gone {
                        *session.failure.borrow_mut() =
                            Some(format!("the sound server stopped: {message}"));
                        mainloop.quit();
                    }
                }
            })
            .register();

        let registry_listener = registry
            .add_listener_local()
            .global({
                let (session, registry) = (session.clone(), registry.downgrade());
                move |global| {
                    let Some(props) = global.props else { return };
                    let Some(registry) = registry.upgrade() else {
                        return;
                    };
                    match global.type_ {
                        ObjectType::Node => {
                            session.add_node(global.id, props);
                            if props.get("media.class") == Some("Stream/Output/Audio") {
                                let mut programs = session.programs.borrow_mut();
                                programs.insert(global.id, global.to_owned());
                            }
                        }
                        ObjectType::Link => session.add_link(global.id, props),
                        ObjectType::Metadata => watch_metadata(&session, &registry, global, props),
                        _ => return,
                    }
                    session.changed();
                    watch_players(&session, &registry);
                }
            })
            .global_remove({
                let (session, registry) = (session.clone(), registry.downgrade());
                move |id| {
                    session.programs.borrow_mut().remove(&id);
                    let mut graph = session.graph.borrow_mut();
                    let known = graph.nodes.remove(&id).is_some()
                        | graph.links.remove(&id).is_some()
                        | session.metadata.borrow_mut().remove(&id).is_some();
                    drop(graph);
                    if let Some(registry) = registry.upgrade() {
                        watch_players(&session, &registry);
                    }
                    if known {
                        session.changed();
                    }
                }
            })
            .register();

        let connection = Self {
            _registry_listener: registry_listener,
            _core_listener: core_listener,
            _registry: registry,
            session,
            core,
            mainloop,
            synced,
        };
        // First the list of objects, then the content of the ones we watch.
        connection.wait()?;
        connection.wait()?;
        Ok(connection)
    }

    /// Waits until the server has handled everything sent so far.
    fn wait(&self) -> Result<(), String> {
        let expired = Rc::new(Cell::new(false));
        let timer = self.mainloop.loop_().add_timer({
            let (expired, mainloop) = (expired.clone(), self.mainloop.clone());
            move |_| {
                expired.set(true);
                mainloop.quit();
            }
        });
        timer.update_timer(Some(PATIENCE), None);
        let seq = self.core.sync(0).map_err(|e| e.to_string())?;
        self.synced.set(Some(seq.seq()));
        self.mainloop.run();
        if let Some(e) = self.session.failure.borrow().clone() {
            return Err(e);
        }
        if expired.get() {
            return Err("the sound server does not answer".into());
        }
        Ok(())
    }
}

impl Session {
    fn add_node(&self, id: u32, props: &DictRef) {
        let get = |key| props.get(key).unwrap_or_default().to_owned();
        let name = get("node.name");
        let description = props
            .get("node.description")
            .or(props.get("node.nick"))
            .unwrap_or(&name)
            .to_owned();
        let serial = props.get("object.serial").and_then(|v| v.parse().ok());
        let program = props.get("application.name").unwrap_or(&description);
        let node = Node {
            program: program.to_owned(),
            serial: serial.unwrap_or(u64::from(id)),
            description,
            class: get("media.class"),
            client: props.get("client.id").and_then(|v| v.parse().ok()),
            name,
        };
        self.graph.borrow_mut().nodes.insert(id, node);
    }

    fn add_link(&self, id: u32, props: &DictRef) {
        let get = |key| props.get(key).and_then(|v| v.parse().ok());
        if let (Some(from), Some(to)) = (get("link.output.node"), get("link.input.node")) {
            self.graph.borrow_mut().links.insert(id, (from, to));
        }
    }
}

fn watch_metadata(
    session: &Rc<Session>,
    registry: &pw::registry::Registry,
    global: &pw::registry::GlobalObject<&DictRef>,
    props: &DictRef,
) {
    let is_default = match props.get("metadata.name") {
        Some("default") => true,
        Some("settings") => false,
        _ => return,
    };
    let Ok(metadata) = registry.bind::<Metadata, _>(global) else {
        return;
    };
    let weak = Rc::downgrade(session);
    let listener = metadata
        .add_listener_local()
        .property(move |subject, key, _, value| {
            let Some(session) = weak.upgrade().filter(|_| subject == 0) else {
                return 0;
            };
            let mut graph = session.graph.borrow_mut();
            if is_default {
                graph.set_default(key, value);
            } else {
                graph.set_clock(key, value);
            }
            drop(graph);
            session.changed();
            0
        })
        .register();
    let entry = (metadata, listener, is_default);
    session.metadata.borrow_mut().insert(global.id, entry);
}

/// Listens to the streams that lead into the film output, and to no others. Only to be called
/// where none of these listeners is at work, because it takes away those no longer needed.
fn watch_players(session: &Rc<Session>, registry: &pw::registry::Registry) {
    let mut players = session.players.borrow_mut();
    let mut graph = session.graph.borrow_mut();
    let Some(sink) = graph.sinks[1] else { return };
    let programs = session.programs.borrow();
    let into_films = graph.links.values().filter(|(_, to)| *to == sink);
    let linked: HashSet<u32> = into_films
        .map(|(from, _)| *from)
        .filter(|from| programs.contains_key(from))
        .collect();
    players.retain(|id, _| linked.contains(id));
    graph.players.retain(|id, _| linked.contains(id));
    for id in linked {
        if players.contains_key(&id) {
            continue;
        }
        let Ok(node) = registry.bind::<pw::node::Node, _>(&programs[&id]) else {
            continue;
        };
        graph.players.insert(id, Player::default());
        let note = move |session: &std::rc::Weak<Session>, change: &dyn Fn(&mut Player)| {
            let Some(session) = session.upgrade() else {
                return;
            };
            if let Some(player) = session.graph.borrow_mut().players.get_mut(&id) {
                change(player);
            }
            session.changed();
        };
        let listener = node
            .add_listener_local()
            .info({
                let session = Rc::downgrade(session);
                move |info| {
                    let running = matches!(info.state(), pw::node::NodeState::Running);
                    note(&session, &|player| player.running = running);
                }
            })
            .param({
                let session = Rc::downgrade(session);
                move |_, _, _, _, param| {
                    let mut info = AudioInfoRaw::new();
                    let read = param.is_some_and(|param| info.parse(param).is_ok());
                    let channels = Some(info.channels()).filter(|n| read && *n > 0);
                    note(&session, &|player| player.channels = channels);
                }
            })
            .register();
        node.subscribe_params(&[ParamType::Format]);
        players.insert(id, (listener, node));
    }
}

/// The outputs of the running system, and the name of the default one.
pub fn list_outputs() -> Result<(Vec<Output>, Option<String>), String> {
    let connection = Connection::open()?;
    let graph = connection.session.graph.borrow();
    Ok((graph.outputs(), graph.default_name.clone()))
}

// ---------------------------------------------------------------------------
// Sending the sound to the right output
// ---------------------------------------------------------------------------

/// Keeps our playback streams on the output they belong to.
///
/// The streams always name their target. Were they left to follow the default, they
/// would lose their place the moment the person makes one of our own sinks the default.
struct Router {
    session: Rc<Session>,
    /// The streams for music, then those for films.
    captures: [StreamRc; 2],
    playbacks: [StreamRc; 2],
    picked: RefCell<Option<String>>,
    /// The target now set for each playback stream, and the metadata object it was set in.
    applied: RefCell<[(Option<u32>, Option<String>); 2]>,
    shared: Arc<Shared>,
    view: Arc<Mutex<View>>,
    switch: Arc<Switch>,
}

impl Router {
    fn update(&self) {
        self.find_own_nodes();
        let graph = self.session.graph.borrow();
        let present = |name: &String| graph.id_of(name).is_some();
        // While the picked output is unplugged, the system's takes its place.
        let picked = self.picked.borrow().clone();
        let target = picked
            .clone()
            .filter(present)
            .or_else(|| graph.system_output.clone().filter(present))
            .or(picked)
            .or_else(|| graph.system_output.clone());
        // Until the server has linked a stream, the target is the answer.
        let linked = graph.current_outputs().next();
        let linked = linked.and_then(|id| Some(graph.nodes.get(&id)?.name.clone()));
        let current = linked.or_else(|| target.clone().filter(present));
        self.aim(target);

        let feedback = graph.feeds_back();
        self.shared.feedback.store(feedback, Relaxed);
        self.switch.set_output(current.clone());
        let view = View {
            outputs: graph.outputs(),
            inputs: Vec::new(),
            picked: self.picked.borrow().clone(),
            picked_input: None,
            current,
            feedback,
            playing: graph.playing(),
        };
        *self.view.lock().unwrap_or_else(|e| e.into_inner()) = view;
    }

    fn find_own_nodes(&self) {
        let mut graph = self.session.graph.borrow_mut();
        let listed =
            |stream: &StreamRc| Some(stream.node_id()).filter(|id| graph.nodes.contains_key(id));
        let sinks = self.captures.each_ref().map(listed);
        let outputs = self.playbacks.each_ref().map(listed);
        graph.sinks = sinks;
        graph.outputs = outputs;
    }

    /// Names the target in the metadata entries of our own nodes.
    fn aim(&self, target: Option<String>) {
        let all = self.session.metadata.borrow();
        let Some((id, (metadata, ..))) = all.iter().find(|(_, m)| m.2) else {
            return;
        };
        let wanted = (Some(*id), target);
        for (playback, applied) in self.playbacks.iter().zip(&mut *self.applied.borrow_mut()) {
            let node = playback.node_id();
            if node == pw::constants::ID_ANY || *applied == wanted {
                continue;
            }
            if let Some(name) = &wanted.1 {
                metadata.set_property(node, "target.object", Some("Spa:String"), Some(name));
            }
            applied.clone_from(&wanted);
        }
    }
}

// ---------------------------------------------------------------------------
// A pair of streams
// ---------------------------------------------------------------------------

/// State of the playback callback, used on the audio thread only.
struct Audio<const N: usize> {
    capture: *mut pw_sys::pw_stream,
    processor: Processor<N>,
    shared: Arc<Shared<N>>,
    /// Channels of the sink that belong to the speakers and to the bass.
    speakers: [usize; N],
    bass: Option<usize>,
    /// Where on the graph's clock the next cycle should start, in samples.
    expected: Option<u64>,
}

impl<const N: usize> Audio<N> {
    /// Counts the cycles the graph ran without us since the last one: they were
    /// silent, but our own callback cannot have noticed.
    ///
    /// # Safety
    ///
    /// `capture` must be a live stream.
    unsafe fn count_missed(&mut self) {
        let mut time = MaybeUninit::<pw_sys::pw_time>::zeroed();
        // SAFETY: only reads the stream's own copy of the clock; all fields of
        // `pw_time` are numbers, for which zero is valid.
        let time = unsafe {
            pw_sys::pw_stream_get_time(self.capture, time.as_mut_ptr());
            time.assume_init()
        };
        // A paused stream misses nothing. The flag is taken down in `process`.
        if self.shared.reset.load(Relaxed) {
            self.expected = None;
        }
        if self.expected.is_some_and(|at| time.ticks > at) {
            self.shared.missed_blocks.fetch_add(1, Relaxed);
        }
        self.expected = Some(time.ticks);
    }
}

fn sound_format(channels: &[u32]) -> Result<Vec<u8>, String> {
    let mut info = AudioInfoRaw::new();
    info.set_format(AudioFormat::F32P);
    info.set_channels(channels.len() as u32);
    let mut position = info.position();
    position[..channels.len()].copy_from_slice(channels);
    info.set_position(position);
    // The rate stays open: the streams take the graph's.
    let object = Value::Object(Object {
        type_: SpaTypes::ObjectParamFormat.as_raw(),
        id: ParamType::EnumFormat.as_raw(),
        properties: info.into(),
    });
    PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &object)
        .map(|(cursor, _)| cursor.into_inner())
        .map_err(|e| format!("cannot describe the sound format: {e}"))
}

/// The samples of one channel in a filled buffer.
///
/// # Safety
///
/// `buffer` is a dequeued buffer of mapped 32-bit float channels, and stays
/// dequeued for `'a`.
unsafe fn channel<'a>(buffer: *mut pw_sys::pw_buffer, index: usize) -> &'a [f32] {
    unsafe {
        let buffer = &*(*buffer).buffer;
        if index >= buffer.n_datas as usize {
            return &[];
        }
        let data = &*buffer.datas.add(index);
        if data.data.is_null() || data.chunk.is_null() {
            return &[];
        }
        let offset = (*data.chunk).offset.min(data.maxsize);
        let size = (*data.chunk).size.min(data.maxsize - offset);
        let start = data.data.cast::<u8>().add(offset as usize).cast::<f32>();
        if !start.is_aligned() {
            return &[];
        }
        std::slice::from_raw_parts(start, size as usize / size_of::<f32>())
    }
}

/// Renders one graph cycle: takes what the sink received and fills the output.
fn render<const N: usize>(playback: &Stream, audio: &mut Audio<N>) {
    let started = Instant::now();
    // SAFETY: both streams ask for the same data loop (`LOOP`), so this and
    // `pass_on` run on one audio thread. The streams outlive their listeners.
    // Buffers are used between dequeue and queue only.
    unsafe {
        audio.count_missed();
        // Keep the newest input, should several have piled up.
        let mut input: *mut pw_sys::pw_buffer = std::ptr::null_mut();
        loop {
            let next = pw_sys::pw_stream_dequeue_buffer(audio.capture);
            if next.is_null() {
                break;
            }
            if !input.is_null() {
                pw_sys::pw_stream_queue_buffer(audio.capture, input);
            }
            input = next;
        }
        let output = playback.dequeue_raw_buffer();
        if !output.is_null() {
            fill(audio, input, output, started);
            playback.queue_raw_buffer(output);
        }
        if !input.is_null() {
            pw_sys::pw_stream_queue_buffer(audio.capture, input);
        }
    }
}

/// # Safety
///
/// `output` is a dequeued playback buffer; `input` is a dequeued capture buffer
/// or null.
unsafe fn fill<const N: usize>(
    audio: &mut Audio<N>,
    input: *mut pw_sys::pw_buffer,
    output: *mut pw_sys::pw_buffer,
    started: Instant,
) {
    unsafe {
        let read = |index: usize| {
            if input.is_null() {
                &[][..]
            } else {
                channel(input, index)
            }
        };
        let sound = audio.speakers.map(read);
        let bass = audio.bass.map_or(&[][..], read);
        let datas = &*(*output).buffer;
        if datas.n_datas < 2 {
            return;
        }
        let [left, right] = [&*datas.datas, &*datas.datas.add(1)];
        let room = left.maxsize.min(right.maxsize) as usize / size_of::<f32>();
        let frames = match sound.iter().map(|s| s.len()).max().unwrap_or(0) {
            0 => (*output).requested as usize,
            n => n,
        }
        .min(room);
        let usable = |d: &pw::spa::sys::spa_data| {
            !d.data.is_null() && !d.chunk.is_null() && d.data.cast::<f32>().is_aligned()
        };
        if !usable(left) || !usable(right) {
            return;
        }
        let out = [left, right].map(|d| {
            (*d.chunk).offset = 0;
            (*d.chunk).size = (frames * size_of::<f32>()) as u32;
            (*d.chunk).stride = size_of::<f32>() as i32;
            std::slice::from_raw_parts_mut(d.data.cast::<f32>(), frames)
        });
        let shared = &audio.shared;
        audio.processor.process_with_bass(shared, sound, bass, out);
        audio.expected = audio.expected.map(|at| at + frames as u64);

        let shared = &audio.shared;
        shared.quantum.store(frames as u32, Relaxed);
        let rate = shared.rate.load(Relaxed);
        if frames > 0 && rate > 0 {
            let length = Duration::from_nanos(frames as u64 * 1_000_000_000 / u64::from(rate));
            if started.elapsed() > length {
                shared.late_blocks.fetch_add(1, Relaxed);
            }
        }
    }
}

/// The sink's callback: runs the playback stream in this same cycle.
fn pass_on(capture: &Stream, playback: &mut *mut pw_sys::pw_stream) {
    // SAFETY: as in `render`.
    unsafe {
        if pw_sys::pw_stream_trigger_process(*playback) < 0 {
            // The output is not ready: give the buffers back unheard.
            loop {
                let buffer = capture.dequeue_raw_buffer();
                if buffer.is_null() {
                    break;
                }
                capture.queue_raw_buffer(buffer);
            }
        }
    }
}

/// Which way a latency report travels, if `param` is one.
fn latency_direction(param: &Pod) -> Option<u32> {
    let object = param.as_object().ok()?;
    let prop = object.find_prop(Id(pw::spa::sys::SPA_PARAM_LATENCY_direction))?;
    prop.value().get_id().ok().map(|id| id.0)
}

struct Streams<const N: usize> {
    // Listeners go first: they hold pointers to the streams.
    _audio: (
        StreamListener<Audio<N>>,
        StreamListener<*mut pw_sys::pw_stream>,
    ),
    _events: (StreamListener<()>, StreamListener<()>),
    capture: StreamRc,
    playback: StreamRc,
}

impl<const N: usize> Streams<N> {
    fn start(
        core: &pw::core::CoreRc,
        layout: &Layout<N>,
        shared: &Arc<Shared<N>>,
        jobs: &mpsc::Sender<Job>,
        target: Option<&str>,
        failed: impl Fn(String) + Clone + 'static,
        changed: impl Fn() + Clone + 'static,
    ) -> Result<Self, String> {
        let text = |e: pw::Error| format!("cannot create the virtual output: {e}");
        let group = format!("{}-{}", layout.group, std::process::id());
        let capture = StreamRc::new(
            core.clone(),
            layout.description,
            pw::properties::properties! {
                "node.name" => layout.sink,
                "node.description" => layout.description,
                "media.class" => "Audio/Sink",
                "media.name" => layout.description,
                "audio.position" => layout.position,
                "node.link-group" => &*group,
                "node.virtual" => "true",
                // Never chosen as the default output unless the person says so.
                "priority.session" => "0",
                "priority.driver" => "0",
                "node.loop.name" => LOOP,
                // The session manager keeps the volume a person set on this
                // sink. Leave that alone: without it every start is at 100%.
            },
        )
        .map_err(text)?;
        let mut props = pw::properties::properties! {
            "node.name" => layout.output,
            "node.description" => layout.output_description,
            "media.type" => "Audio",
            "media.category" => "Playback",
            "media.name" => layout.description,
            "application.name" => DESCRIPTION,
            "audio.position" => "FL,FR",
            "node.link-group" => &*group,
            // Let the output device rest while nothing plays into our sink.
            "node.passive" => "true",
            "node.linger" => "true",
            "node.loop.name" => LOOP,
            "state.restore-target" => "false",
            "state.restore-props" => "false",
        };
        if let Some(target) = target {
            props.insert("target.object", target);
        }
        let playback = StreamRc::new(core.clone(), layout.description, props).map_err(text)?;

        // Sound callbacks sit in listeners of their own, so the audio thread
        // never shares their data with the callbacks of the main thread.
        let audio = Audio {
            capture: capture.as_raw_ptr(),
            processor: Processor::new(shared),
            shared: shared.clone(),
            speakers: layout.speakers,
            bass: layout.bass,
            expected: None,
        };
        let audio_listeners = (
            playback
                .add_local_listener_with_user_data(audio)
                .process(render::<N>)
                .register()
                .map_err(text)?,
            capture
                .add_local_listener_with_user_data(playback.as_raw_ptr())
                .process(pass_on)
                .register()
                .map_err(text)?,
        );

        let on_state = |shared: Arc<Shared<N>>| {
            let (failed, changed) = (failed.clone(), changed.clone());
            move |stream: &Stream, (): &mut (), _: StreamState, state: StreamState| {
                let streaming = state == StreamState::Streaming;
                shared.streaming.store(streaming, Relaxed);
                match state {
                    StreamState::Paused => {
                        let _ = stream.flush(false);
                        shared.reset.store(true, Release);
                    }
                    StreamState::Error(e) => failed(format!("the sound stream failed: {e}")),
                    _ => {}
                }
                // The stream may only now know which node it is.
                changed();
            }
        };
        // Tells players how late the output is, and the output how late the
        // players are. The short delay of the limiter is not in these numbers.
        let kind = layout.kind;
        let on_param = |other: &StreamRc, towards: u32, clock: Option<_>| {
            let other = other.downgrade();
            move |_: &Stream, (): &mut (), id: u32, param: Option<&Pod>| {
                let Some(param) = param else { return };
                if id == ParamType::Latency.as_raw() {
                    if let Some(other) = other.upgrade() {
                        if latency_direction(param) == Some(towards) {
                            let _ = other.update_params(&mut [param]);
                        }
                    }
                } else if id == ParamType::Format.as_raw() {
                    let Some((shared, jobs)) = &clock else { return };
                    let shared: &Arc<Shared<N>> = shared;
                    let jobs: &mpsc::Sender<Job> = jobs;
                    let mut info = AudioInfoRaw::new();
                    if info.parse(param).is_ok() && info.rate() > 0 {
                        shared.rate.store(info.rate(), Relaxed);
                        let _ = jobs.send(Job::Rate(kind, info.rate()));
                    }
                }
            }
        };
        let clock = Some((shared.clone(), jobs.clone()));
        let event_listeners = (
            playback
                .add_local_listener_with_user_data(())
                .state_changed(on_state(shared.clone()))
                .param_changed(on_param(&capture, Direction::Input.as_raw(), clock))
                .register()
                .map_err(text)?,
            capture
                .add_local_listener_with_user_data(())
                .state_changed(on_state(shared.clone()))
                .param_changed(on_param(&playback, Direction::Output.as_raw(), None))
                .register()
                .map_err(text)?,
        );

        let both = [layout.channels, MUSIC.channels].map(sound_format);
        let [sink_format, format] = both;
        let (sink_format, format) = (sink_format?, format?);
        let pod = |bytes| Pod::from_bytes(bytes).ok_or("cannot describe the sound format");
        let (sink_format, format) = (pod(&sink_format)?, pod(&format)?);
        let flags = StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS | StreamFlags::RT_PROCESS;
        // The capture stream's buffers are handled in the other stream's callback.
        let shared_buffers =
            StreamFlags::from_bits_retain(pw_sys::pw_stream_flags_PW_STREAM_FLAG_ASYNC);
        capture
            .connect(
                Direction::Input,
                None,
                flags | shared_buffers,
                &mut [sink_format],
            )
            .map_err(text)?;
        playback
            .connect(
                Direction::Output,
                None,
                flags | StreamFlags::TRIGGER,
                &mut [format],
            )
            .map_err(text)?;
        Ok(Self {
            _audio: audio_listeners,
            _events: event_listeners,
            capture,
            playback,
        })
    }
}

impl<const N: usize> Drop for Streams<N> {
    fn drop(&mut self) {
        // Stops the callbacks before their data goes. The sink goes first, as
        // it is the one that sets the other off.
        let _ = self.capture.disconnect();
        let _ = self.playback.disconnect();
    }
}

// ---------------------------------------------------------------------------
// The thread
// ---------------------------------------------------------------------------

/// Runs until told to quit. Everything it created is gone when it returns.
///
/// # Errors
///
/// The reason it could not start or had to stop.
pub fn run(
    setup: Setup,
    commands: pw::channel::Receiver<Command>,
    events: &mpsc::Sender<Event>,
) -> Result<(), String> {
    let connection = Connection::open()?;
    let session = connection.session.clone();
    let Setup {
        output,
        input: _,
        room,
        film_room,
        first,
        shared,
        films,
        view,
        switch,
        jobs,
    } = setup;

    let target = {
        let graph = session.graph.borrow();
        if graph.id_of(SINK).or(graph.id_of(FILM_SINK)).is_some() {
            return Err(ALREADY_RUNNING.into());
        }
        check_output(&graph.outputs(), output.as_deref())?;
        let rate = graph.clock("clock.force-rate", "clock.rate", 48_000);
        let quantum = graph.clock("clock.force-quantum", "clock.quantum", 1024);
        shared.rate.store(rate, Relaxed);
        shared.quantum.store(quantum, Relaxed);
        films.rate.store(rate, Relaxed);
        films.quantum.store(quantum, Relaxed);
        output.clone().or_else(|| graph.system_output.clone())
    };

    // The first sound should already be corrected and in the room.
    let mut problem = None;
    let corrects = first.is_some();
    if let Some(first) = first {
        let _ = first.recv_timeout(FIRST);
        // The correction may have been made before the rate was known.
        let rate = shared.rate.load(Relaxed);
        let _ = jobs.send(Job::Rate(Kind::Music, rate));
        let _ = jobs.send(Job::Rate(Kind::Films, rate));
    }
    if room.is_some() || corrects {
        let (reply, answer) = mpsc::channel();
        let reply = Box::new(move |r| {
            let _ = reply.send(r);
        });
        let _ = jobs.send(Job::Enter(Kind::Music, room, reply));
        problem = answer.recv().ok().and_then(Result::err);
    }

    let mainloop = connection.mainloop.clone();
    let failed = {
        let (session, mainloop) = (session.clone(), mainloop.clone());
        move |reason: String| {
            session.failure.borrow_mut().get_or_insert(reason);
            mainloop.quit();
        }
    };
    let changed = {
        let session = session.clone();
        move || session.changed()
    };
    let (core, target) = (&connection.core, target.as_deref());
    let (fail, change) = (failed.clone(), changed.clone());
    let music = Streams::start(core, &MUSIC, &shared, &jobs, target, fail, change)?;
    let fail = failed.clone();
    let cinema = Streams::start(core, &FILMS, &films, &jobs, target, fail, changed)?;
    // Films wait for nobody, and nobody waits for them: until their room is there they are mixed
    // down.
    if film_room.is_some() {
        let events = events.clone();
        let reply = Box::new(move |result| {
            let _ = events.send(Event::FilmRoom(result));
        });
        let _ = jobs.send(Job::Enter(Kind::Films, film_room, reply));
    }
    let router = Rc::new(Router {
        session: session.clone(),
        captures: [music.capture.clone(), cinema.capture.clone()],
        playbacks: [music.playback.clone(), cinema.playback.clone()],
        picked: RefCell::new(output),
        applied: RefCell::default(),
        shared: shared.clone(),
        view,
        switch,
    });
    let announced = Cell::new(false);
    *session.on_change.borrow_mut() = Some(Box::new({
        let (router, session, events) = (router.clone(), Rc::downgrade(&session), events.clone());
        move || {
            router.update();
            let Some(session) = session.upgrade() else {
                return;
            };
            let graph = session.graph.borrow();
            if graph.is_second_copy() {
                // Both started at once, and the check above saw neither.
                drop(graph);
                failed(ALREADY_RUNNING.into());
                return;
            }
            let mut ours = graph.sinks.iter().chain(&graph.outputs);
            if ours.all(Option::is_some) && !announced.replace(true) {
                let _ = events.send(Event::Ready(problem.clone()));
            }
        }
    }));
    session.changed();

    let attached = commands.attach(mainloop.loop_(), {
        let (router, mainloop) = (router.clone(), mainloop.clone());
        move |command| match command {
            Command::Output(name) => {
                *router.picked.borrow_mut() = name;
                router.update();
            }
            Command::Input(_) => {}
            Command::Quit => mainloop.quit(),
        }
    });

    mainloop.run();

    drop(attached);
    let failure = session.failure.borrow_mut().take();
    // Breaks the ring session -> router -> session.
    session.on_change.borrow_mut().take();
    session.players.borrow_mut().clear();
    drop(router);
    drop((music, cinema));
    if failure.is_none() {
        // The server has removed our nodes before we say we are done.
        let _ = connection.wait();
    }
    failure.map_or(Ok(()), Err)
}

/// Checks an output chosen by name.
fn check_output(outputs: &[Output], name: Option<&str>) -> Result<(), String> {
    let Some(name) = name else { return Ok(()) };
    if is_ours(name) {
        return Err("the output cannot be Open Headstage itself".into());
    }
    if outputs.iter().any(|o| o.name == name) {
        return Ok(());
    }
    let known: Vec<&str> = outputs.iter().map(|o| o.name.as_str()).collect();
    Err(format!(
        "there is no output named {name}; there is: {}",
        if known.is_empty() {
            "none".into()
        } else {
            known.join(", ")
        }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CARD: u32 = 1;
    const OURS: [u32; 4] = [2, 3, 4, 5];

    /// A sound card, and our own four nodes as the server lists them.
    fn graph() -> Graph {
        let mut graph = Graph::default();
        let mut add = |id: u32, name: &str, class: &str| {
            let node = Node {
                serial: id.into(),
                name: name.into(),
                description: String::new(),
                class: class.into(),
                client: None,
                program: String::new(),
            };
            graph.nodes.insert(id, node);
        };
        add(CARD, "card", "Audio/Sink");
        add(OURS[0], SINK, "Audio/Sink");
        add(OURS[1], MUSIC.output, "Stream/Output/Audio");
        add(OURS[2], FILM_SINK, "Audio/Sink");
        add(OURS[3], FILMS.output, "Stream/Output/Audio");
        graph.sinks = [Some(OURS[0]), Some(OURS[2])];
        graph.outputs = [Some(OURS[1]), Some(OURS[3])];
        graph.links.insert(20, (OURS[1], CARD));
        graph.links.insert(21, (OURS[3], CARD));
        graph
    }

    #[test]
    fn neither_of_our_sinks_is_an_output_or_the_system_default() {
        let mut graph = graph();
        let outputs = graph.outputs();
        assert_eq!(outputs.len(), 1);
        assert_eq!(outputs[0].name, "card");
        for name in ["card", FILM_SINK, SINK] {
            let value = format!("{{\"name\":\"{name}\"}}");
            graph.set_default(Some("default.audio.sink"), Some(&value));
            assert_eq!(graph.default_name.as_deref(), Some(name));
            assert_eq!(graph.system_output.as_deref(), Some("card"));
        }
    }

    #[test]
    fn a_loop_into_either_sink_is_found() {
        for (from, into) in [(1, 0), (3, 0), (1, 2), (3, 2)] {
            let mut graph = graph();
            assert!(!graph.feeds_back());
            // Only one of our streams plays there, and the card leads back into one sink.
            graph.links.retain(|_, (output, _)| *output == OURS[from]);
            graph.links.insert(22, (CARD, OURS[into]));
            assert!(graph.feeds_back(), "{from} into {into}");
        }
    }

    #[test]
    fn the_running_program_with_the_most_channels_is_named() {
        let mut graph = graph();
        assert_eq!(graph.playing(), None);
        let programs = [(10, "mpv", 6), (11, "VLC media player (LibVLC 3.0.24)", 8)];
        for (id, program, channels) in programs {
            let mut node = self::graph().nodes.remove(&OURS[1]).unwrap();
            node.program = program.into();
            graph.nodes.insert(id, node);
            let player = Player {
                running: false,
                channels: Some(channels),
            };
            graph.players.insert(id, player);
        }
        assert_eq!(graph.playing(), None, "both pause");
        let playing = |name: &str, channels| {
            let name = name.into();
            Some(Playing { name, channels })
        };
        graph.players.get_mut(&10).unwrap().running = true;
        assert_eq!(graph.playing(), playing("mpv", Some(6)));
        graph.players.get_mut(&11).unwrap().running = true;
        assert_eq!(graph.playing(), playing("VLC", Some(8)));
        graph.players.get_mut(&10).unwrap().running = false;
        graph.players.get_mut(&11).unwrap().channels = None;
        assert_eq!(graph.playing(), playing("VLC", None));
    }

    #[test]
    fn names_of_programs_are_kept_short() {
        for (program, name) in [
            ("mpv", "mpv"),
            ("VLC media player (LibVLC 3.0.24)", "VLC"),
            ("Jellyfin Media Player", "Jellyfin Media Player"),
            (" (odd)", " (odd)"),
            ("", ""),
        ] {
            assert_eq!(short_name(program), name);
        }
    }
}
