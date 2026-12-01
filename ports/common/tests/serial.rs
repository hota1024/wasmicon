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

/// An output with room for `room` more bytes, which takes a write whole or
/// not at all (RTT in `NoBlockSkip` mode).
struct Room {
    room: usize,
    out: Vec<u8>,
}

impl Room {
    fn write(&mut self, b: &[u8]) -> bool {
        if b.len() > self.room {
            return false;
        }
        self.room -= b.len();
        self.out.extend_from_slice(b);
        true
    }
}

#[test]
fn lines_that_fit_go_out_with_no_mark() {
    let mut drops = serial::Drops::new();
    let mut o = Room {
        room: 100,
        out: Vec::new(),
    };
    drops.send(b"> a\r\n", |b| o.write(b));
    drops.send(b"<\r\n", |b| o.write(b));
    assert_eq!(o.out, b"> a\r\n<\r\n");
}

#[test]
fn dropped_lines_are_marked_before_the_next_line_that_fits() {
    let mut drops = serial::Drops::new();
    let mut o = Room {
        room: 5,
        out: Vec::new(),
    };
    drops.send(b"> a\r\n", |b| o.write(b));
    drops.send(b"<\r\n", |b| o.write(b)); // no room left: dropped
    drops.send(b"> b\r\n", |b| o.write(b)); // dropped
    o.room = 100; // a reader caught up
    drops.send(b"<\r\n", |b| o.write(b));
    assert_eq!(o.out, b"> a\r\n! dropped 2\r\n<\r\n");
}

#[test]
fn a_line_whose_mark_does_not_fit_is_dropped_too() {
    let mut drops = serial::Drops::new();
    let mut o = Room {
        room: 0,
        out: Vec::new(),
    };
    drops.send(b"> a\r\n", |b| o.write(b));
    o.room = 5; // room for the line but not for `! dropped 1`
    drops.send(b"<\r\n", |b| o.write(b));
    assert!(o.out.is_empty());
    o.room = 100;
    drops.send(b"> b\r\n", |b| o.write(b));
    assert_eq!(o.out, b"! dropped 2\r\n> b\r\n");
}

#[test]
fn the_mark_starts_with_neither_trace_prefix() {
    assert!(!serial::DROPPED_MARK.starts_with(['>', '<']));
}
