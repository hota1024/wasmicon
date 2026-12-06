//! Locks in `wasmicon:hal/console` on the host (docs/abi-spec.md §7, §9):
//! `write` is traced as escaped text with a bare result line, `read` like
//! `uart.port.read`, and a replay feeds the reads.

mod common;

use common::wat_to_wasm;
use wasmicon_core::generated::ErrorCode;
use wasmicon_host::hal::{ConsoleEcho, ConsoleInput, UartReply};

fn run(input: ConsoleInput) -> wasmicon_host::Outcome {
    let wasm = wat_to_wasm("console.wat");
    let opts = wasmicon_host::Options {
        trace: true,
        console_echo: ConsoleEcho::Quiet,
        console_input: input,
        ..Default::default()
    };
    match wasmicon_host::run_wasm_opts(&wasm, opts) {
        Ok(out) => out,
        Err(e) => panic!("execution failed: {} [{}]", e.reason(), e.kind().name()),
    }
}

fn digit(code: ErrorCode) -> char {
    char::from(b'0' + code.status() as u8)
}

#[test]
fn reads_come_from_the_replay_and_are_traced() {
    let out = run(ConsoleInput::Replay(vec![UartReply::Bytes(b"ok".to_vec())]));
    let timeout = digit(ErrorCode::Timeout);
    let invalid = digit(ErrorCode::InvalidArgument);
    assert_eq!(
        String::from_utf8(out.console).expect("ASCII"),
        format!("> 0ok{timeout}{invalid}")
    );
    let c = "> wasmicon:hal/console@0.1.0/";
    let want = format!(
        "{c}write(\"> \")\n<\n\
         {c}read(2, 50)\n< 0 [len=2 data=0x6f6b]\n\
         {c}write(\"0\")\n<\n\
         {c}write(\"ok\")\n<\n\
         {c}read(2, 50)\n< {}\n\
         {c}write(\"{timeout}\")\n<\n\
         {c}read(0, 50)\n< {}\n\
         {c}write(\"{invalid}\")\n<\n",
        ErrorCode::Timeout.status(),
        ErrorCode::InvalidArgument.status(),
    );
    assert_eq!(out.trace, want);
}

#[test]
fn nothing_typed_times_every_read_out() {
    let out = run(ConsoleInput::Nothing);
    let t = digit(ErrorCode::Timeout);
    let i = digit(ErrorCode::InvalidArgument);
    assert_eq!(
        String::from_utf8(out.console).expect("ASCII"),
        format!("> {t}\0\0{t}{i}")
    );
}

/// A write whose escaped text is longer than `CONSOLE_TRACE_FULL` is traced
/// as its head, its length and its CRC-32, so the line never runs past the
/// ports' trace buffer; one at the limit is traced whole.
#[test]
fn a_long_write_is_folded_in_the_trace() {
    let wasm = wat_to_wasm("console_long.wat");
    let opts = wasmicon_host::Options {
        trace: true,
        console_echo: ConsoleEcho::Quiet,
        ..Default::default()
    };
    let out = match wasmicon_host::run_wasm_opts(&wasm, opts) {
        Ok(out) => out,
        Err(e) => panic!("execution failed: {} [{}]", e.reason(), e.kind().name()),
    };
    let calls: Vec<&str> = out.trace.lines().filter(|l| l.starts_with('>')).collect();
    let c = "> wasmicon:hal/console@0.1.0/write(";
    let a = vec![b'a'; 300];
    assert_eq!(
        calls[0],
        format!(
            "{c}\"{}\"..len=300 crc32={:08x})",
            "a".repeat(31),
            wasmicon_port::crc32(&a)
        )
    );
    let high: Vec<u8> = (0x80..0xc0).collect();
    let head: String = high[..31].iter().map(|b| format!("\\x{b:02x}")).collect();
    assert_eq!(
        calls[1],
        format!(
            "{c}\"{head}\"..len=64 crc32={:08x})",
            wasmicon_port::crc32(&high)
        )
    );
    assert_eq!(calls[2], format!("{c}\"{}\")", "\\r\\nx".repeat(24)));
    // 31 bytes that escape past the limit fold too, with all their bytes.
    let short: Vec<u8> = (0x80..0x9f).collect();
    let all: String = short.iter().map(|b| format!("\\x{b:02x}")).collect();
    assert_eq!(
        calls[3],
        format!(
            "{c}\"{all}\"..len=31 crc32={:08x})",
            wasmicon_port::crc32(&short)
        )
    );
    for line in out.trace.lines() {
        assert!(line.len() <= 2 * 160, "{line}");
    }
    assert_eq!(
        out.console.len(),
        300 + 64 + 72 + 31,
        "the bytes go out whole"
    );
}
