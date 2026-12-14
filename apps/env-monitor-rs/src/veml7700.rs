//! VEML7700 ambient light sensor (Vishay, datasheet document 84286).
//!
//! Registers are 16 bits, little-endian, selected by a command code. A write
//! is `[command, lsb, msb]`; a read is the command code, a repeated START
//! and two bytes (`write-read`).

use wasmicon_hal::i2c::Bus;

/// I2C address (fixed; the part has no address pin). The SHT40 at 0x44
/// shares the bus.
pub const ADDRESS: u16 = 0x10;

/// Command code of ALS_CONF.
const ALS_CONF: u8 = 0x00;
/// Command code of the ALS output.
const ALS: u8 = 0x04;

/// ALS_CONF: gain x1 (bits 12:11 = 00), integration time 100 ms
/// (bits 9:6 = 0000), persistence 1, interrupt off, ALS_SD = 0 (on).
/// Written in full rather than trusting the power-on value, so the sensor
/// is on whatever state a replugged module comes up in.
const CONF: u16 = 0x0000;

/// Wait after `init` before the first `read`: 2.5 ms after power-on plus
/// one integration time (100 ms), with margin. A read before that returns
/// 0 or a stale count.
pub const SETTLE_MS: u32 = 150;

/// Turns the sensor on with `CONF`.
///
/// # Errors
/// The bus error when the write fails (`nack` when nothing is at 0x10).
pub fn init(bus: &Bus) -> Result<(), wasmicon_hal::ErrorCode> {
    let [lo, hi] = CONF.to_le_bytes();
    bus.write(ADDRESS, &[ALS_CONF, lo, hi])
}

/// Reads the ALS count: one `write-read` of 2 bytes.
///
/// # Errors
/// The bus error when the transfer fails, `io` when fewer than two bytes
/// come back.
pub fn read(bus: &Bus) -> Result<u16, wasmicon_hal::ErrorCode> {
    let mut buf = [0u8; 2];
    match bus.write_read(ADDRESS, &[ALS], &mut buf)? {
        2 => Ok(u16::from_le_bytes(buf)),
        _ => Err(wasmicon_hal::ErrorCode::Io),
    }
}

/// Illuminance in centi-lux for an ALS count at `CONF`.
///
/// The datasheet gives 0.0042 lx per count at gain x2 and 800 ms, and each
/// halving of the gain or of the integration time doubles it: gain x1 and
/// 100 ms is 16 times that, 0.0672 lx per count, so the full scale is about
/// 4400 lx (indoor light without saturating). Older datasheet revisions said
/// 0.0036 (0.0576 here); Vishay corrected it. The correction formula the
/// application note gives for high counts is not applied: at gain x1 it
/// matters only near the top of the range.
#[must_use]
pub fn lux_centi(raw: u16) -> i32 {
    // 65535 * 672 = 44_039_520 fits in i32.
    (i32::from(raw) * 672) / 100
}

#[cfg(test)]
mod tests {
    use super::lux_centi;

    #[test]
    fn counts_convert_at_0_0672_lux() {
        assert_eq!(lux_centi(0), 0);
        assert_eq!(lux_centi(3000), 20160); // 201.60 lx
        assert_eq!(lux_centi(65535), 440_395); // full scale, 4403.95 lx
    }
}
