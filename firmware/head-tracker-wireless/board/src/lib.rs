//! What both wireless boards do with the chip itself. Not tested on hardware.

#![no_std]

use embassy_nrf::config::{Config, HfclkSource, LfclkSource};
use embassy_nrf::nvmc::Nvmc;
use embassy_nrf::pac;
use embassy_nrf::radio::ieee802154::{Cca, Radio};
use embedded_storage::nor_flash::{NorFlash, ReadNorFlash};
use headstage_tracker_link::{channel, record};

/// The flash page of the one number kept through power-off. It lies in the
/// part that the bootloader keeps for an application's data and does not
/// write when a new program is loaded.
const RECORD_PAGE: u32 = 0xED000;
const PAGE: u32 = 4096;
/// 0 dBm, 1 mW.
const POWER_DBM: i8 = 0;

/// Both boards have a 32 MHz and a 32 kHz crystal. The radio and USB need the
/// first.
pub fn config() -> Config {
    let mut config = Config::default();
    config.hfclk_source = HfclkSource::ExternalXtal;
    config.lfclk_source = LfclkSource::ExternalXtal;
    config
}

/// The number of this chip, the same after every start.
pub fn number() -> u32 {
    pac::FICR.deviceid(0).read() ^ pac::FICR.deviceid(1).read()
}

/// Forgets why the chip was reset, so that the bootloader does not take an old
/// reason for a new one.
pub fn clear_reset_reasons() {
    pac::POWER
        .resetreas()
        .write_value(pac::power::regs::Resetreas(u32::MAX));
}

pub fn set_up_radio(radio: &mut Radio<'_>, channel: u8) {
    radio.set_transmission_power(POWER_DBM);
    // Energy, not only other 802.15.4 senders: Wi-Fi and Bluetooth count too.
    radio.set_cca(Cca::EnergyDetection {
        ed_threshold: channel::cca_threshold(channel::BUSY_ABOVE_DBM),
    });
    radio.set_channel(channel);
}

/// Stops the 32 MHz crystal for sleep. No radio and no USB until it is
/// started again.
pub fn crystal_off() {
    pac::CLOCK.tasks_hfclkstop().write_value(1);
}

pub fn crystal_on() {
    pac::CLOCK.events_hfclkstarted().write_value(0);
    pac::CLOCK.tasks_hfclkstart().write_value(1);
    while pac::CLOCK.events_hfclkstarted().read() == 0 {}
}

/// The stored number with this mark, if there is one.
pub fn load(flash: &mut Nvmc<'_>, mark: u32) -> Option<u32> {
    let mut bytes = [0; record::LEN];
    flash.read(RECORD_PAGE, &mut bytes).ok()?;
    record::decode(mark, &bytes)
}

/// Stores a number. The chip stands still for up to a tenth of a second while
/// the page is erased. If it fails, the number is gone at the next power-off
/// and nothing else happens.
pub fn store(flash: &mut Nvmc<'_>, mark: u32, value: u32) {
    if load(flash, mark) == Some(value) {
        return;
    }
    if flash.erase(RECORD_PAGE, RECORD_PAGE + PAGE).is_ok() {
        let _ = flash.write(RECORD_PAGE, &record::encode(mark, value));
    }
}
