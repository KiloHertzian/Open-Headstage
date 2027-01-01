//! The ST LSM6DSV16X: the registers used here and how to read its answers.
//!
//! Its own sensor fusion ("SFLP", game rotation vector: gyroscope and
//! accelerometer, no compass) puts an orientation into its FIFO 480 times a
//! second.
//!
//! Register names and values follow ST's datasheet DS13510 and ST's driver
//! `lsm6dsv16x-pid` (BSD-3-Clause, Copyright (c) STMicroelectronics); the
//! order of the set-up follows ST's `lsm6dsv16x_sensor_fusion` example. No
//! code of theirs is copied.

/// The two possible I²C addresses. SparkFun's board uses `0x6B` as delivered.
pub const ADDRESSES: [u8; 2] = [0x6B, 0x6A];

/// `WHO_AM_I` register.
pub const WHO_AM_I: u8 = 0x0F;
/// What `WHO_AM_I` answers.
pub const WHO_AM_I_VALUE: u8 = 0x70;

/// `FIFO_STATUS1`, followed by `FIFO_STATUS2`.
pub const FIFO_STATUS1: u8 = 0x1B;
/// `FIFO_DATA_OUT_TAG`, followed by six data bytes.
pub const FIFO_DATA_OUT_TAG: u8 = 0x78;
/// Bytes of one FIFO word: the tag and the data.
pub const FIFO_WORD_LEN: usize = 7;
/// `OUTX_L_A`, the first of the six bytes of the accelerometer's x, y and z.
pub const OUTX_L_A: u8 = 0x28;
/// Tag of a game rotation vector word.
const TAG_GAME_ROTATION: u8 = 0x13;

const FUNC_CFG_ACCESS: u8 = 0x01;
const FIFO_CTRL4: u8 = 0x0A;
const CTRL1: u8 = 0x10;
const CTRL2: u8 = 0x11;
const CTRL3: u8 = 0x12;
const CTRL6: u8 = 0x15;
const CTRL8: u8 = 0x17;
// Registers of the embedded functions bank, reached through FUNC_CFG_ACCESS.
const EMB_FUNC_EN_A: u8 = 0x04;
const EMB_FUNC_FIFO_EN_A: u8 = 0x44;
const SFLP_ODR: u8 = 0x5E;

/// One step of the set-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Write this value to this register.
    Write(u8, u8),
    /// Wait this many milliseconds.
    Wait(u32),
}

use Step::{Wait, Write};

/// Set-up of the sensor, in order.
pub const SETUP: &[Step] = &[
    // FUNC_CFG_ACCESS.SW_POR: start again from the reset state.
    Write(FUNC_CFG_ACCESS, 0x04),
    Wait(30),
    // CTRL3: BDU (no half-updated values), IF_INC (read several registers in
    // one go).
    Write(CTRL3, 0x44),
    // CTRL8.FS_XL: accelerometer range ±4 g.
    Write(CTRL8, 0x01),
    // CTRL6.FS_G: gyroscope range ±2000 degrees a second.
    Write(CTRL6, 0x04),
    // FUNC_CFG_ACCESS.EMB_FUNC_REG_ACCESS: the embedded functions bank.
    Write(FUNC_CFG_ACCESS, 0x80),
    // EMB_FUNC_FIFO_EN_A.SFLP_GAME_FIFO_EN: put the rotation into the FIFO.
    Write(EMB_FUNC_FIFO_EN_A, 0x02),
    // SFLP_ODR.SFLP_GAME_ODR = 101: 480 Hz (the other bits keep their reset
    // values).
    Write(SFLP_ODR, 0x6B),
    Write(FUNC_CFG_ACCESS, 0x00),
    // FIFO_CTRL4.FIFO_MODE = 110: continuous, the oldest word makes room.
    Write(FIFO_CTRL4, 0x06),
    // CTRL1.ODR_XL and CTRL2.ODR_G: 480 Hz, high-performance mode.
    Write(CTRL1, 0x08),
    Write(CTRL2, 0x08),
    // EMB_FUNC_EN_A.SFLP_GAME_EN: start the sensor fusion.
    Write(FUNC_CFG_ACCESS, 0x80),
    Write(EMB_FUNC_EN_A, 0x02),
    Write(FUNC_CFG_ACCESS, 0x00),
];

/// Set-up for watching while asleep: only the accelerometer, at low power.
pub const LOW_POWER: &[Step] = &[
    // FUNC_CFG_ACCESS.SW_POR: gyroscope, fusion and FIFO are off after it.
    Write(FUNC_CFG_ACCESS, 0x04),
    Wait(30),
    Write(CTRL3, 0x44),
    Write(CTRL8, 0x01),
    // CTRL1: low-power mode 1 (two samples averaged), 60 Hz.
    Write(CTRL1, 0x45),
];

/// The accelerometer's x, y and z from the six bytes at [`OUTX_L_A`]. At the
/// ±4 g range set here, one step is 0.122 mg.
pub fn acceleration(data: &[u8; 6]) -> [i16; 3] {
    [0, 2, 4].map(|i| i16::from_le_bytes([data[i], data[i + 1]]))
}

/// Number of words waiting in the FIFO, from `FIFO_STATUS1` and
/// `FIFO_STATUS2` (`DIFF_FIFO`, 9 bits).
pub fn fifo_level(status1: u8, status2: u8) -> u16 {
    u16::from(status1) | (u16::from(status2 & 0x01) << 8)
}

/// The orientation `[w, x, y, z]` in a FIFO word, or `None` when the word is
/// something else or not a number.
pub fn game_rotation(word: &[u8; FIFO_WORD_LEN]) -> Option<[f32; 4]> {
    // FIFO_DATA_OUT_TAG.TAG_SENSOR is in bits 7 to 3.
    if word[0] >> 3 != TAG_GAME_ROTATION {
        return None;
    }
    let part = |i: usize| half_to_f32(u16::from_le_bytes([word[i], word[i + 1]]));
    let (mut x, mut y, mut z) = (part(1), part(3), part(5));
    let mut sum = x * x + y * y + z * z;
    if !sum.is_finite() || sum > 1.1 {
        return None;
    }
    // The chip sends x, y, z of a unit quaternion with w not below zero.
    if sum > 1.0 {
        let length = sqrt(sum);
        (x, y, z) = (x / length, y / length, z / length);
        sum = 1.0;
    }
    Some([sqrt(1.0 - sum), x, y, z])
}

/// A 16-bit floating point number (IEEE 754 half precision).
fn half_to_f32(half: u16) -> f32 {
    let sign = u32::from(half & 0x8000) << 16;
    let exponent = u32::from(half >> 10) & 0x1F;
    let fraction = u32::from(half & 0x03FF);
    match exponent {
        // Zero and the very small numbers: fraction × 2^-24.
        0 => {
            let value = fraction as f32 / 16_777_216.0;
            if sign == 0 { value } else { -value }
        }
        0x1F => f32::from_bits(sign | 0x7F80_0000 | (fraction << 13)),
        _ => f32::from_bits(sign | ((exponent + 112) << 23) | (fraction << 13)),
    }
}

/// Square root without the standard library (Newton's method), for 0 to 2.
fn sqrt(value: f32) -> f32 {
    if value <= 0.0 {
        return 0.0;
    }
    // Halving the exponent gives a first guess within a few percent.
    let mut root = f32::from_bits((value.to_bits() >> 1) + 0x1FC0_0000);
    for _ in 0..4 {
        root = 0.5 * (root + value / root);
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(tag: u8, x: u16, y: u16, z: u16) -> [u8; FIFO_WORD_LEN] {
        let [xl, xh] = x.to_le_bytes();
        let [yl, yh] = y.to_le_bytes();
        let [zl, zh] = z.to_le_bytes();
        [tag << 3, xl, xh, yl, yh, zl, zh]
    }

    #[test]
    fn half_precision_numbers_are_read_right() {
        assert_eq!(half_to_f32(0x0000), 0.0);
        assert_eq!(half_to_f32(0x3C00), 1.0);
        assert_eq!(half_to_f32(0xBC00), -1.0);
        assert_eq!(half_to_f32(0x3800), 0.5);
        assert_eq!(half_to_f32(0x3555), 0.333_251_95);
        assert_eq!(half_to_f32(0x0001), 1.0 / 16_777_216.0);
        assert_eq!(half_to_f32(0x8001), -1.0 / 16_777_216.0);
        assert!(half_to_f32(0x7C00).is_infinite());
        assert!(half_to_f32(0x7E00).is_nan());
    }

    #[test]
    fn the_square_root_is_close() {
        for i in 0..=20_000 {
            let value = i as f32 / 10_000.0;
            assert!((sqrt(value) - value.sqrt()).abs() < 1e-6, "{value}");
        }
    }

    #[test]
    fn a_rotation_word_gives_a_unit_quaternion() {
        // x = y = 0, z = 0.5: a turn of 60 degrees.
        let q = game_rotation(&word(0x13, 0, 0, 0x3800)).unwrap();
        assert!((q[0] - 0.866_025_4).abs() < 1e-6);
        assert_eq!(&q[1..], &[0.0, 0.0, 0.5]);
        // The tag counter and the lowest bit do not matter.
        let mut counted = word(0x13, 0, 0, 0x3800);
        counted[0] |= 0x07;
        assert_eq!(game_rotation(&counted), Some(q));
    }

    #[test]
    fn a_quaternion_a_little_too_long_is_shortened() {
        // 0.7080 twice: the sum of squares is just above 1.
        let q = game_rotation(&word(0x13, 0x39AA, 0x39AA, 0)).unwrap();
        assert_eq!(q[0], 0.0);
        let length: f32 = q.iter().map(|v| v * v).sum();
        assert!((length - 1.0).abs() < 1e-5);
    }

    #[test]
    fn other_words_and_broken_numbers_give_nothing() {
        for tag in [0x00, 0x01, 0x02, 0x16, 0x17] {
            assert_eq!(game_rotation(&word(tag, 0, 0, 0)), None);
        }
        assert_eq!(game_rotation(&word(0x13, 0x7E00, 0, 0)), None);
        assert_eq!(game_rotation(&word(0x13, 0x7C00, 0, 0)), None);
        assert_eq!(game_rotation(&word(0x13, 0x3C00, 0x3C00, 0)), None);
    }

    #[test]
    fn acceleration_is_signed_and_low_byte_first() {
        assert_eq!(
            acceleration(&[0x01, 0x00, 0xFF, 0xFF, 0x00, 0x20]),
            [1, -1, 8192]
        );
    }

    #[test]
    fn low_power_leaves_the_gyroscope_off() {
        assert!(!LOW_POWER.iter().any(|s| matches!(s, Write(CTRL2, _))));
        assert!(LOW_POWER.contains(&Write(CTRL1, 0x45)));
    }

    #[test]
    fn the_level_of_the_fifo_has_nine_bits() {
        assert_eq!(fifo_level(0x34, 0x01), 0x134);
        assert_eq!(fifo_level(0x34, 0xFE), 0x34);
    }

    #[test]
    fn set_up_leaves_the_embedded_bank_closed_and_starts_at_480_hz() {
        let last_bank = SETUP.iter().rev().find_map(|step| match step {
            Write(FUNC_CFG_ACCESS, value) => Some(*value),
            _ => None,
        });
        assert_eq!(last_bank, Some(0));
        assert!(SETUP.contains(&Write(SFLP_ODR, 0x6B)));
        assert!(SETUP.contains(&Write(CTRL2, 0x08)));
        assert_eq!(SETUP[1], Wait(30));
    }
}
