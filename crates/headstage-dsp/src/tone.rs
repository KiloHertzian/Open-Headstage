//! Tone controls (Bass / Treble shelves) and In-Ear Monitor (IEM) pinna compensation, layered cleanly
//! onto an optional AutoEq headphone correction profile.

use headstage_eq::{Band, EqProfile, FilterKind};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ToneSettings {
    pub bass_db: f32,
    pub treble_db: f32,
    /// Adds subtle outer-ear (pinna) presence/ear-canal compensation when using in-ear monitors.
    pub in_ear_pinna: bool,
}

impl ToneSettings {
    pub fn is_neutral(&self) -> bool {
        self.bass_db.abs() < 0.05 && self.treble_db.abs() < 0.05 && !self.in_ear_pinna
    }

    /// Merges tone shelves and optional IEM pinna contour onto `base`. Returns `None` if both `base`
    /// is `None` and tone settings are neutral.
    pub fn merge_onto(&self, base: Option<&EqProfile>) -> Option<EqProfile> {
        if base.is_none() && self.is_neutral() {
            return None;
        }
        let mut out = base.cloned().unwrap_or_default();
        if self.bass_db.abs() >= 0.05 {
            out.bands.push(Band {
                kind: FilterKind::LowShelf,
                freq_hz: 105.0,
                q: 0.707,
                gain_db: self.bass_db.clamp(-12.0, 12.0),
            });
        }
        if self.treble_db.abs() >= 0.05 {
            out.bands.push(Band {
                kind: FilterKind::HighShelf,
                freq_hz: 6500.0,
                q: 0.707,
                gain_db: self.treble_db.clamp(-12.0, 12.0),
            });
        }
        if self.in_ear_pinna {
            // Outer-ear concha gain (~2.8 kHz) bypassed by IEM insertion, plus mild 7.5 kHz canal tame
            out.bands.push(Band {
                kind: FilterKind::Peak,
                freq_hz: 2850.0,
                q: 1.15,
                gain_db: 3.0,
            });
            out.bands.push(Band {
                kind: FilterKind::Peak,
                freq_hz: 7600.0,
                q: 1.8,
                gain_db: -2.0,
            });
        }
        Some(out)
    }
}
