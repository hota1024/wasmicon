//! Serial output of the ports, one line at a time.
//!
//! Every line the firmware prints goes through `Serial::write_line` whole: the
//! guest `log`, the trace, and the firmware's own messages (banner, slot lines,
//! trap reason). An output that may drop (the USB console of
//! docs/decisions.md A-11, which must not hang without a host) can then drop a
//! whole line and never cut one in two, which would glue the next trace line
//! to its tail (docs/TODO.md §5-11). The kind lets an output pick what it
//! carries. There is no method for bare bytes, so a caller cannot write half a
//! line.

/// What a line is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LineKind {
    /// A guest `log` call (`[wasm] ...`).
    Log,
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
    /// `parts` hold no line end themselves, with one exception: a `Log` line
    /// carries the guest's message as the guest wrote it, so a line end in it
    /// shows as more than one line on the wire (docs/TODO.md §5-11).
    fn write_line(&mut self, kind: LineKind, parts: &[&[u8]]);
}

/// Hands `parts`, then `LINE_END`, to `write` in order. For a `Serial` impl
/// over a byte stream, so every port ends lines the same way.
pub fn write_parts<F: FnMut(&[u8])>(parts: &[&[u8]], mut write: F) {
    for part in parts {
        write(part);
    }
    write(LINE_END);
}

/// Start of the line a port writes where trace lines are missing
/// (docs/abi-spec.md §9): `! dropped <n>`. It starts with neither `>` nor
/// `<`, so a tool that keeps only trace lines skips it; `wasmicon trace diff`
/// looks for it.
pub const DROPPED_MARK: &str = "! dropped ";

/// Counts the trace lines an output dropped and writes the mark for them.
///
/// For an output that drops a whole line when it has no room, such as RTT
/// with no debugger attached (`trace-rtt` in the ESP ports): the next line
/// that fits is preceded by `! dropped <n>`, so a capture that started late
/// says where lines are missing instead of reading as a different trace.
#[derive(Default)]
pub struct Drops {
    pending: u32,
}

impl Drops {
    #[must_use]
    pub const fn new() -> Self {
        Self { pending: 0 }
    }

    /// Sends one whole line (line end included) through `write`, which
    /// returns whether the output took all of it and must take nothing when
    /// it returns false. The mark goes first when lines are pending; a line
    /// never goes out without its mark, so it counts as dropped when the mark
    /// does not fit.
    pub fn send(&mut self, line: &[u8], mut write: impl FnMut(&[u8]) -> bool) {
        if self.pending > 0 {
            let mut buf = [0u8; 24];
            let mut mark = crate::fmt::Buf::new(&mut buf);
            mark.str(DROPPED_MARK);
            mark.u32(self.pending);
            mark.bytes(LINE_END);
            if !write(mark.as_bytes()) {
                self.pending = self.pending.saturating_add(1);
                return;
            }
            self.pending = 0;
        }
        if !write(line) {
            self.pending = self.pending.saturating_add(1);
        }
    }
}
