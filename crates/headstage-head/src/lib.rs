//! Where the listener's head is, so that the loudspeakers of Open Headstage
//! can stay where they are when the listener turns. No sound code.
//!
//! Readings come from a [`Source`]:
//!
//! - `MidiTracker` (Linux): the Open Headstage Tracker, a USB MIDI device;
//!   on other systems the app reads the MIDI bytes itself and gives them to
//!   a [`Decoder`];
//! - [`UdpTracker`]: anything that speaks opentrack's UDP format, so a webcam
//!   or a phone can stand in for the tracker;
//! - [`Simulated`]: scripted turns, for tests and for trying it out.
//!
//! [`Head`] turns readings into one angle: centre, slow pull to centre,
//! smoothing, optional prediction, and an easy way back to the front when the
//! readings stop. The sound thread reads that angle through a [`TurnHandle`]
//! without locks. [`Tracking`] runs a source and a `Head` on their own thread.
//!
//! Angles are in degrees. Turn is positive to the LEFT, nod positive up,
//! tilt positive with the right ear down.
//!
//! A tracker without a compass, ours included, slowly loses the direction it
//! faces. This drift cannot be measured, only undone: set the centre again,
//! or switch the slow pull on.

#![forbid(unsafe_code)]

mod decoder;
mod head;
#[cfg(target_os = "linux")]
mod linux;
mod opentrack;
mod pose;
mod simulated;
mod tracking;

pub use decoder::Decoder;
pub use head::{Head, HeadSettings, Reading, TurnHandle};
#[cfg(target_os = "linux")]
pub use linux::MidiTracker;
pub use opentrack::{OPENTRACK_PORT, UdpTracker, parse_opentrack};
pub use pose::{Pose, Quat};
pub use simulated::Simulated;
pub use tracking::{Source, Tracking};
