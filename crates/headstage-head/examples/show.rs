//! Prints the angles of the head, to check a tracker. No sound.
//!
//! ```text
//! cargo run -p headstage-head --example show            # our tracker (Linux)
//! cargo run -p headstage-head --example show -- --udp   # opentrack, port 4242
//! ```
//!
//! Turn your head to the LEFT: "turn" must go up. Stop with Ctrl+C.

use std::time::Duration;

use headstage_head::{HeadSettings, Tracking, UdpTracker};

fn main() -> std::io::Result<()> {
    let settings = HeadSettings::default();
    let tracking = if std::env::args().any(|a| a == "--udp") {
        Tracking::start(UdpTracker::new()?, settings)?
    } else {
        #[cfg(target_os = "linux")]
        {
            Tracking::start(headstage_head::MidiTracker::new(), settings)?
        }
        #[cfg(not(target_os = "linux"))]
        {
            eprintln!("Only Linux reads the tracker here. Use --udp.");
            return Ok(());
        }
    };
    loop {
        std::thread::sleep(Duration::from_millis(200));
        let pose = tracking.pose();
        let state = if tracking.is_live() {
            ""
        } else {
            "  (no data)"
        };
        println!(
            "turn {:7.1}  nod {:6.1}  tilt {:6.1}{state}",
            pose.turn, pose.nod, pose.tilt
        );
    }
}
