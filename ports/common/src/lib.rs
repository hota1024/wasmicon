//! Shared HAL implementation for the ports.
//!
//! Import resolution (the exact-match link against the generated table), the
//! handle table, status assembly and trace formatting
//! (docs/abi-spec.md §6.4, §5.3, §4.4, §9) must be identical on every port.
//! Traces above all: the slightest difference in format breaks "identical
//! traces on both boards" (docs/decisions.md D-10).
//!
//! Only board-specific operations go through the `Board` trait; this crate is
//! `no_std`.

#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]
#![warn(clippy::undocumented_unsafe_blocks)]

pub mod assets;
pub mod backends;
pub mod console_in;
pub mod fifo_console;
pub mod fmt;
pub mod identity;
pub mod idle;
pub mod ili9341;
pub mod line_queue;
pub mod profile;
pub mod roles;
pub mod serial;
pub mod slot;
pub mod stack;
pub mod tier;
pub mod uart_rx;
pub mod xpt2046;

use wasmicon_core::error::{Error, Result, Trap};
use wasmicon_core::generated::display::PixelFormat;
use wasmicon_core::generated::gpio::{Level, PinMode};
use wasmicon_core::generated::i2c::Speed;
use wasmicon_core::generated::spi::Mode as SpiMode;
use wasmicon_core::generated::uart::{Parity, StopBits};
use wasmicon_core::generated::{self, ErrorCode, HostFn};
use wasmicon_core::instance::{Extern, ExternType, Resolver};

use assets::{Directory, MAX_ENTRIES};
use fmt::Buf;
use roles::{DisplayConfig, MAX_ROLES, MAX_SCALE, RoleMap, TouchConfig, UartPins};

/// The ILI9341 / ST7789 backend, or `Absent` in a build without both
/// (`backends`).
#[cfg(any(feature = "backend-ili9341", feature = "backend-st7789"))]
type SpiPanel = ili9341::Ili9341;
#[cfg(not(any(feature = "backend-ili9341", feature = "backend-st7789")))]
type SpiPanel = backends::Absent;

/// The XPT2046 backend, or `Absent` in a build without the ILI9341, whose
/// bus it shares (`backends`).
#[cfg(feature = "backend-ili9341")]
type SpiTouch = xpt2046::Xpt2046;
#[cfg(not(feature = "backend-ili9341"))]
type SpiTouch = backends::Absent;

/// Number of simultaneous handles docs/abi-spec.md §5.3 guarantees.
pub const MAX_PINS: usize = 16;
pub const MAX_I2C: usize = 2;
pub const MAX_SPI: usize = 2;
pub const MAX_BLOBS: usize = 4;
pub const MAX_SCREENS: usize = 1;
pub const MAX_PANELS: usize = 1;
/// The only `uart.port` handle: one port, index 1 (`UART_GUEST_INDEX`), the
/// guest's UART on every board.
const UART_HANDLE: u32 = 1;

/// The UART index the guest gets on every board. Index 0 belongs to the
/// host (`busy`), every other one is `unsupported` (docs/abi-spec.md §7).
pub const UART_GUEST_INDEX: u32 = 1;

/// The baud rates `uart.port.open` accepts on every board; outside them it is
/// `invalid-argument` (wit/uart.wit).
pub const UART_BAUD: core::ops::RangeInclusive<u32> = 1200..=1_000_000;

/// The longest pause between two attempts of a waiting `uart.port.read`, in
/// microseconds: a byte that arrives during it waits that much longer.
pub const UART_MAX_PAUSE_US: u32 = 100;

/// Returns the pause between two attempts of a `uart.port.read` waiting at
/// `baud`: one 10-bit frame, the soonest the next byte can arrive, at most
/// `UART_MAX_PAUSE_US`.
#[must_use]
pub fn uart_pause_us(baud: u32) -> u32 {
    (10_000_000 / baud.max(1)).min(UART_MAX_PAUSE_US)
}

/// Most bytes one `uart.port.read` takes, so the trace carries every byte
/// (docs/abi-spec.md §9) and a hardware trace replays on the host.
pub const UART_MAX_READ: usize = 32;

/// How long `console.read` sleeps between two looks at the input: a USB
/// packet comes at most once a millisecond on a full-speed bus.
const CONSOLE_PAUSE_US: u32 = 1000;

const _: () = assert!(
    UART_MAX_READ <= TRACE_BYTES_IN_FULL && UART_MAX_READ <= SCRATCH,
    "a UART read must fit the trace in full and the scratch area"
);

/// Bytes of an `indexed8` palette: 256 RGB565 values, high byte first
/// (wit-device/display.wit `set-palette`).
pub const PALETTE: usize = 512;

/// Most panel pixels the default `Board::display_write_expanded` expands per
/// `display_write_rect` call. Wider rows go in several pieces, so the stack
/// buffer stays at 640 bytes whatever the display's width.
const EXPAND_PIECE: usize = 320;

/// Most points one `touch.panel.read` returns. 8 points are 32 bytes, so the
/// trace carries every point in full (docs/abi-spec.md §9) and a hardware
/// trace replays on the host (docs/device-layer.md §11.5).
pub const MAX_TOUCH_POINTS: usize = 8;

/// Longest `list<u8>` the trace writes in full; a longer one is folded into
/// its first 16 bytes and a CRC-32 (docs/abi-spec.md §9).
pub const TRACE_BYTES_IN_FULL: usize = 32;

const _: () = assert!(
    MAX_TOUCH_POINTS * 4 <= TRACE_BYTES_IN_FULL,
    "a touch read must fit the trace in full, or a hardware trace cannot replay"
);

/// Chunk size of the default `Board::assets_crc32`: how much of an asset's
/// body sits on the stack at a time while its CRC-32 is checked. The ESP
/// ports stream the app slot in 512-byte pieces too (`pick_guest`).
pub const ASSETS_CHUNK: usize = 512;

/// Identifier assigned to the `env.abort` that AssemblyScript imports.
/// The one import outside `world app` (docs/decisions.md P-02).
const HOST_ENV_ABORT: u32 = 0xffff;

/// The only import allowed outside `world app` (docs/decisions.md P-02).
///
/// Linking is decided here (`Resolver::resolve`). `wasmicon check` and
/// `verify/differential` look at the same pair, so the spelling is not
/// repeated in three places (a mismatch would make check call something
/// linkable "not in the table", or pass something that does not link).
pub const AS_ABORT: (&str, &str) = ("env", "abort");

/// Size of the scratch area for transfers whose input and output may overlap.
///
/// In `spi.transfer` and `i2c.write-read` both the source and the destination
/// are in guest linear memory and may overlap. The borrows cannot be split,
/// so the transmit side is copied here first. Enough for the v0.1 uses (6
/// bytes for SHT4x, the ILI9341 ID read); a longer transfer returns
/// `unsupported`.
pub const SCRATCH: usize = 128;

/// Maximum length of one trace line.
const LINE: usize = 160;

/// Result of a board operation. The board never traps, so it returns `ErrorCode` directly.
pub type BoardResult<T> = core::result::Result<T, ErrorCode>;

/// The framing `uart.port.open` asked for. `Hal` has checked `baud` against
/// `UART_BAUD`; the data bits are always eight, LSB first, no flow control
/// (wit/uart.wit).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct UartConfig {
    pub baud: u32,
    pub parity: Parity,
    pub stop_bits: StopBits,
}

/// What `Board::uart_take` found in the receive buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UartTake {
    /// At least `buf.len()` bytes were buffered: the oldest `buf.len()` of
    /// them are now in `buf` and consumed.
    Taken,
    /// Fewer than `buf.len()` bytes are buffered. Nothing was consumed;
    /// `Hal` polls again until the read's deadline.
    Waiting,
    /// Fewer than `buf.len()` bytes are buffered and no more can arrive
    /// before any deadline (the host mock, whose bytes arrive only with its
    /// own writes or from a replay). Nothing was consumed; `Hal` returns
    /// `timeout` at once instead of waiting.
    Never,
}

/// A non-empty rectangle inside a display, in pixels after orientation. `Hal`
/// builds it only after checking it against `Board::display_size`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// Board-specific operations. A port implements only these.
///
/// Every index is a board GPIO or peripheral number, not a handle. `Hal`
/// manages the handles.
pub trait Board {
    /// Number of GPIOs, for range checks.
    fn gpio_count(&self) -> u32;

    /// GPIOs the guest may not open.
    ///
    /// The trace UART pins, pins wired to flash or PSRAM, numbers that do not
    /// exist on the chip, and so on. Opening one would cut the trace or hit
    /// the flash the firmware executes from and take the firmware down.
    fn gpio_reserved(&self, _index: u32) -> bool {
        false
    }

    fn gpio_configure(&mut self, index: u32, mode: PinMode) -> BoardResult<()>;
    fn gpio_write(&mut self, index: u32, level: Level) -> BoardResult<()>;
    fn gpio_read(&mut self, index: u32) -> BoardResult<Level>;
    fn gpio_release(&mut self, index: u32);

    fn i2c_open(&mut self, index: u32, speed: Speed) -> BoardResult<()>;
    fn i2c_write(&mut self, index: u32, address: u16, data: &[u8]) -> BoardResult<()>;
    fn i2c_read(&mut self, index: u32, address: u16, buf: &mut [u8]) -> BoardResult<usize>;
    fn i2c_write_read(
        &mut self,
        index: u32,
        address: u16,
        data: &[u8],
        buf: &mut [u8],
    ) -> BoardResult<usize>;
    fn i2c_close(&mut self, index: u32);

    fn spi_open(&mut self, index: u32, frequency_hz: u32, mode: SpiMode) -> BoardResult<()>;
    fn spi_write(&mut self, index: u32, data: &[u8]) -> BoardResult<()>;
    fn spi_transfer(&mut self, index: u32, data: &[u8], buf: &mut [u8]) -> BoardResult<usize>;
    fn spi_close(&mut self, index: u32);

    fn now_us(&mut self) -> u64;
    fn sleep_ms(&mut self, ms: u32);
    fn sleep_us(&mut self, us: u32);

    /// The guest's `console.write` bytes (wit/console.wit), at least one.
    /// Never waits for a PC: bytes that do not fit are dropped whole and
    /// counted by the port.
    fn console_write(&mut self, data: &[u8]);

    /// The app imports `console.read`: from now on the port keeps what the
    /// PC sends, and drops what came before, in its buffer and still in the
    /// peripheral (`console_in::ConsoleIn::keep`). The default is for a port
    /// without console input.
    fn console_keep_input(&mut self) {}

    /// The app is over (`Hal::release_all`, after `run` or a failed
    /// instantiate): the port drops input again and empties its buffer.
    fn console_release_input(&mut self) {}

    /// Takes exactly `buf.len()` bytes (1 to `UART_MAX_READ`) the PC sent if
    /// that many are buffered, without waiting, as `uart_take` does for the
    /// UART; `Hal` runs the timeout loop. The default is for a port without
    /// console input: `Waiting`, so a read waits out its timeout as it would
    /// on a board where nothing was typed.
    fn console_take(&mut self, _buf: &mut [u8]) -> UartTake {
        UartTake::Waiting
    }

    /// One trace line (without a newline). The port sends it to the serial port or similar.
    fn trace(&mut self, line: &[u8]);

    /// Reads `buf.len()` bytes of the assets slot, starting `offset` bytes
    /// into it (docs/app-workflow.md §3.10). `Hal` has checked that the range
    /// lies inside a body the directory describes.
    ///
    /// The default is for a port without an assets slot: `unsupported`.
    fn assets_read(&mut self, _offset: u32, _buf: &mut [u8]) -> BoardResult<()> {
        Err(ErrorCode::Unsupported)
    }

    /// CRC-32 of `len` bytes of the assets slot from `offset`: the body check
    /// at an asset's first `open`. The default streams through `assets_read`
    /// in `ASSETS_CHUNK` pieces; a board whose flash is memory-mapped
    /// overrides it with `crc32` over the slice.
    fn assets_crc32(&mut self, offset: u32, len: u32) -> BoardResult<u32> {
        // Word-aligned, so a port that reads flash by words (the ESP ports)
        // takes its direct path instead of copying through a window.
        #[repr(align(4))]
        struct Chunk([u8; ASSETS_CHUNK]);
        let mut chunk = Chunk([0; ASSETS_CHUNK]);
        let mut crc = CRC32_INIT;
        let (mut at, mut left) = (offset, len);
        while left > 0 {
            let n = left.min(ASSETS_CHUNK as u32) as usize;
            self.assets_read(at, &mut chunk.0[..n])?;
            crc = crc32_update(crc, &chunk.0[..n]);
            at += n as u32;
            left -= n as u32;
        }
        Ok(crc32_end(crc))
    }

    /// Whether the board's UART needs pins from the config slot. Only the
    /// host mock, which has no pins, says no. When it does, `Hal` answers
    /// `open(1, ...)` with `unsupported` while the slot has no `@uart1=` line,
    /// so `uart_open` always gets `Some` pins (docs/abi-spec.md §8).
    fn uart_needs_pins(&self) -> bool {
        true
    }

    /// Opens UART `index` (always `UART_GUEST_INDEX`) on `pins` with
    /// `config`, and starts receiving into the board's background buffer;
    /// bytes received before this are discarded. `Hal` has checked the
    /// index, the baud rate and the enums, that the UART is not open, and
    /// that `pins` is `Some` when `uart_needs_pins`. The pins passed the
    /// config slot check (`roles::Limits::with_uart`): in range, not
    /// reserved, routable, and taken by no bus, role or backend.
    ///
    /// The default is for a port without a guest UART: `unsupported`.
    fn uart_open(
        &mut self,
        _index: u32,
        _pins: Option<UartPins>,
        _config: UartConfig,
    ) -> BoardResult<()> {
        Err(ErrorCode::Unsupported)
    }

    /// Queues `data` (at least one byte) for sending and returns once every
    /// byte is in the transmit FIFO, not when it has left the pin.
    fn uart_write(&mut self, _index: u32, _data: &[u8]) -> BoardResult<()> {
        Err(ErrorCode::Unsupported)
    }

    /// Waits until every byte written so far has left the TX pin, stop bits
    /// included.
    fn uart_flush(&mut self, _index: u32) -> BoardResult<()> {
        Err(ErrorCode::Unsupported)
    }

    /// Takes exactly `buf.len()` bytes (1 to `UART_MAX_READ`) from the
    /// receive buffer if that many are there, without waiting
    /// (`UartTake`). The timeout loop is `Hal`'s: it calls this, then
    /// `poll` and `sleep_us` for up to a frame (`uart_pause_us`), until the
    /// bytes are there or the deadline passes, so a port
    /// only moves its receive path on here (returns DMA descriptors, reads
    /// the FIFO).
    ///
    /// # Errors
    /// `io` when received bytes were lost since the last call (an overrun of
    /// the buffer or the FIFO, a parity or framing error): the port discards
    /// everything buffered up to then and clears the condition, so the loss
    /// is reported once (wit/uart.wit).
    fn uart_take(&mut self, _index: u32, _buf: &mut [u8]) -> BoardResult<UartTake> {
        Err(ErrorCode::Unsupported)
    }

    /// The guest released UART `index`, or `run` returned with it open:
    /// waits for pending TX bytes (as `uart_flush`), stops the receiver and
    /// returns both pins to input with no pull (docs/abi-spec.md §5.2).
    fn uart_close(&mut self, _index: u32) {}

    /// Moves background work on while `Hal` waits inside a host call (a
    /// `uart.port.read` waiting for its bytes). The default is `sleep_us(0)`,
    /// which is where the ESP ports send their USB console; a port that has
    /// more to do overrides it.
    fn poll(&mut self) {
        self.sleep_us(0);
    }

    /// Whether this firmware implements `wasmicon:device/display`. Without it
    /// the display imports do not link, so an app that needs a display is
    /// refused before `run` (docs/device-layer.md §6).
    fn display_supported(&self) -> bool {
        false
    }

    /// Size of display `index` in panel pixels after orientation, as
    /// `(width, height)`, or `None` if the board has no display there. Both
    /// are at least 1. `Hal` divides it by the scale for the guest.
    fn display_size(&self, _index: u32) -> Option<(u32, u32)> {
        None
    }

    /// Brings display `index` up, at the guest's first `open` of it: a
    /// firmware that runs no display app leaves the panel alone. Called on
    /// every `open`, so it returns at once when the display is up. Only for a
    /// board's own display; an ILI9341 or ST7789 entry goes to `ili9341`
    /// instead.
    fn display_open(&mut self, _index: u32) -> BoardResult<()> {
        Ok(())
    }

    /// Fills `rect`, in panel pixels, with one RGB565 color. `Hal` has checked
    /// the guest's rectangle against the guest size and multiplied it by the
    /// scale, so `rect` lies inside `display_size`.
    fn display_fill_rect(&mut self, _index: u32, _rect: Rect, _color: u16) -> BoardResult<()> {
        Err(ErrorCode::Unsupported)
    }

    /// Writes `rect.w * rect.h` RGB565 pixels, row by row, two bytes each,
    /// high byte first (docs/device-layer.md §4). `rect` is in panel pixels
    /// and lies inside `display_size`; `pixels` has exactly that length.
    fn display_write_rect(&mut self, _index: u32, _rect: Rect, _pixels: &[u8]) -> BoardResult<()> {
        Err(ErrorCode::Unsupported)
    }

    /// Writes guest pixels that need expanding: palette indices, or pixels
    /// that each cover `scale` x `scale` panel pixels
    /// (docs/device-layer.md §5.2). `rect` is in panel pixels, so its sides
    /// are `scale` times the guest's; `Hal` has checked it and the length of
    /// `pixels`. The default expands a piece of a row at a time and hands it
    /// to `display_write_rect` once per panel row; a backend may expand
    /// straight into its own buffer instead.
    fn display_write_expanded(
        &mut self,
        index: u32,
        rect: Rect,
        pixels: Pixels<'_>,
        scale: u32,
    ) -> BoardResult<()> {
        let n = scale as usize;
        let width = rect.w as usize / n;
        let per_piece = EXPAND_PIECE / n;
        let mut buf = [0u8; 2 * EXPAND_PIECE];
        for row in 0..rect.h as usize / n {
            for first in (0..width).step_by(per_piece) {
                let count = per_piece.min(width - first);
                let out = &mut buf[..2 * count * n];
                pixels.expand(row * width + first, n, out);
                for dy in 0..n {
                    let r = Rect {
                        x: rect.x + (first * n) as u32,
                        y: rect.y + (row * n + dy) as u32,
                        w: (count * n) as u32,
                        h: 1,
                    };
                    self.display_write_rect(index, r, out)?;
                }
            }
        }
        Ok(())
    }

    /// Makes everything drawn so far visible. A backend that draws straight
    /// to the panel keeps the default.
    fn display_present(&mut self, _index: u32) -> BoardResult<()> {
        Ok(())
    }

    /// The guest released display `index`. The picture stays.
    fn display_release(&mut self, _index: u32) {}

    /// Whether this firmware implements `wasmicon:device/touch`. Without it
    /// the touch imports do not link (docs/device-layer.md §6).
    fn touch_supported(&self) -> bool {
        false
    }

    /// Whether display `index` has a touch panel.
    fn touch_present(&self, _index: u32) -> bool {
        false
    }

    /// Brings the touch panel of display `index` up, at every guest `open`
    /// of it.
    fn touch_open(&mut self, _index: u32) -> BoardResult<()> {
        Ok(())
    }

    /// Reads the points touched now into `buf`, 4 bytes each (x, then y, u16
    /// high byte first, in panel pixels after rotation; `Hal` divides them by
    /// the scale), and returns how many it wrote. `buf` holds 1 to `MAX_TOUCH_POINTS` points.
    fn touch_read(&mut self, _index: u32, _buf: &mut [u8]) -> BoardResult<usize> {
        Err(ErrorCode::Unsupported)
    }

    /// The guest released the touch panel of display `index`.
    fn touch_release(&mut self, _index: u32) {}
}

/// Verdict of an asset's body CRC, taken at its first `open`
/// (docs/app-workflow.md §3.10).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Verified {
    Unchecked,
    Ok,
    Bad,
}

#[derive(Clone, Copy, Default)]
struct BlobSlot {
    open: bool,
    /// Index into the assets directory.
    entry: u8,
}

#[derive(Clone, Copy, Default)]
struct PinSlot {
    open: bool,
    index: u32,
}

#[derive(Clone, Copy, Default)]
struct BusSlot {
    open: bool,
    index: u32,
}

/// An open `display.screen`. The palette belongs to the handle: it is set by
/// `set-palette`, which also switches the screen to `indexed8`, and goes
/// with the handle at drop.
#[derive(Clone, Copy, Default)]
struct ScreenSlot {
    open: bool,
    index: u32,
    palette: Option<[u8; PALETTE]>,
}

/// Provides the HAL according to the generated import table.
pub struct Hal<B: Board> {
    board: B,
    trace_on: bool,
    pins: [PinSlot; MAX_PINS],
    i2c: [BusSlot; MAX_I2C],
    spi: [BusSlot; MAX_SPI],
    /// Wiring table (docs/app-workflow.md §3.9). `pin-by-role` answers from it.
    role_map: RoleMap,
    /// Whether each role in the table was handed out by `pin-by-role` (for the
    /// docs/abi-spec.md §9 normalization).
    handed: [bool; MAX_ROLES],
    scratch: [u8; SCRATCH],
    /// Assets directory (docs/app-workflow.md §3.10). `blob.open` looks names up here.
    assets: Directory,
    /// Each entry's body CRC verdict. A corrupt body stays `Bad` for the run,
    /// so it is read once, not on every `open`.
    verified: [Verified; MAX_ENTRIES],
    blobs: [BlobSlot; MAX_BLOBS],
    screens: [ScreenSlot; MAX_SCREENS],
    panels: [BusSlot; MAX_PANELS],
    /// The baud rate of the one `uart.port` (handle `UART_HANDLE`, always
    /// UART `UART_GUEST_INDEX`) while it is open, for the pause between the
    /// tries of a `read`; `None` while it is closed.
    uart_baud: Option<u32>,
    /// The pins of the guest's UART from the config slot (`with_uart`).
    uart1: Option<UartPins>,
    /// The display entry of the config slot (docs/device-layer.md §5.2). Its
    /// bus and pins belong to the backend, not the guest.
    display: Option<DisplayConfig>,
    /// The backend when the entry is an ILI9341 or an ST7789; otherwise the
    /// board's own.
    ili9341: Option<SpiPanel>,
    /// Panel pixels per guest pixel in each direction (docs/TODO.md §6-10):
    /// the display entry's `scale`, or what `with_scale` set for the host
    /// mock. Every display size, rectangle and touch point the guest sees
    /// is in guest pixels.
    scale: u32,
    /// The touch entry of the config slot (docs/device-layer.md §11.3). Its
    /// pins belong to the backend, as the display's do.
    touch: Option<TouchConfig>,
    /// The backend when the entry is an XPT2046 over the ILI9341; otherwise
    /// the board's own.
    xpt2046: Option<SpiTouch>,
}

impl<B: Board> Hal<B> {
    /// A `Hal` with no roles and no assets. The wiring table comes through
    /// `with_roles`, the assets directory through `with_assets`.
    #[must_use]
    pub fn new(board: B, trace_on: bool) -> Self {
        Hal {
            board,
            trace_on,
            pins: [PinSlot::default(); MAX_PINS],
            i2c: [BusSlot::default(); MAX_I2C],
            spi: [BusSlot::default(); MAX_SPI],
            role_map: RoleMap::EMPTY,
            handed: [false; MAX_ROLES],
            scratch: [0; SCRATCH],
            assets: Directory::EMPTY,
            verified: [Verified::Unchecked; MAX_ENTRIES],
            blobs: [BlobSlot::default(); MAX_BLOBS],
            screens: [ScreenSlot::default(); MAX_SCREENS],
            panels: [BusSlot::default(); MAX_PANELS],
            uart_baud: None,
            uart1: None,
            display: None,
            ili9341: None,
            scale: 1,
            touch: None,
            xpt2046: None,
        }
    }

    /// Sets the display entry: on a board what the firmware read from the
    /// config slot (docs/device-layer.md §5.2). An ILI9341 or ST7789 entry
    /// selects the backend in `ili9341`; any other entry, or none, leaves the
    /// display to the board (the host mock, the Tab5 panel). An entry whose
    /// backend this build leaves out selects none, so the guest's `open`
    /// is `unsupported` (`backends`).
    #[must_use]
    pub fn with_display(mut self, display: Option<DisplayConfig>) -> Self {
        self.display = display;
        self.ili9341 = match display {
            #[cfg(feature = "backend-ili9341")]
            Some(DisplayConfig::Ili9341 {
                spi,
                cs,
                dc,
                rst,
                rotation,
                ..
            }) => Some(ili9341::Ili9341::new(spi, cs, dc, rst, rotation)),
            #[cfg(feature = "backend-st7789")]
            Some(DisplayConfig::St7789 {
                spi,
                cs,
                dc,
                rst,
                bl,
                rotation,
                ..
            }) => Some(ili9341::Ili9341::st7789(spi, cs, dc, rst, bl, rotation)),
            _ => None,
        };
        // The firmware checked the entry at boot (`DisplayConfig::check`);
        // the clamp keeps a host-built entry from dividing by 0.
        self.scale = display.map_or(1, |d| d.scale().clamp(1, MAX_SCALE));
        self
    }

    /// Sets the scale of a display without an entry: the host mock
    /// (`wasmicon run --display-scale`). A board takes the entry's `scale`
    /// in `with_display`, so this comes after it. `scale` is clamped to 1 to
    /// `MAX_SCALE`; a remainder of the panel that it does not divide is out
    /// of reach.
    #[must_use]
    pub fn with_scale(mut self, scale: u32) -> Self {
        self.scale = scale.clamp(1, MAX_SCALE);
        self
    }

    /// Sets the touch entry: on a board what the firmware read from the config
    /// slot (docs/device-layer.md §11.3). An XPT2046 entry selects the backend
    /// in `xpt2046` on the bus of the ILI9341 that `with_display` set, so this
    /// comes after it; any other entry leaves touch to the board. Either way
    /// `Hal` keeps the guest off the entry's pins.
    #[must_use]
    pub fn with_touch(mut self, touch: Option<TouchConfig>) -> Self {
        self.touch = touch;
        self.xpt2046 = match (touch, self.display) {
            #[cfg(feature = "backend-ili9341")]
            (
                Some(TouchConfig::Xpt2046 {
                    cs,
                    irq,
                    x_min,
                    x_max,
                    y_min,
                    y_max,
                }),
                Some(DisplayConfig::Ili9341 { spi, rotation, .. }),
            ) => Some(xpt2046::Xpt2046::new(
                spi,
                cs,
                irq,
                xpt2046::Calibration {
                    x_min,
                    x_max,
                    y_min,
                    y_max,
                },
                rotation,
            )),
            _ => None,
        };
        self
    }

    /// Sets the pins of the guest's UART: what the firmware read from the
    /// config slot (`roles::Wiring::uart1`, checked by `roles::Limits::settle`).
    /// Without them `open(1, ...)` is `unsupported` on a board whose UART
    /// needs pins (`Board::uart_needs_pins`).
    #[must_use]
    pub fn with_uart(mut self, pins: Option<UartPins>) -> Self {
        self.uart1 = pins;
        self
    }

    /// Sets the wiring table: on a board what the firmware read from the config
    /// slot, on the host the mock table in the profile (docs/app-workflow.md §3.9).
    #[must_use]
    pub fn with_roles(mut self, map: RoleMap) -> Self {
        self.role_map = map;
        self.handed = [false; MAX_ROLES];
        self
    }

    /// Sets the assets directory: on a board what the firmware read from the
    /// assets slot, on the host the image built from the `[assets]` table
    /// (docs/app-workflow.md §3.10). Forgets the body verdicts and closes
    /// every blob.
    #[must_use]
    pub fn with_assets(mut self, dir: Directory) -> Self {
        self.assets = dir;
        self.verified = [Verified::Unchecked; MAX_ENTRIES];
        self.blobs = [BlobSlot::default(); MAX_BLOBS];
        self
    }

    /// The board. Used by the port for cleanup.
    pub fn board_mut(&mut self) -> &mut B {
        &mut self.board
    }

    /// Drops every handle that is still open (docs/abi-spec.md §5.2).
    ///
    /// That section says the host drops all remaining handles when `run`
    /// returns. If the guest released them itself (`Drop` in the Rust
    /// bindings, an explicit `drop` in the AS version) this does nothing. It
    /// cleans up after a trap, and after a guest written without the bindings
    /// forgot to release.
    ///
    /// Without this cleanup the next app hits `busy` on `open` of the same pin
    /// or bus (docs/app-workflow.md §3.2).
    ///
    /// No trace line is emitted: this is not a guest host call, and a line
    /// here would change the recorded traces (docs/verification-report.md §6, §7).
    ///
    /// The release order is fixed: ascending handle, gpio then i2c then spi,
    /// then the blobs (which hold no peripheral, so the board is not told),
    /// then the screens, then the touch panels, then the UART. A per-port
    /// order would create a difference between boards that the trace does
    /// not show.
    ///
    /// The record of handed-out roles (`handed`) is not cleared here. It is
    /// not a handle but state for the docs/abi-spec.md §9 normalization, and
    /// outside the scope of the handle cleanup. A loader that reuses one `Hal`
    /// must clear it separately: carried over, a number the next app
    /// hard-codes that happens to match a role of the previous app would
    /// print as `role:` and change the trace. That is the "rebuild arena /
    /// `Hal` / role table per cycle" item in docs/TODO.md §5; today every
    /// port creates `Hal` once.
    pub fn release_all(&mut self) {
        // The board and the slots are separate fields, so they are borrowed separately.
        let board = &mut self.board;
        for slot in &mut self.pins {
            if slot.open {
                board.gpio_release(slot.index);
                *slot = PinSlot::default();
            }
        }
        for slot in &mut self.i2c {
            if slot.open {
                board.i2c_close(slot.index);
                *slot = BusSlot::default();
            }
        }
        for slot in &mut self.spi {
            if slot.open {
                board.spi_close(slot.index);
                *slot = BusSlot::default();
            }
        }
        // The body verdicts (`verified`) stay, like `handed`: they describe
        // the slot, not a handle.
        for slot in &mut self.blobs {
            *slot = BlobSlot::default();
        }
        for slot in &mut self.screens {
            if slot.open {
                // The ILI9341 backend keeps its bus and pins for the next app.
                if self.ili9341.is_none() {
                    board.display_release(slot.index);
                }
                *slot = ScreenSlot::default();
            }
        }
        for slot in &mut self.panels {
            if slot.open {
                if self.xpt2046.is_none() {
                    board.touch_release(slot.index);
                }
                *slot = BusSlot::default();
            }
        }
        if self.uart_baud.take().is_some() {
            board.uart_close(UART_GUEST_INDEX);
        }
        // The app is over, so nothing reads the console any more: drop input
        // again, or a terminal still typing into the board would stall
        // (docs/console-proposal.md §5).
        board.console_release_input();
    }

    /// The UART behind an open port handle.
    fn uart(&self, handle: u64) -> core::result::Result<u32, u32> {
        // The only valid handle is `UART_HANDLE`, the one slot.
        slot_of(handle, UART_HANDLE as usize)?;
        if self.uart_baud.is_some() {
            Ok(UART_GUEST_INDEX)
        } else {
            Err(ErrorCode::InvalidHandle.status())
        }
    }

    /// Waits for `len` bytes of UART `index` until `timeout_ms` has passed
    /// and puts them in `scratch[..len]` (wit/uart.wit `read`).
    ///
    /// The deadline is taken before the first attempt, and a last attempt is
    /// made once it has passed, so `timeout_ms = 0` takes bytes that are
    /// already buffered, and a read never gives up on bytes that arrived
    /// just before its deadline.
    ///
    /// Between two attempts the board moves its background work on (`poll`)
    /// and sleeps `pause_us`, no further than the deadline: an attempt costs
    /// the ESP32-P4 a cache invalidation over the whole descriptor list, and
    /// no byte can arrive sooner than one frame after the last one.
    fn uart_read(
        &mut self,
        index: u32,
        len: usize,
        timeout_ms: u32,
        pause_us: u32,
    ) -> BoardResult<()> {
        self.wait_take(len, timeout_ms, pause_us, |board, buf| {
            board.uart_take(index, buf)
        })
    }

    /// The loop of `uart_read`, shared with `console.read`: tries `take` on
    /// `scratch[..len]` until it reports the bytes taken or the deadline
    /// passes.
    fn wait_take(
        &mut self,
        len: usize,
        timeout_ms: u32,
        pause_us: u32,
        mut take: impl FnMut(&mut B, &mut [u8]) -> BoardResult<UartTake>,
    ) -> BoardResult<()> {
        let deadline = self
            .board
            .now_us()
            .saturating_add(u64::from(timeout_ms) * 1000);
        loop {
            let expired = self.board.now_us() >= deadline;
            match take(&mut self.board, &mut self.scratch[..len])? {
                UartTake::Taken => return Ok(()),
                UartTake::Never => return Err(ErrorCode::Timeout),
                UartTake::Waiting if expired => return Err(ErrorCode::Timeout),
                UartTake::Waiting => {
                    self.board.poll();
                    let left = deadline.saturating_sub(self.board.now_us());
                    let pause = u64::from(pause_us).min(left);
                    if pause > 0 {
                        // `pause` is at most `pause_us`, so it fits.
                        self.board.sleep_us(pause as u32);
                    }
                }
            }
        }
    }

    /// The open display behind a screen handle.
    fn screen(&self, handle: u64) -> core::result::Result<u32, u32> {
        let i = slot_of(handle, MAX_SCREENS)?;
        if self.screens[i].open {
            Ok(self.screens[i].index)
        } else {
            Err(ErrorCode::InvalidHandle.status())
        }
    }

    /// The palette of an open screen in `indexed8`; `None` for an `rgb565`
    /// screen or an invalid handle.
    fn palette(&self, handle: u64) -> Option<&[u8; PALETTE]> {
        let index = self.screen(handle).ok()?;
        self.screens[index as usize].palette.as_ref()
    }

    /// The display behind an open touch panel handle.
    fn panel(&self, handle: u64) -> core::result::Result<u32, u32> {
        let i = slot_of(handle, MAX_PANELS)?;
        if self.panels[i].open {
            Ok(self.panels[i].index)
        } else {
            Err(ErrorCode::InvalidHandle.status())
        }
    }

    /// Size of display `index` in panel pixels, from the ILI9341 backend or
    /// the board.
    fn panel_size(&self, index: u32) -> Option<(u32, u32)> {
        match &self.ili9341 {
            Some(d) if index == 0 => Some(d.size()),
            Some(_) => None,
            None => self.board.display_size(index),
        }
    }

    /// Size of display `index` as the guest sees it, in guest pixels.
    fn display_size(&self, index: u32) -> Option<(u32, u32)> {
        let (w, h) = self.panel_size(index)?;
        Some((w / self.scale, h / self.scale))
    }

    /// A rectangle in guest pixels as the panel pixels it covers.
    fn on_panel(&self, r: Rect) -> Rect {
        // `rect` checked it against `display_size`, so the products stay
        // within the panel.
        let n = self.scale;
        Rect {
            x: r.x * n,
            y: r.y * n,
            w: r.w * n,
            h: r.h * n,
        }
    }

    /// Whether the display or touch backend owns GPIO `index`: the guest may
    /// not open it.
    fn display_pin(&self, index: u32) -> bool {
        self.display.is_some_and(|d| d.owns(index)) || self.touch.is_some_and(|t| t.owns(index))
    }

    /// Whether the guest's UART owns GPIO `index` (`Wiring::uart1`): as for a
    /// display pin, the guest may not open it as a GPIO, whether or not the
    /// UART is open, so a pin never has two owners.
    fn uart_pin(&self, index: u32) -> bool {
        self.uart1.is_some_and(|u| u.owns(index))
    }

    /// Checks `x, y, w, h` against display `index`: non-empty and inside.
    fn rect(&self, index: u32, args: &[u64]) -> core::result::Result<Rect, u32> {
        let bad = ErrorCode::InvalidArgument.status();
        let (width, height) = self.display_size(index).ok_or(bad)?;
        let r = Rect {
            x: args[0] as u32,
            y: args[1] as u32,
            w: args[2] as u32,
            h: args[3] as u32,
        };
        let fits =
            |at: u32, len: u32, max: u32| len > 0 && at.checked_add(len).is_some_and(|e| e <= max);
        if fits(r.x, r.w, width) && fits(r.y, r.h, height) {
            Ok(r)
        } else {
            Err(bad)
        }
    }

    /// Hands `write-rect`'s pixels for the guest rectangle `r` on display
    /// `index` to the backend: as they are when the panel takes them (RGB565
    /// at 1x), else expanded through the screen's palette and the scale.
    fn write_pixels(&mut self, index: u32, r: Rect, pixels: &[u8]) -> BoardResult<()> {
        let (n, at) = (self.scale, self.on_panel(r));
        // Borrowed in place: the backends below are other fields.
        let src = match &self.screens[index as usize].palette {
            Some(p) => Pixels::Indexed(pixels, p),
            None => Pixels::Rgb565(pixels),
        };
        match (&mut self.ili9341, src, n) {
            (Some(d), Pixels::Rgb565(p), 1) => d.write_rect(&mut self.board, at, p),
            (None, Pixels::Rgb565(p), 1) => self.board.display_write_rect(index, at, p),
            (Some(d), src, n) => d.write_expanded(&mut self.board, at, src, n),
            (None, src, n) => self.board.display_write_expanded(index, at, src, n),
        }
    }

    /// The body check at an asset's first `open` (docs/app-workflow.md §3.10).
    ///
    /// A wrong CRC marks the entry bad for the rest of the run, so a corrupt
    /// 4 MiB body is read once, not on every `open`. A read failure leaves it
    /// unchecked: that is the board, not the data.
    fn verify_asset(&mut self, i: usize) -> BoardResult<()> {
        match self.verified[i] {
            Verified::Ok => Ok(()),
            Verified::Bad => Err(ErrorCode::Io),
            Verified::Unchecked => {
                let e = *self.assets.entry(i);
                let crc = self.board.assets_crc32(e.offset, e.len)?;
                if crc == e.crc {
                    self.verified[i] = Verified::Ok;
                    Ok(())
                } else {
                    self.verified[i] = Verified::Bad;
                    Err(ErrorCode::Io)
                }
            }
        }
    }

    /// docs/abi-spec.md §9: a GPIO number handed out by role is printed as the
    /// role name, not the number.
    ///
    /// Only the number is available to decide, so a number the guest
    /// hard-codes that matches a role assignment prints as the role name too;
    /// that section states this assumption explicitly.
    ///
    /// Only handed-out roles are replaced. A number that is in the table but
    /// was never looked up through `pin-by-role` prints as a raw number, so
    /// changing the table does not change the trace of an app that uses no
    /// roles. The table never maps two roles to one number (`RoleMap::insert`
    /// rejects it), so at most one entry matches.
    fn write_pin(&self, out: &mut Buf<'_>, index: u32) {
        for i in 0..self.role_map.len() {
            if self.handed[i] && self.role_map.pin(i) == index {
                out.str("role:");
                out.bytes(self.role_map.name(i));
                return;
            }
        }
        out.u32(index);
    }
}

/// Converts a handle (1-based) to an array index. 0 is invalid (docs/abi-spec.md §5.1).
fn slot_of(handle: u64, len: usize) -> core::result::Result<usize, u32> {
    let h = handle as u32;
    if h == 0 || h as usize > len {
        return Err(ErrorCode::InvalidHandle.status());
    }
    Ok(h as usize - 1)
}

fn guest_slice(mem: &[u8], ptr: u64, len: u64) -> Result<&[u8]> {
    let a = ptr as u32 as usize;
    let b = len as u32 as usize;
    mem.get(
        a..a.checked_add(b)
            .ok_or(Error::Trap(Trap::MemoryOutOfBounds))?,
    )
    .ok_or(Error::Trap(Trap::MemoryOutOfBounds))
}

fn put_u32(mem: &mut [u8], ptr: u64, v: u32) -> Result<()> {
    let a = ptr as u32 as usize;
    let s = mem
        .get_mut(
            a..a.checked_add(4)
                .ok_or(Error::Trap(Trap::MemoryOutOfBounds))?,
        )
        .ok_or(Error::Trap(Trap::MemoryOutOfBounds))?;
    s.copy_from_slice(&v.to_le_bytes());
    Ok(())
}

/// CRC-32 (IEEE). Used for long `list<u8>` values in traces (docs/abi-spec.md §9)
/// and for the slot check (`slot`).
#[must_use]
pub fn crc32(data: &[u8]) -> u32 {
    crc32_end(crc32_update(CRC32_INIT, data))
}

/// Initial value for an incremental computation.
///
/// Needed when the data cannot be passed at once. ESP32-S3 cannot read the
/// slot in one go (`esp-storage` reads it in small buffers), so checking the
/// CRC without using the arena needs this form (`pick_guest` in
/// `ports/esp32s3/src/main.rs`).
pub const CRC32_INIT: u32 = 0xffff_ffff;

/// The CRC of each byte value, eight bit steps at a time, so `crc32_update`
/// does one lookup per byte instead of eight steps: the asset body check
/// covers megabytes at an asset's first `open`
/// (docs/verification-report.md §35). Built at compile time: 1 KiB of
/// read-only data, no RAM.
const CRC32_TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u32;
        let mut i = 0;
        while i < 8 {
            let mask = (c & 1).wrapping_neg();
            c = (c >> 1) ^ (0xedb8_8320 & mask);
            i += 1;
        }
        t[n] = c;
        n += 1;
    }
    t
};

/// Feeds more data. After all of `data` has been passed in order, finish with `crc32_end`.
#[must_use]
pub fn crc32_update(mut crc: u32, data: &[u8]) -> u32 {
    for &b in data {
        crc = (crc >> 8) ^ CRC32_TABLE[((crc ^ u32::from(b)) & 0xff) as usize];
    }
    crc
}

/// Finishes the computation.
#[must_use]
pub fn crc32_end(crc: u32) -> u32 {
    !crc
}

/// Guest pixels as `write-rect` received them, before the host expands them
/// for the panel.
#[derive(Clone, Copy)]
pub enum Pixels<'a> {
    /// RGB565, two bytes each, high byte first.
    Rgb565(&'a [u8]),
    /// Palette indices, one byte each, and the palette they index.
    Indexed(&'a [u8], &'a [u8; PALETTE]),
}

impl Pixels<'_> {
    /// Writes guest pixels from `first` on into `out` as RGB565, high byte
    /// first, each repeated `scale` times: `out.len() / (2 * scale)` of them.
    pub fn expand(&self, first: usize, scale: usize, out: &mut [u8]) {
        for (i, run) in (first..).zip(out.chunks_exact_mut(2 * scale)) {
            let color = match *self {
                Pixels::Rgb565(p) => [p[2 * i], p[2 * i + 1]],
                Pixels::Indexed(p, palette) => palette_color(palette, p[i]).to_be_bytes(),
            };
            for px in run.chunks_exact_mut(2) {
                px.copy_from_slice(&color);
            }
        }
    }
}

/// The RGB565 color of `index` in a palette of high-byte-first pairs.
fn palette_color(palette: &[u8; PALETTE], index: u8) -> u16 {
    let i = 2 * usize::from(index);
    u16::from_be_bytes([palette[i], palette[i + 1]])
}

/// The `list<u8>` notation of docs/abi-spec.md §9: beyond 32 bytes, the first
/// 16 bytes plus a CRC-32. Used both for arguments and for the bytes a read
/// received (`data=` in the result).
fn write_bytes(out: &mut Buf<'_>, data: &[u8]) {
    if !out.is_on() {
        return;
    }
    out.str("0x");
    if data.len() <= TRACE_BYTES_IN_FULL {
        for &b in data {
            out.hex(u32::from(b), 2);
        }
    } else {
        for &b in &data[..16] {
            out.hex(u32::from(b), 2);
        }
        out.str("..len=");
        out.u32(data.len() as u32);
        out.str(" crc32=");
        out.hex(crc32(data), 8);
    }
}

/// The longest escaped `console.write` text traced whole; a longer one is
/// cut to `CONSOLE_TRACE_HEAD` bytes and a length and CRC-32, so the line
/// fits `LINE` on every board instead of being cut where the buffer ends.
pub const CONSOLE_TRACE_FULL: usize = 120;

/// The bytes of a long `console.write` traced before its length and CRC.
pub const CONSOLE_TRACE_HEAD: usize = 31;

// The folded form: two quotes, at most 4 characters a byte, and
// `..len=<10 digits> crc32=<8>` (`..len=` 6, ` crc32=` 7: 31).
const _: () = assert!(
    CONSOLE_TRACE_FULL + 2 <= LINE && 2 + 4 * CONSOLE_TRACE_HEAD + 31 <= LINE,
    "a console.write trace argument must fit LINE"
);

/// Length of `data` as `Buf::escaped` writes it.
fn escaped_len(data: &[u8]) -> usize {
    data.iter()
        .map(|&b| match b {
            b'\n' | b'\r' | b'\t' | b'"' | b'\\' => 2,
            0x20..=0x7e => 1,
            _ => 4,
        })
        .sum()
}

/// The `data` of `console.write` as escaped text (docs/abi-spec.md §9):
/// whole when its escaped form is at most `CONSOLE_TRACE_FULL` characters,
/// otherwise its first `CONSOLE_TRACE_HEAD` bytes, then `..len=<n>
/// crc32=<hex>` after the closing quote, as `write_bytes` folds a long list.
fn write_console_text(out: &mut Buf<'_>, data: &[u8]) {
    if !out.is_on() {
        return;
    }
    out.byte(b'"');
    if escaped_len(data) <= CONSOLE_TRACE_FULL {
        out.escaped(data);
        out.byte(b'"');
    } else {
        // Fewer than `CONSOLE_TRACE_HEAD` bytes can escape past the limit too
        // (30 control or non-ASCII bytes and a line end).
        out.escaped(&data[..data.len().min(CONSOLE_TRACE_HEAD)]);
        out.str("\"..len=");
        out.u32(data.len() as u32);
        out.str(" crc32=");
        out.hex(crc32(data), 8);
    }
}

impl<B: Board> Resolver for Hal<B> {
    fn resolve(&mut self, module: &str, name: &str, ty: &ExternType<'_>) -> Option<Extern> {
        // AssemblyScript's env.abort is the one import outside world app
        // (docs/decisions.md P-02).
        if (module, name) == AS_ABORT {
            return Some(Extern::Func(HOST_ENV_ABORT));
        }
        let ExternType::Func(ft) = ty else {
            return None;
        };
        // Exact match of module + name + sig against the generated table
        // (docs/abi-spec.md §6.4).
        let desc = generated::resolve(module, name)?;
        if !ft.sig_matches(desc.sig) {
            return None;
        }
        // A device interface the firmware lacks is a link error: the app is
        // refused at instantiate instead of running half-way
        // (docs/device-layer.md §6).
        if desc.module.starts_with("wasmicon:device/display@") && !self.board.display_supported() {
            return None;
        }
        if desc.module.starts_with("wasmicon:device/touch@") && !self.board.touch_supported() {
            return None;
        }
        // Input is kept only for an app that can read it, so a terminal
        // typing into any other app never stalls (docs/console-proposal.md §5).
        if desc.host_fn == HostFn::ConsoleRead {
            self.board.console_keep_input();
        }
        Some(Extern::Func(u32::from(desc.host_fn.index())))
    }

    #[allow(clippy::too_many_lines)]
    fn call(&mut self, host: u32, args: &[u64], results: &mut [u64], mem: &mut [u8]) -> Result<()> {
        if host == HOST_ENV_ABORT {
            return Err(Error::Trap(Trap::UnreachableHostCall));
        }
        let f =
            HostFn::from_index(host as u16).ok_or(Error::Unlinkable("unknown host function"))?;
        let desc = &generated::IMPORTS[host as usize];

        let mut argbuf = [0u8; LINE];
        let mut outbuf = [0u8; LINE];
        // No formatting while tracing is off. Formatting and discarding on every
        // call used to cost a little over 20% of run time in a host profile, all
        // of it the CRC-32 of `spi.write` (docs/TODO.md §4).
        let (mut a, mut o) = if self.trace_on {
            (Buf::new(&mut argbuf), Buf::new(&mut outbuf))
        } else {
            (Buf::off(&mut argbuf), Buf::off(&mut outbuf))
        };
        let mut status: u32 = 0;
        let mut result64: u64 = 0;

        match f {
            HostFn::DisplayScreenOpen => {
                let index = args[0] as u32;
                a.u32(index);
                let have = (index as usize) < MAX_SCREENS && self.display_size(index).is_some();
                status = if !have {
                    ErrorCode::Unsupported.status()
                } else if self.screens[index as usize].open {
                    ErrorCode::Busy.status()
                } else if let Err(e) = match &mut self.ili9341 {
                    // The panel is brought up at the first open, not at boot:
                    // a firmware that runs no display app leaves the bus alone.
                    Some(d) => d.init(&mut self.board),
                    None => self.board.display_open(index),
                } {
                    e.status()
                } else {
                    self.screens[index as usize] = ScreenSlot {
                        open: true,
                        index,
                        palette: None,
                    };
                    let handle = index + 1;
                    put_u32(mem, args[1], handle)?;
                    o.u32(handle);
                    0
                };
            }
            // No `result`, so no error path: an invalid handle reads as 0
            // (wit-device/display.wit). The value is traced as the status.
            HostFn::DisplayScreenWidth | HostFn::DisplayScreenHeight => {
                a.u64(args[0]);
                let size = self.screen(args[0]).ok().and_then(|i| self.display_size(i));
                status = match (size, f) {
                    (Some((w, _)), HostFn::DisplayScreenWidth) => w,
                    (Some((_, h)), _) => h,
                    (None, _) => 0,
                };
            }
            HostFn::DisplayScreenFormat => {
                a.u64(args[0]);
                // An invalid handle reads as `rgb565` (wit-device/display.wit).
                status = match self.palette(args[0]) {
                    Some(_) => PixelFormat::Indexed8 as u32,
                    None => PixelFormat::Rgb565 as u32,
                };
            }
            HostFn::DisplayScreenFillRect => {
                a.u64(args[0]);
                for v in &args[1..6] {
                    a.str(", ");
                    a.u64(*v);
                }
                let color = args[5] as u32;
                // In `indexed8` the color is an index, looked up here so the
                // backends only ever fill with RGB565.
                let color = match self.palette(args[0]) {
                    None if color > 0xffff => None,
                    None => Some(color as u16),
                    Some(_) if color > 0xff => None,
                    Some(p) => Some(palette_color(p, color as u8)),
                };
                status = match self.screen(args[0]) {
                    Err(e) => e,
                    Ok(index) => match self.rect(index, &args[1..5]) {
                        Err(e) => e,
                        Ok(r) => match (color, self.on_panel(r)) {
                            (None, _) => ErrorCode::InvalidArgument.status(),
                            (Some(c), at) => match match &mut self.ili9341 {
                                Some(d) => d.fill_rect(&mut self.board, at, c),
                                None => self.board.display_fill_rect(index, at, c),
                            } {
                                Ok(()) => 0,
                                Err(e) => e.status(),
                            },
                        },
                    },
                };
            }
            HostFn::DisplayScreenWriteRect => {
                let pixels = guest_slice(mem, args[5], args[6])?;
                // docs/abi-spec.md §9: the pixels are traced as a CRC-32 only,
                // as for spi.write.
                a.u64(args[0]);
                for v in &args[1..5] {
                    a.str(", ");
                    a.u64(*v);
                }
                a.str(", crc32=");
                if a.is_on() {
                    a.hex(crc32(pixels), 8);
                }
                let bytes_per_pixel = if self.palette(args[0]).is_some() {
                    1
                } else {
                    2
                };
                status = match self.screen(args[0]) {
                    Err(e) => e,
                    Ok(index) => match self.rect(index, &args[1..5]) {
                        Err(e) => e,
                        Ok(r)
                            if (r.w as usize) * (r.h as usize) * bytes_per_pixel
                                != pixels.len() =>
                        {
                            ErrorCode::InvalidArgument.status()
                        }
                        Ok(r) => match self.write_pixels(index, r, pixels) {
                            Ok(()) => 0,
                            Err(e) => e.status(),
                        },
                    },
                };
            }
            HostFn::DisplayScreenSetPalette => {
                let colors = guest_slice(mem, args[1], args[2])?;
                a.u64(args[0]);
                a.str(", ");
                write_bytes(&mut a, colors);
                status = match self.screen(args[0]) {
                    Err(e) => e,
                    Ok(index) => match <[u8; PALETTE]>::try_from(colors) {
                        Err(_) => ErrorCode::InvalidArgument.status(),
                        Ok(p) => {
                            self.screens[index as usize].palette = Some(p);
                            0
                        }
                    },
                };
            }
            HostFn::DisplayScreenPresent => {
                a.u64(args[0]);
                status = match self.screen(args[0]) {
                    Err(e) => e,
                    // The ILI9341 draws straight to the panel.
                    Ok(_) if self.ili9341.is_some() => 0,
                    Ok(index) => match self.board.display_present(index) {
                        Ok(()) => 0,
                        Err(e) => e.status(),
                    },
                };
            }
            HostFn::TouchPanelOpen => {
                let index = args[0] as u32;
                a.u32(index);
                let have = (index as usize) < MAX_PANELS
                    && match self.xpt2046 {
                        Some(_) => index == 0,
                        None => self.board.touch_present(index),
                    };
                status = if !have {
                    ErrorCode::Unsupported.status()
                } else if self.panels[index as usize].open {
                    ErrorCode::Busy.status()
                } else if let Err(e) = match (&mut self.xpt2046, &mut self.ili9341) {
                    // The bus is the panel's: it comes up first, even if the
                    // guest has not opened the display.
                    (Some(t), Some(d)) => d
                        .init(&mut self.board)
                        .and_then(|()| t.init(&mut self.board)),
                    _ => self.board.touch_open(index),
                } {
                    e.status()
                } else {
                    self.panels[index as usize] = BusSlot { open: true, index };
                    let handle = index + 1;
                    put_u32(mem, args[1], handle)?;
                    o.u32(handle);
                    0
                };
            }
            HostFn::TouchPanelRead => {
                let max = args[1] as u32;
                let cap = args[3] as u32;
                a.u64(args[0]);
                a.str(", ");
                a.u32(max);
                status = match self.panel(args[0]) {
                    Err(e) => e,
                    // docs/abi-spec.md §4.4: the requested length must fit `cap`.
                    Ok(_) if max == 0 || max.checked_mul(4).is_none_or(|n| n > cap) => {
                        ErrorCode::InvalidArgument.status()
                    }
                    Ok(index) => {
                        // docs/abi-spec.md §4.4: `[buf, buf+cap)` lies in memory.
                        // Checked before the read, as how much it writes
                        // depends on the finger.
                        guest_slice(mem, args[2], u64::from(cap))?;
                        // "At most `max-points`": the port's own limit may be lower.
                        let want = 4 * (max as usize).min(MAX_TOUCH_POINTS);
                        let buf = &mut self.scratch[..want];
                        let read = match &mut self.xpt2046 {
                            Some(t) => t.read(&mut self.board, buf),
                            None => self.board.touch_read(index, buf),
                        };
                        match read {
                            Ok(n) if n <= want / 4 => {
                                let got = n * 4;
                                // The backends report panel pixels; the guest
                                // works in guest pixels (docs/TODO.md §6-10).
                                if self.scale > 1 {
                                    for v in self.scratch[..got].chunks_exact_mut(2) {
                                        let p = u32::from(u16::from_be_bytes([v[0], v[1]]));
                                        v.copy_from_slice(&((p / self.scale) as u16).to_be_bytes());
                                    }
                                }
                                let dst = args[2] as u32 as usize;
                                let end = dst
                                    .checked_add(got)
                                    .ok_or(Error::Trap(Trap::MemoryOutOfBounds))?;
                                mem.get_mut(dst..end)
                                    .ok_or(Error::Trap(Trap::MemoryOutOfBounds))?
                                    .copy_from_slice(&self.scratch[..got]);
                                put_u32(mem, args[4], got as u32)?;
                                o.str("len=");
                                o.u32(got as u32);
                                o.str(" data=");
                                write_bytes(&mut o, &self.scratch[..got]);
                                0
                            }
                            // A backend that reports more points than `buf` holds is broken.
                            Ok(_) => ErrorCode::Io.status(),
                            Err(e) => e.status(),
                        }
                    }
                };
            }
            HostFn::TouchPanelDrop => {
                a.u64(args[0]);
                if let Ok(index) = self.panel(args[0]) {
                    if self.xpt2046.is_none() {
                        self.board.touch_release(index);
                    }
                    self.panels[index as usize] = BusSlot::default();
                }
            }
            HostFn::DisplayScreenDrop => {
                a.u64(args[0]);
                if let Ok(index) = self.screen(args[0]) {
                    if self.ili9341.is_none() {
                        self.board.display_release(index);
                    }
                    self.screens[index as usize] = ScreenSlot::default();
                }
            }

            HostFn::BoardPinByRole => {
                let role = guest_slice(mem, args[0], args[1])?;
                a.byte(b'"');
                a.escaped(role);
                a.byte(b'"');
                match self.role_map.find(role) {
                    Some(i) => {
                        let index = self.role_map.pin(i);
                        put_u32(mem, args[2], index)?;
                        self.handed[i] = true;
                        self.write_pin(&mut o, index);
                    }
                    None => status = ErrorCode::Unsupported.status(),
                }
            }

            HostFn::GpioPinOpen => {
                let index = args[0] as u32;
                let mode = args[1] as u32;
                self.write_pin(&mut a, index);
                a.str(", ");
                a.u32(mode);
                let slot = self.pins.iter().position(|p| !p.open);
                let taken = self.pins.iter().any(|p| p.open && p.index == index);
                status = if index >= self.board.gpio_count()
                    || mode >= PinMode::COUNT
                    || self.board.gpio_reserved(index)
                    || self.display_pin(index)
                    || self.uart_pin(index)
                {
                    ErrorCode::InvalidArgument.status()
                } else if taken {
                    ErrorCode::Busy.status()
                } else if let Some(slot) = slot {
                    let m = PinMode::from_u32(mode).ok_or(Error::Invalid("bad mode"))?;
                    match self.board.gpio_configure(index, m) {
                        Ok(()) => {
                            self.pins[slot] = PinSlot { open: true, index };
                            let handle = slot as u32 + 1;
                            put_u32(mem, args[2], handle)?;
                            o.u32(handle);
                            0
                        }
                        Err(e) => e.status(),
                    }
                } else {
                    ErrorCode::OutOfMemory.status()
                };
            }
            HostFn::GpioPinSetMode => {
                let mode = args[1] as u32;
                a.u64(args[0]);
                a.str(", ");
                a.u32(mode);
                status = match slot_of(args[0], MAX_PINS) {
                    Err(e) => e,
                    Ok(i) if !self.pins[i].open => ErrorCode::InvalidHandle.status(),
                    Ok(_) if mode >= PinMode::COUNT => ErrorCode::InvalidArgument.status(),
                    Ok(i) => {
                        let index = self.pins[i].index;
                        let m = PinMode::from_u32(mode).ok_or(Error::Invalid("bad mode"))?;
                        match self.board.gpio_configure(index, m) {
                            Ok(()) => 0,
                            Err(e) => e.status(),
                        }
                    }
                };
            }
            HostFn::GpioPinRead => {
                a.u64(args[0]);
                status = match slot_of(args[0], MAX_PINS) {
                    Err(e) => e,
                    Ok(i) if !self.pins[i].open => ErrorCode::InvalidHandle.status(),
                    Ok(i) => {
                        let index = self.pins[i].index;
                        match self.board.gpio_read(index) {
                            Ok(level) => {
                                put_u32(mem, args[1], level as u32)?;
                                o.u32(level as u32);
                                0
                            }
                            Err(e) => e.status(),
                        }
                    }
                };
            }
            HostFn::GpioPinWrite => {
                let level = args[1] as u32;
                a.u64(args[0]);
                a.str(", ");
                a.u32(level);
                status = match slot_of(args[0], MAX_PINS) {
                    Err(e) => e,
                    Ok(i) if !self.pins[i].open => ErrorCode::InvalidHandle.status(),
                    Ok(_) if level >= Level::COUNT => ErrorCode::InvalidArgument.status(),
                    Ok(i) => {
                        let index = self.pins[i].index;
                        let l = Level::from_u32(level).ok_or(Error::Invalid("bad level"))?;
                        match self.board.gpio_write(index, l) {
                            Ok(()) => 0,
                            Err(e) => e.status(),
                        }
                    }
                };
            }
            HostFn::GpioPinToggle => {
                a.u64(args[0]);
                status = match slot_of(args[0], MAX_PINS) {
                    Err(e) => e,
                    Ok(i) if !self.pins[i].open => ErrorCode::InvalidHandle.status(),
                    Ok(i) => {
                        let index = self.pins[i].index;
                        match self.board.gpio_read(index) {
                            Ok(level) => {
                                let next = if level == Level::Low {
                                    Level::High
                                } else {
                                    Level::Low
                                };
                                match self.board.gpio_write(index, next) {
                                    Ok(()) => 0,
                                    Err(e) => e.status(),
                                }
                            }
                            Err(e) => e.status(),
                        }
                    }
                };
            }
            HostFn::GpioPinDrop => {
                a.u64(args[0]);
                if let Ok(i) = slot_of(args[0], MAX_PINS)
                    && self.pins[i].open
                {
                    let index = self.pins[i].index;
                    self.board.gpio_release(index);
                    self.pins[i] = PinSlot::default();
                }
            }

            HostFn::I2cBusOpen => {
                let index = args[0] as u32;
                let speed = args[1] as u32;
                a.u32(index);
                a.str(", ");
                a.u32(speed);
                status = if index as usize >= MAX_I2C || speed >= Speed::COUNT {
                    ErrorCode::InvalidArgument.status()
                } else if self.i2c[index as usize].open {
                    ErrorCode::Busy.status()
                } else {
                    let s = Speed::from_u32(speed).ok_or(Error::Invalid("bad speed"))?;
                    match self.board.i2c_open(index, s) {
                        Ok(()) => {
                            self.i2c[index as usize] = BusSlot { open: true, index };
                            let handle = index + 1;
                            put_u32(mem, args[2], handle)?;
                            o.u32(handle);
                            0
                        }
                        Err(e) => e.status(),
                    }
                };
            }
            HostFn::I2cBusWrite => {
                let data = guest_slice(mem, args[2], args[3])?;
                a.u64(args[0]);
                a.str(", ");
                a.u64(args[1]);
                a.str(", ");
                write_bytes(&mut a, data);
                let n = data.len();
                status = match slot_of(args[0], MAX_I2C) {
                    Err(e) => e,
                    Ok(i) if !self.i2c[i].open => ErrorCode::InvalidHandle.status(),
                    Ok(_) if n == 0 => ErrorCode::InvalidArgument.status(),
                    Ok(i) => {
                        let index = self.i2c[i].index;
                        let addr = args[1] as u16;
                        // data is only read from guest memory, so it is not copied.
                        let data = guest_slice(mem, args[2], args[3])?;
                        match self.board.i2c_write(index, addr, data) {
                            Ok(()) => 0,
                            Err(e) => e.status(),
                        }
                    }
                };
            }
            HostFn::I2cBusRead => {
                let want = args[2] as u32 as usize;
                let cap = args[4] as u32 as usize;
                a.u64(args[0]);
                a.str(", ");
                a.u64(args[1]);
                a.str(", ");
                a.u32(want as u32);
                status = match slot_of(args[0], MAX_I2C) {
                    Err(e) => e,
                    Ok(i) if !self.i2c[i].open => ErrorCode::InvalidHandle.status(),
                    Ok(_) if want == 0 || want > cap => ErrorCode::InvalidArgument.status(),
                    Ok(_) if want > SCRATCH => ErrorCode::Unsupported.status(),
                    Ok(i) => {
                        let index = self.i2c[i].index;
                        let addr = args[1] as u16;
                        match self.board.i2c_read(index, addr, &mut self.scratch[..want]) {
                            Ok(got) => {
                                let src = &self.scratch[..got];
                                let dst = args[3] as u32 as usize;
                                let end = dst
                                    .checked_add(got)
                                    .ok_or(Error::Trap(Trap::MemoryOutOfBounds))?;
                                mem.get_mut(dst..end)
                                    .ok_or(Error::Trap(Trap::MemoryOutOfBounds))?
                                    .copy_from_slice(src);
                                put_u32(mem, args[5], got as u32)?;
                                o.str("len=");
                                o.u32(got as u32);
                                o.str(" data=");
                                write_bytes(&mut o, &self.scratch[..got]);
                                0
                            }
                            Err(e) => e.status(),
                        }
                    }
                };
            }
            HostFn::I2cBusWriteRead => {
                let want = args[4] as u32 as usize;
                let cap = args[6] as u32 as usize;
                let data_len = args[3] as u32 as usize;
                {
                    let data = guest_slice(mem, args[2], args[3])?;
                    a.u64(args[0]);
                    a.str(", ");
                    a.u64(args[1]);
                    a.str(", ");
                    write_bytes(&mut a, data);
                    a.str(", ");
                    a.u32(want as u32);
                }
                status = match slot_of(args[0], MAX_I2C) {
                    Err(e) => e,
                    Ok(i) if !self.i2c[i].open => ErrorCode::InvalidHandle.status(),
                    Ok(_) if want == 0 || want > cap || data_len == 0 => {
                        ErrorCode::InvalidArgument.status()
                    }
                    Ok(_) if want > SCRATCH || data_len > SCRATCH => {
                        ErrorCode::Unsupported.status()
                    }
                    Ok(i) => {
                        let index = self.i2c[i].index;
                        let addr = args[1] as u16;
                        // The source and destination may overlap, so copy the transmit side first.
                        let mut tx = [0u8; SCRATCH];
                        tx[..data_len].copy_from_slice(guest_slice(mem, args[2], args[3])?);
                        match self.board.i2c_write_read(
                            index,
                            addr,
                            &tx[..data_len],
                            &mut self.scratch[..want],
                        ) {
                            Ok(got) => {
                                let dst = args[5] as u32 as usize;
                                let end = dst
                                    .checked_add(got)
                                    .ok_or(Error::Trap(Trap::MemoryOutOfBounds))?;
                                mem.get_mut(dst..end)
                                    .ok_or(Error::Trap(Trap::MemoryOutOfBounds))?
                                    .copy_from_slice(&self.scratch[..got]);
                                put_u32(mem, args[7], got as u32)?;
                                o.str("len=");
                                o.u32(got as u32);
                                o.str(" data=");
                                write_bytes(&mut o, &self.scratch[..got]);
                                0
                            }
                            Err(e) => e.status(),
                        }
                    }
                };
            }
            HostFn::I2cBusDrop => {
                a.u64(args[0]);
                if let Ok(i) = slot_of(args[0], MAX_I2C)
                    && self.i2c[i].open
                {
                    let index = self.i2c[i].index;
                    self.board.i2c_close(index);
                    self.i2c[i] = BusSlot::default();
                }
            }

            HostFn::SpiBusOpen => {
                let index = args[0] as u32;
                let freq = args[1] as u32;
                let mode = args[2] as u32;
                a.u32(index);
                a.str(", ");
                a.u32(freq);
                a.str(", ");
                a.u32(mode);
                status = if index as usize >= MAX_SPI || mode >= SpiMode::COUNT {
                    ErrorCode::InvalidArgument.status()
                } else if self.spi[index as usize].open
                    || self.display.and_then(|d| d.spi()) == Some(index)
                {
                    // The display backend holds that bus (docs/device-layer.md §5.2).
                    ErrorCode::Busy.status()
                } else {
                    let m = SpiMode::from_u32(mode).ok_or(Error::Invalid("bad mode"))?;
                    match self.board.spi_open(index, freq, m) {
                        Ok(()) => {
                            self.spi[index as usize] = BusSlot { open: true, index };
                            let handle = index + 1;
                            put_u32(mem, args[3], handle)?;
                            o.u32(handle);
                            0
                        }
                        Err(e) => e.status(),
                    }
                };
            }
            HostFn::SpiBusWrite => {
                let data = guest_slice(mem, args[1], args[2])?;
                // docs/abi-spec.md §9: spi.write's data is traced as a CRC-32 only.
                a.u64(args[0]);
                a.str(", crc32=");
                if a.is_on() {
                    a.hex(crc32(data), 8);
                }
                let n = data.len();
                status = match slot_of(args[0], MAX_SPI) {
                    Err(e) => e,
                    Ok(i) if !self.spi[i].open => ErrorCode::InvalidHandle.status(),
                    Ok(_) if n == 0 => ErrorCode::InvalidArgument.status(),
                    Ok(i) => {
                        let index = self.spi[i].index;
                        let data = guest_slice(mem, args[1], args[2])?;
                        match self.board.spi_write(index, data) {
                            Ok(()) => 0,
                            Err(e) => e.status(),
                        }
                    }
                };
            }
            HostFn::SpiBusTransfer => {
                let data_len = args[2] as u32 as usize;
                let cap = args[4] as u32 as usize;
                {
                    let data = guest_slice(mem, args[1], args[2])?;
                    a.u64(args[0]);
                    a.str(", crc32=");
                    if a.is_on() {
                        a.hex(crc32(data), 8);
                    }
                }
                status = match slot_of(args[0], MAX_SPI) {
                    Err(e) => e,
                    Ok(i) if !self.spi[i].open => ErrorCode::InvalidHandle.status(),
                    Ok(_) if data_len == 0 || cap < data_len => ErrorCode::InvalidArgument.status(),
                    Ok(_) if data_len > SCRATCH => ErrorCode::Unsupported.status(),
                    Ok(i) => {
                        let index = self.spi[i].index;
                        // The source and destination may overlap, so copy the transmit side first.
                        let mut tx = [0u8; SCRATCH];
                        tx[..data_len].copy_from_slice(guest_slice(mem, args[1], args[2])?);
                        match self.board.spi_transfer(
                            index,
                            &tx[..data_len],
                            &mut self.scratch[..data_len],
                        ) {
                            Ok(got) => {
                                let dst = args[3] as u32 as usize;
                                let end = dst
                                    .checked_add(got)
                                    .ok_or(Error::Trap(Trap::MemoryOutOfBounds))?;
                                mem.get_mut(dst..end)
                                    .ok_or(Error::Trap(Trap::MemoryOutOfBounds))?
                                    .copy_from_slice(&self.scratch[..got]);
                                put_u32(mem, args[5], got as u32)?;
                                o.str("len=");
                                o.u32(got as u32);
                                o.str(" data=");
                                write_bytes(&mut o, &self.scratch[..got]);
                                0
                            }
                            Err(e) => e.status(),
                        }
                    }
                };
            }
            HostFn::SpiBusDrop => {
                a.u64(args[0]);
                if let Ok(i) = slot_of(args[0], MAX_SPI)
                    && self.spi[i].open
                {
                    let index = self.spi[i].index;
                    self.board.spi_close(index);
                    self.spi[i] = BusSlot::default();
                }
            }

            HostFn::UartPortOpen => {
                let index = args[0] as u32;
                let baud = args[1] as u32;
                let parity = args[2] as u32;
                let stop = args[3] as u32;
                a.u32(index);
                for v in [baud, parity, stop] {
                    a.str(", ");
                    a.u32(v);
                }
                // In this order: a bad argument is reported whatever the
                // index, and index 0 is `busy` on every board, as UART0 is
                // the host's (docs/abi-spec.md §7).
                status = match (Parity::from_u32(parity), StopBits::from_u32(stop)) {
                    (Some(parity), Some(stop_bits)) if UART_BAUD.contains(&baud) => {
                        if index == 0 {
                            ErrorCode::Busy.status()
                        } else if index != UART_GUEST_INDEX
                            || (self.uart1.is_none() && self.board.uart_needs_pins())
                        {
                            ErrorCode::Unsupported.status()
                        } else if self.uart_baud.is_some() {
                            ErrorCode::Busy.status()
                        } else {
                            let config = UartConfig {
                                baud,
                                parity,
                                stop_bits,
                            };
                            match self.board.uart_open(index, self.uart1, config) {
                                Ok(()) => {
                                    self.uart_baud = Some(baud);
                                    put_u32(mem, args[4], UART_HANDLE)?;
                                    o.u32(UART_HANDLE);
                                    0
                                }
                                Err(e) => e.status(),
                            }
                        }
                    }
                    _ => ErrorCode::InvalidArgument.status(),
                };
            }
            HostFn::UartPortWrite => {
                let data = guest_slice(mem, args[1], args[2])?;
                a.u64(args[0]);
                a.str(", ");
                write_bytes(&mut a, data);
                status = match self.uart(args[0]) {
                    Err(e) => e,
                    Ok(_) if data.is_empty() => ErrorCode::InvalidArgument.status(),
                    Ok(index) => match self.board.uart_write(index, data) {
                        Ok(()) => 0,
                        Err(e) => e.status(),
                    },
                };
            }
            HostFn::UartPortFlush => {
                a.u64(args[0]);
                status = match self.uart(args[0]) {
                    Err(e) => e,
                    Ok(index) => match self.board.uart_flush(index) {
                        Ok(()) => 0,
                        Err(e) => e.status(),
                    },
                };
            }
            HostFn::UartPortRead => {
                let len = args[1] as u32;
                let timeout_ms = args[2] as u32;
                let cap = args[4] as u32;
                a.u64(args[0]);
                a.str(", ");
                a.u32(len);
                a.str(", ");
                // A constant of the guest, not a time reading: traced
                // (docs/abi-spec.md §9).
                a.u32(timeout_ms);
                status = match self.uart(args[0]) {
                    Err(e) => e,
                    // docs/abi-spec.md §4.4: the requested length must fit `cap`.
                    Ok(_) if len == 0 || len as usize > UART_MAX_READ || len > cap => {
                        ErrorCode::InvalidArgument.status()
                    }
                    Ok(index) => {
                        let n = len as usize;
                        // docs/abi-spec.md §4.4: `[buf, buf+cap)` and the
                        // four bytes of the length out-pointer lie in
                        // memory. Both are checked before the bytes are
                        // consumed, so a trap never takes them from the
                        // receive buffer, on a board as on the host replay.
                        guest_slice(mem, args[3], u64::from(cap))?;
                        guest_slice(mem, args[5], 4)?;
                        let pause = uart_pause_us(self.uart_baud.unwrap_or(1));
                        match self.uart_read(index, n, timeout_ms, pause) {
                            Ok(()) => {
                                let dst = args[3] as u32 as usize;
                                mem[dst..dst + n].copy_from_slice(&self.scratch[..n]);
                                put_u32(mem, args[5], len)?;
                                o.str("len=");
                                o.u32(len);
                                o.str(" data=");
                                write_bytes(&mut o, &self.scratch[..n]);
                                0
                            }
                            Err(e) => e.status(),
                        }
                    }
                };
            }
            HostFn::UartPortDrop => {
                a.u64(args[0]);
                if let Ok(index) = self.uart(args[0]) {
                    self.board.uart_close(index);
                    self.uart_baud = None;
                }
            }

            HostFn::AssetsBlobOpen => {
                let name = guest_slice(mem, args[0], args[1])?;
                a.byte(b'"');
                a.escaped(name);
                a.byte(b'"');
                // In this order so that a bad name is reported even when the
                // table is full, and no body is read for a name that could not
                // be opened anyway (docs/abi-spec.md §7).
                status = if !assets::valid_name(name) {
                    ErrorCode::InvalidArgument.status()
                } else if let Some(entry) = self.assets.find(name) {
                    match self.blobs.iter().position(|b| !b.open) {
                        None => ErrorCode::OutOfMemory.status(),
                        Some(slot) => match self.verify_asset(entry) {
                            Ok(()) => {
                                self.blobs[slot] = BlobSlot {
                                    open: true,
                                    entry: entry as u8,
                                };
                                let handle = slot as u32 + 1;
                                put_u32(mem, args[2], handle)?;
                                o.u32(handle);
                                0
                            }
                            Err(e) => e.status(),
                        },
                    }
                } else {
                    ErrorCode::NotFound.status()
                };
            }
            HostFn::AssetsBlobLen => {
                a.u64(args[0]);
                status = match slot_of(args[0], MAX_BLOBS) {
                    Err(e) => e,
                    Ok(i) if !self.blobs[i].open => ErrorCode::InvalidHandle.status(),
                    Ok(i) => {
                        let len = self.assets.entry(usize::from(self.blobs[i].entry)).len;
                        put_u32(mem, args[1], len)?;
                        o.u32(len);
                        0
                    }
                };
            }
            HostFn::AssetsBlobRead => {
                let offset = args[1] as u32;
                let len = args[2] as u32;
                let cap = args[4] as u32;
                a.u64(args[0]);
                a.str(", ");
                a.u32(offset);
                a.str(", ");
                a.u32(len);
                status = match slot_of(args[0], MAX_BLOBS) {
                    Err(e) => e,
                    Ok(i) if !self.blobs[i].open => ErrorCode::InvalidHandle.status(),
                    Ok(i) => {
                        let ent = *self.assets.entry(usize::from(self.blobs[i].entry));
                        match offset.checked_add(len) {
                            // Never a short read (docs/abi-spec.md §4.4, §7).
                            Some(end) if len > 0 && len <= cap && end <= ent.len => {
                                let dst = args[3] as u32 as usize;
                                let dst_end = dst
                                    .checked_add(len as usize)
                                    .ok_or(Error::Trap(Trap::MemoryOutOfBounds))?;
                                let buf = mem
                                    .get_mut(dst..dst_end)
                                    .ok_or(Error::Trap(Trap::MemoryOutOfBounds))?;
                                // Straight into guest memory: a body can be far
                                // larger than the scratch area. `ent.offset +
                                // offset` cannot overflow: the directory keeps
                                // every body inside the slot.
                                match self.board.assets_read(ent.offset + offset, buf) {
                                    Ok(()) => {
                                        put_u32(mem, args[5], len)?;
                                        o.str("len=");
                                        o.u32(len);
                                        o.str(" data=");
                                        write_bytes(&mut o, &mem[dst..dst_end]);
                                        0
                                    }
                                    Err(e) => e.status(),
                                }
                            }
                            _ => ErrorCode::InvalidArgument.status(),
                        }
                    }
                };
            }
            HostFn::AssetsBlobDrop => {
                a.u64(args[0]);
                if let Ok(i) = slot_of(args[0], MAX_BLOBS)
                    && self.blobs[i].open
                {
                    // No peripheral to release: the slot is simply freed.
                    self.blobs[i] = BlobSlot::default();
                }
            }

            HostFn::TimeNowUs => result64 = self.board.now_us(),
            HostFn::TimeSleepMs => self.board.sleep_ms(args[0] as u32),
            HostFn::TimeSleepUs => self.board.sleep_us(args[0] as u32),

            HostFn::ConsoleWrite => {
                // Pass guest memory directly. Traced as text, so a log line
                // stays readable (docs/abi-spec.md §9).
                let data = guest_slice(mem, args[0], args[1])?;
                write_console_text(&mut a, data);
                if !data.is_empty() {
                    self.board.console_write(data);
                }
            }
            HostFn::ConsoleRead => {
                let len = args[0] as u32;
                let timeout_ms = args[1] as u32;
                let cap = args[3] as u32;
                a.u32(len);
                a.str(", ");
                // A constant of the guest, as for `uart.port.read`.
                a.u32(timeout_ms);
                status = if len == 0 || len as usize > UART_MAX_READ || len > cap {
                    ErrorCode::InvalidArgument.status()
                } else {
                    let n = len as usize;
                    // Checked before the bytes are consumed, as for the UART.
                    guest_slice(mem, args[2], u64::from(cap))?;
                    guest_slice(mem, args[4], 4)?;
                    match self.wait_take(n, timeout_ms, CONSOLE_PAUSE_US, |board, buf| {
                        Ok(board.console_take(buf))
                    }) {
                        Ok(()) => {
                            let dst = args[2] as u32 as usize;
                            mem[dst..dst + n].copy_from_slice(&self.scratch[..n]);
                            put_u32(mem, args[4], len)?;
                            o.str("len=");
                            o.u32(len);
                            o.str(" data=");
                            write_bytes(&mut o, &self.scratch[..n]);
                            0
                        }
                        Err(e) => e.status(),
                    }
                };
            }
        }

        // Return value (docs/abi-spec.md §4.4: a function that returns a result
        // yields a single i32 status).
        if !desc.sig.ends_with(':') && !results.is_empty() {
            results[0] = if matches!(f, HostFn::TimeNowUs) {
                result64
            } else {
                u64::from(status)
            };
        }

        // Trace (time is not included; docs/abi-spec.md §9).
        if self.trace_on
            && !matches!(
                f,
                HostFn::TimeNowUs | HostFn::TimeSleepMs | HostFn::TimeSleepUs
            )
        {
            let mut line = [0u8; LINE * 2];
            let mut l = Buf::new(&mut line);
            l.str("> ");
            l.str(desc.module);
            l.byte(b'/');
            l.str(desc.name);
            l.byte(b'(');
            l.bytes(a.as_bytes());
            l.byte(b')');
            self.board.trace(l.as_bytes());

            l.clear();
            l.byte(b'<');
            if !desc.sig.ends_with(':') {
                l.byte(b' ');
                l.u32(status);
            }
            if !o.as_bytes().is_empty() {
                l.str(" [");
                l.bytes(o.as_bytes());
                l.byte(b']');
            }
            self.board.trace(l.as_bytes());
        }

        Ok(())
    }
}
