//! Open Headstage Tracker: an Adafruit QT Py RP2040 reads the orientation
//! from an ST LSM6DSV16X on its STEMMA QT connector and sends it as USB MIDI.
//!
//! Not tested on hardware.
//!
//! The light: red = no sensor, green = running, blue = the BOOT button was
//! seen (new centre).

#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_futures::join::join;
use embassy_rp::gpio::{Input, Level, Output, Pull};
use embassy_rp::i2c::{self, Async, I2c};
use embassy_rp::peripherals::{DMA_CH0, I2C1, PIO0, USB};
use embassy_rp::pio::{self, Pio};
use embassy_rp::pio_programs::ws2812::{Grb, PioWs2812, PioWs2812Program};
use embassy_rp::watchdog::Watchdog;
use embassy_rp::{bind_interrupts, dma, usb};
use embassy_time::{Delay, Duration, Instant, Timer, with_timeout};
use embassy_usb::class::midi::MidiClass;
use embassy_usb::driver::Driver as UsbDriver;
use headstage_tracker_wire::button::Presses;
use headstage_tracker_wire::driver;
use headstage_tracker_wire::{
    DEVICE_NAME, MANUFACTURER, Message, PACKETS_LEN, USB_IDS, usb_midi_packets,
};
use panic_halt as _;
use smart_leds::RGB8;

bind_interrupts!(struct Irqs {
    USBCTRL_IRQ => usb::InterruptHandler<USB>;
    I2C1_IRQ => i2c::InterruptHandler<I2C1>;
    PIO0_IRQ_0 => pio::InterruptHandler<PIO0>;
    DMA_IRQ_0 => dma::InterruptHandler<DMA_CH0>;
});

const RED: RGB8 = RGB8::new(16, 0, 0);
const GREEN: RGB8 = RGB8::new(0, 6, 0);
const BLUE: RGB8 = RGB8::new(0, 0, 32);

/// The sensor has to say something within this time.
const SILENCE: Duration = Duration::from_millis(200);
/// Restart when the loop has stopped for this long, for a stuck I²C bus.
const WATCHDOG: Duration = Duration::from_secs(2);

type Bus = I2c<'static, I2C1, Async>;
type Light = PioWs2812<'static, PIO0, 0, 1, Grb>;

struct Tracker<'d, D: UsbDriver<'d>> {
    bus: Bus,
    midi: MidiClass<'d, D>,
    button: Input<'static>,
    presses: Presses,
    light: Light,
    shown: Option<RGB8>,
    watchdog: Watchdog,
    counter: u16,
    starts: u8,
}

impl<'d, D: UsbDriver<'d>> Tracker<'d, D> {
    async fn show(&mut self, colour: RGB8) {
        if self.shown != Some(colour) {
            self.light.write(&[colour]).await;
            self.shown = Some(colour);
        }
    }

    async fn send(&mut self, orientation: [f32; 4]) {
        let message = Message {
            counter: self.counter,
            centre: self.presses.count(),
            start: self.starts,
            time_us: Instant::now().as_micros() as u32,
            orientation,
        };
        self.counter = (self.counter + 1) & 0x3FFF;
        let mut packets = [0u8; PACKETS_LEN];
        let len = usb_midi_packets(&message.encode(), &mut packets);
        // When no program reads the tracker, the write waits: drop the
        // reading, the next one is newer anyway.
        let _ = with_timeout(
            Duration::from_millis(5),
            self.midi.write_packet(&packets[..len]),
        )
        .await;
    }

    async fn run(&mut self) -> ! {
        self.watchdog.start(WATCHDOG);
        loop {
            self.watchdog.feed(WATCHDOG);
            let Some(address) = driver::set_up(&mut self.bus, &mut Delay).await else {
                self.show(RED).await;
                Timer::after_millis(500).await;
                continue;
            };
            self.starts = (self.starts + 1) & 0x7F;
            let mut heard = Instant::now();
            while heard.elapsed() < SILENCE {
                self.watchdog.feed(WATCHDOG);
                let now = Instant::now().as_micros();
                self.presses.poll(self.button.is_low(), now);
                let colour = if self.presses.just_pressed(now) {
                    BLUE
                } else {
                    GREEN
                };
                self.show(colour).await;
                match driver::newest(&mut self.bus, address).await {
                    Ok(Some(orientation)) => {
                        heard = Instant::now();
                        self.send(orientation).await;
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
    let p = embassy_rp::init(Default::default());

    // The light: its power is on GPIO11, its data on GPIO12.
    let _light_power = Output::new(p.PIN_11, Level::High);
    let Pio {
        mut common, sm0, ..
    } = Pio::new(p.PIO0, Irqs);
    let program = PioWs2812Program::new(&mut common);
    let light = PioWs2812::new(&mut common, sm0, p.DMA_CH0, Irqs, p.PIN_12, &program);

    // STEMMA QT is the second I²C bus: SDA on GPIO22, SCL on GPIO23.
    let mut bus_config = i2c::Config::default();
    bus_config.frequency = 400_000;
    let bus = I2c::new_async(p.I2C1, p.PIN_23, p.PIN_22, Irqs, bus_config);

    // The BOOT button can be read on GPIO21 and pulls it low.
    let button = Input::new(p.PIN_21, Pull::Up);

    let mut config = embassy_usb::Config::new(USB_IDS.0, USB_IDS.1);
    config.manufacturer = Some(MANUFACTURER);
    config.product = Some(DEVICE_NAME);
    config.max_power = 100;

    let mut config_descriptor = [0; 256];
    let mut bos_descriptor = [0; 64];
    let mut control_buffer = [0; 64];
    let mut builder = embassy_usb::Builder::new(
        usb::Driver::new(p.USB, Irqs),
        config,
        &mut config_descriptor,
        &mut bos_descriptor,
        &mut [],
        &mut control_buffer,
    );
    // One port into the computer and none out of it: nothing is sent to the
    // tracker. Packets of 64 bytes, the most at full speed.
    let midi = MidiClass::new(&mut builder, 1, 0, 64);
    let mut usb = builder.build();

    let mut tracker = Tracker {
        bus,
        midi,
        button,
        presses: Presses::new(),
        light,
        shown: None,
        watchdog: Watchdog::new(p.WATCHDOG),
        counter: 0,
        starts: 0,
    };
    join(usb.run(), tracker.run()).await;
}
