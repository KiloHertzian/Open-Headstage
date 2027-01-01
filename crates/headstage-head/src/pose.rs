//! Orientations and the three angles of a head.
//!
//! Axes of the head: x forward, y left, z up.

/// A rotation as a quaternion: takes a direction in the head to the same
/// direction in the room.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quat {
    pub w: f32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Quat {
    pub const IDENTITY: Self = Self {
        w: 1.0,
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };

    pub fn new(w: f32, x: f32, y: f32, z: f32) -> Self {
        Self { w, x, y, z }
    }

    /// Tilt first, then nod, then turn (the usual yaw, pitch, roll order).
    pub fn from_angles(turn: f32, nod: f32, tilt: f32) -> Self {
        let half = |degrees: f32| (degrees.to_radians() * 0.5).sin_cos();
        let (sz, cz) = half(turn);
        // A rotation about the left axis lowers the nose: nod up is negative.
        let (sy, cy) = half(-nod);
        let (sx, cx) = half(tilt);
        Self::new(cz, 0.0, 0.0, sz)
            .then_inside(Self::new(cy, 0.0, sy, 0.0))
            .then_inside(Self::new(cx, sx, 0.0, 0.0))
    }

    /// The product `self * other`: `other` in the frame that `self` made.
    pub(crate) fn then_inside(self, o: Self) -> Self {
        Self::new(
            self.w * o.w - self.x * o.x - self.y * o.y - self.z * o.z,
            self.w * o.x + self.x * o.w + self.y * o.z - self.z * o.y,
            self.w * o.y - self.x * o.z + self.y * o.w + self.z * o.x,
            self.w * o.z + self.x * o.y - self.y * o.x + self.z * o.w,
        )
    }

    /// Unit length, or the identity for a quaternion that has no direction.
    pub fn normalized(self) -> Self {
        let length = (self.w * self.w + self.x * self.x + self.y * self.y + self.z * self.z).sqrt();
        if !length.is_finite() || length < 1e-6 {
            return Self::IDENTITY;
        }
        Self::new(
            self.w / length,
            self.x / length,
            self.y / length,
            self.z / length,
        )
    }

    /// Degrees turned to the left from `before` to here: the part of the way
    /// that goes about the vertical. How the tracker is fixed to the head does
    /// not matter, because that cancels out.
    pub(crate) fn turn_since(self, before: Self) -> f32 {
        let back = Self::new(before.w, -before.x, -before.y, -before.z);
        let way = self.then_inside(back);
        wrap(2.0 * way.z.atan2(way.w).to_degrees())
    }
}

/// The head at one moment.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Pose {
    /// Degrees, positive to the left.
    pub turn: f32,
    /// Degrees, positive up.
    pub nod: f32,
    /// Degrees, positive with the right ear down.
    pub tilt: f32,
    /// Seconds, on the clock of whoever made the pose.
    pub time: f64,
}

impl Pose {
    pub fn from_quat(q: Quat, time: f64) -> Self {
        let Quat { w, x, y, z } = q.normalized();
        let turn = (2.0 * (w * z + x * y)).atan2(1.0 - 2.0 * (y * y + z * z));
        let pitch = (2.0 * (w * y - z * x)).clamp(-1.0, 1.0).asin();
        let tilt = (2.0 * (w * x + y * z)).atan2(1.0 - 2.0 * (x * x + y * y));
        Self {
            turn: turn.to_degrees(),
            nod: -pitch.to_degrees(),
            tilt: tilt.to_degrees(),
            time,
        }
    }
}

/// The same angle in -180 (excluded) to 180.
pub(crate) fn wrap(degrees: f32) -> f32 {
    let turned = degrees.rem_euclid(360.0);
    if turned > 180.0 {
        turned - 360.0
    } else {
        turned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    /// Where the head's x axis (forward) points in the room.
    fn x_axis(Quat { w, x, y, z }: Quat) -> [f32; 3] {
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y + w * z),
            2.0 * (x * z - w * y),
        ]
    }

    /// Where the head's y axis (left) points in the room.
    fn y_axis(Quat { w, x, y, z }: Quat) -> [f32; 3] {
        [
            2.0 * (x * y - w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z + w * x),
        ]
    }

    #[test]
    fn angles_come_back_from_the_quaternion() {
        for turn in [-170.0, -90.0, -1.0, 0.0, 30.0, 179.0] {
            for nod in [-60.0, 0.0, 45.0] {
                for tilt in [-40.0, 0.0, 25.0] {
                    let pose = Pose::from_quat(Quat::from_angles(turn, nod, tilt), 2.0);
                    assert!(
                        near(pose.turn, turn) && near(pose.nod, nod) && near(pose.tilt, tilt),
                        "{turn} {nod} {tilt}: {pose:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn turn_left_nod_up_and_right_ear_down_are_positive() {
        // Turned left, the nose points to the left (+y).
        let left = x_axis(Quat::from_angles(90.0, 0.0, 0.0));
        assert!(near(left[1], 1.0), "{left:?}");
        // Nodded up, the nose points up (+z).
        let up = x_axis(Quat::from_angles(0.0, 90.0, 0.0));
        assert!(near(up[2], 1.0), "{up:?}");
        // Right ear down, the left ear (+y) points up.
        let tilted = y_axis(Quat::from_angles(0.0, 0.0, 90.0));
        assert!(near(tilted[2], 1.0), "{tilted:?}");
    }

    #[test]
    fn a_broken_quaternion_reads_as_straight_ahead() {
        let pose = Pose::from_quat(Quat::new(f32::NAN, 0.0, 0.0, 0.0), 0.0);
        assert_eq!((pose.turn, pose.nod, pose.tilt), (0.0, -0.0, 0.0));
    }

    #[test]
    fn angles_wrap_to_half_a_turn_each_way() {
        for (from, to) in [
            (190.0, -170.0),
            (-190.0, 170.0),
            (180.0, 180.0),
            (720.0, 0.0),
        ] {
            assert_eq!(wrap(from), to);
        }
    }
}
