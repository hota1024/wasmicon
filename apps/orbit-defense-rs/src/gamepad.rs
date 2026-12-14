//! Adafruit Mini I2C STEMMA QT Gamepad (product 5743): an ATtiny816 running
//! Adafruit's seesaw firmware, with six buttons and a two-axis joystick.
//!
//! The same file is in `apps/pentafall-rs` and `apps/orbit-defense-rs`.
//! Copied rather than shared so that each game stays an independent app,
//! like the font; fix both copies together.
//!
//! Pin numbers, the active-low buttons and the joystick's orientation are
//! from Adafruit's guide (learn.adafruit.com/gamepad-qt, pinouts and
//! CircuitPython pages). The register numbers, the waits and the byte order
//! are those of the Adafruit_seesaw Arduino library (Adafruit_seesaw.h and
//! .cpp): on the ATtiny816 the ADC register is the channel offset plus the
//! pin number, and both the button bits and the ADC value are big-endian.
//!
//! One `read` makes three transfers, each, as the library does, a write of
//! the register, a wait, then a separate read: the button bits (4 bytes),
//! then the X axis (2 bytes), then the Y axis (2 bytes). The host's I2C
//! replay answers the reads in this order.

use wasmicon_hal::i2c::Bus;
use wasmicon_hal::time;

/// I2C address with both address jumpers intact (0x50 to 0x53).
pub const ADDRESS: u16 = 0x50;

const GPIO_BASE: u8 = 0x01;
const GPIO_DIRCLR_BULK: u8 = 0x03;
const GPIO_BULK: u8 = 0x04;
const GPIO_BULK_SET: u8 = 0x05;
const GPIO_PULLENSET: u8 = 0x0B;
const ADC_BASE: u8 = 0x09;
const ADC_CHANNEL_OFFSET: u8 = 0x07;

/// seesaw pins of the buttons and the joystick.
const PIN_SELECT: u32 = 0;
const PIN_B: u32 = 1;
const PIN_Y: u32 = 2;
const PIN_A: u32 = 5;
const PIN_X: u32 = 6;
const PIN_START: u32 = 16;
const PIN_STICK_X: u8 = 14;
const PIN_STICK_Y: u8 = 15;

const PIN_MASK: u32 = (1 << PIN_SELECT)
    | (1 << PIN_B)
    | (1 << PIN_Y)
    | (1 << PIN_A)
    | (1 << PIN_X)
    | (1 << PIN_START);

/// Time the seesaw needs between the register write and the read: the
/// defaults of Adafruit_seesaw for a GPIO read and for an ADC read.
const GPIO_WAIT_US: u32 = 250;
const ADC_WAIT_US: u32 = 500;

/// Button bits of `State::buttons`. These are this app's own numbering,
/// not seesaw pins. On the pad, A / B / X / Y sit right / bottom / top /
/// left in a diamond; Start is left of center and Select right of it.
pub const A: u8 = 1 << 0;
pub const B: u8 = 1 << 1;
pub const X: u8 = 1 << 2;
pub const Y: u8 = 1 << 3;
pub const SELECT: u8 = 1 << 4;
pub const START: u8 = 1 << 5;

/// One reading of the pad.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct State {
    /// Buttons held, as `A | B | ...`.
    pub buttons: u8,
    /// Joystick, -512..=511 on each axis: +x to the right, +y down (screen
    /// direction).
    pub x: i16,
    pub y: i16,
}

/// Sets the six button pins to inputs with pull-ups. Three writes.
///
/// # Errors
/// The first transfer that fails.
pub fn init(bus: &Bus) -> Result<(), wasmicon_hal::ErrorCode> {
    for reg in [GPIO_DIRCLR_BULK, GPIO_PULLENSET, GPIO_BULK_SET] {
        let m = PIN_MASK.to_be_bytes();
        bus.write(ADDRESS, &[GPIO_BASE, reg, m[0], m[1], m[2], m[3]])?;
    }
    Ok(())
}

/// Reads the buttons and both axes. `None` if any transfer fails.
pub fn read(bus: &Bus) -> Option<State> {
    let mut gpio = [0u8; 4];
    let mut x = [0u8; 2];
    let mut y = [0u8; 2];
    transfer(bus, GPIO_BASE, GPIO_BULK, GPIO_WAIT_US, &mut gpio)?;
    transfer(
        bus,
        ADC_BASE,
        ADC_CHANNEL_OFFSET + PIN_STICK_X,
        ADC_WAIT_US,
        &mut x,
    )?;
    transfer(
        bus,
        ADC_BASE,
        ADC_CHANNEL_OFFSET + PIN_STICK_Y,
        ADC_WAIT_US,
        &mut y,
    )?;
    Some(decode(gpio, x, y))
}

fn transfer(bus: &Bus, base: u8, reg: u8, wait_us: u32, buf: &mut [u8]) -> Option<()> {
    bus.write(ADDRESS, &[base, reg]).ok()?;
    time::sleep_us(wait_us);
    match bus.read(ADDRESS, buf) {
        Ok(n) if n == buf.len() => Some(()),
        _ => None,
    }
}

/// Turns the raw bytes into a `State`. The pins are active low (pressed
/// reads 0). The ADC is 10 bits, big-endian; Adafruit's example reports
/// `1023 - raw` so that left and down are 0, which here becomes -512 for
/// left and +511 for down.
#[must_use]
pub fn decode(gpio: [u8; 4], x: [u8; 2], y: [u8; 2]) -> State {
    let bits = u32::from_be_bytes(gpio);
    let mut buttons = 0;
    for (pin, bit) in [
        (PIN_A, A),
        (PIN_B, B),
        (PIN_X, X),
        (PIN_Y, Y),
        (PIN_SELECT, SELECT),
        (PIN_START, START),
    ] {
        if bits & (1 << pin) == 0 {
            buttons |= bit;
        }
    }
    let raw = |b: [u8; 2]| i16::from_be_bytes(b) & 0x3FF;
    State {
        buttons,
        x: 511 - raw(x),
        y: raw(y) - 512,
    }
}

/// A reading and the one before it, for presses.
#[derive(Clone, Copy, Default)]
pub struct Input {
    pub now: State,
    pub prev: State,
}

impl Input {
    /// Whether `button` went down since the previous reading.
    #[must_use]
    pub fn pressed(&self, button: u8) -> bool {
        self.now.buttons & button != 0 && self.prev.buttons & button == 0
    }

    /// Whether `button` is held. Pentafall reacts to presses only; the
    /// copies of this file stay identical, so the method stays.
    #[allow(dead_code)]
    #[must_use]
    pub fn held(&self, button: u8) -> bool {
        self.now.buttons & button != 0
    }
}

#[cfg(test)]
mod tests {
    use super::{A, B, SELECT, START, X, Y, decode};

    const IDLE: [u8; 4] = [0x00, 0x01, 0x00, 0x67];

    #[test]
    fn released_pins_read_high() {
        let s = decode(IDLE, [0x01, 0xFF], [0x02, 0x00]);
        assert_eq!(s.buttons, 0);
        assert_eq!((s.x, s.y), (0, 0));
    }

    #[test]
    fn each_button_maps_to_its_pin() {
        for (pin, bit) in [(5, A), (1, B), (6, X), (2, Y), (0, SELECT), (16, START)] {
            let bits = u32::from_be_bytes(IDLE) & !(1u32 << pin);
            let s = decode(bits.to_be_bytes(), [0x01, 0xFF], [0x02, 0x00]);
            assert_eq!(s.buttons, bit, "pin {pin}");
        }
    }

    #[test]
    fn stick_follows_screen_directions() {
        // Raw 1023 on X is full left in Adafruit's orientation (1023 - raw = 0).
        assert_eq!(decode(IDLE, [0x03, 0xFF], [0x02, 0x00]).x, -512);
        assert_eq!(decode(IDLE, [0x00, 0x00], [0x02, 0x00]).x, 511);
        // Raw 1023 on Y is full down (1023 - raw = 0 is down).
        assert_eq!(decode(IDLE, [0x01, 0xFF], [0x03, 0xFF]).y, 511);
        assert_eq!(decode(IDLE, [0x01, 0xFF], [0x00, 0x00]).y, -512);
    }
}
