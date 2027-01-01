//! Early sound: the loudspeaker's mirror images behind the walls, floor and ceiling.

use crate::RoomSpec;
use crate::physics::{Physics, SOUND, SURFACES};

/// The two side walls stand this much off the middle, in metres. WHY: with a listener exactly in
/// the middle, both speakers would give the same echoes at the same time.
const OFF_CENTRE: f32 = 0.025;
/// Later images are moved by up to this much per reflection, in metres. WHY: real walls are not
/// flat. Perfect ones would ring at one pitch between each other.
const ROUGHNESS: f32 = 0.05;
/// Height of the ears above the desk.
const ABOVE_DESK: f32 = 0.47;
/// Speakers this near stand behind a desk that reflects fully; from the second distance on,
/// there is no desk between.
const DESK_FROM_TO: [f32; 2] = [1.8, 2.8];
/// Amplitude of the reflection from the desk. It is small and never quite empty.
const DESK_GAIN: f32 = 0.45;
/// Part of the sound to the floor that the desk takes away. It passes in front and beside.
const DESK_COVERS: f32 = 0.25;
/// Below this frequency in Hz, sound bends around the desk.
const DESK_CORNER: f32 = 700.0;

/// One arrival at the listener.
pub(crate) struct Image {
    pub azimuth_deg: f32,
    pub elevation_deg: f32,
    /// After the direct sound, in seconds.
    pub delay: f32,
    /// Distance loss against the direct sound, with the fade to the tail.
    pub gain: f32,
    /// Extra metres of air.
    pub air: f32,
    /// Reflections at each surface.
    pub hits: [u8; SURFACES],
    /// How the loudspeaker faces this path: 1 on its axis, 0 behind it.
    pub facing: f32,
    /// 0 to 1: how much the desk is part of this path.
    pub desk: Desk,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Desk {
    None,
    /// Reflected by the desk.
    Reflects,
    /// Passes the desk on its way to the floor and back; the value is the part that is covered.
    Covers(f32),
}

/// When the mirror images hand over to the tail.
#[derive(Clone, Copy)]
pub(crate) struct Handover {
    /// In seconds after the direct sound.
    pub from: f32,
    pub to: f32,
}

impl Handover {
    pub(crate) fn new(physics: &Physics) -> Self {
        // About when single echoes can no longer be told apart; it grows with the room.
        let to = (0.0035 * physics.volume.sqrt()).clamp(0.025, 0.06);
        Self { from: 0.5 * to, to }
    }

    /// Amplitude left to the mirror images at this time.
    pub(crate) fn images(&self, delay: f32) -> f32 {
        let part = ((delay - self.from) / (self.to - self.from)).clamp(0.0, 1.0);
        (0.5 * std::f32::consts::PI * part).cos()
    }
}

/// The room as seen from the listener at 0: x to the front, y to the left, z up.
struct Bounds {
    low: [f32; 3],
    high: [f32; 3],
}

impl Bounds {
    fn new(spec: &RoomSpec) -> Self {
        let front = spec.front_wall_m();
        let half = 0.5 * spec.width_m;
        Self {
            low: [front - spec.depth_m, -half + OFF_CENTRE, -spec.ear_height_m],
            high: [front, half + OFF_CENTRE, spec.height_m - spec.ear_height_m],
        }
    }

    /// Place of the image number `index` along one axis, and its reflections at the lower and
    /// the higher surface.
    fn mirror(&self, axis: usize, source: f32, index: i32) -> (f32, u8, u8) {
        let (low, high) = (self.low[axis], self.high[axis]);
        let (length, inside) = (high - low, source - low);
        let place = if index % 2 == 0 {
            low + index as f32 * length + inside
        } else {
            low + (index + 1) as f32 * length - inside
        };
        let count = index.unsigned_abs();
        let (more, fewer) = (count.div_ceil(2) as u8, (count / 2) as u8);
        if index > 0 {
            (place, fewer, more)
        } else {
            (place, more, fewer)
        }
    }
}

/// All arrivals up to the handover, the direct sound first. `side` is 1 for the left speaker and
/// -1 for the right one.
pub(crate) fn images(spec: &RoomSpec, side: f32, handover: Handover) -> Vec<Image> {
    let bounds = Bounds::new(spec);
    let direct = spec.speaker_distance_m;
    let angle = spec.speaker_angle_deg.to_radians();
    let source = [direct * angle.cos(), side * direct * angle.sin(), 0.0];
    let farthest = direct + handover.to * SOUND;

    let mut images = vec![Image {
        azimuth_deg: side * spec.speaker_angle_deg,
        elevation_deg: 0.0,
        delay: 0.0,
        gain: 1.0,
        air: 0.0,
        hits: [0; SURFACES],
        facing: 1.0,
        desk: Desk::None,
    }];
    let part = (direct - DESK_FROM_TO[0]) / (DESK_FROM_TO[1] - DESK_FROM_TO[0]);
    let part = part.clamp(0.0, 1.0);
    let covered = 1.0 - part * part * (3.0 - 2.0 * part);

    let mut add = |place: [f32; 3], turned: [bool; 3], hits, desk, gain: f32| {
        let distance = length(&place);
        let delay = (distance - direct) / SOUND;
        let gain = gain * direct / distance * handover.images(delay);
        if distance >= farthest || gain <= 0.0 {
            return;
        }
        // Where the sound left the real loudspeaker, against where that points: at the listener.
        let facing: f32 = (0..3)
            .map(|i| if turned[i] { -place[i] } else { place[i] } * source[i])
            .sum::<f32>()
            / (distance * direct);
        images.push(Image {
            azimuth_deg: place[1].atan2(place[0]).to_degrees(),
            elevation_deg: (place[2] / distance).clamp(-1.0, 1.0).asin().to_degrees(),
            delay,
            gain,
            air: distance - direct,
            hits,
            facing: 0.5 + 0.5 * facing.clamp(-1.0, 1.0),
            desk,
        });
    };

    if covered > 0.0 {
        let place = [
            source[0],
            source[1],
            -2.0 * ABOVE_DESK.min(0.6 * spec.ear_height_m),
        ];
        let gain = DESK_GAIN * covered;
        add(
            place,
            [false, false, true],
            [0; SURFACES],
            Desk::Reflects,
            gain,
        );
    }
    let most: [i32; 3] =
        std::array::from_fn(|i| (farthest / (bounds.high[i] - bounds.low[i])).ceil() as i32 + 1);
    for ix in -most[0]..=most[0] {
        let (x, back, front) = bounds.mirror(0, source[0], ix);
        for iy in -most[1]..=most[1] {
            let (y, right, left) = bounds.mirror(1, source[1], iy);
            if x * x + y * y >= farthest * farthest {
                continue;
            }
            for iz in -most[2]..=most[2] {
                let order = ix.abs() + iy.abs() + iz.abs();
                if order == 0 {
                    continue;
                }
                let (z, floor, ceiling) = bounds.mirror(2, source[2], iz);
                let mut place = [x, y, z];
                // First reflections stay exact.
                let rough = ROUGHNESS * ((order - 1) as f32).sqrt();
                for (axis, value) in place.iter_mut().enumerate() {
                    *value += rough * irregular(ix, iy, iz, axis);
                }
                let turned = [ix, iy, iz].map(|i| i % 2 != 0);
                let hits = [right, left, back, front, floor, ceiling];
                let desk = if iz == -1 && ix == 0 && iy == 0 && covered > 0.0 {
                    Desk::Covers(covered)
                } else {
                    Desk::None
                };
                add(place, turned, hits, desk, 1.0);
            }
        }
    }
    images
}

/// Natural logarithm of what the desk does to the amplitude of a path that it is part of.
pub(crate) fn desk_log_gain(desk: Desk, hz: f32) -> f32 {
    let ratio = (hz / DESK_CORNER).powi(2);
    let above = ratio / (1.0 + ratio);
    match desk {
        Desk::None => 0.0,
        Desk::Reflects => 0.5 * above.max(0.002).ln(),
        Desk::Covers(part) => (1.0 - DESK_COVERS * part * above).ln(),
    }
}

fn length(v: &[f32; 3]) -> f32 {
    v.iter().map(|x| x * x).sum::<f32>().sqrt()
}

/// A fixed value between -1 and 1 for each image and axis.
fn irregular(ix: i32, iy: i32, iz: i32, axis: usize) -> f32 {
    let key = [ix, iy, iz, axis as i32]
        .iter()
        .fold(0u64, |key, &i| (key << 16) | u64::from(i as u16));
    crate::dsp::Random::new(key).uniform()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn early(spec: &RoomSpec, side: f32) -> Vec<Image> {
        images(
            spec,
            side,
            Handover {
                from: 0.04,
                to: 0.05,
            },
        )
    }

    fn single(images: &[Image], surface: usize) -> &Image {
        images
            .iter()
            .find(|i| i.hits.iter().sum::<u8>() == 1 && i.hits[surface] == 1)
            .unwrap()
    }

    /// The first reflections against geometry done by hand.
    #[test]
    fn first_reflections_are_exact() {
        let spec = RoomSpec {
            width_m: 5.0,
            depth_m: 6.0,
            height_m: 2.6,
            ear_height_m: 1.2,
            speaker_angle_deg: 30.0,
            speaker_distance_m: 2.0,
            ..RoomSpec::default()
        }
        .clamp();
        let left = early(&spec, 1.0);
        let floor = single(&left, 4);
        let path = (2.0f32 * 2.0 + 2.4 * 2.4).sqrt();
        assert!((floor.delay - (path - 2.0) / SOUND).abs() < 1e-6);
        assert!((floor.gain - 2.0 / path).abs() < 1e-6);
        assert!((floor.azimuth_deg - 30.0).abs() < 1e-3);
        assert!((floor.elevation_deg + (2.4f32 / 2.0).atan().to_degrees()).abs() < 1e-3);

        let ceiling = single(&left, 5);
        assert!((ceiling.elevation_deg - (2.8f32 / 2.0).atan().to_degrees()).abs() < 1e-3);

        // The left wall is 2.5 m away, give or take the irregularity.
        let wall = single(&left, 1);
        let (x, y) = (2.0 * 30f32.to_radians().cos(), 2.0 * 2.5 - 1.0);
        let path = x.hypot(y);
        assert!((wall.delay * SOUND - (path - 2.0)).abs() < 0.06);
        assert!((wall.azimuth_deg - y.atan2(x).to_degrees()).abs() < 0.5);

        // The wall behind the speaker is heard from the front, but the speaker turns its back.
        let front = single(&left, 3);
        assert!(front.azimuth_deg > 0.0 && front.azimuth_deg < 30.0);
        assert!(front.facing < 0.2);
    }

    #[test]
    fn the_two_speakers_are_not_mirror_images() {
        let spec = RoomSpec::default();
        let (left, right) = (early(&spec, 1.0), early(&spec, -1.0));
        assert_eq!(left[0].delay, right[0].delay);
        let (a, b) = (single(&left, 1), single(&right, 0));
        assert!((a.delay - b.delay).abs() > 5e-5);
    }

    /// The images must be as many and as strong as theory says, or the tail would not fit.
    #[test]
    fn energy_fits_the_volume() {
        let spec = RoomSpec {
            speaker_distance_m: 1.5,
            ..RoomSpec::default()
        }
        .clamp();
        let volume = spec.width_m * spec.depth_m * spec.height_m;
        let mut got = 0.0;
        for side in [1.0, -1.0] {
            let all = images(
                &spec,
                side,
                Handover {
                    from: 0.08,
                    to: 0.081,
                },
            );
            got += all
                .iter()
                .filter(|i| i.delay > 0.03 && i.delay < 0.08)
                .map(|i| i.gain * i.gain)
                .sum::<f32>()
                / 2.0;
        }
        let want = 4.0 * std::f32::consts::PI * SOUND * 1.5 * 1.5 / volume * 0.05;
        assert!((got / want - 1.0).abs() < 0.1, "{got} not {want}");
    }
}
