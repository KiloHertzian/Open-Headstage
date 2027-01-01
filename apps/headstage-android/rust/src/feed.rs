//! The feeding side: any rate and channel count in, stereo 48 kHz into the
//! queue. Runs on the source's thread, never in the callback.

use crate::room::RATE;
use crossbeam_queue::ArrayQueue;
use rubato::{
    Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};

const CHUNK: usize = 1024;

struct Converter {
    rate: u32,
    sinc: SincFixedIn<f32>,
    input: [Vec<f32>; 2],
    /// Input frames taken and output frames made, to end at the right length.
    taken: u64,
    made: u64,
}

impl Converter {
    fn new(rate: u32) -> Result<Self, String> {
        let sinc = SincFixedIn::new(
            f64::from(RATE) / f64::from(rate),
            1.0,
            SincInterpolationParameters {
                sinc_len: 256,
                f_cutoff: 0.95,
                oversampling_factor: 256,
                interpolation: SincInterpolationType::Cubic,
                window: WindowFunction::BlackmanHarris2,
            },
            CHUNK,
            2,
        )
        .map_err(|e| e.to_string())?;
        Ok(Self {
            rate,
            sinc,
            input: [Vec::with_capacity(CHUNK), Vec::with_capacity(CHUNK)],
            taken: 0,
            made: 0,
        })
    }

    fn keep(&mut self, out: &[Vec<f32>], pending: &mut Vec<[f32; 2]>, limit: u64) {
        for (&l, &r) in out[0].iter().zip(&out[1]) {
            if self.made < limit {
                pending.push([l, r]);
                self.made += 1;
            }
        }
    }
}

/// One source's way into the queue.
#[derive(Default)]
pub struct Feeder {
    converter: Option<Converter>,
    pending: Vec<[f32; 2]>,
    sent: usize,
}

impl Feeder {
    /// Forgets everything held for the previous source.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Moves converted sound to the queue; true once nothing is waiting.
    fn drain(&mut self, queue: &ArrayQueue<[f32; 2]>) -> bool {
        while self.sent < self.pending.len() {
            if queue.push(self.pending[self.sent]).is_err() {
                return false;
            }
            self.sent += 1;
        }
        self.pending.clear();
        self.sent = 0;
        true
    }

    /// Takes interleaved samples and returns how many were used: fewer than
    /// given when the queue is full.
    pub fn push(
        &mut self,
        samples: &[f32],
        channels: usize,
        rate: u32,
        queue: &ArrayQueue<[f32; 2]>,
    ) -> Result<usize, String> {
        if channels == 0 || !(4000..=768_000).contains(&rate) {
            return Err(format!("unsupported: {channels} channels at {rate} Hz"));
        }
        // ITU-R BS.775 / SMPTE multichannel fold for 5.1 (6ch) and 7.1 (8ch) movies & surround albums:
        // preserves Center dialogue, LFE bass, and side/back surrounds instead of dropping channels 2..7.
        let frame = |f: &[f32]| {
            let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
            const S: f32 = std::f32::consts::FRAC_1_SQRT_2; // -3.0 dB
            const R: f32 = 0.562_341_3; // -5.0 dB rear surround
            match channels {
                1 => {
                    let m = clean(f[0]);
                    [m, m]
                }
                2 => [clean(f[0]), clean(f[1])],
                3 => {
                    // 3.0 (FL, FR, FC)
                    let c = S * clean(f[2]);
                    [clean(f[0]) + c, clean(f[1]) + c]
                }
                4 => {
                    // 4.0 Quad (FL, FR, RL, RR)
                    [clean(f[0]) + S * clean(f[2]), clean(f[1]) + S * clean(f[3])]
                }
                6 => {
                    // 5.1 (FL, FR, FC, LFE, SL/BL, SR/BR)
                    let c_lfe = S * (clean(f[2]) + clean(f[3]));
                    [
                        (clean(f[0]) + c_lfe + S * clean(f[4])) * 0.78,
                        (clean(f[1]) + c_lfe + S * clean(f[5])) * 0.78,
                    ]
                }
                8 => {
                    // 7.1 (FL, FR, FC, LFE, BL, BR, SL, SR)
                    let c_lfe = S * (clean(f[2]) + clean(f[3]));
                    [
                        (clean(f[0]) + c_lfe + S * clean(f[6]) + R * clean(f[4])) * 0.72,
                        (clean(f[1]) + c_lfe + S * clean(f[7]) + R * clean(f[5])) * 0.72,
                    ]
                }
                _ => [clean(f[0]), clean(f[1])],
            }
        };
        let mut used = 0;
        if self.converter.as_ref().is_some_and(|c| c.rate != rate) {
            self.finish(queue);
        }
        if !self.drain(queue) {
            return Ok(0);
        }
        if rate == RATE {
            for f in samples.chunks_exact(channels) {
                if queue.push(frame(f)).is_err() {
                    break;
                }
                used += channels;
            }
            return Ok(used);
        }
        if self.converter.is_none() {
            self.converter = Some(Converter::new(rate)?);
        }
        for f in samples.chunks_exact(channels) {
            let Some(converter) = &mut self.converter else {
                break;
            };
            let [l, r] = frame(f);
            converter.input[0].push(l);
            converter.input[1].push(r);
            converter.taken += 1;
            used += channels;
            if converter.input[0].len() == CHUNK {
                let out = converter
                    .sinc
                    .process(&converter.input, None)
                    .map_err(|e| e.to_string())?;
                converter.input.iter_mut().for_each(Vec::clear);
                converter.keep(&out, &mut self.pending, u64::MAX);
                if !self.drain(queue) {
                    break;
                }
            }
        }
        Ok(used)
    }

    /// Routes 48 kHz 5.1 (6ch) and 7.1 (8ch) sources straight into the discrete 7-speaker
    /// `film_queue` (`[FL, FR, FC, LFE, SL, SR, BL, BR]`), and all stereo/other sources into `queue`.
    pub fn push_with_film(
        &mut self,
        samples: &[f32],
        channels: usize,
        rate: u32,
        queue: &ArrayQueue<[f32; 2]>,
        film_queue: &ArrayQueue<[f32; 8]>,
        film_mode: &std::sync::atomic::AtomicBool,
    ) -> Result<usize, String> {
        use std::sync::atomic::Ordering::Relaxed;
        if rate == RATE && (channels == 6 || channels == 8) {
            let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
            film_mode.store(true, Relaxed);
            let mut used = 0;
            for f in samples.chunks_exact(channels) {
                let frame8 = if channels == 8 {
                    [
                        clean(f[0]),
                        clean(f[1]),
                        clean(f[2]),
                        clean(f[3]),
                        clean(f[4]),
                        clean(f[5]),
                        clean(f[6]),
                        clean(f[7]),
                    ]
                } else {
                    // 5.1 -> discrete FL, FR, FC, LFE, SL, SR (+ silent BL, BR)
                    [
                        clean(f[0]),
                        clean(f[1]),
                        clean(f[2]),
                        clean(f[3]),
                        clean(f[4]),
                        clean(f[5]),
                        0.0,
                        0.0,
                    ]
                };
                if film_queue.push(frame8).is_err() {
                    break;
                }
                used += channels;
            }
            return Ok(used);
        }
        film_mode.store(false, Relaxed);
        self.push(samples, channels, rate, queue)
    }

    /// Ends the current source, keeping its last samples. Call until true.
    pub fn finish(&mut self, queue: &ArrayQueue<[f32; 2]>) -> bool {
        if let Some(mut c) = self.converter.take() {
            let want = (c.taken * u64::from(RATE)).div_ceil(u64::from(c.rate));
            if !c.input[0].is_empty() {
                if let Ok(out) = c.sinc.process_partial(Some(&c.input), None) {
                    c.keep(&out, &mut self.pending, want);
                }
            }
            while c.made < want {
                match c.sinc.process_partial(None::<&[Vec<f32>]>, None) {
                    Ok(out) if !out[0].is_empty() => c.keep(&out, &mut self.pending, want),
                    _ => break,
                }
            }
        }
        self.drain(queue)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    fn convert(rate: u32, hz: f64, frames: usize) -> Vec<f32> {
        let input: Vec<f32> = (0..frames)
            .map(|i| (0.5 * (TAU * hz * i as f64 / f64::from(rate)).sin()) as f32)
            .collect();
        let queue = ArrayQueue::new(1 << 20);
        let mut feeder = Feeder::default();
        for block in input.chunks(777) {
            assert_eq!(feeder.push(block, 1, rate, &queue).unwrap(), block.len());
        }
        assert!(feeder.finish(&queue));
        std::iter::from_fn(|| queue.pop()).map(|f| f[1]).collect()
    }

    fn rms_db(x: impl Iterator<Item = f64>) -> f64 {
        let (sum, n) = x.fold((0.0, 0), |(s, n), v| (s + v * v, n + 1));
        10.0 * (sum / f64::from(n)).log10()
    }

    #[test]
    fn discrete_71_and_51_route_to_film_queue_and_stereo_resets_film_mode() {
        let queue = ArrayQueue::new(64);
        let film_queue = ArrayQueue::new(64);
        let film_mode = std::sync::atomic::AtomicBool::new(false);
        let mut feeder = Feeder::default();
        let frame8 = [0.1f32, 0.2, 0.3, 0.05, 0.4, 0.5, 0.6, 0.7];
        assert_eq!(
            feeder
                .push_with_film(&frame8, 8, RATE, &queue, &film_queue, &film_mode)
                .unwrap(),
            8
        );
        assert!(film_mode.load(std::sync::atomic::Ordering::Relaxed));
        assert_eq!(film_queue.pop().unwrap(), frame8);

        let stereo = [0.25f32, -0.25];
        assert_eq!(
            feeder
                .push_with_film(&stereo, 2, RATE, &queue, &film_queue, &film_mode)
                .unwrap(),
            2
        );
        assert!(!film_mode.load(std::sync::atomic::Ordering::Relaxed));
        assert_eq!(queue.pop().unwrap(), stereo);
    }

    /// Level of what is left after taking out the best-fitting tone of `hz`,
    /// and that tone's amplitude and delay in output samples.
    fn fit(out: &[f32], hz: f64) -> (f64, f64, f64) {
        let w = TAU * hz / 48_000.0;
        let part = || out.iter().enumerate().skip(2000).take(40_000);
        let (mut a, mut b, mut n) = (0.0, 0.0, 0.0);
        let (mut aa, mut bb, mut ab) = (0.0, 0.0, 0.0);
        for (i, &v) in part() {
            let (s, c) = (w * i as f64).sin_cos();
            a += f64::from(v) * s;
            b += f64::from(v) * c;
            aa += s * s;
            bb += c * c;
            ab += s * c;
            n += 1.0;
        }
        let det = aa * bb - ab * ab;
        let (x, y) = ((a * bb - b * ab) / det, (b * aa - a * ab) / det);
        let left: f64 = part()
            .map(|(i, &v)| {
                let (s, c) = (w * i as f64).sin_cos();
                (f64::from(v) - x * s - y * c).powi(2)
            })
            .sum();
        (10.0 * (left / n).log10(), x.hypot(y), -y.atan2(x) / w)
    }

    #[test]
    fn converted_tones_are_clean_and_on_time() {
        for rate in [22_050, 44_100, 88_200, 96_000] {
            for hz in [997.0, 9001.0] {
                let out = convert(rate, hz, rate as usize);
                assert_eq!(out.len(), RATE as usize, "{rate}");
                let (rest, amplitude, delay) = fit(&out, hz);
                assert!(rest < -90.0, "{rate} Hz, {hz} Hz tone: rest {rest} dB");
                assert!((amplitude - 0.5).abs() < 0.001, "{rate}: {amplitude}");
                if hz < 2000.0 {
                    assert!(delay.abs() < 1.5, "{rate}: {delay} samples late");
                }
            }
        }
    }

    #[test]
    fn tones_above_the_new_limit_are_removed() {
        let out = convert(96_000, 30_000.0, 96_000);
        let db = rms_db(out[2000..40_000].iter().map(|&v| f64::from(v)));
        assert!(db < -90.0, "{db} dB");
    }

    #[test]
    fn broken_numbers_never_reach_the_queue() {
        for rate in [RATE, 44_100] {
            let queue = ArrayQueue::new(1 << 14);
            let mut feeder = Feeder::default();
            let mut input = vec![0.25f32; 4000];
            (input[100], input[200], input[300]) = (f32::NAN, f32::INFINITY, f32::NEG_INFINITY);
            feeder.push(&input, 1, rate, &queue).unwrap();
            assert!(feeder.finish(&queue));
            assert!(
                std::iter::from_fn(|| queue.pop())
                    .flatten()
                    .all(f32::is_finite)
            );
        }
    }

    #[test]
    fn a_full_queue_loses_nothing() {
        let queue = ArrayQueue::new(100);
        let mut feeder = Feeder::default();
        let input: Vec<f32> = (0..1000).map(|i| i as f32 / 1000.0).collect();
        let (mut at, mut got) = (0, Vec::new());
        while at < input.len() {
            at += feeder.push(&input[at..], 2, RATE, &queue).unwrap();
            got.extend(std::iter::from_fn(|| queue.pop()).flatten());
        }
        assert_eq!(got, input);
        assert!(feeder.push(&input, 0, RATE, &queue).is_err());
    }
}
