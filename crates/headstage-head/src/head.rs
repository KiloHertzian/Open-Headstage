//! From readings to the angle the sound thread uses.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::pose::{Pose, Quat, wrap};

/// Readings older than this are gone: ease back to the front.
const LOST_AFTER: f64 = 0.5;
/// How long the way back to the front takes.
const TO_FRONT: f64 = 1.0;
/// How long it takes to move over to readings that come back.
const RETURN: f64 = 0.5;
/// How long a new centre takes, so that nothing clicks.
const RECENTRE: f64 = 0.2;
/// Below this speed, in degrees a second, the head counts as nearly still.
const STILL: f32 = 5.0;
/// Time constant of the measured turning speed, in seconds.
const SPEED_SMOOTHING: f32 = 0.02;

/// One orientation from a source.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    pub orientation: Quat,
    /// Seconds on the source's own clock, for the turning speed.
    pub time: f64,
    /// Take this orientation as the new front (a button, a restarted tracker).
    pub recentre: bool,
    /// The sensor began a new count of directions: go on from the last turn.
    pub restarted: bool,
    /// The source has its own centre and gives the angles of the head itself
    /// (opentrack): straight ahead is the identity, not the first reading.
    pub centred: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeadSettings {
    /// Slow pull to centre, in degrees a second (0 = off, at most 10). Only
    /// works while the head is nearly still. For long sessions with a tracker
    /// that drifts.
    pub pull: f32,
    /// Smoothing, as the delay it adds to a steady turn in milliseconds (at
    /// most 5).
    pub smoothing_ms: f32,
    /// Look ahead by this much, from the turning speed (0 = off, at most 30
    /// milliseconds).
    pub prediction_ms: f32,
}

impl Default for HeadSettings {
    fn default() -> Self {
        Self {
            pull: 0.0,
            smoothing_ms: 3.0,
            prediction_ms: 0.0,
        }
    }
}

impl HeadSettings {
    fn within_limits(self) -> Self {
        // `max` first: it also turns NaN into 0.
        let limit = |value: f32, most: f32| value.max(0.0).min(most);
        Self {
            pull: limit(self.pull, 10.0),
            smoothing_ms: limit(self.smoothing_ms, 5.0),
            prediction_ms: limit(self.prediction_ms, 30.0),
        }
    }
}

/// The latest turn, for the sound thread: reading it takes no lock and never
/// waits.
#[derive(Debug, Clone, Default)]
pub struct TurnHandle(Arc<AtomicU32>);

impl TurnHandle {
    /// Degrees, positive to the left, -180 to 180.
    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }

    fn set(&self, degrees: f32) {
        self.0.store(degrees.to_bits(), Ordering::Relaxed);
    }
}

/// What "straight ahead" was when the centre was set.
#[derive(Debug, Clone, Copy)]
struct Centre {
    pose: Pose,
    /// An orientation and the turn it stands for: the centre itself and 0,
    /// until the sensor starts again.
    known: (Quat, f32),
}

/// Smooth step from 0 to 1.
fn ease(t: f64) -> f32 {
    let t = t.clamp(0.0, 1.0) as f32;
    t * t * (3.0 - 2.0 * t)
}

/// Turns readings into the angle for the sound.
///
/// Give it every reading with [`push`](Head::push) and call
/// [`update`](Head::update) every few milliseconds, also when nothing comes
/// in. `now` is any clock in seconds that never goes back.
#[derive(Debug)]
pub struct Head {
    settings: HeadSettings,
    centre: Option<Centre>,
    orientation: Quat,
    /// Time of the last reading on the source's clock.
    source_time: f64,
    /// When the last reading arrived.
    arrived: Option<f64>,
    /// Turn since the centre, before pull and smoothing.
    raw: f32,
    /// How far the slow pull has moved the centre.
    pulled: f32,
    smoothed: f32,
    /// Turning speed in degrees a second.
    speed: f32,
    nod: f32,
    tilt: f32,
    /// A move from an old angle to the live one: from, start, length.
    blend: Option<(f32, f64, f64)>,
    out: f32,
    handle: TurnHandle,
}

impl Head {
    pub fn new(settings: HeadSettings) -> Self {
        Self {
            settings: settings.within_limits(),
            centre: None,
            orientation: Quat::IDENTITY,
            source_time: 0.0,
            arrived: None,
            raw: 0.0,
            pulled: 0.0,
            smoothed: 0.0,
            speed: 0.0,
            nod: 0.0,
            tilt: 0.0,
            blend: None,
            out: 0.0,
            handle: TurnHandle::default(),
        }
    }

    pub fn set_settings(&mut self, settings: HeadSettings) {
        self.settings = settings.within_limits();
    }

    pub fn turn_handle(&self) -> TurnHandle {
        self.handle.clone()
    }

    /// True while readings are coming in.
    pub fn is_live(&self, now: f64) -> bool {
        self.arrived.is_some_and(|at| now - at <= LOST_AFTER)
    }

    /// Takes where the head is now as straight ahead.
    pub fn set_centre(&mut self, now: f64) {
        if self.arrived.is_some() {
            self.centre_on(self.orientation, now);
        }
    }

    fn centre_on(&mut self, q: Quat, now: f64) {
        self.centre = Some(Centre {
            pose: Pose::from_quat(q, 0.0),
            known: (q, 0.0),
        });
        self.blend = Some((self.out, now, RECENTRE));
        (self.raw, self.pulled, self.smoothed, self.speed) = (0.0, 0.0, 0.0, 0.0);
        (self.nod, self.tilt) = (0.0, 0.0);
    }

    pub fn push(&mut self, reading: Reading, now: f64) {
        let first = self.arrived.is_none();
        let returning = !first && !self.is_live(now);
        let step = (reading.time - self.source_time) as f32;
        self.orientation = reading.orientation.normalized();
        self.source_time = reading.time;
        self.arrived = Some(now);

        // After a pause the head may be anywhere.
        let lost = reading.restarted && returning;
        if reading.recentre || lost || self.centre.is_none() {
            let front = if reading.centred && !reading.recentre {
                Quat::IDENTITY
            } else {
                self.orientation
            };
            self.centre_on(front, now);
        }
        let Some(centre) = &mut self.centre else {
            return;
        };
        if reading.restarted {
            centre.known = (self.orientation, self.raw);
        }

        let pose = Pose::from_quat(self.orientation, 0.0);
        (self.nod, self.tilt) = (
            pose.nod - centre.pose.nod,
            wrap(pose.tilt - centre.pose.tilt),
        );
        let raw = if reading.centred {
            wrap(pose.turn - centre.pose.turn)
        } else {
            let (orientation, turn) = centre.known;
            wrap(turn + self.orientation.turn_since(orientation))
        };
        let turned = wrap(raw - self.raw);
        self.raw = raw;

        // The first reading, or the first after a pause: nothing to smooth.
        if first || returning || !(0.0..0.1).contains(&step) {
            self.smoothed = wrap(raw - self.pulled);
            self.speed = 0.0;
            if returning {
                self.blend = Some((self.out, now, RETURN));
            }
            return;
        }
        if step <= 0.0 {
            return;
        }

        self.speed += step / (SPEED_SMOOTHING + step) * (turned / step - self.speed);
        if self.speed.abs() < STILL {
            let most = self.settings.pull * step;
            self.pulled = wrap(self.pulled + wrap(raw - self.pulled).clamp(-most, most));
        }
        let target = wrap(raw - self.pulled);
        let delay = self.settings.smoothing_ms * 0.001;
        self.smoothed = wrap(self.smoothed + step / (delay + step) * wrap(target - self.smoothed));
    }

    /// Works out the angle for this moment and hands it to the sound thread.
    pub fn update(&mut self, now: f64) -> Pose {
        let ahead = self.speed * self.settings.prediction_ms * 0.001;
        let mut turn = wrap(self.smoothed + ahead);
        if let Some((from, start, length)) = self.blend {
            let t = (now - start) / length;
            turn = wrap(from + wrap(turn - from) * ease(t));
            if t >= 1.0 {
                self.blend = None;
            }
        }
        // How much of the angle is left while the way goes back to the front.
        let left = match self.arrived {
            Some(at) => 1.0 - ease((now - at - LOST_AFTER) / TO_FRONT),
            None => 0.0,
        };
        self.out = turn * left;
        self.handle.set(self.out);
        Pose {
            turn: self.out,
            nod: self.nod * left,
            tilt: self.tilt * left,
            time: now,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 480 readings a second, like the tracker.
    const STEP: f64 = 1.0 / 480.0;

    struct Run {
        head: Head,
        now: f64,
    }

    impl Run {
        fn new(settings: HeadSettings) -> Self {
            Self {
                head: Head::new(settings),
                now: 10.0,
            }
        }

        /// Readings for `seconds`, the turn given by `turn(seconds)`.
        fn turn(&mut self, seconds: f64, turn: impl Fn(f64) -> f32) -> f32 {
            let start = self.now;
            let mut out = 0.0;
            for i in 1..=(seconds / STEP).round() as u32 {
                self.now = start + f64::from(i) * STEP;
                let q = Quat::from_angles(turn(f64::from(i) * STEP), 0.0, 0.0);
                self.head.push(reading(q, self.now), self.now);
                out = self.head.update(self.now).turn;
            }
            out
        }

        /// No readings for `seconds`; returns the largest change between two
        /// updates and the last angle.
        fn silence(&mut self, seconds: f64) -> (f32, f32) {
            let start = self.now;
            let mut last = self.head.turn_handle().get();
            let mut most = 0.0f32;
            for i in 1..=(seconds / STEP).round() as u32 {
                self.now = start + f64::from(i) * STEP;
                let out = self.head.update(self.now).turn;
                most = most.max(wrap(out - last).abs());
                last = out;
            }
            (most, last)
        }
    }

    fn reading(orientation: Quat, time: f64) -> Reading {
        Reading {
            orientation,
            time,
            recentre: false,
            restarted: false,
            centred: false,
        }
    }

    #[test]
    fn the_first_reading_is_the_front() {
        let mut run = Run::new(HeadSettings::default());
        assert_eq!(run.turn(0.1, |_| 137.0), 0.0);
        let out = run.turn(0.5, |_| 167.0);
        assert!((out - 30.0).abs() < 0.01, "{out}");
        assert_eq!(out, run.head.turn_handle().get());
    }

    #[test]
    fn a_turn_across_the_back_stays_small() {
        let mut run = Run::new(HeadSettings::default());
        run.turn(0.1, |_| 170.0);
        let out = run.turn(0.5, |_| -170.0);
        assert!((out - 20.0).abs() < 0.01, "{out}");
    }

    #[test]
    fn a_new_centre_comes_without_a_jump() {
        let mut run = Run::new(HeadSettings::default());
        run.turn(0.1, |_| 0.0);
        run.turn(0.5, |_| 40.0);
        run.head.set_centre(run.now);
        let mut last = 40.0;
        for _ in 0..200 {
            let out = run.turn(STEP, |_| 40.0);
            assert!((out - last).abs() < 1.0, "{last} to {out}");
            last = out;
        }
        assert!(last.abs() < 0.01, "{last}");
    }

    #[test]
    fn smoothing_adds_only_a_few_milliseconds() {
        let speed = 100.0;
        let mut run = Run::new(HeadSettings::default());
        run.turn(0.05, |_| 0.0);
        let out = run.turn(0.5, |t| speed * t as f32);
        let behind_ms = (speed * 0.5 - out) / speed * 1000.0;
        assert!((2.0..=3.5).contains(&behind_ms), "{behind_ms} ms");
    }

    #[test]
    fn prediction_is_off_unless_asked_for_and_stops_at_30_ms() {
        let speed = 100.0;
        let ahead_of_the_head = |prediction_ms| {
            let mut run = Run::new(HeadSettings {
                prediction_ms,
                smoothing_ms: 0.0,
                ..HeadSettings::default()
            });
            run.turn(0.05, |_| 0.0);
            let out = run.turn(0.5, |t| speed * t as f32);
            (out - speed * 0.5) / speed * 1000.0
        };
        assert!(ahead_of_the_head(HeadSettings::default().prediction_ms).abs() < 0.2);
        assert!((ahead_of_the_head(20.0) - 20.0).abs() < 0.5);
        assert!((ahead_of_the_head(500.0) - 30.0).abs() < 0.5);
    }

    #[test]
    fn readings_that_stop_ease_back_to_the_front() {
        let mut run = Run::new(HeadSettings::default());
        run.turn(0.1, |_| 0.0);
        run.turn(0.5, |_| 60.0);
        // Half a second of nothing changes nothing.
        let (most, out) = run.silence(0.49);
        assert!(most < 0.001 && (out - 60.0).abs() < 0.01, "{most} {out}");
        // Then one second back to the front, in small steps.
        let (most, out) = run.silence(0.5);
        assert!(most < 0.25 && (out - 30.0).abs() < 1.0, "{most} {out}");
        let (most, out) = run.silence(0.6);
        assert!(most < 0.25 && out == 0.0, "{most} {out}");
        assert!(!run.head.is_live(run.now));
    }

    #[test]
    fn readings_that_come_back_do_so_without_a_jump() {
        for pause in [0.8, 3.0] {
            let mut run = Run::new(HeadSettings::default());
            run.turn(0.1, |_| 0.0);
            run.turn(0.5, |_| 60.0);
            let (_, mut last) = run.silence(pause);
            for _ in 0..300 {
                let out = run.turn(STEP, |_| 60.0);
                assert!((out - last).abs() < 1.0, "{last} to {out}");
                last = out;
            }
            assert!((last - 60.0).abs() < 0.01, "{last}");
        }
    }

    #[test]
    fn slow_pull_works_only_while_the_head_is_still() {
        let settings = HeadSettings {
            pull: 2.0,
            smoothing_ms: 0.0,
            ..HeadSettings::default()
        };
        let mut run = Run::new(settings);
        run.turn(0.1, |_| 0.0);
        // A turn at 100 degrees a second: nothing is pulled.
        let out = run.turn(0.3, |t| 100.0 * t as f32);
        assert!((out - 30.0).abs() < 0.3, "{out}");
        // Then 5 seconds still at 30 degrees: 2 degrees a second come off.
        let out = run.turn(5.0, |_| 30.0);
        assert!((out - 20.0).abs() < 0.5, "{out}");
        // It stops at the front.
        let out = run.turn(20.0, |_| 30.0);
        assert!(out.abs() < 0.01, "{out}");
    }

    #[test]
    fn without_pull_the_angle_holds() {
        let mut run = Run::new(HeadSettings::default());
        run.turn(0.1, |_| 0.0);
        let out = run.turn(30.0, |_| 30.0);
        assert!((out - 30.0).abs() < 0.01, "{out}");
    }

    #[test]
    fn the_turn_is_right_however_the_tracker_sits() {
        // Fixed rotations of the board against the head: lying flat, turned a
        // quarter or half, or standing on its side.
        let mounts = [
            Quat::IDENTITY,
            Quat::from_angles(90.0, 0.0, 0.0),
            Quat::from_angles(180.0, 0.0, 0.0),
            Quat::from_angles(0.0, 90.0, 0.0),
            Quat::from_angles(0.0, 0.0, 90.0),
            Quat::from_angles(33.0, 0.0, 0.0),
            Quat::from_angles(-120.0, 25.0, 40.0),
        ];
        for mount in mounts {
            let mut head = Head::new(HeadSettings {
                smoothing_ms: 0.0,
                ..HeadSettings::default()
            });
            let at = |turn, nod, tilt| Quat::from_angles(turn, nod, tilt).then_inside(mount);
            head.push(reading(at(50.0, 0.0, 0.0), 0.0), 0.0);
            // Nodding or tilting on the way changes nothing.
            let poses = [(0.0, 0.0), (40.0, 0.0), (-40.0, 0.0), (0.0, 30.0)];
            for (i, (nod, tilt)) in (1u8..).zip(poses) {
                let now = 0.4 + 0.01 * f64::from(i);
                head.push(reading(at(85.0, nod, tilt), now), now);
                let out = head.update(now).turn;
                assert!((out - 35.0).abs() < 0.01, "{mount:?} {nod} {tilt}: {out}");
            }
        }
    }

    #[test]
    fn a_source_with_its_own_centre_keeps_it() {
        let mut head = Head::new(HeadSettings::default());
        head.push(
            Reading {
                centred: true,
                ..reading(Quat::from_angles(25.0, 30.0, 20.0), 0.0)
            },
            0.0,
        );
        let out = head.update(1.0 / 3.0).turn;
        assert!((out - 25.0).abs() < 0.01, "{out}");
    }

    #[test]
    fn wild_settings_are_brought_within_limits() {
        let head = Head::new(HeadSettings {
            pull: f32::NAN,
            smoothing_ms: -4.0,
            prediction_ms: f32::INFINITY,
        });
        assert_eq!(
            head.settings,
            HeadSettings {
                pull: 0.0,
                smoothing_ms: 0.0,
                prediction_ms: 30.0
            }
        );
    }
}
