//! opentrack's "UDP over network" format, so that a webcam or a phone can
//! stand in for the tracker.
//!
//! One datagram is six little-endian `f64`: x, y, z (centimetres), then yaw,
//! pitch, roll (degrees). opentrack counts a turn to the RIGHT as positive
//! yaw, the other way round from here.
//!
//! Format and signs were read in opentrack's source (`tracker-udp`,
//! `proto-udp`, `proto-flightgear`); nothing is copied from it. Should an
//! axis run the wrong way, opentrack can invert it.

use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant};

use crate::head::Reading;
use crate::pose::Quat;
use crate::tracking::Source;

/// The port opentrack sends to unless told otherwise.
pub const OPENTRACK_PORT: u16 = 4242;

const PACKET_LEN: usize = 48;

/// Turn (positive left), nod (positive up) and tilt (positive right ear down)
/// in degrees from one datagram. `None` for anything that is not six numbers
/// or has angles beyond a full turn.
pub fn parse_opentrack(packet: &[u8]) -> Option<(f32, f32, f32)> {
    let packet: &[u8; PACKET_LEN] = packet.try_into().ok()?;
    let mut values = [0.0f64; 6];
    for (value, bytes) in values.iter_mut().zip(packet.chunks_exact(8)) {
        *value = f64::from_le_bytes(bytes.try_into().ok()?);
        if !value.is_finite() {
            return None;
        }
    }
    let [_, _, _, yaw, pitch, roll] = values;
    if [yaw, pitch, roll].iter().any(|angle| angle.abs() > 360.0) {
        return None;
    }
    Some((-yaw as f32, pitch as f32, roll as f32))
}

/// Readings from opentrack or anything that sends the same datagrams.
pub struct UdpTracker {
    socket: UdpSocket,
    clock: Instant,
}

impl UdpTracker {
    /// Listens on this machine only, on opentrack's port.
    pub fn new() -> io::Result<Self> {
        Self::bind(SocketAddr::V4(SocketAddrV4::new(
            Ipv4Addr::LOCALHOST,
            OPENTRACK_PORT,
        )))
    }

    /// Listens on this address. Anything but a loopback address lets other
    /// machines on the network turn the loudspeakers: do that only when the
    /// user asks for it, as for a phone on the same network.
    pub fn bind(address: impl ToSocketAddrs) -> io::Result<Self> {
        Ok(Self {
            socket: UdpSocket::bind(address)?,
            clock: Instant::now(),
        })
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }
}

impl Source for UdpTracker {
    fn read(&mut self, wait: Duration, each: &mut dyn FnMut(Reading)) {
        // A timeout of zero is not allowed.
        let wait = wait.max(Duration::from_millis(1));
        if self.socket.set_read_timeout(Some(wait)).is_err() {
            std::thread::sleep(wait);
            return;
        }
        // One byte to spare, so that a longer datagram shows.
        let mut packet = [0u8; PACKET_LEN + 1];
        let Ok(n) = self.socket.recv(&mut packet) else {
            return;
        };
        if let Some((turn, nod, tilt)) = parse_opentrack(&packet[..n]) {
            each(Reading {
                orientation: Quat::from_angles(turn, nod, tilt),
                time: self.clock.elapsed().as_secs_f64(),
                recentre: false,
                restarted: false,
                centred: true,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pose::Pose;

    fn packet(values: [f64; 6]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    #[test]
    fn a_turn_to_the_right_in_opentrack_is_negative_here() {
        let got = parse_opentrack(&packet([1.0, 2.0, 3.0, 30.0, 10.0, -5.0]));
        assert_eq!(got, Some((-30.0, 10.0, -5.0)));
    }

    #[test]
    fn wrong_datagrams_are_dropped() {
        let good = packet([0.0; 6]);
        assert!(parse_opentrack(&good).is_some());
        assert!(parse_opentrack(&good[..47]).is_none());
        assert!(parse_opentrack(&[&good[..], &[0]].concat()).is_none());
        assert!(parse_opentrack(&[]).is_none());
        for bad in [f64::NAN, f64::INFINITY, 1e9] {
            assert!(parse_opentrack(&packet([0.0, 0.0, 0.0, bad, 0.0, 0.0])).is_none());
        }
    }

    #[test]
    fn datagrams_over_loopback_become_readings() {
        let mut tracker = UdpTracker::bind("127.0.0.1:0").unwrap();
        let to = tracker.local_addr().unwrap();
        let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
        sender.send_to(&[1, 2, 3], to).unwrap();
        sender
            .send_to(&packet([0.0, 0.0, 0.0, -45.0, 0.0, 0.0]), to)
            .unwrap();

        let mut got = Vec::new();
        let start = Instant::now();
        while got.is_empty() {
            assert!(start.elapsed() < Duration::from_secs(5));
            tracker.read(Duration::from_millis(5), &mut |r| got.push(r));
        }
        assert!(got[0].centred);
        let pose = Pose::from_quat(got[0].orientation, 0.0);
        assert!((pose.turn - 45.0).abs() < 0.01, "{pose:?}");
    }
}
