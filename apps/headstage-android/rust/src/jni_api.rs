//! What `Native.kt` calls. None of it runs on the audio thread.

use crate::eq::{self, Eq};
use crate::feed::Feeder;
use crate::fetch::Source;
use crate::lane::{LANES, Tap};
use crate::mixer::Shared;
use crate::output::Output;
use crate::room::{self, Ear, FILM, Listener};
use crossbeam_queue::ArrayQueue;
use headstage_core::Irs;
use jni::JNIEnv;
use jni::objects::{JFloatArray, JObject, JString};
use jni::sys::{JNI_FALSE, jboolean, jbyteArray, jfloat, jfloatArray, jint, jlong, jlongArray, jstring};
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock};

enum ActiveRoom {
    Measured {
        irs: Irs,
        path: Option<PathBuf>,
        listener: Option<Listener>,
    },
    Computed(headstage_dsp::RoomSpec, Option<Ear>),
}

impl ActiveRoom {
    fn prepare(&self) -> Result<headstage_core::FilterSet, String> {
        match self {
            Self::Measured { irs, .. } => room::prepare(irs),
            Self::Computed(spec, ear) => headstage_dsp::render_computed_studio(spec, *ear, room::RATE),
        }
    }

    fn prepare_film(&self) -> (headstage_core::FilterSet<FILM>, Option<Box<headstage_core::TurnRenderer<FILM>>>) {
        match self {
            Self::Measured { irs, path, listener } => room::load_film_for(path.as_deref(), irs, *listener),
            Self::Computed(_, _) => (room::unity_film(), None),
        }
    }
}

struct Control {
    output: Option<Output>,
    room: ActiveRoom,
    transient: Option<(PathBuf, f32)>,
}

static SHARED: LazyLock<Arc<Shared>> = LazyLock::new(Arc::default);
static CONTROL: LazyLock<Mutex<Control>> = LazyLock::new(|| {
    Mutex::new(Control {
        output: None,
        room: ActiveRoom::Measured {
            irs: room::unity(),
            path: None,
            listener: None,
        },
        transient: None,
    })
});
static FEEDER: LazyLock<Mutex<Feeder>> = LazyLock::new(Mutex::default);
/// The capture side of each lane. Only its own capture thread waits for it.
static TAPS: [Mutex<Option<Tap>>; LANES] = [const { Mutex::new(None) }; LANES];

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Null for success, else the message to show.
fn message(env: &JNIEnv, result: Result<(), String>) -> jstring {
    match result {
        Ok(()) => std::ptr::null_mut(),
        Err(text) => env
            .new_string(text)
            .map_or(std::ptr::null_mut(), |s| s.into_raw()),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_open(
    env: JNIEnv,
    _: JObject,
    private: jboolean,
) -> jstring {
    let mut control = lock(&CONTROL);
    control.output = None;
    if let Some((ref tr_path, mix)) = control.transient {
        if let Ok(tr) = headstage_dsp::TransientResponse::load(tr_path) {
            if let Ok(set) = tr.prepare(room::RATE, mix) {
                drop(SHARED.next_transient.force_push(Box::new(set)));
                SHARED.transient_on.store(mix > 0.0, Relaxed);
            }
        }
    }
    let (film_set, film_turn) = control.room.prepare_film();
    drop(SHARED.next_film.force_push(Box::new(film_set)));
    drop(SHARED.next_film_turn.force_push(film_turn));
    let result = control
        .room
        .prepare()
        .and_then(|set| Output::open(&SHARED, set, private != JNI_FALSE))
        .map(|output| control.output = Some(output));
    message(&env, result)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_close(_: JNIEnv, _: JObject) {
    lock(&CONTROL).output = None;
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_start(env: JNIEnv, _: JObject) -> jstring {
    let result = match &lock(&CONTROL).output {
        Some(output) => output.start(),
        None => Err("audio output is not open".into()),
    };
    message(&env, result)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_pause(_: JNIEnv, _: JObject) {
    if let Some(output) = &lock(&CONTROL).output {
        output.pause();
    }
}

/// A room file, or null for "No room", heard with the ears `ear` (an id of
/// `earList`, null for "Recorded"); `angle` is the speaker angle that the room's
/// JSON file gives, or NaN. On failure the old room stays. Reads files and
/// converts them: call from a background thread.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_setRoom(
    mut env: JNIEnv,
    _: JObject,
    path: JString,
    ear: JString,
    angle: jfloat,
) -> jstring {
    let path: Option<PathBuf> = if path.is_null() {
        None
    } else {
        match env.get_string(&path) {
            Ok(s) => Some(String::from(s).into()),
            Err(e) => return message(&env, Err(e.to_string())),
        }
    };
    let listener = words(&mut env, &ear)
        .and_then(|id| Ear::from_id(&id))
        .map(|ear| Listener { ear, angle });
    while SHARED.retired.pop().is_some() {}
    while SHARED.retired_film.pop().is_some() {}
    while SHARED.retired_turn.pop().is_some() {}
    while SHARED.retired_film_turn.pop().is_some() {}
    let result = room::load(path.as_deref(), listener).and_then(|irs| {
        let turn_opt = room::load_turn(path.as_deref(), &irs, listener);
        let (film_set, film_turn_opt) = room::load_film_for(path.as_deref(), &irs, listener);
        let mut control = lock(&CONTROL);
        drop(SHARED.next_turn.force_push(turn_opt));
        drop(SHARED.next_film_turn.force_push(film_turn_opt));
        if control.output.is_some() {
            drop(SHARED.next.force_push(Box::new(room::prepare(&irs)?)));
            drop(SHARED.next_film.force_push(Box::new(film_set)));
        } else {
            drop(SHARED.next_film.force_push(Box::new(film_set)));
        }
        control.room = ActiveRoom::Measured { irs, path, listener };
        Ok(())
    });
    message(&env, result)
}

/// The ears to choose from, one row each: id, name.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_earList(
    env: JNIEnv,
    _: JObject,
) -> jstring {
    let rows: Vec<String> = Ear::all()
        .map(|ear| format!("{}\t{}", ear.id(), ear.label()))
        .collect();
    string(&env, &rows.join("\n"))
}

/// Whether the room file `name`, with speakers at `angle` degrees, can be heard
/// with other ears.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_earsFit(
    mut env: JNIEnv,
    _: JObject,
    name: JString,
    angle: jfloat,
) -> jboolean {
    let name = words(&mut env, &name).unwrap_or_default();
    jboolean::from(room::exchangeable(&name, angle).is_some())
}

/// Whose work the ears are, then their licences.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_earsAbout(
    env: JNIEnv,
    _: JObject,
) -> jstring {
    string(
        &env,
        &format!("{}\n\n{}", room::CREDIT.trim_end(), room::LICENCES),
    )
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_setBypass(
    _: JNIEnv,
    _: JObject,
    on: jboolean,
) {
    SHARED.bypass.store(on != JNI_FALSE, Relaxed);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_setPreampDb(
    _: JNIEnv,
    _: JObject,
    db: jfloat,
) {
    SHARED.set_preamp_db(db);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_outputTruePeakDb(
    _: JNIEnv,
    _: JObject,
) -> jfloat {
    SHARED.max_true_peak_db()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_outputClipped(
    _: JNIEnv,
    _: JObject,
) -> jboolean {
    jboolean::from(SHARED.output_clipped())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_clearOutputClip(
    _: JNIEnv,
    _: JObject,
) {
    SHARED.clear_output_clip();
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_setHeadTracking(
    _: JNIEnv,
    _: JObject,
    on: jboolean,
) {
    SHARED.set_head_tracking(on != JNI_FALSE);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_setHeadTurn(
    _: JNIEnv,
    _: JObject,
    deg: jfloat,
) {
    SHARED.set_head_turn_deg(deg);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_setPlaying(
    _: JNIEnv,
    _: JObject,
    on: jboolean,
) {
    SHARED.set_playing(on != JNI_FALSE);
}

/// Returns how many samples were taken, or -1 if the format cannot be used.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_push(
    env: JNIEnv,
    _: JObject,
    samples: JFloatArray,
    from: jint,
    count: jint,
    channels: jint,
    rate: jint,
) -> jint {
    let mut block = vec![0.0; count.max(0) as usize];
    if env
        .get_float_array_region(&samples, from, &mut block)
        .is_err()
    {
        return -1;
    }
    SHARED.feeding.store(true, Relaxed);
    lock(&FEEDER)
        .push_with_film(
            &block,
            channels.max(0) as usize,
            rate.max(0) as u32,
            &SHARED.queue,
            &SHARED.film_queue,
            &SHARED.film_mode,
        )
        .map_or(-1, |used| used as jint)
}

/// The source has ended; true once its last samples are queued.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_finish(_: JNIEnv, _: JObject) -> jboolean {
    SHARED.feeding.store(false, Relaxed);
    jboolean::from(lock(&FEEDER).finish(&SHARED.queue))
}

/// Fades out and drops everything queued. Call with no source running.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_flush(_: JNIEnv, _: JObject) {
    SHARED.feeding.store(false, Relaxed);
    lock(&FEEDER).clear();
    SHARED.flush(|| std::thread::sleep(std::time::Duration::from_millis(1)));
}

/// Readies a lane for another app's sound. It stays silent until `laneSound`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_laneOpen(
    env: JNIEnv,
    _: JObject,
    lane: jint,
) -> jstring {
    let i = lane as usize;
    let result = Tap::new(&SHARED.lanes[i]).map(|tap| *lock(&TAPS[i]) = Some(tap));
    message(&env, result)
}

/// Takes interleaved stereo at 48 kHz and returns its largest sample.
/// Allocates nothing.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_lanePush(
    env: JNIEnv,
    _: JObject,
    lane: jint,
    samples: JFloatArray,
    count: jint,
) -> jfloat {
    let i = lane as usize;
    let mut tap = lock(&TAPS[i]);
    let mut block = [0.0; 1024];
    let mut peak = 0.0f32;
    let count = count.max(0) as usize;
    for from in (0..count).step_by(block.len()) {
        let part = &mut block[..(count - from).min(1024)];
        if env
            .get_float_array_region(&samples, from as jint, part)
            .is_err()
        {
            break;
        }
        if let Some(tap) = tap.as_mut() {
            peak = peak.max(tap.push(&SHARED.lanes[i], part));
        }
    }
    peak
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_laneSound(
    _: JNIEnv,
    _: JObject,
    lane: jint,
    on: jboolean,
) {
    SHARED.lanes[lane as usize].sound(on != JNI_FALSE);
}

/// The volume, 0 to 1, that the other app gives its own sound.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_laneLevel(
    _: JNIEnv,
    _: JObject,
    lane: jint,
    level: jfloat,
) {
    SHARED.lanes[lane as usize].set_level(level);
}

/// Frames between a lane's capture and the output buffer.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_laneWaiting(
    _: JNIEnv,
    _: JObject,
    lane: jint,
) -> jint {
    SHARED.lanes[lane as usize].waiting() as jint
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_laneClose(
    _: JNIEnv,
    _: JObject,
    lane: jint,
) {
    let i = lane as usize;
    SHARED.lanes[i].sound(false);
    *lock(&TAPS[i]) = None;
}

/// Frames between the callback and the ear, or 0 without an output.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_outputDelay(
    _: JNIEnv,
    _: JObject,
) -> jint {
    lock(&CONTROL)
        .output
        .as_ref()
        .map_or(0, |o| o.delay() as jint)
}

/// For the recording test: input and output frames since the last call, four
/// samples each. The first call only starts the recording.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_probe(
    env: JNIEnv,
    _: JObject,
    out: JFloatArray,
) -> jint {
    let probe = SHARED.probe.get_or_init(|| ArrayQueue::new(48_000));
    let room = env.get_array_length(&out).unwrap_or(0) as usize / 4;
    let frames: Vec<f32> = std::iter::from_fn(|| probe.pop())
        .take(room)
        .flatten()
        .collect();
    if env.set_float_array_region(&out, 0, &frames).is_err() {
        return 0;
    }
    (frames.len() / 4) as jint
}

/// Whether there is an output. Unlike `stats`, resets nothing.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_isOpen(_: JNIEnv, _: JObject) -> jboolean {
    jboolean::from(lock(&CONTROL).output.is_some())
}

/// Missed deadlines of the open output. Resets nothing.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_xruns(_: JNIEnv, _: JObject) -> jint {
    lock(&CONTROL).output.as_ref().map_or(0, Output::xruns)
}

/// Whether the limiter is turning peaks down now. Resets nothing.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_limiterActive(
    _: JNIEnv,
    _: JObject,
) -> jboolean {
    jboolean::from(SHARED.limiter_active())
}

/// Frames currently buffered inside the lock-free stereo + 7.1 surround DSP queues (resets nothing).
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_queuedFrames(
    _: JNIEnv,
    _: JObject,
) -> jint {
    (SHARED.queue.len() + SHARED.film_queue.len()) as jint
}

/// Frames the limiter has turned down since the app started. Resets nothing.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_limitedFrames(
    _: JNIEnv,
    _: JObject,
) -> jlong {
    SHARED.stats.limited.load(Relaxed) as jlong
}

/// The meters, in the order `Native.kt` names. The "since last read" ones reset.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_stats(
    env: JNIEnv,
    _: JObject,
) -> jlongArray {
    let mut control = lock(&CONTROL);
    while SHARED.retired.pop().is_some() {}
    while SHARED.retired_transient.pop().is_some() {}
    let (open, lost, (xruns, buffer, burst)) = match &mut control.output {
        Some(output) => (1, output.lost(), output.health()),
        None => (0, false, (0, 0, 0)),
    };
    let s = &SHARED.stats;
    let values = [
        s.engine_ns.load(Relaxed) as i64,
        i64::from(s.max_permille.swap(0, Relaxed)),
        s.core_mask.swap(0, Relaxed) as i64,
        i64::from(s.last_core.load(Relaxed)),
        // Was the clipped samples: nothing can clip behind the limiter.
        0,
        s.starved.load(Relaxed) as i64,
        i64::from(xruns),
        i64::from(buffer),
        i64::from(burst),
        i64::from(lost),
        open,
        s.frames.load(Relaxed) as i64,
        SHARED.queue.len() as i64,
    ];
    let Ok(array) = env.new_long_array(values.len() as i32) else {
        return std::ptr::null_mut();
    };
    if env.set_long_array_region(&array, 0, &values).is_err() {
        return std::ptr::null_mut();
    }
    array.into_raw()
}

static EQ: OnceLock<Eq<Source>> = OnceLock::new();

fn eq() -> Result<&'static Eq<Source>, String> {
    EQ.get().ok_or("The headphone list is not open yet.".into())
}

fn string(env: &JNIEnv, text: &str) -> jstring {
    env.new_string(text)
        .map_or(std::ptr::null_mut(), |s| s.into_raw())
}

/// `None` for null.
fn words(env: &mut JNIEnv, text: &JString) -> Option<String> {
    env.get_string(text).ok().map(String::from)
}

/// Once, with the folder for the store. Brings back the last choice and never
/// downloads. The other `eq` functions can be used while this still works.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_eqOpen(
    mut env: JNIEnv,
    _: JObject,
    folder: JString,
    source: JObject,
) -> jstring {
    static OPENING: Mutex<()> = Mutex::new(());
    let _one = lock(&OPENING);
    if EQ.get().is_some() {
        return std::ptr::null_mut();
    }
    let folder = words(&mut env, &folder).unwrap_or_default();
    let result = Source::new(&env, &source)
        .map_err(|e| e.to_string())
        .and_then(|source| Eq::open(folder.into(), source, SHARED.clone()))
        .map(|new| EQ.get_or_init(|| new).resume());
    message(&env, result)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_eqSearch(
    mut env: JNIEnv,
    _: JObject,
    search: JString,
) -> jstring {
    let search = words(&mut env, &search).unwrap_or_default();
    string(&env, &eq().map_or(String::new(), |eq| eq.search(&search)))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_eqTargets(
    mut env: JNIEnv,
    _: JObject,
    path: JString,
) -> jstring {
    let path = words(&mut env, &path);
    let rows = eq().map_or(String::new(), |eq| eq.targets(path.as_deref()));
    string(&env, &rows)
}

/// A null path is "no correction". May download.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_eqChoose(
    mut env: JNIEnv,
    _: JObject,
    path: JString,
    target: JString,
) -> jstring {
    let path = words(&mut env, &path);
    let target = words(&mut env, &target);
    let result = eq().and_then(|eq| eq.choose(path.as_deref(), target.as_deref()));
    message(&env, result)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_eqCompare(
    env: JNIEnv,
    _: JObject,
    on: jboolean,
) -> jstring {
    message(&env, eq().and_then(|eq| eq.compare(on != JNI_FALSE)))
}

/// Bass and treble in steps of half a dB.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_eqTone(
    env: JNIEnv,
    _: JObject,
    bass: jint,
    treble: jint,
) -> jstring {
    message(&env, eq().and_then(|eq| eq.tone(bass, treble)))
}

/// Which headphones and targets are listed. Nothing that is heard changes.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_eqInEar(
    env: JNIEnv,
    _: JObject,
    on: jboolean,
) -> jstring {
    message(&env, eq().and_then(|eq| eq.show_in_ear(on != JNI_FALSE)))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_eqRefresh(
    env: JNIEnv,
    _: JObject,
) -> jstring {
    message(&env, eq().and_then(Eq::refresh))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_eqClear(
    env: JNIEnv,
    _: JObject,
) -> jstring {
    message(&env, eq().and_then(Eq::clear))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_eqImport(
    mut env: JNIEnv,
    _: JObject,
    name: JString,
    rig: JString,
    form: JString,
    csv: JString,
) -> jstring {
    let [name, rig, form, csv] =
        [name, rig, form, csv].map(|text| words(&mut env, &text).unwrap_or_default());
    let result = eq().and_then(|eq| eq.import(&name, &rig, &form, &csv));
    message(&env, result)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_eqForget(
    mut env: JNIEnv,
    _: JObject,
    target: JString,
) -> jstring {
    let target = words(&mut env, &target).unwrap_or_default();
    message(&env, eq().and_then(|eq| eq.forget(&target)))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_eqState(
    env: JNIEnv,
    _: JObject,
) -> jstring {
    string(&env, &eq().map_or(String::new(), Eq::state_row))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_eqCurve(
    env: JNIEnv,
    _: JObject,
) -> jfloatArray {
    let curve = eq().map_or(Vec::new(), Eq::curve);
    let Ok(array) = env.new_float_array(curve.len() as jint) else {
        return std::ptr::null_mut();
    };
    if env.set_float_array_region(&array, 0, &curve).is_err() {
        return std::ptr::null_mut();
    }
    array.into_raw()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_eqAbout(
    env: JNIEnv,
    _: JObject,
) -> jstring {
    string(&env, &eq::about())
}

/// Applies or clears a custom speaker transient response (`.irs` / `.wav`) at 48 kHz with `mix` (`0.0..=1.0`).
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_setTransient(
    mut env: JNIEnv,
    _: JObject,
    path: JString,
    mix: jfloat,
) -> jstring {
    while SHARED.retired_transient.pop().is_some() {}
    let mix = if mix.is_finite() { mix.clamp(0.0, 1.0) } else { 0.0 };
    let path_opt: Option<PathBuf> = words(&mut env, &path).filter(|s| !s.is_empty()).map(PathBuf::from);
    let result = match path_opt {
        None => room::prepare(&room::unity()).map(|set| {
            lock(&CONTROL).transient = None;
            SHARED.transient_on.store(false, Relaxed);
            drop(SHARED.next_transient.force_push(Box::new(set)));
        }),
        Some(p) => headstage_dsp::TransientResponse::load(&p)
            .and_then(|tr| tr.prepare(room::RATE, mix))
            .map(|set| {
                lock(&CONTROL).transient = Some((p, mix));
                SHARED.transient_on.store(mix > 0.0, Relaxed);
                drop(SHARED.next_transient.force_push(Box::new(set)));
            }),
    };
    message(&env, result)
}

/// Renders an adjustable computed studio room at 48 kHz using built-in SADIE II ears.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_setComputedRoom(
    mut env: JNIEnv,
    _: JObject,
    width_m: jfloat,
    depth_m: jfloat,
    distance_m: jfloat,
    decay_s: jfloat,
    ear: JString,
) -> jstring {
    while SHARED.retired.pop().is_some() {}
    let chosen_ear = words(&mut env, &ear).and_then(|id| Ear::from_id(&id));
    let spec = headstage_dsp::RoomSpec {
        width_m,
        depth_m,
        speaker_distance_m: distance_m,
        decay_s,
        ..headstage_dsp::RoomSpec::default()
    }
    .clamp();
    let result = headstage_dsp::render_computed_studio(&spec, chosen_ear, room::RATE).map(|set| {
        let mut control = lock(&CONTROL);
        if control.output.is_some() {
            drop(SHARED.next.force_push(Box::new(set)));
        }
        control.room = ActiveRoom::Computed(spec, chosen_ear);
    });
    message(&env, result)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_safetyNotice(
    env: JNIEnv,
    _: JObject,
) -> jstring {
    string(&env, headstage_dsp::SAFETY_AND_WARRANTY_NOTICE)
}

fn serialize_irs_for_fx(irs: &Irs, src_rate: u32, dst_rate: u32) -> Vec<u8> {
    let resample_if_needed = |v: &[f32]| -> Vec<f32> {
        if v.is_empty() || src_rate == dst_rate {
            v.to_vec()
        } else {
            headstage_dsp::resample::convert(v, src_rate, dst_rate)
        }
    };
    let ll = resample_if_needed(&irs.ll);
    let lr = resample_if_needed(&irs.lr);
    let rl = resample_if_needed(&irs.rl);
    let rr = resample_if_needed(&irs.rr);
    let total_floats = ll.len() + lr.len() + rl.len() + rr.len();
    let mut out = Vec::with_capacity(16 + total_floats * 4);
    for len in [ll.len(), lr.len(), rl.len(), rr.len()] {
        out.extend_from_slice(&(len as u32).to_le_bytes());
    }
    for ch in [&ll, &lr, &rl, &rr] {
        for &x in ch {
            out.extend_from_slice(&x.to_le_bytes());
        }
    }
    out
}

fn to_jbytes(env: &JNIEnv, bytes: &[u8]) -> jbyteArray {
    env.byte_array_from_slice(bytes)
        .map_or(std::ptr::null_mut(), |a| a.into_raw())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_packActiveRoom(
    env: JNIEnv,
    _: JObject,
    sample_rate: jint,
) -> jbyteArray {
    let rate = (sample_rate.max(8_000) as u32).min(192_000);
    let control = lock(&CONTROL);
    let bytes = match &control.room {
        ActiveRoom::Measured { irs, .. } => serialize_irs_for_fx(irs, room::RATE, rate),
        ActiveRoom::Computed(spec, ear) => {
            let Ok(irs) = headstage_dsp::render_computed_studio_irs(spec, *ear, rate) else {
                return std::ptr::null_mut();
            };
            serialize_irs_for_fx(&irs, rate, rate)
        }
    };
    to_jbytes(&env, &bytes)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_packActiveTransient(
    env: JNIEnv,
    _: JObject,
    sample_rate: jint,
) -> jbyteArray {
    let rate = (sample_rate.max(8_000) as u32).min(192_000);
    let transient = lock(&CONTROL).transient.clone();
    let Some((path, mix)) = transient else {
        return std::ptr::null_mut();
    };
    if mix <= 0.0 {
        return std::ptr::null_mut();
    }
    let Ok(tr) = headstage_dsp::TransientResponse::load(&path) else {
        return std::ptr::null_mut();
    };
    let Ok(irs) = tr.prepare_irs(rate, mix) else {
        return std::ptr::null_mut();
    };
    let bytes = serialize_irs_for_fx(&irs, rate, rate);
    to_jbytes(&env, &bytes)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_openheadstage_app_Native_packActiveEq(
    env: JNIEnv,
    _: JObject,
    sample_rate: jint,
) -> jbyteArray {
    let rate = (sample_rate.max(8_000) as f32).min(192_000.0);
    let mut out = Vec::new();
    let Some(profile) = SHARED.active_eq_profile() else {
        out.extend_from_slice(&1.0f32.to_le_bytes());
        return to_jbytes(&env, &out);
    };
    let preamp = 10.0f32.powf(profile.preamp_db.clamp(-60.0, 30.0) / 20.0);
    out.extend_from_slice(&preamp.to_le_bytes());
    for band in profile.bands.iter().take(headstage_eq::MAX_BANDS) {
        if band.gain_db == 0.0 || !band.freq_hz.is_finite() || !band.q.is_finite() || !band.gain_db.is_finite() {
            continue;
        }
        let gain = f64::from(band.gain_db.clamp(-30.0, 30.0));
        let bq_type = match band.kind {
            headstage_eq::FilterKind::Peak => headstage_eq::biquad::Type::PeakingEQ(gain),
            headstage_eq::FilterKind::LowShelf => headstage_eq::biquad::Type::LowShelf(gain),
            headstage_eq::FilterKind::HighShelf => headstage_eq::biquad::Type::HighShelf(gain),
        };
        if let Some(c) = headstage_eq::coefficients(bq_type, band.freq_hz, band.q, rate) {
            for val in [c.b0 as f32, c.b1 as f32, c.b2 as f32, c.a1 as f32, c.a2 as f32] {
                out.extend_from_slice(&val.to_le_bytes());
            }
        }
    }
    to_jbytes(&env, &out)
}
