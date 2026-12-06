//! The guest's console input: bytes the PC sent, kept for `console.read`
//! (wit/console.wit, docs/console-proposal.md §5).
//!
//! - Input is kept only once the app imports `console.read` (`keep`); before
//!   that, and for any other app, a port drops what the PC sends, so a
//!   terminal that types into a board never stalls.
//! - `keep` empties the buffer, so bytes sent before the app started never
//!   reach it; a port drops what its peripheral still holds at that moment
//!   too. `release` stops keeping once the app is over.
//! - The buffer never overruns: a port moves bytes in only while there is
//!   room (`room`) and otherwise leaves them in the USB peripheral, which
//!   refuses further packets until it is read, so the PC waits.

/// The default size of the buffer.
pub const INPUT_LEN: usize = 256;

/// A ring of the bytes the PC sent, oldest first.
pub struct ConsoleIn<const N: usize = INPUT_LEN> {
    buf: [u8; N],
    head: usize,
    len: usize,
    keep: bool,
}

impl<const N: usize> ConsoleIn<N> {
    /// An empty buffer that keeps nothing yet.
    #[must_use]
    pub const fn new() -> Self {
        ConsoleIn {
            buf: [0; N],
            head: 0,
            len: 0,
            keep: false,
        }
    }

    /// Keeps what the PC sends from now on, and drops what is buffered.
    pub fn keep(&mut self) {
        self.keep = true;
        self.head = 0;
        self.len = 0;
    }

    /// Drops input again, and what is buffered: the app is over.
    pub fn release(&mut self) {
        self.keep = false;
        self.head = 0;
        self.len = 0;
    }

    /// Whether input is kept (the app imports `console.read`).
    #[must_use]
    pub fn keeping(&self) -> bool {
        self.keep
    }

    /// How many more bytes fit.
    #[must_use]
    pub fn room(&self) -> usize {
        N - self.len
    }

    /// Adds `bytes`, as many as fit; the caller asked `room` first. Does
    /// nothing while input is not kept.
    pub fn push(&mut self, bytes: &[u8]) {
        if !self.keep {
            return;
        }
        for &b in bytes.iter().take(self.room()) {
            self.buf[(self.head + self.len) % N] = b;
            self.len += 1;
        }
    }

    /// Takes exactly `out.len()` bytes if that many are buffered and returns
    /// true; otherwise takes nothing and returns false.
    pub fn take(&mut self, out: &mut [u8]) -> bool {
        if out.len() > self.len {
            return false;
        }
        for b in out.iter_mut() {
            *b = self.buf[self.head];
            self.head = (self.head + 1) % N;
            self.len -= 1;
        }
        true
    }
}

impl<const N: usize> Default for ConsoleIn<N> {
    fn default() -> Self {
        Self::new()
    }
}
