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
