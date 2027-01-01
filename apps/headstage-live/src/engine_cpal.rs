//! Cross-platform desktop audio engine for macOS (CoreAudio) and Windows (WASAPI).
//!
//! - **macOS (CoreAudio)**: Captures system audio from a virtual loopback input such as
//!   `"BlackHole 2ch"` (or a user-selected input device) and renders through [`Processor`] to the
//!   chosen physical headphones/speakers output. When `"Follow the system"` is active and the OS
//!   default output is itself a virtual cable (so apps play into it), Open Headstage automatically
//!   routes playback to real headphones or built-in speakers to prevent feedback loops.
//! - **Windows (WASAPI)**: Uses native WASAPI loopback capture directly on the system playback
//!   device (no third-party virtual cable driver required!) or a user-chosen input device, and
//!   renders to the chosen headphone output. If capture source and playback output are the exact
//!   same endpoint, `shared.feedback` mutes output cleanly until a distinct headphone output (or
//!   virtual input) is selected.

use crate::dsp::{FILM, Processor, Shared};
use crate::rules::Switch;
use crate::worker::{Job, Kind};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering::{AcqRel, Acquire, Relaxed, Release}};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

pub const SINK: &str = "open_headstage_sink";
pub const FILM_SINK: &str = "open_headstage_films_sink";
const FIRST_WAIT: Duration = Duration::from_secs(2);
const RING_FRAMES: usize = 96_000; // 2 seconds stereo @ 48k

pub enum Command {
    Output(Option<String>),
    Input(Option<String>),
    Quit,
}

pub fn is_ours(name: &str) -> bool {
    name == SINK || name == FILM_SINK
}

pub enum Event {
    Ready(Option<String>),
    FilmRoom(Result<(), String>),
    Closed(Option<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub name: String,
    pub description: String,
}

#[derive(Clone, Default)]
pub struct View {
    pub outputs: Vec<Output>,
    pub inputs: Vec<Output>,
    pub picked: Option<String>,
    pub picked_input: Option<String>,
    pub current: Option<String>,
    pub feedback: bool,
    pub playing: Option<Playing>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Playing {
    pub name: String,
    pub channels: Option<u32>,
}

pub struct Setup {
    pub output: Option<String>,
    pub input: Option<String>,
    pub room: Option<PathBuf>,
    pub film_room: Option<PathBuf>,
    pub first: Option<mpsc::Receiver<()>>,
    pub shared: Arc<Shared>,
    pub films: Arc<Shared<FILM>>,
    pub view: Arc<Mutex<View>>,
    pub switch: Arc<Switch>,
    pub jobs: mpsc::Sender<Job>,
}

/// Lock-free SPSC stereo ring buffer between capture callback and playback callback.
struct StereoRing {
    buf: Box<[[AtomicU32; 2]]>,
    write: AtomicUsize,
    read: AtomicUsize,
}

use std::sync::atomic::AtomicU32;

impl StereoRing {
    fn new(frames: usize) -> Self {
        let cap = frames.next_power_of_two();
        let buf = (0..cap)
            .map(|_| [AtomicU32::new(0), AtomicU32::new(0)])
            .collect::<Vec<_>>()
            .into_boxed_slice();
        Self {
            buf,
            write: AtomicUsize::new(0),
            read: AtomicUsize::new(0),
        }
    }

    fn mask(&self) -> usize {
        self.buf.len() - 1
    }

    fn len(&self) -> usize {
        let w = self.write.load(Acquire);
        let r_idx = self.read.load(Acquire);
        w.wrapping_sub(r_idx)
    }

    fn clear(&self) {
        let w = self.write.load(Acquire);
        self.read.store(w, Release);
    }

    fn push(&self, l: f32, r: f32) {
        let mask = self.mask();
        let w = self.write.load(Relaxed);
        let r_idx = self.read.load(Acquire);
        // Drop oldest half-quantum on overrun so latency never drifts upward over hours.
        let max_fill = (self.buf.len() / 8).max(4096);
        if w.wrapping_sub(r_idx) >= max_fill {
            let _ = self.read.compare_exchange(
                r_idx,
                w.wrapping_sub(max_fill / 2),
                AcqRel,
                Relaxed,
            );
        }
        let slot = &self.buf[w & mask];
        slot[0].store(l.to_bits(), Relaxed);
        slot[1].store(r.to_bits(), Relaxed);
        self.write.store(w.wrapping_add(1), Release);
    }

    fn pop_into(&self, out_l: &mut [f32], out_r: &mut [f32]) -> bool {
        let mask = self.mask();
        let mut r_idx = self.read.load(Relaxed);
        let w = self.write.load(Acquire);
        let avail = w.wrapping_sub(r_idx);
        let mut had_audio = false;
        for (ol, or) in out_l.iter_mut().zip(out_r.iter_mut()) {
            if r_idx != w {
                let slot = &self.buf[r_idx & mask];
                *ol = f32::from_bits(slot[0].load(Relaxed));
                *or = f32::from_bits(slot[1].load(Relaxed));
                if *ol != 0.0 || *or != 0.0 {
                    had_audio = true;
                }
                r_idx = r_idx.wrapping_add(1);
            } else {
                *ol = 0.0;
                *or = 0.0;
            }
        }
        self.read.store(r_idx, Release);
        had_audio || avail > 0
    }
}

fn is_virtual_cable(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low.contains("blackhole")
        || low.contains("soundflower")
        || low.contains("vb-cable")
        || low.contains("cable input")
        || low.contains("cable output")
        || low.contains("loopback")
}

pub fn list_outputs() -> Result<(Vec<Output>, Option<String>), String> {
    let host = cpal::default_host();
    let default_name = host
        .default_output_device()
        .and_then(|d| d.name().ok());
    let devices = host
        .output_devices()
        .map_err(|e| format!("cannot list audio outputs: {e}"))?;
    let mut out = Vec::new();
    for dev in devices {
        if let Ok(name) = dev.name() {
            if !is_ours(&name) {
                out.push(Output {
                    description: name.clone(),
                    name,
                });
            }
        }
    }
    Ok((out, default_name))
}

fn list_capture_devices(host: &cpal::Host) -> Vec<(String, cpal::Device, bool)> {
    let mut list = Vec::new();
    if let Ok(devs) = host.input_devices() {
        for d in devs {
            if let Ok(name) = d.name() {
                list.push((name, d, false));
            }
        }
    }
    #[cfg(target_os = "windows")]
    if let Ok(devs) = host.output_devices() {
        for d in devs {
            if let Ok(name) = d.name() {
                list.push((format!("Loopback: {name}"), d, true));
            }
        }
    }
    list
}

pub fn run(
    setup: Setup,
    commands: mpsc::Receiver<Command>,
    events: &mpsc::Sender<Event>,
) -> Result<(), String> {
    let Setup {
        mut output,
        mut input,
        room,
        film_room,
        first,
        shared,
        films: _,
        view,
        switch,
        jobs,
    } = setup;

    if let Some(first) = first {
        let _ = first.recv_timeout(FIRST_WAIT);
    }

    let mut start_problem = None;
    if let Some(room_path) = room {
        let (tx, rx) = mpsc::channel();
        let _ = jobs.send(Job::Enter(
            Kind::Music,
            Some(room_path),
            Box::new(move |r| {
                let _ = tx.send(r);
            }),
        ));
        if let Ok(Err(e)) = rx.recv_timeout(Duration::from_secs(5)) {
            start_problem = Some(e);
        }
    }
    if let Some(film_path) = film_room {
        let ev = events.clone();
        let _ = jobs.send(Job::Enter(
            Kind::Films,
            Some(film_path),
            Box::new(move |r| {
                let _ = ev.send(Event::FilmRoom(r));
            }),
        ));
    }

    let host = cpal::default_host();
    let ring = Arc::new(StereoRing::new(RING_FRAMES));

    let mut active_streams: Option<(Stream, Stream)> = None;
    let rebuild = |picked_out: &Option<String>,
                   picked_in: &Option<String>,
                   streams: &mut Option<(Stream, Stream)>|
     -> Result<(), String> {
        *streams = None;
        ring.clear();

        let (outputs, default_out) = list_outputs()?;
        let captures = list_capture_devices(&host);
        let input_views: Vec<Output> = captures
            .iter()
            .map(|(n, _, _)| Output {
                name: n.clone(),
                description: n.clone(),
            })
            .collect();

        // Pick output device: explicit user pick -> non-virtual-cable hardware headphone/speaker -> system default.
        let chosen_out_name = picked_out
            .clone()
            .filter(|want| outputs.iter().any(|o| &o.name == want))
            .or_else(|| {
                // Prefer External Headphones first on macOS, else default if non-virtual, else first non-virtual.
                if default_out
                    .as_deref()
                    .is_some_and(|d| !is_virtual_cable(d))
                {
                    return default_out.clone();
                }
                outputs
                    .iter()
                    .find(|o| {
                        let l = o.name.to_ascii_lowercase();
                        l.contains("headphone") && !is_virtual_cable(&o.name)
                    })
                    .or_else(|| outputs.iter().find(|o| !is_virtual_cable(&o.name)))
                    .map(|o| o.name.clone())
                    .or_else(|| default_out.clone())
            });

        // Pick input device: explicit user pick -> virtual cable (BlackHole / VB-Cable) -> Windows loopback on non-target -> default input.
        let chosen_in_idx = picked_in
            .as_ref()
            .and_then(|want| captures.iter().position(|(n, _, _)| n == want))
            .or_else(|| {
                captures
                    .iter()
                    .position(|(n, _, is_loop)| !*is_loop && is_virtual_cable(n))
            })
            .or_else(|| {
                #[cfg(target_os = "windows")]
                {
                    // Prefer loopback on default output if different from chosen headphone output, else any loopback.
                    if let Some(def) = &default_out {
                        let want = format!("Loopback: {def}");
                        if Some(def) != chosen_out_name.as_ref() {
                            if let Some(i) = captures.iter().position(|(n, _, _)| n == &want) {
                                return Some(i);
                            }
                        }
                    }
                    captures.iter().position(|(_, _, is_loop)| *is_loop)
                }
                #[cfg(not(target_os = "windows"))]
                {
                    host.default_input_device()
                        .and_then(|d| d.name().ok())
                        .and_then(|def| captures.iter().position(|(n, _, _)| n == &def))
                }
            });

        let feedback = match (&chosen_out_name, chosen_in_idx) {
            (Some(out_n), Some(in_i)) => {
                let in_n = &captures[in_i].0;
                let stripped = in_n.strip_prefix("Loopback: ").unwrap_or(in_n);
                stripped == out_n
            }
            _ => false,
        };
        shared.feedback.store(feedback, Relaxed);
        switch.set_output(chosen_out_name.clone());

        *view.lock().unwrap_or_else(|e| e.into_inner()) = View {
            outputs,
            inputs: input_views,
            picked: picked_out.clone(),
            picked_input: picked_in.clone(),
            current: chosen_out_name.clone(),
            feedback,
            playing: None,
        };

        let Some(out_name) = chosen_out_name else {
            return Ok(());
        };
        let out_dev = host
            .output_devices()
            .ok()
            .and_then(|mut ds| ds.find(|d| d.name().ok().as_deref() == Some(&out_name)))
            .ok_or_else(|| format!("cannot open output {out_name}"))?;

        let out_supported = out_dev
            .default_output_config()
            .map_err(|e| format!("output config error on {out_name}: {e}"))?;
        let rate = out_supported.sample_rate().0;
        let out_channels = usize::from(out_supported.channels());
        shared.rate.store(rate, Relaxed);
        shared.quantum.store(512, Relaxed);
        shared.reset.store(true, Release);
        let _ = jobs.send(Job::Rate(Kind::Music, rate));

        let out_cfg = StreamConfig {
            channels: out_supported.channels(),
            sample_rate: cpal::SampleRate(rate),
            buffer_size: cpal::BufferSize::Default,
        };

        let in_stream = if let Some(in_idx) = chosen_in_idx {
            let (_, ref in_dev, is_loopback) = captures[in_idx];
            let in_supported = if is_loopback {
                in_dev.default_output_config()
            } else {
                in_dev.default_input_config()
            };
            if let Ok(in_sup) = in_supported {
                let in_rate = in_sup.sample_rate().0;
                let in_ch = usize::from(in_sup.channels()).max(1);
                let in_cfg = StreamConfig {
                    channels: in_sup.channels(),
                    sample_rate: cpal::SampleRate(in_rate),
                    buffer_size: cpal::BufferSize::Default,
                };
                let ring_w = ring.clone();
                build_capture_stream(in_dev, &in_cfg, in_sup.sample_format(), in_ch, in_rate, rate, ring_w).ok()
            } else {
                None
            }
        } else {
            None
        };

        let ring_r = ring.clone();
        let shared_p = shared.clone();
        let out_stream = build_playback_stream(
            &out_dev,
            &out_cfg,
            out_supported.sample_format(),
            out_channels.max(1),
            ring_r,
            shared_p,
        )?;
        let _ = out_stream.play();
        if let Some(ref s) = in_stream {
            let _ = s.play();
            shared.streaming.store(true, Relaxed);
            // Keep both streams alive together; if no input stream, dummy playback still stays alive.
        }
        if let Some(in_s) = in_stream {
            *streams = Some((in_s, out_stream));
        } else {
            // Hold output stream by pairing with a paused/duplicate or storing in Option; wrap cleanly:
            if let Ok(idle_in) = build_silent_keepalive(&out_dev, &out_cfg) {
                *streams = Some((idle_in, out_stream));
            }
        }
        Ok(())
    };

    let first_res = rebuild(&output, &input, &mut active_streams);
    if let Err(e) = first_res {
        start_problem = Some(start_problem.map_or(e.clone(), |p| format!("{p}; {e}")));
    }
    let _ = events.send(Event::Ready(start_problem));

    let mut last_snapshot = list_outputs().ok();
    loop {
        match commands.recv_timeout(Duration::from_millis(1500)) {
            Ok(Command::Output(new_out)) => {
                output = new_out;
                let _ = rebuild(&output, &input, &mut active_streams);
                last_snapshot = list_outputs().ok();
            }
            Ok(Command::Input(new_in)) => {
                input = new_in;
                let _ = rebuild(&output, &input, &mut active_streams);
                last_snapshot = list_outputs().ok();
            }
            Ok(Command::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // Hot-plug watcher for Windows WASAPI & macOS CoreAudio: when USB or Bluetooth
                // headphones are plugged/unplugged or OS default changes, refresh and reconnect.
                if let Ok(now_snap) = list_outputs() {
                    if last_snapshot.as_ref() != Some(&now_snap) {
                        last_snapshot = Some(now_snap);
                        let _ = rebuild(&output, &input, &mut active_streams);
                    }
                }
            }
        }
    }
    shared.streaming.store(false, Relaxed);
    drop(active_streams);
    Ok(())
}

fn build_silent_keepalive(dev: &cpal::Device, cfg: &StreamConfig) -> Result<Stream, String> {
    dev.build_output_stream(
        cfg,
        move |data: &mut [f32], _| data.fill(0.0),
        |_| {},
        None,
    )
    .map_err(|e| e.to_string())
}

/// 4-point Hermite cubic interpolator (`t` in `0.0..=1.0` between `y1` and `y2`).
#[inline]
fn hermite4(y0: f32, y1: f32, y2: f32, y3: f32, t: f32) -> f32 {
    let c0 = y1;
    let c1 = 0.5 * (y2 - y0);
    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    ((c3 * t + c2) * t + c1) * t + c0
}

fn build_capture_stream(
    dev: &cpal::Device,
    cfg: &StreamConfig,
    fmt: SampleFormat,
    channels: usize,
    in_rate: u32,
    out_rate: u32,
    ring: Arc<StereoRing>,
) -> Result<Stream, String> {
    let err_fn = |e| eprintln!("headstage-live capture: {e}");
    let base_step = f64::from(in_rate.max(1)) / f64::from(out_rate.max(1));
    let mut step = base_step;
    let mut phase = 0.0f64;
    let mut hist = [[0.0f32; 4]; 2];
    let mut frames_since_steer = 0usize;
    const TARGET_FILL: f64 = 2048.0;
    const MAX_BEND: f64 = 0.003; // +-0.3% smooth clock-drift servo (inaudible, prevents buffer drops)

    let mut push_frame = move |raw_l: f32, raw_r: f32| {
        let l = if raw_l.is_finite() { raw_l } else { 0.0 };
        let r = if raw_r.is_finite() { raw_r } else { 0.0 };
        hist[0] = [hist[0][1], hist[0][2], hist[0][3], l];
        hist[1] = [hist[1][1], hist[1][2], hist[1][3], r];

        frames_since_steer += 1;
        if frames_since_steer >= 2048 {
            frames_since_steer = 0;
            let fill = ring.len() as f64;
            // If ring has too many samples, increase `step` slightly so fewer output frames are emitted.
            let err = (fill - TARGET_FILL) / (4.0 * f64::from(out_rate.max(8_000)));
            let ratio = (1.0 + err.clamp(-MAX_BEND, MAX_BEND)).clamp(1.0 - MAX_BEND, 1.0 + MAX_BEND);
            step = base_step * ratio;
        }

        while phase < 1.0 {
            let frac = phase as f32;
            let il = hermite4(hist[0][0], hist[0][1], hist[0][2], hist[0][3], frac);
            let ir = hermite4(hist[1][0], hist[1][1], hist[1][2], hist[1][3], frac);
            ring.push(il, ir);
            phase += step;
        }
        phase -= 1.0;
    };

    match fmt {
        SampleFormat::F32 => dev
            .build_input_stream(
                cfg,
                move |data: &[f32], _| {
                    for frame in data.chunks(channels) {
                        let l = frame[0];
                        let r = if channels > 1 { frame[1] } else { l };
                        push_frame(l, r);
                    }
                },
                err_fn,
                None,
            )
            .map_err(|e| e.to_string()),
        SampleFormat::I16 => dev
            .build_input_stream(
                cfg,
                move |data: &[i16], _| {
                    for frame in data.chunks(channels) {
                        let l = f32::from(frame[0]) / 32_768.0;
                        let r = if channels > 1 { f32::from(frame[1]) / 32_768.0 } else { l };
                        push_frame(l, r);
                    }
                },
                err_fn,
                None,
            )
            .map_err(|e| e.to_string()),
        SampleFormat::U16 => dev
            .build_input_stream(
                cfg,
                move |data: &[u16], _| {
                    for frame in data.chunks(channels) {
                        let l = (f32::from(frame[0]) - 32_768.0) / 32_768.0;
                        let r = if channels > 1 {
                            (f32::from(frame[1]) - 32_768.0) / 32_768.0
                        } else {
                            l
                        };
                        push_frame(l, r);
                    }
                },
                err_fn,
                None,
            )
            .map_err(|e| e.to_string()),
        _ => dev
            .build_input_stream(
                cfg,
                move |data: &[f32], _| {
                    for frame in data.chunks(channels) {
                        let l = frame[0];
                        let r = if channels > 1 { frame[1] } else { l };
                        push_frame(l, r);
                    }
                },
                err_fn,
                None,
            )
            .map_err(|e| e.to_string()),
    }
}

fn build_playback_stream(
    dev: &cpal::Device,
    cfg: &StreamConfig,
    fmt: SampleFormat,
    channels: usize,
    ring: Arc<StereoRing>,
    shared: Arc<Shared>,
) -> Result<Stream, String> {
    let err_fn = |e| eprintln!("headstage-live output: {e}");
    let mut proc_rt = Processor::<2>::new(&shared);
    let mut il = [0.0f32; 1024];
    let mut ir = [0.0f32; 1024];
    let mut ol = [0.0f32; 1024];
    let mut or_buf = [0.0f32; 1024];

    match fmt {
        SampleFormat::I16 => dev
            .build_output_stream(
                cfg,
                move |data: &mut [i16], _| {
                    let frames = data.len() / channels;
                    shared.quantum.store(frames as u32, Relaxed);
                    let mut at = 0;
                    while at < frames {
                        let n = 1024.min(frames - at);
                        ring.pop_into(&mut il[..n], &mut ir[..n]);
                        proc_rt.process_with_bass(
                            &shared,
                            [&il[..n], &ir[..n]],
                            &[],
                            [&mut ol[..n], &mut or_buf[..n]],
                        );
                        for i in 0..n {
                            let base = (at + i) * channels;
                            data[base] = (ol[i].clamp(-1.0, 1.0) * 32_767.0) as i16;
                            if channels > 1 {
                                data[base + 1] = (or_buf[i].clamp(-1.0, 1.0) * 32_767.0) as i16;
                            }
                            for c in 2..channels {
                                data[base + c] = 0;
                            }
                        }
                        at += n;
                    }
                },
                err_fn,
                None,
            )
            .map_err(|e| e.to_string()),
        _ => dev
            .build_output_stream(
                cfg,
                move |data: &mut [f32], _| {
                    let frames = data.len() / channels;
                    shared.quantum.store(frames as u32, Relaxed);
                    let mut at = 0;
                    while at < frames {
                        let n = 1024.min(frames - at);
                        ring.pop_into(&mut il[..n], &mut ir[..n]);
                        proc_rt.process_with_bass(
                            &shared,
                            [&il[..n], &ir[..n]],
                            &[],
                            [&mut ol[..n], &mut or_buf[..n]],
                        );
                        for i in 0..n {
                            let base = (at + i) * channels;
                            data[base] = ol[i];
                            if channels > 1 {
                                data[base + 1] = or_buf[i];
                            }
                            for c in 2..channels {
                                data[base + c] = 0.0;
                            }
                        }
                        at += n;
                    }
                },
                err_fn,
                None,
            )
            .map_err(|e| e.to_string()),
    }
}
