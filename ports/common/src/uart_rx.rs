//! The parts of a port's UART receive ring that need no hardware: its size and
//! the stall watchdog of the ESP32-P4.
//!
//! - The ESP ports receive UART1 through UHCI DMA into a ring of descriptors
//!   that the port polls, with no interrupt (docs/guest-uart-proposal.md §5.3).
//!   `RING_DESCS` and `RING_CHUNK` size it so that it keeps the minimum
//!   wit/uart.wit promises: 4096 bytes, or 32 bursts separated by an idle line.
//! - `StallWatch` decides when the ESP32-P4's ring has stalled: the DMA says it
//!   finished a descriptor, and no new byte becomes visible to the port within
//!   `STALL_US` (docs/verification-report.md §72).

/// Bytes per DMA descriptor. UHCI closes a descriptor at this length
/// (`chunk_limit`) or when the line goes idle.
pub const RING_CHUNK: usize = 128;

/// Descriptors in the ring. One more than the 32 that wit/uart.wit promises:
/// the DMA may stop as soon as it finishes the last descriptor, before a byte
/// is lost, and the ring has to report a loss only past the promise.
pub const RING_DESCS: usize = 33;

/// Bytes in the ring's data buffer.
pub const RING_LEN: usize = RING_CHUNK * RING_DESCS;

// The ring holds at least what wit/uart.wit promises before the DMA can stop.
const _: () = assert!((RING_DESCS - 1) * RING_CHUNK >= 4096);
// A descriptor's length field has 12 bits.
const _: () = assert!(RING_CHUNK <= 4095);

/// How long a finished descriptor may stay invisible before `StallWatch`
/// calls the ring stalled, in microseconds.
///
/// The DMA writes a descriptor back before it raises its done status, so in a
/// working ring the bytes are visible at the first poll after the status, and
/// any bound well above a poll interval works. 30 ms is the bound the stage-0
/// spike used to find the stalls (docs/verification-report.md §72). It stays
/// below the 44 ms a 4 KiB ring lasts at 921600 baud, so the watchdog fires
/// before the bytes behind the stalled descriptor overrun the ring, and above
/// the longest probe-rs polling stop measured on the P4 (13.6 ms): a halt
/// between two polls only delays the check, since the clock starts at a poll
/// that saw the mismatch, not at the last byte.
pub const STALL_US: u64 = 30_000;

/// Watches the ESP32-P4's receive ring for a stall: a descriptor the DMA has
/// finished that never becomes visible, so the bytes behind it stay hidden.
///
/// The cause is not known (docs/verification-report.md §72). The watch needs
/// no sender to be running: it starts its clock only when the DMA reports a
/// finished descriptor that the port cannot see, so an idle line never trips
/// it.
///
/// One case it misses: the DMA's status is one bit, so when the stalled
/// descriptor and one before it finish between two polls and the earlier one
/// shows up at the next poll, the watch sees progress. The stall then shows
/// only when the DMA finishes another descriptor, that is, when more bytes
/// arrive (docs/TODO.md §4).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct StallWatch {
    /// Bytes the port has seen so far: taken plus available.
    seen: u64,
    /// The first poll at which the DMA had finished a descriptor that was not
    /// yet visible.
    since: Option<u64>,
}

impl StallWatch {
    /// Returns a watch for a ring that has just been (re)started.
    #[must_use]
    pub const fn new() -> Self {
        StallWatch {
            seen: 0,
            since: None,
        }
    }

    /// Returns whether the ring has stalled, at a poll at `now_us`.
    ///
    /// `visible` is the bytes the port has taken since the ring started plus
    /// the bytes it can take now; it never decreases while the ring runs.
    /// `dma_done` says whether the DMA finished a descriptor since the last
    /// poll (its done or EOF status), read and cleared after `visible`: a
    /// descriptor that finishes between the two reads then shows up at the
    /// next poll, and that stops the clock. Read the other way round, it
    /// would count as visible at this poll and as hidden at the next.
    pub fn stalled(&mut self, now_us: u64, dma_done: bool, visible: u64) -> bool {
        if visible > self.seen {
            // Whatever the DMA finished is visible (or the next poll sees the
            // rest and starts the clock then).
            self.seen = visible;
            self.since = None;
            return false;
        }
        if dma_done && self.since.is_none() {
            self.since = Some(now_us);
        }
        match self.since {
            Some(t) => now_us.saturating_sub(t) >= STALL_US,
            None => false,
        }
    }
}
