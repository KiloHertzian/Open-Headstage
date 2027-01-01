//! The tracker on Linux: its raw MIDI device, `/dev/snd/midiC*D0`.

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use headstage_tracker_wire::DEVICE_NAME;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::OFlags;

use crate::decoder::Decoder;
use crate::head::Reading;
use crate::tracking::Source;

/// How long to wait before looking for the tracker again.
const LOOK_AGAIN: Duration = Duration::from_millis(500);

/// The Open Headstage Tracker over raw MIDI. It is found by its name, only
/// that device is opened, and only for reading. Unplugging it is fine: it is
/// picked up again when it comes back.
pub struct MidiTracker {
    dev_dir: PathBuf,
    cards: PathBuf,
    open: Option<File>,
    look_at: Option<Instant>,
    decoder: Decoder,
}

impl Default for MidiTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl MidiTracker {
    pub fn new() -> Self {
        Self::with_paths("/dev/snd", "/proc/asound/cards")
    }

    /// For tests: another folder of devices and another list of sound cards.
    pub fn with_paths(dev_dir: impl Into<PathBuf>, cards: impl Into<PathBuf>) -> Self {
        Self {
            dev_dir: dev_dir.into(),
            cards: cards.into(),
            open: None,
            look_at: None,
            decoder: Decoder::new(),
        }
    }

    /// The tracker's device, when it is plugged in.
    pub fn find(dev_dir: &Path, cards: &Path) -> Option<PathBuf> {
        let list = std::fs::read_to_string(cards).ok()?;
        // " 2 [Tracker        ]: USB-Audio - Open Headstage Tracker"
        list.lines().find_map(|line| {
            let (card, name) = line.split_once(" - ")?;
            if !name.trim().starts_with(DEVICE_NAME) {
                return None;
            }
            let number: u32 = card.split_whitespace().next()?.parse().ok()?;
            let device = dev_dir.join(format!("midiC{number}D0"));
            device.exists().then_some(device)
        })
    }

    fn open_it(&self) -> Option<File> {
        let device = Self::find(&self.dev_dir, &self.cards)?;
        // Without blocking, so that the tracking thread can always stop.
        OpenOptions::new()
            .read(true)
            .custom_flags(OFlags::NONBLOCK.bits() as i32)
            .open(device)
            .ok()
    }

    fn close(&mut self) {
        self.open = None;
        self.look_at = Some(Instant::now() + LOOK_AGAIN);
        self.decoder.drop_partial();
    }
}

impl Source for MidiTracker {
    fn read(&mut self, wait: Duration, each: &mut dyn FnMut(Reading)) {
        if self.open.is_none() && self.look_at.is_none_or(|at| Instant::now() >= at) {
            self.open = self.open_it();
            self.look_at = Some(Instant::now() + LOOK_AGAIN);
        }
        let Some(file) = &mut self.open else {
            std::thread::sleep(wait);
            return;
        };

        let timeout = Timespec {
            tv_sec: wait.as_secs() as _,
            tv_nsec: wait.subsec_nanos() as _,
        };
        let mut fds = [PollFd::new(&*file, PollFlags::IN)];
        match poll(&mut fds, Some(&timeout)) {
            Ok(0) => return,
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => return,
            Err(_) => return self.close(),
        }
        let mut bytes = [0u8; 512];
        match file.read(&mut bytes) {
            Ok(0) => self.close(),
            Ok(n) => self.decoder.push(&bytes[..n], each),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {
                // Ready but nothing to read: do not spin.
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(_) => self.close(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::process::Command;

    use headstage_tracker_wire::Message;

    const CARDS: &str = " 0 [PCH            ]: HDA-Intel - HDA Intel PCH
                      HDA Intel PCH at 0x6000 irq 130
 7 [Tracker        ]: USB-Audio - Open Headstage Tracker
                      Open Headstage Open Headstage Tracker at usb-1, full speed
";

    /// A folder of our own with pipes in place of devices. This test never
    /// looks at the sound devices of the machine.
    struct Fake(PathBuf);

    impl Fake {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("headstage-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("cards"), CARDS).unwrap();
            Self(dir)
        }

        fn pipe(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            assert!(
                Command::new("mkfifo")
                    .arg(&path)
                    .status()
                    .unwrap()
                    .success()
            );
            path
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn message(time_us: u32) -> Vec<u8> {
        Message {
            counter: 1,
            centre: 0,
            start: 0,
            time_us,
            orientation: [1.0, 0.0, 0.0, 0.0],
        }
        .encode()
        .to_vec()
    }

    fn read_until(tracker: &mut MidiTracker, done: impl Fn(&[Reading], &MidiTracker) -> bool) {
        let start = Instant::now();
        let mut got = Vec::new();
        while !done(&got, tracker) {
            assert!(start.elapsed() < Duration::from_secs(5), "{}", got.len());
            tracker.read(Duration::from_millis(5), &mut |r| got.push(r));
        }
    }

    #[test]
    fn the_tracker_is_found_by_its_name_only() {
        let fake = Fake::new("find");
        let cards = fake.0.join("cards");
        // Another card's device is there, ours is not.
        std::fs::write(fake.0.join("midiC0D0"), "").unwrap();
        assert_eq!(MidiTracker::find(&fake.0, &cards), None);
        std::fs::write(fake.0.join("midiC7D0"), "").unwrap();
        assert_eq!(
            MidiTracker::find(&fake.0, &cards),
            Some(fake.0.join("midiC7D0"))
        );
        std::fs::write(&cards, "--- no soundcards ---\n").unwrap();
        assert_eq!(MidiTracker::find(&fake.0, &cards), None);
    }

    #[test]
    fn unplugging_is_survived_and_the_tracker_comes_back() {
        let fake = Fake::new("replug");
        let mut tracker = MidiTracker::with_paths(&fake.0, fake.0.join("cards"));
        // Nothing plugged in.
        tracker.read(Duration::from_millis(1), &mut |_| panic!("a reading"));
        assert!(tracker.open.is_none());

        for round in 0..2 {
            let pipe = fake.pipe("midiC7D0");
            read_until(&mut tracker, |_, t| t.open.is_some());
            let mut plug = OpenOptions::new().write(true).open(&pipe).unwrap();
            plug.write_all(&message(1000 + round)).unwrap();
            read_until(&mut tracker, |got, _| got.len() == 1);
            // Half a message, then gone.
            plug.write_all(&message(3000)[..9]).unwrap();
            drop(plug);
            std::fs::remove_file(&pipe).unwrap();
            read_until(&mut tracker, |_, t| t.open.is_none());
        }
    }
}
