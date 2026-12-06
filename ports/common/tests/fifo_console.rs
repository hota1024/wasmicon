//! Locks in how `fifo_console` feeds a FIFO that sends one packet at a time
//! and empties only when a host reads: it never waits, the boot lines wait in
//! the queue, a trap reason gets out after a guest filled the queue, a
//! transfer that ends on a full packet ends with a zero-length one, and
//! input reaches `console.read` only for an app that reads, without loss.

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
    /// Calls to `read_input`.
    input_reads: usize,
    /// What the host sent and the port has not read: the receive FIFO, and
    /// behind it what the host waits to send while the FIFO is full.
    incoming: std::collections::VecDeque<u8>,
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
    fn read_input(&mut self, out: &mut [u8]) -> usize {
        self.input_reads += 1;
        let n = out.len().min(self.incoming.len());
        for (b, v) in out.iter_mut().zip(self.incoming.drain(..n)) {
            *b = v;
        }
        n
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
        c.write_guest(format!("[info] line {i}\r\n").as_bytes());
    }
    c.write_line(LineKind::Firmware, &[b"wasmicon: unreachable [trap]"]);
    for _ in 0..100 {
        c.poll();
    }
    // The first line went to the FIFO as a packet of its own, and nothing
    // after it: the host never took it.
    let f = c.fifo_mut();
    assert_eq!(f.in_flight.as_deref(), Some(&b"[info] line 0\r\n"[..]));
    assert!(f.building.is_empty());
    assert!(f.packets.is_empty());
}

#[test]
fn a_trap_after_a_full_fifo_reaches_the_host_once_it_reads() {
    let mut q = LineQueue::new();
    let mut c = Console::new(Fifo::default(), &mut q);
    for i in 0..1000u32 {
        c.write_guest(format!("[info] line {i}\r\n").as_bytes());
    }
    c.write_line(LineKind::Firmware, &[b"wasmicon: unreachable [trap]"]);
    // The firmware halts here and keeps polling (`idle::halt`); the host
    // opens the port later.
    host_reads(&mut c);
    let t = text(&mut c);
    assert!(t.starts_with("[info] line 0\r\n"), "{}", &t[..40]);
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
    // Exactly one packet.
    c.write_guest(&[b'x'; 64]);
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
    c.write_guest(&[b'x'; 74]);
    host_reads(&mut c);
    assert_eq!(c.fifo_mut().packets, [PACKET, 10]);
}

#[test]
fn the_trace_never_reaches_the_fifo() {
    let mut q = LineQueue::new();
    let mut c = Console::new(Fifo::default(), &mut q);
    c.write_line(
        LineKind::Trace,
        &[b"> wasmicon:hal/console@0.1.0/write(\"x\")"],
    );
    let f = c.fifo_mut();
    assert!(f.in_flight.is_none() && f.building.is_empty());
}

#[test]
fn an_idle_poll_asks_only_for_input() {
    let mut q = LineQueue::new();
    let mut c = Console::new(Fifo::default(), &mut q);
    c.poll();
    c.write_line(LineKind::Trace, &[b"< 0"]);
    let f = c.fifo_mut();
    assert_eq!(f.readies, 0, "nothing queued: the FIFO is not asked");
    assert_eq!(f.input_reads, 2, "input is looked at on every poll");
}

#[test]
fn a_line_longer_than_the_fifo_goes_out_whole_while_the_host_reads() {
    let mut q = LineQueue::new();
    let mut c = Console::new(Fifo::default(), &mut q);
    let mut long = vec![b'x'; 150];
    long.extend_from_slice(b"\r\n");
    c.write_guest(&long);
    host_reads(&mut c);
    assert_eq!(c.fifo_mut().read, long);
    assert_eq!(c.fifo_mut().packets, [PACKET, PACKET, 24]);
}

#[test]
fn lines_share_a_packet() {
    let mut q = LineQueue::new();
    let mut c = Console::new(Fifo::default(), &mut q);
    // The first line goes out alone; the next two wait and then share one.
    c.write_line(LineKind::Firmware, &[b"wasmicon esp32c5"]);
    c.write_guest(b"[info] a\r\n");
    c.write_guest(b"[info] b\r\n");
    host_reads(&mut c);
    assert_eq!(text(&mut c), "wasmicon esp32c5\r\n[info] a\r\n[info] b\r\n");
    assert_eq!(c.fifo_mut().packets, [18, 20]);
}

#[test]
fn a_firmware_line_after_an_open_guest_line_starts_a_line() {
    let mut q = LineQueue::new();
    let mut c = Console::new(Fifo::default(), &mut q);
    c.write_guest(b"> ");
    c.write_line(LineKind::Firmware, &[b"wasmicon: unreachable [trap]"]);
    host_reads(&mut c);
    assert_eq!(text(&mut c), "> \r\nwasmicon: unreachable [trap]\r\n");
}

#[test]
fn input_is_dropped_until_the_app_reads_the_console() {
    let mut q = LineQueue::new();
    let mut c = Console::new(Fifo::default(), &mut q);
    c.fifo_mut().incoming.extend(b"typed before");
    c.poll();
    assert!(
        c.fifo_mut().incoming.is_empty(),
        "dropped, so the host never stalls"
    );
    c.keep_input();
    c.fifo_mut().incoming.extend(b"hi");
    let mut two = [0u8; 2];
    assert!(c.take_input(&mut two));
    assert_eq!(&two, b"hi");
    assert!(!c.take_input(&mut two), "nothing more");
}

#[test]
fn bytes_left_in_the_fifo_before_the_app_reads_are_dropped() {
    let mut q = LineQueue::new();
    let mut c = Console::new(Fifo::default(), &mut q);
    // Typed while the firmware did not poll (decoding the app, say).
    c.fifo_mut().incoming.extend(b"typed before the app");
    c.keep_input();
    c.fifo_mut().incoming.extend(b"ok");
    let mut two = [0u8; 2];
    assert!(c.take_input(&mut two));
    assert_eq!(&two, b"ok");
}

#[test]
fn input_is_dropped_again_once_the_app_is_over() {
    let mut q = LineQueue::new();
    let mut c = Console::new(Fifo::default(), &mut q);
    c.keep_input();
    c.fifo_mut().incoming.extend([b'x'; 600]);
    c.poll();
    c.release_input();
    let mut one = [0u8; 1];
    assert!(!c.take_input(&mut one), "the buffer was emptied");
    for _ in 0..20 {
        c.poll();
    }
    assert!(
        c.fifo_mut().incoming.is_empty(),
        "a terminal typing into a halted board does not stall"
    );
}

#[test]
fn input_waits_in_the_fifo_while_the_buffer_is_full() {
    let mut q = LineQueue::new();
    let mut c = Console::new(Fifo::default(), &mut q);
    c.keep_input();
    let sent: Vec<u8> = (0..1000u32).map(|i| (i % 251) as u8).collect();
    c.fifo_mut().incoming.extend(&sent);
    c.poll();
    assert_eq!(
        c.fifo_mut().incoming.len(),
        1000 - wasmicon_port::console_in::INPUT_LEN,
        "the rest stays with the host"
    );
    let mut got = Vec::new();
    let mut chunk = [0u8; 32];
    while got.len() < sent.len() {
        assert!(c.take_input(&mut chunk[..8]), "at {}", got.len());
        got.extend_from_slice(&chunk[..8]);
    }
    assert_eq!(got, sent, "nothing lost, nothing reordered");
}
