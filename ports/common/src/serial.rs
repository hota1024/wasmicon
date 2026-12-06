//! Serial output of the ports: the firmware's lines and the guest's console.
//!
//! Every line the firmware prints goes through `Serial::write_line` whole: the
//! trace and the firmware's own messages (banner, slot lines, trap reason).
//! An output that may drop (a USB console of docs/decisions.md A-18, which
//! must not hang without a host) can then drop a whole line and never cut one
//! in two, which would glue the next trace line to its tail
//! (docs/TODO.md §5-11). The kind lets an output pick what it carries.
//!
//! The guest's `console.write` is bytes, not lines (wit/console.wit), and
//! goes through `Serial::write_console`. A guest may leave a line open, so an
//! output that carries both starts each firmware line on a line of its own
//! (`LineStart`): the trap reason is never glued to a guest's prompt.

/// What a line is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LineKind {
    /// A trace line (docs/abi-spec.md §9).
    Trace,
    /// The firmware's own output: banner, identity, slot lines, trap reason,
    /// probe output.
    Firmware,
}

/// End of every line.
pub const LINE_END: &[u8] = b"\r\n";

/// The baud rate of UART0 on every port, and the one `wasmicon monitor`
/// reads at. 921600 is the owner's starting point (docs/TODO.md §5-11): at
/// 115200 the trace capped every `trace` build, since UART0 writes block. The
/// boot ROM of the ESP chips keeps printing at 115200, so its lines turn to
/// noise at this speed; that is accepted.
pub const UART_BAUD: u32 = 921_600;

/// Serial output of a port.
pub trait Serial {
    /// Writes `parts` back to back as one line and ends it with `LINE_END`.
    /// `parts` hold no line end themselves.
    fn write_line(&mut self, kind: LineKind, parts: &[&[u8]]);

    /// Writes the guest's `console.write` bytes as they are, to the outputs
    /// that carry the console: the USB console, and UART0 where no trace
    /// shares it (docs/console-proposal.md §3.3). Never waits for a host.
    fn write_console(&mut self, data: &[u8]);

    /// Keeps what the PC sends on the console from now on (the app imports
    /// `console.read`). Does nothing by default: an output with no input.
    fn keep_input(&mut self) {}

    /// Drops input again, and what is buffered: the app is over. Does
    /// nothing by default.
    fn release_input(&mut self) {}

    /// Takes exactly `out.len()` bytes the PC sent, if that many are
    /// buffered, and returns whether it did. Never waits. False by default.
    fn take_input(&mut self, _out: &mut [u8]) -> bool {
        false
    }

    /// Lets an output that sends in the background, with no interrupt of its
    /// own, move queued bytes on while the firmware waits (`sleep`, parking).
    /// Does nothing by default.
    fn poll(&mut self) {}
}

/// Hands `parts`, then `LINE_END`, to `write` in order. For a `Serial` impl
/// over a byte stream, so every port ends lines the same way.
pub fn write_parts<F: FnMut(&[u8])>(parts: &[&[u8]], mut write: F) {
    for part in parts {
        write(part);
    }
    write(LINE_END);
}

/// Whether an output that carries the guest's console bytes is at the start
/// of a line, so a firmware line written next needs no line end before it.
pub struct LineStart(bool);

impl LineStart {
    /// At the start of a line: nothing has been written.
    #[must_use]
    pub const fn new() -> Self {
        LineStart(true)
    }

    /// Notes guest bytes written to the output. Empty `data` changes nothing.
    pub fn guest(&mut self, data: &[u8]) {
        if let Some(&last) = data.last() {
            self.0 = last == b'\n';
        }
    }

    /// Notes a firmware line about to be written, and returns the line end
    /// to write before it: `LINE_END` when a guest left a line open, else
    /// nothing.
    pub fn firmware(&mut self) -> &'static [u8] {
        if core::mem::replace(&mut self.0, true) {
            b""
        } else {
            LINE_END
        }
    }
}

impl Default for LineStart {
    fn default() -> Self {
        Self::new()
    }
}

/// Start of the line a port writes where lines are missing
/// (docs/abi-spec.md §9): `! dropped <n>`. It starts with neither `>` nor
/// `<`, so a tool that keeps only trace lines skips it; `wasmicon trace diff`
/// looks for it.
pub const DROPPED_MARK: &str = "! dropped ";

/// How long a line waits for room while a reader is attached before it is
/// dropped anyway, and the output is taken as stalled. A debugger can be
/// attached without reading the output (gdb, a one-shot `probe-rs read`),
/// and the chip may keep saying a debugger is attached after probe-rs has
/// gone; then no room ever comes, and the firmware must not stop for it. A
/// probe that reads makes room far sooner: the slowest one measured drains
/// 4 KiB in about 75 ms (docs/verification-report.md §55).
pub const WAIT_LIMIT_US: u64 = 1_000_000;

/// An output that takes a write whole or not at all, drained by a reader
/// that may or may not be there: RTT (the trace of the ESP ports).
pub trait Lossy {
    /// Writes all of `bytes` and returns true, or writes nothing and
    /// returns false.
    fn try_write(&mut self, bytes: &[u8]) -> bool;
    /// Whether a reader may be draining the output now (a debugger is
    /// attached). Asked again on every retry, so a reader that leaves while
    /// a line waits lets it go.
    fn reader_attached(&mut self) -> bool;
    /// A monotonic clock in microseconds, for `WAIT_LIMIT_US`.
    fn now_us(&mut self) -> u64;
}

/// Counts the lines an output dropped and writes the mark for them.
///
/// For a `Lossy` output: a line waits for room only while a reader is
/// attached, and is dropped otherwise, so the firmware never stops for a
/// probe that is not there. A wait that runs out (`WAIT_LIMIT_US`) marks the
/// output stalled: later lines are dropped without waiting until a write
/// goes in again, so a reader that stopped reading costs one wait, not one
/// per line. The next line that
/// goes out is preceded by `! dropped <n>`, so a capture that started late
/// says where lines are missing instead of reading as a different trace.
#[derive(Default)]
pub struct Drops {
    pending: u32,
    /// A wait ran out and no write has gone in since.
    stalled: bool,
}

impl Drops {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            pending: 0,
            stalled: false,
        }
    }

    /// Puts `parts` and `LINE_END` together in `buf` and sends them as one
    /// line (`send`). A line longer than `buf` is cut before its end, which
    /// is always kept, and never split into two writes: a dropped write never
    /// leaves half a line to glue to the next. `buf` must hold `LINE_END`.
    pub fn send_parts(&mut self, parts: &[&[u8]], buf: &mut [u8], out: &mut impl Lossy) {
        let room = buf.len() - LINE_END.len();
        let mut len = 0;
        for part in parts {
            let n = part.len().min(room - len);
            buf[len..len + n].copy_from_slice(&part[..n]);
            len += n;
        }
        buf[len..len + LINE_END.len()].copy_from_slice(LINE_END);
        self.send(&buf[..len + LINE_END.len()], out);
    }

    /// Sends one whole line (line end included). The mark goes first when
    /// lines are pending; a line never goes out without its mark, so it
    /// counts as dropped when the mark does not go out.
    pub fn send(&mut self, line: &[u8], out: &mut impl Lossy) {
        if self.pending > 0 {
            let mut buf = [0u8; 24];
            let mut mark = crate::fmt::Buf::new(&mut buf);
            mark.str(DROPPED_MARK);
            mark.u32(self.pending);
            mark.bytes(LINE_END);
            if !self.wait_write(out, mark.as_bytes()) {
                self.pending = self.pending.saturating_add(1);
                return;
            }
            self.pending = 0;
        }
        if !self.wait_write(out, line) {
            self.pending = self.pending.saturating_add(1);
        }
    }

    /// Writes `bytes`, retrying while a reader is attached, for at most
    /// `WAIT_LIMIT_US`, and not at all while the output is stalled. Returns
    /// whether they went out.
    fn wait_write(&mut self, out: &mut impl Lossy, bytes: &[u8]) -> bool {
        let mut since = None;
        loop {
            if out.try_write(bytes) {
                self.stalled = false;
                return true;
            }
            if self.stalled || !out.reader_attached() {
                return false;
            }
            let now = out.now_us();
            let start = *since.get_or_insert(now);
            if now.saturating_sub(start) >= WAIT_LIMIT_US {
                self.stalled = true;
                return false;
            }
            core::hint::spin_loop();
        }
    }
}
