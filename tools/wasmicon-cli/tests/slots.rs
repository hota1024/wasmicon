//! `wasmicon slots` and `wasmicon boards` as the binary runs them.

use std::path::PathBuf;
use std::process::{Command, Output};

/// A module that only defines 3 pages of memory: more than rp2040 allows
/// (2 pages), within rp2350. A file of its own per test (they run in
/// parallel, and one test writing the file another is reading fails it).
fn three_pages(name: &str) -> PathBuf {
    let wasm: &[u8] = &[
        0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, // header
        0x01, 0x04, 0x01, 0x60, 0x00, 0x00, // type: () -> ()
        0x03, 0x02, 0x01, 0x00, // one function
        0x05, 0x03, 0x01, 0x00, 0x03, // memory 3
        0x07, 0x10, 0x02, 0x03, b'r', b'u', b'n', 0x00, 0x00, // export "run"
        0x06, b'm', b'e', b'm', b'o', b'r', b'y', 0x02, 0x00, // export "memory"
        0x0a, 0x04, 0x01, 0x02, 0x00, 0x0b, // code: empty
    ];
    let path =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("slots-three-pages-{name}.wasm"));
    std::fs::write(&path, wasm).expect("cannot write the app");
    path
}

fn wasmicon(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_wasmicon"))
        .args(args)
        .current_dir(env!("CARGO_TARGET_TMPDIR"))
        .output()
        .expect("cannot run wasmicon")
}

#[test]
fn slots_shows_room_per_board_and_fails_where_the_app_does_not_start() {
    let app = three_pages("slots_shows_room_per_board_and_fails_where_the_app_does_not_start");
    let out = wasmicon(&[
        "slots",
        app.to_str().unwrap(),
        "--board",
        "rp2040",
        "--board",
        "rp2350",
    ]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success(), "{text}");
    let rp2040 = &text[text.find("rp2040").unwrap()..text.find("rp2350").unwrap()];
    assert!(rp2040.contains("does not start: validate"), "{text}");
    let rp2350 = &text[text.find("rp2350").unwrap()..];
    assert!(rp2350.contains("63 B of 64 KiB"), "{text}");
    assert!(rp2350.contains("memory 3 pages (192 KiB)"), "{text}");
    assert!(rp2350.contains("app read from flash"), "{text}");
    // rp2350 allows 4 pages (its `max_memory_pages`), so one more, whatever
    // the arena has left.
    assert!(
        rp2350.contains("memory.grow can add 1 page (64 KiB)"),
        "{text}"
    );
}

#[test]
fn slots_passes_when_the_app_fits() {
    let app = three_pages("slots_passes_when_the_app_fits");
    let out = wasmicon(&["slots", app.to_str().unwrap(), "--board", "esp32s3"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}");
    // ESP32-S3 copies its slot into RAM, so the app is in the arena too.
    assert!(text.contains("app copy 47 B"), "{text}");
}

#[test]
fn slots_refuses_an_unknown_board() {
    let app = three_pages("slots_refuses_an_unknown_board");
    let out = wasmicon(&["slots", app.to_str().unwrap(), "--board", "nope"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("unknown board `nope`"));
}

#[test]
fn boards_lists_without_failing_and_takes_no_argument() {
    // Whatever is plugged in, listing is never a failure (none is an answer).
    let out = wasmicon(&["boards"]);
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("wasmicon fw current"));

    let out = wasmicon(&["boards", "x"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("unexpected argument 'x' found"));
}
