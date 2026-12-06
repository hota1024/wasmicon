//! A queue of whole lines and whole guest writes for an output that must
//! never wait (docs/decisions.md A-11, A-18, docs/TODO.md §5-11).
//!
//! The USB console of a port takes lines from `Serial::write_line` and the
//! guest's bytes from `Serial::write_console`, and sends them when the host
//! reads. It must not hold the firmware up when no host reads, so an entry
//! (a line, or one guest write) that does not fit is dropped whole and
//! counted, and the count goes out as a line of its own once there is room.
//! The end of the queue is kept for the firmware's lines, so a trap reason
//! still fits after a guest has filled it. A firmware line after a guest
//! write that left its line open starts with a line end of its own
//! (docs/console-proposal.md §4). An entry leaves the queue only once the
//! host has taken all of it (`advance`), and `restart` sends the first entry
//! again from its start when a session ends in the middle of it.
//!
//! The queue knows nothing of the peripheral: a port copies packets out with
//! `peek` and reports what the host took with `advance`. First written for
//! `ports/rp2350/src/usb.rs`; tests/line_queue.rs runs it against a
//! simulated host.

use crate::fmt::Buf;
use crate::serial::{LINE_END, LineKind, LineStart};

/// The default size of the queue. The guest log and the firmware lines are
/// short; this holds the boot lines until a host opens the port. A port short
/// of RAM picks a smaller `N` (the ESP ports, docs/TODO.md §1.4).
pub const QUEUE_LEN: usize = 8 * 1024;

/// Room at the end of the queue that only firmware lines may use. Holds a
/// trap reason and the dropped count.
pub const FIRMWARE_RESERVE: usize = 256;

/// The room a line of `kind` must leave free, or `None` for a line the USB
/// console does not carry: the trace stays on UART0 (docs/TODO.md §5-11).
/// A guest write leaves `FIRMWARE_RESERVE` free.
#[must_use]
pub fn reserve(kind: LineKind) -> Option<usize> {
    match kind {
        LineKind::Trace => None,
        LineKind::Firmware => Some(0),
    }
}

/// Length of a queued entry, before its bytes.
const HEADER: usize = 2;

/// The longest dropped count: a line end for a guest's open line (2),
/// "wasmicon: usb console dropped " (30 bytes), ten digits, " writes" (7)
/// and the line end (2).
const NOTE_MAX: usize = 51;

/// A ring of entries, each a little-endian `u16` length and the bytes: a
/// line with its line end, or a guest write as it was written.
pub struct LineQueue<const N: usize = QUEUE_LEN> {
    buf: [u8; N],
    head: usize,
    len: usize,
    /// Bytes of the first entry the host has taken.
    sent: usize,
    /// Entries dropped since the last count went out.
    dropped: u32,
    /// The last guest write queued did not end its line.
    open: LineStart,
}

impl<const N: usize> LineQueue<N> {
    /// An empty queue.
    #[must_use]
    pub const fn new() -> Self {
        // A line's length is stored as a `u16` (`put_line`), and a line that
        // fits is shorter than the queue.
        const {
            assert!(
                N <= u16::MAX as usize,
                "a LineQueue holds at most 65535 bytes"
            )
        };
        LineQueue {
            buf: [0; N],
            head: 0,
            len: 0,
            sent: 0,
            dropped: 0,
            open: LineStart::new(),
        }
    }

    /// Nothing is queued.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn free(&self) -> usize {
        N - self.len
    }

    /// Adds `parts` and a line end, leaving `reserve` bytes free, or counts the
    /// line as dropped. A count still waiting goes in first, and only with the
    /// line, so the count stands where the gap is and two counts never meet.
    /// After a guest write that left its line open the line starts with a
    /// line end of its own.
    pub fn push(&mut self, parts: &[&[u8]], reserve: usize) {
        let line = LINE_END.len() + parts.iter().map(|p| p.len()).sum::<usize>() + LINE_END.len();
        if self.room_for(line, reserve) {
            self.note_dropped(0);
            let lead = self.open.firmware();
            self.put_entry(&[&[lead], parts, &[LINE_END]]);
        }
    }

    /// Adds one guest write as it is, leaving `FIRMWARE_RESERVE` bytes free,
    /// or counts it as dropped. Empty `data` adds nothing.
    pub fn push_guest(&mut self, data: &[u8]) {
        if data.is_empty() || !self.room_for(data.len(), FIRMWARE_RESERVE) {
            return;
        }
        self.note_dropped(0);
        self.put_entry(&[&[data]]);
        self.open.guest(data);
    }

    /// Whether an entry of at most `len` bytes and a count still waiting fit
    /// with `reserve` bytes left over; counts the entry as dropped if not.
    fn room_for(&mut self, len: usize, reserve: usize) -> bool {
        let note = if self.dropped > 0 {
            HEADER + NOTE_MAX
        } else {
            0
        };
        if note + HEADER + len + reserve > self.free() || HEADER + len > N {
            self.dropped = self.dropped.saturating_add(1);
            return false;
        }
        true
    }

    /// Queues the count of dropped lines, if any and if it fits with `reserve`
    /// bytes left over.
    pub fn note_dropped(&mut self, reserve: usize) {
        if self.dropped == 0 || HEADER + NOTE_MAX + reserve > self.free() {
            return;
        }
        let mut raw = [0u8; NOTE_MAX];
        let mut note = Buf::new(&mut raw);
        note.str("wasmicon: usb console dropped ");
        note.u32(self.dropped);
        note.str(if self.dropped == 1 {
            " write"
        } else {
            " writes"
        });
        let lead = self.open.firmware();
        self.put_entry(&[&[lead, note.as_bytes(), LINE_END]]);
        self.dropped = 0;
    }

    /// Writes one entry, the concatenation of `groups`, which fits.
    fn put_entry(&mut self, groups: &[&[&[u8]]]) {
        let len: usize = groups.iter().flat_map(|g| g.iter()).map(|p| p.len()).sum();
        // An entry that fits is shorter than the queue, and `new` holds the
        // queue to `u16::MAX` bytes, so `u16` holds it.
        self.put(&(len as u16).to_le_bytes());
        for part in groups.iter().flat_map(|g| g.iter()) {
            self.put(part);
        }
    }

    fn put(&mut self, bytes: &[u8]) {
        let at = (self.head + self.len) % N;
        let first = bytes.len().min(N - at);
        self.buf[at..at + first].copy_from_slice(&bytes[..first]);
        self.buf[..bytes.len() - first].copy_from_slice(&bytes[first..]);
        self.len += bytes.len();
    }

    fn get(&self, at: usize, out: &mut [u8]) {
        let at = at % N;
        let first = out.len().min(N - at);
        let n = out.len();
        out[..first].copy_from_slice(&self.buf[at..at + first]);
        out[first..].copy_from_slice(&self.buf[..n - first]);
    }

    /// Length of the first entry, if any.
    fn first_len(&self) -> Option<usize> {
        if self.len == 0 {
            return None;
        }
        let mut raw = [0u8; HEADER];
        self.get(self.head, &mut raw);
        Some(usize::from(u16::from_le_bytes(raw)))
    }

    /// Copies the next bytes of the first entry the host has not taken into
    /// `out`, as many as fit. Returns how many; 0 when the queue is empty.
    #[must_use]
    pub fn peek(&self, out: &mut [u8]) -> usize {
        let Some(line) = self.first_len() else {
            return 0;
        };
        let n = (line - self.sent).min(out.len());
        self.get(self.head + HEADER + self.sent, &mut out[..n]);
        n
    }

    /// The host took `n` more bytes of the first entry; the entry leaves the
    /// queue once all of it is taken.
    pub fn advance(&mut self, n: usize) {
        let Some(line) = self.first_len() else { return };
        self.sent += n;
        if self.sent >= line {
            self.head = (self.head + HEADER + line) % N;
            self.len -= HEADER + line;
            self.sent = 0;
        }
    }

    /// Sends the first entry again from its start.
    pub fn restart(&mut self) {
        self.sent = 0;
    }
}

impl<const N: usize> Default for LineQueue<N> {
    fn default() -> Self {
        Self::new()
    }
}
