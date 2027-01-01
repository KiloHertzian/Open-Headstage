//! A source and a [`Head`] on their own thread.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::head::{Head, HeadSettings, Reading, TurnHandle};
use crate::pose::Pose;

/// How long a source may wait before the angle is worked out again.
const WAIT: Duration = Duration::from_millis(5);

/// Where readings come from.
pub trait Source: Send {
    /// Waits at most about `wait` for readings and hands each one to `each`.
    fn read(&mut self, wait: Duration, each: &mut dyn FnMut(Reading));
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    centre: AtomicBool,
    live: AtomicBool,
    pose: Mutex<Pose>,
}

/// Runs head tracking until it is dropped.
///
/// The sound thread takes a [`TurnHandle`] once and reads from it; the other
/// methods are for the app's screen.
pub struct Tracking {
    shared: Arc<Shared>,
    turn: TurnHandle,
    thread: Option<JoinHandle<()>>,
}

impl Tracking {
    pub fn start(
        mut source: impl Source + 'static,
        settings: HeadSettings,
    ) -> std::io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let mut head = Head::new(settings);
        let turn = head.turn_handle();
        let thread = std::thread::Builder::new()
            .name("head-tracking".into())
            .spawn({
                let shared = Arc::clone(&shared);
                move || {
                    let clock = Instant::now();
                    let seconds = || clock.elapsed().as_secs_f64();
                    while !shared.stop.load(Ordering::Relaxed) {
                        source.read(WAIT, &mut |reading| head.push(reading, seconds()));
                        let now = seconds();
                        if shared.centre.swap(false, Ordering::Relaxed) {
                            head.set_centre(now);
                        }
                        let pose = head.update(now);
                        shared.live.store(head.is_live(now), Ordering::Relaxed);
                        *shared.pose.lock().unwrap_or_else(PoisonError::into_inner) = pose;
                    }
                }
            })?;
        Ok(Self {
            shared,
            turn,
            thread: Some(thread),
        })
    }

    pub fn turn_handle(&self) -> TurnHandle {
        self.turn.clone()
    }

    /// The latest angles, for showing them. Not for the sound thread.
    pub fn pose(&self) -> Pose {
        *self
            .shared
            .pose
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// True while readings are coming in.
    pub fn is_live(&self) -> bool {
        self.shared.live.load(Ordering::Relaxed)
    }

    /// Takes where the head is now as straight ahead.
    pub fn set_centre(&self) {
        self.shared.centre.store(true, Ordering::Relaxed);
    }
}

impl Drop for Tracking {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            // A source that panicked has already stopped.
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::simulated::Simulated;

    #[test]
    fn a_simulated_turn_reaches_the_sound_thread() {
        // Front for the first reading, then 30 degrees to the left.
        let source = Simulated::new(vec![(0.0, 0.0), (0.05, 30.0), (60.0, 30.0)]);
        let tracking = Tracking::start(source, HeadSettings::default()).unwrap();
        let turn = tracking.turn_handle();
        let start = Instant::now();
        while (turn.get() - 30.0).abs() > 0.1 {
            assert!(start.elapsed() < Duration::from_secs(5), "{}", turn.get());
            std::thread::sleep(WAIT);
        }
        assert!(tracking.is_live());
        assert!((tracking.pose().turn - 30.0).abs() < 0.1);

        tracking.set_centre();
        while turn.get().abs() > 0.1 {
            assert!(start.elapsed() < Duration::from_secs(5), "{}", turn.get());
            std::thread::sleep(WAIT);
        }
    }
}
