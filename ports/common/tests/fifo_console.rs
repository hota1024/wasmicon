//! Locks in how `fifo_console` feeds a FIFO that sends one packet at a time
//! and empties only when a host reads: it never waits, the boot lines wait in
//! the queue, a trap reason gets out after a guest filled the queue with
//! `log`, and a transfer that ends on a full packet ends with a zero-length
//! one.

use wasmicon_port::fifo_console::{FifoConsole, PACKET, TxFifo};
use wasmicon_port::line_queue::LineQueue;
use wasmicon_port::serial::LineKind;

/// The USB-Serial-JTAG as the console sees it: bytes go into the packet being
/// built, `send` hands it to the host, and until the host has taken it the
/// FIFO is not ready for the next.
#[derive(Default)]
struct Fifo {
    /// The packet being built.
    building: Vec<u8>,
    /// A packet sent and not yet taken by the host.
    in_flight: Option<Vec<u8>>,
    /// The sizes of the packets the host took, a zero-length one as 0.
    packets: Vec<usize>,
    /// What the host read.
    read: Vec<u8>,
    /// Calls to `ready`, to show an idle poll asks nothing of the FIFO.
    readies: usize,
    /// Calls to `discard_input`.
    discards: usize,
}

impl TxFifo for Fifo {
    fn ready(&mut self) -> bool {
        self.readies += 1;
        self.in_flight.is_none()
    }
    fn put(&mut self, byte: u8) {
        assert!(self.in_flight.is_none(), "put while a packet is in flight");
        assert!(self.building.len() < PACKET, "put into a full FIFO");
        self.building.push(byte);
    }
    fn send(&mut self) {
        assert!(self.in_flight.is_none(), "send while a packet is in flight");
        self.in_flight = Some(std::mem::take(&mut self.building));
    }
    fn discard_input(&mut self) {
        self.discards += 1;
    }
}

impl Fifo {
    /// The host takes the packet in flight, if any. Returns whether it took one.
    fn host_takes(&mut self) -> bool {
        let Some(p) = self.in_flight.take() else {
            return false;
        };
        self.packets.push(p.len());
        self.read.extend(p);
        true
    }
}

type Console<'q> = FifoConsole<'q, Fifo, 1024>;

/// The host reads every packet, and the port polls after each, until
/// nothing more comes.
fn host_reads(c: &mut Console) {
    while c.fifo_mut().host_takes() {
        c.poll();
    }
}

fn text(c: &mut Console) -> String {
    String::from_utf8(c.fifo_mut().read.clone()).expect("ASCII")
}

#[test]
fn nothing_waits_without_a_host() {
    let mut q = LineQueue::new();
    let mut c = Console::new(Fifo::default(), &mut q);
    for i in 0..1000u32 {
        c.write_line(LineKind::Log, &[b"[wasm] line ", i.to_string().as_bytes()]);
    }
    c.write_line(LineKind::Firmware, &[b"wasmicon: unreachable [trap]"]);
    for _ in 0..100 {
        c.poll();
    }
    // The first line went to the FIFO as a packet of its own, and nothing
    // after it: the host never took it.
    let f = c.fifo_mut();
    assert_eq!(f.in_flight.as_deref(), Some(&b"[wasm] line 0\r\n"[..]));
    assert!(f.building.is_empty());
    assert!(f.packets.is_empty());
}

#[test]
fn a_trap_after_a_full_fifo_reaches_the_host_once_it_reads() {
    let mut q = LineQueue::new();
    let mut c = Console::new(Fifo::default(), &mut q);
    for i in 0..1000u32 {
        c.write_line(LineKind::Log, &[b"[wasm] line ", i.to_string().as_bytes()]);
    }
    c.write_line(LineKind::Firmware, &[b"wasmicon: unreachable [trap]"]);
    // The firmware halts here and keeps polling (`idle::halt`); the host
    // opens the port later.
    host_reads(&mut c);
    let t = text(&mut c);
    assert!(t.starts_with("[wasm] line 0\r\n"), "{}", &t[..40]);
    assert!(
        t.contains("wasmicon: usb console dropped "),
        "the count is there"
    );
    assert!(
        t.ends_with("wasmicon: unreachable [trap]\r\n"),
        "the trap reason is last"
    );
}

#[test]
fn a_transfer_ending_on_a_full_packet_ends_with_a_zero_length_one() {
    let mut q = LineQueue::new();
    let mut c = Console::new(Fifo::default(), &mut q);
    // 62 bytes and the line end: exactly one packet.
    c.write_line(LineKind::Log, &[&[b'x'; 62]]);
    host_reads(&mut c);
    assert_eq!(c.fifo_mut().packets, [PACKET, 0]);
    // The zero-length packet is sent once, not on every poll after it.
    c.poll();
    assert!(c.fifo_mut().in_flight.is_none());
    assert_eq!(c.fifo_mut().packets, [PACKET, 0]);
}

#[test]
fn a_short_last_packet_needs_no_zero_length_one() {
    let mut q = LineQueue::new();
    let mut c = Console::new(Fifo::default(), &mut q);
    // 72 bytes and the line end.
    c.write_line(LineKind::Log, &[&[b'x'; 72]]);
    host_reads(&mut c);
    assert_eq!(c.fifo_mut().packets, [PACKET, 10]);
}

#[test]
fn the_trace_never_reaches_the_fifo() {
    let mut q = LineQueue::new();
    let mut c = Console::new(Fifo::default(), &mut q);
    c.write_line(
        LineKind::Trace,
        &[b"> wasmicon:hal/log@0.1.0/log(2, \"x\")"],
    );
    let f = c.fifo_mut();
    assert!(f.in_flight.is_none() && f.building.is_empty());
}

#[test]
fn an_idle_poll_only_drops_input() {
    let mut q = LineQueue::new();
    let mut c = Console::new(Fifo::default(), &mut q);
    c.poll();
    c.write_line(LineKind::Trace, &[b"< 0"]);
    let f = c.fifo_mut();
    assert_eq!(f.readies, 0, "nothing queued: the FIFO is not asked");
    assert_eq!(f.discards, 2, "input is dropped on every poll");
}

#[test]
fn a_line_longer_than_the_fifo_goes_out_whole_while_the_host_reads() {
    let mut q = LineQueue::new();
    let mut c = Console::new(Fifo::default(), &mut q);
    let long = [b'x'; 150];
    c.write_line(LineKind::Log, &[&long]);
    host_reads(&mut c);
    let mut want = long.to_vec();
    want.extend_from_slice(b"\r\n");
    assert_eq!(c.fifo_mut().read, want);
    assert_eq!(c.fifo_mut().packets, [PACKET, PACKET, 24]);
}

#[test]
fn lines_share_a_packet() {
    let mut q = LineQueue::new();
    let mut c = Console::new(Fifo::default(), &mut q);
    // The first line goes out alone; the next two wait and then share one.
    c.write_line(LineKind::Firmware, &[b"wasmicon esp32c5"]);
    c.write_line(LineKind::Log, &[b"[wasm] a"]);
    c.write_line(LineKind::Log, &[b"[wasm] b"]);
    host_reads(&mut c);
    assert_eq!(text(&mut c), "wasmicon esp32c5\r\n[wasm] a\r\n[wasm] b\r\n");
    assert_eq!(c.fifo_mut().packets, [18, 20]);
}
