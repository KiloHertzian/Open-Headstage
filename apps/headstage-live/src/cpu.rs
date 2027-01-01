//! How much processor time the program uses, from Linux's own accounting.

use std::collections::HashMap;
use std::fs;
use std::time::{Duration, Instant};

/// How often the figures change.
const PERIOD: Duration = Duration::from_secs(1);

/// For each thread: whether it carries sound, and nanoseconds run so far.
type Threads = HashMap<String, (bool, u64)>;

/// Load in percent of one processor core.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Load {
    /// The threads that carry the sound.
    pub sound: f64,
    /// Everything else, mostly drawing the window.
    pub rest: f64,
}

#[derive(Default)]
pub struct Meter {
    last: Option<(Instant, Threads)>,
    load: Option<Load>,
}

impl Meter {
    /// The load over the last second or so; `None` until it is known.
    pub fn load(&mut self) -> Option<Load> {
        #[cfg(not(target_os = "linux"))]
        {
            return None;
        }
        #[cfg(target_os = "linux")]
        {
            let now = Instant::now();
            match &self.last {
                Some((then, _)) if now - *then < PERIOD => return self.load,
                _ => {}
            }
            let threads = threads();
            if let Some((then, before)) = &self.last {
                self.load = Some(between(before, &threads, now - *then));
            }
            self.last = Some((now, threads));
            self.load
        }
    }
}

fn between(before: &Threads, after: &Threads, time: Duration) -> Load {
    let mut load = Load::default();
    for (id, &(sound, ran)) in after {
        let earlier = before.get(id).map_or(0, |t| t.1);
        let percent = ran.saturating_sub(earlier) as f64 * 100.0 / time.as_nanos().max(1) as f64;
        if sound {
            load.sound += percent;
        } else {
            load.rest += percent;
        }
    }
    load
}

#[cfg(target_os = "linux")]
fn threads() -> Threads {
    let Ok(tasks) = fs::read_dir("/proc/self/task") else {
        return HashMap::new();
    };
    tasks
        .flatten()
        .filter_map(|task| {
            let name = fs::read_to_string(task.path().join("comm")).ok()?;
            let stat = fs::read_to_string(task.path().join("schedstat")).ok()?;
            let ran = stat.split_whitespace().next()?.parse().ok()?;
            let id = task.file_name().to_string_lossy().into_owned();
            // PipeWire names its audio threads data-loop.0 and so on.
            Some((id, (name.starts_with("data-loop"), ran)))
        })
        .collect()
}

#[cfg(not(target_os = "linux"))]
fn threads() -> Threads {
    let _ = fs::metadata(".");
    HashMap::new()
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn busy_thread_shows_up_and_sound_is_kept_apart() {
        let before = threads();
        let start = Instant::now();
        let worker = std::thread::Builder::new()
            .name("data-loop.0".into())
            .spawn(move || {
                // Work and not time: other tests may keep the processor busy.
                loop {
                    let stat = fs::read_to_string("/proc/thread-self/schedstat").unwrap();
                    let ran: u64 = stat.split_whitespace().next().unwrap().parse().unwrap();
                    if ran > 100_000_000 {
                        return threads();
                    }
                }
            })
            .unwrap();
        let after = worker.join().unwrap();
        let time = start.elapsed();
        let load = between(&before, &after, time);
        let sound = load.sound / 100.0 * time.as_secs_f64();
        assert!(sound > 0.1 && load.sound < 130.0, "{load:?} in {time:?}");
    }

    #[test]
    fn percent_is_of_one_core() {
        let map = |sound, rest| {
            HashMap::from([
                ("1".to_owned(), (true, sound)),
                ("2".to_owned(), (false, rest)),
            ])
        };
        let load = between(
            &map(0, 5_000_000),
            &map(10_000_000, 25_000_000),
            Duration::from_secs(1),
        );
        assert!((load.sound - 1.0).abs() < 1e-9 && (load.rest - 2.0).abs() < 1e-9);
    }
}
