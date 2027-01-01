//! Headphone correction.
//!
//! Reads AutoEq's equaliser files and headphone measurements, fits an equaliser to a target
//! curve, and applies it to stereo sound. No network, no file access and no unsafe code; it
//! builds for the desktop and for Android. `headstage-eq-store` finds, downloads and keeps the
//! files this crate reads.

#![forbid(unsafe_code)]

mod curve;
mod filter;
mod fit;
mod loudness;
mod parse;
mod processor;
mod target;

pub use curve::Curve;
pub use filter::{Band, EqProfile, FilterKind, MAX_BANDS, coefficients, response_db};
pub use fit::{Limits, fit};
pub use loudness::loudness_db;
pub use parse::{ParseError, parse_csv_column, parse_measurement_csv, parse_parametric_eq};
pub use processor::EqProcessor;
pub use target::{Form, Rig, TargetCurve};

/// Coefficients and filter kinds, as [`coefficients`] takes and gives them.
pub use biquad;
