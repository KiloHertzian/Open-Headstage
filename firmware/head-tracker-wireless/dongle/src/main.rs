//! Wireless head tracker, the dongle: a Seeed XIAO nRF52840 receives the
//! band's readings and shows up as the same USB MIDI device as the wired
//! tracker.
//!
//! Not tested on hardware.
//!
//! What it decides is in `headstage-tracker-link`; this file is the hardware.
//!
//! The light: red = nothing from the band (blinking: not paired), green =
//! readings arrive, blue = the band's button was seen (blinking: just paired).

#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_futures::join::join3;
use embassy_nrf::gpio::{AnyPin, Level, Output, OutputDrive};
use embassy_nrf::nvmc::Nvmc;
use embassy_nrf::radio::ieee802154::{Packet, Radio};
use embassy_nrf::usb::vbus_detect::HardwareVbusDetect;
use embassy_nrf::{Peri, bind_interrupts, peripherals, radio, usb, wdt};
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, with_timeout};
use embassy_usb::class::midi::MidiClass;
use headstage_tracker_board as board;
use headstage_tracker_link::dongle::{Dongle, Take};
use headstage_tracker_link::frame::{PAIR_LEN, READING_LEN};
use headstage_tracker_link::lights::Colour;
use headstage_tracker_link::record;
use headstage_tracker_wire::{
    DEVICE_NAME, MANUFACTURER, MESSAGE_LEN, PACKETS_LEN, USB_IDS, usb_midi_packets,
};
use panic_halt as _;

bind_interrupts!(struct Irqs {
    RADIO => radio::InterruptHandler<peripherals::RADIO>;
    USBD => usb::InterruptHandler<peripherals::USBD>;
    CLOCK_POWER => usb::vbus_detect::InterruptHandler;
});

/// Restart when the radio loop has stopped for this long (32768 ticks a
/// second).
const WATCHDOG_TICKS: u32 = 2 * 32_768;
/// Without a packet, look at the channel and the light this often.
const LOOK: Duration = Duration::from_millis(10);

/// The three colours of the light. Each is on when its pin is low.
struct Light<'d> {
    red: Output<'d>,
    green: Output<'d>,
    blue: Output<'d>,
}

impl Light<'_> {
    fn show(&mut self, colour: Colour) {
        let on = |wanted| Level::from(colour != wanted);
        self.red.set_level(on(Colour::Red));
        self.green.set_level(on(Colour::Green));
        self.blue.set_level(on(Colour::Blue));
    }
}

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = embassy_nrf::init(board::config());
    board::clear_reset_reasons();

    let mut config = wdt::Config::default();
    config.timeout_ticks = WATCHDOG_TICKS;
    let mut watchdog = wdt::Watchdog::try_new::<_, 1>(p.WDT, config)
        .ok()
        .map(|(_, [handle])| handle);

    // Red on P0.26, green on P0.30, blue on P0.06.
    let off = |pin: Peri<'static, AnyPin>| Output::new(pin, Level::High, OutputDrive::Standard);
    let mut light = Light {
        red: off(p.P0_26.into()),
        green: off(p.P0_30.into()),
        blue: off(p.P0_06.into()),
    };

    let mut flash = Nvmc::new(p.NVMC);
    let mut dongle = Dongle::new(board::load(&mut flash, record::BAND_NUMBER));
    let mut radio = Radio::new(p.RADIO, Irqs);
    board::set_up_radio(&mut radio, dongle.channel());

    let mut config = embassy_usb::Config::new(USB_IDS.0, USB_IDS.1);
    config.manufacturer = Some(MANUFACTURER);
    config.product = Some(DEVICE_NAME);
    config.max_power = 100;

    let mut config_descriptor = [0; 256];
    let mut bos_descriptor = [0; 64];
    let mut control_buffer = [0; 64];
    let mut builder = embassy_usb::Builder::new(
        usb::Driver::new(p.USBD, Irqs, HardwareVbusDetect::new(Irqs)),
        config,
        &mut config_descriptor,
        &mut bos_descriptor,
        &mut [],
        &mut control_buffer,
    );
    // One port into the computer and none out of it, as on the wired tracker.
    let mut midi = MidiClass::new(&mut builder, 1, 0, 64);
    let mut usb = builder.build();

    // The newest message only: one that the computer has not taken yet is
    // replaced, never queued.
    let newest: Signal<NoopRawMutex, [u8; MESSAGE_LEN]> = Signal::new();

    let listen = async {
        let mut packet = Packet::new();
        loop {
            if let Some(watchdog) = &mut watchdog {
                watchdog.pet();
            }
            let received = with_timeout(LOOK, radio.receive(&mut packet)).await;
            let now = Instant::now().as_micros();
            // `Ok` means the radio's own check of the packet passed. A packet
            // too short to hold that check reports a length past its buffer,
            // so only the two lengths that are ours are ever read.
            let len = usize::from(packet.len());
            if matches!(received, Ok(Ok(()))) && (len == READING_LEN || len == PAIR_LEN) {
                match dongle.receive(&packet, now) {
                    Take::Forward(message) => newest.signal(message),
                    Take::Store(band) => board::store(&mut flash, record::BAND_NUMBER, band),
                    Take::Nothing => {}
                }
            }
            if let Some(channel) = dongle.tick(now) {
                radio.set_channel(channel);
            }
            light.show(dongle.light(now));
        }
    };

    let send = async {
        loop {
            let message = newest.wait().await;
            let mut packets = [0u8; PACKETS_LEN];
            let len = usb_midi_packets(&message, &mut packets);
            // When no program reads the tracker, the write waits: drop the
            // reading, the next one is newer anyway.
            let _ =
                with_timeout(Duration::from_millis(5), midi.write_packet(&packets[..len])).await;
        }
    };

    join3(usb.run(), listen, send).await;
}
