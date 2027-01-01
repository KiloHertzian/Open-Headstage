//! A level over frequency: a measurement or a target.

/// Points of (Hz, dB), in ascending order of frequency.
#[derive(Clone, Debug, PartialEq)]
pub struct Curve {
    pub points: Vec<(f32, f32)>,
}

impl Curve {
    /// The level at `hz`: a straight line between points over a logarithmic frequency axis, and
    /// the first or last level outside them. An empty curve is 0 dB everywhere.
    pub fn value_db(&self, hz: f32) -> f32 {
        let (Some(&first), Some(&last)) = (self.points.first(), self.points.last()) else {
            return 0.0;
        };
        let above = self.points.partition_point(|&(f, _)| f <= hz);
        // Also where `hz` is not a number: nothing is below it then.
        if above == 0 {
            return first.1;
        }
        if above == self.points.len() {
            return last.1;
        }
        let ((f0, v0), (f1, v1)) = (self.points[above - 1], self.points[above]);
        if f0 <= 0.0 {
            return v0;
        }
        let along = (hz / f0).ln() / (f1 / f0).ln();
        v0 + (v1 - v0) * along
    }

    /// The lowest and highest frequency with a point.
    pub(crate) fn range(&self) -> Option<(f32, f32)> {
        Some((self.points.first()?.0, self.points.last()?.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_run_straight_over_log_frequency_and_stay_flat_outside() {
        let curve = Curve {
            points: vec![(100.0, 0.0), (400.0, 6.0)],
        };
        assert_eq!(curve.value_db(10.0), 0.0);
        assert!((curve.value_db(200.0) - 3.0).abs() < 1e-5);
        assert_eq!(curve.value_db(400.0), 6.0);
        assert_eq!(curve.value_db(20_000.0), 6.0);
    }

    #[test]
    fn odd_curves_and_frequencies_do_not_panic() {
        let empty = Curve { points: vec![] };
        assert_eq!(empty.value_db(100.0), 0.0);
        let one = Curve {
            points: vec![(1000.0, 2.0)],
        };
        for hz in [0.0, -1.0, 1000.0, f32::NAN, f32::INFINITY] {
            assert_eq!(one.value_db(hz), 2.0);
        }
    }
}
