//! SHT4x (SHT40 / SHT41 / SHT45) readout: a copy of the conversion and
//! readout of `apps/sensor-display-rs/src/sht4x.rs` (apps/README.md §1).
//!
//! Copied rather than shared so that this demo stays an independent app,
//! like the font. The address here is this app's own: sensor-display keeps
//! its three copies of `ADDRESS` in step by itself.

use wasmicon_hal::i2c::Bus;
use wasmicon_hal::time;

/// I2C address. It depends on the part suffix (-AD1B is 0x44). The
/// VEML7700 at 0x10 shares the bus.
pub const ADDRESS: u16 = 0x44;

/// Single-shot measurement, high precision.
const MEASURE: [u8; 1] = [0xFD];

/// Wait for the measurement to finish: at most 8.3 ms for the
/// high-precision measurement. Too short a wait reads the value before
/// conversion on hardware (CRC mismatch), which the host does not show.
const MEASURE_MS: u32 = 15;

/// CRC-8: polynomial 0x31, initial value 0xFF, no reflection.
#[must_use]
pub fn crc8(data: &[u8]) -> u8 {
    let mut crc: u8 = 0xFF;
    for &b in data {
        crc ^= b;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 {
                (crc << 1) ^ 0x31
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// Raw measurement.
pub struct Reading {
    pub raw_t: u16,
    pub raw_h: u16,
}

/// Readout failure.
pub enum Error {
    /// The bus transfer failed.
    Io,
    /// The CRC did not match.
    Crc,
}

/// Takes one measurement and reads it back: one write, then one read of
/// 6 bytes.
///
/// # Errors
/// `Io` if a transfer fails, `Crc` if a checksum does not match.
pub fn read(bus: &Bus) -> Result<Reading, Error> {
    if bus.write(ADDRESS, &MEASURE).is_err() {
        return Err(Error::Io);
    }
    time::sleep_ms(MEASURE_MS);

    let mut buf = [0u8; 6];
    match bus.read(ADDRESS, &mut buf) {
        Ok(6) => {}
        _ => return Err(Error::Io),
    }
    if crc8(&buf[0..2]) != buf[2] || crc8(&buf[3..5]) != buf[5] {
        return Err(Error::Crc);
    }
    Ok(Reading {
        raw_t: (u16::from(buf[0]) << 8) | u16::from(buf[1]),
        raw_h: (u16::from(buf[3]) << 8) | u16::from(buf[4]),
    })
}

/// Temperature in centi-degrees Celsius: `-45 + 175 * raw / 65535`.
#[must_use]
pub fn temp_centi(raw_t: u16) -> i32 {
    -4500 + (17500 * i32::from(raw_t)) / 65535
}

/// Relative humidity in centi-percent: `-6 + 125 * raw / 65535`, clamped to
/// 0..=100 % as the datasheet says.
#[must_use]
pub fn humidity_centi(raw_h: u16) -> i32 {
    (-600 + (12500 * i32::from(raw_h)) / 65535).clamp(0, 10000)
}

#[cfg(test)]
mod tests {
    use super::{crc8, humidity_centi, temp_centi};

    /// The first line of `verify/env-monitor-replay.txt`, a response recorded
    /// from a real SHT40 (the same bytes as `verify/sht4x-replay.txt`).
    const FIXTURE: [u8; 6] = [0x67, 0x54, 0xc0, 0xa4, 0xd8, 0x40];

    #[test]
    fn fixture_converts_to_the_recorded_values() {
        assert_eq!(crc8(&FIXTURE[0..2]), FIXTURE[2]);
        assert_eq!(crc8(&FIXTURE[3..5]), FIXTURE[5]);
        let raw_t = (u16::from(FIXTURE[0]) << 8) | u16::from(FIXTURE[1]);
        let raw_h = (u16::from(FIXTURE[3]) << 8) | u16::from(FIXTURE[4]);
        assert_eq!(temp_centi(raw_t), 2563);
        assert_eq!(humidity_centi(raw_h), 7449);
    }

    #[test]
    fn humidity_is_clamped() {
        assert_eq!(humidity_centi(0), 0);
        assert_eq!(humidity_centi(65535), 10000);
    }
}
