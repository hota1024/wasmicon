//! Locks in the promises of `line_queue` (docs/TODO.md §5-11): every line
//! reaches the host once and whole, or is counted as dropped, and a session
//! never opens in the middle of a line.
//!
//! The host is simulated: packets of up to 64 bytes, taken at random, with
//! bus resets (the packet in flight is lost) and ports closed between two
//! packets. The case a port cannot avoid, a port closed while a packet sits
//! on the endpoint, is left out; the port documents it.

use wasmicon_port::line_queue::{FIRMWARE_RESERVE, LineQueue, QUEUE_LEN, reserve};
use wasmicon_port::serial::LineKind;

const PACKET: usize = 64;
const DROPPED: &[u8] = b"wasmicon: usb console dropped ";

/// xorshift64: the same rounds every time.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// The lines in `bytes`, without their CR LF; a cut last line is left out.
fn whole_lines(bytes: &[u8]) -> Vec<&[u8]> {
    let mut lines: Vec<&[u8]> = bytes.split(|b| *b == b'\n').collect();
    lines.pop();
    lines
        .into_iter()
        .map(|l| l.strip_suffix(b"\r").expect("every line ends in CR LF"))
        .collect()
}

/// The number in a dropped-count line, checking its wording.
fn dropped_count(line: &[u8]) -> u32 {
    let rest = std::str::from_utf8(&line[DROPPED.len()..]).expect("ASCII");
    let (n, word) = rest.split_once(' ').expect("a number and a word");
    let n: u32 = n.parse().expect("a number");
    assert_eq!(word, if n == 1 { "write" } else { "writes" }, "{rest}");
    n
}

/// Takes everything still queued, as a host that reads to the end would.
fn rest_of(q: &mut LineQueue) -> Vec<u8> {
    let mut out = Vec::new();
    let mut packet = [0u8; PACKET];
    loop {
        let n = q.peek(&mut packet);
        if n == 0 {
            break;
        }
        out.extend_from_slice(&packet[..n]);
        q.advance(n);
    }
    out
}

#[test]
fn every_line_arrives_once_or_is_counted() {
    let mut rng = Rng(12345);
    for round in 0..200 {
        let mut q = Box::new(LineQueue::new());
        let mut sessions: Vec<Vec<u8>> = vec![Vec::new()];
        let mut in_flight: Option<usize> = None;
        let mut open = true;
        let mut pushed = 0u32;
        for _ in 0..20_000 {
            match rng.below(100) {
                0..=39 => {
                    // Each line repeats one letter, so a line glued to a
                    // cut one shows as mixed letters.
                    let body = vec![b'a' + (pushed % 26) as u8; rng.below(120) as usize];
                    if rng.below(20) == 0 {
                        q.push(&[b"L", &body], 0);
                    } else {
                        q.push_guest(&[&b"L"[..], &body, b"\r\n"].concat());
                    }
                    pushed += 1;
                }
                40..=89 => {
                    if let Some(n) = in_flight.take() {
                        let mut packet = [0u8; PACKET];
                        let got = q.peek(&mut packet[..n]);
                        assert_eq!(got, n, "round {round}: the packet changed under the host");
                        sessions
                            .last_mut()
                            .expect("a session")
                            .extend_from_slice(&packet[..n]);
                        q.advance(n);
                    }
                    q.note_dropped(FIRMWARE_RESERVE);
                    if open {
                        let mut packet = [0u8; PACKET];
                        let n = q.peek(&mut packet);
                        if n > 0 {
                            in_flight = Some(n);
                        }
                    }
                }
                90..=93 => {
                    // Bus reset: the packet on the endpoint is lost.
                    in_flight = None;
                    q.restart();
                    sessions.push(Vec::new());
                }
                94..=97 => {
                    if open && in_flight.is_none() {
                        q.restart();
                        open = false;
                        sessions.push(Vec::new());
                    }
                }
                _ => open = true,
            }
        }
        // What was still queued, as one more session after a reset. A count
        // that did not fit goes in once the rest has gone out.
        q.restart();
        let mut last = rest_of(&mut q);
        q.note_dropped(0);
        last.extend(rest_of(&mut q));
        sessions.push(last);

        let mut delivered = 0u32;
        let mut counted = 0u32;
        for (i, session) in sessions.iter().enumerate() {
            for line in whole_lines(session) {
                if line.starts_with(DROPPED) {
                    counted += dropped_count(line);
                    continue;
                }
                assert!(
                    line.first() == Some(&b'L'),
                    "round {round}: session {i} starts in the middle of a line"
                );
                let letter = line.get(1).copied();
                assert!(
                    line[1..].iter().all(|b| Some(*b) == letter),
                    "round {round}: two lines glued together"
                );
                delivered += 1;
            }
        }
        assert_eq!(
            delivered + counted,
            pushed,
            "round {round}: {delivered} delivered + {counted} counted"
        );
    }
}

#[test]
fn the_trace_is_not_queued() {
    assert_eq!(reserve(LineKind::Trace), None);
    assert_eq!(reserve(LineKind::Firmware), Some(0));
}

#[test]
fn a_trap_reason_fits_after_the_guest_filled_the_queue() {
    let mut q = Box::new(LineQueue::new());
    let mut line = vec![b'x'; 60];
    line.extend_from_slice(b"\r\n");
    for _ in 0..QUEUE_LEN {
        q.push_guest(&line);
    }
    q.push(&[b"wasmicon: unreachable [trap]"], 0);
    let out = rest_of(&mut q);
    let lines = whole_lines(&out);
    assert!(
        lines[lines.len() - 2].starts_with(DROPPED),
        "the count comes first"
    );
    assert_eq!(lines[lines.len() - 1], b"wasmicon: unreachable [trap]");
}

#[test]
fn one_dropped_line_is_singular_and_counts_never_meet() {
    let mut q = Box::new(LineQueue::new());
    let big = vec![b'x'; QUEUE_LEN];
    q.push(&[&big], 0);
    q.push(&[b"short"], 0);
    let out = rest_of(&mut q);
    let lines = whole_lines(&out);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(dropped_count(lines[0]), 1);
    assert_eq!(lines[1], b"short");
}

#[test]
fn the_count_and_a_firmware_line_start_a_line_after_an_open_guest_write() {
    let mut q = Box::new(LineQueue::<512>::new());
    q.push_guest(b"prompt> ");
    // Does not fit with the reserve: counted.
    q.push_guest(&[b'y'; 300]);
    q.push(&[b"wasmicon: unreachable [trap]"], 0);
    let mut out = Vec::new();
    let mut packet = [0u8; PACKET];
    loop {
        let n = q.peek(&mut packet);
        if n == 0 {
            break;
        }
        out.extend_from_slice(&packet[..n]);
        q.advance(n);
    }
    assert_eq!(
        out,
        b"prompt> \r\nwasmicon: usb console dropped 1 write\r\nwasmicon: unreachable [trap]\r\n"
    );
}

#[test]
fn a_guest_write_goes_out_as_written() {
    let mut q = Box::new(LineQueue::new());
    q.push_guest(b"no line end");
    q.push_guest(b"");
    q.push_guest(b", still none");
    assert_eq!(rest_of(&mut q), b"no line end, still none");
}
