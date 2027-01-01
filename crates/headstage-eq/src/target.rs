//! Target curves: how a headphone should measure. A target belongs to the ear simulator ("rig")
//! it was made for, because every rig shows the same headphone differently.

use crate::parse::{ParseError, parse_measurement_csv};
use crate::{Curve, biquad::Type, coefficients};
use std::f64::consts::TAU;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    OverEar,
    InEar,
    Earbud,
}

/// The device a headphone was measured on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rig {
    /// GRAS 45BC and 43AG with the soft ears of the 45BC.
    Gras45,
    Gras43ag7,
    /// Couplers of the "711" kind (IEC 60318-4), alone or behind an artificial ear.
    Iec711,
    GrasRa0045,
    Bk5128,
    Bk4620,
    HmsII3,
    /// A miniDSP EARS with a 711 coupler.
    Ears711,
    Unknown,
}

impl fmt::Display for Form {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Form::OverEar => "over-ear",
            Form::InEar => "in-ear",
            Form::Earbud => "earbud",
        })
    }
}

impl fmt::Display for Rig {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Rig::Gras45 => "GRAS 45",
            Rig::Gras43ag7 => "GRAS 43AG-7",
            Rig::Iec711 => "711 coupler",
            Rig::GrasRa0045 => "GRAS RA0045",
            Rig::Bk5128 => "Bruel & Kjaer 5128",
            Rig::Bk4620 => "Bruel & Kjaer 4620",
            Rig::HmsII3 => "HMS II.3",
            Rig::Ears711 => "EARS + 711",
            Rig::Unknown => "unknown rig",
        })
    }
}

#[derive(Clone, Debug)]
pub struct TargetCurve {
    pub name: String,
    pub curve: Curve,
    /// What the curve was made for. [`Rig::Unknown`] is a curve made for no rig.
    pub rig: Rig,
    pub form: Form,
    /// Added below about 105 Hz.
    pub bass_shelf_db: f32,
    /// Added around 1 kHz; positive is brighter.
    pub tilt_db_per_octave: f32,
    pub credit: String,
    pub licence: String,
}

/// The bass shelf AutoEq uses.
const SHELF: (f32, f32) = (105.0, 0.7);

const AUTOEQ_CREDIT: &str = "Jaakko Pasanen, AutoEq (github.com/jaakkopasanen/AutoEq)";
const AUTOEQ_LICENCE: &str = "MIT, Copyright (c) 2018-2022 Jaakko Pasanen";

impl TargetCurve {
    /// A target from the user's own file, in the format of [`parse_measurement_csv`].
    pub fn from_csv(name: &str, rig: Rig, form: Form, csv: &str) -> Result<Self, ParseError> {
        Ok(Self {
            name: name.trim().to_owned(),
            curve: parse_measurement_csv(csv)?,
            rig,
            form,
            bass_shelf_db: 0.0,
            tilt_db_per_octave: 0.0,
            credit: "Imported by you".into(),
            licence: "Not known: it came from your own file".into(),
        })
    }

    /// The level at `hz`: the curve, the bass shelf and the tilt.
    pub fn value_db(&self, hz: f32) -> f32 {
        let mut level = self.curve.value_db(hz);
        if self.tilt_db_per_octave != 0.0 {
            level += self.tilt_db_per_octave * (hz / 1000.0).log2();
        }
        if self.bass_shelf_db != 0.0 {
            // The rate only shapes the top octave, where a bass shelf does nothing.
            const RATE: f32 = 96_000.0;
            let gain = f64::from(self.bass_shelf_db);
            if let Some(shelf) = coefficients(Type::LowShelf(gain), SHELF.0, SHELF.1, RATE) {
                let angle = TAU * f64::from(hz / RATE);
                level += crate::filter::gain_db(&shelf, angle) as f32;
            }
        }
        level
    }

    /// A warning if the target was not made for headphones of this form measured on this rig.
    /// The sound would be wrong then, not dangerous, so the choice stays with the user.
    pub fn mismatch(&self, rig: Rig, form: Form) -> Option<String> {
        let name = &self.name;
        if self.rig == Rig::Unknown {
            return Some(format!(
                "\"{name}\" was not made for any measuring device, so it will not sound neutral."
            ));
        }
        if rig == Rig::Unknown {
            return Some(format!(
                "It is not known what this headphone was measured with, so \"{name}\" (made for \
                 {}) may not fit.",
                self.rig
            ));
        }
        if (self.rig, self.form) == (rig, form) {
            return None;
        }
        let made = format!(
            "\"{name}\" was made for {} headphones measured on {}, and this measurement is of \
             {} headphones on {}.",
            self.form, self.rig, form, rig
        );
        Some(if self.is_close(rig, form) {
            format!("{made} AutoEq combines the two as well, so the difference should be small.")
        } else {
            format!("{made} The correction would be wrong; choose a target made for {rig}.")
        })
    }

    /// Whether AutoEq uses one target for both, though they are not the same.
    fn is_close(&self, rig: Rig, form: Form) -> bool {
        use Rig::*;
        let over = |form| form == Form::OverEar;
        let family = |rig| match rig {
            Gras45 | Gras43ag7 | Iec711 => 1,
            GrasRa0045 if !over(form) => 1,
            Bk5128 | Bk4620 => 2,
            HmsII3 => 3,
            Ears711 => 4,
            GrasRa0045 => 5,
            Unknown => 6,
        };
        over(self.form) == over(form) && family(self.rig) == family(rig)
    }

    /// The targets that come with the app. `LICENSES.md` says why these and no others.
    pub fn bundled() -> Vec<TargetCurve> {
        let autoeq = |name: &str, rig, csv| {
            let target = Self::from_csv(name, rig, Form::InEar, csv).ok()?;
            Some(Self {
                // What AutoEq adds to these two curves.
                bass_shelf_db: 8.0,
                credit: AUTOEQ_CREDIT.into(),
                licence: AUTOEQ_LICENCE.into(),
                ..target
            })
        };
        [
            autoeq(
                "AutoEq in-ear",
                Rig::Iec711,
                include_str!("../data/autoeq-in-ear.csv"),
            ),
            autoeq(
                "HMS II.3 AutoEq in-ear",
                Rig::HmsII3,
                include_str!("../data/hms-ii3-autoeq-in-ear.csv"),
            ),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(rig: Rig, form: Form) -> TargetCurve {
        TargetCurve::from_csv("Mine", rig, form, "frequency,raw\n20,0\n20000,0\n").unwrap()
    }

    #[test]
    fn every_bundled_target_loads_with_credit_and_licence() {
        let targets = TargetCurve::bundled();
        let names: Vec<_> = targets.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["AutoEq in-ear", "HMS II.3 AutoEq in-ear"]);
        for target in &targets {
            assert!(!target.credit.is_empty() && !target.licence.is_empty());
        }
        assert_eq!(targets[0].curve.points.len(), 695);
        assert_eq!(targets[1].curve.points.len(), 695);
    }

    #[test]
    fn bass_shelf_and_tilt_add_to_the_curve() {
        let mut target = flat(Rig::Gras45, Form::OverEar);
        assert_eq!(target.value_db(50.0), 0.0);
        target.bass_shelf_db = 6.0;
        assert!((target.value_db(10.0) - 6.0).abs() < 0.1);
        assert!((target.value_db(105.0) - 3.0).abs() < 0.01);
        assert!(target.value_db(5000.0).abs() < 0.01);
        target.bass_shelf_db = 0.0;
        target.tilt_db_per_octave = -1.0;
        assert!((target.value_db(4000.0) + 2.0).abs() < 1e-4);
        assert!((target.value_db(500.0) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn a_target_only_fits_the_rig_and_form_it_was_made_for() {
        let target = flat(Rig::HmsII3, Form::InEar);
        assert_eq!(target.mismatch(Rig::HmsII3, Form::InEar), None);
        for (rig, form) in [
            (Rig::Iec711, Form::InEar),
            (Rig::HmsII3, Form::OverEar),
            (Rig::Unknown, Form::InEar),
        ] {
            assert!(target.mismatch(rig, form).is_some(), "{rig:?} {form:?}");
        }
        let warning = target.mismatch(Rig::Bk5128, Form::InEar).unwrap();
        assert!(warning.contains("would be wrong"), "{warning}");
    }

    #[test]
    fn rigs_autoeq_treats_alike_get_a_milder_warning() {
        let target = flat(Rig::Iec711, Form::InEar);
        let warning = target.mismatch(Rig::GrasRa0045, Form::InEar).unwrap();
        assert!(warning.contains("small"), "{warning}");
        let over = target.mismatch(Rig::Iec711, Form::OverEar).unwrap();
        assert!(over.contains("would be wrong"), "{over}");
    }

    #[test]
    fn a_curve_made_for_no_rig_always_warns() {
        let line = flat(Rig::Unknown, Form::OverEar);
        assert!(line.mismatch(Rig::Gras45, Form::OverEar).is_some());
        assert!(line.mismatch(Rig::Unknown, Form::OverEar).is_some());
    }
}
