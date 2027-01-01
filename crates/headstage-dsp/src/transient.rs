//! Custom speaker / transient FIR impulse-response stage (`.irs` / `.wav`).
//!
//! Kept strictly in local user storage (`open-headstage/transients`) so private speaker measurements
//! never enter source control. Every loaded response is validated, sample-rate converted, loudness-
//! matched to unity (BS.1770), and peak-capped (`<= +12 dB` at any single frequency) to protect
//! hearing and connected equipment.

use crate::level::{check_safety_level, diagonal_loudness_gain, peak_gain};
use crate::resample::{convert, trim};
use crate::wav::{parse_wav_bytes, read_wav_file};
use headstage_core::{FilterError, FilterSet, Irs};
use std::fs;
use std::path::Path;
#[cfg(feature = "desktop")]
use std::path::PathBuf;

pub const TRANSIENTS_VARIABLE: &str = "OPEN_HEADSTAGE_TRANSIENTS";
/// Raw input files may be attenuated DRC-FIR kernels (e.g. -25 dB) or unity (+0 dB), up to +24 dB.
const MAX_RAW_LOUDNESS_DB: f64 = 24.0;
const MAX_RAW_PEAK_DB: f64 = 36.0;
/// After normalization, no single resonant frequency may exceed +12 dB (4.0x linear).
const MAX_NORMALIZED_PEAK_GAIN: f64 = 4.0;

#[cfg(feature = "desktop")]
pub fn transients_folder() -> Option<PathBuf> {
    match std::env::var_os(TRANSIENTS_VARIABLE) {
        Some(dir) if !dir.is_empty() => Some(dir.into()),
        _ => Some(dirs::data_dir()?.join("open-headstage/transients")),
    }
}

pub fn list_transients(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if !p.is_file() {
                return None;
            }
            let name = e.file_name().to_str()?.to_owned();
            let low = name.to_ascii_lowercase();
            (low.ends_with(".irs") || low.ends_with(".wav")).then_some(name)
        })
        .collect();
    names.sort_by(|a, b| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()).then_with(|| a.cmp(b)));
    names
}

/// Validates a user `.irs` or `.wav` file and copies it into the local `transients` directory.
pub fn import_transient(src: &Path, dest_dir: &Path) -> Result<String, String> {
    let loaded = TransientResponse::load(src)?;
    let raw_name = src
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "file name is not valid UTF-8".to_owned())?;
    let clean_name: String = raw_name
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':' | '\0') { '_' } else { c })
        .collect();
    let low = clean_name.to_ascii_lowercase();
    if !(low.ends_with(".irs") || low.ends_with(".wav")) {
        return Err(format!("{clean_name} must end with .irs or .wav"));
    }
    fs::create_dir_all(dest_dir)
        .map_err(|e| format!("cannot create {}: {e}", dest_dir.display()))?;
    let dest = dest_dir.join(&clean_name);
    if src != dest {
        fs::copy(src, &dest).map_err(|e| format!("cannot copy to {}: {e}", dest.display()))?;
    }
    let _ = loaded;
    Ok(clean_name)
}

#[derive(Clone, Debug)]
pub struct TransientResponse {
    pub name: String,
    pub rate: u32,
    left: Vec<f32>,
    right: Vec<f32>,
}

impl TransientResponse {
    pub fn load(path: &Path) -> Result<Self, String> {
        let wav = read_wav_file(path)?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        Self::from_wav(name, wav)
    }

    pub fn from_bytes(name: &str, bytes: &[u8]) -> Result<Self, String> {
        let wav = parse_wav_bytes(name, bytes)?;
        Self::from_wav(name.to_owned(), wav)
    }

    fn from_wav(name: String, wav: crate::wav::WavData) -> Result<Self, String> {
        let (left, right) = match wav.channels {
            1 => (wav.paths[0].clone(), wav.paths[0].clone()),
            2 => {
                let mut it = wav.paths.into_iter();
                (it.next().unwrap_or_default(), it.next().unwrap_or_default())
            }
            4 => {
                return Err(format!(
                    "{name} has 4 channels (room format); custom transient responses take 1 or 2 channels"
                ))
            }
            c => {
                return Err(format!(
                    "{name} has {c} channels; custom transient responses take 1 or 2 channels"
                ))
            }
        };
        let loudness = diagonal_loudness_gain(&left, &right, wav.sample_rate);
        let peak = peak_gain(&[left.clone(), right.clone()]);
        check_safety_level(&name, loudness, peak, MAX_RAW_LOUDNESS_DB, MAX_RAW_PEAK_DB)?;
        Ok(Self {
            name,
            rate: wav.sample_rate,
            left,
            right,
        })
    }

    /// Builds the normalized time-aligned stereo `Irs` at `target_rate` with dry/wet `mix` (`0.0..=1.0`).
    pub fn prepare_irs(&self, target_rate: u32, mix: f32) -> Result<Irs, String> {
        let mix = if mix.is_finite() { mix.clamp(0.0, 1.0) } else { 0.0 };
        if mix == 0.0 {
            return Ok(Irs {
                ll: vec![1.0],
                lr: Vec::new(),
                rl: Vec::new(),
                rr: vec![1.0],
            });
        }
        let mut paths = [
            convert(&self.left, self.rate, target_rate),
            convert(&self.right, self.rate, target_rate),
        ];
        trim(&mut paths);
        let loudness = diagonal_loudness_gain(&paths[0], &paths[1], target_rate);
        let peak = peak_gain(&paths);
        let denom = loudness.max(peak / MAX_NORMALIZED_PEAK_GAIN).max(1e-9);
        let wet_scale = f64::from(mix) / denom;
        let dry_gain = 1.0 - mix;
        let peak_index = |v: &[f32]| -> (usize, f32) {
            v.iter()
                .copied()
                .enumerate()
                .max_by(|(_, a), (_, b)| a.abs().total_cmp(&b.abs()))
                .unwrap_or((0, 1.0))
        };
        let ((idx_l, val_l), (idx_r, val_r)) = (peak_index(&paths[0]), peak_index(&paths[1]));
        let dry_idx = (idx_l + idx_r) / 2;
        let polarity = if val_l + val_r < 0.0 { -1.0 } else { 1.0 };
        for ch in &mut paths {
            if ch.len() <= dry_idx {
                ch.resize(dry_idx + 1, 0.0);
            }
            for x in ch.iter_mut() {
                *x = (f64::from(*x) * wet_scale) as f32;
            }
            ch[dry_idx] += polarity * dry_gain;
        }
        let [ll, rr] = paths;
        Ok(Irs {
            ll,
            lr: Vec::new(),
            rl: Vec::new(),
            rr,
        })
    }

    /// Builds a zero-delay stereo `FilterSet<2>` at `target_rate` with dry/wet `mix` (`0.0..=1.0`).
    pub fn prepare(&self, target_rate: u32, mix: f32) -> Result<FilterSet<2>, String> {
        let irs = self.prepare_irs(target_rate, mix)?;
        FilterSet::prepare(&irs).map_err(|e| match e {
            FilterError::NotFinite => format!("{} holds values that are not numbers", self.name),
            FilterError::TooLong => format!("{} is too long for {target_rate} Hz", self.name),
        })
    }
}
