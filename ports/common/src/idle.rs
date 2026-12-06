//! Parking when there is no app to run (docs/app-workflow.md §3.3), and
//! halting once it has run or the firmware cannot go on.
//!
//! The firmware embeds no app. When the slot is empty or corrupt it prints the
//! reason on the serial port and comes here. No pin is driven: role names are
//! not firmware vocabulary, so there is no special "alive" LED pin either
//! (docs/app-workflow.md §3.9).

use crate::Board;

/// Parks forever. Never returns.
pub fn park<B: Board>(board: &mut B) -> ! {
    loop {
        board.sleep_ms(1000);
    }
}

/// Halts forever, still moving the serial port's queued lines on: a USB
/// console with no interrupt of its own sends only when polled, so the trap
/// reason or the halt line would otherwise stay queued (`fifo_console`).
/// For a halt before the board exists, or once the app has run. Never
/// returns.
pub fn halt(serial: &mut impl crate::serial::Serial) -> ! {
    loop {
        serial.poll();
        core::hint::spin_loop();
    }
}
