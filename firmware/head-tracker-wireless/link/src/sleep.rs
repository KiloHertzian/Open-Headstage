//! When the band goes to sleep, and what wakes it.
//!
//! Awake: it sleeps after ten minutes in which the direction it reads stayed
//! within 6 degrees of one direction and the button was not pressed. A head
//! moves more than that; headphones on a desk drift far less.
//!
//! Asleep: the gyroscope is off. The accelerometer alone shows a change of
//! tilt or a knock.

/// Still for this long: sleep.
pub const STILL_US: u64 = 600_000_000;
/// Cosine of half of 6 degrees: two quaternions closer than this are the same
/// direction. It is above the noise of the sensor's short numbers, up to
/// about 4 degrees when the heading is near 180 degrees.
const SAME: f32 = 0.998_629_5;
/// A change of this much on one axis wakes: 61 mg at ±4 g, a tilt of about
/// 3.5 degrees.
pub const WAKE_STEPS: i32 = 500;

/// Watches the readings while awake.
#[derive(Debug, Clone)]
pub struct Stillness {
    reference: Option<[f32; 4]>,
    since_us: u64,
}

impl Stillness {
    pub const fn new(now_us: u64) -> Self {
        Self {
            reference: None,
            since_us: now_us,
        }
    }

    /// Takes one orientation from the sensor.
    pub fn reading(&mut self, q: [f32; 4], now_us: u64) {
        let Some(reference) = self.reference else {
            // The first direction starts the clock only if nothing has yet.
            self.reference = Some(q);
            return;
        };
        // `q` and `-q` are the same direction.
        let dot: f32 = q.iter().zip(reference).map(|(a, b)| a * b).sum();
        if dot.max(-dot) < SAME {
            self.reference = Some(q);
            self.since_us = now_us;
        }
    }

    /// The button was touched, or the band woke. The direction counts anew.
    pub fn touched(&mut self, now_us: u64) {
        self.reference = None;
        self.since_us = now_us;
    }

    /// The sensor started again and counts directions from a new zero. The
    /// time already spent still keeps.
    pub fn restarted(&mut self) {
        self.reference = None;
    }

    pub fn due(&self, now_us: u64) -> bool {
        now_us.saturating_sub(self.since_us) >= STILL_US
    }
}

/// Watches the accelerometer while asleep.
#[derive(Debug, Clone, Default)]
pub struct Watch {
    reference: Option<[i16; 3]>,
}

impl Watch {
    pub const fn new() -> Self {
        Self { reference: None }
    }

    /// Takes one acceleration. The first is what the others are compared
    /// with. True means wake up.
    pub fn moved(&mut self, a: [i16; 3]) -> bool {
        let reference = *self.reference.get_or_insert(a);
        a.iter()
            .zip(reference)
            .any(|(now, then)| (i32::from(*now) - i32::from(then)).abs() > WAKE_STEPS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A turn about the up axis.
    fn turned(degrees: f32) -> [f32; 4] {
        let half = degrees.to_radians() / 2.0;
        [half.cos(), 0.0, 0.0, half.sin()]
    }

    #[test]
    fn ten_still_minutes_and_not_one_less() {
        let mut still = Stillness::new(0);
        still.reading(turned(10.0), 0);
        // Slow drift, 1 degree in ten minutes, stays still.
        still.reading(turned(11.0), STILL_US - 1);
        assert!(!still.due(STILL_US - 1));
        assert!(still.due(STILL_US));
    }

    #[test]
    fn a_movement_of_the_head_starts_the_ten_minutes_again() {
        let mut still = Stillness::new(0);
        still.reading(turned(0.0), 0);
        still.reading(turned(7.0), 1_000_000);
        assert!(!still.due(STILL_US));
        assert!(still.due(STILL_US + 1_000_000));
    }

    #[test]
    fn many_small_steps_add_up_to_a_movement() {
        let mut still = Stillness::new(0);
        for degree in 0..30u64 {
            still.reading(turned(degree as f32), degree * 1_000_000);
        }
        assert!(!still.due(STILL_US + 20_000_000));
    }

    #[test]
    fn the_sign_of_a_quaternion_is_no_movement() {
        let mut still = Stillness::new(0);
        still.reading(turned(40.0), 0);
        still.reading(turned(40.0).map(|v| -v), 1_000_000);
        assert!(still.due(STILL_US));
    }

    #[test]
    fn the_button_starts_the_time_again_and_a_sensor_restart_does_not() {
        let mut still = Stillness::new(0);
        still.reading(turned(0.0), 0);
        still.restarted();
        still.reading(turned(90.0), 1_000_000);
        assert!(still.due(STILL_US));
        still.touched(STILL_US);
        assert!(!still.due(STILL_US + 1));
    }

    #[test]
    fn a_tilt_or_a_knock_wakes_and_noise_does_not() {
        let mut watch = Watch::new();
        assert!(!watch.moved([0, 0, 8192]));
        assert!(!watch.moved([500, -500, 8192]));
        assert!(watch.moved([501, 0, 8192]));
        assert!(watch.moved([0, 0, -8192]));
        assert!(watch.moved([0, 0, 7600]));
        // Full swing does not overflow.
        let mut watch = Watch::new();
        watch.moved([i16::MIN; 3]);
        assert!(watch.moved([i16::MAX; 3]));
    }
}
