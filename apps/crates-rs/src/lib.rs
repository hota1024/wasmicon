//! Crates from crates.io in a guest, one line on the console (wit/console.wit)
//! for each:
//!
//! - `libm`: float math without `std`
//! - `heapless`: a fixed-capacity `String` and `Vec`
//! - `embedded-alloc`: a heap, so that `alloc::vec::Vec` and `String` work
//!
//! A `no_std` crate that stays inside the supported feature set
//! (docs/abi-spec.md §6.1) needs nothing beyond the dependency line. A heap
//! needs two things from the app: a `#[global_allocator]` with memory to hand
//! out, and an implementation of `critical-section`, which `embedded-alloc`
//! locks the heap with and which wasm32 does not provide.
//!
//! This is also the one sample that uses `core::fmt` (`write!`, `{:?}`). It
//! costs about 30 KiB, and the precompiled `core` it comes from carries
//! padded `call_indirect` table indices (docs/abi-spec.md §6.1).

#![no_std]

extern crate alloc;

use alloc::{string::String, vec::Vec};
use core::fmt::Write;
use core::mem::MaybeUninit;
use core::sync::atomic::{AtomicBool, Ordering};

use embedded_alloc::LlffHeap as Heap;
use wasmicon_hal::console;

/// The heap lives in a static array. Linear memory is one 64 KiB page shared
/// with the 8 KiB shadow stack and the data (apps/.cargo/config.toml), so the
/// heap is kept small.
const HEAP_SIZE: usize = 4096;

/// `cfg_attr(not(test))`: the host test harness allocates before any `run`,
/// so under `cargo test` it keeps the system allocator.
#[cfg_attr(not(test), global_allocator)]
static HEAP: Heap = Heap::empty();

#[unsafe(no_mangle)]
pub extern "C" fn run() {
    init_heap();

    let mut line: heapless::String<64> = heapless::String::new();
    let _ = write!(
        line,
        "libm: sqrt(2)={:.4} sin(1)={:.4}\r\n",
        libm::sqrtf(2.0),
        libm::sinf(1.0)
    );
    console::write(line.as_bytes());

    let mut v: heapless::Vec<u32, 8> = heapless::Vec::new();
    for x in [5, 3, 8, 1] {
        let _ = v.push(x);
    }
    v.sort_unstable();
    line.clear();
    let _ = write!(line, "heapless: sorted={:?}\r\n", v.as_slice());
    console::write(line.as_bytes());

    let mut evens: Vec<u32> = (1..=10).collect();
    evens.retain(|x| x % 2 == 0);
    let mut out = String::new();
    let _ = write!(
        out,
        "alloc: evens={:?} sum={}\r\n",
        evens,
        evens.iter().sum::<u32>()
    );
    console::write(out.as_bytes());
}

/// Hands the static array to the allocator, once however often `run` is
/// called.
fn init_heap() {
    static DONE: AtomicBool = AtomicBool::new(false);
    static mut MEMORY: [MaybeUninit<u8>; HEAP_SIZE] = [MaybeUninit::uninit(); HEAP_SIZE];
    if DONE.swap(true, Ordering::Relaxed) {
        return;
    }
    // SAFETY: `DONE` lets only the first call through, so the heap is
    // initialized once, before anything allocates, and `MEMORY` is reached
    // only through this pointer, which the allocator owns from here on.
    unsafe { HEAP.init(&raw mut MEMORY as usize, HEAP_SIZE) }
}

/// The guest runs on one thread with nothing preempting it, so a critical
/// section has nothing to exclude.
struct SingleThread;
critical_section::set_impl!(SingleThread);

// SAFETY: with one thread and no interrupts in the guest, no other code can
// run between `acquire` and `release`, so doing nothing gives the exclusion
// the trait promises.
unsafe impl critical_section::Impl for SingleThread {
    unsafe fn acquire() {}
    unsafe fn release(_: ()) {}
}

/// `cfg(not(test))`: `cargo clippy --all-targets` builds the test harness,
/// whose std panic handler would clash with this one.
#[cfg(not(test))]
#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}
