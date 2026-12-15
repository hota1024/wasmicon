//! Runs the guests in `apps/` on the host port and cross-checks their traces.
//!
//! Locks in that every app's Wasm stays within the supported feature set
//! (docs/decisions.md D-07) and that the Rust, AssemblyScript and C versions
//! of one app produce identical traces (docs/decisions.md D-10).

use std::path::{Path, PathBuf};
use std::process::Command;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root not found")
}

/// Builds an app in the guest workspace and returns the `.wasm`.
fn build_rust_app(pkg: &str) -> Vec<u8> {
    // Several tests run cargo against the same target directory. cargo's own
    // lock serializes the builds, but another test can read a half-written
    // .wasm in between. Serialize the build and the read together.
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    let root = repo_root();
    // cargo test passes RUSTUP_TOOLCHAIN to the test process. With it set,
    // rustup ignores every toolchain override file, so the targets in
    // apps/rust-toolchain.toml (automatic wasm32-unknown-unknown install) have
    // no effect. Remove it before launching.
    let status = Command::new("cargo")
        .current_dir(root.join("apps"))
        .env_remove("RUSTUP_TOOLCHAIN")
        .args(["build", "--release", "-p", pkg])
        .status()
        .expect("cannot run cargo");
    assert!(status.success(), "build of {pkg} failed");
    let wasm = root
        .join("apps/target/wasm32-unknown-unknown/release")
        .join(format!("{}.wasm", pkg.replace('-', "_")));
    std::fs::read(&wasm).unwrap_or_else(|e| panic!("cannot read {}: {e}", wasm.display()))
}

/// Checks that the Wasm stays within the supported feature set (docs/decisions.md D-07).
fn assert_within_feature_set(wasm: &[u8], label: &str) {
    let tmp = std::env::temp_dir().join(format!("wasmicon-{label}.wasm"));
    std::fs::write(&tmp, wasm).unwrap();
    let ok = Command::new("wasm-tools")
        .args([
            "validate",
            "--features=mvp,sign-extension,saturating-float-to-int,bulk-memory,multi-value,mutable-global",
        ])
        .arg(&tmp)
        .status()
        .expect("cannot run wasm-tools");
    assert!(
        ok.success(),
        "{label} contains an instruction outside the supported feature set"
    );
}

/// Checks that no host call failed.
///
/// The status is discriminant + 1, so looking only for `< 1` would catch
/// `invalid-argument` alone (`busy` is 3, `nack` is 5).
fn assert_no_host_errors(trace: &str, label: &str) {
    for (i, line) in trace.lines().enumerate() {
        let Some(rest) = line.strip_prefix("< ") else {
            continue;
        };
        let code = rest.split(' ').next().unwrap_or("0");
        assert_eq!(
            code,
            "0",
            "{label}: host call at line {} failed: {line}",
            i + 1
        );
    }
}

fn run(wasm: &[u8], label: &str) -> String {
    match wasmicon_host::run_wasm(wasm, true) {
        Ok(out) => out.trace,
        Err(e) => panic!(
            "{label} execution failed: {} [{}]",
            e.reason(),
            e.kind().name()
        ),
    }
}

/// Checks that blink emits the expected host call sequence.
fn assert_blink_trace(trace: &str, label: &str) {
    // A pin number looked up by role is board-specific, so the trace shows the
    // role name (docs/abi-spec.md §9).
    assert!(
        trace.contains("> wasmicon:hal/board@0.1.0/pin-by-role(\"led\")\n< 0 [role:led]"),
        "{label}: wrong pin-by-role trace:\n{trace}"
    );
    assert!(
        trace.contains("> wasmicon:hal/gpio@0.1.0/[static]pin.open(role:led, 3)\n< 0 [1]"),
        "{label}: wrong pin.open trace:\n{trace}"
    );
    assert_eq!(
        trace.matches("[method]pin.write(1, 1)").count(),
        3,
        "{label}: wrong pin.write count:\n{trace}"
    );
    assert_eq!(
        trace.matches("[method]pin.toggle(1)").count(),
        3,
        "{label}: wrong pin.toggle count:\n{trace}"
    );
    assert!(
        trace.contains("[resource-drop]pin(1)"),
        "{label}: missing drop trace:\n{trace}"
    );
    // time is not traced (docs/abi-spec.md §9).
    assert!(
        !trace.contains("time@0.1.0"),
        "{label}: time appears in the trace"
    );
    // Every host call succeeded.
    assert!(
        !trace.contains("\n< 1"),
        "{label}: a host call failed:\n{trace}"
    );
}

/// Builds an AssemblyScript app with asc and returns the `.wasm`.
fn build_as_app(dir: &str, out: &str) -> Vec<u8> {
    // asc writes the same outFile, so parallel tests would read a half-written
    // file. Serialize the build and the read together.
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    let root = repo_root();
    let app = root.join("apps").join(dir);
    assert!(
        root.join("node_modules/assemblyscript").exists(),
        "AssemblyScript is not installed; run `npm install` at the repository root"
    );
    let status = Command::new("npx")
        .current_dir(&app)
        .args([
            "asc",
            "assembly/index.ts",
            "--config",
            "asconfig.json",
            "--target",
            "release",
        ])
        .status()
        .expect("cannot run npx");
    assert!(status.success(), "build of {dir} failed");
    let wasm = app.join("build").join(out);
    std::fs::read(&wasm).unwrap_or_else(|e| panic!("cannot read {}: {e}", wasm.display()))
}

/// Builds a C app with `bindings/c/build.sh` and returns the `.wasm`.
///
/// The sources are `apps/<dir>/src/*.c`. `WASMICON_CLANG` overrides the clang used.
fn build_c_app(dir: &str, out: &str) -> Vec<u8> {
    // Same output path, so serialize the build and the read together (as in build_as_app).
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    let root = repo_root();
    let app = root.join("apps").join(dir);
    let mut srcs: Vec<PathBuf> = std::fs::read_dir(app.join("src"))
        .unwrap_or_else(|e| panic!("cannot read {dir}/src: {e}"))
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "c"))
        .collect();
    srcs.sort();
    let build = app.join("build");
    std::fs::create_dir_all(&build).unwrap();
    let wasm = build.join(out);
    let status = Command::new("sh")
        .arg(root.join("bindings/c/build.sh"))
        .arg(&wasm)
        .args(&srcs)
        .status()
        .expect("cannot run sh");
    assert!(
        status.success(),
        "build of {dir} failed (needs a clang with wasm32 support and wasm-ld; see bindings/c/build.sh)"
    );
    std::fs::read(&wasm).unwrap_or_else(|e| panic!("cannot read {}: {e}", wasm.display()))
}

#[test]
fn blink_rs_runs_on_host() {
    let wasm = build_rust_app("blink-rs");
    assert_within_feature_set(&wasm, "blink-rs");
    let trace = run(&wasm, "blink-rs");
    println!("{trace}");
    assert_blink_trace(&trace, "blink-rs");
}

#[test]
fn blink_as_runs_on_host() {
    let wasm = build_as_app("blink-as", "blink_as.wasm");
    assert_within_feature_set(&wasm, "blink-as");
    let trace = run(&wasm, "blink-as");
    println!("{trace}");
    assert_blink_trace(&trace, "blink-as");
}

/// The Rust and AS versions produce the same trace.
///
/// `time` is not traced (docs/abi-spec.md §9), so equality of the whole trace
/// is exactly "every host call and result except time matches"
/// (docs/decisions.md D-10).
#[test]
fn blink_rs_and_blink_as_agree() {
    let rs = run(&build_rust_app("blink-rs"), "blink-rs");
    let as_ = run(&build_as_app("blink-as", "blink_as.wasm"), "blink-as");
    assert_traces_equal(&rs, &as_);
}

#[test]
fn blink_c_runs_on_host() {
    let wasm = build_c_app("blink-c", "blink_c.wasm");
    assert_within_feature_set(&wasm, "blink-c");
    let trace = run(&wasm, "blink-c");
    println!("{trace}");
    assert_blink_trace(&trace, "blink-c");
}

/// The C version produces the same trace as the Rust version (checks `bindings/c`).
#[test]
fn blink_rs_and_blink_c_agree() {
    let rs = run(&build_rust_app("blink-rs"), "blink-rs");
    let c = run(&build_c_app("blink-c", "blink_c.wasm"), "blink-c");
    assert_traces_equal(&rs, &c);
}

/// Cross-checks two traces line by line and reports only the first mismatch.
fn assert_traces_equal(rs: &str, as_: &str) {
    let a: Vec<&str> = rs.lines().collect();
    let b: Vec<&str> = as_.lines().collect();
    assert!(!a.is_empty(), "trace is empty");
    for (i, (x, y)) in a.iter().zip(b.iter()).enumerate() {
        assert_eq!(
            x,
            y,
            "mismatch at line {} (Rust version vs the other)",
            i + 1
        );
    }
    assert_eq!(a.len(), b.len(), "trace line counts differ");
}

/// Size of the host trace that the hardware records were cross-checked
/// against (docs/verification-report.md §6, §7).
///
/// README.md, docs/TODO.md and docs/verification-report.md quote these two
/// numbers as they are. The point is to fail here when the reference side
/// moves; when it does, fix those three documents along with the numbers.
const LCD_DEMO_TRACE_LINES: usize = 14_352;
const LCD_DEMO_SPI_WRITES: usize = 3_272;

/// `lcd-demo-rs` (the SPI-and-GPIO-only demo) runs to completion on the host.
///
/// The hardware records (docs/verification-report.md §6, §7) were
/// cross-checked against this trace. Without running it in CI, a silent
/// change of the reference side would go unnoticed.
#[test]
fn lcd_demo_rs_runs_on_host() {
    let wasm = build_rust_app("lcd-demo-rs");
    assert_within_feature_set(&wasm, "lcd-demo-rs");
    let trace = run(&wasm, "lcd-demo-rs");

    // Three pins are looked up by role (docs/abi-spec.md §8, §9).
    for role in ["lcd-cs", "lcd-dc", "lcd-rst"] {
        assert!(
            trace.contains(&format!("pin-by-role(\"{role}\")\n< 0 [role:{role}]")),
            "{role} was not looked up:\n{trace}"
        );
    }
    // The app exists to avoid needing the sensor, so it never touches I2C.
    assert!(!trace.contains("i2c@0.1.0"), "touches i2c:\n{trace}");
    // The background goes out as 240 rows, one at a time (no full-screen framebuffer).
    assert!(
        trace
            .matches("wasmicon:hal/spi@0.1.0/[method]bus.write")
            .count()
            > 240,
        "not sent row by row:\n{trace}"
    );
    // The reference itself. Must equal the numbers the documents quote.
    assert_eq!(
        trace.lines().count(),
        LCD_DEMO_TRACE_LINES,
        "trace line count differs from the hardware record; the numbers in README.md, \
         docs/TODO.md and docs/verification-report.md need updating too"
    );
    assert_eq!(
        trace
            .matches("wasmicon:hal/spi@0.1.0/[method]bus.write")
            .count(),
        LCD_DEMO_SPI_WRITES,
        "spi.write count differs from the hardware record (the number of CRC-32s cross-checked)"
    );
    // Runs to the end. Giving up midway would not print done (Level::Info = 2).
    assert!(
        trace.contains(r#"write("[info] lcd-demo done\r\n")"#),
        "did not run to the end:\n{trace}"
    );
    // The release order is spi, rst, dc, cs per apps/README.md §4.
    let at = |needle: &str| {
        trace
            .find(needle)
            .unwrap_or_else(|| panic!("missing {needle}:\n{trace}"))
    };
    let order = [
        "wasmicon:hal/spi@0.1.0/[resource-drop]bus(1)",
        "wasmicon:hal/gpio@0.1.0/[resource-drop]pin(3)",
        "wasmicon:hal/gpio@0.1.0/[resource-drop]pin(2)",
        "wasmicon:hal/gpio@0.1.0/[resource-drop]pin(1)",
    ];
    for pair in order.windows(2) {
        assert!(
            at(pair[0]) < at(pair[1]),
            "release order differs from apps/README.md §4 ({} comes after {}):\n{trace}",
            pair[0],
            pair[1]
        );
    }
    assert_no_host_errors(&trace, "lcd-demo-rs");
}

/// I2C address of the SHT4x (apps/README.md §1). Traces print it in decimal.
///
/// It depends on the part suffix (-AD1B is 0x44). Change this along with the
/// guest's `ADDRESS`. It is collected here so the address appears in only
/// three places: the Rust guest, the AS guest and this constant.
const SHT4X_ADDR: u16 = 0x44;

/// Recorded SHT4x responses (`verify/sht4x-replay.txt`).
fn sht4x_replay() -> Vec<Vec<u8>> {
    let path = repo_root().join("verify/sht4x-replay.txt");
    wasmicon_host::load_i2c_replay(&path).expect("cannot read the recorded responses")
}

fn run_with_sensor(wasm: &[u8], label: &str) -> String {
    match wasmicon_host::run_wasm_with(wasm, true, sht4x_replay()) {
        Ok(out) => out.trace,
        Err(e) => panic!(
            "{label} execution failed: {} [{}]",
            e.reason(),
            e.kind().name()
        ),
    }
}

#[test]
fn sensor_display_rs_runs_on_host() {
    let wasm = build_rust_app("sensor-display-rs");
    assert_within_feature_set(&wasm, "sensor-display-rs");
    let trace = run_with_sensor(&wasm, "sensor-display-rs");

    // Three pins are looked up by role (docs/abi-spec.md §8, §9).
    for role in ["lcd-cs", "lcd-dc", "lcd-rst"] {
        assert!(
            trace.contains(&format!("pin-by-role(\"{role}\")\n< 0 [role:{role}]")),
            "{role} was not looked up:\n{trace}"
        );
    }
    // Writes the SHT4x single-shot measurement command (high precision, 1 byte)
    // and reads 6 bytes.
    assert!(
        trace.contains(&format!("[method]bus.write(1, {SHT4X_ADDR}, 0xfd)")),
        "wrong SHT4x measurement command:\n{trace}"
    );
    assert!(
        trace.contains(&format!(
            "[method]bus.read(1, {SHT4X_ADDR}, 6)\n< 0 [len=6 data=0x6754c0a4d840]"
        )),
        "wrong SHT4x read:\n{trace}"
    );
    // The background goes out as 240 rows, one at a time (no full-screen framebuffer).
    assert!(
        trace
            .matches("wasmicon:hal/spi@0.1.0/[method]bus.write")
            .count()
            > 240,
        "background fill is not sent row by row"
    );
    assert_no_host_errors(&trace, "sensor-display-rs");
}

#[test]
fn sensor_display_as_runs_on_host() {
    let wasm = build_as_app("sensor-display-as", "sensor_display_as.wasm");
    assert_within_feature_set(&wasm, "sensor-display-as");
    let trace = run_with_sensor(&wasm, "sensor-display-as");
    // Mirrors the Rust version (`sensor_display_rs_runs_on_host`), so a
    // regression of one version alone to the 2-byte SHT3x command is caught here.
    assert!(
        trace.contains(&format!("[method]bus.write(1, {SHT4X_ADDR}, 0xfd)")),
        "wrong SHT4x measurement command:\n{trace}"
    );
    assert!(
        trace.contains(&format!(
            "[method]bus.read(1, {SHT4X_ADDR}, 6)\n< 0 [len=6 data=0x6754c0a4d840]"
        )),
        "wrong SHT4x read:\n{trace}"
    );
    assert_no_host_errors(&trace, "sensor-display-as");
}

/// The Rust and AS versions draw the same picture.
///
/// The `spi.write` trace is the CRC-32 of the data (docs/abi-spec.md §9), so
/// when all of them match the pixels sent are identical. The comparison is
/// the whole trace, which is the docs/decisions.md D-10 definition itself.
#[test]
fn sensor_display_rs_and_as_agree() {
    let rs = run_with_sensor(&build_rust_app("sensor-display-rs"), "sensor-display-rs");
    let as_ = run_with_sensor(
        &build_as_app("sensor-display-as", "sensor_display_as.wasm"),
        "sensor-display-as",
    );
    assert!(
        rs.lines().count() > 1000,
        "trace too short ({} lines)",
        rs.lines().count()
    );
    assert_traces_equal(&rs, &as_);
}

/// The Rust and AS versions agree at the humidity clamp.
///
/// The one record in `verify/sht4x-replay.txt` (raw_h = 0xa4d8 -> 74.49%) is
/// far from both ends of the clamp, so `sensor_display_rs_and_as_agree` takes
/// neither clamp branch: dropping the clamp in one language would still pass
/// CI. Synthetic responses that hit the bounds are checked separately
/// (closing the asymmetry in docs/TODO.md §2.2).
///
/// A response with a wrong CRC-8 makes the guest bail out with `sensor crc
/// failed` before reaching the clamp, so bytes 3 and 6 are computed with poly
/// 0x31 / init 0xFF. The temperature is fixed at 23.44 deg C (raw_t = 0x6421)
/// and only the humidity varies.
#[test]
fn sensor_display_agrees_at_humidity_clamp_bounds() {
    let cases: [(&str, [u8; 6]); 3] = [
        // Raw formula gives -600. Lower clamp.
        ("raw_h=0", [0x64, 0x21, 0xe0, 0x00, 0x00, 0x81]),
        // Raw formula gives -1. Just inside the lower bound (sign handling differs easily).
        ("raw_h=3145", [0x64, 0x21, 0xe0, 0x0c, 0x49, 0x80]),
        // Raw formula gives 11900. Upper clamp.
        ("raw_h=65535", [0x64, 0x21, 0xe0, 0xff, 0xff, 0xac]),
    ];
    let rs_wasm = build_rust_app("sensor-display-rs");
    let as_wasm = build_as_app("sensor-display-as", "sensor_display_as.wasm");
    for (label, frame) in cases {
        let go = |wasm: &[u8], lang: &str| -> String {
            match wasmicon_host::run_wasm_with(wasm, true, vec![frame.to_vec()]) {
                Ok(out) => out.trace,
                Err(e) => panic!(
                    "{lang} / {label} execution failed: {} [{}]",
                    e.reason(),
                    e.kind().name()
                ),
            }
        };
        let rs = go(&rs_wasm, "sensor-display-rs");
        let as_ = go(&as_wasm, "sensor-display-as");
        // A broken synthetic response bails out at the CRC and matches without
        // ever reaching the clamp.
        assert!(
            !rs.contains(r#"write("[error] sensor crc failed\r\n")"#),
            "{label}: wrong CRC in the synthetic response (a test bug):\n{rs}"
        );
        assert_traces_equal(&rs, &as_);
    }
}

/// The Rust and AS versions agree across temperatures.
///
/// The replay's 25.63 deg C is a positive 5-character value whose gauge stops
/// partway through the second segment. It never hits a negative temperature
/// (6 characters, centered), the edge where no gauge is drawn or a fill that
/// spans segments, so those are checked separately. The humidity is fixed at
/// 51.08% (raw_h = 0x74e9).
#[test]
fn sensor_display_agrees_across_temperatures() {
    let cases: [(&str, [u8; 6]); 5] = [
        // -45.00 deg C. bar_px == 0, no gauge drawn.
        ("raw_t=0", [0x00, 0x00, 0x81, 0x74, 0xe9, 0x70]),
        // -40.01 deg C. Partway through the first segment.
        ("raw_t=1872", [0x07, 0x50, 0x51, 0x74, 0xe9, 0x70]),
        // -1.25 deg C. Negative with a one-digit integer part.
        ("raw_t=16384", [0x40, 0x00, 0x08, 0x74, 0xe9, 0x70]),
        // 60.00 deg C. Spans all four segments.
        ("raw_t=39321", [0x99, 0x99, 0xbe, 0x74, 0xe9, 0x70]),
        // 130.00 deg C. The SHT4x maximum, 6 characters.
        ("raw_t=65535", [0xff, 0xff, 0xac, 0x74, 0xe9, 0x70]),
    ];
    let rs_wasm = build_rust_app("sensor-display-rs");
    let as_wasm = build_as_app("sensor-display-as", "sensor_display_as.wasm");
    for (label, frame) in cases {
        let go = |wasm: &[u8], lang: &str| -> String {
            match wasmicon_host::run_wasm_with(wasm, true, vec![frame.to_vec()]) {
                Ok(out) => out.trace,
                Err(e) => panic!(
                    "{lang} / {label} execution failed: {} [{}]",
                    e.reason(),
                    e.kind().name()
                ),
            }
        };
        let rs = go(&rs_wasm, "sensor-display-rs");
        let as_ = go(&as_wasm, "sensor-display-as");
        assert!(
            !rs.contains(r#"write("[error] sensor crc failed\r\n")"#),
            "{label}: wrong CRC in the synthetic response (a test bug):\n{rs}"
        );
        // An off-screen rectangle is rejected inside the guest and never becomes
        // a host call, so assert_no_host_errors cannot see it. Check the log.
        assert!(
            !rs.contains(r#"write("[error] display failed\r\n")"#),
            "{label}: drawing does not fit the screen:\n{rs}"
        );
        assert_no_host_errors(&rs, label);
        assert_traces_equal(&rs, &as_);
    }
}

/// The Rust and AS versions agree on the failure path too.
///
/// The equality tests above cover only the happy path, but `ports/rp2040`
/// still returns `unsupported` for SPI (docs/TODO.md §1.2). If the two
/// languages diverged there, the comparison would lose its meaning the moment
/// the app reached that board.
#[test]
fn sensor_display_agrees_when_spi_is_unsupported() {
    let opts = || wasmicon_host::Options {
        trace: true,
        i2c_replay: sht4x_replay(),
        spi_unsupported: true,
        assets: Vec::new(),
        no_display: false,
        display_size: None,
        display_scale: None,
        display: None,
        bus_log: false,
        no_touch: false,
        touch_script: Vec::new(),
        jit: false,
        uart_replay: None,
        console_echo: wasmicon_host::hal::ConsoleEcho::Quiet,
        console_input: wasmicon_host::hal::ConsoleInput::Nothing,
    };
    let go = |wasm: &[u8], label: &str| -> String {
        match wasmicon_host::run_wasm_opts(wasm, opts()) {
            Ok(out) => out.trace,
            Err(e) => panic!(
                "{label} execution failed: {} [{}]",
                e.reason(),
                e.kind().name()
            ),
        }
    };
    let rs = go(&build_rust_app("sensor-display-rs"), "sensor-display-rs");
    let as_ = go(
        &build_as_app("sensor-display-as", "sensor_display_as.wasm"),
        "sensor-display-as",
    );

    // SPI cannot be opened, so both should give up at the same point.
    assert!(
        rs.contains(r#"write("[error] spi open failed\r\n")"#),
        "Rust version did not print spi open failed:\n{rs}"
    );
    assert!(
        rs.lines().count() < 40,
        "did not give up early ({} lines):\n{rs}",
        rs.lines().count()
    );
    assert_traces_equal(&rs, &as_);
}

/// The versions agree when the sensor does not respond (no recorded responses).
#[test]
fn sensor_display_agrees_when_sensor_is_silent() {
    let go = |wasm: &[u8], label: &str| -> String {
        match wasmicon_host::run_wasm_with(wasm, true, Vec::new()) {
            Ok(out) => out.trace,
            Err(e) => panic!(
                "{label} execution failed: {} [{}]",
                e.reason(),
                e.kind().name()
            ),
        }
    };
    let rs = go(&build_rust_app("sensor-display-rs"), "sensor-display-rs");
    let as_ = go(
        &build_as_app("sensor-display-as", "sensor_display_as.wasm"),
        "sensor-display-as",
    );
    assert!(
        rs.contains(r#"write("[error] sensor read failed\r\n")"#),
        "Rust version did not print sensor read failed"
    );
    assert_traces_equal(&rs, &as_);
}

/// The two assets of `apps/assets-rs`, as `wasmicon run` loads them from its
/// `wasmicon.toml`.
fn assets_rs_assets() -> Vec<(String, Vec<u8>)> {
    let dir = repo_root().join("apps/assets-rs/assets");
    ["hello.txt", "pattern.bin"]
        .iter()
        .map(|name| {
            let body = std::fs::read(dir.join(name))
                .unwrap_or_else(|e| panic!("cannot read the fixture {name}: {e}"));
            ((*name).to_string(), body)
        })
        .collect()
}

/// Runs an assets-* guest with the two fixtures served.
fn run_with_assets(wasm: &[u8], label: &str) -> String {
    let opts = wasmicon_host::Options {
        trace: true,
        assets: assets_rs_assets(),
        ..Default::default()
    };
    match wasmicon_host::run_wasm_opts(wasm, opts) {
        Ok(out) => out.trace,
        Err(e) => panic!(
            "{label} execution failed: {} [{}]",
            e.reason(),
            e.kind().name()
        ),
    }
}

/// Checks that an assets-* guest reads the text and the 4,100-byte pattern
/// through `wasmicon:hal/assets@0.1.0` and checks every byte
/// (docs/app-workflow.md §3.10).
fn assert_assets_trace(trace: &str, label: &str) {
    assert_no_host_errors(trace, label);

    // hello.txt: opened, measured, read whole and logged as text.
    assert!(
        trace.contains("> wasmicon:hal/assets@0.1.0/[static]blob.open(\"hello.txt\")\n< 0 [1]"),
        "{label}: {trace}"
    );
    assert!(
        trace.contains("[method]blob.len(1)\n< 0 [27]"),
        "{label}: {trace}"
    );
    assert!(
        trace.contains("[method]blob.read(1, 0, 27)\n< 0 [len=27 data=0x"),
        "{label}: {trace}"
    );
    assert!(
        trace.contains(r#"write("[info] Hello from the assets slot.\r\n")"#),
        "{label}: {trace}"
    );
    // pattern.bin takes the same handle once hello.txt is dropped, and is
    // read in five 1,024-byte chunks (the last one 4 bytes), crossing the
    // 4 KiB boundary of the slot.
    assert!(
        trace.contains("[static]blob.open(\"pattern.bin\")\n< 0 [1]"),
        "{label}: {trace}"
    );
    assert_eq!(
        trace.matches("[method]blob.read(").count(),
        1 + 5,
        "{label}: {trace}"
    );
    assert!(
        trace.contains("[method]blob.read(1, 4096, 4)\n< 0 [len=4 data=0x"),
        "{label}: {trace}"
    );
    assert!(
        trace.contains(r#"write("[info] pattern ok\r\n")"#),
        "{label}: {trace}"
    );
    assert_eq!(
        trace.matches("[resource-drop]blob(1)").count(),
        2,
        "{label}: {trace}"
    );
}

#[test]
fn assets_rs_runs_on_host() {
    let wasm = build_rust_app("assets-rs");
    assert_within_feature_set(&wasm, "assets-rs");
    let trace = run_with_assets(&wasm, "assets-rs");
    println!("{trace}");
    assert_assets_trace(&trace, "assets-rs");
}

#[test]
fn assets_as_runs_on_host() {
    let wasm = build_as_app("assets-as", "assets_as.wasm");
    assert_within_feature_set(&wasm, "assets-as");
    let trace = run_with_assets(&wasm, "assets-as");
    println!("{trace}");
    assert_assets_trace(&trace, "assets-as");
}

#[test]
fn assets_c_runs_on_host() {
    let wasm = build_c_app("assets-c", "assets_c.wasm");
    assert_within_feature_set(&wasm, "assets-c");
    let trace = run_with_assets(&wasm, "assets-c");
    println!("{trace}");
    assert_assets_trace(&trace, "assets-c");
}

/// The three versions produce the same trace: the same opens, lengths,
/// chunked reads (with the data CRCs) and log lines (docs/decisions.md D-10).
#[test]
fn assets_rs_as_and_c_agree() {
    let rs = run_with_assets(&build_rust_app("assets-rs"), "assets-rs");
    let as_ = run_with_assets(&build_as_app("assets-as", "assets_as.wasm"), "assets-as");
    let c = run_with_assets(&build_c_app("assets-c", "assets_c.wasm"), "assets-c");
    assert_traces_equal(&rs, &as_);
    assert_traces_equal(&rs, &c);
}

/// Without the assets each version reports the missing one and returns; none
/// traps, and the three agree on that path too.
#[test]
fn assets_versions_agree_without_the_assets() {
    let rs = run(&build_rust_app("assets-rs"), "assets-rs");
    println!("{rs}");
    assert!(
        rs.contains("[static]blob.open(\"hello.txt\")\n< 9\n"),
        "not-found: {rs}"
    );
    assert!(
        rs.contains(r#"write("[error] no asset hello.txt\r\n")"#),
        "{rs}"
    );
    assert!(
        !rs.contains("pattern.bin"),
        "stops at the first missing asset: {rs}"
    );
    let as_ = run(&build_as_app("assets-as", "assets_as.wasm"), "assets-as");
    let c = run(&build_c_app("assets-c", "assets_c.wasm"), "assets-c");
    assert_traces_equal(&rs, &as_);
    assert_traces_equal(&rs, &c);
}

/// Runs `display-demo-rs` on the mock display of the given size and returns
/// the trace and the visible picture.
fn run_display_demo(wasm: &[u8], size: (u32, u32)) -> (String, wasmicon_host::hal::Frame) {
    let opts = wasmicon_host::Options {
        trace: true,
        display_size: Some(size),
        ..Default::default()
    };
    match wasmicon_host::run_wasm_opts(wasm, opts) {
        Ok(out) => (out.trace, out.frame.expect("the host has a display")),
        Err(e) => panic!(
            "display-demo-rs execution failed: {} [{}]",
            e.reason(),
            e.kind().name()
        ),
    }
}

/// Checks that every display call that returns a status succeeded. `width`,
/// `height` and `format` trace their value instead, so `assert_no_host_errors`
/// does not apply.
fn assert_display_calls_succeed(trace: &str, label: &str) {
    let lines: Vec<&str> = trace.lines().collect();
    for pair in lines.chunks(2) {
        let [call, result] = pair else { continue };
        let status_call = ["screen.open", "fill-rect", "write-rect", "present"]
            .iter()
            .any(|f| call.contains(f));
        if status_call {
            assert!(
                *result == "< 0" || result.starts_with("< 0 ["),
                "{label}: {call} failed: {result}"
            );
        }
    }
}

/// `display-demo-rs` (docs/device-layer.md §4) runs to the end on the host's
/// 320x240 mock and on a 720x1280 one (the Tab5 panel's size): the layout
/// comes from `width` / `height`, so neither size may leave the screen.
#[test]
fn display_demo_rs_runs_on_host_at_two_sizes() {
    let wasm = build_rust_app("display-demo-rs");
    assert_within_feature_set(&wasm, "display-demo-rs");

    for (w, h) in [(320u32, 240u32), (720, 1280)] {
        let label = format!("display-demo-rs {w}x{h}");
        let (trace, frame) = run_display_demo(&wasm, (w, h));
        assert_display_calls_succeed(&trace, &label);
        assert!(
            trace.contains(r#"write("[info] display-demo done\r\n")"#),
            "{label} did not run to the end:\n{trace}"
        );
        // No pins and no buses: the host owns the panel.
        assert!(!trace.contains("wasmicon:hal/gpio"), "{label} touches gpio");
        assert!(!trace.contains("wasmicon:hal/spi"), "{label} touches spi");

        // The picture: the 1 px frame is white at all four corners, and the
        // eight bar colors are on one row (color order, RGB565 packing).
        let at = |x: u32, y: u32| frame.pixels[(y * frame.width + x) as usize];
        for (x, y) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
            assert_eq!(at(x, y), 0xffff, "{label}: frame corner ({x}, {y})");
        }
        let bars = [
            0xF800, 0xFD20, 0xFFE0, 0x07E0, 0x07FF, 0x001F, 0xF81F, 0xFFFF,
        ];
        let has_bar_row =
            (0..h).any(|y| (0..8).all(|i| at(i * (w / 8) + w / 16, y) == bars[i as usize]));
        assert!(has_bar_row, "{label}: no row shows the eight bars in order");
    }
}

/// `touch-demo-rs` (docs/device-layer.md §11) on the mock touch panel with the
/// app's own script: the stroke is cleared by CLEAR, the last dot stays, and
/// DONE ends the run.
#[test]
fn touch_demo_rs_draws_the_script_on_host() {
    let wasm = build_rust_app("touch-demo-rs");
    assert_within_feature_set(&wasm, "touch-demo-rs");
    let text = std::fs::read_to_string(repo_root().join("apps/touch-demo-rs/touch-script.txt"))
        .expect("cannot read the demo's touch script");
    let opts = wasmicon_host::Options {
        trace: true,
        touch_script: wasmicon_host::parse_touch_script(&text).expect("the script parses"),
        ..Default::default()
    };
    let out = match wasmicon_host::run_wasm_opts(&wasm, opts) {
        Ok(out) => out,
        Err(e) => panic!(
            "touch-demo-rs execution failed: {} [{}]",
            e.reason(),
            e.kind().name()
        ),
    };
    assert_display_calls_succeed(&out.trace, "touch-demo-rs");
    assert!(
        out.trace.contains(r#"write("[info] touch-demo done\r\n")"#),
        "touch-demo-rs did not reach DONE:\n{}",
        out.trace
    );
    let frame = out.frame.expect("the host has a display");
    let at = |x: u32, y: u32| frame.pixels[(y * frame.width + x) as usize];
    assert_eq!(at(160, 200), 0xffff, "the dot after CLEAR");
    assert_eq!(at(40, 120), 0x0000, "the stroke before CLEAR is gone");
    assert_eq!(at(319, 0), 0xf800, "the DONE button");
}

/// Runs `wasm` once interpreted and once through the JIT tier and checks
/// that the traces, and the pictures when there is a display, are the same
/// (docs/decisions.md A-14, D-10).
fn assert_jit_agrees(wasm: &[u8], label: &str, opts: &wasmicon_host::Options) {
    let go = |jit: bool| {
        let opts = wasmicon_host::Options {
            jit,
            ..opts.clone()
        };
        match wasmicon_host::run_wasm_opts(wasm, opts) {
            Ok(out) => (out.trace, out.frame.map(|f| f.pixels)),
            Err(e) => panic!(
                "{label} (jit={jit}) failed: {} [{}]",
                e.reason(),
                e.kind().name()
            ),
        }
    };
    let (trace, frame) = go(false);
    let (jit_trace, jit_frame) = go(true);
    assert_traces_equal(&trace, &jit_trace);
    assert!(frame == jit_frame, "{label}: the pictures differ");
}

#[test]
fn every_app_runs_the_same_through_the_jit() {
    let traced = wasmicon_host::Options {
        trace: true,
        ..Default::default()
    };
    for pkg in [
        "blink-rs",
        "lcd-demo-rs",
        "display-demo-rs",
        "uart-loopback-rs",
        "uart-hello-rs",
    ] {
        assert_jit_agrees(&build_rust_app(pkg), pkg, &traced);
    }
    assert_jit_agrees(
        &build_as_app("blink-as", "blink_as.wasm"),
        "blink-as",
        &traced,
    );
    assert_jit_agrees(&build_c_app("blink-c", "blink_c.wasm"), "blink-c", &traced);

    let sensor = wasmicon_host::Options {
        i2c_replay: sht4x_replay(),
        ..traced.clone()
    };
    assert_jit_agrees(
        &build_rust_app("sensor-display-rs"),
        "sensor-display-rs",
        &sensor,
    );
    assert_jit_agrees(
        &build_as_app("sensor-display-as", "sensor_display_as.wasm"),
        "sensor-display-as",
        &sensor,
    );

    let assets = wasmicon_host::Options {
        assets: assets_rs_assets(),
        ..traced
    };
    assert_jit_agrees(&build_rust_app("assets-rs"), "assets-rs", &assets);
    assert_jit_agrees(
        &build_as_app("assets-as", "assets_as.wasm"),
        "assets-as",
        &assets,
    );
    assert_jit_agrees(
        &build_c_app("assets-c", "assets_c.wasm"),
        "assets-c",
        &assets,
    );
}

/// The trace `uart-loopback-rs` gives on the host loopback: what a board with
/// a TX-RX jumper must give too (docs/guest-uart-proposal.md §7). It locks in
/// the trace lines of the UART calls (docs/abi-spec.md §9): the enums as
/// discriminants, `write` data by the `list<u8>` rule, a successful `read`
/// as `len=<n> data=...`, `timeout` (4) and `io` (6) as statuses. The read
/// timeouts are the app's: 100 ms plus the line time at each rate.
#[test]
fn uart_loopback_rs_traces_the_loopback() {
    let trace = run(&build_rust_app("uart-loopback-rs"), "uart-loopback-rs");
    let uart = "> wasmicon:hal/uart@0.1.0/[";
    let log = |m: &str| format!("> wasmicon:hal/console@0.1.0/write(\"[info] {m}\\r\\n\")\n<\n");
    let hex = |bytes: &[u8]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
    let read = |bytes: &[u8], timeout: u32| {
        let len = bytes.len();
        format!(
            "{uart}method]port.read(1, {len}, {timeout})\n< 0 [len={len} data=0x{}]\n",
            hex(bytes)
        )
    };
    let write_kib = format!(
        "{uart}method]port.write(1, 0x000102030405060708090a0b0c0d0e0f..len=1024 \
         crc32=b70b4c26)\n< 0\n"
    );
    let drop = format!("{uart}resource-drop]port(1)\n<\n");
    let chunk: Vec<u8> = (0..1024).map(|i| i as u8).collect();

    let mut want = log("uart-loopback start");
    want += &format!("{uart}static]port.open(1, 115200, 0, 0)\n< 0 [1]\n");
    want += &format!("{uart}method]port.read(1, 1, 0)\n< 4\n");
    want += &log("empty read: timeout");
    want += &format!(
        "{uart}method]port.write(1, 0x616263)\n< 0\n{uart}method]port.flush(1)\n< 0\n\
         {uart}method]port.read(1, 4, 20)\n< 4\n"
    );
    want += &log("short read: timeout");
    want += &read(b"abc", 100);
    want += &log("short read: bytes kept");
    for _ in 0..8 {
        want += &write_kib;
    }
    want += &format!("{uart}method]port.flush(1)\n< 0\n");
    want += &format!("{uart}method]port.read(1, 1, 10)\n< 6\n");
    want += &log("overrun: io");
    want += &format!("{uart}method]port.read(1, 1, 0)\n< 4\n");
    want += &log("after overrun: empty");
    want += &drop;

    // (baud, the timeouts of the 1, 7 and 32-byte reads, the timeout of
    // each read of the 1 KiB transfer)
    let rates: [(u32, [u32; 3], u32); 4] = [
        (9600, [102, 108, 134], 1167),
        (115_200, [101, 101, 103], 189),
        (921_600, [101, 101, 101], 112),
        (1_000_000, [101, 101, 101], 111),
    ];
    let messages: [&[u8]; 3] = [b"U", b"7 bytes", b"0123456789abcdefghijklmnopqrstuv"];
    for (baud, timeouts, kib_timeout) in rates {
        want += &format!("{uart}static]port.open(1, {baud}, 0, 0)\n< 0 [1]\n");
        for (m, timeout) in messages.iter().zip(timeouts) {
            want += &format!(
                "{uart}method]port.write(1, 0x{})\n< 0\n{uart}method]port.flush(1)\n< 0\n",
                hex(m)
            );
            want += &read(m, timeout);
        }
        want += &write_kib;
        for part in chunk.chunks(32) {
            want += &read(part, kib_timeout);
        }
        want += &format!("{uart}method]port.read(1, 1, 0)\n< 4\n");
        // The port is dropped before the verdict is logged.
        want += &drop;
        want += &log(&format!("{baud} baud: match"));
    }
    // The ring wrap: two-byte messages, each read back a byte at a time,
    // one more round of an ESP chip's ring than it has descriptors and then
    // some, so the second byte of one is read from the middle of the last
    // descriptor (docs/verification-report.md §77).
    const WRAP_MESSAGES: u32 = 170;
    const _: () = assert!(WRAP_MESSAGES as usize > wasmicon_port::uart_rx::RING_DESCS);
    want += &format!("{uart}static]port.open(1, 115200, 0, 0)\n< 0 [1]\n");
    for i in 0..WRAP_MESSAGES {
        let message = [(2 * i) as u8, (2 * i + 1) as u8];
        want += &format!(
            "{uart}method]port.write(1, 0x{})\n< 0\n{uart}method]port.flush(1)\n< 0\n",
            hex(&message)
        );
        for b in message {
            want += &read(&[b], 100);
        }
    }
    want += &drop;
    want += &log("ring wrap: match");
    want += &log("uart-loopback done");
    assert_eq!(trace, want);
}

/// The trace of `uart-hello-rs`: one `hello, world` line on index 1 at
/// 115200 8N1, then the port dropped. A board gives the same trace whatever
/// is wired to its TX pin.
#[test]
fn uart_hello_rs_sends_hello_world() {
    let trace = run(&build_rust_app("uart-hello-rs"), "uart-hello-rs");
    let uart = "> wasmicon:hal/uart@0.1.0/[";
    // "hello, world\r\n"
    let want = format!(
        "{uart}static]port.open(1, 115200, 0, 0)\n< 0 [1]\n\
         {uart}method]port.write(1, 0x68656c6c6f2c20776f726c640d0a)\n< 0\n\
         {uart}resource-drop]port(1)\n<\n"
    );
    assert_eq!(trace, want);
}

/// `hello-rs` makes exactly one host call: `hello, world` and a line end on
/// the console, as the README's first example promises.
#[test]
fn hello_rs_says_hello_on_the_console() {
    assert_says_hello(&build_rust_app("hello-rs"), "hello-rs");
}

/// `hello-as` makes the same single call as `hello-rs`.
#[test]
fn hello_as_says_hello_on_the_console() {
    let wasm = build_as_app("hello-as", "hello_as.wasm");
    assert_within_feature_set(&wasm, "hello-as");
    assert_says_hello(&wasm, "hello-as");
}

/// `hello-c` makes the same single call as `hello-rs`.
#[test]
fn hello_c_says_hello_on_the_console() {
    let wasm = build_c_app("hello-c", "hello_c.wasm");
    assert_within_feature_set(&wasm, "hello-c");
    assert_says_hello(&wasm, "hello-c");
}

/// `crates-rs` uses crates from crates.io (libm, heapless, embedded-alloc) and
/// writes one line per crate to the console, the same through the interpreter
/// and the JIT.
#[test]
fn crates_rs_uses_crates_from_crates_io() {
    let wasm = build_rust_app("crates-rs");
    // `core::fmt` comes from the precompiled sysroot, built with
    // reference-types, so its call_indirects carry a padded table index that
    // only a reference-types validator accepts (docs/abi-spec.md §6.1). The
    // runtime reads it as LEB128; running the app below is the real check.
    let tmp = std::env::temp_dir().join("wasmicon-crates-rs.wasm");
    std::fs::write(&tmp, &wasm).unwrap();
    let ok = Command::new("wasm-tools")
        .args([
            "validate",
            "--features=mvp,sign-extension,saturating-float-to-int,bulk-memory,multi-value,mutable-global,reference-types",
        ])
        .arg(&tmp)
        .status()
        .expect("cannot run wasm-tools");
    assert!(ok.success(), "crates-rs does not validate");
    for jit in [false, true] {
        let opts = wasmicon_host::Options {
            jit,
            console_echo: wasmicon_host::hal::ConsoleEcho::Quiet,
            ..Default::default()
        };
        let out = match wasmicon_host::run_wasm_opts(&wasm, opts) {
            Ok(out) => out,
            Err(e) => panic!(
                "crates-rs (jit={jit}) failed: {} [{}]",
                e.reason(),
                e.kind().name()
            ),
        };
        assert_eq!(
            String::from_utf8_lossy(&out.console),
            "libm: sqrt(2)=1.4142 sin(1)=0.8415\r\n\
             heapless: sorted=[1, 3, 5, 8]\r\n\
             alloc: evens=[2, 4, 6, 8, 10] sum=30\r\n",
            "crates-rs (jit={jit})"
        );
    }
}

/// Runs `wasm` and checks that its only host call wrote `hello, world` and
/// a line end to the console.
fn assert_says_hello(wasm: &[u8], name: &str) {
    let opts = wasmicon_host::Options {
        trace: true,
        console_echo: wasmicon_host::hal::ConsoleEcho::Quiet,
        ..Default::default()
    };
    let out = match wasmicon_host::run_wasm_opts(wasm, opts) {
        Ok(out) => out,
        Err(e) => panic!("{name} failed: {} [{}]", e.reason(), e.kind().name()),
    };
    assert_eq!(out.console, b"hello, world\r\n", "{name}");
    assert_eq!(
        out.trace, "> wasmicon:hal/console@0.1.0/write(\"hello, world\\r\\n\")\n<\n",
        "{name}"
    );
}

/// `env-monitor-rs` reads an SHT40 and a VEML7700 on one I2C bus and shows
/// them through the display, at the 320x240 mock size and the Tab5's
/// 720x1280. The replay holds three rounds; after it runs out every read is
/// `nack`, and the app ends after three rounds with no sensor answering.
/// Each run sleeps about six seconds of real time, so both sizes run at once.
#[test]
fn env_monitor_rs_reads_both_sensors_at_two_sizes() {
    let wasm = build_rust_app("env-monitor-rs");
    assert_within_feature_set(&wasm, "env-monitor-rs");
    let replay = wasmicon_host::load_i2c_replay(&repo_root().join("verify/env-monitor-replay.txt"))
        .expect("cannot read verify/env-monitor-replay.txt");

    std::thread::scope(|scope| {
        for (w, h) in [(320u32, 240u32), (720, 1280)] {
            let (wasm, replay) = (&wasm, replay.clone());
            scope.spawn(move || {
                let label = format!("env-monitor-rs {w}x{h}");
                let opts = wasmicon_host::Options {
                    trace: true,
                    display_size: Some((w, h)),
                    i2c_replay: replay,
                    ..Default::default()
                };
                let out = wasmicon_host::run_wasm_opts(wasm, opts).unwrap_or_else(|e| {
                    panic!("{label} failed: {} [{}]", e.reason(), e.kind().name())
                });
                assert_display_calls_succeed(&out.trace, &label);
                // Both sensors on one bus, told apart by address: the SHT40
                // at 0x44 (68), the VEML7700 at 0x10 (16). The mock ignores
                // the address, so check it in the calls.
                for call in [
                    "[method]bus.write(1, 68, 0xfd)",
                    "[method]bus.read(1, 68, 6)",
                    "[method]bus.write(1, 16, 0x000000)",
                    "[method]bus.write-read(1, 16, 0x04, 2)",
                ] {
                    assert!(out.trace.contains(call), "{label}: no {call}");
                }
                for value in ["LUX=201.60", "LUX=208.32", "LUX=198.24"] {
                    let line = format!(r#"write("[info] T=25.63C RH=74.49% {value}\r\n")"#);
                    assert!(
                        out.trace.contains(&line),
                        "{label}: no {value}:\n{}",
                        out.trace
                    );
                }
                assert_eq!(
                    out.trace
                        .matches(r#"write("[info] T=-- RH=-- LUX=--\r\n")"#)
                        .count(),
                    3,
                    "{label}: not three lost rounds"
                );
                assert!(
                    out.trace
                        .contains(r#"write("[info] env-monitor done\r\n")"#),
                    "{label} did not run to the end:\n{}",
                    out.trace
                );
                assert!(
                    !out.trace.contains("wasmicon:hal/gpio"),
                    "{label} touches gpio"
                );
            });
        }
    });
}

/// Runs a game for the Adafruit Mini I2C Gamepad (apps/pentafall-rs,
/// apps/orbit-defense-rs) on its scripted replay, at the 320x240 mock size
/// and the Tab5's 720x1280. The game starts, every pad reading goes to the
/// seesaw at 0x50 (80) in the order the replay expects, and once the replay
/// runs out the app gives up on the pad and returns. Each run sleeps about
/// twelve seconds of real time, so both sizes run at once.
fn run_gamepad_game(pkg: &str, replay: &str, done: &str) {
    let wasm = build_rust_app(pkg);
    assert_within_feature_set(&wasm, pkg);
    let replay = wasmicon_host::load_i2c_replay(&repo_root().join(replay))
        .unwrap_or_else(|e| panic!("cannot read {replay}: {e}"));
    // Each frame reads 4 + 2 + 2 bytes; the file has whole frames only.
    assert_eq!(replay.len() % 3, 0, "{pkg}: replay is not whole frames");
    let frames = replay.len() / 3;

    std::thread::scope(|scope| {
        for (w, h) in [(320u32, 240u32), (720, 1280)] {
            let (wasm, replay) = (&wasm, replay.clone());
            scope.spawn(move || {
                let label = format!("{pkg} {w}x{h}");
                let opts = wasmicon_host::Options {
                    trace: true,
                    display_size: Some((w, h)),
                    i2c_replay: replay,
                    ..Default::default()
                };
                let out = wasmicon_host::run_wasm_opts(wasm, opts).unwrap_or_else(|e| {
                    panic!("{label} failed: {} [{}]", e.reason(), e.kind().name())
                });
                assert_display_calls_succeed(&out.trace, &label);
                for call in [
                    // Pin setup: DIRCLR, PULLENSET, BULK_SET of pins 0 1 2 5 6 16.
                    "[method]bus.write(1, 80, 0x010300010067)",
                    "[method]bus.write(1, 80, 0x010b00010067)",
                    "[method]bus.write(1, 80, 0x010500010067)",
                    // Buttons, then the ADC channels of pins 14 and 15.
                    "[method]bus.write(1, 80, 0x0104)",
                    "[method]bus.write(1, 80, 0x0915)",
                    "[method]bus.write(1, 80, 0x0916)",
                ] {
                    assert!(out.trace.contains(call), "{label}: no {call}");
                }
                let ok_reads = out
                    .trace
                    .matches("[method]bus.read(1, 80, 4)\n< 0 [len=4")
                    .count();
                assert_eq!(ok_reads, frames, "{label}: not every frame read the pad");
                for line in [
                    "[info] game start",
                    "[warn] gamepad lost",
                    &format!("[info] {done} done"),
                ] {
                    assert!(
                        out.trace.contains(&format!(r#"write("{line}\r\n")"#)),
                        "{label}: no {line}:\n{}",
                        out.trace
                    );
                }
                assert!(
                    !out.trace.contains("wasmicon:hal/gpio"),
                    "{label} touches gpio"
                );
            });
        }
    });
}

/// The two games carry the same pad driver on purpose (each stays an
/// independent app); the copies must not drift apart.
#[test]
fn gamepad_driver_copies_are_identical() {
    let read = |app: &str| {
        let path = repo_root().join(format!("apps/{app}/src/gamepad.rs"));
        std::fs::read(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
    };
    assert!(
        read("pentafall-rs") == read("orbit-defense-rs"),
        "apps/pentafall-rs/src/gamepad.rs and apps/orbit-defense-rs/src/gamepad.rs differ"
    );
}

#[test]
fn pentafall_rs_plays_its_replay_at_two_sizes() {
    run_gamepad_game("pentafall-rs", "verify/pentafall-replay.txt", "pentafall");
}

#[test]
fn orbit_defense_rs_plays_its_replay_at_two_sizes() {
    run_gamepad_game(
        "orbit-defense-rs",
        "verify/orbit-defense-replay.txt",
        "orbit-defense",
    );
}
