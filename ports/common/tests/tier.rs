//! Locks in which tier runs an app (docs/decisions.md A-14).
//!
//! `cargo test -p wasmicon-port` alone builds the runtime without the `jit`
//! feature, the way an interpreter-only firmware does; the root workspace
//! turns it on through the host port. Both runs take this test, one branch
//! each.

use wasmicon_core::{Arena, decode, jit, validate};
use wasmicon_port::profile;
use wasmicon_port::serial::{LineKind, Serial};
use wasmicon_port::tier;

/// The lines the firmware would print.
struct Lines(Vec<Vec<u8>>);

impl Serial for Lines {
    fn write_line(&mut self, _kind: LineKind, parts: &[&[u8]]) {
        self.0.push(parts.concat());
    }

    fn write_console(&mut self, _data: &[u8]) {}
}

/// An empty module: enough to compile, since the choice is under test.
const EMPTY: &[u8] = b"\0asm\x01\0\0\0";

/// Runs `tier::compile` and returns whether it compiled and what it printed.
fn choose(want: bool) -> (bool, Vec<Vec<u8>>) {
    // A board's real sizes: validation takes its tables from them.
    let p = &profile::RP2350;
    let mut buf = vec![0u8; p.arena];
    let mut scratch_buf = vec![0u8; p.scratch];
    let mut arena = Arena::new(&mut buf);
    let mut scratch = Arena::new(&mut scratch_buf);
    let config = &p.config;
    let Ok(m) = decode::decode(EMPTY, &mut arena) else {
        panic!("decode failed");
    };
    let v = match validate::validate(&m, config, &mut arena, &mut scratch) {
        Ok(v) => v,
        Err(e) => panic!("validate failed: {}", e.reason()),
    };
    let mut lines = Lines(Vec::new());
    match tier::compile(want, &m, &v, &mut arena, &mut scratch, &mut lines) {
        Ok(c) => (c.is_some(), lines.0),
        Err(e) => panic!("compile failed: {}", e.reason()),
    }
}

#[test]
fn an_app_that_asks_for_the_jit_gets_it_or_hears_why_not() {
    let (compiled, lines) = choose(true);
    if jit::AVAILABLE {
        assert!(compiled);
        assert!(lines.is_empty());
    } else {
        // Interpreted, and the boot log says why.
        assert!(!compiled);
        assert_eq!(lines, [tier::NOT_BUILT_IN.to_vec()]);
    }
}

#[test]
fn an_app_that_does_not_ask_is_interpreted_quietly() {
    assert_eq!(choose(false), (false, Vec::new()));
}
