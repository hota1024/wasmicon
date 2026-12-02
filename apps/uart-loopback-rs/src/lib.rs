//! Writes known messages to the guest's UART and reads them back.
//!
//! Index 1 is the guest's UART on every board (docs/abi-spec.md §7); its pins
//! come from `[board.<name>.uart.1]` in `wasmicon.toml`, with a jumper from
//! TX to RX. The host mock loops the writes back with no jumper, so the trace
//! of a board matches the host's (docs/decisions.md D-10).
//!
//! Every outcome below is the same on every board and on the host:
//!
//! - Each message is read back with one exact-length read whose timeout
//!   covers the line time at 115200 baud.
//! - A read of more bytes than were sent is `timeout` and consumes nothing,
//!   so the bytes are still there for the next read.
//! - Writing far more than the receive buffer holds (4096 bytes, plus a
//!   128-byte FIFO on the ESP chips) without reading loses bytes: the next
//!   read is `io` once, and the buffer is empty afterwards. How many bytes
//!   survived before the loss differs per board, so it is never read.

#![no_std]

use wasmicon_hal::uart::{Parity, Port, StopBits};
use wasmicon_hal::{ErrorCode, log, time};

/// The guest's UART on every board.
const UART: u32 = 1;

const BAUD: u32 = 115_200;

/// Covers the longest message (32 bytes, about 2.8 ms at 115200 baud) and
/// the idle time after which an ESP chip hands received bytes over (about
/// 2.7 ms at 115200), with a wide margin.
const READ_TIMEOUT_MS: u32 = 100;

/// The messages written and read back: 1, 11 and 32 bytes (the longest read).
const MESSAGES: [&[u8]; 3] = [b"U", b"hello, uart", b"0123456789abcdefghijklmnopqrstuv"];

/// Bytes written without reading, to overrun the receive buffer: twice the
/// 4096 bytes every board holds.
const FLOOD: usize = 8192;

/// One write of the flood, so the buffer stays on the stack.
const FLOOD_CHUNK: usize = 1024;

/// How long to wait after the flood left the TX pin before reading, so the
/// last bytes have arrived on every board.
const SETTLE_MS: u32 = 50;

#[unsafe(no_mangle)]
pub extern "C" fn run() {
    log::info("uart-loopback start");

    let Ok(port) = Port::open(UART, BAUD, Parity::None, StopBits::One) else {
        log::error("cannot open uart 1 (is [board.<name>.uart.1] in wasmicon.toml?)");
        return;
    };

    // Nothing was sent yet: a read that does not wait times out.
    expect_timeout(&port, 1, 0, "empty read: timeout");

    for message in MESSAGES {
        if send(&port, message).is_err() {
            return;
        }
        let mut buf = [0u8; 32];
        let buf = &mut buf[..message.len()];
        match port.read(buf, READ_TIMEOUT_MS) {
            Ok(()) if buf == message => log::info("message: match"),
            Ok(()) => log::error("message: mismatch"),
            Err(_) => log::error("message: read failed"),
        }
    }

    // A read of one byte more than was sent times out and consumes nothing.
    if send(&port, b"abc").is_err() {
        return;
    }
    expect_timeout(&port, 4, 20, "short read: timeout");
    let mut abc = [0u8; 3];
    match port.read(&mut abc, READ_TIMEOUT_MS) {
        Ok(()) if &abc == b"abc" => log::info("short read: bytes kept"),
        _ => log::error("short read: bytes lost"),
    }

    // Overrun the receive buffer: the next read reports the loss once.
    let mut chunk = [0u8; FLOOD_CHUNK];
    for (i, b) in chunk.iter_mut().enumerate() {
        *b = i as u8;
    }
    for _ in 0..FLOOD / FLOOD_CHUNK {
        if port.write(&chunk).is_err() {
            log::error("flood: write failed");
            return;
        }
    }
    if port.flush().is_err() {
        log::error("flood: flush failed");
        return;
    }
    time::sleep_ms(SETTLE_MS);
    let mut one = [0u8; 1];
    match port.read(&mut one, 10) {
        Err(ErrorCode::Io) => log::info("overrun: io"),
        _ => log::error("overrun: not reported"),
    }
    expect_timeout(&port, 1, 0, "after overrun: empty");

    log::info("uart-loopback done");
}

/// Writes `message` and waits until it has left the TX pin.
fn send(port: &Port, message: &[u8]) -> Result<(), ErrorCode> {
    let sent = port.write(message).and_then(|()| port.flush());
    if sent.is_err() {
        log::error("write failed");
    }
    sent
}

/// Reads `len` bytes and logs `ok` when that times out, as it must.
fn expect_timeout(port: &Port, len: usize, timeout_ms: u32, ok: &str) {
    let mut buf = [0u8; 32];
    match port.read(&mut buf[..len], timeout_ms) {
        Err(ErrorCode::Timeout) => log::info(ok),
        _ => log::error("a read that must time out did not"),
    }
}

/// Required because the crate is `no_std`. Traps (docs/decisions.md A-04).
#[cfg(not(test))]
#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}
