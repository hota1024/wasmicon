//! The parts of a port's UART receive ring that need no hardware: its size,
//! when a received byte becomes visible, and the stall watchdog of the
//! ESP32-P4.
//!
//! - The ESP ports receive UART1 through UHCI DMA into a ring of descriptors
//!   that the port polls, with no interrupt (docs/guest-uart-proposal.md §5.3).
//!   `RING_DESCS` and `RING_CHUNK` size it so that it keeps the minimum
//!   wit/uart.wit promises: 4096 bytes, or 32 bursts separated by an idle line.
//! - A byte is visible to `uart.port.read` only once its descriptor closes:
//!   when `RING_CHUNK` bytes are in it, or when the line has been idle for
//!   `rx_idle_bits` bit times. Both bound how late a read on an ESP board can
//!   see a byte that has arrived, so they are kept small (`RING_CHUNK`).
//! - `StallWatch` decides when the ESP32-P4's ring has stalled: the DMA says it
//!   finished a descriptor, and no new descriptor becomes visible to the port
//!   within `STALL_US`. Only the P4 runs it (docs/verification-report.md §72
//!   and docs/verification-report.md §80).

/// Bytes per DMA descriptor. UHCI closes a descriptor at this length
/// (`chunk_limit`) or when the line goes idle (`rx_idle_bits`).
///
/// This is how long a byte of a stream with no idle gap can stay invisible:
/// until 31 more bytes have arrived, 31 frame times (258 ms at 1200 baud
/// 8N1, 32 ms at 9600, 2.7 ms at 115200). A sender that pauses between bytes
/// for just under the idle time stretches that to 31 times (frame time plus
/// idle time), 0.88 s at 1200 baud. No register of the GDMA counts the bytes
/// of the descriptor it is filling, so a smaller bound needs smaller
/// descriptors: more of them for the same 4096 bytes, and a longer list for
/// `available_bytes` to walk at every poll. 32 bytes is the trade-off.
pub const RING_CHUNK: usize = 32;

/// Descriptors in the ring: enough for what wit/uart.wit promises, 4096
/// bytes or 32 bursts separated by an idle line, whichever fills first.
///
/// Each burst starts a new descriptor (the idle line closed the one before),
/// so a burst of `b` bytes takes `ceil(b / RING_CHUNK)` descriptors. Up to
/// 32 bursts of 4096 bytes in all then take at most `4096 / RING_CHUNK + 31`
/// = 159: one partly filled descriptor per burst, beyond the full ones. One
/// more, since the DMA may stop as soon as it enters the last descriptor,
/// before a byte is lost, and the ring has to report a loss only past the
/// promise. UHCI closes no empty descriptor after one that filled up
/// (docs/verification-report.md §80), so none of them is needed for that.
pub const RING_DESCS: usize = 160;

/// Bytes in the ring's data buffer.
pub const RING_LEN: usize = RING_CHUNK * RING_DESCS;

// The ring holds what wit/uart.wit promises before the DMA can stop: 32
// bursts of 4096 bytes in all, each with one partly filled descriptor, and
// one descriptor more.
const _: () = assert!(RING_DESCS > 4096_usize.div_ceil(RING_CHUNK) + 31);
// A descriptor's length field has 12 bits.
const _: () = assert!(RING_CHUNK <= 4095);
// The idle threshold's bounds: above one 12-bit frame, inside the 10-bit
// `RX_IDLE_THRHD` field.
const _: () = assert!(RX_IDLE_MIN_BITS > 12 && RX_IDLE_MAX_BITS < 1024);

/// The idle time after which UHCI closes the descriptor being filled, aimed
/// at, in microseconds (`rx_idle_bits`).
pub const RX_IDLE_US: u32 = 2_000;

/// The fewest bit times `rx_idle_bits` returns: two frames of the longest
/// format (start, 8 data, parity, 2 stop bits).
///
/// The chips' manuals say only that the frame ends when the receiver "takes
/// more time to receive one byte" than the threshold. Above one frame,
/// back-to-back bytes never close a descriptor between them, whether the count
/// starts at a byte's start bit or after its stop bit; a second frame leaves
/// room for a sender that leaves a few bit times between bytes.
pub const RX_IDLE_MIN_BITS: u16 = 24;

/// The most bit times `rx_idle_bits` returns: 256, the reset value of the
/// chips' `RX_IDLE_THRHD` (a 10-bit field).
pub const RX_IDLE_MAX_BITS: u16 = 256;

/// Returns the ESP UART's `RX_IDLE_THRHD` for `baud`: how many bit times the
/// line must be idle before UHCI closes the descriptor being filled, which
/// makes the bytes in it visible.
///
/// `RX_IDLE_US` in bit times, within `RX_IDLE_MIN_BITS` ..
/// `RX_IDLE_MAX_BITS`. The last byte of a burst is visible that long after
/// its stop bit: 20.0 ms at 1200 baud (24 bits), 2.5 ms at 9600 (24 bits),
/// 2.0 ms at 115200 (230 bits), 0.28 ms at 921600 and 0.26 ms at 1000000
/// (256 bits). The reset value, 256 bit times everywhere, made it 213 ms at
/// 1200 baud. The bound follows from the register's definition; it is not a
/// measurement. Time rather than a fixed count of bit times keeps the
/// threshold at about 2 ms from 115200 baud up, so that a pause of the
/// sender shorter than that does not split a burst into more descriptors
/// at the rates where 2 ms is short anyway.
#[must_use]
pub fn rx_idle_bits(baud: u32) -> u16 {
    let bits = u64::from(baud) * u64::from(RX_IDLE_US) / 1_000_000;
    let bits = bits.clamp(u64::from(RX_IDLE_MIN_BITS), u64::from(RX_IDLE_MAX_BITS));
    u16::try_from(bits).unwrap_or(RX_IDLE_MAX_BITS)
}

/// How long a finished descriptor may stay invisible before `StallWatch`
/// calls the ring stalled, in microseconds.
///
/// The DMA writes a descriptor back before it raises its done status, so in a
/// working ring the bytes are visible at the first poll after the status, and
/// any bound well above a poll interval works. 30 ms stays below the 44 ms a
/// 4 KiB ring lasts at 921600 baud, so the watchdog fires before the bytes
/// behind the stalled descriptor overrun the ring, and above the probe-rs
/// polling stops on the P4 (docs/verification-report.md §72): a halt between
/// two polls only delays the check, since the clock starts at a poll that saw
/// the mismatch, not at the last byte.
pub const STALL_US: u64 = 30_000;

/// Watches the ESP32-P4's receive ring for a stall: a descriptor the DMA has
/// finished that never becomes visible, so the bytes behind it stay hidden.
///
/// The stall of docs/verification-report.md §72 was esp-hal's ring writing
/// its descriptors back over what the DMA had written
/// (docs/verification-report.md §77); the port's own ring no longer does, and
/// the watch never fired on it (docs/verification-report.md §80). It stays as a
/// guard: a ring that stalls for any other reason would otherwise hide every
/// byte behind it, with no `io`, until the guest closes the port. The watch
/// needs no sender to be running: it starts its clock only when the DMA
/// reports a finished descriptor that the port cannot see, so an idle line
/// never trips it.
///
/// Progress is counted in descriptors, not bytes: a descriptor closed with no
/// byte in it still counts, so it cannot look like a stall.
///
/// One case it misses: the DMA's status is one bit, so when the stalled
/// descriptor and one before it finish between two polls and the earlier one
/// shows up at the next poll, the watch sees progress. The stall then shows
/// only when the DMA finishes another descriptor, that is, when more bytes
/// arrive (docs/TODO.md §4).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct StallWatch {
    /// Descriptors the port has seen closed so far: taken plus available.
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
    /// `visible` is the descriptors the port has taken since the ring started
    /// plus the closed ones it can take now; it never decreases while the
    /// ring runs.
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
