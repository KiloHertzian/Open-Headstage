//! The AAudio output: shared, power saving, 48 kHz stereo float, media usage.

use crate::mixer::{Mixer, Shared};
use crate::room::RATE;
use headstage_core::FilterSet;
use ndk::audio::{
    AudioAllowedCapturePolicy, AudioCallbackResult, AudioContentType, AudioDirection, AudioFormat,
    AudioPerformanceMode, AudioSharingMode, AudioStream, AudioStreamBuilder, AudioStreamState,
    AudioUsage, Clockid,
};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

/// Sound that waits in the output buffer: 80 ms. Music does not mind the delay,
/// and the processor can rest longer between callbacks.
const BUFFER: i32 = 3840;
/// Room to grow into after missed deadlines.
const CAPACITY: i32 = 3 * BUFFER;

pub struct Output {
    stream: AudioStream,
    /// Set by AAudio when the stream is gone (a route change).
    lost: Arc<AtomicBool>,
    xruns: i32,
    shared: Arc<Shared>,
    /// Frames of delay in the mixer, from its limiter.
    latency: i64,
}

// SAFETY: AAudio stream calls are allowed from any thread. Every call here is
// made under one mutex, and none from a callback.
unsafe impl Send for Output {}

impl Output {
    /// `private` keeps other apps from capturing this output, so that captured
    /// sound cannot come back through one of them.
    pub fn open(shared: &Arc<Shared>, filters: FilterSet, private: bool) -> Result<Self, String> {
        // The new mixer starts in the current room: drop anything in transit.
        drop(shared.next.pop());
        drop(shared.retired.pop());
        shared.new_output();
        let mut mixer = Mixer::new(filters, shared);
        let latency = mixer.latency() as i64;
        let audio = shared.clone();
        let lost = Arc::new(AtomicBool::new(false));
        let gone = lost.clone();
        let fail = |e| format!("audio output: {e}");
        let stream = AudioStreamBuilder::new()
            .map_err(fail)?
            .direction(AudioDirection::Output)
            .sharing_mode(AudioSharingMode::Shared)
            .performance_mode(AudioPerformanceMode::PowerSaving)
            .buffer_capacity_in_frames(CAPACITY)
            .sample_rate(RATE as i32)
            .channel_count(2)
            .format(AudioFormat::PCM_Float)
            .usage(AudioUsage::Media)
            .content_type(AudioContentType::Music)
            .allowed_capture_policy(if private {
                AudioAllowedCapturePolicy::AllowCaptureByNone
            } else {
                AudioAllowedCapturePolicy::AllowCaptureByAll
            })
            .data_callback(Box::new(move |_, data, frames| {
                // SAFETY: AAudio hands over `frames` stereo float frames.
                let out = unsafe {
                    std::slice::from_raw_parts_mut(data.cast::<f32>(), frames.max(0) as usize * 2)
                };
                mixer.render(&audio, out);
                AudioCallbackResult::Continue
            }))
            .error_callback(Box::new(move |_, _| gone.store(true, Relaxed)))
            .open_stream()
            .map_err(fail)?;
        if stream.sample_rate() != RATE as i32
            || stream.channel_count() != 2
            || stream.format() != AudioFormat::PCM_Float
        {
            return Err("this device gave no 48 kHz stereo float output".into());
        }
        // At least two bursts; grown if deadlines are missed.
        let _ = stream.set_buffer_size_in_frames(BUFFER.max(2 * stream.frames_per_burst()));
        Ok(Self {
            stream,
            lost,
            xruns: 0,
            shared: shared.clone(),
            latency,
        })
    }

    pub fn start(&self) -> Result<(), String> {
        self.stream
            .request_start()
            .map_err(|e| format!("audio output: {e}"))
    }

    pub fn pause(&self) {
        self.drain();
        let _ = self.stream.request_pause();
    }

    /// After a pause, waits until the faded end has been heard, 200 ms at most:
    /// stopping sooner would cut the sound that still waits in the buffer.
    fn drain(&self) {
        for _ in 0..40 {
            if self.shared.playing.load(Relaxed)
                || self.lost()
                || self.stream.state() != AudioStreamState::Started
                || self.shared.quiet_frames() >= self.waiting().max(0) as u64
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn lost(&self) -> bool {
        self.lost.load(Relaxed)
    }

    pub fn xruns(&self) -> i32 {
        self.stream.x_run_count()
    }

    /// Frames between the mixer's input and the ear.
    pub fn delay(&self) -> i64 {
        self.waiting() + self.latency
    }

    /// Frames that were handed over and have not been heard yet, by Android's
    /// account; without one, what the buffer holds.
    fn waiting(&self) -> i64 {
        let written = self.stream.frames_written();
        let heard = self.stream.timestamp(Clockid::Monotonic).ok().map(|t| {
            let age = crate::mixer::now_ns(libc::CLOCK_MONOTONIC) as i64 - t.time_nanoseconds;
            t.frame_position + age * i64::from(RATE) / 1_000_000_000
        });
        match heard {
            Some(heard) if (0..i64::from(RATE)).contains(&(written - heard)) => written - heard,
            _ => i64::from(self.stream.buffer_size_in_frames()),
        }
    }

    /// Missed deadlines since opening, buffer and burst in frames.
    pub fn health(&mut self) -> (i32, i32, i32) {
        let (xruns, burst) = (self.stream.x_run_count(), self.stream.frames_per_burst());
        if xruns > self.xruns {
            let size = self.stream.buffer_size_in_frames() + burst;
            let _ = self.stream.set_buffer_size_in_frames(size);
            self.xruns = xruns;
        }
        (xruns, self.stream.buffer_size_in_frames(), burst)
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        // Fades out first, and leaves `playing` as it was for the next output.
        let was = self.shared.playing.swap(false, Relaxed);
        self.drain();
        let _ = self.stream.request_stop();
        if was {
            self.shared.set_playing(true);
        }
    }
}
