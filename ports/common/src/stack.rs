//! Measuring the native stack's peak (`stack-stats` in the ESP ports).
//!
//! The firmware fills the unused part of its stack with `PAINT` at boot
//! (`paint_unused`); later, `verify/stack-peak.sh` reads the stack through
//! the debug probe and finds the lowest word that no longer holds `PAINT`.
//! The count lives only in the script, which reads the board. Reading from
//! the host works while the app runs, so an app that never returns is
//! measured too.

/// The word written over the unused stack.
pub const PAINT: u32 = 0xA5A5_A5A5;

/// Fills the words of `[low, high)` with `PAINT`. `low` is rounded up and
/// `high` down to a multiple of 4.
///
/// # Safety
/// The range must be writable RAM that nothing uses now: the part of the
/// stack below the caller's frame, with room left for this function's own.
pub unsafe fn paint(low: usize, high: usize) {
    let mut p = (low + 3) & !3;
    let end = high & !3;
    while p < end {
        // SAFETY: the caller guarantees the range is unused writable RAM;
        // `p` is 4-aligned and below `end`, so the word lies inside it.
        unsafe { (p as *mut u32).write_volatile(PAINT) };
        p += 4;
    }
}

/// Fills the unused part of the native stack with `PAINT`: from the word
/// above `guard` up to 512 bytes below this function's frame. Call it first
/// thing in `main`, before anything deep has run.
///
/// `guard` is esp-hal's stack guard word (`__stack_chk_guard`, 60 bytes
/// above the bottom of the stack), which is skipped: a store to it trips the
/// watchpoint esp-hal sets on it.
///
/// # Safety
/// `guard` must be the stack guard of the stack this runs on, and nothing
/// may use the stack below the caller's frame yet.
#[inline(never)]
pub unsafe fn paint_unused(guard: *const u32) {
    let low = guard as usize + 4;
    let here = 0u32;
    let sp = core::ptr::addr_of!(here) as usize;
    // SAFETY: `[low, sp - 512)` is stack below this frame that nothing has
    // used yet (the caller's promise); the 512 bytes left are room for
    // `paint`'s own frame and, on Xtensa, the register windows spilled below
    // the stack pointer.
    unsafe { paint(low, sp - 512) };
}
