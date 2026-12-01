//! Locks in how `fifo_console` feeds a FIFO that empties only when a host
//! reads: it never waits, the boot lines wait in the queue, and a trap reason
//! gets out after a guest filled the queue with `log`.

use wasmicon_port::fifo_console::{FifoConsole, TxFifo};
use wasmicon_port::serial::LineKind;

/// A 64-byte FIFO and what a host has read from it.
#[derive(Default)]
struct Fifo {
    held: Vec<u8>,
    read: Vec<u8>,
    sends: usize,
}

impl TxFifo for Fifo {
    fn has_room(&self) -> bool {
        self.held.len() < 64
    }
    fn put(&mut self, byte: u8) {
        assert!(self.has_room(), "put into a full FIFO");
        self.held.push(byte);
    }
    fn send(&mut self) {
        self.sends += 1;
    }
}

type Console = FifoConsole<Fifo, 1024>;

/// The host reads everything the FIFO holds, then the console is polled.
fn host_reads(c: &mut Console) {
    for _ in 0..100 {
        let f = c.fifo_mut();
        let held = std::mem::take(&mut f.held);
        f.read.extend(held);
        c.poll();
    }
}

#[test]
fn nothing_waits_without_a_host() {
    let mut c = Console::new(Fifo::default());
    for i in 0..1000u32 {
        c.write_line(LineKind::Log, &[b"[wasm] line ", i.to_string().as_bytes()]);
    }
    c.write_line(LineKind::Firmware, &[b"wasmicon: unreachable [trap]"]);
    // Only the FIFO's 64 bytes left the queue; the rest waits or was counted.
    assert_eq!(c.fifo_mut().held.len(), 64);
    host_reads(&mut c);
    let text = String::from_utf8(c.fifo_mut().read.clone()).expect("ASCII");
    assert!(text.starts_with("[wasm] line 0\r\n"), "{}", &text[..40]);
    assert!(
        text.contains("wasmicon: usb console dropped "),
        "the count is there"
    );
    assert!(
        text.ends_with("wasmicon: unreachable [trap]\r\n"),
        "the trap reason is last"
    );
}

#[test]
fn the_trace_never_reaches_the_fifo() {
    let mut c = Console::new(Fifo::default());
    c.write_line(
        LineKind::Trace,
        &[b"> wasmicon:hal/log@0.1.0/log(2, \"x\")"],
    );
    assert!(c.fifo_mut().held.is_empty());
    assert_eq!(c.fifo_mut().sends, 0, "nothing to send");
}

#[test]
fn a_line_longer_than_the_fifo_goes_out_whole_while_the_host_reads() {
    let mut c = Console::new(Fifo::default());
    let long = [b'x'; 150];
    c.write_line(LineKind::Log, &[&long]);
    host_reads(&mut c);
    let mut want = long.to_vec();
    want.extend_from_slice(b"\r\n");
    assert_eq!(c.fifo_mut().read, want);
}
