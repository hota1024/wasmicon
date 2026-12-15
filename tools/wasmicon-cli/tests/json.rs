//! `--json` (src/ui.rs): stdout holds one JSON document and nothing else,
//! whatever the command printed for a person, and its `ok` is the exit
//! status.

use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::Value;

/// The app of `tests/color.rs`: its trace is one host call, `run` writing
/// `hi` to the console. A file of its own per test (they run in parallel).
fn app(name: &str) -> PathBuf {
    let module = b"wasmicon:hal/console@0.1.0";
    let mut import = vec![0x01, module.len() as u8];
    import.extend_from_slice(module);
    import.extend_from_slice(&[0x05]);
    import.extend_from_slice(b"write");
    import.extend_from_slice(&[0x00, 0x00]); // a function of type 0

    let mut wasm = vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
    // type 0: (i32, i32) -> (), type 1: () -> ()
    wasm.extend_from_slice(&[
        0x01, 0x09, 0x02, 0x60, 0x02, 0x7f, 0x7f, 0x00, 0x60, 0x00, 0x00,
    ]);
    wasm.extend_from_slice(&[0x02, import.len() as u8]);
    wasm.extend_from_slice(&import);
    wasm.extend_from_slice(&[0x03, 0x02, 0x01, 0x01]); // one function of type 1
    wasm.extend_from_slice(&[0x05, 0x03, 0x01, 0x00, 0x01]); // memory 1
    wasm.extend_from_slice(&[0x07, 0x10, 0x02]); // export "run" and "memory"
    wasm.extend_from_slice(&[0x03, b'r', b'u', b'n', 0x00, 0x01]);
    wasm.extend_from_slice(&[0x06, b'm', b'e', b'm', b'o', b'r', b'y', 0x02, 0x00]);
    // run: i32.const 0, i32.const 2, call 0
    wasm.extend_from_slice(&[
        0x0a, 0x0a, 0x01, 0x08, 0x00, 0x41, 0x00, 0x41, 0x02, 0x10, 0x00, 0x0b,
    ]);
    // data: "hi" at address 0
    wasm.extend_from_slice(&[0x0b, 0x08, 0x01, 0x00, 0x41, 0x00, 0x0b, 0x02, b'h', b'i']);

    let path = scratch(name).join("app.wasm");
    std::fs::write(&path, wasm).expect("cannot write the app");
    path
}

/// An empty directory of the test's own.
fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("json-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("cannot create the scratch dir");
    dir
}

fn wasmicon(args: &[&str], dir: &std::path::Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_wasmicon"))
        .args(args)
        .current_dir(dir)
        .env_remove("NO_COLOR")
        .env_remove("CLICOLOR_FORCE")
        .env_remove("CLICOLOR")
        .output()
        .expect("cannot run wasmicon")
}

/// Runs `args` with `--json` and returns the document, after checking what
/// holds for every command: stdout is one JSON object and nothing else, it
/// names the command, and `ok` is the exit status.
fn document(args: &[&str], dir: &std::path::Path) -> Value {
    let mut all = args.to_vec();
    all.push("--json");
    let out = wasmicon(&all, dir);
    let doc: Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{args:?}: stdout is not one JSON value ({e}): {out:?}"));
    assert!(
        doc["command"]
            .as_str()
            .is_some_and(|c| c.starts_with(args[0])),
        "{args:?}: {doc}"
    );
    assert_eq!(
        doc["ok"].as_bool(),
        Some(out.status.success()),
        "{args:?}: {doc}"
    );
    assert!(
        out.status.code().is_some_and(|c| c <= 1),
        "{args:?}: {out:?}"
    );
    doc
}

#[test]
fn every_command_that_needs_no_board_gives_one_document() {
    let dir = scratch("every_command");
    let app = app("every_command_app");
    let a = app.to_str().unwrap();
    let log = dir.join("a.log");
    let trace = wasmicon(&["run", a, "--trace"], &dir);
    std::fs::write(&log, &trace.stdout).unwrap();
    let log = log.to_str().unwrap();
    let out = dir.join("app.slot");
    for args in [
        &["check", a][..],
        &["check", a, "--board", "esp32s3"],
        &["run", a],
        &["run", a, "--trace"],
        &["pack", a, "--board", "rp2350", "-o", out.to_str().unwrap()],
        &["trace", "diff", log, log],
        &["doctor"],
        &["boards"],
        &["slots", a],
        &["fw", "list"],
        &["new", dir.join("made").to_str().unwrap()],
    ] {
        let doc = document(args, &dir);
        assert_eq!(doc["ok"], true, "{args:?}: {doc}");
    }
}

#[test]
fn the_command_is_named_as_typed() {
    let dir = scratch("named");
    assert_eq!(document(&["fw", "list"], &dir)["command"], "fw list");
    assert_eq!(document(&["doctor"], &dir)["command"], "doctor");
}

#[test]
fn a_failing_command_still_gives_a_document_with_its_error() {
    let dir = scratch("failing");
    let doc = document(&["check", "no-such-app.wasm"], &dir);
    assert_eq!(doc["ok"], false);
    assert!(
        doc["error"].as_str().unwrap().contains("no-such-app.wasm"),
        "{doc}"
    );
    // The person still reads it on stderr.
    let out = wasmicon(&["check", "no-such-app.wasm", "--json"], &dir);
    assert!(String::from_utf8_lossy(&out.stderr).starts_with("wasmicon: "));
}

#[test]
fn a_usage_error_gives_no_document() {
    let dir = scratch("usage");
    let out = wasmicon(&["check", "--json"], &dir);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty(), "{out:?}");
}

#[test]
fn the_document_is_never_styled_and_the_report_moves_to_stderr() {
    let dir = scratch("styled");
    let app = app("styled_app");
    let a = app.to_str().unwrap();
    let out = wasmicon(&["check", a, "--json", "--color", "always"], &dir);
    assert!(!out.stdout.contains(&0x1b), "{out:?}");
    serde_json::from_slice::<Value>(&out.stdout).expect("one JSON value");
    // The report a person reads is on stderr, as styled as asked.
    let report = String::from_utf8_lossy(&out.stderr);
    assert!(
        report.contains("[esp32s3]") && report.contains('\x1b'),
        "{report}"
    );
}

#[test]
fn check_gives_the_verdict_of_each_board() {
    let dir = scratch("check");
    let app = app("check_app");
    let doc = document(&["check", app.to_str().unwrap(), "--board", "rp2350"], &dir);
    let boards = doc["boards"].as_array().unwrap();
    assert_eq!(boards.len(), 1);
    assert_eq!(boards[0]["board"], "rp2350");
    assert_eq!(boards[0]["ok"], true);
    assert_eq!(doc["module"]["memory_pages"], 1);
    let imports = doc["module"]["imports"].as_array().unwrap();
    assert_eq!(imports[0]["module"], "wasmicon:hal/console@0.1.0");
    assert_eq!(imports[0]["name"], "write");
    assert_eq!(imports[0]["ok"], true);
}

#[test]
fn slots_gives_bytes_not_words() {
    let dir = scratch("slots");
    let app = app("slots_app");
    let doc = document(&["slots", app.to_str().unwrap(), "--board", "rp2040"], &dir);
    let b = &doc["boards"][0];
    assert_eq!(b["board"], "rp2040");
    assert_eq!(b["slot"]["capacity"], 64 * 1024);
    assert_eq!(b["slot"]["fits"], true);
    let arena = &b["arena"];
    assert_eq!(arena["memory"], 64 * 1024);
    assert_eq!(
        arena["used"].as_u64().unwrap(),
        arena["app_copy"].as_u64().unwrap()
            + arena["runtime"].as_u64().unwrap()
            + arena["memory"].as_u64().unwrap()
    );
}
