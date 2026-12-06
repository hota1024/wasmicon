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
//!
//! Input moves on every poll too: into the `ConsoleIn` buffer while the app
//! reads the console and the buffer has room, left in the receive FIFO while
//! it has none (the peripheral then refuses the PC's packets, so the PC
//! waits), and dropped for an app that does not read.

use crate::console_in::ConsoleIn;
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
    /// Reads up to `out.len()` bytes the host sent from the receive FIFO
    /// and returns how many. Never waits. The default is for a FIFO that
    /// carries nothing in.
    fn read_input(&mut self, _out: &mut [u8]) -> usize {
        0
    }
}

/// The console: the FIFO and the queue it feeds. The queue is borrowed, so
/// a port keeps it in a static where it likes and the console stays small.
pub struct FifoConsole<'q, F, const N: usize> {
    fifo: F,
    queue: &'q mut LineQueue<N>,
    /// The last packet was full, so a short one (empty if nothing is left)
    /// must follow to end the transfer.
    full: bool,
    /// What the host sent, for `console.read`.
    input: ConsoleIn,
}

impl<'q, F: TxFifo, const N: usize> FifoConsole<'q, F, N> {
    #[must_use]
    pub fn new(fifo: F, queue: &'q mut LineQueue<N>) -> Self {
        FifoConsole {
            fifo,
            queue,
            full: false,
            input: ConsoleIn::new(),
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

    /// Queues one guest `console.write` and moves the queue on. Never waits.
    pub fn write_guest(&mut self, data: &[u8]) {
        self.queue.push_guest(data);
        self.poll();
    }

    /// Keeps what the host sends from now on (`ConsoleIn::keep`), after
    /// dropping what the receive FIFO still holds from before.
    pub fn keep_input(&mut self) {
        self.input.release();
        let mut chunk = [0u8; PACKET];
        while self.fifo.read_input(&mut chunk) > 0 {}
        self.input.keep();
    }

    /// Drops input again once the app is over (`ConsoleIn::release`).
    pub fn release_input(&mut self) {
        self.input.release();
    }

    /// Takes exactly `out.len()` bytes the host sent, if that many are
    /// buffered (`ConsoleIn::take`). Moves the FIFO on first.
    pub fn take_input(&mut self, out: &mut [u8]) -> bool {
        self.poll();
        self.input.take(out)
    }

    /// The FIFO, for a test that plays the host.
    #[doc(hidden)]
    pub fn fifo_mut(&mut self) -> &mut F {
        &mut self.fifo
    }

    /// Moves input on, then puts the next packet into the FIFO if the host
    /// has taken the last one. Never waits. With nothing queued and no
    /// packet owed it copies nothing, so it is cheap on every line.
    pub fn poll(&mut self) {
        self.move_input();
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

    /// Moves what the host sent into `input` while it has room, or drops
    /// one packet's worth when the app does not read the console.
    fn move_input(&mut self) {
        let mut chunk = [0u8; PACKET];
        if !self.input.keeping() {
            let _ = self.fifo.read_input(&mut chunk);
            return;
        }
        loop {
            let room = self.input.room().min(PACKET);
            if room == 0 {
                return;
            }
            let n = self.fifo.read_input(&mut chunk[..room]);
            if n == 0 {
                return;
            }
            self.input.push(&chunk[..n]);
        }
    }
}
