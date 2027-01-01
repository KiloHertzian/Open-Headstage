//! Finds the filters that bring a measured headphone to a target.

use crate::filter::gain_db;
use crate::{Band, Curve, EqProfile, FilterKind, MAX_BANDS, TargetCurve};
use std::f64::consts::TAU;

/// What a correction may do.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// The most that all bands together may boost any frequency, before the preamp.
    pub max_boost_db: f32,
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_boost_db: 6.0 }
    }
}

/// The rate the filters are fitted at.
const RATE: f64 = 48_000.0;
/// The rates the boost is checked at: filters differ a little between them near the top.
const CHECKED_RATES: [f32; 5] = [44_100.0, 48_000.0, 88_200.0, 96_000.0, 192_000.0];
const LOWEST: f64 = 20.0;
const HIGHEST: f64 = 20_000.0;
const POINTS_PER_OCTAVE: f64 = 24.0;
/// Here half of the wanted correction is above 0 dB and half below, because a correction shapes the
/// sound and does not set the volume.
const CENTRED: [f64; 2] = [100.0, 10_000.0];
/// Above this, what a rig measures depends on how the headphone sits, so corrections stay wide.
const TREBLE: f64 = 8000.0;
const TREBLE_Q: f64 = 2.0;
/// The narrowest correction, below 4 kHz. From there it falls to [`TREBLE_Q`] at [`TREBLE`].
const MAX_Q: f64 = 6.0;
const NARROWEST_BELOW: f64 = 4000.0;
const MAX_GAIN: f64 = 20.0;

/// A correction of at most `bands` filters (never more than [`MAX_BANDS`]) that brings
/// `measurement` close to `target`. The preamp takes back the largest boost, so that a profile
/// never makes any frequency louder than it was.
///
/// Above 8 kHz, peaks have a Q of 2 at most and shelves of 1.
pub fn fit(measurement: &Curve, target: &TargetCurve, bands: usize, limits: &Limits) -> EqProfile {
    let limit = f64::from(limits.max_boost_db);
    let limit = if limit.is_finite() {
        limit.clamp(0.0, MAX_GAIN)
    } else {
        f64::from(Limits::default().max_boost_db)
    };
    let mut problem = Problem::new(measurement, target, limit);
    let mut found = problem.solve(bands.min(MAX_BANDS));

    // The filters can overshoot the limit between points. Ask for a little less where that is so.
    for _ in 0..4 {
        let excess = largest_boost(&found) - limit;
        if excess <= 0.0 {
            break;
        }
        problem.ceiling -= excess + 0.02;
        problem.refine(&mut found, 30);
    }
    for _ in 0..200 {
        let boost = largest_boost(&found);
        if boost <= limit {
            break;
        }
        let scale = (limit / boost).min(0.99);
        for filter in &mut found {
            filter.gain *= scale;
        }
    }
    found.retain(|filter| filter.gain.abs() >= 0.05 || limit == 0.0 && filter.gain < 0.0);
    if largest_boost(&found) > limit {
        found.clear();
    }

    found.sort_by(|a, b| a.x.total_cmp(&b.x));
    let boost = largest_boost(&found);
    EqProfile {
        // Rounded away from zero, to hundredths.
        preamp_db: if boost > 0.0 {
            -((boost * 100.0).ceil() / 100.0) as f32
        } else {
            0.0
        },
        bands: found.iter().map(Filter::band).collect(),
    }
}

/// The largest gain of the filters together at any frequency and any usual rate.
fn largest_boost(filters: &[Filter]) -> f64 {
    let profile = EqProfile {
        preamp_db: 0.0,
        bands: filters.iter().map(Filter::band).collect(),
    };
    let mut largest = 0.0f64;
    for rate in CHECKED_RATES {
        let coefficients: Vec<_> = profile.filters(rate).collect();
        let at = |hz: f64| -> f64 {
            let angle = TAU * hz / f64::from(rate);
            coefficients.iter().map(|c| gain_db(c, angle)).sum()
        };
        let top = 0.5 * f64::from(rate);
        let octaves = top.log2();
        let steps = (octaves * 96.0) as usize;
        for step in 0..=steps {
            largest = largest.max(at(2f64.powf(octaves * step as f64 / steps as f64)));
        }
        for filter in filters {
            largest = largest.max(at(filter.x.exp()));
        }
    }
    // Room for the coarseness of the steps and of single precision.
    if largest > 0.0 { largest + 0.003 } else { 0.0 }
}

/// A band in the terms the search works in.
#[derive(Clone, Copy)]
struct Filter {
    kind: FilterKind,
    /// Natural logarithm of the frequency.
    x: f64,
    /// Natural logarithm of the Q.
    q: f64,
    gain: f64,
}

impl Filter {
    fn band(&self) -> Band {
        let mut q = self.q.exp() as f32;
        // Rounding must not carry a band past the limit.
        if self.kind == FilterKind::Peak && self.x.exp() > TREBLE * 0.999 {
            q = q.min(TREBLE_Q as f32);
        }
        Band {
            kind: self.kind,
            freq_hz: self.x.exp() as f32,
            q,
            gain_db: self.gain as f32,
        }
    }

    fn keep_in_bounds(&mut self) {
        let (low, high) = match self.kind {
            FilterKind::Peak => (LOWEST, 12_000.0),
            FilterKind::LowShelf => (40.0, 300.0),
            FilterKind::HighShelf => (4000.0, 12_000.0),
        };
        self.x = self.x.clamp(f64::ln(low), f64::ln(high));
        let (low, high) = match self.kind {
            FilterKind::Peak => (0.3, highest_q(self.x)),
            _ => (0.4, 1.0),
        };
        self.q = self.q.clamp(f64::ln(low), f64::ln(high));
        self.gain = self.gain.clamp(-MAX_GAIN, MAX_GAIN);
    }

    fn response(&self, angles: &[f64], out: &mut [f64]) {
        match self.band().coefficients(RATE as f32) {
            Some(c) => {
                for (out, &angle) in out.iter_mut().zip(angles) {
                    *out = gain_db(&c, angle);
                }
            }
            None => out.fill(0.0),
        }
    }
}

fn highest_q(x: f64) -> f64 {
    let (from, to) = (NARROWEST_BELOW.ln(), TREBLE.ln());
    let along = ((x - from) / (to - from)).clamp(0.0, 1.0);
    MAX_Q * (TREBLE_Q / MAX_Q).powf(along)
}

/// The gain wanted at each point, and how much each counts.
struct Problem {
    /// 2 pi times frequency over [`RATE`].
    angles: Vec<f64>,
    wanted: Vec<f64>,
    weights: Vec<f64>,
    /// The largest gain to ask for.
    ceiling: f64,
}

/// A filter shape to try, and its response for 1 dB.
struct Shape {
    filter: Filter,
    response: Vec<f64>,
}

impl Problem {
    fn new(measurement: &Curve, target: &TargetCurve, ceiling: f64) -> Self {
        let count = ((HIGHEST / LOWEST).log2() * POINTS_PER_OCTAVE).round() as usize + 1;
        let hz: Vec<f64> = (0..count)
            .map(|i| LOWEST * (HIGHEST / LOWEST).powf(i as f64 / (count - 1) as f64))
            .collect();
        // Outside what both curves cover there is nothing to go by: the edge goes on.
        let (mut low, mut high) = (LOWEST, HIGHEST);
        for range in [measurement.range(), target.curve.range()] {
            let (from, to) = range.unwrap_or((LOWEST as f32, HIGHEST as f32));
            low = low.max(f64::from(from));
            high = high.min(f64::from(to));
        }
        let error = |hz: f64| {
            let hz = hz.min(high).max(low.min(high)) as f32;
            let error = f64::from(target.value_db(hz)) - f64::from(measurement.value_db(hz));
            if error.is_finite() { error } else { 0.0 }
        };
        let mut wanted: Vec<f64> = hz
            .iter()
            .map(|&hz| {
                // Averaged over a sixth of an octave, and over a whole one in the treble.
                let along = ((hz / 5000.0).ln() / (TREBLE * 1.25 / 5000.0).ln()).clamp(0.0, 1.0);
                let width = (1.0 / 6.0) * 6f64.powf(along);
                let (mut sum, mut total) = (0.0, 0.0);
                for i in -12..=12 {
                    let at = f64::from(i) / 13.0;
                    let weight = 1.0 - at.abs();
                    sum += weight * error((hz * 2f64.powf(at * width)).clamp(LOWEST, HIGHEST));
                    total += weight;
                }
                sum / total
            })
            .collect();
        let mut middle: Vec<f64> = (hz.iter().zip(&wanted))
            .filter(|(hz, _)| (CENTRED[0]..=CENTRED[1]).contains(*hz))
            .map(|(_, &w)| w)
            .collect();
        // The median: one large peak must not turn into a boost of everything around it.
        middle.sort_by(f64::total_cmp);
        let centre = middle.get(middle.len() / 2).copied().unwrap_or(0.0);
        for value in &mut wanted {
            *value -= centre;
        }
        let weights = hz
            .iter()
            .map(|&hz| {
                let covered = hz >= low * 0.99 && hz <= high * 1.01;
                let heard = if hz > 14_000.0 { 0.5 } else { 1.0 };
                if covered { heard } else { 0.2 }
            })
            .collect();
        Self {
            angles: hz.iter().map(|hz| TAU * hz / RATE).collect(),
            wanted,
            weights,
            ceiling,
        }
    }

    fn solve(&self, bands: usize) -> Vec<Filter> {
        if bands == 0 {
            return Vec::new();
        }
        let shapes = self.shapes();
        let mut found = Vec::with_capacity(bands);
        while found.len() < bands {
            if !self.add_best(&mut found, &shapes) {
                break;
            }
            self.refine(&mut found, 12);
        }
        self.refine(&mut found, 60);

        // The first filters were chosen before the others were there. Take each out in turn and
        // keep what is found in its place if that is better.
        for _ in 0..2 {
            let mut better = false;
            for i in 0..found.len() {
                let mut other = found.clone();
                other.remove(i);
                self.refine(&mut other, 8);
                self.add_best(&mut other, &shapes);
                self.refine(&mut other, 25);
                if self.cost(&other) < self.cost(&found) * 0.995 {
                    found = other;
                    better = true;
                }
            }
            if !better {
                break;
            }
        }
        self.refine(&mut found, 60);
        found
    }

    fn shapes(&self) -> Vec<Shape> {
        let mut filters = Vec::new();
        let mut shape = |kind, hz: f64, q: f64| {
            let mut filter = Filter {
                kind,
                x: hz.ln(),
                q: q.ln(),
                gain: 6.0,
            };
            filter.keep_in_bounds();
            filters.push(filter);
        };
        for hz in [60.0, 105.0, 180.0] {
            shape(FilterKind::LowShelf, hz, 0.7);
        }
        for hz in [5000.0, 7500.0, 10_000.0] {
            shape(FilterKind::HighShelf, hz, 0.7);
        }
        for step in 0..=108 {
            // A twelfth of an octave apart, to 10.2 kHz.
            let hz = LOWEST * 2f64.powf(f64::from(step) / 12.0);
            for q in [0.5, 0.8, 1.3, 2.0, 3.2, 5.0] {
                shape(FilterKind::Peak, hz, q);
            }
        }
        filters
            .into_iter()
            .map(|filter| {
                let mut response = vec![0.0; self.angles.len()];
                filter.response(&self.angles, &mut response);
                for value in &mut response {
                    *value /= filter.gain;
                }
                Shape { filter, response }
            })
            .collect()
    }

    fn wanted_at(&self, i: usize) -> f64 {
        self.wanted[i].min(self.ceiling)
    }

    fn total(&self, filters: &[Filter]) -> Vec<f64> {
        let mut total = vec![0.0; self.angles.len()];
        let mut one = total.clone();
        for filter in filters {
            filter.response(&self.angles, &mut one);
            for (total, one) in total.iter_mut().zip(&one) {
                *total += one;
            }
        }
        total
    }

    /// Adds the shape that takes away most of what is left. `false` if none helps.
    fn add_best(&self, found: &mut Vec<Filter>, shapes: &[Shape]) -> bool {
        let total = self.total(found);
        let left: Vec<f64> = (0..total.len())
            .map(|i| self.wanted_at(i) - total[i])
            .collect();
        let taken = |kind| {
            found
                .iter()
                .any(|f| f.kind == kind && kind != FilterKind::Peak)
        };
        let mut best: Option<(f64, Filter)> = None;
        for shape in shapes.iter().filter(|s| !taken(s.filter.kind)) {
            let (mut along, mut size) = (0.0, 1e-9);
            for ((r, l), w) in shape.response.iter().zip(&left).zip(&self.weights) {
                along += w * r * l;
                size += w * r * r;
            }
            let gained = along * along / size;
            if gained > best.map_or(1e-6, |(gained, _)| gained) {
                let gain = along / size;
                best = Some((
                    gained,
                    Filter {
                        gain,
                        ..shape.filter
                    },
                ));
            }
        }
        let Some((_, mut filter)) = best else {
            return false;
        };
        filter.keep_in_bounds();
        found.push(filter);
        true
    }

    /// The weighted square error, with a little against filters that work against each other.
    fn cost(&self, filters: &[Filter]) -> f64 {
        let total = self.total(filters);
        let error: f64 = (0..total.len())
            .map(|i| self.weights[i] * (total[i] - self.wanted_at(i)).powi(2))
            .sum();
        error + self.effort() * filters.iter().map(|f| f.gain * f.gain).sum::<f64>()
    }

    fn effort(&self) -> f64 {
        2e-5 * self.angles.len() as f64
    }

    /// Moves all filters at once towards less error (Levenberg-Marquardt).
    fn refine(&self, filters: &mut [Filter], rounds: usize) {
        let (points, unknowns) = (self.angles.len(), filters.len() * 3);
        if unknowns == 0 {
            return;
        }
        let effort = self.effort();
        let mut damping = 1e-2;
        let mut cost = self.cost(filters);
        let mut slopes = vec![0.0; points * unknowns];
        let (mut here, mut there) = (vec![0.0; points], vec![0.0; points]);
        for _ in 0..rounds {
            for (f, filter) in filters.iter().enumerate() {
                filter.response(&self.angles, &mut here);
                for part in 0..3 {
                    const STEP: f64 = 1e-3;
                    let mut moved = *filter;
                    match part {
                        0 => moved.x += STEP,
                        1 => moved.q += STEP,
                        _ => moved.gain += STEP,
                    }
                    moved.response(&self.angles, &mut there);
                    let slope = &mut slopes[(f * 3 + part) * points..][..points];
                    for (i, slope) in slope.iter_mut().enumerate() {
                        *slope = (there[i] - here[i]) / STEP;
                    }
                }
            }
            let total = self.total(filters);
            let mut square = vec![0.0; unknowns * unknowns];
            let mut down = vec![0.0; unknowns];
            for a in 0..unknowns {
                let slope_a = &slopes[a * points..][..points];
                for b in 0..=a {
                    let slope_b = &slopes[b * points..][..points];
                    let sum: f64 = (0..points)
                        .map(|i| self.weights[i] * slope_a[i] * slope_b[i])
                        .sum();
                    square[a * unknowns + b] = sum;
                    square[b * unknowns + a] = sum;
                }
                down[a] = (0..points)
                    .map(|i| self.weights[i] * slope_a[i] * (self.wanted_at(i) - total[i]))
                    .sum();
                if a % 3 == 2 {
                    square[a * unknowns + a] += effort;
                    down[a] -= effort * filters[a / 3].gain;
                }
            }

            let mut improved = false;
            for _ in 0..6 {
                let mut damped = square.clone();
                for a in 0..unknowns {
                    damped[a * unknowns + a] += damping * (square[a * unknowns + a] + 1e-3);
                }
                let Some(step) = solve_symmetric(damped, down.clone()) else {
                    damping *= 10.0;
                    continue;
                };
                let mut moved = filters.to_vec();
                for (filter, step) in moved.iter_mut().zip(step.chunks(3)) {
                    filter.x += step[0].clamp(-0.5, 0.5);
                    filter.q += step[1].clamp(-0.5, 0.5);
                    filter.gain += step[2].clamp(-6.0, 6.0);
                    filter.keep_in_bounds();
                }
                let new_cost = self.cost(&moved);
                if new_cost < cost {
                    improved = cost - new_cost > 1e-6 * cost;
                    filters.copy_from_slice(&moved);
                    cost = new_cost;
                    damping = (damping * 0.3).max(1e-9);
                    break;
                }
                damping *= 5.0;
            }
            if !improved {
                break;
            }
        }
    }
}

/// Solves a system with a symmetric, positive matrix (Cholesky). `None` if it is not one.
fn solve_symmetric(mut m: Vec<f64>, mut v: Vec<f64>) -> Option<Vec<f64>> {
    let n = v.len();
    for i in 0..n {
        for j in 0..=i {
            let mut sum = m[i * n + j];
            for k in 0..j {
                sum -= m[i * n + k] * m[j * n + k];
            }
            if i != j {
                m[i * n + j] = sum / m[j * n + j];
            } else if sum > 0.0 && sum.is_finite() {
                m[i * n + i] = sum.sqrt();
            } else {
                return None;
            }
        }
    }
    for i in 0..n {
        for k in 0..i {
            v[i] -= m[i * n + k] * v[k];
        }
        v[i] /= m[i * n + i];
    }
    for i in (0..n).rev() {
        for k in i + 1..n {
            v[i] -= m[k * n + i] * v[k];
        }
        v[i] /= m[i * n + i];
    }
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Form, Rig, response_db};

    fn grid() -> Vec<f32> {
        (0..=240)
            .map(|i| 20.0 * 1000f32.powf(i as f32 / 240.0))
            .collect()
    }

    fn curve(level: impl Fn(f32) -> f32) -> Curve {
        Curve {
            points: grid().into_iter().map(|hz| (hz, level(hz))).collect(),
        }
    }

    fn target(level: impl Fn(f32) -> f32) -> TargetCurve {
        let csv = "frequency,raw\n20,0\n20000,0\n";
        TargetCurve {
            curve: curve(level),
            ..TargetCurve::from_csv("Test", Rig::Gras45, Form::OverEar, csv).unwrap()
        }
    }

    fn bump(hz: f32, centre: f32, octaves: f32, db: f32) -> f32 {
        db * (-((hz / centre).log2() / octaves).powi(2)).exp()
    }

    /// Root mean square of what is left after the correction, from 100 Hz to 10 kHz.
    fn left(measurement: &Curve, target: &TargetCurve, profile: &EqProfile) -> f32 {
        let freqs: Vec<f32> = grid()
            .into_iter()
            .filter(|hz| (100.0..=10_000.0).contains(hz))
            .collect();
        let gains = response_db(profile, 48_000.0, &freqs);
        let error: Vec<f32> = (freqs.iter().zip(gains))
            .map(|(&hz, gain)| measurement.value_db(hz) + gain - target.value_db(hz))
            .collect();
        let mean = error.iter().sum::<f32>() / error.len() as f32;
        (error.iter().map(|e| (e - mean).powi(2)).sum::<f32>() / error.len() as f32).sqrt()
    }

    fn check_limits(profile: &EqProfile, max_boost: f32) {
        assert!(profile.preamp_db <= 0.0);
        for rate in CHECKED_RATES {
            for (hz, gain) in grid().iter().zip(response_db(profile, rate, &grid())) {
                assert!(gain <= 0.0, "{gain} dB at {hz} Hz, {rate}: {profile:?}");
                let boost = gain - profile.preamp_db;
                assert!(
                    boost <= max_boost + 1e-4,
                    "{boost} dB at {hz} Hz: {profile:?}"
                );
            }
        }
        for band in profile.bands.iter().filter(|b| b.freq_hz > 8000.0) {
            let most = match band.kind {
                FilterKind::Peak => 2.0,
                _ => 1.0,
            };
            assert!(band.q <= most, "{band:?}");
        }
    }

    #[test]
    fn a_wavy_headphone_comes_close_to_its_target() {
        let headphone = curve(|hz| {
            bump(hz, 60.0, 1.5, -5.0) + bump(hz, 200.0, 0.8, 3.0) + bump(hz, 3000.0, 0.7, 5.0)
                - bump(hz, 6000.0, 0.4, 5.0)
        });
        let target = target(|hz| bump(hz, 3000.0, 1.0, 8.0));
        let profile = fit(&headphone, &target, 10, &Limits::default());
        check_limits(&profile, 6.0);
        assert!(profile.bands.len() <= 10);
        let flat = left(&headphone, &target, &EqProfile::default());
        let after = left(&headphone, &target, &profile);
        assert!(flat > 2.0 && after < 0.5, "{flat} {after}");
    }

    #[test]
    fn a_known_filter_is_found_again() {
        let headphone = {
            let band = Band {
                kind: FilterKind::Peak,
                freq_hz: 1000.0,
                q: 1.0,
                gain_db: 5.0,
            };
            let profile = EqProfile {
                preamp_db: 0.0,
                bands: vec![band],
            };
            curve(|hz| response_db(&profile, 48_000.0, &[hz])[0])
        };
        let profile = fit(&headphone, &target(|_| 0.0), 1, &Limits::default());
        let band = profile.bands[0];
        assert_eq!(band.kind, FilterKind::Peak);
        assert!((band.freq_hz / 1000.0 - 1.0).abs() < 0.02, "{band:?}");
        assert!((band.gain_db + 5.0).abs() < 0.7, "{band:?}");
    }

    #[test]
    fn large_dips_are_not_filled_past_the_limit() {
        let headphone = curve(|hz| bump(hz, 40.0, 1.0, -25.0) + bump(hz, 2500.0, 0.3, -20.0));
        for max_boost_db in [0.0, 3.0, 6.0] {
            let profile = fit(&headphone, &target(|_| 0.0), 10, &Limits { max_boost_db });
            check_limits(&profile, max_boost_db);
        }
    }

    #[test]
    fn narrow_treble_peaks_are_left_alone() {
        let headphone = curve(|hz| bump(hz, 9000.0, 0.05, 15.0) + bump(hz, 11_000.0, 0.05, -15.0));
        let profile = fit(&headphone, &target(|_| 0.0), 10, &Limits::default());
        check_limits(&profile, 6.0);
        let freqs: Vec<f32> = (0..40).map(|i| 8000.0 + 200.0 * i as f32).collect();
        let gains = response_db(&profile, 48_000.0, &freqs);
        let (low, high) = gains
            .iter()
            .fold((f32::MAX, f32::MIN), |(l, h), &g| (l.min(g), h.max(g)));
        assert!(high - low < 5.0, "{low} {high}");
    }

    #[test]
    fn a_headphone_on_target_needs_nothing() {
        let shape = |hz| bump(hz, 3000.0, 1.0, 8.0);
        let profile = fit(&curve(shape), &target(shape), 10, &Limits::default());
        for gain in response_db(&profile, 48_000.0, &grid()) {
            assert!(gain.abs() < 0.1, "{profile:?}");
        }
    }

    #[test]
    fn the_same_input_gives_the_same_correction() {
        let headphone = curve(|hz| bump(hz, 500.0, 0.6, 4.0));
        let once = fit(&headphone, &target(|_| 0.0), 5, &Limits::default());
        assert_eq!(
            once,
            fit(&headphone, &target(|_| 0.0), 5, &Limits::default())
        );
    }

    #[test]
    fn odd_input_never_panics_and_keeps_the_limits() {
        let odd = [
            vec![],
            vec![(1000.0, 3.0)],
            vec![(f32::NAN, f32::NAN), (100.0, f32::INFINITY)],
            vec![(30_000.0, 1.0), (40_000.0, 5.0)],
            vec![(1.0, 900.0), (2.0, -900.0)],
            vec![(500.0, -40.0), (501.0, 40.0), (502.0, -40.0)],
        ];
        for points in &odd {
            for (bands, max_boost_db) in [(0, 6.0), (1, f32::NAN), (3, -5.0), (3, 1e9), (5, 0.0)] {
                let measurement = Curve {
                    points: points.clone(),
                };
                let limits = Limits { max_boost_db };
                let profile = fit(&measurement, &target(|_| 0.0), bands, &limits);
                assert!(profile.bands.len() <= bands.min(MAX_BANDS));
                let gains = response_db(&profile, 48_000.0, &grid());
                assert!(gains.iter().all(|g| g.is_finite() && *g <= 0.0));
            }
        }
    }
}
