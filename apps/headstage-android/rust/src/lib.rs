//! Native side of the Headstage Android app.

pub mod eq;
pub mod feed;
pub mod lane;
pub mod mixer;
pub mod room;

/// The plugin's loudness matching, shared rather than copied.
#[path = "../../../../src/dsp/level.rs"]
mod level;
/// The words for measuring devices and forms, shared rather than copied.
#[allow(dead_code)]
#[path = "../../../../crates/headstage-eq-store/src/names.rs"]
mod names;

#[cfg(target_os = "android")]
mod fetch;
#[cfg(target_os = "android")]
mod jni_api;
#[cfg(target_os = "android")]
mod output;
