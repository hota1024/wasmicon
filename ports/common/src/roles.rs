//! Role map (role name -> GPIO number) and the config slot format that holds
//! it (docs/app-workflow.md §3.9), together with the board's display and
//! touch entries (`Wiring`; docs/device-layer.md §5.2, §11.3), the pins of
//! its SPI and I2C buses (`Buses`) and of the guest's UART (`UartPins`;
//! docs/abi-spec.md §8).
//!
//! Role names are not firmware vocabulary. They are a contract between the
//! app (`[requirements] pin-roles` in `wasmicon.toml`) and the wiring
//! (`[board.<name>.roles]`); the firmware only answers `pin-by-role` from the
//! table `deploy` wrote to the config slot. The firmware has no default table:
//! with an empty or corrupt slot it hands out no role and drives no pin. The
//! layout is on `Header`.
//!
//! The body is text so that no new compatibility axis (role IDs) is needed
//! and a flash dump stays human-readable (docs/app-workflow.md §3.9).
//!
//! The writer (CLI) and the reader (firmware) share this module so the checks
//! are written once. Without `alloc`, the name length and the number of roles
//! are bounded (`MAX_NAME` / `MAX_ROLES`).

use crate::crc32;
use crate::fmt::Buf;
use crate::profile::{Profile, Slot};

/// Identifier at the start of the slot. Distinct from the app slot's `"WMCA"`.
pub const MAGIC: [u8; 4] = *b"WMCR";

/// Newest format version this firmware reads. Version 1 holds roles only;
/// version 2 may add one `@display=` line, version 3 one `@touch=` line too,
/// version 4 a `scale=` on the display line (docs/TODO.md §6-10),
/// version 5 an `st7789` display line, version 6 the `@spi0=` and
/// `@i2c0=` bus lines and version 7 the `@uart1=` line.
/// The writer uses the lowest version that holds the entries, so a firmware
/// that reads only version 1 keeps reading every other app's roles
/// (docs/TODO.md §6-5), one without touch every app without it, one
/// without `scale` every app at 1x, one without the ST7789 every other
/// display, one without bus lines every app on the default bus pins, and
/// one without the UART line every app that does not use the UART. Such a
/// firmware refuses a newer table as `UnsupportedVersion`, which names the
/// cause in its boot line.
pub const FORMAT_VERSION: u16 = 7;

/// Header size. The body starts right after it.
pub const HEADER_LEN: usize = 16;

/// Maximum number of roles.
pub const MAX_ROLES: usize = 8;

/// Maximum role name length in bytes.
pub const MAX_NAME: usize = 16;

/// Maximum body length. Holds `MAX_ROLES` lines of (16-byte name + `=` + 3-digit
/// number + newline) plus the longest display, touch, bus and UART lines (a
/// test locks this in). 256 until version 3: the touch line did not fit next to them.
pub const MAX_BODY: usize = 384;

/// Buffer size for the boot line of `describe`: the body, each line one
/// character longer at most, the prefix, and the note on a display and a
/// touch entry whose backend the build leaves out (`NOT_BUILT`).
pub const DESCRIBE_LEN: usize = MAX_BODY + 32 + 2 * NOT_BUILT.len();

/// What `describe` appends to a display or touch entry whose backend this
/// build leaves out (`crate::backends`): the entry is kept, so the roles
/// stay, but that device does not open.
pub const NOT_BUILT: &str = " (not in this firmware)";

/// Prefix of the display line. `@` cannot start a role name (`valid_name`).
const DISPLAY_KEY: &[u8] = b"@display=";

/// Prefix of the touch line.
const TOUCH_KEY: &[u8] = b"@touch=";

/// Prefix of the line that moves the pins of `spi.bus` index 0.
const SPI0_KEY: &[u8] = b"@spi0=";

/// Prefix of the line that moves the pins of `i2c.bus` index 0.
const I2C0_KEY: &[u8] = b"@i2c0=";

/// Prefix of the line that gives `uart.port` index 1 its pins.
const UART1_KEY: &[u8] = b"@uart1=";

/// Identifier of the binding after the body: the table belongs to the app
/// whose CRC follows (`binding`).
pub const BIND_MAGIC: [u8; 4] = *b"WMCB";

/// Size of the binding: `BIND_MAGIC`, then the app's CRC-32 (u32 LE).
pub const BIND_LEN: usize = 8;

/// Size reserved for the config slot (one flash erase unit).
pub const SLOT_LEN: u32 = 4096;

/// Why the role map cannot be read or built.
///
/// The text is a `&'static str` (no `core::fmt`). Which entry failed is
/// reported by the writer (CLI), which calls `insert` one entry at a time.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RolesError {
    /// Erased (`0xff`) or never written. Not a failure but "empty".
    Empty,
    /// Wrong magic.
    BadMagic,
    /// A version this firmware cannot read.
    UnsupportedVersion,
    /// The body is too long (over `MAX_BODY`) or points past the slot.
    TooLong,
    /// CRC mismatch.
    BadCrc,
    /// A line is not of the form `name=gpio`.
    BadLine,
    /// A role name contains a disallowed character or has a bad length.
    BadName,
    /// A GPIO number is not a decimal number.
    BadNumber,
    /// More than `MAX_ROLES` roles.
    TooMany,
    /// The same role name appears twice.
    DuplicateName,
    /// Two roles are assigned to the same GPIO number.
    DuplicatePin,
    /// A GPIO number exceeds the board's GPIO count.
    OutOfRange,
    /// A reserved pin (trace UART, flash, radio chip and so on).
    Reserved,
    /// A pin the port uses for SPI / I2C. Assigning it breaks the bus silently.
    BusPin,
    /// The firmware's end reaches into the config slot. Must not be read.
    Overlap,
    /// The display line is malformed, repeated, or has a value out of range.
    BadDisplay,
    /// The touch line is malformed, repeated, or does not match the display.
    BadTouch,
    /// A bus line is malformed or repeated, names a pin the bus cannot be
    /// routed to, or the board's buses cannot be moved at all.
    BadBus,
    /// The UART line is malformed or repeated, names a pin the UART cannot
    /// use, or the board gives the guest no UART pins.
    BadUart,
    /// A pin the guest's UART uses. Assigning it breaks the UART silently.
    UartPin,
    /// The table was written for another app than the one in the app slot
    /// (`binding`). Its pins belong to that app.
    OtherApp,
}

impl RolesError {
    /// Text for the log.
    #[must_use]
    pub fn reason(self) -> &'static str {
        match self {
            RolesError::Empty => "roles empty",
            RolesError::BadMagic => "roles magic mismatch",
            RolesError::UnsupportedVersion => "roles format version not supported",
            RolesError::TooLong => "roles too long",
            RolesError::BadCrc => "roles crc mismatch",
            RolesError::BadLine => "roles line is not name=gpio",
            RolesError::BadName => "role name must be 1..16 of a-z 0-9 - starting with a-z",
            RolesError::BadNumber => "role gpio is not a decimal number",
            RolesError::TooMany => "too many roles",
            RolesError::DuplicateName => "role name appears twice",
            RolesError::DuplicatePin => "two roles share one gpio",
            RolesError::OutOfRange => "role gpio out of range",
            RolesError::Reserved => "role gpio is reserved",
            RolesError::BusPin => "role gpio is used by spi / i2c",
            RolesError::Overlap => "firmware overlaps the roles slot",
            RolesError::BadDisplay => "display entry is malformed",
            RolesError::BadTouch => "touch entry is malformed or has no matching display",
            RolesError::BadBus => "bus entry is malformed or names a pin the bus cannot use",
            RolesError::BadUart => "uart entry is malformed or names a pin the uart cannot use",
            RolesError::UartPin => "role gpio is used by the uart",
            RolesError::OtherApp => "roles belong to another app",
        }
    }

    /// Whether the slot is empty. The one case that is not an error.
    #[must_use]
    pub fn is_empty(self) -> bool {
        self == RolesError::Empty
    }
}

/// The pins of `spi.bus` index 0. CS is not one of them: the guest drives
/// it through `gpio` (`wit/spi.wit`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpiPins {
    pub sck: u32,
    pub mosi: u32,
    pub miso: u32,
}

/// The pins of `i2c.bus` index 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct I2cPins {
    pub sda: u32,
    pub scl: u32,
}

/// The pins of the buses whose pins can be moved: `spi.bus` index 0 and
/// `i2c.bus` index 0 (docs/abi-spec.md §8).
///
/// In a profile these are the board's defaults; in a `Wiring` they are the
/// config slot's overrides, `None` where the slot keeps the default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Buses {
    pub spi0: Option<SpiPins>,
    pub i2c0: Option<I2cPins>,
}

impl Buses {
    /// No bus. The host mock's defaults, and a `Wiring` that moves nothing.
    pub const NONE: Buses = Buses {
        spi0: None,
        i2c0: None,
    };

    /// Whether neither bus is set.
    #[must_use]
    pub const fn is_none(&self) -> bool {
        self.spi0.is_none() && self.i2c0.is_none()
    }

    /// Every signal of both buses with its pin, `None` for a bus that is
    /// not set. Each pin is named by its signal, so no caller depends on
    /// the order.
    #[must_use]
    pub const fn signals(&self) -> [(Signal, Option<u32>); 5] {
        let (sck, mosi, miso) = match self.spi0 {
            Some(s) => (Some(s.sck), Some(s.mosi), Some(s.miso)),
            None => (None, None, None),
        };
        let (sda, scl) = match self.i2c0 {
            Some(i) => (Some(i.sda), Some(i.scl)),
            None => (None, None),
        };
        [
            (Signal::Sck, sck),
            (Signal::Mosi, mosi),
            (Signal::Miso, miso),
            (Signal::Sda, sda),
            (Signal::Scl, scl),
        ]
    }

    /// Every pin of both buses, `None` for a bus that is not set.
    #[must_use]
    pub fn pins(&self) -> [Option<u32>; 5] {
        self.signals().map(|(_, pin)| pin)
    }

    /// Whether `pin` is one of the buses' pins.
    #[must_use]
    pub fn owns(&self, pin: u32) -> bool {
        self.pins().contains(&Some(pin))
    }

    /// `self` with every bus `over` sets in place of this one's.
    #[must_use]
    pub const fn overlaid(&self, over: &Buses) -> Buses {
        Buses {
            spi0: match over.spi0 {
                Some(s) => Some(s),
                None => self.spi0,
            },
            i2c0: match over.i2c0 {
                Some(i) => Some(i),
                None => self.i2c0,
            },
        }
    }
}

/// Which pins a chip can route the signals of `spi.bus` 0 and `i2c.bus` 0 to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinMux {
    /// The bus pins cannot be moved: the port does not implement the buses
    /// (rp2040), or has no pins at all (the host mock).
    Fixed,
    /// The GPIO matrix routes any signal to any GPIO (ESP32-S3 / C5 / P4).
    Matrix,
    /// FUNCSEL of the RP2040 / RP2350: SPI0 and I2C0 reach only a fixed set
    /// of GPIOs (`rp2_routes`).
    Rp2,
}

/// A bus whose pins can be moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bus {
    /// `spi.bus` index 0.
    Spi0,
    /// `i2c.bus` index 0.
    I2c0,
}

impl Bus {
    /// The interface that names it (`spi` / `i2c`); the index is 0.
    #[must_use]
    pub const fn interface(self) -> &'static str {
        match self {
            Bus::Spi0 => "spi",
            Bus::I2c0 => "i2c",
        }
    }
}

/// The signal a bus pin carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Sck,
    Mosi,
    Miso,
    Sda,
    Scl,
}

impl Signal {
    /// The key that names it in a bus line and in `wasmicon.toml`.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Signal::Sck => "sck",
            Signal::Mosi => "mosi",
            Signal::Miso => "miso",
            Signal::Sda => "sda",
            Signal::Scl => "scl",
        }
    }

    /// The bus it belongs to.
    #[must_use]
    pub const fn bus(self) -> Bus {
        match self {
            Signal::Sck | Signal::Mosi | Signal::Miso => Bus::Spi0,
            Signal::Sda | Signal::Scl => Bus::I2c0,
        }
    }
}

impl PinMux {
    /// Whether a moved bus may put `signal` on GPIO `pin` (range and
    /// reserved pins aside). Never for `Fixed`.
    #[must_use]
    pub const fn routes(self, signal: Signal, pin: u32) -> bool {
        match self {
            PinMux::Fixed => false,
            PinMux::Matrix => true,
            PinMux::Rp2 => rp2_routes(signal, pin),
        }
    }

    /// Whether the guest's UART (UART1) may put `signal` on GPIO `pin`
    /// (range and reserved pins aside). Never for `Fixed`.
    #[must_use]
    pub const fn routes_uart(self, signal: UartSignal, pin: u32) -> bool {
        match self {
            PinMux::Fixed => false,
            PinMux::Matrix => true,
            PinMux::Rp2 => rp2_routes_uart1(signal, pin),
        }
    }
}

/// Whether FUNCSEL connects GPIO `pin` to `signal` of UART1: TX at GP4, 8,
/// 20 and 24, RX one above each (rp235x-hal 0.4.0 and rp2040-hal 0.12.0
/// `src/uart/pins.rs`). The RP2350's UART-aux pins are not accepted, so the
/// rule is the RP2040's too (docs/decisions.md A-19).
const fn rp2_routes_uart1(signal: UartSignal, pin: u32) -> bool {
    let tx = match signal {
        UartSignal::Tx => pin,
        UartSignal::Rx => pin.wrapping_sub(1),
    };
    matches!(tx, 4 | 8 | 20 | 24)
}

/// Whether FUNCSEL connects GPIO `pin` to `signal` of SPI0 / I2C0. GPIOs come
/// in banks of eight, SPI0 on the even banks (0..=7, 16..=23, 32..=39) and
/// SPI1 on the odd ones, with RX / CSn / SCK / TX in each group of four;
/// I2C0 takes SDA / SCL on the first two of every group of four
/// (the `impl_valid_spi!` and I2C pin tables of rp235x-hal 0.4.0, which
/// follow the GPIO function table of the RP2350 datasheet).
const fn rp2_routes(signal: Signal, pin: u32) -> bool {
    let spi0 = (pin / 8) % 2 == 0;
    match signal {
        Signal::Miso => spi0 && pin % 4 == 0,
        Signal::Sck => spi0 && pin % 4 == 2,
        Signal::Mosi => spi0 && pin % 4 == 3,
        Signal::Sda => pin % 4 == 0,
        Signal::Scl => pin % 4 == 1,
    }
}

/// Why a bus pin is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinFault {
    /// At or above the board's GPIO count.
    OutOfRange,
    /// A reserved pin.
    Reserved,
    /// The chip cannot route the signal to the pin (`PinMux::routes`).
    NotRoutable,
    /// A bus pin that does not move (`Limits::fixed_bus_pins`).
    Fixed,
    /// Another bus signal is on the same pin.
    Shared(Signal),
}

/// Why a set of bus pins is refused (`Limits::with_buses`). The CLI turns it
/// into a message per pin; the firmware only logs `RolesError::BadBus`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BusError {
    /// The board's bus pins cannot be moved (`PinMux::Fixed`).
    Fixed,
    /// The board has no such bus to move.
    NoBus(Bus),
    /// `pin` cannot carry `signal`.
    Pin {
        signal: Signal,
        pin: u32,
        fault: PinFault,
    },
}

impl From<BusError> for RolesError {
    fn from(_: BusError) -> Self {
        RolesError::BadBus
    }
}

/// The pins of `uart.port` index 1, the guest's UART (docs/abi-spec.md §8).
/// They come only from the config slot: no firmware has a default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UartPins {
    pub tx: u32,
    pub rx: u32,
}

impl UartPins {
    /// Whether `pin` is one of the two.
    #[must_use]
    pub fn owns(&self, pin: u32) -> bool {
        self.tx == pin || self.rx == pin
    }

    /// TX and RX with their signal.
    #[must_use]
    pub const fn signals(&self) -> [(UartSignal, u32); 2] {
        [(UartSignal::Tx, self.tx), (UartSignal::Rx, self.rx)]
    }

    /// Writes what follows `@uart1=` (`tx=17 rx=18`), which is also how the
    /// boot banner and the CLI show the pins.
    pub fn encode(&self, out: &mut Buf<'_>) {
        out.str("tx=");
        out.u32(self.tx);
        out.str(" rx=");
        out.u32(self.rx);
    }
}

/// A signal of the guest's UART.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UartSignal {
    Tx,
    Rx,
}

impl UartSignal {
    /// The key that names it in the UART line and in `wasmicon.toml`.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            UartSignal::Tx => "tx",
            UartSignal::Rx => "rx",
        }
    }
}

/// Why a UART pin is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UartFault {
    /// At or above the board's GPIO count.
    OutOfRange,
    /// A reserved pin.
    Reserved,
    /// The chip cannot route the signal to the pin (`PinMux::routes_uart`).
    NotRoutable,
    /// A bus pin in effect, or one that does not move
    /// (`Limits::is_bus_pin`).
    BusPin,
    /// TX and RX are the same pin.
    Shared,
}

/// Why the UART pins are refused (`Limits::with_uart`). The CLI turns it
/// into a message per pin; the firmware only logs `RolesError::BadUart`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UartError {
    /// The board gives the guest no UART pins (`PinMux::Fixed`: the host
    /// mock has no pins, the RP2040 has no guest UART).
    Fixed,
    /// `pin` cannot carry `signal`.
    Pin {
        signal: UartSignal,
        pin: u32,
        fault: UartFault,
    },
}

impl From<UartError> for RolesError {
    fn from(_: UartError) -> Self {
        RolesError::BadUart
    }
}

/// Whether `pins` holds `pin`. `slice::contains` is not `const`.
const fn holds(pins: &[u32], pin: u32) -> bool {
    let mut i = 0;
    while i < pins.len() {
        if pins[i] == pin {
            return true;
        }
        i += 1;
    }
    false
}

/// Constraints on which GPIOs may be assigned on the board.
#[derive(Clone, Copy)]
pub struct Limits<'a> {
    /// Number of GPIOs.
    pub gpio_count: u32,
    /// Reserved pins.
    pub reserved: &'a [u32],
    /// The bus pins in effect: the board's defaults (`Limits::of`), or the
    /// config slot's overrides on top of them (`Limits::with_buses`).
    pub buses: Buses,
    /// Bus pins that cannot be moved (the MOSI of `spi.bus` index 1 on the
    /// boards with an RGB LED).
    pub fixed_bus_pins: &'a [u32],
    /// Where the buses may be moved to.
    pub mux: PinMux,
    /// The pins of the guest's UART, when the config slot names them
    /// (`Limits::with_uart`). No role, display or touch pin may take them.
    pub uart: Option<UartPins>,
}

impl Limits<'static> {
    /// Builds the limits from a profile, with the default bus pins.
    #[must_use]
    pub const fn of(p: &'static Profile) -> Self {
        Limits {
            gpio_count: p.gpio_count,
            reserved: p.reserved,
            buses: p.buses,
            fixed_bus_pins: p.fixed_bus_pins,
            mux: p.pin_mux,
            uart: None,
        }
    }
}

impl Limits<'_> {
    /// Whether the port uses `pin` for SPI / I2C. Assigning it to a role or
    /// a backend breaks the bus silently (docs/app-workflow.md §3.9).
    #[must_use]
    pub fn is_bus_pin(&self, pin: u32) -> bool {
        self.buses.owns(pin) || self.fixed_bus_pins.contains(&pin)
    }

    /// Whether the guest's UART uses `pin`.
    #[must_use]
    pub fn is_uart_pin(&self, pin: u32) -> bool {
        self.uart.is_some_and(|u| u.owns(pin))
    }

    /// The limits with the UART pins `uart` in effect, checked against the
    /// board and the bus pins in effect: in range (and below 256), not
    /// reserved, on a pin the chip routes the signal to, not a bus pin (the
    /// moved ones, the defaults a table keeps, the MOSI of `spi.bus` index 1)
    /// and not the same pin twice. So call it after `with_buses`. `None`
    /// returns the limits as they are.
    ///
    /// # Errors
    /// `UartError::Fixed` on a board that gives the guest no UART pins, and
    /// `UartError::Pin` for the first pin that fails.
    pub fn with_uart(&self, uart: Option<&UartPins>) -> Result<Self, UartError> {
        let mut out = *self;
        out.uart = None;
        let Some(u) = uart else {
            return Ok(out);
        };
        if self.mux == PinMux::Fixed {
            return Err(UartError::Fixed);
        }
        for (signal, pin) in u.signals() {
            let fault = if pin >= self.gpio_count || pin > u32::from(u8::MAX) {
                Some(UartFault::OutOfRange)
            } else if self.reserved.contains(&pin) {
                Some(UartFault::Reserved)
            } else if !self.mux.routes_uart(signal, pin) {
                Some(UartFault::NotRoutable)
            } else if self.is_bus_pin(pin) {
                Some(UartFault::BusPin)
            } else if signal == UartSignal::Rx && pin == u.tx {
                Some(UartFault::Shared)
            } else {
                None
            };
            if let Some(fault) = fault {
                return Err(UartError::Pin { signal, pin, fault });
            }
        }
        out.uart = Some(*u);
        Ok(out)
    }

    /// Checks every pin of `buses` against the board: in range (and below
    /// 256, so a port can hand it to a HAL that takes `u8`), not reserved,
    /// not a fixed bus pin, on a pin the chip routes the signal to, and not
    /// shared by two signals. The routing is not checked with
    /// `PinMux::Fixed`, whose defaults are not moved and never opened
    /// through `BusPins` by a port that cannot move them.
    ///
    /// `const` so that a port can assert its defaults at compile time.
    ///
    /// # Errors
    /// `BusError::Pin` for the first pin that fails.
    pub const fn check_buses(&self, buses: &Buses) -> Result<(), BusError> {
        let s = buses.signals();
        let mut i = 0;
        while i < s.len() {
            let (signal, pin) = s[i];
            i += 1;
            let Some(pin) = pin else { continue };
            let fault = if pin >= self.gpio_count || pin > u8::MAX as u32 {
                Some(PinFault::OutOfRange)
            } else if holds(self.reserved, pin) {
                Some(PinFault::Reserved)
            } else if holds(self.fixed_bus_pins, pin) {
                Some(PinFault::Fixed)
            } else if !matches!(self.mux, PinMux::Fixed) && !self.mux.routes(signal, pin) {
                Some(PinFault::NotRoutable)
            } else {
                let mut j = 0;
                let mut shared = None;
                while j + 1 < i {
                    if let (other, Some(p)) = s[j] {
                        if p == pin {
                            shared = Some(PinFault::Shared(other));
                            break;
                        }
                    }
                    j += 1;
                }
                shared
            };
            if let Some(fault) = fault {
                return Err(BusError::Pin { signal, pin, fault });
            }
        }
        Ok(())
    }

    /// The limits with the bus pins `over` moves in place of the defaults.
    /// The defaults a table keeps are checked too, against the moved ones.
    ///
    /// # Errors
    /// `BusError::Fixed` when `over` moves a bus on a board whose buses
    /// cannot move, `BusError::NoBus` when the board has no such bus, and
    /// whatever `check_buses` refuses.
    pub fn with_buses(&self, over: &Buses) -> Result<Self, BusError> {
        if !over.is_none() && self.mux == PinMux::Fixed {
            return Err(BusError::Fixed);
        }
        if over.spi0.is_some() && self.buses.spi0.is_none() {
            return Err(BusError::NoBus(Bus::Spi0));
        }
        if over.i2c0.is_some() && self.buses.i2c0.is_none() {
            return Err(BusError::NoBus(Bus::I2c0));
        }
        let mut out = *self;
        out.buses = self.buses.overlaid(over);
        out.check_buses(&out.buses)?;
        Ok(out)
    }

    /// The bus pins a port opens its buses on for this wiring. A port
    /// steals the pins this returns, so it never returns an unchecked one
    /// (`BusPins`).
    ///
    /// # Errors
    /// Whatever `with_buses` refuses. `parse_body` ran the same check, so a
    /// wiring it returned for these limits passes.
    pub fn bus_pins(&self, w: &Wiring) -> Result<BusPins, BusError> {
        self.with_buses(&w.buses).map(|l| BusPins(l.buses))
    }

    /// The default bus pins, checked. No bus at all if they fail, which a
    /// port rules out at compile time with `check_buses`.
    #[must_use]
    pub fn default_bus_pins(&self) -> BusPins {
        self.bus_pins(&Wiring::EMPTY)
            .unwrap_or(BusPins(Buses::NONE))
    }

    /// The wiring and the bus pins a port runs with: `result` and the bus
    /// pins it was checked against, or the error, no roles, no UART pins and
    /// the default bus pins. Both come from one check, so the roles never sit
    /// on a bus pin the port opens, and the UART pins (`Wiring::uart1`) of a
    /// wiring this returns passed `with_uart` against the same bus pins.
    pub fn settle(
        &self,
        result: Result<Wiring, RolesError>,
    ) -> (Result<Wiring, RolesError>, Wiring, BusPins) {
        let checked = result.and_then(|w| {
            // One `with_buses` for both: the UART pins are checked against
            // the very bus pins the port opens (what `bus_pins` returns).
            let buses = self.with_buses(&w.buses)?;
            buses.with_uart(w.uart1.as_ref())?;
            Ok((w, BusPins(buses.buses)))
        });
        match checked {
            Ok((w, pins)) => (Ok(w), w, pins),
            Err(e) => (Err(e), Wiring::EMPTY, self.default_bus_pins()),
        }
    }
}

/// Bus pins a port may hand to its peripherals: ones `Limits::check_buses`
/// accepted (in range and below 256, not reserved, routable, distinct).
/// The field is private, so only `Limits::bus_pins` builds one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BusPins(Buses);

impl BusPins {
    /// The pins of `spi.bus` index 0, if the board has that bus.
    #[must_use]
    pub fn spi0(&self) -> Option<SpiPins> {
        self.0.spi0
    }

    /// The pins of `i2c.bus` index 0, if the board has that bus.
    #[must_use]
    pub fn i2c0(&self) -> Option<I2cPins> {
        self.0.i2c0
    }

    /// SCK / MOSI / MISO of `spi.bus` index 0 as the `u8` a HAL takes.
    #[must_use]
    pub fn spi0_u8(&self) -> Option<[u8; 3]> {
        self.0.spi0.map(|p| [p.sck, p.mosi, p.miso].map(gpio_u8))
    }

    /// SDA / SCL of `i2c.bus` index 0 as the `u8` a HAL takes.
    #[must_use]
    pub fn i2c0_u8(&self) -> Option<[u8; 2]> {
        self.0.i2c0.map(|p| [p.sda, p.scl].map(gpio_u8))
    }
}

/// A checked bus pin as `u8`. `check_buses` refuses pins above 255, so the
/// cast keeps every value a `BusPins` holds.
#[allow(clippy::cast_possible_truncation)]
const fn gpio_u8(pin: u32) -> u8 {
    pin as u8
}

/// Whether `name` is a valid role name: 1..=16 characters of `a-z` / `0-9` /
/// `-`, starting with a lowercase letter.
///
/// The alphabet is restricted so that names cannot collide with the body's
/// `=` and newline or with `role:<name>` in traces.
#[must_use]
pub fn valid_name(name: &[u8]) -> bool {
    if name.is_empty() || name.len() > MAX_NAME || !name[0].is_ascii_lowercase() {
        return false;
    }
    name.iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

/// Role name -> GPIO number table. Fixed size, no `alloc`.
#[derive(Clone, Copy)]
pub struct RoleMap {
    names: [[u8; MAX_NAME]; MAX_ROLES],
    lens: [u8; MAX_ROLES],
    pins: [u32; MAX_ROLES],
    n: usize,
}

impl RoleMap {
    /// A table with no roles. The firmware runs with this when the config slot
    /// is empty or corrupt.
    pub const EMPTY: RoleMap = RoleMap {
        names: [[0; MAX_NAME]; MAX_ROLES],
        lens: [0; MAX_ROLES],
        pins: [0; MAX_ROLES],
        n: 0,
    };

    /// Number of roles.
    #[must_use]
    pub fn len(&self) -> usize {
        self.n
    }

    /// Whether the table is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    /// Name of the `i`-th role.
    #[must_use]
    pub fn name(&self, i: usize) -> &[u8] {
        &self.names[i][..self.lens[i] as usize]
    }

    /// GPIO number of the `i`-th role.
    #[must_use]
    pub fn pin(&self, i: usize) -> u32 {
        self.pins[i]
    }

    /// Looks up a role name. Returns its position in the table when found.
    #[must_use]
    pub fn find(&self, name: &[u8]) -> Option<usize> {
        (0..self.n).find(|&i| self.name(i) == name)
    }

    /// Looks up the GPIO number of a role name.
    #[must_use]
    pub fn get(&self, name: &[u8]) -> Option<u32> {
        self.find(name).map(|i| self.pins[i])
    }

    /// Adds one entry. The board constraints are checked here too.
    ///
    /// # Errors
    /// Invalid name, duplicate, over the limit, or a number the board cannot assign.
    pub fn insert(&mut self, name: &[u8], pin: u32, limits: &Limits<'_>) -> Result<(), RolesError> {
        if !valid_name(name) {
            return Err(RolesError::BadName);
        }
        if self.find(name).is_some() {
            return Err(RolesError::DuplicateName);
        }
        if pin >= limits.gpio_count {
            return Err(RolesError::OutOfRange);
        }
        if limits.reserved.contains(&pin) {
            return Err(RolesError::Reserved);
        }
        if limits.is_bus_pin(pin) {
            return Err(RolesError::BusPin);
        }
        if limits.is_uart_pin(pin) {
            return Err(RolesError::UartPin);
        }
        if self.pins[..self.n].contains(&pin) {
            return Err(RolesError::DuplicatePin);
        }
        if self.n == MAX_ROLES {
            return Err(RolesError::TooMany);
        }
        self.names[self.n][..name.len()].copy_from_slice(name);
        self.lens[self.n] = name.len() as u8;
        self.pins[self.n] = pin;
        self.n += 1;
        Ok(())
    }
}

/// The display backend a board uses and its wiring (docs/device-layer.md §5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayConfig {
    /// An ILI9341 on SPI bus `spi`, driven by the host
    /// (`@display=ili9341 spi=0 cs=10 dc=14 rst=15 rotation=90`). `rotation`
    /// is 0, 90, 180 or 270; 90 is the 320x240 landscape of the apps.
    Ili9341 {
        spi: u32,
        cs: u32,
        dc: u32,
        rst: u32,
        rotation: u32,
        scale: u32,
    },
    /// An ST7789 on SPI bus `spi`, driven by the host
    /// (`@display=st7789 spi=0 cs=45 dc=42 bl=1 rotation=90`). `rst` and `bl`
    /// are optional: without `rst` SWRESET alone resets the panel, and `bl`
    /// is driven high once the panel is on. Same panel size and rotations as
    /// the ILI9341.
    St7789 {
        spi: u32,
        cs: u32,
        dc: u32,
        rst: Option<u32>,
        bl: Option<u32>,
        rotation: u32,
        scale: u32,
    },
    /// The M5Stack Tab5's own MIPI-DSI panel (`@display=tab5`).
    Tab5 { scale: u32 },
}

/// Largest `scale` of a display entry (docs/TODO.md §6-10).
pub const MAX_SCALE: u32 = 4;

/// The Tab5 panel's size in pixels, portrait, as its backend drives it
/// (`ports/esp32p4/src/tab5.rs` asserts that its panel matches).
pub const TAB5_SIZE: (u32, u32) = (720, 1280);

impl DisplayConfig {
    /// Every driver name `driver` returns.
    pub const DRIVERS: [&'static str; 3] = ["ili9341", "st7789", "tab5"];

    /// The Tab5 entry at 1x.
    pub const TAB5: DisplayConfig = DisplayConfig::Tab5 { scale: 1 };

    /// How many panel pixels one guest pixel covers in each direction
    /// (`scale=`, docs/TODO.md §6-10). The guest sees the panel's size
    /// divided by it; 1 when the entry does not say.
    #[must_use]
    pub fn scale(&self) -> u32 {
        match *self {
            DisplayConfig::Ili9341 { scale, .. }
            | DisplayConfig::St7789 { scale, .. }
            | DisplayConfig::Tab5 { scale } => scale,
        }
    }

    /// The panel's size in its own pixels, after the rotation.
    #[must_use]
    pub fn panel_size(&self) -> (u32, u32) {
        match *self {
            DisplayConfig::Ili9341 { rotation, .. } | DisplayConfig::St7789 { rotation, .. } => {
                crate::ili9341::size_at(rotation)
            }
            DisplayConfig::Tab5 { .. } => TAB5_SIZE,
        }
    }

    /// Whether this build carries the entry's backend (`crate::backends`).
    /// Matched on the variant, so a build with every backend folds it to
    /// `true`.
    #[must_use]
    pub const fn built(&self) -> bool {
        match *self {
            DisplayConfig::Ili9341 { .. } => cfg!(feature = "backend-ili9341"),
            DisplayConfig::St7789 { .. } => cfg!(feature = "backend-st7789"),
            DisplayConfig::Tab5 { .. } => cfg!(feature = "backend-tab5"),
        }
    }

    /// The driver's name, as `@display=` and `[board.<name>.display]` spell it.
    #[must_use]
    pub fn driver(&self) -> &'static str {
        match *self {
            DisplayConfig::Ili9341 { .. } => "ili9341",
            DisplayConfig::St7789 { .. } => "st7789",
            DisplayConfig::Tab5 { .. } => "tab5",
        }
    }

    /// GPIOs the backend drives. The guest may not open them and no role may
    /// name them (docs/TODO.md §6-6 for the Tab5).
    #[must_use]
    pub fn pins(&self) -> [Option<u32>; 4] {
        match *self {
            DisplayConfig::Ili9341 { cs, dc, rst, .. } => [Some(cs), Some(dc), Some(rst), None],
            DisplayConfig::St7789 {
                cs, dc, rst, bl, ..
            } => [Some(cs), Some(dc), rst, bl],
            // Backlight, and the internal I2C that powers the panel.
            DisplayConfig::Tab5 { .. } => [Some(22), Some(31), Some(32), None],
        }
    }

    /// Whether the backend drives GPIO `pin`.
    #[must_use]
    pub fn owns(&self, pin: u32) -> bool {
        self.pins().contains(&Some(pin))
    }

    /// The SPI bus the backend holds, if any.
    #[must_use]
    pub fn spi(&self) -> Option<u32> {
        match *self {
            DisplayConfig::Ili9341 { spi, .. } | DisplayConfig::St7789 { spi, .. } => Some(spi),
            DisplayConfig::Tab5 { .. } => None,
        }
    }

    /// Checks the entry against the board and against the roles.
    ///
    /// # Errors
    /// A pin out of range, reserved, a bus pin, used twice, or shared with a
    /// role; an SPI index or rotation out of range; a scale out of range or
    /// one that does not divide the panel's size.
    pub fn check(&self, limits: &Limits<'_>, roles: &RoleMap) -> Result<(), RolesError> {
        if let DisplayConfig::Ili9341 { spi, rotation, .. }
        | DisplayConfig::St7789 { spi, rotation, .. } = *self
            && (spi as usize >= crate::MAX_SPI || !matches!(rotation, 0 | 90 | 180 | 270))
        {
            return Err(RolesError::BadDisplay);
        }
        if !self.scale_fits() {
            return Err(RolesError::BadDisplay);
        }
        let pins = self.pins();
        for (i, pin) in pins.iter().enumerate() {
            let Some(pin) = *pin else { continue };
            if pin >= limits.gpio_count {
                return Err(RolesError::OutOfRange);
            }
            if limits.reserved.contains(&pin) {
                return Err(RolesError::Reserved);
            }
            if limits.is_bus_pin(pin) {
                return Err(RolesError::BusPin);
            }
            if limits.is_uart_pin(pin) {
                return Err(RolesError::UartPin);
            }
            if pins[..i].contains(&Some(pin)) || (0..roles.len()).any(|r| roles.pin(r) == pin) {
                return Err(RolesError::DuplicatePin);
            }
        }
        Ok(())
    }

    /// Whether `scale` is 1 to `MAX_SCALE` and divides both sides of the
    /// panel, so that every panel pixel belongs to one guest pixel.
    #[must_use]
    pub fn scale_fits(&self) -> bool {
        let (w, h) = self.panel_size();
        let n = self.scale();
        (1..=MAX_SCALE).contains(&n) && w % n == 0 && h % n == 0
    }

    /// Parses what follows `@display=` in a table of format `version`. A
    /// `scale=` key needs version 4, whatever its value, and an `st7789`
    /// line version 5: a firmware from before either rejects it, so a lower
    /// version must not carry it.
    fn parse(text: &[u8], version: u16) -> Result<DisplayConfig, RolesError> {
        if version < 4 && text.split(|b| *b == b' ').any(|w| w.starts_with(b"scale=")) {
            return Err(RolesError::BadDisplay);
        }
        let mut words = text.split(|b| *b == b' ').filter(|w| !w.is_empty());
        match words.next() {
            Some(b"tab5") => {
                // scale, at most once and optional.
                let mut v: [Option<u32>; 1] = [None];
                parse_keys(words, &[b"scale"], &mut v, RolesError::BadDisplay)?;
                Ok(DisplayConfig::Tab5 {
                    scale: v[0].unwrap_or(1),
                })
            }
            Some(b"ili9341") => {
                // spi, cs, dc, rst, rotation, each exactly once; scale optional.
                const KEYS: [&[u8]; 6] = [b"spi", b"cs", b"dc", b"rst", b"rotation", b"scale"];
                let mut v: [Option<u32>; 6] = [None; 6];
                parse_keys(words, &KEYS, &mut v, RolesError::BadDisplay)?;
                let [
                    Some(spi),
                    Some(cs),
                    Some(dc),
                    Some(rst),
                    Some(rotation),
                    scale,
                ] = v
                else {
                    return Err(RolesError::BadDisplay);
                };
                Ok(DisplayConfig::Ili9341 {
                    spi,
                    cs,
                    dc,
                    rst,
                    rotation,
                    scale: scale.unwrap_or(1),
                })
            }
            Some(b"st7789") if version >= 5 => {
                // spi, cs, dc, rotation, each exactly once; rst, bl and
                // scale optional.
                const KEYS: [&[u8]; 7] =
                    [b"spi", b"cs", b"dc", b"rst", b"bl", b"rotation", b"scale"];
                let mut v: [Option<u32>; 7] = [None; 7];
                parse_keys(words, &KEYS, &mut v, RolesError::BadDisplay)?;
                let [
                    Some(spi),
                    Some(cs),
                    Some(dc),
                    rst,
                    bl,
                    Some(rotation),
                    scale,
                ] = v
                else {
                    return Err(RolesError::BadDisplay);
                };
                Ok(DisplayConfig::St7789 {
                    spi,
                    cs,
                    dc,
                    rst,
                    bl,
                    rotation,
                    scale: scale.unwrap_or(1),
                })
            }
            _ => Err(RolesError::BadDisplay),
        }
    }

    /// Writes what follows `@display=`.
    fn encode(&self, out: &mut Buf<'_>) {
        match *self {
            DisplayConfig::Tab5 { .. } => out.str("tab5"),
            DisplayConfig::Ili9341 {
                spi,
                cs,
                dc,
                rst,
                rotation,
                ..
            } => {
                out.str("ili9341");
                for (k, v) in [
                    (" spi=", spi),
                    (" cs=", cs),
                    (" dc=", dc),
                    (" rst=", rst),
                    (" rotation=", rotation),
                ] {
                    out.str(k);
                    out.u32(v);
                }
            }
            DisplayConfig::St7789 {
                spi,
                cs,
                dc,
                rst,
                bl,
                rotation,
                ..
            } => {
                out.str("st7789");
                for (k, v) in [
                    (" spi=", Some(spi)),
                    (" cs=", Some(cs)),
                    (" dc=", Some(dc)),
                    (" rst=", rst),
                    (" bl=", bl),
                    (" rotation=", Some(rotation)),
                ] {
                    if let Some(v) = v {
                        out.str(k);
                        out.u32(v);
                    }
                }
            }
        }
        // Written only when it is not 1: a firmware that predates `scale`
        // rejects the key, so an entry at 1x stays readable by it.
        if self.scale() != 1 {
            out.str(" scale=");
            out.u32(self.scale());
        }
    }
}

/// Reads `key=value` words into `v`, in the order of `keys`; each key at
/// most once. Every malformed word, a value that is not a number included,
/// is `err`: the error of the line the words are on, so the boot line names
/// that line rather than a role.
fn parse_keys<'a>(
    words: impl Iterator<Item = &'a [u8]>,
    keys: &[&[u8]],
    v: &mut [Option<u32>],
    err: RolesError,
) -> Result<(), RolesError> {
    for w in words {
        let eq = w.iter().position(|b| *b == b'=').ok_or(err)?;
        let k = keys.iter().position(|k| *k == &w[..eq]).ok_or(err)?;
        if v[k].is_some() {
            return Err(err);
        }
        v[k] = Some(parse_u32(&w[eq + 1..]).map_err(|_| err)?);
    }
    Ok(())
}

/// The touch backend over the display and its wiring
/// (docs/device-layer.md §11.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchConfig {
    /// The controller of the M5Stack Tab5's own panel, on the internal I2C
    /// that `@display=tab5` brings up (`@touch=tab5`).
    Tab5,
    /// An XPT2046 on the bus of the ILI9341 entry, with its own chip select
    /// (`@touch=xpt2046 cs=16 irq=17 x-min=200 x-max=3900 y-min=200
    /// y-max=3900`). `irq` is optional. The calibration is the raw 12-bit
    /// reading at each edge of the panel at rotation 0; a minimum above its
    /// maximum flips that axis.
    Xpt2046 {
        cs: u32,
        irq: Option<u32>,
        x_min: u32,
        x_max: u32,
        y_min: u32,
        y_max: u32,
    },
}

/// Largest raw XPT2046 reading (12 bits).
pub const XPT2046_RAW_MAX: u32 = 4095;

impl TouchConfig {
    /// Every driver name `driver` returns.
    pub const DRIVERS: [&'static str; 2] = ["tab5", "xpt2046"];

    /// Whether this build carries the entry's backend (`crate::backends`):
    /// the XPT2046 comes with the ILI9341, whose bus it shares.
    #[must_use]
    pub const fn built(&self) -> bool {
        match *self {
            TouchConfig::Tab5 => cfg!(feature = "backend-tab5"),
            TouchConfig::Xpt2046 { .. } => cfg!(feature = "backend-ili9341"),
        }
    }

    /// The driver's name, as `@touch=` and `[board.<name>.touch]` spell it.
    #[must_use]
    pub fn driver(&self) -> &'static str {
        match *self {
            TouchConfig::Tab5 => "tab5",
            TouchConfig::Xpt2046 { .. } => "xpt2046",
        }
    }

    /// The display driver the panel lies over (`check`).
    #[must_use]
    pub const fn display_driver(&self) -> &'static str {
        match self {
            TouchConfig::Tab5 => "tab5",
            // It shares the ILI9341's bus.
            TouchConfig::Xpt2046 { .. } => "ili9341",
        }
    }

    /// GPIOs the backend drives or reads. The guest may not open them and
    /// no role may name them.
    #[must_use]
    pub fn pins(&self) -> [Option<u32>; 2] {
        match *self {
            // The GT911's INT, pulsed to wake it (`ports/esp32p4/src/tab5.rs`).
            TouchConfig::Tab5 => [Some(23), None],
            TouchConfig::Xpt2046 { cs, irq, .. } => [Some(cs), irq],
        }
    }

    /// Whether the backend owns GPIO `pin`.
    #[must_use]
    pub fn owns(&self, pin: u32) -> bool {
        self.pins().contains(&Some(pin))
    }

    /// Checks the entry against the display entry, the board and the roles:
    /// the touch panel lies over a display (`tab5` over `tab5`, `xpt2046`
    /// over `ili9341`, whose bus it shares), its pins get the checks of the
    /// display pins (`DisplayConfig::check`), also against the display pins,
    /// and an XPT2046's calibration is 12-bit with distinct ends.
    ///
    /// # Errors
    /// `BadTouch` without a matching display or with a bad calibration; a
    /// pin out of range, reserved, a bus pin, or shared with a role, the
    /// display or the other touch pin.
    pub fn check(
        &self,
        display: Option<&DisplayConfig>,
        limits: &Limits<'_>,
        roles: &RoleMap,
    ) -> Result<(), RolesError> {
        let display = match (*self, display) {
            (TouchConfig::Tab5, Some(d @ DisplayConfig::Tab5 { .. }))
            | (TouchConfig::Xpt2046 { .. }, Some(d @ DisplayConfig::Ili9341 { .. })) => d,
            _ => return Err(RolesError::BadTouch),
        };
        if let TouchConfig::Xpt2046 {
            x_min,
            x_max,
            y_min,
            y_max,
            ..
        } = *self
        {
            let bad = |a: u32, b: u32| a == b || a.max(b) > XPT2046_RAW_MAX;
            if bad(x_min, x_max) || bad(y_min, y_max) {
                return Err(RolesError::BadTouch);
            }
        }
        let pins = self.pins();
        for (i, pin) in pins.iter().enumerate() {
            let Some(pin) = *pin else { continue };
            if pin >= limits.gpio_count {
                return Err(RolesError::OutOfRange);
            }
            if limits.reserved.contains(&pin) {
                return Err(RolesError::Reserved);
            }
            if limits.is_bus_pin(pin) {
                return Err(RolesError::BusPin);
            }
            if limits.is_uart_pin(pin) {
                return Err(RolesError::UartPin);
            }
            if pins[..i].contains(&Some(pin))
                || display.owns(pin)
                || (0..roles.len()).any(|r| roles.pin(r) == pin)
            {
                return Err(RolesError::DuplicatePin);
            }
        }
        Ok(())
    }

    /// Parses what follows `@touch=`.
    fn parse(text: &[u8]) -> Result<TouchConfig, RolesError> {
        let mut words = text.split(|b| *b == b' ').filter(|w| !w.is_empty());
        match words.next() {
            Some(b"tab5") => match words.next() {
                None => Ok(TouchConfig::Tab5),
                Some(_) => Err(RolesError::BadTouch),
            },
            Some(b"xpt2046") => {
                // cs and the calibration exactly once; irq at most once.
                const KEYS: [&[u8]; 6] = [b"cs", b"irq", b"x-min", b"x-max", b"y-min", b"y-max"];
                let mut v: [Option<u32>; 6] = [None; 6];
                parse_keys(words, &KEYS, &mut v, RolesError::BadTouch)?;
                let [
                    Some(cs),
                    irq,
                    Some(x_min),
                    Some(x_max),
                    Some(y_min),
                    Some(y_max),
                ] = v
                else {
                    return Err(RolesError::BadTouch);
                };
                Ok(TouchConfig::Xpt2046 {
                    cs,
                    irq,
                    x_min,
                    x_max,
                    y_min,
                    y_max,
                })
            }
            _ => Err(RolesError::BadTouch),
        }
    }

    /// Writes what follows `@touch=`.
    fn encode(&self, out: &mut Buf<'_>) {
        out.str(self.driver());
        if let TouchConfig::Xpt2046 {
            cs,
            irq,
            x_min,
            x_max,
            y_min,
            y_max,
        } = *self
        {
            out.str(" cs=");
            out.u32(cs);
            if let Some(irq) = irq {
                out.str(" irq=");
                out.u32(irq);
            }
            for (k, v) in [
                (" x-min=", x_min),
                (" x-max=", x_max),
                (" y-min=", y_min),
                (" y-max=", y_max),
            ] {
                out.str(k);
                out.u32(v);
            }
        }
    }
}

/// What the config slot holds: the role table, the display and touch
/// entries, the bus pins it moves and the pins of the guest's UART.
#[derive(Clone, Copy)]
pub struct Wiring {
    pub roles: RoleMap,
    pub display: Option<DisplayConfig>,
    pub touch: Option<TouchConfig>,
    /// Bus pins in place of the board's defaults; `None` keeps a default.
    /// `Limits::bus_pins` turns them into the pins a port opens.
    pub buses: Buses,
    /// TX / RX of `uart.port` index 1. `None` leaves the guest without a
    /// UART: `open(1, ...)` is `unsupported` (docs/abi-spec.md §8).
    pub uart1: Option<UartPins>,
}

impl Wiring {
    /// No roles, no display, no touch, default bus pins, no UART pins. The
    /// firmware runs with this when the config slot is empty or corrupt.
    pub const EMPTY: Wiring = Wiring {
        roles: RoleMap::EMPTY,
        display: None,
        touch: None,
        buses: Buses::NONE,
        uart1: None,
    };

    /// The format version the writer uses: 7 with a UART line, 6 with a bus
    /// line, 5 with an ST7789 entry, 4 with a display scale other than 1, 3
    /// with a touch entry, 2 with only a display entry, 1 otherwise.
    #[must_use]
    pub fn version(&self) -> u16 {
        if self.uart1.is_some() {
            7
        } else if !self.buses.is_none() {
            6
        } else if matches!(self.display, Some(DisplayConfig::St7789 { .. })) {
            5
        } else if self.display.is_some_and(|d| d.scale() != 1) {
            4
        } else if self.touch.is_some() {
            3
        } else if self.display.is_some() {
            2
        } else {
            1
        }
    }
}

/// Parses the body (lines of `name=gpio`, from version 2 one `@display=`
/// line, from version 3 one `@touch=` line, from version 4 a `scale=` on the
/// display line, from version 5 an `st7789` display line, from version 6
/// one `@spi0=` and one `@i2c0=` line, from version 7 one `@uart1=` line).
///
/// The bus and UART lines are read first, wherever they stand, so that the
/// roles and the backends are checked against the pins in effect: a role may
/// take a default bus pin the table moved away, and may not take a pin it
/// moved a bus to or one of the UART's.
///
/// # Errors
/// A malformed line, or whatever `insert` / `DisplayConfig::check` /
/// `Limits::with_buses` reject. One bad entry discards the whole table (the
/// caller runs with `Wiring::EMPTY`).
pub fn parse_body(body: &[u8], version: u16, limits: &Limits<'_>) -> Result<Wiring, RolesError> {
    let mut w = Wiring::EMPTY;
    for line in body.split(|b| *b == b'\n') {
        if let Some(rest) = line.strip_prefix(SPI0_KEY) {
            if version < 6 || w.buses.spi0.is_some() {
                return Err(RolesError::BadBus);
            }
            w.buses.spi0 = Some(parse_spi(rest)?);
        } else if let Some(rest) = line.strip_prefix(I2C0_KEY) {
            if version < 6 || w.buses.i2c0.is_some() {
                return Err(RolesError::BadBus);
            }
            w.buses.i2c0 = Some(parse_i2c(rest)?);
        } else if let Some(rest) = line.strip_prefix(UART1_KEY) {
            if version < 7 || w.uart1.is_some() {
                return Err(RolesError::BadUart);
            }
            w.uart1 = Some(parse_uart(rest)?);
        }
    }
    let limits = &limits.with_buses(&w.buses)?.with_uart(w.uart1.as_ref())?;
    for line in body.split(|b| *b == b'\n') {
        if line.is_empty()
            || line.starts_with(SPI0_KEY)
            || line.starts_with(I2C0_KEY)
            || line.starts_with(UART1_KEY)
        {
            continue;
        }
        if let Some(rest) = line.strip_prefix(DISPLAY_KEY) {
            if version < 2 || w.display.is_some() {
                return Err(RolesError::BadDisplay);
            }
            w.display = Some(DisplayConfig::parse(rest, version)?);
            continue;
        }
        if let Some(rest) = line.strip_prefix(TOUCH_KEY) {
            if version < 3 || w.touch.is_some() {
                return Err(RolesError::BadTouch);
            }
            w.touch = Some(TouchConfig::parse(rest)?);
            continue;
        }
        let Some(eq) = line.iter().position(|b| *b == b'=') else {
            return Err(RolesError::BadLine);
        };
        let (name, digits) = (&line[..eq], &line[eq + 1..]);
        w.roles.insert(name, parse_u32(digits)?, limits)?;
    }
    // Checked once every role is known, so the order of the lines does not matter.
    if let Some(d) = &w.display {
        d.check(limits, &w.roles)?;
    }
    if let Some(t) = &w.touch {
        t.check(w.display.as_ref(), limits, &w.roles)?;
    }
    Ok(w)
}

/// Reads the `key=value` words of a bus line, each key exactly once.
fn parse_bus<const N: usize>(text: &[u8], keys: &[&[u8]; N]) -> Result<[u32; N], RolesError> {
    let mut v: [Option<u32>; N] = [None; N];
    let words = text.split(|b| *b == b' ').filter(|w| !w.is_empty());
    parse_keys(words, keys, &mut v, RolesError::BadBus)?;
    let mut out = [0; N];
    for (o, v) in out.iter_mut().zip(v) {
        *o = v.ok_or(RolesError::BadBus)?;
    }
    Ok(out)
}

/// Parses what follows `@spi0=` (`sck=12 mosi=11 miso=13`).
fn parse_spi(text: &[u8]) -> Result<SpiPins, RolesError> {
    let [sck, mosi, miso] = parse_bus(text, &[b"sck", b"mosi", b"miso"])?;
    Ok(SpiPins { sck, mosi, miso })
}

/// Parses what follows `@i2c0=` (`sda=8 scl=9`).
fn parse_i2c(text: &[u8]) -> Result<I2cPins, RolesError> {
    let [sda, scl] = parse_bus(text, &[b"sda", b"scl"])?;
    Ok(I2cPins { sda, scl })
}

/// Parses what follows `@uart1=` (`tx=17 rx=18`), each key exactly once.
fn parse_uart(text: &[u8]) -> Result<UartPins, RolesError> {
    let [tx, rx] = parse_bus(text, &[b"tx", b"rx"]).map_err(|_| RolesError::BadUart)?;
    Ok(UartPins { tx, rx })
}

impl SpiPins {
    /// Writes what follows `@spi0=`.
    fn encode(&self, out: &mut Buf<'_>) {
        out.str("sck=");
        out.u32(self.sck);
        out.str(" mosi=");
        out.u32(self.mosi);
        out.str(" miso=");
        out.u32(self.miso);
    }
}

impl I2cPins {
    /// Writes what follows `@i2c0=`.
    fn encode(&self, out: &mut Buf<'_>) {
        out.str("sda=");
        out.u32(self.sda);
        out.str(" scl=");
        out.u32(self.scl);
    }
}

/// Non-negative decimal integer. Rejects empty input, non-decimal characters
/// and u32 overflow.
fn parse_u32(digits: &[u8]) -> Result<u32, RolesError> {
    if digits.is_empty() {
        return Err(RolesError::BadNumber);
    }
    let mut v: u32 = 0;
    for &d in digits {
        if !d.is_ascii_digit() {
            return Err(RolesError::BadNumber);
        }
        v = v
            .checked_mul(10)
            .and_then(|v| v.checked_add(u32::from(d - b'0')))
            .ok_or(RolesError::BadNumber)?;
    }
    Ok(v)
}

/// What the header says.
///
/// Config slot layout:
///
/// ```text
/// offset  size  contents
/// 0       4     magic "WMCR" (Wasmicon Roles)
/// 4       2     format version (u16 LE, 1 ..= `FORMAT_VERSION`)
/// 6       2     reserved (0)
/// 8       4     body length (u32 LE)
/// 12      4     CRC-32 of the body (u32 LE)
/// 16      n     body: one entry per line, `name=gpio\n` (decimal)
/// ```
#[derive(Clone, Copy)]
pub struct Header {
    /// Format version (1 ..= `FORMAT_VERSION`).
    pub version: u16,
    /// Body length (already checked to be at most `MAX_BODY`).
    pub len: usize,
    /// CRC-32 of the body.
    pub crc: u32,
}

/// Reads only the header (boards without XIP read this first, then just the body).
///
/// # Errors
/// Empty, wrong magic, wrong version, or a body longer than `MAX_BODY`.
pub fn parse_header(head: &[u8]) -> Result<Header, RolesError> {
    let Some(head) = head.get(..HEADER_LEN) else {
        return Err(RolesError::Empty);
    };
    let magic = &head[..4];
    if magic != MAGIC {
        if magic.iter().all(|b| *b == 0xff) || magic.iter().all(|b| *b == 0) {
            return Err(RolesError::Empty);
        }
        return Err(RolesError::BadMagic);
    }
    let version = u16::from_le_bytes([head[4], head[5]]);
    if !(1..=FORMAT_VERSION).contains(&version) {
        return Err(RolesError::UnsupportedVersion);
    }
    let len = u32::from_le_bytes([head[8], head[9], head[10], head[11]]) as usize;
    if len > MAX_BODY {
        return Err(RolesError::TooLong);
    }
    Ok(Header {
        version,
        len,
        crc: u32::from_le_bytes([head[12], head[13], head[14], head[15]]),
    })
}

/// Checks the body's CRC, then parses it.
///
/// # Errors
/// Wrong length or CRC, or whatever `parse_body` reports.
pub fn parse_checked(body: &[u8], h: &Header, limits: &Limits<'_>) -> Result<Wiring, RolesError> {
    if body.len() != h.len {
        return Err(RolesError::TooLong);
    }
    if crc32(body) != h.crc {
        return Err(RolesError::BadCrc);
    }
    parse_body(body, h.version, limits)
}

/// Parses a whole slot (header + body; the rest is ignored).
///
/// # Errors
/// Whatever `parse_header` / `parse_checked` report.
pub fn parse(bytes: &[u8], limits: &Limits<'_>) -> Result<Wiring, RolesError> {
    let h = parse_header(bytes)?;
    let Some(body) = bytes.get(HEADER_LEN..HEADER_LEN + h.len) else {
        return Err(RolesError::TooLong);
    };
    parse_checked(body, &h, limits)
}

/// The binding the writer puts right after the body: `BIND_MAGIC` and the
/// CRC-32 of the app the table was written with (for the writer).
///
/// It sits outside the body and outside the header's length, so it changes
/// no format version: a firmware that predates it reads the header and the
/// body and never looks further (`parse` ignores the rest; the ESP32 ports
/// read exactly the header's length), and keeps reading every app's table
/// (docs/TODO.md §6-5).
#[must_use]
pub fn binding_bytes(app_crc: u32) -> [u8; BIND_LEN] {
    let mut b = [0u8; BIND_LEN];
    b[..4].copy_from_slice(&BIND_MAGIC);
    b[4..].copy_from_slice(&app_crc.to_le_bytes());
    b
}

/// The app CRC in the bytes right after the body, if they hold a binding.
/// `None` for a table without one (written before bindings existed).
#[must_use]
pub fn binding(after_body: &[u8]) -> Option<u32> {
    let b = after_body.get(..BIND_LEN)?;
    (b[..4] == BIND_MAGIC).then(|| u32::from_le_bytes([b[4], b[5], b[6], b[7]]))
}

/// Holds a table to the app it was written for.
///
/// `deploy` writes the app and the config slot in separate steps on some
/// boards; if the second step fails, the slot holds the new app and the
/// previous app's table, and running the new app with that table would drive
/// the previous app's pins. A table bound to another app's CRC is refused as
/// `OtherApp`, so the app runs with no roles. A table without a binding, or
/// an app slot that cannot be read (the app does not run then anyway), passes
/// as before.
///
/// # Errors
/// `OtherApp`, or the error `result` already holds.
pub fn bind(
    result: Result<Wiring, RolesError>,
    binding: Option<u32>,
    app_crc: Option<u32>,
) -> Result<Wiring, RolesError> {
    match (result, binding, app_crc) {
        (Ok(_), Some(b), Some(a)) if b != a => Err(RolesError::OtherApp),
        (r, ..) => r,
    }
}

/// `parse`, then `bind` with the binding after the body.
///
/// # Errors
/// Whatever `parse` or `bind` report.
pub fn parse_bound(
    bytes: &[u8],
    limits: &Limits<'_>,
    app_crc: Option<u32>,
) -> Result<Wiring, RolesError> {
    let result = parse(bytes, limits);
    let after = parse_header(bytes)
        .ok()
        .and_then(|h| bytes.get(HEADER_LEN + h.len..))
        .unwrap_or(&[]);
    bind(result, binding(after), app_crc)
}

/// Encodes the wiring as a body and returns the length written (for the
/// writer). The bus lines, if any, come after the roles, then the UART line,
/// then the display line, and the touch line last.
///
/// `out` of `MAX_BODY` bytes or more is always enough.
#[must_use]
pub fn encode_body(w: &Wiring, out: &mut [u8]) -> usize {
    let n = encode_roles(&w.roles, out);
    let mut line = Buf::new(&mut out[n..]);
    if let Some(s) = &w.buses.spi0 {
        line.bytes(SPI0_KEY);
        s.encode(&mut line);
        line.byte(b'\n');
    }
    if let Some(i) = &w.buses.i2c0 {
        line.bytes(I2C0_KEY);
        i.encode(&mut line);
        line.byte(b'\n');
    }
    if let Some(u) = &w.uart1 {
        line.bytes(UART1_KEY);
        u.encode(&mut line);
        line.byte(b'\n');
    }
    if let Some(d) = &w.display {
        line.bytes(DISPLAY_KEY);
        d.encode(&mut line);
        line.byte(b'\n');
    }
    if let Some(t) = &w.touch {
        line.bytes(TOUCH_KEY);
        t.encode(&mut line);
        line.byte(b'\n');
    }
    n + line.as_bytes().len()
}

fn encode_roles(map: &RoleMap, out: &mut [u8]) -> usize {
    let mut n = 0;
    let mut put = |b: u8, out: &mut [u8]| {
        if n < out.len() {
            out[n] = b;
            n += 1;
        }
    };
    for i in 0..map.len() {
        for &b in map.name(i) {
            put(b, out);
        }
        put(b'=', out);
        let mut digits = [0u8; 10];
        let mut d = 0;
        let mut v = map.pin(i);
        loop {
            digits[d] = b'0' + (v % 10) as u8;
            d += 1;
            v /= 10;
            if v == 0 {
                break;
            }
        }
        while d > 0 {
            d -= 1;
            put(digits[d], out);
        }
        put(b'\n', out);
    }
    n
}

/// Builds the header (for the writer). `version` is `Wiring::version`.
#[must_use]
pub fn header(body: &[u8], version: u16) -> [u8; HEADER_LEN] {
    let mut h = [0u8; HEADER_LEN];
    h[..4].copy_from_slice(&MAGIC);
    h[4..6].copy_from_slice(&version.to_le_bytes());
    let len = u32::try_from(body.len()).unwrap_or(u32::MAX);
    h[8..12].copy_from_slice(&len.to_le_bytes());
    h[12..16].copy_from_slice(&crc32(body).to_le_bytes());
    h
}

/// Reads the config slot from memory-mapped (XIP) flash (RP2040 / RP2350)
/// and holds it to the app whose CRC is `app_crc` (`bind`; the CRC in the
/// app slot's header, `slot::header_crc_xip`).
///
/// # Errors
/// Overlap with the firmware, or whatever `parse_bound` reports.
///
/// # Safety
/// `slot.len` bytes starting at `xip_base + slot.offset` must be readable
/// memory-mapped flash that stays mapped for the rest of the program (the
/// contract of `crate::slot::xip_region`).
pub unsafe fn read_xip(
    xip_base: usize,
    slot: Slot,
    fw_end: usize,
    limits: &Limits<'_>,
    app_crc: Option<u32>,
) -> Result<Wiring, RolesError> {
    // SAFETY: this function's own contract guarantees that `slot.len` bytes
    // from `xip_base + slot.offset` are readable memory-mapped flash that stays
    // mapped for the rest of the program, which is exactly what `xip_region`
    // requires.
    let bytes = unsafe { crate::slot::xip_region(xip_base, slot, fw_end) }
        .map_err(|_| RolesError::Overlap)?;
    parse_bound(bytes, limits, app_crc)
}

/// Builds the one line printed to the serial port at boot.
///
/// `wasmicon: roles lcd-cs=17 lcd-dc=20` when the table was read (`roles none`
/// when empty), followed by ` spi0=sck=12 mosi=11 miso=13` and
/// ` i2c0=sda=8 scl=9` when the table moves a bus, ` uart1=tx=17 rx=18`
/// when it gives the guest's UART pins, ` display=ili9341 spi=0
/// ...` when there is a display entry and ` touch=tab5` when there is a
/// touch entry, each with `NOT_BUILT` when the build leaves its backend out;
/// `wasmicon: <reason>, no roles` otherwise. A banner line,
/// not a trace line (`>` / `<`), so `trace diff` does not compare it.
///
/// `out` of `DESCRIBE_LEN` bytes holds even `MAX_ROLES` entries and the
/// longest display and touch entries (a test locks this in).
pub fn describe(result: &Result<Wiring, RolesError>, out: &mut Buf<'_>) {
    out.str("wasmicon: ");
    match result {
        Ok(w) => {
            let map = &w.roles;
            if map.is_empty() {
                out.str("roles none");
            } else {
                out.str("roles");
            }
            for i in 0..map.len() {
                out.byte(b' ');
                out.bytes(map.name(i));
                out.byte(b'=');
                out.u32(map.pin(i));
            }
            if let Some(s) = &w.buses.spi0 {
                out.str(" spi0=");
                s.encode(out);
            }
            if let Some(i) = &w.buses.i2c0 {
                out.str(" i2c0=");
                i.encode(out);
            }
            if let Some(u) = &w.uart1 {
                out.str(" uart1=");
                u.encode(out);
            }
            if let Some(d) = &w.display {
                out.str(" display=");
                d.encode(out);
                not_built(out, d.built());
            }
            if let Some(t) = &w.touch {
                out.str(" touch=");
                t.encode(out);
                not_built(out, t.built());
            }
        }
        Err(e) => {
            out.str(e.reason());
            out.str(", no roles");
        }
    }
}

/// Appends `NOT_BUILT` unless `built`. Out of line: inlined into each
/// port's `main`, the two notes cost about 1 KiB of flash.
#[inline(never)]
fn not_built(out: &mut Buf<'_>, built: bool) {
    if !built {
        out.str(NOT_BUILT);
    }
}

/// Builds a map from a `(name, number)` table (used by the host mock).
///
/// # Errors
/// Whatever `RoleMap::insert` rejects.
pub fn from_table(table: &[(&str, u32)], limits: &Limits<'_>) -> Result<RoleMap, RolesError> {
    let mut map = RoleMap::EMPTY;
    for &(name, pin) in table {
        map.insert(name.as_bytes(), pin, limits)?;
    }
    Ok(map)
}
