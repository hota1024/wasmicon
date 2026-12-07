// Included by each port's build.rs with `include!`. Embeds `git describe` of
// the built source as `WASMICON_GIT`, which the firmware reports at boot
// (docs/app-workflow.md §3.8).
//
// The `-dirty` suffix is kept on purpose. Firmware flashed from uncommitted
// changes must not report the same name as a committed build, or hardware
// records become ambiguous. So build.rs reruns whenever a source that goes
// into the firmware (the port itself, ports/common, runtime, wit) changes.
// Changes elsewhere (docs and so on) do not rerun it, so a dirty state that
// exists only there is not reflected until a source changes.

fn emit_git_describe() {
    emit_build_id();
    use std::process::Command;
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".into());
    let run = |args: &[&str]| -> Option<String> {
        let o = Command::new("git").args(args).current_dir(&dir).output().ok()?;
        o.status
            .success()
            .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    // Without git, or when building outside a repository, report "unknown"
    // rather than fail the build.
    let describe = run(&["describe", "--always", "--dirty", "--abbrev=7"])
        .unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=WASMICON_GIT={describe}");

    if let Some(git_dir) = run(&["rev-parse", "--absolute-git-dir"]) {
        for f in ["HEAD", "index", "packed-refs", "refs"] {
            println!("cargo:rerun-if-changed={git_dir}/{f}");
        }
    }
    for d in ["src", "../common/src", "../../runtime/src", "../../wit"] {
        println!("cargo:rerun-if-changed={dir}/{d}");
    }
}

// Embeds the build ID (docs/firmware-manager.md §4) as two strings that the
// identity line, the ESP app descriptor and the Pico binary info carry, so
// `wasmicon fw current` can read them from flash without running the
// firmware (docs/decisions.md A-15):
//
// - `WASMICON_BUILD`: the build name, `0.3.1` or `0.3.1+local.<hash>`, from the
//   environment variable of the same name that the release job and `fw build`
//   set; `<package version>+dev` for a build by hand, so that it never names
//   a release: a build of the source tree may leave backends out
//   (docs/firmware-manager.md §8) and differ from the tag, and with the
//   release's name a `[firmware]` pin or the CLI's lookup of the installed
//   build would take it for the release
// - `WASMICON_ID`: `<profile>/<variant>`, `esp32s3-psram/trace+jit`, from the
//   port and its features. The port asserts that the profile part names the
//   profile it runs (`identity::is_id_of`)
fn emit_build_id() {
    let var = |name: &str| std::env::var(name).unwrap_or_default();
    println!("cargo:rerun-if-env-changed=WASMICON_BUILD");
    let build = match std::env::var("WASMICON_BUILD") {
        Ok(b) if !b.is_empty() => b,
        _ => format!("{}+dev", var("CARGO_PKG_VERSION")),
    };
    // The ESP app descriptor holds 31 bytes and would cut a longer name
    // silently; the characters are those of a version and a build hash.
    assert!(
        !build.is_empty()
            && build.len() <= 31
            && build.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b)),
        "WASMICON_BUILD must be 1 to 31 bytes of A-Z a-z 0-9 + - . (got `{build}`)"
    );
    let feature = |f: &str| std::env::var_os(format!("CARGO_FEATURE_{f}")).is_some();
    let port = var("CARGO_PKG_NAME");
    let port = port.strip_prefix("wasmicon-").unwrap_or(&port);
    // The features that select a profile of their own (ports/common
    // profile.rs). `lcd2` turns on `psram` too, so it is asked first.
    let profile = if feature("LCD2") {
        format!("{port}-lcd2")
    } else if feature("PSRAM") {
        format!("{port}-psram")
    } else {
        port.to_string()
    };
    let trace = if feature("TRACE") { "trace" } else { "notrace" };
    let jit = if feature("JIT") { "+jit" } else { "" };
    println!("cargo:rustc-env=WASMICON_BUILD={build}");
    println!("cargo:rustc-env=WASMICON_ID={profile}/{trace}{jit}");
}
