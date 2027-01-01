//! Room files: four-channel 48 kHz WAV in the order left speaker to left ear,
//! left to right ear, right to left ear, right to right ear.

pub use crate::level::matching_gain;
use headstage_core::{DIRECTIONS, FilterSet, Irs, MAX_TAPS, TurnRenderer, TurnSet};
pub use headstage_ears::{CREDIT, Ear, FILM_ANGLES, Head, LICENCES};
use headstage_ears::{apply, apply_stereo, difference};
use std::io::Read;
use std::path::Path;

pub const RATE: u32 = 48_000;
pub const FILM: usize = 7;
pub const BASS: f32 = 1.584_893_2;
pub const HALF_POWER: f32 = std::f32::consts::FRAC_1_SQRT_2;

pub fn without_room(speaker: usize) -> [f32; 2] {
    match speaker {
        0 => [1.0, 0.0],
        1 => [0.0, 1.0],
        2 => [HALF_POWER, HALF_POWER],
        3 | 5 => [HALF_POWER, 0.0],
        _ => [0.0, HALF_POWER],
    }
}

pub fn unity_film() -> FilterSet<FILM> {
    let paths = std::array::from_fn(|speaker| {
        without_room(speaker).map(|gain| if gain == 0.0 { Vec::new() } else { vec![gain] })
    });
    FilterSet::from_paths(&paths).expect("finite identity taps")
}

/// Passes the sound through unchanged ("No room").
pub fn unity() -> Irs {
    Irs {
        ll: vec![1.0],
        lr: Vec::new(),
        rl: Vec::new(),
        rr: vec![1.0],
    }
}

pub fn parse(bytes: &[u8]) -> Result<Irs, String> {
    let u16_at = |b: &[u8], i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    let u32_at = |b: &[u8], i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a WAV file".into());
    }
    let (mut format, mut data) = (None, None);
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let size = u32_at(bytes, at + 4) as usize;
        let body = bytes
            .get(at + 8..(at + 8).saturating_add(size))
            .ok_or("the file is cut short")?;
        match &bytes[at..at + 4] {
            b"fmt " if size >= 16 => {
                let mut tag = u16_at(body, 0);
                // WAVE_FORMAT_EXTENSIBLE keeps the real tag in its subformat.
                if tag == 0xFFFE && size >= 26 {
                    tag = u16_at(body, 24);
                }
                format = Some((tag, u16_at(body, 2), u32_at(body, 4), u16_at(body, 14)));
            }
            b"data" => data = Some(body),
            _ => {}
        }
        at += 8 + size + (size & 1);
    }
    let (Some((tag, channels, rate, bits)), Some(data)) = (format, data) else {
        return Err("no format or no sound in the file".into());
    };
    if channels != 4 || rate != RATE {
        return Err(format!(
            "needs 4 channels at 48000 Hz, has {channels} at {rate} Hz"
        ));
    }
    let samples: Vec<f32> = match (tag, bits) {
        (3, 32) => data
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect(),
        (1, 16 | 24 | 32) => data
            .chunks_exact(usize::from(bits / 8))
            .map(|b| {
                let mut wide = [0; 4];
                wide[4 - b.len()..].copy_from_slice(b);
                i32::from_le_bytes(wide) as f32 / 2_147_483_648.0
            })
            .collect(),
        _ => return Err(format!("unsupported sample format {tag}/{bits} bit")),
    };
    let frames = samples.len() / 4;
    if frames == 0 || frames > MAX_TAPS {
        return Err(format!("{frames} samples per path is out of range"));
    }
    let path = |c: usize| samples.chunks_exact(4).map(|f| f[c]).collect();
    Ok(Irs {
        ll: path(0),
        lr: path(1),
        rl: path(2),
        rr: path(3),
    })
}

/// Scales a room so that it is as loud as the dry signal.
pub fn match_loudness(mut irs: Irs) -> Result<Irs, String> {
    let gain = matching_gain(&irs, f64::from(RATE)).ok_or("the room is silent or broken")?;
    for path in [&mut irs.ll, &mut irs.lr, &mut irs.rl, &mut irs.rr] {
        path.iter_mut().for_each(|tap| *tap *= gain);
    }
    Ok(irs)
}

/// Whose ears to hear a room with, and where its two speakers stand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Listener {
    pub ear: Ear,
    /// Degrees to the left and to the right, as the room's JSON file says.
    pub angle: f32,
}

/// The dummy head of a room whose ears can be exchanged: the room is one of
/// those this project knows, and that head was measured for speakers at
/// `angle`. Any other room is heard as recorded.
pub fn exchangeable(file: &str, angle: f32) -> Option<Head> {
    let head = Head::of_room(file)?;
    let ear = Ear::all().next()?;
    difference(head, ear, angle).is_ok().then_some(head)
}

/// A room ready to prepare: `None` is "No room". `listener` gives the ears of
/// a person to a room that is [`exchangeable`]; `None` is "Recorded".
pub fn load(path: Option<&Path>, listener: Option<Listener>) -> Result<Irs, String> {
    let Some(path) = path else {
        return Ok(unity());
    };
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(64 << 20).read_to_end(&mut bytes))
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => "the file is gone".to_string(),
            kind => format!("cannot read it ({kind})"),
        })?;
    let mut irs = parse(&bytes)?;
    if let Some(Listener { ear, angle }) = listener {
        let name = path.file_name().and_then(|name| name.to_str());
        if let Some(head) = name.and_then(|name| exchangeable(name, angle)) {
            apply_stereo(&mut irs, angle, f64::from(RATE), head, Some(ear))
                .map_err(|e| e.to_string())?;
        }
    }
    // After the ears, which change the level.
    let irs = match_loudness(irs)?;
    prepare(&irs)?;
    Ok(irs)
}

pub fn prepare(irs: &Irs) -> Result<FilterSet, String> {
    FilterSet::prepare(irs).map_err(|e| e.to_string())
}

/// Loads an optional `<rooms_dir>/turns/<stem>-turn.wav` 360-degree multi-angle HRTF/BRIR
/// interpolation table off the audio thread, applying the chosen SADIE II ear profile (e.g. H12)
/// across all 360° directions when exchangeable.
pub fn load_turn(
    path: Option<&Path>,
    front_irs: &Irs,
    listener: Option<Listener>,
) -> Option<Box<TurnRenderer>> {
    let room_path = path?;
    let dir = room_path.parent()?;
    let stem = room_path.file_stem()?.to_str()?;
    let turn_path = dir.join("turns").join(format!("{stem}-turn.wav"));
    let mut bytes = Vec::new();
    std::fs::File::open(&turn_path)
        .ok()?
        .take(96 << 20)
        .read_to_end(&mut bytes)
        .ok()?;

    let u16_at = |b: &[u8], i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    let u32_at = |b: &[u8], i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let (mut format, mut data) = (None, None);
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let size = u32_at(&bytes, at + 4) as usize;
        let body = bytes.get(at + 8..(at + 8).saturating_add(size))?;
        match &bytes[at..at + 4] {
            b"fmt " if size >= 16 => {
                let mut tag = u16_at(body, 0);
                if tag == 0xFFFE && size >= 26 {
                    tag = u16_at(body, 24);
                }
                format = Some((tag, u16_at(body, 2), u32_at(body, 4), u16_at(body, 14)));
            }
            b"data" => data = Some(body),
            _ => {}
        }
        at += 8 + size + (size & 1);
    }
    let (Some((tag, channels, rate, bits)), Some(data)) = (format, data) else {
        return None;
    };
    if channels != 4 || rate != RATE || tag != 3 || bits != 32 {
        return None;
    }
    let frames = data.len() / 16;
    if frames == 0 || frames % DIRECTIONS != 0 {
        return None;
    }
    let stride = frames / DIRECTIONS;
    let mut raw: [Vec<f32>; 4] = std::array::from_fn(|_| Vec::with_capacity(frames));
    for frame_bytes in data.chunks_exact(16) {
        for ch in 0..4 {
            let b = &frame_bytes[4 * ch..4 * ch + 4];
            let v = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            if !v.is_finite() {
                return None;
            }
            raw[ch].push(v);
        }
    }

    let front = [
        [front_irs.ll.clone(), front_irs.lr.clone()],
        [front_irs.rl.clone(), front_irs.rr.clone()],
    ];

    let mut dir_slices: Vec<[[Vec<f32>; 2]; 2]> = (0..DIRECTIONS)
        .map(|d| {
            std::array::from_fn(|spk| {
                std::array::from_fn(|ear_i| {
                    let ch = 2 * spk + ear_i;
                    raw[ch][d * stride..(d + 1) * stride].to_vec()
                })
            })
        })
        .collect();

    if let Some(Listener { ear, angle }) = listener {
        let name = room_path.file_name().and_then(|n| n.to_str());
        if let Some(head) = name.and_then(|n| exchangeable(n, angle)) {
            let base = [angle, -angle];
            for (d, slice) in dir_slices.iter_mut().enumerate() {
                let rel = base.map(|a| (a - d as f32 + 180.0).rem_euclid(360.0) - 180.0);
                let _ = apply(slice, &rel, f64::from(RATE), head, Some(ear));
            }
        }
    }

    let mut e_front = 0.0f64;
    let mut e_turn0 = 0.0f64;
    for spk in 0..2 {
        for ear_i in 0..2 {
            let take = stride.min(front[spk][ear_i].len());
            for &x in &front[spk][ear_i][..take] {
                e_front += f64::from(x) * f64::from(x);
            }
            for &x in &dir_slices[0][spk][ear_i][..take] {
                e_turn0 += f64::from(x) * f64::from(x);
            }
        }
    }
    let scale = if e_turn0 > 1e-12 && e_front > 1e-12 {
        (e_front / e_turn0).sqrt() as f32
    } else {
        1.0
    };
    if (scale - 1.0).abs() > 1e-5 {
        for d in &mut dir_slices {
            for spk in d.iter_mut() {
                for ear_v in spk.iter_mut() {
                    for x in ear_v.iter_mut() {
                        *x *= scale;
                    }
                }
            }
        }
    }
    for spk in 0..2 {
        for ear_i in 0..2 {
            let take = stride.min(front[spk][ear_i].len());
            dir_slices[0][spk][ear_i][..take].copy_from_slice(&front[spk][ear_i][..take]);
            if take < stride {
                dir_slices[0][spk][ear_i][take..].fill(0.0);
            }
        }
    }

    let turned: [[Vec<f32>; 2]; 2] = std::array::from_fn(|spk| {
        std::array::from_fn(|ear_i| {
            let mut flat = Vec::with_capacity(DIRECTIONS * stride);
            for d in &dir_slices {
                flat.extend_from_slice(&d[spk][ear_i]);
            }
            flat
        })
    });
    let set = TurnSet::new(&front, &turned).ok()?;
    Some(Box::new(TurnRenderer::new(set)))
}

fn parse_multichannel_wav(bytes: &[u8], expected_channels: usize) -> Result<Vec<Vec<f32>>, String> {
    let u16_at = |b: &[u8], i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    let u32_at = |b: &[u8], i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a WAV file".into());
    }
    let (mut format, mut data) = (None, None);
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let size = u32_at(bytes, at + 4) as usize;
        let body = bytes
            .get(at + 8..(at + 8).saturating_add(size))
            .ok_or("the file is cut short")?;
        match &bytes[at..at + 4] {
            b"fmt " if size >= 16 => {
                let mut tag = u16_at(body, 0);
                if tag == 0xFFFE && size >= 26 {
                    tag = u16_at(body, 24);
                }
                format = Some((tag, u16_at(body, 2), u32_at(body, 4), u16_at(body, 14)));
            }
            b"data" => data = Some(body),
            _ => {}
        }
        at += 8 + size + (size & 1);
    }
    let (Some((tag, channels, rate, bits)), Some(data)) = (format, data) else {
        return Err("no format or no sound in the file".into());
    };
    if usize::from(channels) != expected_channels || rate != RATE {
        return Err(format!(
            "needs {expected_channels} channels at {RATE} Hz, has {channels} at {rate} Hz"
        ));
    }
    let samples: Vec<f32> = match (tag, bits) {
        (3, 32) => data
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect(),
        (1, 16 | 24 | 32) => data
            .chunks_exact(usize::from(bits / 8))
            .map(|b| {
                let mut wide = [0; 4];
                wide[4 - b.len()..].copy_from_slice(b);
                i32::from_le_bytes(wide) as f32 / 2_147_483_648.0
            })
            .collect(),
        _ => return Err(format!("unsupported sample format {tag}/{bits} bit")),
    };
    let frames = samples.len() / expected_channels;
    if frames == 0 {
        return Err("empty multichannel WAV".into());
    }
    Ok((0..expected_channels)
        .map(|c| samples.chunks_exact(expected_channels).map(|f| f[c]).collect())
        .collect())
}

pub fn film_from_stereo(irs: &Irs) -> FilterSet<FILM> {
    let n = irs.ll.len().max(irs.lr.len()).max(irs.rl.len()).max(irs.rr.len()).max(1);
    let at = |v: &[f32], i: usize| v.get(i).copied().unwrap_or(0.0);
    let c_l: Vec<f32> = (0..n).map(|i| HALF_POWER * (at(&irs.ll, i) + at(&irs.rl, i))).collect();
    let c_r: Vec<f32> = (0..n).map(|i| HALF_POWER * (at(&irs.lr, i) + at(&irs.rr, i))).collect();
    let paths: [[Vec<f32>; 2]; FILM] = [
        [irs.ll.clone(), irs.lr.clone()],
        [irs.rl.clone(), irs.rr.clone()],
        [c_l, c_r],
        [irs.ll.iter().map(|&x| x * 0.88).collect(), irs.lr.iter().map(|&x| x * 0.72).collect()],
        [irs.rl.iter().map(|&x| x * 0.72).collect(), irs.rr.iter().map(|&x| x * 0.88).collect()],
        [irs.ll.iter().map(|&x| x * 0.75).collect(), irs.lr.iter().map(|&x| x * 0.82).collect()],
        [irs.rl.iter().map(|&x| x * 0.82).collect(), irs.rr.iter().map(|&x| x * 0.75).collect()],
    ];
    FilterSet::from_paths(&paths).unwrap_or_else(|_| unity_film())
}

fn resolve_film_wav(stereo_path: &Path) -> Option<std::path::PathBuf> {
    let dir = stereo_path.parent()?;
    let film_dir = dir.join("film");
    let stem = stereo_path.file_stem()?.to_str()?;
    let exact = film_dir.join(format!("{stem}-7.1.wav"));
    if exact.is_file() {
        return Some(exact);
    }
    let clean_token = stem
        .strip_prefix("ASH-")
        .unwrap_or(stem)
        .split('-')
        .next()
        .unwrap_or(stem);
    if !clean_token.is_empty() {
        if let Ok(entries) = std::fs::read_dir(&film_dir) {
            let mut matches: Vec<std::path::PathBuf> = entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| {
                    p.extension().and_then(|x| x.to_str()) == Some("wav")
                        && p.file_stem()
                            .and_then(|s| s.to_str())
                            .is_some_and(|s| s.contains(clean_token) && s.ends_with("-7.1"))
                })
                .collect();
            matches.sort();
            if let Some(found) = matches.into_iter().next() {
                return Some(found);
            }
        }
    }
    let default_ku100 = film_dir.join("ASH-Listening-Room-7.1.wav");
    default_ku100.is_file().then_some(default_ku100)
}

fn load_film_turn(
    stereo_dir: &Path,
    film_path: &Path,
    front: &[[Vec<f32>; 2]; FILM],
    listener: Option<Listener>,
) -> Option<Box<TurnRenderer<FILM>>> {
    let film_stem = film_path.file_stem()?.to_str()?;
    let turn_path = stereo_dir.join("turns").join("film").join(format!("{film_stem}-turn.wav"));
    let mut bytes = Vec::new();
    std::fs::File::open(&turn_path)
        .ok()?
        .take(192 << 20)
        .read_to_end(&mut bytes)
        .ok()?;
    let raw = parse_multichannel_wav(&bytes, 2 * FILM).ok()?;
    let frames = raw[0].len();
    if frames == 0 || frames % DIRECTIONS != 0 {
        return None;
    }
    let stride = frames / DIRECTIONS;
    if raw.iter().any(|ch| ch.iter().any(|v| !v.is_finite())) {
        return None;
    }
    let mut dir_slices: Vec<[[Vec<f32>; 2]; FILM]> = (0..DIRECTIONS)
        .map(|d| {
            std::array::from_fn(|spk| {
                std::array::from_fn(|ear_i| {
                    let ch = 2 * spk + ear_i;
                    raw[ch][d * stride..(d + 1) * stride].to_vec()
                })
            })
        })
        .collect();

    if let Some(Listener { ear, .. }) = listener {
        let fname = film_path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        if let Some(head) = Head::of_room(fname) {
            for (d, slice) in dir_slices.iter_mut().enumerate() {
                let rel = FILM_ANGLES.map(|a| (a - d as f32 + 180.0).rem_euclid(360.0) - 180.0);
                let _ = apply(slice, &rel, f64::from(RATE), head, Some(ear));
            }
        }
    }

    let mut e_front = 0.0f64;
    let mut e_turn0 = 0.0f64;
    for spk in 0..FILM {
        for ear_i in 0..2 {
            let take = stride.min(front[spk][ear_i].len());
            for &x in &front[spk][ear_i][..take] {
                e_front += f64::from(x) * f64::from(x);
            }
            for &x in &dir_slices[0][spk][ear_i][..take] {
                e_turn0 += f64::from(x) * f64::from(x);
            }
        }
    }
    let scale = if e_turn0 > 1e-12 && e_front > 1e-12 {
        (e_front / e_turn0).sqrt() as f32
    } else {
        1.0
    };
    if (scale - 1.0).abs() > 1e-5 {
        for d in &mut dir_slices {
            for spk in d.iter_mut() {
                for ear_v in spk.iter_mut() {
                    for x in ear_v.iter_mut() {
                        *x *= scale;
                    }
                }
            }
        }
    }
    for spk in 0..FILM {
        for ear_i in 0..2 {
            let take = stride.min(front[spk][ear_i].len());
            dir_slices[0][spk][ear_i][..take].copy_from_slice(&front[spk][ear_i][..take]);
            if take < stride {
                dir_slices[0][spk][ear_i][take..].fill(0.0);
            }
        }
    }

    let turned: [[Vec<f32>; 2]; FILM] = std::array::from_fn(|spk| {
        std::array::from_fn(|ear_i| {
            let mut flat = Vec::with_capacity(DIRECTIONS * stride);
            for d in &dir_slices {
                flat.extend_from_slice(&d[spk][ear_i]);
            }
            flat
        })
    });
    let set = TurnSet::new(front, &turned).ok()?;
    Some(Box::new(TurnRenderer::new(set)))
}

/// Loads the discrete 7-speaker (`7.1`) companion studio room + optional 360° head-turn table
/// matching `stereo_path` (or synthesizes a 7-speaker set from `fallback_irs` if no 14-ch WAV is present).
pub fn load_film_for(
    stereo_path: Option<&Path>,
    fallback_irs: &Irs,
    listener: Option<Listener>,
) -> (FilterSet<FILM>, Option<Box<TurnRenderer<FILM>>>) {
    let Some(stereo_path) = stereo_path else {
        return (unity_film(), None);
    };
    let Some(film_path) = resolve_film_wav(stereo_path) else {
        return (film_from_stereo(fallback_irs), None);
    };
    let mut bytes = Vec::new();
    if std::fs::File::open(&film_path)
        .and_then(|f| f.take(96 << 20).read_to_end(&mut bytes))
        .is_err()
    {
        return (film_from_stereo(fallback_irs), None);
    }
    let Ok(raw) = parse_multichannel_wav(&bytes, 2 * FILM) else {
        return (film_from_stereo(fallback_irs), None);
    };
    if raw[0].len() > MAX_TAPS || raw.iter().any(|ch| ch.iter().any(|v| !v.is_finite())) {
        return (film_from_stereo(fallback_irs), None);
    }
    let mut it = raw.into_iter();
    let mut pairs: [[Vec<f32>; 2]; FILM] =
        std::array::from_fn(|_| std::array::from_fn(|_| it.next().unwrap_or_default()));
    if let Some(Listener { ear, .. }) = listener {
        let fname = film_path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        if let Some(head) = Head::of_room(fname) {
            let _ = apply(&mut pairs, &FILM_ANGLES, f64::from(RATE), head, Some(ear));
        }
    }
    let front_pair = Irs {
        ll: pairs[0][0].clone(),
        lr: pairs[0][1].clone(),
        rl: pairs[1][0].clone(),
        rr: pairs[1][1].clone(),
    };
    if let Some(gain) = matching_gain(&front_pair, f64::from(RATE)) {
        for spk in &mut pairs {
            for ear_v in spk.iter_mut() {
                for tap in ear_v.iter_mut() {
                    *tap *= gain;
                }
            }
        }
    }
    let Ok(filters) = FilterSet::from_paths(&pairs) else {
        return (film_from_stereo(fallback_irs), None);
    };
    let turn = stereo_path
        .parent()
        .and_then(|dir| load_film_turn(dir, &film_path, &pairs, listener));
    (filters, turn)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A room file named `name` in a folder of its own for this test: the first
    /// sound of each speaker a click, the other ear later and softer, then
    /// reflections and a tail longer than what the ears change.
    pub(crate) fn room_file(test: &str, name: &str) -> std::path::PathBuf {
        let mut x = 7u32;
        let mut samples = vec![0.0f32; 4 * 6000];
        for (frame, four) in samples.chunks_exact_mut(4).enumerate() {
            for (path, value) in four.iter_mut().enumerate() {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                let (first, click) = match path {
                    0 | 3 => (24, 0.8),
                    _ => (38, 0.4),
                };
                *value = if frame == first {
                    click
                } else if frame > first + 100 {
                    (x as f32 / u32::MAX as f32 - 0.5) * 0.02 * (-(frame as f32) / 1200.0).exp()
                } else {
                    0.0
                };
            }
        }
        let folder = std::env::temp_dir().join(format!("headstage-{}-{test}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(name);
        std::fs::write(&file, wav(4, RATE, &samples)).unwrap();
        file
    }

    fn bits(irs: &Irs) -> Vec<u32> {
        [&irs.ll, &irs.lr, &irs.rl, &irs.rr]
            .into_iter()
            .flatten()
            .map(|v| v.to_bits())
            .collect()
    }

    fn listener(ear: Ear) -> Option<Listener> {
        Some(Listener { ear, angle: 30.0 })
    }

    #[test]
    fn recorded_is_the_room_file_matched_and_nothing_else() {
        let file = room_file("recorded", "CR1.wav");
        let today = match_loudness(parse(&std::fs::read(&file).unwrap()).unwrap()).unwrap();
        assert_eq!(bits(&load(Some(&file), None).unwrap()), bits(&today));
    }

    #[test]
    fn a_room_that_cannot_take_other_ears_stays_as_recorded() {
        let ear = Ear::all().next().unwrap();
        // A head nobody knows, a speaker angle that is not told, and one the
        // dummy head was not measured for.
        for (name, angle) in [
            ("my room.wav", 30.0),
            ("CR1.wav", f32::NAN),
            ("Surrey-office.wav", 120.0),
        ] {
            let file = room_file("unknown", name);
            let recorded = bits(&load(Some(&file), None).unwrap());
            let asked = load(Some(&file), Some(Listener { ear, angle })).unwrap();
            assert_eq!(bits(&asked), recorded, "{name} at {angle}");
            assert_eq!(exchangeable(name, angle), None);
        }
        // "No room" has no ears to change either.
        let none = load(None, listener(ear)).unwrap();
        assert_eq!(bits(&none), bits(&unity()));
    }

    #[test]
    fn every_ear_changes_the_room_and_is_matched_again() {
        for name in ["CR1.wav", "Spirit.wav", "Surrey-office-soft.wav"] {
            let file = room_file("matched", name);
            assert!(exchangeable(name, 30.0).is_some(), "{name}");
            let recorded = load(Some(&file), None).unwrap();
            let mut heard = vec![bits(&recorded)];
            for ear in Ear::all() {
                let irs = load(Some(&file), listener(ear)).unwrap();
                // What a matched room still needs: nothing.
                let left = matching_gain(&irs, f64::from(RATE)).unwrap();
                let db = 20.0 * left.log10();
                assert!(db.abs() < 0.1, "{name} {}: {db} dB", ear.id());
                assert!(!heard.contains(&bits(&irs)), "{name} {}", ear.id());
                heard.push(bits(&irs));
            }
        }
    }

    #[test]
    fn the_ears_are_taken_at_the_angle_of_the_room() {
        let file = room_file("angle", "WDR-SBS.wav");
        let ear = Ear::all().next().unwrap();
        let at = |angle| bits(&load(Some(&file), Some(Listener { ear, angle })).unwrap());
        assert!(exchangeable("WDR-SBS.wav", 33.0).is_some());
        assert_ne!(at(33.0), at(30.0));
    }

    fn wav(channels: u16, rate: u32, samples: &[f32]) -> Vec<u8> {
        let mut out = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x03\0".to_vec();
        out.extend(channels.to_le_bytes());
        out.extend(rate.to_le_bytes());
        out.extend([0; 6]);
        out.extend(32u16.to_le_bytes());
        out.extend(b"data");
        out.extend((samples.len() as u32 * 4).to_le_bytes());
        out.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
        out
    }

    #[test]
    fn channels_go_to_their_paths() {
        let irs = parse(&wav(4, RATE, &[1.0, 2.0, 3.0, 4.0])).unwrap();
        assert_eq!(
            (irs.ll[0], irs.lr[0], irs.rl[0], irs.rr[0]),
            (1.0, 2.0, 3.0, 4.0)
        );
    }

    #[test]
    fn broken_files_are_refused() {
        assert!(parse(b"nonsense").is_err());
        assert!(parse(&wav(2, RATE, &[0.0; 4])).is_err());
        assert!(parse(&wav(4, 44_100, &[0.0; 4])).is_err());
        assert!(parse(&wav(4, RATE, &[])).is_err());
        let good = wav(4, RATE, &[1.0; 8]);
        assert!(parse(&good[..good.len() - 3]).is_err());
        assert!(load(Some(Path::new("/no/such/room.wav")), None).is_err());
        assert!(match_loudness(parse(&wav(4, RATE, &[f32::NAN; 4])).unwrap()).is_err());
    }
}
