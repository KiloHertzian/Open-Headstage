//! The whole way from the band's logic to the software on the computer
//! (`crates/headstage-head`), with the radio played by this file.

use headstage_head::{Decoder, Head, HeadSettings, Quat};
use headstage_tracker_link::band::Band;
use headstage_tracker_link::channel::{DWELL_US, SILENT_US};
use headstage_tracker_link::dongle::{Dongle, Take};
use headstage_tracker_wire::{MESSAGE_LEN, PACKETS_LEN, usb_midi_packets};

/// One reading every 2.083 ms.
const STEP_US: u64 = 2_083;

struct Room {
    band: Band,
    dongle: Dongle,
    decoder: Decoder,
    head: Head,
    now_us: u64,
    /// Messages that reached the computer.
    arrived: usize,
}

impl Room {
    fn new() -> Self {
        let mut band = Band::new(41, [1, 2, 3], None, 0);
        band.sensor_started();
        Self {
            band,
            dongle: Dongle::new(Some(41)),
            decoder: Decoder::new(),
            head: Head::new(HeadSettings::default()),
            now_us: 0,
            arrived: 0,
        }
    }

    /// What the dongle's USB code sends, unpacked again and read.
    fn deliver(&mut self, message: &[u8; MESSAGE_LEN], now: f64) {
        let mut packets = [0; PACKETS_LEN];
        let len = usb_midi_packets(message, &mut packets);
        for packet in packets[..len].chunks(4) {
            let bytes = match packet[0] {
                0x05 => 1,
                0x06 => 2,
                _ => 3,
            };
            self.decoder.push(&packet[1..1 + bytes], |reading| {
                self.head.push(reading, now);
                self.arrived += 1;
            });
        }
    }

    /// `seconds` of readings turned `degrees` to the left. `lost` says which
    /// packets the air swallows. Gives the angle the sound uses at the end.
    fn run(&mut self, seconds: f64, degrees: f32, lost: impl Fn(u64) -> bool) -> f32 {
        let q = Quat::from_angles(degrees, 0.0, 0.0);
        let mut out = 0.0;
        for i in 0..(seconds * 1e6) as u64 / STEP_US {
            self.now_us += STEP_US;
            let now = self.now_us as f64 * 1e-6;
            let packet = self.band.reading([q.w, q.x, q.y, q.z], self.now_us);
            let taken = (!lost(i)).then(|| self.dongle.receive(&packet, self.now_us));
            if let Some(Take::Forward(message)) = taken {
                self.deliver(&message, now);
            }
            out = self.head.update(now).turn;
        }
        out
    }
}

#[test]
fn the_computer_reads_the_dongle_as_it_reads_the_wired_tracker() {
    let mut room = Room::new();
    room.run(0.2, 0.0, |_| false);
    let out = room.run(0.5, 30.0, |_| false);
    assert!((out - 30.0).abs() < 0.1, "{out}");
    assert_eq!(room.arrived, 96 + 240);
}

#[test]
fn every_other_packet_lost_still_follows_the_head() {
    let mut room = Room::new();
    room.run(0.2, 0.0, |_| false);
    let out = room.run(0.5, -45.0, |i| i % 2 == 0);
    assert!((out + 45.0).abs() < 0.1, "{out}");
    assert_eq!(room.arrived, 96 + 120);
}

#[test]
fn a_silent_band_means_a_silent_dongle_and_the_sound_eases_to_the_front() {
    let mut room = Room::new();
    room.run(0.2, 0.0, |_| false);
    room.run(0.5, 60.0, |_| false);
    let before = room.arrived;
    // Nothing arrives: nothing is made up and nothing is sent again.
    let held = room.run(0.45, 60.0, |_| true);
    assert_eq!(room.arrived, before);
    assert!((held - 60.0).abs() < 0.1, "{held}");
    let front = room.run(2.0, 60.0, |_| true);
    assert_eq!((room.arrived, front), (before, 0.0));
    assert!(!room.head.is_live(room.now_us as f64 * 1e-6));
    // And back again.
    let out = room.run(1.0, 60.0, |_| false);
    assert!((out - 60.0).abs() < 0.1, "{out}");
}

#[test]
fn a_radio_gap_of_more_than_ten_seconds_makes_a_new_front() {
    // The reader takes a jump of more than 10 s in the tracker's clock for a
    // new start. A shorter gap keeps the centre.
    let mut room = Room::new();
    room.run(0.2, 0.0, |_| false);
    room.run(9.0, 60.0, |_| true);
    let kept = room.run(1.0, 20.0, |_| false);
    assert!((kept - 20.0).abs() < 0.1, "{kept}");
    room.run(11.0, 60.0, |_| true);
    let new = room.run(1.0, 60.0, |_| false);
    assert!(new.abs() < 0.1, "{new}");
}

#[test]
fn after_sleep_the_direction_you_face_is_the_front() {
    let mut room = Room::new();
    room.run(0.2, 0.0, |_| false);
    room.run(0.5, 60.0, |_| false);
    room.run(3.0, 60.0, |_| true);
    // The band wakes: the sensor is set up again.
    room.band.woke(room.now_us);
    room.band.sensor_started();
    let out = room.run(1.0, 20.0, |_| false);
    assert!(out.abs() < 0.1, "{out}");
}

#[test]
fn a_band_switched_off_and_on_is_taken_up_again() {
    let mut room = Room::new();
    room.run(1.0, 0.0, |_| false);
    room.band = Band::new(41, [7, 8, 90], None, 0);
    room.band.sensor_started();
    let before = room.arrived;
    room.run(0.1, 10.0, |_| false);
    assert_eq!(room.arrived, before + 48);
}

#[test]
fn the_dongle_finds_a_band_that_changed_channel_before_the_sound_moves() {
    let mut dongle = Dongle::new(Some(41));
    let mut band = Band::new(41, [0; 3], None, 0);
    let mut now = 0;
    for _ in 0..2_000 {
        now += 500;
        if let Some(channel) = dongle.tick(now) {
            assert_ne!(channel, 0);
        }
        if dongle.channel() == band.channel() {
            dongle.receive(&band.reading([1.0, 0.0, 0.0, 0.0], now), now);
        }
    }
    assert_eq!(dongle.channel(), band.channel());
    while !band.sent(true) {}
    let moved = now;
    while dongle.channel() != band.channel() {
        now += 500;
        dongle.tick(now);
    }
    assert!(now - moved <= SILENT_US + 3 * DWELL_US);
    // Under the half second after which the computer gives up waiting.
    const { assert!(SILENT_US + 3 * DWELL_US < 500_000) };
}
