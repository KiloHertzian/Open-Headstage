//! Is the battery low?
//!
//! The SparkFun board has no pin on the battery, so the band measures the
//! chip's own supply. A regulator holds it at 3.3 V while the battery has
//! enough; near empty it follows the battery down. The warning therefore comes
//! late, when little is left.
//!
//! Between battery and regulator the board has a diode (D4, a BAT20J), which
//! takes about 0.28 V at 10 mA. So a supply of 3.15 V means a battery of
//! about 3.44 V: computed from the schematic and the diode's datasheet, not
//! measured.

/// Below this the warning starts (millivolts of supply).
pub const LOW_MV: u32 = 3150;
/// Above this it ends again.
pub const FINE_MV: u32 = 3200;

/// Smooths the measurements and decides.
#[derive(Debug, Clone, Default)]
pub struct Battery {
    /// Eight times the running average.
    sum: Option<u32>,
    low: bool,
}

impl Battery {
    pub const fn new() -> Self {
        Self {
            sum: None,
            low: false,
        }
    }

    /// Takes one measurement of the supply. The radio pulls it down for a
    /// moment, so one value alone decides nothing.
    pub fn sample(&mut self, millivolts: u32) {
        let sum = match self.sum {
            Some(sum) => sum - sum / 8 + millivolts,
            None => millivolts * 8,
        };
        self.sum = Some(sum);
        let average = sum / 8;
        self.low = average < LOW_MV || (self.low && average <= FINE_MV);
    }

    pub fn low(&self) -> bool {
        self.low
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_battery_and_one_dip_are_no_warning() {
        let mut battery = Battery::new();
        assert!(!battery.low());
        for _ in 0..20 {
            battery.sample(3300);
        }
        battery.sample(2900);
        assert!(!battery.low());
    }

    #[test]
    fn a_falling_supply_warns_and_the_warning_does_not_flicker() {
        let mut battery = Battery::new();
        for _ in 0..50 {
            battery.sample(3100);
        }
        assert!(battery.low());
        for _ in 0..50 {
            battery.sample(3180);
        }
        assert!(battery.low());
        for _ in 0..50 {
            battery.sample(3300);
        }
        assert!(!battery.low());
    }
}
