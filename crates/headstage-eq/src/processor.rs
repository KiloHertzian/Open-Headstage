//! Applies a correction to stereo sound.

use crate::{EqProfile, MAX_BANDS};
use biquad::Coefficients;

/// How long a change takes, in seconds.
const FADE: f64 = 0.020;
/// Far below anything audible. Filters decay to zero from here, and not through numbers so
/// small that they make the processor slow.
const SILENT: f64 = 1e-30;

const PASS: Coefficients<f64> = Coefficients {
    a1: 0.0,
    a2: 0.0,
    b0: 1.0,
    b1: 0.0,
    b2: 0.0,
};

/// A correction worked out for one sample rate.
#[derive(Clone, Copy)]
struct Design {
    gain: f64,
    filters: [Coefficients<f64>; MAX_BANDS],
    count: usize,
}

impl Design {
    const FLAT: Self = Self {
        gain: 1.0,
        filters: [PASS; MAX_BANDS],
        count: 0,
    };

    fn new(profile: &EqProfile, sample_rate: f32) -> Self {
        let mut design = Self {
            gain: 10f64.powf(profile.preamp() / 20.0),
            ..Self::FLAT
        };
        for (to, from) in design.filters.iter_mut().zip(profile.filters(sample_rate)) {
            *to = from;
            design.count += 1;
        }
        design
    }

    fn same(&self, other: &Self) -> bool {
        let values = |c: &Coefficients<f64>| [c.a1, c.a2, c.b0, c.b1, c.b2];
        self.gain == other.gain
            && self.count == other.count
            && (self.filters[..self.count].iter().map(values))
                .eq(other.filters[..self.count].iter().map(values))
    }
}

/// A design and what its filters remember, for both channels.
struct Chain {
    design: Design,
    memory: [[[f64; 2]; 2]; MAX_BANDS],
}

impl Chain {
    const FLAT: Self = Self {
        design: Design::FLAT,
        memory: [[[0.0; 2]; 2]; MAX_BANDS],
    };

    fn load(&mut self, design: &Design) {
        self.design = *design;
        self.memory = Self::FLAT.memory;
    }

    #[inline]
    fn run(&mut self, input: [f32; 2]) -> [f64; 2] {
        let mut sound = input.map(|x| f64::from(x) * self.design.gain);
        let filters = &self.design.filters[..self.design.count];
        for (c, memory) in filters.iter().zip(&mut self.memory) {
            for (x, [s1, s2]) in sound.iter_mut().zip(memory) {
                let y = c.b0 * *x + *s1;
                *s1 = c.b1 * *x - c.a1 * y + *s2;
                *s2 = c.b2 * *x - c.a2 * y;
                *x = y;
            }
        }
        sound
    }

    /// Drops what is silent, and what an input that was not a number left behind.
    fn tidy(&mut self) {
        for value in self.memory.as_flattened_mut().as_flattened_mut() {
            if !value.is_finite() || value.abs() < SILENT {
                *value = 0.0;
            }
        }
    }
}

/// The correction as it runs in the sound path. No call allocates, locks or waits, and the sound
/// is not delayed. A new profile and on/off fade over 20 ms; a change during a fade starts when
/// that fade is over, and only the latest one counts. Turned off, the sound passes unchanged.
///
/// For another sample rate, make a new one.
pub struct EqProcessor {
    sample_rate: f32,
    fade_samples: usize,
    chains: [Chain; 2],
    /// The chain that is heard, or that fades out.
    current: usize,
    /// How far the fade to the other chain is.
    fade: Option<usize>,
    profile: Design,
    enabled: bool,
    /// The profile or on/off may not be what is heard.
    changed: bool,
    /// Some sound went through. Before that, there is nothing to fade from.
    started: bool,
}

impl EqProcessor {
    /// A flat correction, turned on.
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            fade_samples: ((f64::from(sample_rate) * FADE).round() as usize).max(1),
            chains: [Chain::FLAT, Chain::FLAT],
            current: 0,
            fade: None,
            profile: Design::FLAT,
            enabled: true,
            changed: false,
            started: false,
        }
    }

    pub fn set_profile(&mut self, profile: &EqProfile) {
        self.profile = Design::new(profile, self.sample_rate);
        self.changed = true;
    }

    pub fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
        self.changed = true;
    }

    /// Corrects a block in place. If the channels differ in length, the rest of the longer one is
    /// left as it is.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let length = l.len().min(r.len());
        let (mut l, mut r) = (&mut l[..length], &mut r[..length]);
        while !l.is_empty() {
            self.start_change();
            let part = match self.fade {
                Some(done) => (self.fade_samples - done).min(l.len()),
                None => l.len(),
            };
            let (l_now, l_rest) = l.split_at_mut(part);
            let (r_now, r_rest) = r.split_at_mut(part);
            match self.fade {
                Some(done) => self.run_fade(done, l_now, r_now),
                None => self.run(l_now, r_now),
            }
            (l, r) = (l_rest, r_rest);
        }
        for chain in &mut self.chains {
            chain.tidy();
        }
    }

    fn start_change(&mut self) {
        if !self.changed || self.fade.is_some() {
            return;
        }
        self.changed = false;
        let wanted = if self.enabled {
            &self.profile
        } else {
            &Design::FLAT
        };
        if self.chains[self.current].design.same(wanted) {
            return;
        }
        if self.started {
            self.chains[1 - self.current].load(wanted);
            self.fade = Some(0);
        } else {
            self.chains[self.current].load(wanted);
        }
    }

    fn run(&mut self, l: &mut [f32], r: &mut [f32]) {
        self.started = true;
        let chain = &mut self.chains[self.current];
        for (l, r) in l.iter_mut().zip(r) {
            let out = chain.run([*l, *r]);
            (*l, *r) = (out[0] as f32, out[1] as f32);
        }
    }

    fn run_fade(&mut self, done: usize, l: &mut [f32], r: &mut [f32]) {
        let [first, second] = &mut self.chains;
        let (old, new) = if self.current == 0 {
            (first, second)
        } else {
            (second, first)
        };
        let step = 1.0 / self.fade_samples as f64;
        let length = l.len();
        for (i, (l, r)) in l.iter_mut().zip(r).enumerate() {
            let along = (done + i) as f64 * step;
            // Starts and ends without a corner.
            let share = along * along * (3.0 - 2.0 * along);
            let (from, to) = (old.run([*l, *r]), new.run([*l, *r]));
            *l = (from[0] + (to[0] - from[0]) * share) as f32;
            *r = (from[1] + (to[1] - from[1]) * share) as f32;
        }
        let done = done + length;
        if done < self.fade_samples {
            self.fade = Some(done);
        } else {
            self.fade = None;
            self.current = 1 - self.current;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Band, FilterKind, response_db};
    use std::f64::consts::TAU;

    fn profile() -> EqProfile {
        let band = |kind, freq_hz, q, gain_db| Band {
            kind,
            freq_hz,
            q,
            gain_db,
        };
        EqProfile {
            preamp_db: -6.0,
            bands: vec![
                band(FilterKind::LowShelf, 105.0, 0.7, 6.0),
                band(FilterKind::Peak, 3000.0, 3.0, -5.0),
                band(FilterKind::HighShelf, 10_000.0, 0.7, 4.0),
            ],
        }
    }

    fn sine(hz: f64, rate: f32, length: usize) -> Vec<f32> {
        (0..length)
            .map(|i| (0.5 * (TAU * hz * i as f64 / f64::from(rate)).sin()) as f32)
            .collect()
    }

    /// Level of `hz` in `sound`, in dB, against that of the sine above.
    fn level(sound: &[f32], hz: f64, rate: f32) -> f64 {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, &x) in sound.iter().enumerate() {
            let (sin, cos) = (TAU * hz * i as f64 / f64::from(rate)).sin_cos();
            re += f64::from(x) * cos;
            im += f64::from(x) * sin;
        }
        20.0 * (re.hypot(im) * 4.0 / sound.len() as f64).log10()
    }

    #[test]
    fn sound_gets_the_gain_that_the_response_shows() {
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            for hz in [50.0, 1000.0, 3000.0, 10_000.0, 16_000.0] {
                let mut eq = EqProcessor::new(rate);
                eq.set_profile(&profile());
                let mut l = sine(hz, rate, rate as usize * 2);
                let mut r = l.clone();
                for (l, r) in l.chunks_mut(333).zip(r.chunks_mut(333)) {
                    eq.process(l, r);
                }
                assert_eq!(l, r);
                // One second, so a whole number of cycles.
                let got = level(&l[rate as usize..], hz, rate);
                let want = f64::from(response_db(&profile(), rate, &[hz as f32])[0]);
                assert!(
                    (got - want).abs() < 0.001,
                    "{hz} Hz at {rate}: {got} {want}"
                );
            }
        }
    }

    #[test]
    fn channels_do_not_mix() {
        let mut eq = EqProcessor::new(48_000.0);
        eq.set_profile(&profile());
        let (mut l, mut r) = (sine(500.0, 48_000.0, 4800), vec![0.0; 4800]);
        eq.process(&mut l, &mut r);
        assert!(r.iter().all(|&x| x == 0.0));
        assert!(l.iter().any(|&x| x != 0.0));
    }

    #[test]
    fn flat_and_off_leave_every_sample_as_it_is() {
        let input = sine(440.0, 48_000.0, 9600);
        for off in [false, true] {
            let mut eq = EqProcessor::new(48_000.0);
            if off {
                eq.set_profile(&profile());
                eq.set_enabled(false);
            }
            let (mut l, mut r) = (input.clone(), input.clone());
            eq.process(&mut l, &mut r);
            assert!(l == input && r == input);
        }
    }

    #[test]
    fn there_is_no_delay() {
        let mut eq = EqProcessor::new(48_000.0);
        eq.set_profile(&profile());
        let (mut l, mut r) = ([0.0; 64], [0.0; 64]);
        (l[0], r[0]) = (1.0, 1.0);
        eq.process(&mut l, &mut r);
        let largest = (0..64).max_by(|&a, &b| l[a].abs().total_cmp(&l[b].abs()));
        assert_eq!(largest, Some(0));
    }

    /// A click is a jump: far more change from sample to sample than the sound itself has.
    fn roughness(sound: &[f32]) -> f32 {
        let bend = |w: &[f32]| (w[0] - 2.0 * w[1] + w[2]).abs();
        sound.windows(3).map(bend).fold(0.0, f32::max)
    }

    #[test]
    fn changes_fade_over_20_ms_without_a_click() {
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            let input = sine(100.0, rate, rate as usize);
            let mut eq = EqProcessor::new(rate);
            let (mut l, mut r) = (input.clone(), input.clone());
            let half = l.len() / 2 + 7;
            eq.process(&mut l[..half], &mut r[..half]);
            eq.set_profile(&profile());
            eq.process(&mut l[half..], &mut r[half..]);
            assert!(l[..half] == input[..half]);
            assert!(
                roughness(&l) < 2.0 * roughness(&input),
                "{rate}: {} {}",
                roughness(&l),
                roughness(&input)
            );

            // Back off: 20 ms later the sound is the input again, to the bit.
            let fade = (rate * 0.020).round() as usize;
            let (mut l, mut r) = (input.clone(), input.clone());
            eq.set_enabled(false);
            eq.process(&mut l, &mut r);
            assert!(l[..fade] != input[..fade]);
            assert!(l[fade..] == input[fade..]);
            assert!(roughness(&l) < 2.0 * roughness(&input));
        }
    }

    #[test]
    fn changes_in_quick_succession_end_at_the_latest() {
        let input = sine(100.0, 48_000.0, 48_000);
        let mut eq = EqProcessor::new(48_000.0);
        let (mut l, mut r) = (input.clone(), input.clone());
        for (i, (l, r)) in l.chunks_mut(100).zip(r.chunks_mut(100)).enumerate() {
            if i < 100 {
                eq.set_profile(&EqProfile {
                    preamp_db: -(i as f32) / 10.0,
                    ..profile()
                });
                eq.set_enabled(i % 3 != 0);
            }
            if i == 100 {
                eq.set_enabled(true);
                eq.set_profile(&EqProfile {
                    preamp_db: -20.0,
                    bands: vec![],
                });
            }
            eq.process(l, r);
        }
        assert!(roughness(&l) < 2.0 * roughness(&input));
        for (got, x) in l[24_000..].iter().zip(&input[24_000..]) {
            assert!((got - x * 0.1).abs() < 1e-6);
        }
    }

    #[test]
    fn it_recovers_from_input_that_is_not_a_number() {
        let mut eq = EqProcessor::new(48_000.0);
        eq.set_profile(&profile());
        let (mut l, mut r) = ([f32::NAN; 32], [f32::INFINITY; 32]);
        eq.process(&mut l, &mut r);
        let (mut l, mut r) = ([0.1; 32], [0.1; 32]);
        eq.process(&mut l, &mut r);
        assert!(l.iter().chain(&r).all(|x| x.is_finite()));
    }

    #[test]
    fn it_can_move_to_the_sound_thread() {
        fn send<T: Send>() {}
        send::<EqProcessor>();
    }
}
