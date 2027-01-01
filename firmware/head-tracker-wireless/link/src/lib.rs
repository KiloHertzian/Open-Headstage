//! The wireless head tracker: everything that needs no hardware.
//!
//! [`band::Band`] is what the board on the headphones decides, and
//! [`dongle::Dongle`] what the one in the computer decides. The programs only
//! move bytes between these and the hardware, so what they do can be tested on
//! a computer. Times are in microseconds since the board started.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod band;
pub mod battery;
pub mod budget;
pub mod channel;
pub mod dongle;
pub mod frame;
pub mod lights;
pub mod pairing;
pub mod record;
pub mod sequence;
pub mod sleep;
