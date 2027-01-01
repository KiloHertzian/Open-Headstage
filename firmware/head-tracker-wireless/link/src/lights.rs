//! What the lights say. The colours of the wired tracker: red = no readings,
//! green = running, blue = a press of the button (new centre). The band has
//! only a blue light, so it blinks in patterns instead.

/// What the band has to say, the most urgent first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BandState {
    /// A press was counted: on.
    Pressed,
    /// Sending pairing frames: fast blinking, 5 times a second.
    Pairing,
    /// The sensor does not answer: slow, even blinking, once a second.
    NoSensor,
    /// Battery low: three short flashes every 2 seconds.
    LowBattery,
    /// All is well: one short flash every 2 seconds.
    Running,
}

/// Is the band's light on at this time?
pub fn band(state: BandState, now_us: u64) -> bool {
    let ms = now_us / 1000;
    match state {
        BandState::Pressed => true,
        BandState::Pairing => ms % 200 < 100,
        BandState::NoSensor => ms % 1000 < 500,
        BandState::LowBattery => ms % 2000 < 650 && ms % 250 < 50,
        BandState::Running => ms % 2000 < 50,
    }
}

/// Colour of the dongle's light.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Colour {
    Off,
    Red,
    Green,
    Blue,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How often the light comes on in two seconds, and for how long in all.
    fn shape(state: BandState) -> (usize, usize) {
        let lit: Vec<bool> = (0..2000u64).map(|ms| band(state, ms * 1000)).collect();
        let starts = (0..2000).filter(|&i| lit[i] && (i == 0 || !lit[i - 1]));
        (starts.count(), lit.iter().filter(|on| **on).count())
    }

    #[test]
    fn every_state_looks_different() {
        assert_eq!(shape(BandState::Running), (1, 50));
        assert_eq!(shape(BandState::LowBattery), (3, 150));
        assert_eq!(shape(BandState::NoSensor), (2, 1000));
        assert_eq!(shape(BandState::Pairing), (10, 1000));
        assert_eq!(shape(BandState::Pressed), (1, 2000));
    }
}
