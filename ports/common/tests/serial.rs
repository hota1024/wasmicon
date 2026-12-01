//! Locks in the bytes of a line (`ports/common/src/serial.rs`).
//!
//! The five embedded ports write their UART0 lines through
//! `serial::write_parts`, so this is the byte stream UART0 carries there. A
//! change would change every captured trace. The host port prints through
//! `println!` and is not covered.

use wasmicon_port::serial;

fn bytes(parts: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    serial::write_parts(parts, |b| out.extend_from_slice(b));
    out
}

#[test]
fn parts_are_joined_and_end_in_crlf() {
    assert_eq!(bytes(&[b"[wasm] ", b"hello"]), b"[wasm] hello\r\n");
}

#[test]
fn no_parts_is_an_empty_line() {
    assert_eq!(bytes(&[]), b"\r\n");
}

/// A `Lossy` output with room for `room` more bytes: it takes a write whole
/// or not at all (RTT in `NoBlockSkip` mode). While `attached`, each retry
/// frees `drain` bytes, as a reading probe would; the clock moves 1 ms per
/// look, and `leaves_after` retries in, the reader goes away.
struct Room {
    room: usize,
    out: Vec<u8>,
    attached: bool,
    drain: usize,
    clock: u64,
    retries: u32,
    leaves_after: Option<u32>,
}

impl Room {
    fn new(room: usize) -> Self {
        Room {
            room,
            out: Vec::new(),
            attached: false,
            drain: 0,
            clock: 0,
            retries: 0,
            leaves_after: None,
        }
    }
}

impl serial::Lossy for Room {
    fn try_write(&mut self, b: &[u8]) -> bool {
        if b.len() > self.room {
            return false;
        }
        self.room -= b.len();
        self.out.extend_from_slice(b);
        true
    }
    fn reader_attached(&mut self) -> bool {
        self.retries += 1;
        if self.leaves_after.is_some_and(|n| self.retries > n) {
            self.attached = false;
        }
        if self.attached {
            self.room += self.drain;
        }
        self.attached
    }
    fn now_us(&mut self) -> u64 {
        self.clock += 1000;
        self.clock
    }
}

#[test]
fn lines_that_fit_go_out_with_no_mark() {
    let mut drops = serial::Drops::new();
    let mut o = Room::new(100);
    drops.send(b"> a\r\n", &mut o);
    drops.send(b"<\r\n", &mut o);
    assert_eq!(o.out, b"> a\r\n<\r\n");
}

#[test]
fn dropped_lines_are_marked_before_the_next_line_that_fits() {
    let mut drops = serial::Drops::new();
    let mut o = Room::new(5);
    drops.send(b"> a\r\n", &mut o);
    drops.send(b"<\r\n", &mut o); // no room, no reader: dropped
    drops.send(b"> b\r\n", &mut o); // dropped
    o.room = 100; // a reader caught up
    drops.send(b"<\r\n", &mut o);
    assert_eq!(o.out, b"> a\r\n! dropped 2\r\n<\r\n");
}

#[test]
fn a_line_whose_mark_does_not_fit_is_dropped_too() {
    let mut drops = serial::Drops::new();
    let mut o = Room::new(0);
    drops.send(b"> a\r\n", &mut o);
    o.room = 5; // room for the line but not for `! dropped 1`
    drops.send(b"<\r\n", &mut o);
    assert!(o.out.is_empty());
    o.room = 100;
    drops.send(b"> b\r\n", &mut o);
    assert_eq!(o.out, b"! dropped 2\r\n> b\r\n");
}

#[test]
fn a_line_waits_while_an_attached_reader_makes_room() {
    let mut drops = serial::Drops::new();
    let mut o = Room::new(0);
    o.attached = true;
    o.drain = 2; // three retries make room for `> a\r\n`
    drops.send(b"> a\r\n", &mut o);
    assert_eq!(o.out, b"> a\r\n");
}

#[test]
fn an_attached_reader_that_never_reads_is_given_up_on() {
    let mut drops = serial::Drops::new();
    let mut o = Room::new(0);
    o.attached = true; // attached, but no room ever comes (gdb, say)
    drops.send(b"> a\r\n", &mut o);
    assert!(o.out.is_empty());
    // Given up after WAIT_LIMIT_US on the 1 ms clock, not spinning forever.
    let waited_us = o.clock - 1000;
    assert!(waited_us >= serial::WAIT_LIMIT_US);
    assert!(waited_us < serial::WAIT_LIMIT_US + 2000);
    o.attached = false;
    o.room = 100;
    drops.send(b"<\r\n", &mut o);
    assert_eq!(o.out, b"! dropped 1\r\n<\r\n");
}

#[test]
fn after_one_wait_runs_out_lines_drop_without_waiting_until_a_write_goes_in() {
    // A probe stopped mid-read can leave the chip saying a debugger is
    // attached: one wait runs out, and the rest must not wait a second each.
    let mut drops = serial::Drops::new();
    let mut o = Room::new(0);
    o.attached = true;
    drops.send(b"> a\r\n", &mut o); // waits WAIT_LIMIT_US, dropped
    let after_first = o.clock;
    for _ in 0..100 {
        drops.send(b"> b\r\n", &mut o); // dropped at once
    }
    assert_eq!(o.clock, after_first, "a stalled output waited again");
    assert!(o.out.is_empty());
    // A reader drains it: the next write goes in, and waiting is back.
    o.room = 100;
    drops.send(b"<\r\n", &mut o);
    assert_eq!(o.out, b"! dropped 101\r\n<\r\n");
    o.room = 0;
    o.drain = 20;
    drops.send(b"> c\r\n", &mut o);
    assert!(o.out.ends_with(b"> c\r\n"), "waiting did not come back");
}

#[test]
fn a_reader_that_leaves_while_a_line_waits_lets_it_go() {
    let mut drops = serial::Drops::new();
    let mut o = Room::new(0);
    o.attached = true;
    o.leaves_after = Some(3); // the capture ends (Ctrl-C) three retries in
    drops.send(b"> a\r\n", &mut o);
    assert!(o.out.is_empty());
    assert_eq!(o.retries, 4);
}

#[test]
fn send_parts_ends_the_line_and_cuts_rather_than_splits() {
    let mut drops = serial::Drops::new();
    let mut o = Room::new(100);
    let mut buf = [0u8; 8];
    drops.send_parts(&[b"> ab", b"cd"], &mut buf, &mut o);
    // A line longer than the buffer is cut before its end, and still one
    // write.
    drops.send_parts(&[b"> abcdefgh"], &mut buf, &mut o);
    assert_eq!(o.out, b"> abcd\r\n> abcd\r\n");
}

#[test]
fn the_mark_starts_with_neither_trace_prefix() {
    assert!(!serial::DROPPED_MARK.starts_with(['>', '<']));
}
