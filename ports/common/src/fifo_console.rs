//! A USB console fed from a `LineQueue` into a small transmit FIFO, polled
//! instead of driven by an interrupt (docs/decisions.md A-11,
//! docs/TODO.md §5-11).
//!
//! This is the ESP ports' USB-Serial-JTAG: a 64-byte FIFO the host empties
//! when it reads, with no per-packet "taken" notice and no DTR the firmware
//! can see. The ESP32-P4 v1.0 cannot enable an interrupt at all
//! (docs/TODO.md §1.3.2), so the queue moves on only when the port calls `write_line` or
//! `poll`: on every line, while the guest sleeps and while the firmware parks.
//! A guest that computes for long without a line or a sleep leaves its last
//! lines queued until then.
//!
//! What the FIFO holds waits there until a host reads, so the boot lines wait
//! for the host as they do on the RP2350. What it cannot do is take a byte
//! back: bytes already in the FIFO when the port closes or the cable goes
//! reach the next reader, so a line longer than the FIFO can be cut at a
//! session boundary. The ROM's own output can leave a fragment there too.

use crate::line_queue::{self, FIRMWARE_RESERVE, LineQueue};
use crate::serial::LineKind;

/// The transmit FIFO of a USB serial peripheral.
pub trait TxFifo {
    /// The FIFO takes at least one more byte.
    fn has_room(&self) -> bool;
    /// Puts one byte in. Only after `has_room`.
    fn put(&mut self, byte: u8);
    /// Marks what is in the FIFO as ready to go out.
    fn send(&mut self);
}

/// The console: the queue and the FIFO it feeds.
pub struct FifoConsole<F, const N: usize> {
    fifo: F,
    queue: LineQueue<N>,
}

impl<F: TxFifo, const N: usize> FifoConsole<F, N> {
    #[must_use]
    pub const fn new(fifo: F) -> Self {
        FifoConsole {
            fifo,
            queue: LineQueue::new(),
        }
    }

    /// Queues one line, unless it is a kind the console does not carry, and
    /// moves the queue on. Never waits.
    pub fn write_line(&mut self, kind: LineKind, parts: &[&[u8]]) {
        if let Some(reserve) = line_queue::reserve(kind) {
            self.queue.push(parts, reserve);
        }
        self.poll();
    }

    /// The FIFO, for a test that plays the host.
    #[doc(hidden)]
    pub fn fifo_mut(&mut self) -> &mut F {
        &mut self.fifo
    }

    /// Moves queued bytes into the FIFO while it has room. Never waits.
    pub fn poll(&mut self) {
        // Sending made room: the dropped count need not wait for a new line.
        self.queue.note_dropped(FIRMWARE_RESERVE);
        let mut moved = false;
        let mut chunk = [0u8; 64];
        loop {
            let n = self.queue.peek(&mut chunk);
            let mut put = 0;
            while put < n && self.fifo.has_room() {
                self.fifo.put(chunk[put]);
                put += 1;
            }
            // Bytes in the FIFO count as taken: there is no later notice.
            self.queue.advance(put);
            moved |= put > 0;
            if put == 0 || put < n {
                break;
            }
        }
        if moved {
            self.fifo.send();
        }
    }
}
