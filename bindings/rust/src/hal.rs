//! Thin safe wrappers over the generated extern declarations.
//!
//! - The i32 status becomes `Result<_, ErrorCode>` (docs/abi-spec.md §4.4)
//! - Handles call `[resource-drop]` from `Drop` (docs/abi-spec.md §5.2)
//! - `list<u8>` return values go into a buffer the caller passes (docs/abi-spec.md §4.4)
//!
//! No numbers are hard-coded here. Error codes come from the generated files and
//! pin numbers from the `board` interface.

use crate::generated::types::ErrorCode;

/// Result of a HAL call.
pub type Result<T> = core::result::Result<T, ErrorCode>;

/// Converts a status value into a `Result`.
///
/// `ErrorCode::from_status` returns `None` both for 0 (success) and for out-of-range
/// values, so 0 is checked first. Treating an out-of-range status as success would,
/// for example, let `Pin::open` wrap and return the invalid handle 0
/// (docs/abi-spec.md §5.1).
#[inline]
fn check(status: u32) -> Result<()> {
    if status == 0 {
        return Ok(());
    }
    Err(ErrorCode::from_status(status).unwrap_or(ErrorCode::Io))
}

/// General-purpose digital I/O.
pub mod gpio {
    use super::{Result, check};
    use crate::generated::gpio as raw;

    pub use crate::generated::gpio::{Level, PinMode};

    /// An open GPIO pin. `Drop` releases it.
    pub struct Pin(u32);

    impl Pin {
        /// Opens the pin in the given mode.
        ///
        /// # Errors
        /// `Busy` if the pin is already open, `InvalidArgument` if `index` is out of range.
        pub fn open(index: u32, mode: PinMode) -> Result<Pin> {
            let mut h: u32 = 0;
            // SAFETY: `h` is a live `u32` on this stack frame and `&raw mut h` points to it for
            // the whole call. The host writes at most 4 bytes there, and only on success.
            check(unsafe { raw::pin_open(index, mode as u32, &raw mut h) })?;
            Ok(Pin(h))
        }

        /// Changes the pin mode.
        ///
        /// # Errors
        /// `InvalidHandle` if the handle is invalid.
        pub fn set_mode(&self, mode: PinMode) -> Result<()> {
            // SAFETY: `self.0` is the handle `open` returned and has not been released; the
            // host validates it. The other argument is a scalar passed by value.
            check(unsafe { raw::pin_set_mode(self.0, mode as u32) })
        }

        /// Reads the current input level.
        ///
        /// # Errors
        /// `InvalidHandle` if the handle is invalid.
        pub fn read(&self) -> Result<Level> {
            let mut v: u32 = 0;
            // SAFETY: `self.0` is the handle `open` returned and has not been released; the
            // host validates it. `v` is a live `u32` on this stack frame and `&raw mut v`
            // points to it for the whole call; the host writes at most 4 bytes there.
            check(unsafe { raw::pin_read(self.0, &raw mut v) })?;
            // The spec never lets the host return an out-of-range value, but do not hide one.
            Level::from_u32(v).ok_or(super::ErrorCode::Io)
        }

        /// Sets the output level.
        ///
        /// # Errors
        /// `InvalidArgument` in input mode.
        pub fn write(&self, level: Level) -> Result<()> {
            // SAFETY: `self.0` is the handle `open` returned and has not been released; the
            // host validates it. The other argument is a scalar passed by value.
            check(unsafe { raw::pin_write(self.0, level as u32) })
        }

        /// Inverts the output level.
        ///
        /// # Errors
        /// `InvalidArgument` in input mode.
        pub fn toggle(&self) -> Result<()> {
            // SAFETY: `self.0` is the handle `open` returned and has not been released; the
            // host validates it. There are no pointer arguments.
            check(unsafe { raw::pin_toggle(self.0) })
        }
    }

    impl Drop for Pin {
        fn drop(&mut self) {
            // SAFETY: `self.0` is the handle `open` returned and this is its only release.
            // The host ignores an invalid handle without an error or a trap
            // (docs/abi-spec.md §5.2). There are no pointer arguments.
            unsafe { raw::pin_drop(self.0) }
        }
    }
}

/// I2C master.
pub mod i2c {
    use super::{Result, check};
    use crate::generated::i2c as raw;

    pub use crate::generated::i2c::Speed;

    /// An open I2C bus. `Drop` releases it.
    pub struct Bus(u32);

    impl Bus {
        /// Initializes and opens the bus.
        ///
        /// # Errors
        /// `Busy` if the bus is already open.
        pub fn open(index: u32, speed: Speed) -> Result<Bus> {
            let mut h: u32 = 0;
            // SAFETY: `h` is a live `u32` on this stack frame and `&raw mut h` points to it for
            // the whole call. The host writes at most 4 bytes there, and only on success.
            check(unsafe { raw::bus_open(index, speed as u32, &raw mut h) })?;
            Ok(Bus(h))
        }

        /// Writes `data` to the device at `address`.
        ///
        /// # Errors
        /// `Nack` if the device answers with NACK, `InvalidArgument` if `data` is empty.
        pub fn write(&self, address: u16, data: &[u8]) -> Result<()> {
            // SAFETY: `self.0` is the handle `open` returned and has not been released; the
            // host validates it. `data.as_ptr()` and `data.len()` describe one live slice that
            // outlives the call; the host reads at most `len` bytes from it and writes nothing.
            check(unsafe {
                raw::bus_write(self.0, u32::from(address), data.as_ptr(), data.len() as u32)
            })
        }

        /// Reads `buf.len()` bytes from the device at `address`. Returns the number of bytes
        /// read.
        ///
        /// # Errors
        /// `Nack` if the device answers with NACK.
        pub fn read(&self, address: u16, buf: &mut [u8]) -> Result<usize> {
            let mut len: u32 = 0;
            let cap = buf.len() as u32;
            // SAFETY: `self.0` is the handle `open` returned and has not been released; the
            // host validates it. `buf.as_mut_ptr()` and `cap` describe one live mutable slice
            // that outlives the call; the host writes at most `cap` bytes into it. `len` is a
            // live `u32` on this stack frame; the host writes at most 4 bytes there.
            check(unsafe {
                raw::bus_read(
                    self.0,
                    u32::from(address),
                    cap,
                    buf.as_mut_ptr(),
                    cap,
                    &raw mut len,
                )
            })?;
            Ok(len as usize)
        }

        /// Writes `data`, then reads `buf.len()` bytes after a repeated START.
        ///
        /// # Errors
        /// `Nack` if the device answers with NACK.
        pub fn write_read(&self, address: u16, data: &[u8], buf: &mut [u8]) -> Result<usize> {
            let mut len: u32 = 0;
            let cap = buf.len() as u32;
            // SAFETY: `self.0` is the handle `open` returned and has not been released; the
            // host validates it. `data.as_ptr()` and `data.len()` describe one live slice the
            // host only reads; `buf.as_mut_ptr()` and `cap` describe one live mutable slice
            // the host writes at most `cap` bytes into. Both outlive the call and cannot
            // overlap (`&` and `&mut`). `len` is a live `u32` on this stack frame; the host
            // writes at most 4 bytes there.
            check(unsafe {
                raw::bus_write_read(
                    self.0,
                    u32::from(address),
                    data.as_ptr(),
                    data.len() as u32,
                    cap,
                    buf.as_mut_ptr(),
                    cap,
                    &raw mut len,
                )
            })?;
            Ok(len as usize)
        }
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            // SAFETY: `self.0` is the handle `open` returned and this is its only release.
            // The host ignores an invalid handle without an error or a trap
            // (docs/abi-spec.md §5.2). There are no pointer arguments.
            unsafe { raw::bus_drop(self.0) }
        }
    }
}

/// SPI master. The guest drives CS and DC through `gpio` (docs/decisions.md D-08).
pub mod spi {
    use super::{Result, check};
    use crate::generated::spi as raw;

    pub use crate::generated::spi::Mode;

    /// An open SPI bus. `Drop` releases it.
    pub struct Bus(u32);

    impl Bus {
        /// Initializes and opens the bus.
        ///
        /// # Errors
        /// `Busy` if the bus is already open.
        pub fn open(index: u32, frequency_hz: u32, mode: Mode) -> Result<Bus> {
            let mut h: u32 = 0;
            // SAFETY: `h` is a live `u32` on this stack frame and `&raw mut h` points to it for
            // the whole call. The host writes at most 4 bytes there, and only on success.
            check(unsafe { raw::bus_open(index, frequency_hz, mode as u32, &raw mut h) })?;
            Ok(Bus(h))
        }

        /// Sends `data` and discards the received bytes. The hot path of display drawing.
        ///
        /// # Errors
        /// `InvalidArgument` if `data` is empty.
        pub fn write(&self, data: &[u8]) -> Result<()> {
            // SAFETY: `self.0` is the handle `open` returned and has not been released; the
            // host validates it. `data.as_ptr()` and `data.len()` describe one live slice that
            // outlives the call; the host reads at most `len` bytes from it and writes nothing.
            check(unsafe { raw::bus_write(self.0, data.as_ptr(), data.len() as u32) })
        }

        /// Full-duplex transfer. `buf` must be at least as long as `data`.
        ///
        /// # Errors
        /// `InvalidArgument` if `buf` is shorter than `data`.
        pub fn transfer(&self, data: &[u8], buf: &mut [u8]) -> Result<usize> {
            let mut len: u32 = 0;
            // SAFETY: `self.0` is the handle `open` returned and has not been released; the
            // host validates it. `data.as_ptr()` and `data.len()` describe one live slice the
            // host only reads; `buf.as_mut_ptr()` and `buf.len()` describe one live mutable
            // slice the host writes at most `buf.len()` bytes into. Both outlive the call and
            // cannot overlap (`&` and `&mut`). `len` is a live `u32` on this stack frame; the
            // host writes at most 4 bytes there.
            check(unsafe {
                raw::bus_transfer(
                    self.0,
                    data.as_ptr(),
                    data.len() as u32,
                    buf.as_mut_ptr(),
                    buf.len() as u32,
                    &raw mut len,
                )
            })?;
            Ok(len as usize)
        }
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            // SAFETY: `self.0` is the handle `open` returned and this is its only release.
            // The host ignores an invalid handle without an error or a trap
            // (docs/abi-spec.md §5.2). There are no pointer arguments.
            unsafe { raw::bus_drop(self.0) }
        }
    }
}

/// UART (asynchronous serial port). Index 1 is the guest's on every board; its pins come
/// from the board configuration (docs/abi-spec.md §8).
pub mod uart {
    use super::{Result, check};
    use crate::generated::uart as raw;

    pub use crate::generated::uart::{Parity, StopBits};

    /// Most bytes one `read` takes (docs/abi-spec.md §7).
    pub const MAX_READ: usize = 32;

    /// An open UART. `Drop` waits for pending TX bytes and releases it.
    pub struct Port(u32);

    impl Port {
        /// Initializes and opens the UART at `baud` (1200 to 1000000).
        ///
        /// # Errors
        /// `InvalidArgument` if `baud` is out of range, `Busy` for index 0 or an index
        /// already open, `Unsupported` for an index the board does not give the guest or
        /// one without pins in the board configuration.
        pub fn open(index: u32, baud: u32, parity: Parity, stop_bits: StopBits) -> Result<Port> {
            let mut h: u32 = 0;
            // SAFETY: `h` is a live `u32` on this stack frame and `&raw mut h` points to it for
            // the whole call. The host writes at most 4 bytes there, and only on success.
            check(unsafe {
                raw::port_open(index, baud, parity as u32, stop_bits as u32, &raw mut h)
            })?;
            Ok(Port(h))
        }

        /// Sends `data`. Returns once every byte is in the transmit FIFO.
        ///
        /// # Errors
        /// `InvalidArgument` if `data` is empty.
        pub fn write(&self, data: &[u8]) -> Result<()> {
            // SAFETY: `self.0` is the handle `open` returned and has not been released; the
            // host validates it. `data.as_ptr()` and `data.len()` describe one live slice that
            // outlives the call; the host reads at most `len` bytes from it and writes nothing.
            check(unsafe { raw::port_write(self.0, data.as_ptr(), data.len() as u32) })
        }

        /// Waits until every byte written so far has left the TX pin.
        ///
        /// # Errors
        /// `InvalidHandle` if the handle is invalid.
        pub fn flush(&self) -> Result<()> {
            // SAFETY: `self.0` is the handle `open` returned and has not been released; the
            // host validates it. There are no pointer arguments.
            check(unsafe { raw::port_flush(self.0) })
        }

        /// Reads exactly `buf.len()` bytes (1 to `MAX_READ`), waiting at most `timeout_ms`
        /// milliseconds for them.
        ///
        /// # Errors
        /// `Timeout` if fewer bytes arrived in time (none are consumed), `Io` if received
        /// bytes were lost, `InvalidArgument` if `buf` is empty or longer than `MAX_READ`.
        pub fn read(&self, buf: &mut [u8], timeout_ms: u32) -> Result<()> {
            let mut len: u32 = 0;
            let cap = buf.len() as u32;
            // SAFETY: `self.0` is the handle `open` returned and has not been released; the
            // host validates it. `buf.as_mut_ptr()` and `cap` describe one live mutable slice
            // that outlives the call; the host writes at most `cap` bytes into it. `len` is a
            // live `u32` on this stack frame; the host writes at most 4 bytes there.
            check(unsafe {
                raw::port_read(self.0, cap, timeout_ms, buf.as_mut_ptr(), cap, &raw mut len)
            })?;
            // The host always returns exactly the requested length (docs/abi-spec.md §7).
            if len == cap {
                Ok(())
            } else {
                Err(super::ErrorCode::Io)
            }
        }
    }

    impl Drop for Port {
        fn drop(&mut self) {
            // SAFETY: `self.0` is the handle `open` returned and this is its only release.
            // The host ignores an invalid handle without an error or a trap
            // (docs/abi-spec.md §5.2). There are no pointer arguments.
            unsafe { raw::port_drop(self.0) }
        }
    }
}

/// Monotonic time and blocking delays.
pub mod time {
    use crate::generated::time as raw;

    /// Monotonic microseconds since boot.
    #[must_use]
    pub fn now_us() -> u64 {
        // SAFETY: the import takes no arguments and touches no guest memory; it only returns
        // a scalar.
        unsafe { raw::now_us() }
    }

    /// Blocks for `ms` milliseconds.
    pub fn sleep_ms(ms: u32) {
        // SAFETY: the import takes one scalar argument by value and touches no guest memory.
        unsafe { raw::sleep_ms(ms) }
    }

    /// Blocks for `us` microseconds.
    pub fn sleep_us(us: u32) {
        // SAFETY: the import takes one scalar argument by value and touches no guest memory.
        unsafe { raw::sleep_us(us) }
    }
}

/// The board's console: bytes to and from the developer's PC (wit/console.wit). On a board
/// it is the board's own USB serial port; on the host, the terminal.
pub mod console {
    use super::Result;
    use crate::generated::console as raw;

    /// The most bytes one `read` takes.
    pub const MAX_READ: usize = 32;

    /// Sends `data` to the PC as it is. Never waits, and never fails: what no PC reads is
    /// dropped by the host.
    pub fn write(data: &[u8]) {
        // SAFETY: `data.as_ptr()` and `data.len()` describe one live slice that outlives
        // the call; the host reads at most `len` bytes from it and writes nothing.
        unsafe { raw::write(data.as_ptr(), data.len() as u32) }
    }

    /// Reads exactly `buf.len()` bytes (1 to `MAX_READ`) the PC sent, waiting at most
    /// `timeout_ms` milliseconds for them.
    ///
    /// # Errors
    /// `Timeout` if fewer bytes arrived in time (none are consumed), `InvalidArgument` if
    /// `buf` is empty or longer than `MAX_READ`.
    pub fn read(buf: &mut [u8], timeout_ms: u32) -> Result<()> {
        let mut len: u32 = 0;
        let cap = buf.len() as u32;
        // SAFETY: `buf.as_mut_ptr()` and `cap` describe one live mutable slice that
        // outlives the call; the host writes at most `cap` bytes into it. `len` is a live
        // `u32` on this stack frame; the host writes at most 4 bytes there.
        super::check(unsafe { raw::read(cap, timeout_ms, buf.as_mut_ptr(), cap, &raw mut len) })?;
        // The host always returns exactly the requested length (docs/abi-spec.md §7).
        if len == cap {
            Ok(())
        } else {
            Err(super::ErrorCode::Io)
        }
    }
}

/// Log lines on the console: `[<level>] <message>` and a line end
/// (docs/console-proposal.md §6).
///
/// A line of up to `LINE_MAX` bytes goes out in one `console::write`, so it is sent or
/// dropped whole; a longer one goes out in three (the prefix, the message, the line end),
/// never cut. The AssemblyScript and C bindings follow the same rule, so an app traces the
/// same in every language.
pub mod log {
    use super::console;

    /// The longest line written in one piece, line end included.
    pub const LINE_MAX: usize = 256;

    /// How important a message is.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Level {
        /// A failure.
        Error,
        /// Something unexpected that the app survives.
        Warn,
        /// Progress.
        Info,
        /// Detail for debugging.
        Debug,
    }

    impl Level {
        /// The start of a line at this level, space included.
        #[must_use]
        pub const fn prefix(self) -> &'static [u8] {
            match self {
                Level::Error => b"[error] ",
                Level::Warn => b"[warn] ",
                Level::Info => b"[info] ",
                Level::Debug => b"[debug] ",
            }
        }
    }

    /// Writes `message` as one line at `level`.
    pub fn write(level: Level, message: &str) {
        let prefix = level.prefix();
        let body = message.as_bytes();
        let len = prefix.len() + body.len() + 2;
        if len > LINE_MAX {
            console::write(prefix);
            console::write(body);
            console::write(b"\r\n");
            return;
        }
        let mut line = [0u8; LINE_MAX];
        line[..prefix.len()].copy_from_slice(prefix);
        line[prefix.len()..len - 2].copy_from_slice(body);
        line[len - 2..len].copy_from_slice(b"\r\n");
        console::write(&line[..len]);
    }

    /// Writes a message at `error`.
    pub fn error(message: &str) {
        write(Level::Error, message);
    }

    /// Writes a message at `warn`.
    pub fn warn(message: &str) {
        write(Level::Warn, message);
    }

    /// Writes a message at `info`.
    pub fn info(message: &str) {
        write(Level::Info, message);
    }

    /// Writes a message at `debug`.
    pub fn debug(message: &str) {
        write(Level::Debug, message);
    }
}

/// Board-specific pin assignment.
pub mod board {
    use super::{Result, check};
    use crate::generated::board as raw;

    /// Looks up the GPIO number of a role name.
    ///
    /// Lets the same binary run on several boards (docs/abi-spec.md §8).
    ///
    /// # Errors
    /// `Unsupported` if the board has no assignment for the role.
    pub fn pin_by_role(role: &str) -> Result<u32> {
        let mut index: u32 = 0;
        // SAFETY: `role.as_ptr()` and `role.len()` describe one live UTF-8 slice that outlives
        // the call; the host only reads it. `index` is a live `u32` on this stack frame and
        // `&raw mut index` points to it for the whole call; the host writes at most 4 bytes
        // there, and only on success.
        check(unsafe { raw::pin_by_role(role.as_ptr(), role.len() as u32, &raw mut index) })?;
        Ok(index)
    }
}

/// Read-only assets shipped next to the app (docs/app-workflow.md §3.10).
pub mod assets {
    use super::{Result, check};
    use crate::generated::assets as raw;

    /// An open asset. `Drop` releases the handle.
    pub struct Blob(u32);

    // A blob has a length but no `is_empty`: the question "is this asset empty"
    // is one more host call, and an empty asset is a packaging mistake, not a
    // state to branch on.
    #[allow(clippy::len_without_is_empty)]
    impl Blob {
        /// Opens the asset called `name`.
        ///
        /// # Errors
        /// `NotFound` if no asset has that name, `InvalidArgument` if `name` is not a valid
        /// asset name, `Io` if the body's CRC-32 does not match, `OutOfMemory` if four blobs
        /// are already open.
        pub fn open(name: &str) -> Result<Blob> {
            let mut h: u32 = 0;
            // SAFETY: `name.as_ptr()` and `name.len()` describe one live UTF-8 slice that
            // outlives the call; the host only reads it. `h` is a live `u32` on this stack
            // frame and `&raw mut h` points to it for the whole call; the host writes at most
            // 4 bytes there, and only on success.
            check(unsafe { raw::blob_open(name.as_ptr(), name.len() as u32, &raw mut h) })?;
            Ok(Blob(h))
        }

        /// Length of the asset in bytes.
        ///
        /// # Errors
        /// `InvalidHandle` if the handle is invalid.
        pub fn len(&self) -> Result<u32> {
            let mut v: u32 = 0;
            // SAFETY: `self.0` is the handle `open` returned and has not been released; the
            // host validates it. `v` is a live `u32` on this stack frame and `&raw mut v`
            // points to it for the whole call; the host writes at most 4 bytes there.
            check(unsafe { raw::blob_len(self.0, &raw mut v) })?;
            Ok(v)
        }

        /// Reads `buf.len()` bytes starting `offset` bytes into the asset. Returns the number
        /// of bytes read, which is always `buf.len()` (the host never reads short).
        ///
        /// # Errors
        /// `InvalidArgument` if `buf` is empty or `offset + buf.len()` exceeds the asset's
        /// length.
        pub fn read(&self, offset: u32, buf: &mut [u8]) -> Result<usize> {
            let mut len: u32 = 0;
            let cap = buf.len() as u32;
            // SAFETY: `self.0` is the handle `open` returned and has not been released; the
            // host validates it. `buf.as_mut_ptr()` and `cap` describe one live mutable slice
            // that outlives the call; the host writes at most `cap` bytes into it. `len` is a
            // live `u32` on this stack frame; the host writes at most 4 bytes there.
            check(unsafe {
                raw::blob_read(self.0, offset, cap, buf.as_mut_ptr(), cap, &raw mut len)
            })?;
            Ok(len as usize)
        }
    }

    impl Drop for Blob {
        fn drop(&mut self) {
            // SAFETY: `self.0` is the handle `open` returned and this is its only release.
            // The host ignores an invalid handle without an error or a trap
            // (docs/abi-spec.md §5.2). There are no pointer arguments.
            unsafe { raw::blob_drop(self.0) }
        }
    }
}

/// A pixel display that the host drives (device layer, docs/device-layer.md §4).
pub mod display {
    use super::{Result, check};
    use crate::generated::display as raw;

    pub use crate::generated::display::PixelFormat;

    /// An open display. `Drop` releases the handle; the picture stays.
    pub struct Screen(u32);

    impl Screen {
        /// Opens display `index`.
        ///
        /// # Errors
        /// `Unsupported` if the board has no display at `index`, `Busy` if it is
        /// already open.
        pub fn open(index: u32) -> Result<Screen> {
            let mut h: u32 = 0;
            // SAFETY: `h` is a live `u32` on this stack frame and `&raw mut h` points to it for
            // the whole call. The host writes at most 4 bytes there, and only on success.
            check(unsafe { raw::screen_open(index, &raw mut h) })?;
            Ok(Screen(h))
        }

        /// Width in pixels, after the configured orientation and scale.
        #[must_use]
        pub fn width(&self) -> u32 {
            // SAFETY: `self.0` is the handle `open` returned and has not been released; the
            // host validates it. No pointer arguments; the result is a scalar.
            unsafe { raw::screen_width(self.0) }
        }

        /// Height in pixels, after the configured orientation and scale.
        #[must_use]
        pub fn height(&self) -> u32 {
            // SAFETY: `self.0` is the handle `open` returned and has not been released; the
            // host validates it. No pointer arguments; the result is a scalar.
            unsafe { raw::screen_height(self.0) }
        }

        /// The pixel format that `write_rect` and `fill_rect` take, or `None` for a
        /// format this binding does not know.
        #[must_use]
        pub fn format(&self) -> Option<PixelFormat> {
            // SAFETY: `self.0` is the handle `open` returned and has not been released; the
            // host validates it. No pointer arguments; the result is a scalar.
            PixelFormat::from_u32(unsafe { raw::screen_format(self.0) })
        }

        /// Fills a rectangle with one color in the screen's pixel format.
        ///
        /// # Errors
        /// `InvalidArgument` if the rectangle is empty or leaves the screen, or if
        /// `color` does not fit the format.
        pub fn fill_rect(&self, x: u32, y: u32, w: u32, h: u32, color: u32) -> Result<()> {
            // SAFETY: `self.0` is the handle `open` returned and has not been released; the
            // host validates it. The other arguments are scalars passed by value.
            check(unsafe { raw::screen_fill_rect(self.0, x, y, w, h, color) })
        }

        /// Writes `w * h` pixels, row by row, into a rectangle. RGB565 pixels are
        /// two bytes each, high byte first; `Indexed8` pixels one palette index each.
        ///
        /// # Errors
        /// `InvalidArgument` if the rectangle is empty or leaves the screen, or if
        /// `pixels` is not exactly `w * h` pixels long.
        pub fn write_rect(&self, x: u32, y: u32, w: u32, h: u32, pixels: &[u8]) -> Result<()> {
            // SAFETY: `self.0` is the handle `open` returned and has not been released; the
            // host validates it. `pixels.as_ptr()` and `pixels.len()` describe one live slice
            // that outlives the call; the host reads at most `len` bytes from it and writes
            // nothing.
            check(unsafe {
                raw::screen_write_rect(self.0, x, y, w, h, pixels.as_ptr(), pixels.len() as u32)
            })
        }

        /// Sets a 256-entry palette (256 RGB565 values, high byte first) and switches
        /// the screen to `Indexed8`: from then on `write_rect` takes one index per
        /// pixel and `fill_rect` an index. The palette applies to later writes; what is
        /// on the screen keeps its colors.
        ///
        /// # Errors
        /// `InvalidArgument` if `colors` is not exactly 512 bytes long.
        pub fn set_palette(&self, colors: &[u8]) -> Result<()> {
            // SAFETY: `self.0` is the handle `open` returned and has not been released; the
            // host validates it. `colors.as_ptr()` and `colors.len()` describe one live slice
            // that outlives the call; the host reads at most `len` bytes from it and writes
            // nothing.
            check(unsafe { raw::screen_set_palette(self.0, colors.as_ptr(), colors.len() as u32) })
        }

        /// Makes everything drawn so far visible. Call it after drawing.
        ///
        /// # Errors
        /// `InvalidHandle` if the handle is invalid; `Io` if the backend fails.
        pub fn present(&self) -> Result<()> {
            // SAFETY: `self.0` is the handle `open` returned and has not been released; the
            // host validates it. No pointer arguments.
            check(unsafe { raw::screen_present(self.0) })
        }
    }

    impl Drop for Screen {
        fn drop(&mut self) {
            // SAFETY: `self.0` is the handle `open` returned and this is its only release.
            // The host ignores an invalid handle without an error or a trap
            // (docs/abi-spec.md §5.2). There are no pointer arguments.
            unsafe { raw::screen_drop(self.0) }
        }
    }
}

/// A touch panel over a display that the host drives (device layer,
/// docs/device-layer.md §11).
pub mod touch {
    use super::{Result, check};
    use crate::generated::touch as raw;

    /// An open touch panel. `Drop` releases the handle.
    pub struct Panel(u32);

    impl Panel {
        /// Opens the touch panel over display `index`.
        ///
        /// # Errors
        /// `Unsupported` if the board has no touch panel at `index`, `Busy` if it is
        /// already open.
        pub fn open(index: u32) -> Result<Panel> {
            let mut h: u32 = 0;
            // SAFETY: `h` is a live `u32` on this stack frame and `&raw mut h` points to it for
            // the whole call. The host writes at most 4 bytes there, and only on success.
            check(unsafe { raw::panel_open(index, &raw mut h) })?;
            Ok(Panel(h))
        }

        /// Reads the points touched now into `buf`, at most `buf.len() / 4` of them,
        /// and returns how many there are. Each point is 4 bytes: x, then y, each a
        /// `u16` high byte first, in display pixels. 0 means no touch.
        ///
        /// # Errors
        /// `InvalidArgument` if `buf` is shorter than one point.
        pub fn read(&self, buf: &mut [u8]) -> Result<usize> {
            let cap = buf.len() as u32;
            let mut len: u32 = 0;
            // SAFETY: `self.0` is the handle `open` returned and has not been released; the
            // host validates it. `buf.as_mut_ptr()` and `cap` describe one live mutable slice
            // that outlives the call; the host writes at most `cap` bytes into it. `len` is a
            // live `u32` on this stack frame; the host writes at most 4 bytes there.
            check(unsafe {
                raw::panel_read(self.0, cap / 4, buf.as_mut_ptr(), cap, &raw mut len)
            })?;
            Ok(len as usize / 4)
        }

        /// Reads the first point touched now as `(x, y)` in display pixels, or `None`
        /// when nothing touches the panel.
        ///
        /// # Errors
        /// The errors of [`Panel::read`].
        pub fn first(&self) -> Result<Option<(u16, u16)>> {
            let mut p = [0u8; 4];
            Ok((self.read(&mut p)? > 0).then(|| {
                (
                    u16::from_be_bytes([p[0], p[1]]),
                    u16::from_be_bytes([p[2], p[3]]),
                )
            }))
        }
    }

    impl Drop for Panel {
        fn drop(&mut self) {
            // SAFETY: `self.0` is the handle `open` returned and this is its only release.
            // The host ignores an invalid handle without an error or a trap
            // (docs/abi-spec.md §5.2). There are no pointer arguments.
            unsafe { raw::panel_drop(self.0) }
        }
    }
}
