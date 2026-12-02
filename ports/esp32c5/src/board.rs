//! Board implementation for the ESP32-C5 (Waveshare ESP32-C5-WIFI6-KIT).
//!
//! Built like `board.rs` of `ports/esp32s3` (GPIO through the registers, SPI
//! / I2C through the `esp-hal` drivers); the reasons, and what is aligned
//! with `ports/rp2350`, are in that file's module docs. The C5 differs only
//! in these points:
//!
//! - 29 GPIOs, 0..=28, in a single register bank (no `enable1` / `out1` /
//!   `in1` set for GPIO 32 and up as on the S3).
//! - The IO_MUX fields and defaults (`MCU_SEL` = 1 is the GPIO function,
//!   `FUN_DRV` = 2) and the "GPIO output" signal of the GPIO matrix (256) have
//!   the same values as on the S3 (`gpio.gpio_function` and
//!   `OutputSignal::GPIO` in `esp-metadata-generated` 0.5.1; reset value
//!   0x1800 in the esp32c5 PAC 0.3).
//! - Pin assignment (docs/abi-spec.md §8): I2C0 is SDA=GPIO8 / SCL=GPIO9, SPI2
//!   is SCK=GPIO24 / MOSI=GPIO23 / MISO=GPIO5. `spi.bus` index 1 serves the
//!   on-board RGB LED (WS2812B, GPIO27) by routing only the SPI2 MOSI to
//!   GPIO27. GPIO6 is tied through 0 Ohm to the battery voltage divider on the
//!   board (per the schematic), so it is not used.
//!
//! Port in progress; hardware status in docs/TODO.md §1.3.1.

use core::mem::MaybeUninit;

use esp_hal::gpio::{AnyPin, Flex};
use esp_hal::i2c::master::{Config as HalI2cConfig, Error as HalI2cError, I2c, SoftwareTimeout};
use esp_hal::peripherals::{DMA, GPIO, I2C0, IO_MUX, SPI2, UART1};
use esp_hal::spi::master::{Config as HalSpiConfig, Spi};
use esp_hal::spi::Mode as HalSpiMode;
use esp_hal::time::{Duration, Rate};
use esp_hal::Blocking;
use esp_storage::FlashStorage;
use wasmicon_core::generated::gpio::{Level, PinMode};
use wasmicon_core::generated::i2c::Speed;
use wasmicon_core::generated::log::Level as LogLevel;
use wasmicon_core::generated::spi::Mode as SpiMode;
use wasmicon_core::generated::ErrorCode;
use wasmicon_port::roles::{BusPins, UartPins};
use wasmicon_port::serial::{LineKind, Serial};
use wasmicon_port::{Board, BoardResult, UartConfig, UartTake, UART_GUEST_INDEX};

use crate::uart1::{Ring, Uart1};

/// The ESP32-C5 has GPIO 0..=28.
const NUM_GPIO: u32 = 29;

/// The "GPIO function" value for MCU_SEL in the IO_MUX. 1 on the ESP32-C5 as
/// well (`gpio.gpio_function` in `esp-metadata-generated`).
const MCU_SEL_GPIO: u8 = 1;

/// FUN_DRV in the IO_MUX. 2 = 20 mA, the reset value of the ESP32-C5 pads
/// (bits 10..11 of the PAC reset value 0x1800).
const FUN_DRV_DEFAULT: u8 = 2;

/// The "GPIO output" signal of the GPIO matrix (`GPIO_FUNCn_OUT_SEL`).
///
/// 256 on the ESP32-C5 (`OutputSignal::GPIO` in `esp-metadata-generated`
/// 0.5.1). The value differs per chip, so never copy it blindly: writing 128
/// on the S3 left every pin dead on hardware (see the comment on the same
/// constant in `ports/esp32s3`).
const SIG_GPIO_OUT: u16 = 256;

/// GPIOs not released to the guest.
///
/// - 11, 12: UART0, which carries the trace (wired to the CH343 on the WIFI6-KIT)
/// - 13, 14: native USB (wired to the Type-C port on the WIFI6-KIT)
/// - 15..=22: SPI flash and PSRAM; touching them while executing from XIP
///   crashes the firmware
const fn reserved(index: u32) -> bool {
    matches!(index, 11..=22)
}

// The wiring-table check (CLI and firmware, `wasmicon_port::roles`) uses the
// profile's `gpio_count` / `reserved`. If they disagreed with `NUM_GPIO` /
// `reserved` here, `pin.open` would fail on a table that passed the check, so
// they are cross-checked at compile time. `reserved` is a range test, so
// every number is compared one by one. The firmware holds no role table of
// its own (docs/app-workflow.md §3.9).
const _: () = {
    let p = &wasmicon_port::profile::ESP32C5;
    assert!(NUM_GPIO == p.gpio_count);
    let mut n = 0;
    while n < NUM_GPIO {
        let mut listed = false;
        let mut j = 0;
        while j < p.reserved.len() {
            if p.reserved[j] == n {
                listed = true;
            }
            j += 1;
        }
        assert!(
            listed == reserved(n),
            "profile::ESP32C5.reserved disagrees with reserved() in board.rs"
        );
        n += 1;
    }
};

// The pins of SPI2 (FSPI) for `spi.bus` index 0 and of I2C0 are not
// constants here: they are the profile's defaults (`profile::ESP32C5`), or
// the ones the config slot moves them to (`set_bus_pins`,
// docs/abi-spec.md §8). CS is not among them: the guest toggles the
// `lcd-cs` GPIO itself (the design of `wit/spi.wit`). The GPIO matrix routes
// either bus to any GPIO.
//
// They are not in `reserved`. Reserving them would make GPIO availability
// differ from the host mock and the other ports, so trace comparison would
// differ per board. If the guest opens one of these numbers through `gpio`
// while the bus is open, the GPIO matrix routing is overwritten and the bus
// silently stops; that counts as a guest bug (the same as on
// `ports/rp2350`).

/// MOSI of `spi.bus` index 1. Tied through 0 Ohm to the DIN of the on-board
/// RGB LED (WS2812B; R3 on the WIFI6-KIT schematic).
///
/// SPI2 drives this pin with MOSI only (no SCK / MISO). The guest expands
/// each WS2812 bit into several SPI bits (`apps/rgb-led-rs`). The GPIO matrix
/// can route to any pin, so no wiring is needed. It shares SPI2 with index 0,
/// so the two cannot be open at the same time (the second open gets `busy`).
const SPI2_LED_MOSI: u8 = 27;

// The LED pin is the profile's one fixed bus pin, so the wiring-table check
// keeps roles and moved buses off it.
const _: () = assert!(wasmicon_port::profile::same_pins(
    wasmicon_port::profile::ESP32C5.fixed_bus_pins,
    &[SPI2_LED_MOSI as u32]
));

/// The ESP32-C5-WIFI6-KIT board.
pub struct EspBoard<S: Serial> {
    serial: S,
    /// Flash, for the guest's asset reads (docs/app-workflow.md §3.10).
    /// `main` reads the app and config slots through it at boot as well
    /// (`parts`).
    storage: FlashStorage<'static>,
    /// Flash offset of the assets slot; `assets_read` offsets count from it.
    assets_base: u32,
    /// The open SPI2 driver and the `index` it was opened with (0 = general
    /// purpose, 1 = RGB LED). Dropping it in `spi_close` restores the pin
    /// routing and the peripheral clock.
    spi: Option<(u32, Spi<'static, Blocking>)>,
    /// The open I2C0 driver. As for `spi`, cleanup is left to `Drop`; SDA /
    /// SCL are not reset by hand.
    i2c: Option<I2c<'static, Blocking>>,
    /// The pins of `spi.bus` index 0 and `i2c.bus` index 0: the profile's
    /// defaults until `set_bus_pins`.
    buses: BusPins,
    /// The guest's UART (`uart.port` index 1) and its receive ring.
    uart: Uart1<UartChip>,
}

impl<S: Serial> EspBoard<S> {
    /// # Safety
    /// This board must have exclusive use of GPIO / IO_MUX / SPI2 / I2C0, of
    /// `SPI2_LED_MOSI` and of the default bus pins of the profile
    /// (`PROFILE.buses`).
    ///
    /// It also needs UART1, UHCI0 and GDMA channel 0, for the guest's UART;
    /// `uart_ring` is the receive ring's memory, which nothing else uses.
    #[must_use]
    pub unsafe fn new(
        serial: S,
        storage: FlashStorage<'static>,
        assets_base: u32,
        uart_ring: &'static mut MaybeUninit<Ring>,
    ) -> Self {
        EspBoard {
            uart: Uart1::new(uart_ring),
            serial,
            storage,
            assets_base,
            spi: None,
            i2c: None,
            buses: crate::LIMITS.default_bus_pins(),
        }
    }

    /// The pins `spi.bus` 0 and `i2c.bus` 0 open on.
    #[cfg(feature = "hw-probe")]
    #[must_use]
    pub fn bus_pins(&self) -> BusPins {
        self.buses
    }

    /// Opens `spi.bus` 0 and `i2c.bus` 0 on `pins` from now on: the ones
    /// the config slot moved the buses to (docs/abi-spec.md §8). Called once
    /// at boot, before any bus is open.
    ///
    /// # Safety
    /// This board must have exclusive use of the pins in `pins`, as `new`
    /// requires for the defaults. No bus may be open.
    pub unsafe fn set_bus_pins(&mut self, pins: BusPins) {
        debug_assert!(self.spi.is_none() && self.i2c.is_none());
        self.buses = pins;
    }

    /// The serial port, used to print the reason for a failure.
    pub fn serial(&mut self) -> &mut S {
        &mut self.serial
    }

    /// The flash and the serial port together, for the slot reads at boot
    /// (they print what they find).
    pub fn parts(&mut self) -> (&mut FlashStorage<'static>, &mut S) {
        (&mut self.storage, &mut self.serial)
    }

    /// The SPI2 driver open under `index`. `invalid-handle` if it is not open
    /// (also when the other index holds it).
    fn open_spi(&mut self, index: u32) -> BoardResult<&mut Spi<'static, Blocking>> {
        match self.spi.as_mut() {
            Some((open, spi)) if *open == index => Ok(spi),
            _ => Err(ErrorCode::InvalidHandle),
        }
    }
}

/// The register paths `crate::uart1` needs on the ESP32-C5.
pub struct UartChip;

impl crate::uart1::Chip for UartChip {
    // No stall was seen here (docs/verification-report.md §72).
    const WATCH_STALL: bool = false;

    fn sync_uart1() {
        let r = UART1::regs();
        r.reg_update().write(|w| w.reg_update().set_bit());
        while r.reg_update().read().reg_update().bit_is_set() {
            core::hint::spin_loop();
        }
    }

    fn dma_rx_status() -> (bool, bool) {
        let int = DMA::regs().in_int_ch(0);
        let raw = int.raw().read();
        let stopped = raw.in_dscr_empty().bit_is_set() || raw.in_dscr_err().bit_is_set();
        let done = raw.in_done().bit_is_set() || raw.in_suc_eof().bit_is_set();
        if done {
            int.clr().write(|w| {
                w.in_done().clear_bit_by_one();
                w.in_suc_eof().clear_bit_by_one()
            });
        }
        (stopped, done)
    }

    fn dma_rx_clear() {
        DMA::regs().in_int_ch(0).clr().write(|w| {
            w.in_done().clear_bit_by_one();
            w.in_suc_eof().clear_bit_by_one();
            w.in_err_eof().clear_bit_by_one();
            w.in_dscr_err().clear_bit_by_one();
            w.in_dscr_empty().clear_bit_by_one()
        });
    }

    fn writeback(_addr: usize, _len: usize) {
        // Internal RAM is not cached on this chip.
    }
}

/// Converts a 7-bit address to the `esp-hal` type.
///
/// `wit/i2c.wit` defines 7-bit addresses only; anything else is
/// `invalid-argument`. `ports/rp2350` makes the same check; only the host
/// mock does not (docs/TODO.md §2.1).
fn i2c_addr(address: u16) -> BoardResult<u8> {
    if address > 0x7f {
        return Err(ErrorCode::InvalidArgument);
    }
    Ok(address as u8)
}

/// Maps an `esp-hal` I2C error to an ABI error code (docs/abi-spec.md §7).
///
/// `ports/rp2350` makes the same split from `IC_TX_ABRT_SOURCE`: an address
/// or data NACK is `nack`, lost arbitration and the like are `io`. The host
/// mock also returns `nack` when no peer answers.
fn i2c_error(e: HalI2cError) -> ErrorCode {
    match e {
        // No peer answered. The first error to expect on hardware.
        HalI2cError::AcknowledgeCheckFailed(_) => ErrorCode::Nack,
        HalI2cError::Timeout => ErrorCode::Timeout,
        // Zero length and out-of-range addresses are rejected by the Hal and
        // the caller, but the driver may notice first.
        HalI2cError::ZeroLengthInvalid | HalI2cError::AddressInvalid(_) => {
            ErrorCode::InvalidArgument
        }
        // A transfer longer than the FIFO. The Hal caps transfers at SCRATCH
        // (128), so this cannot happen in v0.1; if it does, it is "not
        // possible on this platform".
        HalI2cError::FifoExceeded => ErrorCode::Unsupported,
        // Bus-side failures: lost arbitration, inconsistent command sequence.
        _ => ErrorCode::Io,
    }
}

/// Reads whole words of flash straight into `buf`: what `read_nor` does for
/// an aligned request, without its frame. `read_nor` keeps a 4 KiB fallback
/// buffer in its stack frame whether it uses it or not (a 4,144 B frame), the
/// deepest frame on every flash read (docs/verification-report.md §62).
///
/// `at`, `buf.len()` and `buf`'s address must be multiples of 4.
fn read_words(storage: &FlashStorage<'_>, at: u32, buf: &mut [u8]) -> Result<(), ()> {
    /// What `read_nor` reads per ROM call.
    const SECTOR: usize = 4096;
    let aligned = at & 3 == 0 && buf.len() & 3 == 0 && (buf.as_ptr() as usize) & 3 == 0;
    let end = (at as usize).checked_add(buf.len()).ok_or(())?;
    if !aligned || end > storage.capacity() {
        return Err(());
    }
    let mut at = at;
    for chunk in buf.chunks_mut(SECTOR) {
        // SAFETY: `at..at + chunk.len()` lies inside the flash (checked
        // above), and `chunk` is word-aligned writable memory whose length is
        // a multiple of 4: `buf` is word-aligned with a length that is a
        // multiple of 4, and so is every chunk of it, since `SECTOR` is too.
        unsafe {
            esp_storage::ll::spiflash_read(at, chunk.as_mut_ptr().cast::<u32>(), chunk.len() as u32)
        }
        .map_err(|_| ())?;
        at += chunk.len() as u32;
    }
    Ok(())
}

/// A word-aligned window for the ragged edges of `read_flash`.
#[repr(align(4))]
struct Window([u8; 256]);

/// Reads `buf.len()` bytes of flash from `at` into `buf`.
///
/// Not `FlashStorage::read`: that puts a 4 KiB sector buffer on the stack on
/// every call, and the guest's asset reads happen while the interpreter is
/// running, with the native stack (about 20 KiB here, docs/TODO.md §1.4)
/// already in use. `read_words` wants a word-aligned flash offset and length
/// and reads straight into a word-aligned destination, so the word-aligned
/// head of a request goes straight into the guest's memory and anything else
/// (an unaligned start, the last 1-3 bytes) goes through a 256-byte window.
/// The same as on the ESP32-S3.
pub(crate) fn read_flash(
    storage: &mut FlashStorage<'_>,
    at: u32,
    buf: &mut [u8],
) -> BoardResult<()> {
    const WORD: u32 = 4;
    const MASK: usize = WORD as usize - 1;
    // The word-aligned head goes straight in, so only the last 1-3 bytes of
    // an odd length take the window. Through the window alone, every 256
    // bytes cost a ROM call: an app copied at boot (whose length is rarely a
    // multiple of 4) took 16 times the calls of 4 KiB reads.
    let starts_aligned = (at as usize) & MASK == 0 && (buf.as_ptr() as usize) & MASK == 0;
    let head = if starts_aligned { buf.len() & !MASK } else { 0 };
    if head > 0 {
        read_words(storage, at, &mut buf[..head]).map_err(|_| ErrorCode::Io)?;
    }
    let cap = u32::try_from(storage.capacity()).unwrap_or(u32::MAX);
    let mut window = Window([0; 256]);
    let mut done = head;
    while done < buf.len() {
        let pos = at.checked_add(done as u32).ok_or(ErrorCode::Io)?;
        let start = pos & !(WORD - 1);
        let skip = (pos - start) as usize;
        let want = (buf.len() - done).min(window.0.len() - skip);
        // The span is rounded up to whole words and clipped to the flash, so
        // the padding never reads past its end (the wanted bytes are inside
        // the slot, which ends with the flash).
        let span = ((skip + want + WORD as usize - 1) & !(WORD as usize - 1))
            .min(cap.saturating_sub(start) as usize);
        if span < skip + want {
            return Err(ErrorCode::Io);
        }
        read_words(storage, start, &mut window.0[..span]).map_err(|_| ErrorCode::Io)?;
        buf[done..done + want].copy_from_slice(&window.0[skip..skip + want]);
        done += want;
    }
    Ok(())
}

/// The bit of a GPIO number. The C5 has 29 GPIOs, so one register bank is enough.
const fn mask(index: u32) -> u32 {
    1u32 << index
}

impl<S: Serial> Board for EspBoard<S> {
    fn display_supported(&self) -> bool {
        // The ILI9341 backend in ports/common runs on this port's SPI
        // (docs/device-layer.md §5.3); the profile says whether there is one.
        wasmicon_port::profile::ESP32C5.interfaces.display
    }

    fn gpio_count(&self) -> u32 {
        NUM_GPIO
    }

    fn gpio_reserved(&self, index: u32) -> bool {
        reserved(index)
    }

    fn gpio_configure(&mut self, index: u32, mode: PinMode) -> BoardResult<()> {
        if index >= NUM_GPIO {
            return Err(ErrorCode::InvalidArgument);
        }
        let n = index as usize;

        // Reset the pad the way esp-hal does before any use (`Flex::new` runs
        // its `init_gpio`). On the C5 this does two things the register writes
        // below cannot: GPIO0..=6 are LP pads whose mux in `LP_AON` must be
        // switched back to the digital side, and every pad may still carry a
        // hold in `LP_AON`, which makes the pad ignore all later
        // configuration. Without it GPIO0 / GPIO1 (`lcd-dc` / `lcd-rst`) never
        // move. `Flex` has no `Drop`, so letting it go leaves the pad as is.
        //
        // SAFETY: by the contract of EspBoard::new, only this board touches
        // the GPIOs it opens, and `index < NUM_GPIO` (29) was checked above,
        // so the number fits in a `u8` and names an existing pad.
        let _ = Flex::new(unsafe { AnyPin::steal(index as u8) });

        // SAFETY: by the contract of EspBoard::new, only this board touches
        // GPIO / IO_MUX.
        let (gpio, io_mux) = unsafe { (GPIO::steal(), IO_MUX::steal()) };
        let g = gpio.register_block();
        let m = io_mux.register_block();

        // IO_MUX: select the GPIO function and set the input buffer and pulls.
        //
        // `write()` resets every field not named. That is deliberate, so that
        // a reopen reliably drops the pulls, but the drive strength is set
        // explicitly rather than left to the reset value (no dependence on
        // the SVD's reset value). 2 = 20 mA, which is also the pad default on
        // the ESP32-C5.
        m.gpio(n).write(|w| {
            // SAFETY: MCU_SEL_GPIO (1) fits the 3-bit MCU_SEL field.
            unsafe { w.mcu_sel().bits(MCU_SEL_GPIO) };
            // SAFETY: FUN_DRV_DEFAULT (2) fits the 2-bit FUN_DRV field.
            unsafe { w.fun_drv().bits(FUN_DRV_DEFAULT) };
            w.fun_ie()
                .bit(!matches!(mode, PinMode::Output | PinMode::OutputOpenDrain));
            w.fun_wpu().bit(matches!(mode, PinMode::InputPullUp));
            w.fun_wpd().bit(matches!(mode, PinMode::InputPullDown));
            w
        });

        // GPIO matrix: route the output to the GPIO_OUT signal.
        g.func_out_sel_cfg(n)
            // SAFETY: SIG_GPIO_OUT (256) fits the 9-bit OUT_SEL field.
            .write(|w| unsafe { w.out_sel().bits(SIG_GPIO_OUT) });

        // Open drain is switched with PIN_PAD_DRIVER.
        g.pin(n)
            .modify(|_, w| w.pad_driver().bit(matches!(mode, PinMode::OutputOpenDrain)));

        let mask = mask(index);
        match mode {
            PinMode::Output | PinMode::OutputOpenDrain => {
                // SAFETY: index < NUM_GPIO (29), so mask is one bit of the
                // 32-bit ENABLE_W1TS field.
                g.enable_w1ts().write(|w| unsafe { w.bits(mask) });
            }
            _ => {
                // SAFETY: index < NUM_GPIO (29), so mask is one bit of the
                // 32-bit ENABLE_W1TC field.
                g.enable_w1tc().write(|w| unsafe { w.bits(mask) });
            }
        }
        Ok(())
    }

    fn gpio_write(&mut self, index: u32, level: Level) -> BoardResult<()> {
        if index >= NUM_GPIO {
            return Err(ErrorCode::InvalidArgument);
        }
        // SAFETY: by the contract of EspBoard::new, only this board touches GPIO.
        let gpio = unsafe { GPIO::steal() };
        let g = gpio.register_block();
        let mask = mask(index);
        if g.enable().read().bits() & mask == 0 {
            return Err(ErrorCode::InvalidArgument);
        }
        match level {
            // SAFETY: index < NUM_GPIO (29), so mask is one bit of the 32-bit
            // OUT_W1TS field.
            Level::High => g.out_w1ts().write(|w| unsafe { w.bits(mask) }),
            // SAFETY: index < NUM_GPIO (29), so mask is one bit of the 32-bit
            // OUT_W1TC field.
            Level::Low => g.out_w1tc().write(|w| unsafe { w.bits(mask) }),
        };
        Ok(())
    }

    fn gpio_read(&mut self, index: u32) -> BoardResult<Level> {
        if index >= NUM_GPIO {
            return Err(ErrorCode::InvalidArgument);
        }
        // SAFETY: by the contract of EspBoard::new, only this board touches GPIO.
        let gpio = unsafe { GPIO::steal() };
        let g = gpio.register_block();
        let mask = mask(index);
        let (enable, out, input) = (
            g.enable().read().bits(),
            g.out().read().bits(),
            g.in_().read().bits(),
        );
        // Output mode reads the output value, input mode the input value (the
        // definition of read in the WIT).
        let bits = if enable & mask != 0 { out } else { input };
        Ok(if bits & mask != 0 {
            Level::High
        } else {
            Level::Low
        })
    }

    fn gpio_release(&mut self, index: u32) {
        // docs/abi-spec.md §5.2: back to input with no pulls.
        //
        // This lets the LCD `RESET` float. Seen on the ESP32-S3: once the demo
        // has finished drawing and the handles are released, `lcd-rst` goes
        // back to input, the line floats, and with no pull-up on the module
        // the panel resets and the screen turns white. It is not specific to
        // one port (a consequence of docs/abi-spec.md §5.2; `ports/rp2350`
        // does the same under the same conditions). The idle level of the
        // line is the external circuit's job: a pull-up of about 10 kOhm on
        // `RESET` fixes it (docs/verification-report.md §7,
        // apps/lcd-demo-rs/README.md).
        let _ = self.gpio_configure(index, PinMode::Input);
    }

    // --- I2C. index 0 = I2C0 (SDA=GPIO8, SCL=GPIO9 unless the config slot
    //     moves them) ---

    fn i2c_open(&mut self, index: u32, speed: Speed) -> BoardResult<()> {
        // There is an I2C1 too, but v0.1 only assigns I2C0
        // (docs/abi-spec.md §8). The Hal has already checked index < MAX_I2C.
        // Same test as for SPI.
        if index != 0 {
            return Err(ErrorCode::Unsupported);
        }
        // The Hal rejects a double open with Busy, so normally nothing is
        // left here; if something is, drop it first (never hold two drivers
        // for a stolen peripheral).
        self.i2c = None;

        let hz = match speed {
            Speed::Standard => 100_000,
            Speed::Fast => 400_000,
            Speed::FastPlus => 1_000_000,
        };
        // The timeout is set explicitly. `Config::default()` has
        // `software_timeout: SoftwareTimeout::None` (`i2c/master/mod.rs` in
        // esp-hal 1.2.1), so there is no software bound. Only the FSM's
        // hardware timeout (2^23 bus cycles by default, about 0.2 s) would
        // remain, so a bus with SCL stuck low would take orders of magnitude
        // longer to fail than on `ports/rp2350`. `PerByte` gives the same
        // budget as `I2C_TIMEOUT_US` on the rp2350 (25 ms per byte).
        //
        // Change both or neither: `I2C_TIMEOUT_US` in
        // `ports/rp2350/src/board.rs` (its doc comment explains the value).
        const I2C_TIMEOUT_MS: u64 = 25;
        let config = HalI2cConfig::default()
            .with_frequency(Rate::from_hz(hz))
            .with_software_timeout(SoftwareTimeout::PerByte(Duration::from_millis(
                I2C_TIMEOUT_MS,
            )));

        let [sda, scl] = self.buses.i2c0_u8().ok_or(ErrorCode::Unsupported)?;
        // SAFETY: by the contracts of EspBoard::new and set_bus_pins, only this
        // board touches I2C0 and the pins in self.buses, which
        // `roles::Limits::check_buses` checked (the defaults at compile time,
        // `profile::PROFILES`) to exist on the chip and to be neither reserved
        // nor shared with SPI. self.i2c was set to None above, so no two
        // drivers refer to the same peripheral at once.
        let (i2c0, sda, scl) = unsafe { (I2C0::steal(), AnyPin::steal(sda), AnyPin::steal(scl)) };
        // `with_sda` / `with_scl` apply open drain and the internal pull-up.
        // The module docs of `ports/esp32s3` say why an external 10 kOhm is
        // still needed.
        let i2c = I2c::new(i2c0, config)
            .map_err(|_| ErrorCode::Unsupported)?
            .with_sda(sda)
            .with_scl(scl);
        self.i2c = Some(i2c);
        Ok(())
    }

    fn i2c_write(&mut self, index: u32, address: u16, data: &[u8]) -> BoardResult<()> {
        if index != 0 {
            return Err(ErrorCode::Unsupported);
        }
        // Length 0 is invalid-argument on the Hal side, but it is rejected
        // here as well. `transaction_impl` in `esp-hal` drops empty reads
        // from the transfer (`.filter(|op| op.is_write() || !op.is_empty())`),
        // so left to the driver a zero-length read would return `Ok(0)` and
        // disagree with `ports/rp2350`. All three methods make the same test.
        if data.is_empty() {
            return Err(ErrorCode::InvalidArgument);
        }
        let addr = i2c_addr(address)?;
        let bus = self.i2c.as_mut().ok_or(ErrorCode::InvalidHandle)?;
        bus.write(addr, data).map_err(i2c_error)
    }

    fn i2c_read(&mut self, index: u32, address: u16, buf: &mut [u8]) -> BoardResult<usize> {
        if index != 0 {
            return Err(ErrorCode::Unsupported);
        }
        if buf.is_empty() {
            return Err(ErrorCode::InvalidArgument);
        }
        let addr = i2c_addr(address)?;
        let n = buf.len();
        let bus = self.i2c.as_mut().ok_or(ErrorCode::InvalidHandle)?;
        bus.read(addr, buf).map_err(i2c_error)?;
        Ok(n)
    }

    fn i2c_write_read(
        &mut self,
        index: u32,
        address: u16,
        data: &[u8],
        buf: &mut [u8],
    ) -> BoardResult<usize> {
        if index != 0 {
            return Err(ErrorCode::Unsupported);
        }
        if data.is_empty() || buf.is_empty() {
            return Err(ErrorCode::InvalidArgument);
        }
        let addr = i2c_addr(address)?;
        let n = buf.len();
        let bus = self.i2c.as_mut().ok_or(ErrorCode::InvalidHandle)?;
        // write -> Repeated START -> read as one transaction.
        //
        // The SHT4x cannot be read this way: after the measurement command
        // it needs a STOP and the conversion time, so the guest splits it
        // into `write` / `sleep-ms` / `read` (apps/README.md §1). Nothing in
        // v0.1 uses `write-read` (the ILI9341 ID read is on the SPI side).
        bus.write_read(addr, data, buf).map_err(i2c_error)?;
        Ok(n)
    }

    fn i2c_close(&mut self, index: u32) {
        if index != 0 {
            return;
        }
        // `Drop` restores the pin routing and the peripheral clock. As in
        // `spi_close`, SDA / SCL are not touched by hand.
        self.i2c = None;
    }

    // --- SPI. Both indexes use SPI2, so they cannot be open at the same time ---
    //   index 0 = general purpose (SCK=GPIO24, MOSI=GPIO23, MISO=GPIO5
    //             unless the config slot moves them)
    //   index 1 = on-board RGB LED (MOSI=GPIO27 only)

    fn spi_open(&mut self, index: u32, frequency_hz: u32, mode: SpiMode) -> BoardResult<()> {
        // SPI2 is the only general-purpose SPI (SPI0/1 serve the flash). The
        // Hal has already checked index < MAX_SPI.
        if index > 1 {
            return Err(ErrorCode::Unsupported);
        }
        if frequency_hz == 0 {
            return Err(ErrorCode::InvalidArgument);
        }
        // `busy` if the other index holds SPI2. The Hal rejects a double open
        // of the same index with `busy`, so whatever is left here belongs to
        // the other index.
        if let Some((open, _)) = self.spi {
            if open != index {
                return Err(ErrorCode::Busy);
            }
        }
        // Drop a leftover first (never hold two drivers for a stolen
        // peripheral).
        self.spi = None;

        let config = HalSpiConfig::default()
            .with_frequency(Rate::from_hz(frequency_hz))
            .with_mode(match mode {
                SpiMode::Mode0 => HalSpiMode::_0,
                SpiMode::Mode1 => HalSpiMode::_1,
                SpiMode::Mode2 => HalSpiMode::_2,
                SpiMode::Mode3 => HalSpiMode::_3,
            });

        // SAFETY: by the contract of EspBoard::new, only this board touches
        // SPI2. self.spi was set to None above, so no two drivers refer to
        // the same peripheral at once.
        let spi2 = unsafe { SPI2::steal() };
        // The only failure is a requested frequency outside the reachable
        // range.
        let spi = Spi::new(spi2, config).map_err(|_| ErrorCode::Unsupported)?;
        let spi = if index == 0 {
            let [sck, mosi, miso] = self.buses.spi0_u8().ok_or(ErrorCode::Unsupported)?;
            // SAFETY: by the contracts of EspBoard::new and set_bus_pins, only
            // this board touches the pins in self.buses, which
            // `roles::Limits::check_buses` checked (the defaults at compile
            // time, `profile::PROFILES`) to exist on the chip and to be neither
            // reserved nor shared with I2C or SPI2_LED_MOSI. No driver holds
            // them while self.spi is None.
            let (sck, mosi, miso) =
                unsafe { (AnyPin::steal(sck), AnyPin::steal(mosi), AnyPin::steal(miso)) };
            spi.with_sck(sck).with_mosi(mosi).with_miso(miso)
        } else {
            // SAFETY: by the contract of EspBoard::new, only this board
            // touches the SPI2_LED_MOSI pin, and no driver holds it while
            // self.spi is None.
            let mosi = unsafe { AnyPin::steal(SPI2_LED_MOSI) };
            spi.with_mosi(mosi)
        };
        self.spi = Some((index, spi));
        Ok(())
    }

    fn spi_write(&mut self, index: u32, data: &[u8]) -> BoardResult<()> {
        if index > 1 {
            return Err(ErrorCode::Unsupported);
        }
        let spi = self.open_spi(index)?;
        // Split every 64 bytes (the FIFO), but the guest keeps CS held, so to
        // the ILI9341 it is still one transfer. A flush follows each chunk.
        spi.write(data).map_err(|_| ErrorCode::Io)
    }

    fn spi_transfer(&mut self, index: u32, data: &[u8], buf: &mut [u8]) -> BoardResult<usize> {
        if index > 1 {
            return Err(ErrorCode::Unsupported);
        }
        let spi = self.open_spi(index)?;
        let n = data.len().min(buf.len());
        // The driver's full-duplex transfer works in place, so the outgoing
        // bytes are copied in first.
        buf[..n].copy_from_slice(&data[..n]);
        spi.transfer(&mut buf[..n]).map_err(|_| ErrorCode::Io)?;
        Ok(n)
    }

    fn spi_close(&mut self, index: u32) {
        if !matches!(self.spi, Some((open, _)) if open == index) {
            return;
        }
        // Drop restores the pin routing and the peripheral clock.
        self.spi = None;
        // Back to input with no pulls, as in gpio_release. The driver's Drop
        // only disconnects the GPIO matrix signals; it does not touch the pad
        // direction or pulls.
        let pins: [Option<u32>; 3] = match (index, self.buses.spi0()) {
            (0, Some(p)) => [Some(p.sck), Some(p.mosi), Some(p.miso)],
            (0, None) => [None; 3],
            _ => [Some(u32::from(SPI2_LED_MOSI)), None, None],
        };
        for n in pins.into_iter().flatten() {
            let _ = self.gpio_configure(n, PinMode::Input);
        }
    }

    // --- UART. index 1 = UART1 on the pins of the config slot, received
    //     through UHCI0 into a DMA ring (`crate::uart1`) ---

    fn uart_open(
        &mut self,
        index: u32,
        pins: Option<UartPins>,
        config: UartConfig,
    ) -> BoardResult<()> {
        if index != UART_GUEST_INDEX {
            return Err(ErrorCode::Unsupported);
        }
        let pins = pins.ok_or(ErrorCode::Unsupported)?;
        // SAFETY: by the contract of EspBoard::new, only this board touches
        // UART1, UHCI0 and GDMA channel 0, and `Hal` opens the UART only while
        // it is closed. The pins passed `roles::Limits::with_uart`: they exist
        // on the chip, are not reserved, and no bus, role, display or touch
        // entry takes them.
        unsafe { self.uart.open(pins, config) }
    }

    fn uart_write(&mut self, _index: u32, data: &[u8]) -> BoardResult<()> {
        let serial = &mut self.serial;
        self.uart.write(data, &mut || serial.poll())
    }

    fn uart_flush(&mut self, _index: u32) -> BoardResult<()> {
        let serial = &mut self.serial;
        self.uart.flush(&mut || serial.poll())
    }

    fn uart_take(&mut self, _index: u32, buf: &mut [u8]) -> BoardResult<UartTake> {
        let now = self.now_us();
        self.uart.take(buf, now)
    }

    fn uart_close(&mut self, _index: u32) {
        let serial = &mut self.serial;
        if let Some(pins) = self.uart.close(&mut || serial.poll()) {
            // docs/abi-spec.md §5.2: back to input with no pulls. Dropping the
            // driver only disconnects the signals.
            let _ = self.gpio_configure(pins.tx, PinMode::Input);
            let _ = self.gpio_configure(pins.rx, PinMode::Input);
        }
    }

    // --- Assets: read from flash by range (docs/app-workflow.md §3.10) ---

    fn assets_read(&mut self, offset: u32, buf: &mut [u8]) -> BoardResult<()> {
        let at = self.assets_base.checked_add(offset).ok_or(ErrorCode::Io)?;
        read_flash(&mut self.storage, at, buf)
    }

    // --- Time ---

    fn now_us(&mut self) -> u64 {
        esp_hal::time::Instant::now()
            .duration_since_epoch()
            .as_micros()
    }

    fn sleep_ms(&mut self, ms: u32) {
        self.sleep_us(ms.saturating_mul(1000));
    }

    fn sleep_us(&mut self, us: u32) {
        // The USB console has no interrupt; waiting is when it sends. Once
        // first, so `sleep(0)` and a target already passed send too.
        self.serial.poll();
        let target = self.now_us().saturating_add(u64::from(us));
        while self.now_us() < target {
            self.serial.poll();
            core::hint::spin_loop();
        }
    }

    // --- Output ---

    fn log(&mut self, _level: LogLevel, message: &[u8]) {
        self.serial
            .write_line(LineKind::Log, &[b"[wasm] ", message]);
    }

    fn trace(&mut self, line: &[u8]) {
        self.serial.write_line(LineKind::Trace, &[line]);
    }
}
