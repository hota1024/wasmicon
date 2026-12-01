//! A USB console fed from a `LineQueue` into a small transmit FIFO, polled
//! instead of driven by an interrupt (docs/decisions.md A-18,
//! docs/TODO.md §5-11).
//!
//! This is the ESP ports' USB-Serial-JTAG: a 64-byte FIFO that goes out as
//! one packet when the port marks it done, and that the host empties when it
//! reads. There is no DTR the firmware can see. The ESP32-P4 v1.0 cannot
//! enable an interrupt at all (docs/TODO.md §1.3.2), so the queue moves on
//! only when the port calls `write_line` or `poll`: on every line, the trace
//! included, while the guest sleeps and while the firmware parks
//! (`idle::halt`). A guest that computes for long without a line or a sleep
//! leaves its last lines queued until then.
//!
//! One packet is in the FIFO at a time: the next goes in only once the host
//! has taken the last (`TxFifo::ready`). A packet of the full 64 bytes is
//! followed by a short one, empty if nothing else is queued, since a host
//! holds back a transfer that ends on a full packet (as the RP2350's console
//! does in `ports/rp2350/src/usb.rs`). Bytes count as sent once they are in
//! the FIFO: nothing takes them back, so bytes in the FIFO when the port
//! closes or the cable goes reach the next reader, and a line longer than the
//! FIFO can be cut at a session boundary. The ROM's own output can leave a
//! fragment there too.

use crate::line_queue::{self, FIRMWARE_RESERVE, LineQueue};
use crate::serial::LineKind;

/// The bytes one packet holds, the most `poll` puts before `send`.
pub const PACKET: usize = 64;

/// The transmit side of a USB serial peripheral that sends one packet at a
/// time from a FIFO.
pub trait TxFifo {
    /// The host has taken the last packet sent, so a new one may go in.
    /// Never waits.
    fn ready(&mut self) -> bool;
    /// Puts one byte into the packet being built. Only after `ready`, and at
    /// most `PACKET` times before `send`.
    fn put(&mut self, byte: u8);
    /// Hands what was put to the host as one packet; with nothing put, a
    /// zero-length packet.
    fn send(&mut self);
    /// Drops what the host sent, so a terminal that types never stalls on a
    /// full receive FIFO. The console carries nothing in.
    fn discard_input(&mut self) {}
}

/// The console: the FIFO and the queue it feeds. The queue is borrowed, so
/// a port keeps it in a static where it likes and the console stays small.
pub struct FifoConsole<'q, F, const N: usize> {
    fifo: F,
    queue: &'q mut LineQueue<N>,
    /// The last packet was full, so a short one (empty if nothing is left)
    /// must follow to end the transfer.
    full: bool,
}

impl<'q, F: TxFifo, const N: usize> FifoConsole<'q, F, N> {
    #[must_use]
    pub fn new(fifo: F, queue: &'q mut LineQueue<N>) -> Self {
        FifoConsole {
            fifo,
            queue,
            full: false,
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

    /// Puts the next packet into the FIFO if the host has taken the last one.
    /// Never waits. With nothing queued and no packet owed it copies nothing
    /// and asks the FIFO only to drop input, so it is cheap on every line.
    pub fn poll(&mut self) {
        self.fifo.discard_input();
        // Sending made room: the dropped count need not wait for a new line.
        self.queue.note_dropped(FIRMWARE_RESERVE);
        if self.queue.is_empty() && !self.full {
            return;
        }
        if !self.fifo.ready() {
            return;
        }
        let mut chunk = [0u8; PACKET];
        let mut n = 0;
        while n < PACKET {
            let got = self.queue.peek(&mut chunk[..PACKET - n]);
            if got == 0 {
                break;
            }
            for &b in &chunk[..got] {
                self.fifo.put(b);
            }
            // Bytes in the FIFO count as taken: nothing takes them back.
            self.queue.advance(got);
            n += got;
        }
        // With `n == 0` this is the zero-length packet a full one owes.
        self.fifo.send();
        self.full = n == PACKET;
    }
}
