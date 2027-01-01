//! What the room is made of: decay, absorption, scattering, and how a loudspeaker radiates.
//!
//! All tables hold one value per octave, 63 Hz to 16 kHz.

use crate::RoomSpec;
use crate::dsp::{BANDS, Curve};

/// Speed of sound in m/s at 20 degrees.
pub(crate) const SOUND: f32 = 343.0;

/// Loss in air in dB per metre. The decay asked for includes it.
const AIR: Curve = [0.0, 0.0, 0.001, 0.002, 0.005, 0.01, 0.03, 0.1, 0.33];
/// Decay time against that of the middle octaves. Walls absorb less bass, air takes the highest
/// treble.
const DECAY: Curve = [1.15, 1.05, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.85];
/// The air causes at most this part of the decay.
const MOST_AIR: f32 = 0.6;
/// Part of the energy that a reflection scatters instead of mirroring.
const SCATTER: Curve = [0.1, 0.12, 0.18, 0.28, 0.38, 0.45, 0.5, 0.55, 0.6];
/// Amplitude that a loudspeaker sends to its sides, against 1 on its axis.
const TO_THE_SIDE: Curve = [0.9, 0.8, 0.6, 0.4, 0.3, 0.24, 0.2, 0.17, 0.15];
/// Exponent of the beam on top of that: higher is narrower.
const BEAM: Curve = [1.0, 1.0, 1.0, 1.5, 2.0, 2.4, 3.0, 4.0, 5.5];

/// Surfaces in the order used everywhere: right, left, back, front, floor, ceiling.
pub(crate) const SURFACES: usize = 6;
/// Absorption against the room's mean. The sides differ, as they do in real rooms.
const MATERIAL: [Curve; SURFACES] = [
    [1.0, 1.0, 1.0, 1.05, 1.05, 1.05, 1.05, 1.05, 1.05],
    [1.0, 1.0, 1.0, 1.15, 1.15, 1.15, 1.15, 1.15, 1.15],
    [1.1, 1.1, 1.2, 1.35, 1.35, 1.35, 1.3, 1.3, 1.3],
    [1.2, 1.1, 1.0, 0.9, 0.9, 0.9, 0.9, 0.9, 0.9],
    [0.6, 0.6, 0.7, 0.9, 1.1, 1.2, 1.3, 1.35, 1.35],
    [1.1, 1.1, 1.2, 1.15, 1.1, 1.1, 1.1, 1.1, 1.1],
];
/// No surface absorbs more than this.
const MOST: f32 = 0.95;

pub(crate) struct Physics {
    /// Decay time (60 dB) in seconds, from the walls and the air together.
    pub decay: Curve,
    /// Natural logarithm of the amplitude that each surface reflects, scattering not included.
    pub reflection: [Curve; SURFACES],
    /// The same for the part that is not scattered, for any surface.
    pub mirrored: Curve,
    /// The same per metre of air.
    pub air: Curve,
    /// Reflections per second, on average.
    pub bounces: f32,
    pub volume: f32,
}

impl Physics {
    /// `spec` must be within its safe ranges.
    pub(crate) fn new(spec: &RoomSpec) -> Self {
        let (w, d, h) = (spec.width_m, spec.depth_m, spec.height_m);
        let volume = w * d * h;
        let areas = [d * h, d * h, w * h, w * h, w * d, w * d];
        let area: f32 = areas.iter().sum();

        let mut decay = [0.0; BANDS];
        let mut air = [0.0; BANDS];
        let mut reflection = [[0.0; BANDS]; SURFACES];
        for band in 0..BANDS {
            let octaves_up = band.saturating_sub(4) as f32;
            decay[band] = spec.decay_s * DECAY[band] / (1.0 + 0.4 * spec.damping * octaves_up);
            let fall = 60.0 / decay[band];
            let in_air = (AIR[band] * SOUND).min(MOST_AIR * fall);
            air[band] = -in_air / SOUND * 10f32.ln() / 20.0;
            let walls = 60.0 / (fall - in_air);
            // Eyring's formula.
            let mean = 1.0 - (-24.0 * 10f32.ln() * volume / (SOUND * area * walls)).exp();
            let absorption = share(mean, &areas, band);
            for (surface, absorbed) in absorption.into_iter().enumerate() {
                reflection[surface][band] = 0.5 * (1.0 - absorbed).ln();
            }
        }
        Self {
            decay,
            reflection,
            mirrored: SCATTER.map(|s| 0.5 * (1.0 - s).ln()),
            air,
            bounces: SOUND * area / (4.0 * volume),
            volume,
        }
    }
}

/// Amplitude of a loudspeaker in one band towards a direction: `facing` is 1 on its axis, 0.5 to
/// the side and 0 behind.
pub(crate) fn loudspeaker(band: usize, facing: f32) -> f32 {
    let side = TO_THE_SIDE[band];
    let behind = 0.7 * (1.0 - side) * (1.0 - facing / 0.4).max(0.0);
    side * (1.0 - behind) + (1.0 - side) * facing.powf(BEAM[band])
}

/// Power of a loudspeaker in all directions together, against 1 for the same in all of them as
/// on the axis.
pub(crate) fn loudspeaker_power() -> Curve {
    const STEPS: usize = 64;
    std::array::from_fn(|band| {
        // Equal steps of `facing` are equal parts of the sphere.
        (0..STEPS)
            .map(|i| loudspeaker(band, (i as f32 + 0.5) / STEPS as f32).powi(2))
            .sum::<f32>()
            / STEPS as f32
    })
}

/// How often `mirrored` applies to a path with this many reflections. The first counts as less.
/// WHY: in measured studios the first echoes stand out, and the scattered sound comes on top.
pub(crate) fn scatterings(reflections: f32) -> f32 {
    (reflections - 0.4).max(0.0)
}

/// Splits the mean absorption between the surfaces.
fn share(mean: f32, areas: &[f32; SURFACES], band: usize) -> [f32; SURFACES] {
    let area: f32 = areas.iter().sum();
    let mut scale = mean;
    let mut absorption = [0.0; SURFACES];
    // Repeated because of the upper limit.
    for _ in 0..8 {
        for (absorbed, material) in absorption.iter_mut().zip(&MATERIAL) {
            *absorbed = (scale * material[band]).min(MOST);
        }
        let got: f32 = absorption
            .iter()
            .zip(areas)
            .map(|(a, s)| a * s)
            .sum::<f32>()
            / area;
        scale *= mean.min(MOST) / got;
    }
    absorption
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absorption_keeps_its_mean() {
        let areas = [10.0, 10.0, 12.0, 12.0, 30.0, 30.0];
        for mean in [0.05, 0.4, 0.8] {
            for band in 0..BANDS {
                let got = share(mean, &areas, band);
                let sum: f32 = got.iter().zip(&areas).map(|(a, s)| a * s).sum();
                assert!((sum / 104.0 - mean).abs() < 0.01, "{mean}: {got:?}");
            }
        }
    }

    #[test]
    fn a_loudspeaker_beams_more_the_higher_the_tone() {
        for band in 0..BANDS {
            assert!((loudspeaker(band, 1.0) - 1.0).abs() < 1e-6);
            for step in 0..20 {
                let facing = step as f32 / 20.0;
                assert!(loudspeaker(band, facing) < loudspeaker(band, facing + 0.05));
            }
        }
        let gain = loudspeaker_power().map(|p| -10.0 * p.log10());
        assert!(gain.windows(2).all(|g| g[0] < g[1]), "{gain:?}");
        assert!(gain[0] < 1.0 && gain[8] > 7.0 && gain[8] < 11.0, "{gain:?}");
    }

    #[test]
    fn damping_shortens_only_the_treble() {
        let decay = |damping| {
            Physics::new(&RoomSpec {
                damping,
                ..RoomSpec::default()
            })
            .decay
        };
        let (none, full) = (decay(0.0), decay(1.0));
        assert_eq!(none[..5], full[..5]);
        assert!(full[7] < 0.6 * none[7]);
    }
}
