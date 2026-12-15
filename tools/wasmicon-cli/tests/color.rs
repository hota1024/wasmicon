//! Styles reach a stream only where src/ui.rs says: status lines on a
//! terminal or with `--color always`, and never data (a trace on stdout).

use std::path::PathBuf;
use std::process::{Command, Output};

/// An app whose trace is one host call: `run` writes `hi` to the console.
/// Written out by hand like the module in `tests/run.rs`, to a file of its
/// own per test (they run in parallel); `time` calls would
/// not do, the trace leaves them out (docs/abi-spec.md §9).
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

    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("color-{name}.wasm"));
    std::fs::write(&path, wasm).expect("cannot write the app");
    path
}

/// Runs the binary with piped stdout and stderr and a clean color environment.
fn wasmicon(args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_wasmicon"));
    cmd.args(args)
        .current_dir(env!("CARGO_TARGET_TMPDIR"))
        .env_remove("NO_COLOR")
        .env_remove("CLICOLOR_FORCE")
        .env_remove("CLICOLOR");
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.output().expect("cannot run wasmicon")
}

fn has_escape(bytes: &[u8]) -> bool {
    bytes.contains(&0x1b)
}

#[test]
fn a_pipe_gets_no_styles_by_default() {
    let app = app("a_pipe_gets_no_styles_by_default");
    let out = wasmicon(&["check", app.to_str().unwrap(), "--board", "esp32s3"], &[]);
    assert!(out.status.success(), "{out:?}");
    assert!(!has_escape(&out.stdout) && !has_escape(&out.stderr));
}

#[test]
fn color_always_styles_status_lines() {
    let app = app("color_always_styles_status_lines");
    let out = wasmicon(
        &[
            "check",
            app.to_str().unwrap(),
            "--board",
            "esp32s3",
            "--color",
            "always",
        ],
        &[],
    );
    assert!(out.status.success(), "{out:?}");
    // Without this, the other tests would pass on a CLI that never styles.
    assert!(
        has_escape(&out.stdout),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );

    let out = wasmicon(&["bogus", "--color=always"], &[]);
    assert!(
        has_escape(&out.stderr),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn clicolor_force_styles_and_no_color_wins_over_it() {
    let app = app("clicolor_force_styles_and_no_color_wins_over_it");
    let args = ["check", app.to_str().unwrap(), "--board", "esp32s3"];
    let out = wasmicon(&args, &[("CLICOLOR_FORCE", "1")]);
    assert!(has_escape(&out.stdout));
    let out = wasmicon(&args, &[("CLICOLOR_FORCE", "1"), ("NO_COLOR", "1")]);
    assert!(!has_escape(&out.stdout));
}

#[test]
fn color_never_writes_no_styles() {
    let app = app("color_never_writes_no_styles");
    let out = wasmicon(
        &[
            "check",
            app.to_str().unwrap(),
            "--board",
            "esp32s3",
            "--color=never",
        ],
        &[("CLICOLOR_FORCE", "1")],
    );
    assert!(!has_escape(&out.stdout) && !has_escape(&out.stderr));
}

#[test]
fn a_trace_on_stdout_is_never_styled() {
    let app = app("a_trace_on_stdout_is_never_styled");
    let plain = wasmicon(&["run", app.to_str().unwrap(), "--trace"], &[]);
    let styled = wasmicon(
        &["run", app.to_str().unwrap(), "--trace", "--color", "always"],
        &[],
    );
    assert!(
        plain.status.success() && styled.status.success(),
        "{styled:?}"
    );
    assert!(
        String::from_utf8_lossy(&plain.stdout).contains("console@0.1.0/write(\"hi\")"),
        "{plain:?}"
    );
    // The trace is data (docs/abi-spec.md §9): the same bytes either way.
    assert_eq!(plain.stdout, styled.stdout);
}

#[test]
fn a_bad_color_value_is_refused() {
    let out = wasmicon(&["check", "--color", "red"], &[]);
    assert!(!out.status.success());
    let e = String::from_utf8_lossy(&out.stderr);
    assert!(
        e.contains("`--color` takes `auto`, `always` or `never`, not `red`"),
        "{e}"
    );
}

#[test]
fn trace_text_on_stderr_keeps_its_escapes() {
    // `trace diff` quotes the two diverging lines. A garbled capture can hold
    // an escape; stripping it would show two different lines as the same.
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let (a, b) = (dir.join("color-esc-a.log"), dir.join("color-esc-b.log"));
    std::fs::write(&a, "> x(\"\x1b[31m\")\n<\n").unwrap();
    std::fs::write(&b, "> x(\"\x1b[32m\")\n<\n").unwrap();
    let out = wasmicon(
        &["trace", "diff", a.to_str().unwrap(), b.to_str().unwrap()],
        &[],
    );
    assert!(!out.status.success());
    let e = String::from_utf8_lossy(&out.stderr);
    assert!(e.contains("\x1b[31m") && e.contains("\x1b[32m"), "{e:?}");
}
