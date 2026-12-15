//! The command line of the `wasmicon` binary (src/main.rs): a help per
//! command, and the exit status that tells a usage error from a failure.

use std::process::{Command, Output};

fn wasmicon(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_wasmicon"))
        .args(args)
        .current_dir(env!("CARGO_TARGET_TMPDIR"))
        .env_remove("NO_COLOR")
        .env_remove("CLICOLOR_FORCE")
        .env_remove("CLICOLOR")
        .output()
        .expect("cannot run wasmicon")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn each_command_has_a_help_of_its_own() {
    for (cmd, option) in [
        (&["deploy"][..], "--flash-baud <n>"),
        (&["monitor"], "--console"),
        (&["trace", "replay"], "--touch"),
        (&["fw", "build"], "--backends <list>"),
        (&["slots"], "--no-jit"),
    ] {
        let mut args = cmd.to_vec();
        args.push("--help");
        let out = wasmicon(&args);
        assert!(out.status.success(), "{args:?}: {out:?}");
        let help = text(&out.stdout);
        assert!(
            help.contains(&format!("Usage: wasmicon {}", cmd.join(" "))),
            "{help}"
        );
        assert!(help.contains(option), "{args:?}: {help}");
        // Every command takes `--color` and `--json`, and its help says so.
        assert!(help.contains("--color <when>"), "{args:?}: {help}");
        assert!(help.contains("--json"), "{args:?}: {help}");
    }
}

#[test]
fn the_top_level_help_lists_every_command() {
    // Bare `wasmicon` prints it too, and passes.
    for args in [&["--help"][..], &[]] {
        let out = wasmicon(args);
        assert!(out.status.success(), "{out:?}");
        let help = text(&out.stdout);
        for cmd in [
            "new", "check", "run", "pack", "deploy", "assets", "monitor", "trace", "doctor",
            "boards", "slots", "fw",
        ] {
            assert!(help.contains(&format!("\n  {cmd} ")), "{cmd}: {help}");
        }
        assert!(help.contains("2 for a usage error"), "{help}");
    }
}

#[test]
fn the_version_names_the_binary() {
    let out = wasmicon(&["-V"]);
    assert!(out.status.success());
    assert_eq!(
        text(&out.stdout),
        format!("wasmicon {}\n", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn a_usage_error_exits_2_with_the_usage_of_its_command() {
    for (args, says) in [
        (&["check"][..], "<app.wasm>"),
        (
            &["check", "a.wasm", "--frob"],
            "unexpected argument '--frob'",
        ),
        (&["boards", "x"], "unexpected argument 'x'"),
        (
            &["trace", "replay", "a.log", "--touch", "--uart"],
            "cannot be used with",
        ),
        // Found after clap's parse, shown the same way.
        (
            &["monitor", "--uart"],
            "--uart reads UART0 of the ESP32 board",
        ),
        (
            &["deploy", "a.wasm", "-o", "x.log"],
            "needs --monitor without --no-run",
        ),
        (
            &["fw", "build", "--board", "rp2350"],
            "needs the version to fetch",
        ),
        // A board name is checked as any other value.
        (
            &["slots", "a.wasm", "--board", "nope"],
            "unknown board `nope`",
        ),
    ] {
        let out = wasmicon(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {out:?}");
        let e = text(&out.stderr);
        assert!(
            e.starts_with("error: ") && e.contains(says),
            "{args:?}: {e}"
        );
        // The usage of the command, or for a bad value, where to find it.
        assert!(
            e.contains(&format!("Usage: wasmicon {}", args[0])) || e.contains("try '--help'"),
            "{args:?}: {e}"
        );
    }
}

#[test]
fn a_bad_color_is_a_usage_error() {
    for args in [&["check", "--color", "red"][..], &["check", "--color"]] {
        let out = wasmicon(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {out:?}");
        assert!(
            text(&out.stderr).starts_with("error: `--color` "),
            "{out:?}"
        );
    }
}

#[test]
fn a_command_that_fails_exits_1() {
    let out = wasmicon(&["check", "no-such-app.wasm"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(text(&out.stderr).starts_with("wasmicon: "), "{out:?}");
}

#[test]
fn the_help_is_styled_only_when_asked() {
    let has_escape = |o: &Output| o.stdout.contains(&0x1b) || o.stderr.contains(&0x1b);
    assert!(!has_escape(&wasmicon(&["check", "--help"])));
    assert!(!has_escape(&wasmicon(&[
        "check", "--help", "--color", "never"
    ])));
    assert!(has_escape(&wasmicon(&[
        "check", "--help", "--color", "always"
    ])));
    // A usage error, too.
    assert!(has_escape(&wasmicon(&["--color=always", "check"])));
    assert!(!has_escape(&wasmicon(&["check"])));
}
