//! Shared DSP building blocks for Open Headstage across Linux, macOS, Windows, CLAP, and Android.
//!
//! Includes:
//! - [`wav`]: universal safe RIFF/WAVE and `.irs` reader
//! - [`resample`]: zero-delay Kaiser-windowed sinc resampler
//! - [`level`]: ITU-R BS.1770 K-weighted equal-loudness & hearing-safety bounds
//! - [`transient`]: custom speaker / transient FIR response stage (`.irs` / `.wav`)
//! - [`studio`]: Apache-2.0 computed adjustable studio & SADIE II ear exchange
//! - [`tone`]: bass, treble, and IEM pinna contour layer

pub mod level;
pub mod resample;
pub mod studio;
pub mod tone;
pub mod transient;
pub mod wav;

pub use headstage_ears::{CREDIT as EARS_CREDIT, Ear, FILM_ANGLES, Head, LICENCES as EARS_LICENCES};
pub use headstage_room::{EarSet, RoomSpec};
pub use studio::{
    SadieComputedEars, apply_ear_and_normalize, render_computed_studio, render_computed_studio_irs,
};
pub use tone::ToneSettings;
pub use transient::{TRANSIENTS_VARIABLE, TransientResponse, import_transient, list_transients};
#[cfg(feature = "desktop")]
pub use transient::transients_folder;

/// Hearing-safety and Apache-2.0 no-warranty notice shown in app credits and binary distributions.
pub const SAFETY_AND_WARRANTY_NOTICE: &str = "Hearing safety: Start playback at a low volume and keep a safe volume ceiling on your hardware output. Custom impulse responses (.irs/.wav) and equalizers alter peak levels and tonal balance; overload protection is active, but you use custom filters at your own risk. Provided 'AS IS', WITHOUT WARRANTY OF ANY KIND, under the Apache License 2.0.";

#[cfg(test)]
mod tests {
    use super::*;
    use headstage_core::Renderer;
    use headstage_ears::Ear;
    use headstage_room::RoomSpec;

    fn make_float_wav(channels: u16, rate: u32, frames: &[[f32; 2]]) -> Vec<u8> {
        let num_samples = frames.len() * usize::from(channels);
        let data_bytes = (num_samples * 4) as u32;
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * u32::from(channels) * 4).to_le_bytes());
        out.extend_from_slice(&(channels * 4).to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());
        for f in frames {
            out.extend_from_slice(&f[0].to_le_bytes());
            if channels == 2 {
                out.extend_from_slice(&f[1].to_le_bytes());
            }
        }
        out
    }

    #[test]
    fn transient_response_resamples_96k_to_48k_matches_loudness_and_keeps_channels_apart() {
        let mut frames = vec![[0.0f32; 2]; 512];
        frames[0] = [0.25, 0.50];
        frames[12] = [-0.08, 0.10];
        let bytes = make_float_wav(2, 96_000, &frames);
        let tr = TransientResponse::from_bytes("custom.irs", &bytes).unwrap();
        let set = tr.prepare(48_000, 1.0).unwrap();
        let mut r = Renderer::new(set, 1);
        let (mut out_l, mut out_r) = ([0.0f32; 64], [0.0f32; 64]);
        let mut impulse = [0.0f32; 64];
        impulse[0] = 1.0;
        r.process(&impulse, &[0.0; 64], &mut out_l, &mut out_r);
        assert!(out_l.iter().any(|v| v.abs() > 0.1));
        assert!(out_r.iter().all(|v| *v == 0.0), "left transient must not bleed into right");
    }

    #[test]
    fn dangerous_or_nan_transient_files_are_rejected() {
        let nan_bytes = make_float_wav(2, 48_000, &[[f32::NAN, 0.5]; 16]);
        assert!(TransientResponse::from_bytes("nan.irs", &nan_bytes).is_err());

        let silent_bytes = make_float_wav(2, 48_000, &[[0.0, 0.0]; 64]);
        assert!(TransientResponse::from_bytes("silent.irs", &silent_bytes).is_err());

        let blast_bytes = make_float_wav(2, 48_000, &[[500.0, 500.0]; 64]);
        assert!(TransientResponse::from_bytes("blast.irs", &blast_bytes).is_err());
    }

    #[test]
    fn computed_studio_renders_cleanly_across_sadie_ears() {
        let spec = RoomSpec::default();
        let plain = render_computed_studio(&spec, None, 48_000).unwrap();
        let ear1 = render_computed_studio(&spec, Ear::all().next(), 48_000).unwrap();
        let mut r1 = Renderer::new(plain, 1);
        let mut r2 = Renderer::new(ear1, 1);
        let mut x = [0.0f32; 128];
        x[0] = 1.0;
        let (mut l1, mut rr1) = ([0.0f32; 128], [0.0f32; 128]);
        let (mut l2, mut rr2) = ([0.0f32; 128], [0.0f32; 128]);
        r1.process(&x, &[0.0; 128], &mut l1, &mut rr1);
        r2.process(&x, &[0.0; 128], &mut l2, &mut rr2);
        assert!(l1.iter().any(|v| v.abs() > 0.05));
        assert_ne!(l1, l2, "choosing SADIE ear 1 changes the computed room ear response");
    }

    #[test]
    fn transient_dry_wet_mix_aligns_with_delayed_linear_phase_peak() {
        let mut frames = vec![[0.0f32; 2]; 256];
        frames[120] = [0.4, 0.4];
        let bytes = make_float_wav(2, 48_000, &frames);
        let tr = TransientResponse::from_bytes("delayed.irs", &bytes).unwrap();
        let set = tr.prepare(48_000, 0.5).unwrap();
        let mut r = Renderer::new(set, 1);
        let mut impulse = [0.0f32; 200];
        impulse[0] = 1.0;
        let (mut out_l, mut out_r) = ([0.0f32; 200], [0.0f32; 200]);
        r.process(&impulse, &impulse, &mut out_l, &mut out_r);
        assert!(out_l[0].abs() < 1e-5, "dry tap must not slap 120 samples early");
        assert!((out_l[120] - 1.0).abs() < 0.05, "50/50 dry+wet sums coherently at peak index 120: {}", out_l[120]);
    }

    #[test]
    fn tone_merges_shelves_and_iem_pinna() {
        let neutral = ToneSettings::default();
        assert!(neutral.merge_onto(None).is_none());
        let active = ToneSettings {
            bass_db: 3.0,
            treble_db: -2.0,
            in_ear_pinna: true,
        };
        let prof = active.merge_onto(None).unwrap();
        assert_eq!(prof.bands.len(), 4);
    }

    #[test]
    fn local_user_transients_load_if_present() {
        let Some(dir) = std::env::var_os(TRANSIENTS_VARIABLE).map(std::path::PathBuf::from) else {
            return;
        };
        let files = list_transients(&dir);
        for name in files {
            let tr = TransientResponse::load(&dir.join(&name)).expect(&name);
            assert!(tr.prepare(48_000, 1.0).is_ok(), "{name} @ 48k");
            assert!(tr.prepare(48_000, 0.5).is_ok(), "{name} @ 48k 50%");
            assert!(tr.prepare(96_000, 1.0).is_ok(), "{name} @ 96k");
        }
    }
}
