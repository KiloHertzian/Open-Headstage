//! The computed room beside two measured ones, at their size and decay.
//!
//! Needs local data, and skips without it:
//! - `HEADSTAGE_ROOMS`: the folder holding `CR1.wav`, `CR1.json`, `CR7.wav` and `CR7.json`.
//! - `HEADSTAGE_KU100` (wanted): a SOFA file of TH Koeln's KU100 far-field set, the head the
//!   rooms were measured with (Zenodo 3928297). Without it the bundled CIPIC subject is used.
//! - `python3` with `h5py`, to read the SOFA file.
//!
//! `cargo test -p headstage-room --release --test real_room -- --nocapture` prints every number.

use headstage_room::{EarSet, RoomSpec, render};
use std::f64::consts::PI;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Written to the real stderr, which the test harness does not capture.
fn loudly(text: &str) {
    let _ = writeln!(std::io::stderr(), "\n*** real_room: {text} ***\n");
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-9 {
        1.0
    } else {
        (PI * x).sin() / (PI * x)
    }
}

fn between(x: &[f64], at: f64) -> f64 {
    let mid = at.floor() as isize;
    (mid - 15..=mid + 16)
        .filter(|&n| n >= 0 && (n as usize) < x.len())
        .map(|n| {
            let t = at - n as f64;
            x[n as usize] * sinc(t) * (0.5 + 0.5 * (PI * t / 16.5).cos())
        })
        .sum()
}

// ---------------------------------------------------------------- the measured head

const DUMP: &str = "
import sys, h5py, numpy as np
with h5py.File(sys.argv[1], 'r') as f:
    ir = f['Data.IR'][...].astype('<f4')
    m, r, n = ir.shape
    pos = f['SourcePosition'][...]
    if f['SourcePosition'].attrs.get('Type', b'spherical') not in (b'spherical', 'spherical'):
        sys.exit('positions are not spherical')
    delay = np.broadcast_to(f['Data.Delay'][...], (m, 2)).astype('<f4')
    out = sys.stdout.buffer
    out.write(np.array([f['Data.SamplingRate'][...].ravel()[0], m, n], '<f4').tobytes())
    out.write(pos[:, :2].astype('<f4').tobytes())
    out.write(delay.tobytes())
    out.write(ir.tobytes())
";

struct Measured {
    direction: [f64; 3],
    /// Per ear: the response, the sample where it starts, and the file's delay in samples.
    ears: [(Vec<f64>, f64, f64); 2],
}

struct Head {
    rate: u32,
    taps: usize,
    all: Vec<Measured>,
}

fn unit(azimuth: f64, elevation: f64) -> [f64; 3] {
    let (az, el) = (azimuth.to_radians(), elevation.to_radians());
    [el.cos() * az.cos(), el.cos() * az.sin(), el.sin()]
}

impl Head {
    fn load(path: &Path) -> Result<Self, String> {
        let out = Command::new("python3")
            .args(["-I", "-c", DUMP])
            .arg(path)
            .output()
            .map_err(|e| format!("python3 does not run: {e}"))?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned());
        }
        let v: Vec<f32> = out
            .stdout
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        let (rate, m, n) = (v[0] as u32, v[1] as usize, v[2] as usize);
        let (positions, rest) = v[3..].split_at(2 * m);
        let (delays, irs) = rest.split_at(2 * m);
        let all = (0..m)
            .map(|i| Measured {
                direction: unit(f64::from(positions[2 * i]), f64::from(positions[2 * i + 1])),
                ears: std::array::from_fn(|ear| {
                    let at = (2 * i + ear) * n;
                    let x: Vec<f64> = irs[at..at + n].iter().map(|&s| f64::from(s)).collect();
                    let top = x.iter().fold(0.0f64, |t, s| t.max(s.abs()));
                    let first = x.iter().position(|s| s.abs() >= 0.15 * top).unwrap_or(0);
                    (x, first as f64, f64::from(delays[2 * i + ear]))
                }),
            })
            .collect();
        Ok(Self { rate, taps: n, all })
    }
}

impl EarSet for Head {
    fn sample_rate(&self) -> u32 {
        self.rate
    }

    /// The three nearest measurements, lined up at their starts, so that it moves smoothly.
    fn response(&self, azimuth: f32, elevation: f32, left: &mut Vec<f32>, right: &mut Vec<f32>) {
        let want = unit(f64::from(azimuth), f64::from(elevation));
        let mut near = [(f64::MAX, 0usize); 3];
        for (i, m) in self.all.iter().enumerate() {
            let d = &m.direction;
            let far = 1.0 - (d[0] * want[0] + d[1] * want[1] + d[2] * want[2]);
            if far < near[2].0 {
                near[2] = (far, i);
                near.sort_by(|a, b| a.0.total_cmp(&b.0));
            }
        }
        let weight = near.map(|(far, _)| 1.0 / (far + 1e-9));
        let total: f64 = weight.iter().sum();
        for (ear, out) in [left, right].into_iter().enumerate() {
            let start: f64 = near
                .iter()
                .zip(weight)
                .map(|(&(_, i), w)| {
                    let (_, first, delay) = &self.all[i].ears[ear];
                    (first + delay) * w / total
                })
                .sum();
            let mut sum = vec![0.0f64; self.taps + start as usize + 8];
            for (&(_, i), w) in near.iter().zip(weight) {
                if w / total < 1e-3 {
                    continue;
                }
                let (x, first, _) = &self.all[i].ears[ear];
                for (n, s) in sum.iter_mut().enumerate() {
                    *s += w / total * between(x, n as f64 - start + first);
                }
            }
            out.clear();
            out.extend(sum.iter().map(|&s| s as f32));
        }
    }
}

// ---------------------------------------------------------------- measures

fn fft(re: &mut [f64], im: &mut [f64], inverse: bool) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let angle = 2.0 * PI / len as f64 * if inverse { 1.0 } else { -1.0 };
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (s, c) = (angle * k as f64).sin_cos();
                let (a, b) = (start + k, start + k + len / 2);
                let (r, i) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                (re[b], im[b]) = (re[a] - r, im[a] - i);
                (re[a], im[a]) = (re[a] + r, im[a] + i);
            }
        }
        len *= 2;
    }
    if inverse {
        for v in re.iter_mut().chain(im.iter_mut()) {
            *v /= n as f64;
        }
    }
}

fn spectrum(x: &[f64]) -> (Vec<f64>, Vec<f64>) {
    let size = (2 * x.len()).next_power_of_two().max(1 << 15);
    let mut re = vec![0.0; size];
    let mut im = vec![0.0; size];
    re[..x.len()].copy_from_slice(x);
    fft(&mut re, &mut im, false);
    (re, im)
}

fn energy(x: &[f64]) -> f64 {
    x.iter().map(|v| v * v).sum()
}

fn db(ratio: f64) -> f64 {
    10.0 * ratio.max(1e-30).log10()
}

fn span(x: &[f64], rate: u32, from: f64, to: f64) -> &[f64] {
    let at = |t: f64| ((t * f64::from(rate)).round().max(0.0) as usize).min(x.len());
    &x[at(from)..at(to).max(at(from))]
}

/// Start of the direct sound, s: the first sample at a tenth of the left speaker's peak.
fn onset(x: &[f64], rate: u32) -> f64 {
    let top = x.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    x.iter().position(|v| v.abs() >= 0.1 * top).unwrap_or(0) as f64 / f64::from(rate)
}

/// T20 of one octave as a 60 dB time, without the first 5 ms.
fn t20(x: &[f64], rate: u32, centre: f64, start: f64) -> f64 {
    let first = ((start * f64::from(rate)) as usize).min(x.len());
    let mut gated = x.to_vec();
    gated[..first].fill(0.0);
    let (low, high) = (centre / 2f64.sqrt(), centre * 2f64.sqrt());
    let (mut re, mut im) = spectrum(&gated);
    let size = re.len();
    for k in 0..size {
        let f = k.min(size - k) as f64 * f64::from(rate) / size as f64;
        let gain = if f == 0.0 {
            0.0
        } else {
            let q = (f * f - low * high) / (f * (high - low));
            1.0 / (1.0 + q.powi(6)).sqrt()
        };
        re[k] *= gain;
        im[k] *= gain;
    }
    fft(&mut re, &mut im, true);
    let band = &re[first..x.len()];
    let mut curve = vec![0.0; band.len()];
    let mut sum = 0.0;
    for i in (0..band.len()).rev() {
        sum += band[i] * band[i];
        curve[i] = sum;
    }
    let points: Vec<(f64, f64)> = curve
        .iter()
        .enumerate()
        .map(|(i, &e)| (i as f64 / f64::from(rate), db(e / sum)))
        .skip_while(|&(_, l)| l > -5.0)
        .take_while(|&(_, l)| l >= -25.0)
        .collect();
    let n = points.len() as f64;
    let mx = points.iter().map(|p| p.0).sum::<f64>() / n;
    let my = points.iter().map(|p| p.1).sum::<f64>() / n;
    let top: f64 = points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    let bottom: f64 = points.iter().map(|p| (p.0 - mx) * (p.0 - mx)).sum();
    -60.0 * bottom / top
}

const OCTAVES: [f64; 7] = [125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0];
/// Exact third-octave centres, 125 Hz to 12.5 kHz.
fn thirds() -> Vec<f64> {
    (-9..=11)
        .map(|i| 1000.0 * 2f64.powf(f64::from(i) / 3.0))
        .collect()
}

struct Numbers {
    /// Direct against everything later, left and right near ear, dB.
    direct_to_room: f64,
    /// 5 to 80 ms against the first 5 ms, all paths, dB.
    early: f64,
    decay: [f64; 7],
    /// Third-octave levels around their 200 Hz - 8 kHz mean, dB.
    balance: Vec<f64>,
}

fn numbers(p: &[Vec<f64>; 4], rate: u32) -> Numbers {
    let start = onset(&p[0], rate);
    let part = |from: f64, to: f64| -> f64 {
        p.iter()
            .map(|x| energy(span(x, rate, start + from, start + to)))
            .sum()
    };
    let near = [&p[0], &p[3]];
    let direct: f64 = near
        .iter()
        .map(|x| energy(span(x, rate, start - 0.0005, start + 0.0025)))
        .sum();
    let all: f64 = near.iter().map(|x| energy(x)).sum();
    let spectra: Vec<_> = p.iter().map(|x| spectrum(x)).collect();
    let centres = thirds();
    let levels: Vec<f64> = centres
        .iter()
        .map(|&c| {
            db(spectra
                .iter()
                .map(|(re, im)| {
                    let bin = f64::from(rate) / re.len() as f64;
                    let range = (c * 2f64.powf(-1.0 / 6.0) / bin).ceil() as usize
                        ..=(c * 2f64.powf(1.0 / 6.0) / bin) as usize;
                    let count = range.clone().count() as f64;
                    range.map(|k| re[k] * re[k] + im[k] * im[k]).sum::<f64>() / count
                })
                .sum())
        })
        .collect();
    let middle: Vec<f64> = centres
        .iter()
        .zip(&levels)
        .filter(|&(&c, _)| c > 190.0 && c < 8500.0)
        .map(|(_, &l)| l)
        .collect();
    let mean = middle.iter().sum::<f64>() / middle.len() as f64;
    Numbers {
        direct_to_room: db(direct / (all - direct)),
        early: db(part(0.005, 0.08) / part(-0.0005, 0.005)),
        decay: OCTAVES.map(|c| {
            p.iter()
                .map(|x| t20(x, rate, c, start + 0.005))
                .sum::<f64>()
                / 4.0
        }),
        balance: levels.iter().map(|l| l - mean).collect(),
    }
}

// ---------------------------------------------------------------- the measured rooms

fn read_room(path: &Path) -> (u32, [Vec<f64>; 4]) {
    let d = std::fs::read(path).unwrap_or_else(|e| panic!("cannot read a room file: {e}"));
    let word = |at: usize| u32::from_le_bytes(d[at..at + 4].try_into().unwrap());
    let (mut at, mut rate) = (12, 0);
    let mut paths: [Vec<f64>; 4] = Default::default();
    while at + 8 <= d.len() {
        let size = word(at + 4) as usize;
        match &d[at..at + 4] {
            b"fmt " => rate = word(at + 12),
            b"data" => {
                for (i, s) in d[at + 8..at + 8 + size].chunks_exact(4).enumerate() {
                    paths[i % 4].push(f64::from(f32::from_le_bytes(s.try_into().unwrap())));
                }
            }
            _ => {}
        }
        at += 8 + size + size % 2;
    }
    assert!(rate > 0 && !paths[0].is_empty(), "not a room file");
    (rate, paths)
}

/// The number after `"key":`.
fn fact(json: &str, key: &str) -> Option<f32> {
    let after = &json[json.find(&format!("\"{key}\":"))? + key.len() + 3..];
    let text: String = after
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    text.parse().ok()
}

#[test]
fn computed_room_is_near_the_measured_one() {
    let Some(rooms) = std::env::var_os("HEADSTAGE_ROOMS").filter(|v| !v.is_empty()) else {
        loudly(
            "SKIPPED, nothing was compared: set HEADSTAGE_ROOMS to the folder of the measured rooms",
        );
        return;
    };
    let rooms = PathBuf::from(rooms);
    let ku100 = std::env::var_os("HEADSTAGE_KU100").filter(|v| !v.is_empty());
    let same_head = ku100.is_some();
    let sofa = ku100.map(PathBuf::from).unwrap_or_else(|| {
        loudly("HEADSTAGE_KU100 is not set: comparing with another head (CIPIC 003), tone limits wider");
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/hrtf/subject_003.sofa")
    });
    let head = match Head::load(&sofa) {
        Ok(head) => head,
        Err(e) => {
            // A named head that cannot be read is a failure, not a skip.
            assert!(!same_head, "cannot read HEADSTAGE_KU100: {e}");
            loudly(&format!(
                "SKIPPED, nothing was compared: cannot read the head ({e})"
            ));
            return;
        }
    };

    let mut wrong = Vec::new();
    for name in ["CR1", "CR7"] {
        let (rate, real_paths) = read_room(&rooms.join(format!("{name}.wav")));
        let json = std::fs::read_to_string(rooms.join(format!("{name}.json")))
            .unwrap_or_else(|e| panic!("cannot read the facts of {name}: {e}"));
        let real = numbers(&real_paths, rate);

        let mut spec = RoomSpec::default();
        let need = |key| fact(&json, key).unwrap_or_else(|| panic!("{name}.json lacks {key}"));
        spec.width_m = need("width_m");
        spec.depth_m = need("depth_m");
        spec.height_m = need("height_m");
        spec.ear_height_m = need("ear_height_m");
        spec.speaker_angle_deg = need("speaker_angle_deg");
        // Not known for these rooms: the default's stays.
        if let Some(distance) = fact(&json, "speaker_distance_m") {
            spec.speaker_distance_m = distance;
        }
        // The measured mid-band decay, read the same way as the computed one.
        spec.decay_s = ((real.decay[2] + real.decay[3]) / 2.0) as f32;
        let filters = match render(&spec, &head, head.rate) {
            Ok(filters) => filters,
            Err(_) => panic!("render failed for {name}"),
        };
        let made = [&filters.ll, &filters.lr, &filters.rl, &filters.rr]
            .map(|p| p.iter().map(|&v| f64::from(v)).collect::<Vec<f64>>());
        let made = numbers(&made, head.rate);

        println!("\n{name}: decay asked {:.3} s", spec.decay_s);
        println!("{:<22}{:>9}{:>9}{:>9}", "", "measured", "computed", "off");
        let mut line = |what: String, real: f64, made: f64, off: f64, limit: f64| {
            println!("{what:<22}{real:>9.2}{made:>9.2}{off:>9.2}");
            // Written so that NaN fails too.
            #[allow(clippy::neg_cmp_op_on_partial_ord)]
            if !(off.abs() <= limit) {
                wrong.push(format!("{name} {what}: off by {off:.2}, limit {limit}"));
            }
        };
        // 8 dB: speaker distance and speaker directivity of the real rooms are unknown.
        line(
            "direct/room dB".into(),
            real.direct_to_room,
            made.direct_to_room,
            made.direct_to_room - real.direct_to_room,
            8.0,
        );
        // 8 dB: desk and treatment of the real rooms are unknown.
        line(
            "5-80 ms dB".into(),
            real.early,
            made.early,
            made.early - real.early,
            8.0,
        );
        for (i, centre) in OCTAVES.iter().enumerate() {
            let off = made.decay[i] / real.decay[i] - 1.0;
            // 50 % from 250 Hz to 4 kHz: a real room's decay follows its materials, which the
            // spec only sums up as one number and a damping (CR7 decays slower at 4 kHz than
            // at 500 Hz). The ends are printed, not judged.
            let limit = if (200.0..5000.0).contains(centre) {
                0.5
            } else {
                f64::INFINITY
            };
            line(
                format!("T20 {centre} Hz"),
                real.decay[i],
                made.decay[i],
                off,
                limit,
            );
        }
        // Judged from 157 Hz: lower, one room mode at the unknown listener place sets a band.
        let range = if same_head {
            (150.0, 13_000.0)
        } else {
            (190.0, 10_500.0)
        };
        let mut squares = Vec::new();
        let mut worst = 0.0f64;
        for (i, c) in thirds().iter().enumerate() {
            let off = made.balance[i] - real.balance[i];
            println!(
                "{:<22}{:>9.2}{:>9.2}{off:>9.2}",
                format!("level {c:.0} Hz dB"),
                real.balance[i],
                made.balance[i]
            );
            if *c > range.0 && *c < range.1 {
                squares.push(off * off);
                worst = worst.max(off.abs());
            }
        }
        let rms = (squares.iter().sum::<f64>() / squares.len() as f64).sqrt();
        println!("third-octave balance: rms {rms:.2} dB, worst {worst:.2} dB");
        // Wide: the real rooms include their loudspeakers, the computed one has none.
        let (most_rms, most) = if same_head { (6.0, 12.0) } else { (8.0, 18.0) };
        if !(rms <= most_rms && worst <= most) {
            wrong.push(format!(
                "{name} balance: rms {rms:.2} dB, worst {worst:.2} dB"
            ));
        }
    }
    assert!(wrong.is_empty(), "far from the measured rooms: {wrong:#?}");
}
