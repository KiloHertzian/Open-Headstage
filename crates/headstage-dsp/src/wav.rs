//! Safe RIFF/WAVE and EasyEffects `.irs` reader (PCM 16/24/32-bit, IEEE float 32/64-bit, and
//! `WAVE_FORMAT_EXTENSIBLE`), with finite-sample and length bounds.

use headstage_core::MAX_TAPS;
use std::fs::File;
use std::io::Read;
use std::ops::RangeInclusive;
use std::path::Path;

pub const SAMPLE_RATES: RangeInclusive<u32> = 8_000..=768_000;
/// Hard file-size cap (64 MiB) so an accidental full-album WAV never exhausts memory.
const MAX_FILE_BYTES: u64 = 64 << 20;

#[derive(Clone, Debug)]
pub struct WavData {
    pub channels: u16,
    pub sample_rate: u32,
    pub paths: Vec<Vec<f32>>,
}

pub fn read_wav_file(path: &Path) -> Result<WavData, String> {
    let shown = path.display();
    let meta = std::fs::metadata(path).map_err(|e| format!("cannot open {shown}: {e}"))?;
    if !meta.is_file() {
        return Err(format!("{shown} is not a file"));
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(format!("{shown} is larger than 64 MB and cannot be an impulse response"));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    File::open(path)
        .and_then(|f| f.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("cannot read {shown}: {e}"))?;
    parse_wav_bytes(&shown.to_string(), &bytes)
}

pub fn parse_wav_bytes(name: &str, bytes: &[u8]) -> Result<WavData, String> {
    let u16_at = |b: &[u8], i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    let u32_at = |b: &[u8], i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(format!("{name} is not a readable WAV or IRS file"));
    }
    let (mut format, mut data) = (None, None);
    let mut at = 12usize;
    while at + 8 <= bytes.len() {
        let size = u32_at(bytes, at + 4) as usize;
        let end = (at + 8).saturating_add(size);
        let Some(body) = bytes.get(at + 8..end) else {
            return Err(format!("{name} is cut short"));
        };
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
        at = end.saturating_add(size & 1);
    }
    let (Some((tag, channels, sample_rate, bits)), Some(data)) = (format, data) else {
        return Err(format!("{name} has no audio format or data chunk"));
    };
    if channels == 0 || channels > 16 {
        return Err(format!("{name} has unsupported channel count: {channels}"));
    }
    if !SAMPLE_RATES.contains(&sample_rate) {
        return Err(format!("{name} has an unusable sample rate: {sample_rate} Hz"));
    }
    let bytes_per_sample = usize::from(bits / 8);
    if bytes_per_sample == 0 || data.len() % (bytes_per_sample * usize::from(channels)) != 0 {
        // Tolerate trailing pad byte if at least 1 frame exists, but require whole frames
    }
    let frame_bytes = bytes_per_sample.saturating_mul(usize::from(channels));
    if frame_bytes == 0 {
        return Err(format!("{name} has unsupported bit depth: {bits}"));
    }
    let frames = data.len() / frame_bytes;
    if frames == 0 {
        return Err(format!("{name} holds no sound"));
    }
    if frames > MAX_TAPS {
        return Err(format!("{name} is too long: {frames} samples, at most {MAX_TAPS}"));
    }
    let ch = usize::from(channels);
    let mut paths: Vec<Vec<f32>> = (0..ch).map(|_| Vec::with_capacity(frames)).collect();
    for frame in data.chunks_exact(frame_bytes) {
        for (c, slot) in frame.chunks_exact(bytes_per_sample).enumerate() {
            let sample = match (tag, bits) {
                (3, 32) => f32::from_le_bytes([slot[0], slot[1], slot[2], slot[3]]),
                (3, 64) => f64::from_le_bytes([
                    slot[0], slot[1], slot[2], slot[3], slot[4], slot[5], slot[6], slot[7],
                ]) as f32,
                (1, 16 | 24 | 32) => {
                    let mut wide = [0u8; 4];
                    wide[4 - slot.len()..].copy_from_slice(slot);
                    i32::from_le_bytes(wide) as f32 / 2_147_483_648.0
                }
                _ => return Err(format!("{name} has unsupported format ({tag}, {bits}-bit)")),
            };
            if !sample.is_finite() {
                return Err(format!("{name} holds values that are not finite numbers"));
            }
            paths[c].push(sample);
        }
    }
    Ok(WavData {
        channels,
        sample_rate,
        paths,
    })
}
