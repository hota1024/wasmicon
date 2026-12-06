//! Reads lines from the board's console and writes each back
//! (wit/console.wit): a prompt, then `echo: <line>`. A line ends at CR or
//! LF, or at `LINE_MAX` bytes. `quit` ends the app, and so does a minute
//! with nothing typed, so a run with no input (the host in CI) finishes.

#![no_std]

use wasmicon_hal::{ErrorCode, console, log};

/// The longest line kept; a longer one is cut there.
const LINE_MAX: usize = 64;

/// How long one read waits for a byte.
const READ_MS: u32 = 10_000;

/// Reads in a row that time out before the app gives up: a minute.
const IDLE_READS: u32 = 6;

#[unsafe(no_mangle)]
pub extern "C" fn run() {
    log::info("console-echo start");
    console::write(b"> ");
    let mut line = [0u8; LINE_MAX];
    let mut len = 0;
    let mut idle = 0;
    // The byte before, so CR LF ends one line, not two.
    let mut last = 0u8;
    loop {
        let mut byte = [0u8; 1];
        match console::read(&mut byte, READ_MS) {
            Ok(()) => idle = 0,
            Err(ErrorCode::Timeout) => {
                idle += 1;
                if idle == IDLE_READS {
                    console::write(b"\r\n");
                    log::info("console-echo done (idle)");
                    return;
                }
                continue;
            }
            Err(_) => {
                log::error("console read failed");
                return;
            }
        }
        let b = byte[0];
        let end = b == b'\r' || b == b'\n';
        let after_cr = b == b'\n' && last == b'\r';
        last = b;
        if after_cr {
            continue;
        }
        if !end {
            line[len] = b;
            len += 1;
            if len < LINE_MAX {
                continue;
            }
        }
        if &line[..len] == b"quit" {
            log::info("console-echo done");
            return;
        }
        console::write(b"echo: ");
        console::write(&line[..len]);
        console::write(b"\r\n> ");
        len = 0;
    }
}

/// `cfg(not(test))`: `cargo clippy --all-targets` builds the test harness,
/// whose std panic handler would clash with this one.
#[cfg(not(test))]
#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}
