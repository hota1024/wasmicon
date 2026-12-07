//! Writes known messages to the guest's UART and reads them back.
//!
//! Index 1 is the guest's UART on every board (docs/abi-spec.md §7); its pins
//! come from `[board.<name>.uart.1]` in `wasmicon.toml`, with a jumper from
//! TX to RX. The host mock loops the writes back with no jumper, so the trace
//! of a board matches the host's (docs/decisions.md D-10). This is the
//! loopback test of docs/guest-uart-proposal.md §7.
//!
//! Every outcome below is the same on every board and on the host. First, at
//! 115200 baud:
//!
//! - A read right after `open` that does not wait times out.
//! - A read of more bytes than were sent is `timeout` and consumes nothing,
//!   so the bytes are still there for the next read.
//! - Writing far more than the receive buffer holds (4096 bytes, plus a
//!   128-byte FIFO on the ESP chips) without reading loses bytes: the next
//!   read is `io` once, and the buffer is empty afterwards. How many bytes
//!   survived before the loss differs per board, so it is never read.
//!
//! Then, at each rate of `BAUDS`, on a freshly opened port:
//!
//! - Messages of 1, 7 and 32 bytes are each written, flushed and read back
//!   with one exact-length read.
//! - 1024 bytes are written in one call and read back as 32 reads of 32
//!   bytes, with no flush in between. The write blocks the guest while most
//!   of the bytes go out (about 1.1 s at 9600 baud), so the receive buffer
//!   must hold everything that arrived meanwhile.
//! - A read that does not wait then times out: nothing extra arrived.
//!
//! Last, at 115200 baud on a fresh port, `WRAP_MESSAGES` messages of 2
//! bytes, each written, flushed and read back one byte at a time. An ESP
//! chip receives each message into a descriptor of its own, so the messages
//! go round its ring of 160 descriptors more than once and the second byte
//! of one message is read from the middle of the ring's last descriptor,
//! where esp-hal 1.2.2 handed out the first byte again
//! (docs/verification-report.md §77).
//!
//! Each rate logs one verdict line. No log carries a time reading, so the
//! trace is the same on every run.

#![no_std]

use wasmicon_hal::uart::{MAX_READ, Parity, Port, StopBits};
use wasmicon_hal::{ErrorCode, log, time};

/// The guest's UART on every board.
const UART: u32 = 1;

/// The rate of the first part (empty read, short read, overrun).
const BAUD: u32 = 115_200;

/// Covers the short read (3 bytes) at 115200 baud and the idle time after
/// which an ESP chip hands received bytes over (about 2.7 ms at 115200),
/// with a wide margin.
const READ_TIMEOUT_MS: u32 = 100;

/// The rates of the transfer, each with its two verdict lines: 9600, a rate
/// every trace path carries, up to the top of the range
/// (docs/guest-uart-proposal.md §7).
const BAUDS: [(u32, &str, &str); 4] = [
    (9_600, "9600 baud: match", "9600 baud: mismatch"),
    (115_200, "115200 baud: match", "115200 baud: mismatch"),
    (921_600, "921600 baud: match", "921600 baud: mismatch"),
    (1_000_000, "1000000 baud: match", "1000000 baud: mismatch"),
];

/// The margin on top of the line time in each read timeout of the transfer:
/// covers the idle time after which an ESP chip hands received bytes over
/// (about 33 ms at 9600 baud) with room to spare.
const MARGIN_MS: u32 = 100;

/// The messages written and read back: 1, 7 and 32 bytes (the longest read).
const MESSAGES: [&[u8]; 3] = [b"U", b"7 bytes", b"0123456789abcdefghijklmnopqrstuv"];

/// The bytes of one `write` call: the 1 KiB transfer, and each write of the
/// flood.
const CHUNK: usize = 1024;

/// Bytes written without reading, to overrun the receive buffer: twice the
/// 4096 bytes every board holds.
const FLOOD: usize = 8192;

/// The 2-byte messages of the last part: more than the 160 descriptors of
/// an ESP chip's ring (`uart_rx::RING_DESCS`; ports/host/tests/apps.rs
/// checks that this stays true).
const WRAP_MESSAGES: u32 = 170;

/// How long to wait after the flood left the TX pin before reading, so the
/// last bytes have arrived on every board.
const SETTLE_MS: u32 = 50;

#[unsafe(no_mangle)]
pub extern "C" fn run() {
    log::info("uart-loopback start");

    let mut chunk = [0u8; CHUNK];
    for (i, b) in chunk.iter_mut().enumerate() {
        *b = i as u8;
    }

    if edge_cases(&chunk).is_err() {
        return;
    }
    for (baud, matched, mismatched) in BAUDS {
        match transfer(baud, &chunk) {
            Ok(()) => log::info(matched),
            Err(why) => {
                log::error(why);
                log::error(mismatched);
            }
        }
    }

    match wrap() {
        Ok(()) => log::info("ring wrap: match"),
        Err(why) => {
            log::error(why);
            log::error("ring wrap: mismatch");
        }
    }

    log::info("uart-loopback done");
}

/// The empty read, the short read and the overrun at `BAUD`. The port is
/// dropped on return, so the next `open` of index 1 succeeds.
fn edge_cases(chunk: &[u8; CHUNK]) -> Result<(), ErrorCode> {
    let port = Port::open(UART, BAUD, Parity::None, StopBits::One).inspect_err(|_| {
        log::error("cannot open uart 1 (is [board.<name>.uart.1] in wasmicon.toml?)");
    })?;

    // Nothing was sent yet: a read that does not wait times out.
    expect_timeout(&port, 1, 0, "empty read: timeout");

    // A read of one byte more than was sent times out and consumes nothing.
    port.write(b"abc")
        .and_then(|()| port.flush())
        .inspect_err(|_| log::error("short read: write failed"))?;
    expect_timeout(&port, 4, 20, "short read: timeout");
    let mut abc = [0u8; 3];
    match port.read(&mut abc, READ_TIMEOUT_MS) {
        Ok(()) if &abc == b"abc" => log::info("short read: bytes kept"),
        _ => log::error("short read: bytes lost"),
    }

    // Overrun the receive buffer: the next read reports the loss once.
    for _ in 0..FLOOD / CHUNK {
        port.write(chunk)
            .inspect_err(|_| log::error("flood: write failed"))?;
    }
    port.flush()
        .inspect_err(|_| log::error("flood: flush failed"))?;
    time::sleep_ms(SETTLE_MS);
    let mut one = [0u8; 1];
    match port.read(&mut one, 10) {
        Err(ErrorCode::Io) => log::info("overrun: io"),
        _ => log::error("overrun: not reported"),
    }
    expect_timeout(&port, 1, 0, "after overrun: empty");
    Ok(())
}

/// The messages and the 1 KiB transfer at `baud` on a port of its own.
/// Returns what went wrong first. The port is dropped on return, and the
/// next `open` discards whatever a failed step left in the buffer.
fn transfer(baud: u32, chunk: &[u8; CHUNK]) -> Result<(), &'static str> {
    let port = Port::open(UART, baud, Parity::None, StopBits::One).map_err(|_| "open failed")?;

    for message in MESSAGES {
        port.write(message)
            .and_then(|()| port.flush())
            .map_err(|_| "message: write failed")?;
        let mut buf = [0u8; MAX_READ];
        let buf = &mut buf[..message.len()];
        port.read(buf, read_timeout_ms(baud, message.len()))
            .map_err(|_| "message: read failed")?;
        if buf != message {
            return Err("message: wrong bytes");
        }
    }

    // No flush: the reads start as soon as `write` returns, while the bytes
    // still in the transmit FIFO are on the line. A read may wait for up to
    // all of them, so its timeout covers the line time of the whole transfer.
    port.write(chunk).map_err(|_| "1 KiB: write failed")?;
    let timeout_ms = read_timeout_ms(baud, CHUNK);
    for expected in chunk.chunks(MAX_READ) {
        let mut buf = [0u8; MAX_READ];
        port.read(&mut buf, timeout_ms)
            .map_err(|_| "1 KiB: read failed")?;
        if buf != expected {
            return Err("1 KiB: wrong bytes");
        }
    }

    // Nothing beyond what was sent arrived.
    let mut one = [0u8; 1];
    match port.read(&mut one, 0) {
        Err(ErrorCode::Timeout) => Ok(()),
        _ => Err("1 KiB: extra bytes"),
    }
}

/// The 2-byte messages, read back a byte at a time, at `BAUD` on a port of
/// its own. Returns what went wrong first.
fn wrap() -> Result<(), &'static str> {
    let port = Port::open(UART, BAUD, Parity::None, StopBits::One).map_err(|_| "open failed")?;
    for i in 0..WRAP_MESSAGES {
        let message = [(2 * i) as u8, (2 * i + 1) as u8];
        port.write(&message)
            .and_then(|()| port.flush())
            .map_err(|_| "wrap: write failed")?;
        for expected in message {
            let mut one = [0u8; 1];
            port.read(&mut one, READ_TIMEOUT_MS)
                .map_err(|_| "wrap: read failed")?;
            if one[0] != expected {
                return Err("wrap: wrong byte");
            }
        }
    }
    Ok(())
}

/// A timeout that covers `bytes` on the line at `baud` (ten bit times per
/// byte with 8N1), rounded up, plus `MARGIN_MS`.
const fn read_timeout_ms(baud: u32, bytes: usize) -> u32 {
    (bytes as u32 * 10 * 1000).div_ceil(baud) + MARGIN_MS
}

/// Reads `len` bytes and logs `ok` when that times out, as it must.
fn expect_timeout(port: &Port, len: usize, timeout_ms: u32, ok: &str) {
    let mut buf = [0u8; MAX_READ];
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
