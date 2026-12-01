//! Measuring the native stack's peak (`stack-stats` in the ESP ports).
//!
//! The firmware fills the unused part of its stack with `PAINT` at boot;
//! later, `verify/stack-peak.sh` reads the stack through the debug probe and
//! finds the lowest word that no longer holds `PAINT`. Reading from the host
//! works while the app runs, so an app that never returns is measured too.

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

/// The bytes of a stack `[low, high)` that have been used, from the words read
/// back over it in address order: from the lowest word that is not `PAINT` up
/// to `high`. `None` when every word still holds `PAINT`.
#[must_use]
pub fn used(low: usize, high: usize, words: &[u32]) -> Option<usize> {
    let first = words.iter().position(|w| *w != PAINT)?;
    Some(high - (low + first * 4))
}
