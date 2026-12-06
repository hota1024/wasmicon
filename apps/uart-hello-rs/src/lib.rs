//! Hello, world over the guest's UART: index 1 at 115200 8N1, with its pins
//! from `[board.<name>.uart.1]` in `wasmicon.toml` (docs/abi-spec.md §7).

#![no_std]

use wasmicon_hal::uart::{Parity, Port, StopBits};

#[unsafe(no_mangle)]
pub extern "C" fn run() {
    if let Ok(port) = Port::open(1, 115_200, Parity::None, StopBits::One) {
        let _ = port.write(b"hello, world\r\n");
        // Dropping `port` waits until the bytes have left the TX pin.
    }
}

/// `cfg(not(test))`: `cargo clippy --all-targets` builds the test harness,
/// whose std panic handler would clash with this one.
#[cfg(not(test))]
#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}
