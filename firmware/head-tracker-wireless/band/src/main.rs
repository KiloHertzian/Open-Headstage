//! Wireless head tracker, the band: a SparkFun Pro nRF52840 Mini reads the
//! orientation from an ST LSM6DSV16X on its Qwiic connector and sends each one
//! by radio to the dongle.
//!
//! Not tested on hardware.
//!
//! What it decides is in `headstage-tracker-link`; this file is the hardware.

#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_futures::select::{Either, select};
use embassy_nrf::gpio::{Input, Level, Output, OutputDrive, Pull};
use embassy_nrf::nvmc::Nvmc;
use embassy_nrf::radio::ieee802154::{Packet, Radio};
use embassy_nrf::rng::Rng;
use embassy_nrf::saadc::{self, ChannelConfig, Saadc, VddInput};
use embassy_nrf::twim::{self, Twim};
use embassy_nrf::{bind_interrupts, peripherals, radio, wdt};
use embassy_time::{Delay, Duration, Instant, Timer};
use headstage_tracker_board as board;
use headstage_tracker_link::band::Band;
use headstage_tracker_link::record;
use headstage_tracker_link::sleep::Watch;
use headstage_tracker_wire::{driver, sensor};
use panic_halt as _;

bind_interrupts!(struct Irqs {
    RADIO => radio::InterruptHandler<peripherals::RADIO>;
    TWISPI0 => twim::InterruptHandler<peripherals::TWISPI0>;
    SAADC => saadc::InterruptHandler;
});

/// The sensor has to say something within this time.
const SILENCE: Duration = Duration::from_millis(200);
/// Restart when the loop has stopped for this long, for a stuck I²C bus
/// (32768 ticks a second).
const WATCHDOG_TICKS: u32 = 2 * 32_768;
/// How often the supply is measured.
const SUPPLY_EVERY_US: u64 = 1_000_000;
/// Time between two looks at the accelerometer while asleep.
const NAP: Duration = Duration::from_millis(500);

struct Tracker<'d> {
    bus: Twim<'d>,
    radio: Radio<'d>,
    packet: Packet,
    /// The centre button, low when pressed.
    button: Input<'d>,
    /// The blue light, on when high.
    light: Output<'d>,
    supply: Saadc<'d, 1>,
    supply_due_us: u64,
    flash: Nvmc<'d>,
    watchdog: Option<wdt::WatchdogHandle>,
    band: Band,
    /// The sensor answers.
    sensor: bool,
}

impl Tracker<'_> {
    fn pet(&mut self) {
        if let Some(watchdog) = &mut self.watchdog {
            watchdog.pet();
        }
    }

    /// Sends a frame. True when the channel was busy and it was not sent: it
    /// is dropped, the next one is newer.
    async fn send(&mut self, frame: &[u8]) -> bool {
        self.packet.copy_from_slice(frame);
        self.radio.try_send(&mut self.packet).await.is_err()
    }

    /// What is done often, with or without a sensor. Gives the time.
    async fn chores(&mut self) -> u64 {
        self.pet();
        let now = Instant::now().as_micros();
        if let Some(channel) = self.band.button(self.button.is_low(), now) {
            board::store(&mut self.flash, record::CHANNEL, channel);
            self.radio.set_channel(self.band.channel());
        }
        if now >= self.supply_due_us {
            self.supply_due_us = now + SUPPLY_EVERY_US;
            let mut raw = [0i16];
            self.supply.sample(&mut raw).await;
            // 12 bits over 0 to 3.6 V.
            self.band.supply(raw[0].max(0) as u32 * 3600 / 4096);
        }
        let lit = self.band.light(self.sensor, now);
        self.light.set_level(Level::from(lit));
        if let Some(frame) = self.band.pair_frame(now) {
            self.send(&frame).await;
        }
        now
    }

    /// Light out, gyroscope off, crystal off, until the headphones move or the
    /// button is pressed.
    async fn sleep(&mut self, address: Option<u8>) {
        self.light.set_low();
        if let Some(address) = address {
            let _ = driver::run(&mut self.bus, address, sensor::LOW_POWER, &mut Delay).await;
        }
        board::crystal_off();
        // The first values after a change of mode are not yet good.
        Timer::after_millis(100).await;
        let mut watch = Watch::new();
        loop {
            self.pet();
            if let Some(address) = address {
                let read = driver::acceleration(&mut self.bus, address).await;
                if read.is_ok_and(|a| watch.moved(a)) {
                    break;
                }
            }
            let pressed = select(Timer::after(NAP), self.button.wait_for_low()).await;
            if matches!(pressed, Either::Second(())) {
                break;
            }
        }
        board::crystal_on();
        self.band.woke(Instant::now().as_micros());
    }

    async fn run(&mut self) -> ! {
        loop {
            self.sensor = false;
            let Some(address) = driver::set_up(&mut self.bus, &mut Delay).await else {
                // Half a second with the button and the light, then again.
                for _ in 0..50 {
                    let now = self.chores().await;
                    if self.band.sleep_due(now) {
                        self.sleep(None).await;
                    }
                    Timer::after_millis(10).await;
                }
                continue;
            };
            self.sensor = true;
            // Also after sleep: the computer then takes the direction you face
            // as straight ahead.
            self.band.sensor_started();
            let mut heard = Instant::now();
            while heard.elapsed() < SILENCE {
                let now = self.chores().await;
                if self.band.sleep_due(now) {
                    self.sleep(Some(address)).await;
                    break;
                }
                match driver::newest(&mut self.bus, address).await {
                    Ok(Some(orientation)) => {
                        heard = Instant::now();
                        let frame = self.band.reading(orientation, heard.as_micros());
                        let busy = self.send(&frame).await;
                        if self.band.sent(busy) {
                            self.radio.set_channel(self.band.channel());
                        }
                    }
                    // A new reading comes every 2.1 ms. After a fault on the bus,
                    // try again: a new set-up would lose the direction.
                    Ok(None) | Err(_) => Timer::after_micros(500).await,
                }
            }
        }
    }
}

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = embassy_nrf::init(board::config());
    board::clear_reset_reasons();

    let mut config = wdt::Config::default();
    config.timeout_ticks = WATCHDOG_TICKS;
    let watchdog = wdt::Watchdog::try_new::<_, 1>(p.WDT, config)
        .ok()
        .map(|(_, [handle])| handle);

    let mut random = [0u8; 3];
    Rng::new_blocking(p.RNG).blocking_fill_bytes(&mut random);
    let mut flash = Nvmc::new(p.NVMC);
    let stored = board::load(&mut flash, record::CHANNEL);
    let band = Band::new(board::number(), random, stored, Instant::now().as_micros());

    let mut radio = Radio::new(p.RADIO, Irqs);
    board::set_up_radio(&mut radio, band.channel());

    // Qwiic: SDA on P0.08, SCL on P0.11, with pull-ups on the board.
    let mut bus_config = twim::Config::default();
    bus_config.frequency = twim::Frequency::K400;
    let mut bus_buffer = [0u8; 8];
    let bus = Twim::new(
        p.TWISPI0,
        Irqs,
        p.P0_08,
        p.P0_11,
        bus_config,
        &mut bus_buffer,
    );

    let mut tracker = Tracker {
        bus,
        radio,
        packet: Packet::new(),
        // The button on the board: P0.13 to ground.
        button: Input::new(p.P0_13, Pull::Up),
        // The blue light: P0.07.
        light: Output::new(p.P0_07, Level::Low, OutputDrive::Standard),
        supply: Saadc::new(
            p.SAADC,
            Irqs,
            saadc::Config::default(),
            [ChannelConfig::single_ended(VddInput)],
        ),
        supply_due_us: 0,
        flash,
        watchdog,
        band,
        sensor: false,
    };
    tracker.run().await;
}
