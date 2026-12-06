//! Hello, world on the board's console (wit/console.wit): the USB port the
//! board is flashed over, read with `wasmicon monitor --console`, and stdout
//! on the host.

#![no_std]

use wasmicon_hal::console;

#[unsafe(no_mangle)]
pub extern "C" fn run() {
    console::write(b"hello, world\r\n");
}

/// `cfg(not(test))`: `cargo clippy --all-targets` builds the test harness,
/// whose std panic handler would clash with this one.
#[cfg(not(test))]
#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}
