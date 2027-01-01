//! Talking to the sensor over I²C, the same way in both firmwares.
//!
//! It needs only the two traits of `embedded-hal-async`, so it is the same
//! code on any microcontroller. The computer does not build it.

use embedded_hal_async::delay::DelayNs;
use embedded_hal_async::i2c::I2c;

use crate::sensor::{self, Step};

/// Reads registers, starting at `register`.
pub async fn read<B: I2c>(
    bus: &mut B,
    address: u8,
    register: u8,
    out: &mut [u8],
) -> Result<(), B::Error> {
    bus.write_read(address, &[register], out).await
}

/// Writes a list of set-up steps, in order.
pub async fn run<B: I2c, D: DelayNs>(
    bus: &mut B,
    address: u8,
    steps: &[Step],
    delay: &mut D,
) -> Result<(), B::Error> {
    for step in steps {
        match *step {
            Step::Write(register, value) => bus.write(address, &[register, value]).await?,
            Step::Wait(ms) => delay.delay_ms(ms).await,
        }
    }
    Ok(())
}

/// The I²C address at which the sensor answers.
pub async fn find<B: I2c>(bus: &mut B) -> Option<u8> {
    for address in sensor::ADDRESSES {
        let mut who = [0u8];
        if read(bus, address, sensor::WHO_AM_I, &mut who).await.is_ok()
            && who[0] == sensor::WHO_AM_I_VALUE
        {
            return Some(address);
        }
    }
    None
}

/// Finds the sensor and starts its fusion. Gives its I²C address.
pub async fn set_up<B: I2c, D: DelayNs>(bus: &mut B, delay: &mut D) -> Option<u8> {
    let address = find(bus).await?;
    run(bus, address, sensor::SETUP, delay).await.ok()?;
    Some(address)
}

/// Empties the FIFO and gives the newest orientation in it.
pub async fn newest<B: I2c>(bus: &mut B, address: u8) -> Result<Option<[f32; 4]>, B::Error> {
    let mut status = [0u8; 2];
    read(bus, address, sensor::FIFO_STATUS1, &mut status).await?;
    let mut newest = None;
    for _ in 0..sensor::fifo_level(status[0], status[1]) {
        let mut word = [0u8; sensor::FIFO_WORD_LEN];
        read(bus, address, sensor::FIFO_DATA_OUT_TAG, &mut word).await?;
        newest = sensor::game_rotation(&word).or(newest);
    }
    Ok(newest)
}

/// The newest reading of the accelerometer, in its own units.
pub async fn acceleration<B: I2c>(bus: &mut B, address: u8) -> Result<[i16; 3], B::Error> {
    let mut data = [0u8; 6];
    read(bus, address, sensor::OUTX_L_A, &mut data).await?;
    Ok(sensor::acceleration(&data))
}

#[cfg(test)]
mod tests {
    use core::future::Future;
    use core::pin::pin;
    use core::task::{Context, Poll, Waker};
    use embedded_hal_async::i2c::{ErrorKind, ErrorType, Operation};

    use super::*;

    /// Runs a future that never has to wait.
    fn now<F: Future>(future: F) -> F::Output {
        let mut context = Context::from_waker(Waker::noop());
        match pin!(future).poll(&mut context) {
            Poll::Ready(value) => value,
            Poll::Pending => panic!("the fake bus never waits"),
        }
    }

    /// A sensor at `0x6B` with a few words in its FIFO.
    #[derive(Default)]
    struct Fake {
        written: Vec<(u8, u8)>,
        fifo: Vec<[u8; 7]>,
        waited_ms: u32,
    }

    impl ErrorType for Fake {
        type Error = ErrorKind;
    }

    impl I2c for Fake {
        async fn transaction(
            &mut self,
            address: u8,
            operations: &mut [Operation<'_>],
        ) -> Result<(), ErrorKind> {
            if address != 0x6B {
                return Err(ErrorKind::Other);
            }
            match operations {
                [Operation::Write(bytes)] => {
                    self.written.push((bytes[0], bytes[1]));
                }
                [Operation::Write(register), Operation::Read(out)] => match register[0] {
                    sensor::WHO_AM_I => out[0] = sensor::WHO_AM_I_VALUE,
                    sensor::FIFO_STATUS1 => {
                        out.copy_from_slice(&[self.fifo.len() as u8, 0]);
                    }
                    sensor::FIFO_DATA_OUT_TAG => out.copy_from_slice(&self.fifo.remove(0)),
                    _ => return Err(ErrorKind::Other),
                },
                _ => return Err(ErrorKind::Other),
            }
            Ok(())
        }
    }

    struct Clock<'a>(&'a mut u32);

    impl DelayNs for Clock<'_> {
        async fn delay_ns(&mut self, ns: u32) {
            *self.0 += ns / 1_000_000;
        }
    }

    #[test]
    fn set_up_finds_the_sensor_and_writes_every_step_in_order() {
        let mut bus = Fake::default();
        let mut waited = 0;
        assert_eq!(now(set_up(&mut bus, &mut Clock(&mut waited))), Some(0x6B));
        let wanted: Vec<(u8, u8)> = sensor::SETUP
            .iter()
            .filter_map(|step| match *step {
                Step::Write(register, value) => Some((register, value)),
                Step::Wait(_) => None,
            })
            .collect();
        assert_eq!(bus.written, wanted);
        assert_eq!(waited, 30);
        assert_eq!(bus.waited_ms, 0);
    }

    #[test]
    fn the_newest_word_wins_and_the_fifo_is_emptied() {
        // z = 0.5, then z = -0.5: half precision 0x3800 and 0xB800.
        let mut bus = Fake {
            fifo: vec![
                [0x13 << 3, 0, 0, 0, 0, 0x00, 0x38],
                [0x13 << 3, 0, 0, 0, 0, 0x00, 0xB8],
            ],
            ..Fake::default()
        };
        let got = now(newest(&mut bus, 0x6B)).unwrap().unwrap();
        assert_eq!(got[3], -0.5);
        assert!(bus.fifo.is_empty());
        assert_eq!(now(newest(&mut bus, 0x6B)), Ok(None));
    }
}
