//! Locks in the pre-flash verdict of `wasmicon deploy`.
//!
//! Calling the flasher needs hardware, so only `prepare` (check and image
//! preparation) is covered. "Never flash what does not run" is the point of
//! this stage, and it is decided here.

use std::path::{Path, PathBuf};
use std::process::Command;

use wasmicon_cli::{deploy, manifest, monitor};
use wasmicon_port::slot;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root not found")
}

fn tmp(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("deploy-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("cannot create the work directory");
    dir
}

/// Builds an app in the guest workspace and returns the `.wasm`.
fn build(pkg: &str) -> Vec<u8> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    let root = repo_root();
    let status = Command::new("cargo")
        .current_dir(root.join("apps"))
        .env_remove("RUSTUP_TOOLCHAIN")
        .args(["build", "--release", "-p", pkg])
        .status()
        .expect("cannot start cargo");
    assert!(status.success(), "building {pkg} failed");
    let wasm = root
        .join("apps/target/wasm32-unknown-unknown/release")
        .join(format!("{}.wasm", pkg.replace('-', "_")));
    std::fs::read(&wasm).unwrap_or_else(|e| panic!("cannot read {}: {e}", wasm.display()))
}

/// Asserts that `prepare` passes and returns the plan.
///
/// `Plan` does not implement `Debug` (`Profile` / `Slot` on the port side do
/// not), so `expect` cannot be used.
fn prepared(o: &deploy::Options) -> deploy::Plan {
    match deploy::prepare(o) {
        Ok(p) => p,
        Err(e) => panic!("expected to pass but failed: {e:#}"),
    }
}

/// Asserts that `prepare` fails and returns the reason.
fn refused(o: &deploy::Options, what: &str) -> String {
    match deploy::prepare(o) {
        Err(e) => format!("{e:#}"),
        Ok(_) => panic!("expected {what}, but it passed"),
    }
}

fn opts(path: PathBuf, board: Option<&str>) -> deploy::Options {
    deploy::Options {
        path,
        board: board.map(str::to_string),
        manifest: None,
        no_run: true,
        monitor: false,
        out: None,
        port: None,
        flash_baud: None,
        idle: None,
        timeout: None,
        ser: None,
        elf: None,
        uart: false,
    }
}

#[test]
fn a_runnable_app_gets_an_image_and_a_slot() {
    let dir = tmp("ok");
    let app = dir.join("blink.wasm");
    std::fs::write(&app, build("blink-rs")).expect("cannot write");

    let plan = prepared(&opts(app, Some("rp2350")));
    assert_eq!(plan.board.name, "rp2350");
    // The app slot at 1 MiB; `write_at` turns it into the address picotool
    // takes (XIP_BASE + offset).
    assert_eq!(plan.slot.offset, 0x10_0000);
    assert_eq!(plan.image_len, plan.wasm_len + 16);
    // Both regions in one UF2 file, so picotool is called once.
    assert_eq!(plan.writes.len(), 1);
    assert_eq!(
        plan.writes[0].offset, None,
        "a UF2 carries its own addresses"
    );
    let uf2 = &plan.writes[0].path;
    assert!(
        uf2.extension().is_some_and(|e| e == "uf2"),
        "{}",
        uf2.display()
    );
    let len = std::fs::metadata(uf2)
        .expect("written next to the app")
        .len();
    // Each 256 bytes of flash take one 512-byte block.
    assert_eq!(len as usize, plan.flash_len() * 2);
    // Whole sectors, and far less than the 64 KiB slot.
    assert_eq!(plan.flash_len() % 4096, 0);
    assert!(plan.flash_len() < 64 * 1024, "{}", plan.flash_len());
    assert_eq!(
        plan.regions[0].bytes.len(),
        plan.image_len.div_ceil(4096) * 4096
    );
    assert_eq!(plan.regions[1].bytes.len(), 4096);
}

#[test]
fn runtime_jit_sets_the_flag_in_the_app_slot_header() {
    // A regression here is silent on the board, which just interprets, so
    // the path from the manifest to the image is held here
    // (docs/decisions.md A-14).
    let dir = tmp("jit");
    let app = dir.join("blink.wasm");
    std::fs::write(&app, build("blink-rs")).expect("cannot write");
    for (jit, toml) in [
        (true, "version = 1\n[runtime]\njit = true\n"),
        (false, "version = 1\n"),
    ] {
        let manifest = dir.join("wasmicon.toml");
        std::fs::write(&manifest, toml).expect("cannot write");
        let mut o = opts(app.clone(), Some("rp2350"));
        o.manifest = Some(manifest::load(&manifest).expect("loads"));
        let plan = prepared(&o);
        assert_eq!(plan.jit, jit);
        let (h, wasm) = slot::parse_app(&plan.regions[0].bytes)
            .unwrap_or_else(|e| panic!("cannot parse: {}", e.reason()));
        assert_eq!(h.jit(), jit);
        assert_eq!(wasm.len(), plan.wasm_len);
    }
}

#[test]
fn a_jit_app_on_a_firmware_without_the_tier_fails_the_capture() {
    // `deploy` cannot read the firmware before flashing, so the boot log of
    // `--monitor` decides (docs/decisions.md A-14).
    let dir = tmp("jit-capture");
    let app = dir.join("blink.wasm");
    std::fs::write(&app, build("blink-rs")).expect("cannot write");
    let manifest = dir.join("wasmicon.toml");
    std::fs::write(&manifest, "version = 1\n[runtime]\njit = true\n").expect("cannot write");
    let mut o = opts(app.clone(), Some("rp2350"));
    o.manifest = Some(manifest::load(&manifest).expect("loads"));
    let jit = prepared(&o);
    let plain = prepared(&opts(app, Some("rp2350")));
    let stats = |no_jit| monitor::Stats {
        bytes: 100,
        trace_lines: 3,
        no_jit,
        dropped: 0,
        trace_off: None,
        stopped: monitor::Stopped::Idle,
    };
    let judge = |plan: &deploy::Plan, no_jit| {
        deploy::judge_capture(plan, &stats(no_jit), monitor::Source::Uart).expect("judges")
    };
    assert!(
        !judge(&jit, true),
        "interpreted although the app asks for the JIT"
    );
    assert!(judge(&jit, false));
    // An interpreted app never sees the line, and is not judged by it.
    assert!(judge(&plain, true));
}

#[test]
fn the_jit_build_command_names_the_port_and_its_variant() {
    use wasmicon_port::profile;
    // For `--monitor`, the trace too: the default build has none
    // (docs/decisions.md A-20).
    assert_eq!(
        deploy::jit_trace_build_command(&profile::ESP32S3_PSRAM, false),
        "sh ports/esp32s3/build.sh build --release --features trace,jit,psram"
    );
    // `--uart` on an ESP32 board reads UART0, where only `trace-uart`
    // traces; a Pico traces there with `trace`.
    assert_eq!(
        deploy::jit_trace_build_command(&profile::ESP32C5, true),
        "cd ports/esp32c5 && cargo build --release --features trace-uart,jit"
    );
    assert_eq!(
        deploy::jit_trace_build_command(&profile::RP2350, true),
        "cd ports/rp2350 && cargo build --release --features trace,jit"
    );
    assert_eq!(
        wasmicon_cli::fw::build_command(&profile::RP2350, &[]),
        "cd ports/rp2350 && cargo build --release"
    );
    assert_eq!(
        deploy::jit_build_command(&profile::RP2350),
        "cd ports/rp2350 && cargo build --release --features jit"
    );
    assert_eq!(
        deploy::jit_build_command(&profile::ESP32S3_PSRAM),
        "sh ports/esp32s3/build.sh build --release --features jit,psram"
    );
    assert_eq!(
        deploy::jit_build_command(&profile::ESP32S3_LCD2),
        "sh ports/esp32s3/build.sh build --release --features jit,lcd2"
    );
    assert_eq!(
        deploy::jit_build_command(&profile::ESP32P4_PSRAM),
        "cd ports/esp32p4 && cargo build --release --features jit,psram"
    );
}

#[test]
fn an_espflash_board_gets_one_file_per_region() {
    // `espflash write-bin` takes one file at one offset.
    let dir = tmp("esp-files");
    let app = dir.join("blink.wasm");
    std::fs::write(&app, build("blink-rs")).expect("cannot write");

    let plan = prepared(&opts(app.clone(), Some("esp32s3")));
    let paths: Vec<_> = plan.writes.iter().map(|w| w.path.clone()).collect();
    assert_eq!(paths, [dir.join("blink.bin"), dir.join("blink.config.bin")]);
    for (w, r) in plan.writes.iter().zip(&plan.regions) {
        assert_eq!(w.offset, Some(r.offset));
        assert_eq!(std::fs::read(&w.path).expect("written"), r.bytes);
    }
    // The 1 MiB slot is no longer written whole.
    assert!(plan.flash_len() < 64 * 1024, "{}", plan.flash_len());

    // A deploy to a board that writes one file removes the config file left
    // by this one, so the two cannot be flashed together by hand.
    prepared(&opts(app.clone(), Some("esp32c5")));
    assert!(!dir.join("blink.config.bin").exists());
    prepared(&opts(app, Some("rp2350")));
    assert!(dir.join("blink.uf2").exists());
    prepared(&opts(dir.join("blink.wasm"), Some("esp32s3")));
    assert!(!dir.join("blink.uf2").exists());
}

#[test]
fn a_small_slot_goes_to_espflash_in_one_call() {
    // The ESP32-C5's 64 KiB slot: filling the gap costs less than a second
    // connection (docs/verification-report.md §49).
    let dir = tmp("esp-merged");
    let app = dir.join("blink.wasm");
    std::fs::write(&app, build("blink-rs")).expect("cannot write");

    let plan = prepared(&opts(app, Some("esp32c5")));
    assert_eq!(plan.writes.len(), 1);
    assert_eq!(plan.writes[0].path, dir.join("blink.bin"));
    assert_eq!(plan.writes[0].offset, Some(plan.regions[0].offset));
    let one = std::fs::read(&plan.writes[0].path).expect("written");
    // From the app slot to the end of the config slot, the gap erased.
    assert_eq!(one.len(), 64 * 1024 + 4096);
    assert_eq!(plan.flash_len(), one.len());
    assert!(one[plan.image_len..64 * 1024].iter().all(|b| *b == 0xff));
    assert_eq!(&one[64 * 1024..], plan.regions[1].bytes.as_slice());
    assert!(!dir.join("blink.config.bin").exists());
}

#[test]
fn only_the_last_espflash_call_lets_the_app_run() {
    // The app must not start between the app and the config slot, and every
    // call connects with the default reset: skipping it left the ESP32-C5
    // unreachable until RESET (docs/verification-report.md §49).
    let writes = [
        (0x10_0000, "a.bin".to_string()),
        (0x20_0000, "a.config.bin".to_string()),
    ];
    let calls = deploy::espflash_calls(&writes, None, false, None);
    assert_eq!(
        calls,
        [
            vec!["write-bin", "--after", "no-reset", "0x100000", "a.bin"],
            vec!["write-bin", "0x200000", "a.config.bin"],
        ]
    );
    // `--no-run`: none of them does.
    let calls = deploy::espflash_calls(&writes, None, true, None);
    assert!(calls.iter().all(|c| c.contains(&"no-reset".to_string())));
    assert!(calls.iter().all(|c| !c.contains(&"--before".to_string())));
}

#[test]
fn picotool_loads_the_uf2_file_and_leaves_the_start_to_a_reboot() {
    // `-x` cannot start an app from a UF2 without an executable image, so
    // the board stays in BOOTSEL and `picotool reboot` starts it once.
    assert_eq!(
        deploy::picotool_load_uf2_args("app.uf2", None),
        ["load", "app.uf2", "-t", "uf2", "-F"]
    );
}

#[test]
fn an_app_that_cannot_run_on_the_board_is_not_flashed() {
    // The point of this stage. sensor-display uses I2C and SPI, so it does
    // not run on rp2040 (the port returns unsupported). Flashed anyway, it
    // would fail only on hardware.
    let dir = tmp("check-fails");
    let app = dir.join("sensor.wasm");
    std::fs::write(&app, build("sensor-display-rs")).expect("cannot write");

    let msg = refused(&opts(app.clone(), Some("rp2040")), "a refusal to flash");
    assert!(msg.contains("check failed"), "{msg}");
    assert!(msg.contains("rp2040"), "{msg}");
    assert!(
        !dir.join("sensor.bin").exists(),
        "no image either (it stops before flashing)"
    );

    // The same app passes on rp2350.
    prepared(&opts(app, Some("rp2350")));
}

#[test]
fn a_board_without_a_slot_is_refused() {
    // The host has no flash. The three ports have slots.
    let dir = tmp("no-slot");
    let app = dir.join("blink.wasm");
    std::fs::write(&app, build("blink-rs")).expect("cannot write");

    let msg = refused(&opts(app, Some("host")), "no slot location");
    assert!(msg.contains("not decided"), "{msg}");
}

#[test]
fn the_board_must_be_named_somewhere() {
    // With no way to know where to write, nothing is guessed.
    let dir = tmp("no-board");
    let app = dir.join("blink.wasm");
    std::fs::write(&app, build("blink-rs")).expect("cannot write");

    let msg = refused(&opts(app, None), "no target board");
    assert!(msg.contains("--board"), "{msg}");
    assert!(msg.contains("wasmicon.toml"), "{msg}");
}

/// The smallest `Options` for looking at `Mode`. The path is not used.
fn mode_opts(no_run: bool, monitor: bool) -> deploy::Options {
    deploy::Options {
        path: PathBuf::from("x.wasm"),
        board: None,
        manifest: None,
        no_run,
        monitor,
        out: None,
        port: None,
        flash_baud: None,
        idle: None,
        timeout: None,
        ser: None,
        elf: None,
        uart: false,
    }
}

#[test]
fn no_run_keeps_an_espflash_board_halted() {
    use wasmicon_port::profile::Flasher;

    // The point: `espflash write-bin` does `--after hard-reset` by default,
    // so without suppression the app runs right after flashing despite
    // `--no-run`, and "written; runs on the next reset" would be a lie.
    // Nobody wants that before attaching a probe or on a board wired to a
    // motor.
    let m = deploy::Mode::of(
        &mode_opts(true, false),
        Flasher::Espflash { chip: "esp32s3" },
    );
    assert!(m.keep_halted, "resets despite --no-run");
    assert!(!m.hand_off);

    // `deploy` follows `picotool load -F` with `picotool reboot`, so
    // `--no-run` must skip the reboot.
    let m = deploy::Mode::of(&mode_opts(true, false), Flasher::Picotool);
    assert!(m.keep_halted, "runs despite --no-run");
}

#[test]
fn picotool_starts_the_app_once_or_not_at_all() {
    // `-f` reboots a forced board back into the app and `-x` runs one that
    // was in BOOTSEL; `-F` leaves either in BOOTSEL. A separate
    // `picotool reboot` after `-f` would start the app twice, and a
    // `--monitor` capture would hold two runs.
    let run = deploy::picotool_load_args("app.bin", 0x1010_0000, false, None);
    assert_eq!(
        run,
        [
            "load",
            "app.bin",
            "-t",
            "bin",
            "-o",
            "0x10100000",
            "-f",
            "-x"
        ]
    );
    let halt = deploy::picotool_load_args("app.bin", 0x1010_0000, true, None);
    assert_eq!(
        halt,
        ["load", "app.bin", "-t", "bin", "-o", "0x10100000", "-F"]
    );
}

#[test]
fn monitor_hands_the_port_over_only_when_it_is_shared() {
    use wasmicon_port::profile::Flasher;

    // A board with a shared port traces on UART0 only with `--uart`: then
    // it is not run by the flash step, and the reset is left to espflash.
    let mut o = mode_opts(false, true);
    o.uart = true;
    let m = deploy::Mode::of(&o, Flasher::Espflash { chip: "esp32s3" });
    assert!(m.hand_off && m.keep_halted && m.shared_port && !m.rtt);

    // With separate ports, open the port ourselves and reset ourselves.
    let m = deploy::Mode::of(&mode_opts(false, true), Flasher::Picotool);
    assert!(!m.hand_off && !m.keep_halted && !m.shared_port && !m.rtt);

    // With `--no-run` there is no capture (nothing runs, so nothing comes
    // out).
    let m = deploy::Mode::of(
        &mode_opts(true, true),
        Flasher::Espflash { chip: "esp32s3" },
    );
    assert!(!m.hand_off, "tries to capture although nothing runs");
    assert!(!m.rtt, "tries to capture although nothing runs");
    assert!(m.keep_halted);
}

#[test]
fn flash_baud_reaches_espflash_and_only_espflash() {
    use std::path::Path;
    use wasmicon_port::profile::Flasher;

    // A 4.2 MB assets image took 202 s at espflash's default 115200
    // (docs/verification-report.md §30).
    let args = deploy::espflash_write_args(
        0x10_0000,
        "app.bin",
        Some(Path::new("/dev/cu.usbmodem1")),
        true,
        Some(921_600),
    );
    assert_eq!(
        args,
        [
            "write-bin",
            "--port",
            "/dev/cu.usbmodem1",
            "--baud",
            "921600",
            "--after",
            "no-reset",
            "0x100000",
            "app.bin"
        ]
    );
    // Without it the command is what it was.
    assert_eq!(
        deploy::espflash_write_args(0x20_1000, "assets.bin", None, false, None),
        ["write-bin", "0x201000", "assets.bin"]
    );

    // picotool has no speed; accepting one silently would hide that.
    assert!(deploy::check_flash_baud(Some(921_600), Flasher::Picotool).is_err());
    assert!(deploy::check_flash_baud(None, Flasher::Picotool).is_ok());
    assert!(deploy::check_flash_baud(Some(921_600), Flasher::Espflash { chip: "esp32s3" }).is_ok());
}

#[test]
fn a_flashing_speed_for_picotool_is_refused_before_the_image_is_written() {
    let dir = tmp("flash-baud-pico");
    let app = dir.join("blink.wasm");
    std::fs::write(&app, build("blink-rs")).expect("cannot write");

    let mut o = opts(app, Some("rp2350"));
    o.flash_baud = Some(921_600);
    let msg = refused(&o, "a refusal of --flash-baud");
    assert!(msg.contains("picotool has no speed"), "{msg}");
    assert!(
        !dir.join("blink.uf2").exists(),
        "the image was written anyway"
    );
}

#[test]
fn the_capture_is_not_rewritten_by_espflash() {
    use std::path::Path;

    // Without `--no-addresses`, espflash appends a symbol line after data
    // that looks like a code address, and `trace diff` then sees lines the
    // board never printed (docs/verification-report.md §32).
    let args = deploy::espflash_monitor_args("esp32s3", Some(Path::new("/dev/cu.usbmodem1")));
    assert_eq!(
        args,
        [
            "monitor",
            "-c",
            "esp32s3",
            "--non-interactive",
            "--no-addresses",
            "--monitor-baud",
            "921600",
            "--port",
            "/dev/cu.usbmodem1"
        ]
    );
    assert!(deploy::espflash_monitor_args("esp32s3", None).contains(&"--no-addresses".to_string()));
}

#[test]
fn espflash_reads_at_the_firmwares_speed() {
    // espflash monitors at 115200 by default; UART0 runs at
    // `UART_BAUD`, so without this every byte is noise.
    let args = deploy::espflash_monitor_args("esp32s3", None);
    let at = args
        .iter()
        .position(|a| a == "--monitor-baud")
        .expect("--monitor-baud is passed");
    assert_eq!(args[at + 1], wasmicon_port::serial::UART_BAUD.to_string());
}

#[test]
fn the_bus_note_names_the_version_bus_lines_need() {
    // The note tells the user which firmware reads bus lines; it must follow
    // the version a table with a bus line is written in.
    let w = wasmicon_port::roles::Wiring {
        buses: wasmicon_port::roles::Buses {
            i2c0: Some(wasmicon_port::roles::I2cPins { sda: 1, scl: 2 }),
            spi0: None,
        },
        ..wasmicon_port::roles::Wiring::EMPTY
    };
    let want = format!("`roles=v{}` or later", w.version());
    assert!(deploy::BUS_FIRMWARE_NOTE.contains(&want), "{want}");
}

#[test]
fn ser_picks_the_pico_for_every_picotool_call() {
    // Two Picos connected: `--ser` names one, in BOOTSEL and running alike
    // (docs/firmware-manager.md §2).
    let ser = Some("E66164084319392A");
    assert_eq!(
        deploy::picotool_load_uf2_args("app.uf2", ser),
        [
            "load",
            "app.uf2",
            "-t",
            "uf2",
            "-F",
            "--ser",
            "E66164084319392A"
        ]
    );
    let args = deploy::picotool_load_args("app.bin", 0x1010_0000, false, ser);
    assert_eq!(args[args.len() - 2..], ["--ser", "E66164084319392A"]);
}

#[test]
fn ser_is_refused_for_an_espflash_board() {
    let dir = tmp("ser-esp");
    let app = dir.join("blink.wasm");
    std::fs::write(&app, build("blink-rs")).expect("cannot write");
    let mut o = opts(app.clone(), Some("esp32s3"));
    o.ser = Some("E66164084319392A".to_string());
    assert!(refused(&o, "--ser on espflash").contains("--port"));
    let mut o = opts(app, Some("rp2350"));
    o.ser = Some("E66164084319392A".to_string());
    prepared(&o);
}

#[test]
fn monitor_on_an_esp_board_captures_over_rtt_by_default() {
    // docs/decisions.md A-16: the trace of an ESP32 board goes to RTT.
    use wasmicon_port::profile::Flasher;
    let m = deploy::Mode::of(
        &mode_opts(false, true),
        Flasher::Espflash { chip: "esp32p4" },
    );
    // `run_rtt` resets and attaches; espflash must not run the app first.
    assert!(m.rtt && m.keep_halted && !m.hand_off);
}

#[test]
fn rtt_chip_is_the_espflash_chip_and_refuses_the_pico_boards() {
    use wasmicon_cli::monitor;
    use wasmicon_port::profile;
    assert_eq!(monitor::rtt_chip(&profile::ESP32S3_LCD2), Some("esp32s3"));
    assert_eq!(monitor::rtt_chip(&profile::ESP32P4_PSRAM), Some("esp32p4"));
    assert_eq!(monitor::rtt_chip(&profile::ESP32C5), Some("esp32c5"));
    assert_eq!(monitor::rtt_chip(&profile::RP2350), None);
    assert_eq!(monitor::rtt_chip(&profile::RP2040), None);
}

#[test]
fn the_probe_behind_an_esp_usb_jtag_port_is_selected_by_its_serial() {
    use wasmicon_cli::monitor::{PortInfo, Usb, probe_selector};
    let port = |vid, pid, serial: Option<&str>| PortInfo {
        path: PathBuf::from("/dev/cu.usbmodem1101"),
        usb: Some(Usb {
            vid,
            pid,
            product: None,
            serial: serial.map(str::to_string),
            interface: None,
        }),
    };
    assert_eq!(
        probe_selector(&port(0x303A, 0x1001, Some("38:44:BE:AA:0B:9C"))).as_deref(),
        Some("303a:1001:38:44:BE:AA:0B:9C")
    );
    // A CH343 bridge has no probe behind it; neither has a port with no serial.
    assert_eq!(
        probe_selector(&port(0x1A86, 0x55D3, Some("5B90164784"))),
        None
    );
    assert_eq!(probe_selector(&port(0x303A, 0x1001, None)), None);
}

#[test]
fn a_capture_with_dropped_lines_is_not_usable() {
    // An RTT capture that started late carries `! dropped`; it ran, but it is
    // not the whole trace (docs/abi-spec.md §9).
    let dir = tmp("dropped-capture");
    let app = dir.join("blink.wasm");
    std::fs::write(&app, build("blink-rs")).expect("cannot write");
    let plan = prepared(&opts(app, Some("esp32s3")));
    let stats = |dropped| monitor::Stats {
        bytes: 100,
        trace_lines: 3,
        no_jit: false,
        dropped,
        trace_off: None,
        stopped: monitor::Stopped::Idle,
    };
    for source in [
        monitor::Source::Uart,
        monitor::Source::UartPico,
        monitor::Source::UartEsp,
        monitor::Source::Rtt,
    ] {
        assert!(deploy::judge_capture(&plan, &stats(0), source).expect("judges"));
        assert!(!deploy::judge_capture(&plan, &stats(1), source).expect("judges"));
    }
}

#[test]
fn stream_counts_the_dropped_marks() {
    let capture = b"wasmicon esp32p4\r\n> a\r\n<\r\n! dropped 12\r\n> b\r\n<\r\n".to_vec();
    let mut sink = Vec::new();
    let stats = monitor::stream(
        std::io::Cursor::new(capture),
        &mut sink,
        Some(std::time::Duration::from_secs(1)),
        None,
    )
    .expect("streams");
    assert_eq!(stats.trace_lines, 4);
    assert_eq!(stats.dropped, 1);
}

#[test]
fn rtt_target_refuses_a_missing_elf_and_an_unknown_port() {
    use wasmicon_cli::monitor;
    let dir = tmp("rtt-target");
    let missing = dir.join("no-such.elf");
    let e = monitor::rtt_target(&wasmicon_port::profile::RP2350, None, None, false)
        .expect_err("a Pico has no RTT path");
    assert!(format!("{e:#}").contains("SWD probe"), "{e:#}");
    let s3 = &wasmicon_port::profile::ESP32S3;
    let e = monitor::rtt_target(s3, Some(&missing), None, false).expect_err("no ELF");
    assert!(format!("{e:#}").contains("is not a file"), "{e:#}");
    // An ELF without the RTT control block: a `notrace` build, the default
    // (docs/decisions.md A-20), or a `trace-uart` one. Refused before any
    // port is chosen, with the fix.
    let elf = dir.join("fw.elf");
    std::fs::write(&elf, b"\x7fELF").expect("cannot write");
    let e = monitor::rtt_target(s3, Some(&elf), Some(Path::new("/dev/no-such-port")), false)
        .expect_err("no RTT control block");
    let msg = format!("{e:#}");
    assert!(msg.contains("has no RTT control block"), "{msg}");
    assert!(
        msg.contains("--variant trace`") && msg.contains("--features trace`"),
        "{msg}"
    );
    // For a `[runtime] jit` app, a build with the JIT.
    let e = monitor::rtt_target(s3, Some(&elf), Some(Path::new("/dev/no-such-port")), true)
        .expect_err("no RTT control block");
    let msg = format!("{e:#}");
    assert!(
        msg.contains("--variant trace+jit`") && msg.contains("--features trace,jit`"),
        "{msg}"
    );
    std::fs::write(&elf, b"\x7fELF\0_SEGGER_RTT\0").expect("cannot write");
    let e = monitor::rtt_target(s3, Some(&elf), Some(Path::new("/dev/no-such-port")), false)
        .expect_err("no such port");
    assert!(format!("{e:#}").contains("not a serial port"), "{e:#}");
}

#[test]
fn a_capture_from_a_firmware_without_the_trace_stops_at_its_identity_line() {
    // The default build has no trace (docs/decisions.md A-20). Its identity
    // line says `trace=off`; a capture for the trace stops there instead of
    // waiting for silence, and the report names the fix.
    let capture = b"wasmicon rp2350\r\n\
        wasmicon id rp2350 fw=0.3.1 git=abc1234 abi=wasmicon:hal@0.1.0 trace=off jit pages=4\r\n\
        [info] blink start\r\n"
        .to_vec();
    let mut sink = Vec::new();
    let stats = monitor::stream_with(
        std::io::Cursor::new(capture.clone()),
        &mut sink,
        Some(std::time::Duration::from_secs(5)),
        None,
        monitor::Source::UartPico,
    )
    .expect("streams");
    assert!(
        stats.stopped == monitor::Stopped::NoTrace,
        "{}",
        stats.stopped.reason()
    );
    assert_eq!(stats.trace_lines, 0);
    let line = stats.trace_off.as_deref().expect("seen");
    let hint = monitor::no_trace_hint(line, Some("0.3.1"), monitor::Source::UartPico, false);
    assert!(
        hint.contains("`wasmicon fw install 0.3.1 --board rp2350 --variant trace+jit`")
            && hint.contains("`wasmicon fw flash 0.3.1/rp2350/trace+jit`")
            && hint.contains("--features trace,jit`"),
        "{hint}"
    );
    assert!(!monitor::report(&stats, monitor::Source::UartPico, false).expect("reports"));
    // A name that is not an installed release (a build by hand carries the
    // port's package version): the build comes first, the release is
    // `<version>`.
    let hint = monitor::no_trace_hint(line, None, monitor::Source::UartPico, false);
    assert!(
        hint.contains("build the port with `trace`: `cd ports/rp2350 && cargo build --release --features trace,jit`")
            && hint.contains("fw install <version> --board rp2350 --variant trace+jit`")
            && !hint.contains("0.3.1"),
        "{hint}"
    );
    // A `[runtime] jit` app on a firmware without the JIT: the fix has it,
    // or the next capture fails on the JIT instead.
    let hint = monitor::no_trace_hint(
        "wasmicon id rp2350 fw=0.3.1 trace=off pages=4",
        Some("0.3.1"),
        monitor::Source::UartPico,
        true,
    );
    assert!(hint.contains("--variant trace+jit`"), "{hint}");
    // An ESP32 board read on UART0 (`--uart`, or plain `monitor`): its
    // `trace` build sends the trace over RTT, so the fix is `trace-uart` or
    // the RTT capture.
    for source in [monitor::Source::UartEsp, monitor::Source::Uart] {
        let hint = monitor::no_trace_hint(
            "wasmicon id esp32c5 fw=0.3.1 trace=off pages=4",
            Some("0.3.1"),
            source,
            false,
        );
        assert!(
            hint.contains("`cd ports/esp32c5 && cargo build --release --features trace-uart`")
                && hint.contains("over RTT (`wasmicon monitor --board esp32c5`"),
            "{hint}"
        );
    }

    // Plain `monitor` reads on (the log is on UART0 too), and still says why
    // no trace came.
    let mut sink = Vec::new();
    let stats = monitor::stream(
        std::io::Cursor::new(capture),
        &mut sink,
        Some(std::time::Duration::from_millis(200)),
        None,
    )
    .expect("streams");
    assert!(stats.stopped != monitor::Stopped::NoTrace);
    assert!(stats.trace_off.is_some());

    // A build with the trace is not stopped.
    let mut sink = Vec::new();
    let stats = monitor::stream_with(
        std::io::Cursor::new(b"wasmicon id esp32c5 fw=0.3.1 trace=on pages=4\n> a\n<\n".to_vec()),
        &mut sink,
        Some(std::time::Duration::from_millis(200)),
        None,
        monitor::Source::UartPico,
    )
    .expect("streams");
    assert!(stats.trace_off.is_none());
    assert_eq!(stats.trace_lines, 2);

    // A local build's name is not a release to install.
    let hint = monitor::no_trace_hint(
        "wasmicon id esp32s3-psram fw=0.3.1+local.1a2b git=x trace=off pages=112",
        None,
        monitor::Source::Rtt,
        false,
    );
    assert!(
        hint.contains("fw install <version> --board esp32s3-psram --variant trace`")
            && hint.contains("sh ports/esp32s3/build.sh build --release --features trace,psram`"),
        "{hint}"
    );
}

#[test]
fn deploy_rtt_with_a_missing_elf_stops_before_flashing() {
    // Settled before the write: flashed halted, a bad `--elf` would otherwise
    // leave the board parked in its bootloader.
    let dir = tmp("rtt-missing-elf");
    let app = dir.join("blink.wasm");
    std::fs::write(&app, build("blink-rs")).expect("cannot write");
    let mut o = opts(app, Some("esp32s3"));
    o.no_run = false;
    o.monitor = true;
    o.elf = Some(dir.join("no-such.elf"));
    // `run` would call espflash after the check; the check fails first, so
    // no flasher runs here.
    let e = deploy::run(&o).expect_err("refused");
    assert!(format!("{e:#}").contains("is not a file"), "{e:#}");
}

#[test]
fn elf_and_uart_are_refused_where_they_mean_nothing() {
    // `--elf` names the ELF of an RTT capture; `--uart` picks UART0 on a board
    // that would otherwise use RTT. Before anything is flashed.
    let dir = tmp("elf-uart");
    let app = dir.join("blink.wasm");
    std::fs::write(&app, build("blink-rs")).expect("cannot write");
    let elf = dir.join("fw.elf");
    std::fs::write(&elf, b"\x7fELF").expect("cannot write");

    let mut o = opts(app.clone(), Some("esp32s3"));
    o.no_run = false;
    o.monitor = true;
    o.uart = true;
    o.elf = Some(elf.clone());
    let e = deploy::run(&o).expect_err("--elf with --uart");
    assert!(
        format!("{e:#}").contains("--elf is for the RTT capture"),
        "{e:#}"
    );

    let mut o = opts(app, Some("rp2350"));
    o.no_run = false;
    o.monitor = true;
    o.uart = true;
    let e = deploy::run(&o).expect_err("--uart on a Pico");
    assert!(
        format!("{e:#}").contains("--uart is for an ESP32 board"),
        "{e:#}"
    );
}

#[test]
fn the_uart_note_names_the_version_the_uart_line_needs() {
    let w = wasmicon_port::roles::Wiring {
        uart1: Some(wasmicon_port::roles::UartPins { tx: 17, rx: 18 }),
        ..wasmicon_port::roles::Wiring::EMPTY
    };
    let want = format!("`roles=v{}` or later", w.version());
    assert!(deploy::UART_FIRMWARE_NOTE.contains(&want), "{want}");
}

/// `[board.<name>.uart.1]` reaches the config slot only for an app that
/// imports `uart`. Any other app gets the table at the version its other
/// entries need: the `@uart1=` line needs version 7, and a firmware that
/// reads only up to version 6 would refuse the whole table, roles and all.
/// (No board port has a guest UART yet, so the line itself is locked in by
/// `manifest`'s tests.)
#[test]
fn deploy_writes_no_uart_line_for_an_app_without_uart() {
    let dir = tmp("uart-line");
    let app = dir.join("blink.wasm");
    std::fs::write(&app, build("blink-rs")).expect("cannot write");
    let toml = dir.join("wasmicon.toml");
    std::fs::write(
        &toml,
        "version = 1\n[requirements]\npin-roles = [\"led\"]\n\
         [board.esp32s3.roles]\nled = 2\n\
         [board.esp32s3.uart.1]\ntx = 17\nrx = 18\n",
    )
    .expect("cannot write");
    let manifest = manifest::load(&toml).unwrap_or_else(|e| panic!("{e:#}"));
    let plan = prepared(&deploy::Options {
        manifest: Some(manifest),
        ..opts(app, Some("esp32s3"))
    });
    assert_eq!(plan.uart, None);
    let slot = &plan.regions[1].bytes;
    assert_eq!(u16::from_le_bytes([slot[4], slot[5]]), 1);
    assert!(
        !slot.windows(7).any(|w| w == b"@uart1="),
        "no uart line in the slot"
    );
    let w = wasmicon_port::roles::parse(
        slot,
        &wasmicon_port::roles::Limits::of(&wasmicon_port::profile::ESP32S3),
    )
    .unwrap_or_else(|e| panic!("{}", e.reason()));
    assert_eq!(w.uart1, None);
    assert_eq!(w.roles.get(b"led"), Some(2));
}

/// An app that imports `uart` is not flashed where `open(1, ...)` would be
/// `unsupported`: on a board with a guest UART but no
/// `[board.<name>.uart.1]`, as here (no `wasmicon.toml` at all), or on a
/// board port without one (tests/check.rs).
#[test]
fn a_uart_app_without_the_table_is_not_flashed() {
    let dir = tmp("uart-no-table");
    let app = dir.join("uart.wasm");
    std::fs::write(&app, build("uart-loopback-rs")).expect("cannot write");
    let msg = refused(&opts(app, Some("esp32s3")), "a refusal to flash");
    // One failure: the ESP32-S3 has no uart table, said once.
    assert!(
        msg.contains("check failed (1 failures on esp32s3)"),
        "{msg}"
    );
}

#[test]
fn only_a_pinned_or_jit_project_reads_the_board() {
    let dir = tmp("expect");
    let app = dir.join("blink.wasm");
    std::fs::write(&app, build("blink-rs")).expect("cannot write");
    for (toml, pin, jit) in [
        ("version = 1\n", None, false),
        ("version = 1\n[runtime]\njit = true\n", None, true),
        (
            "version = 1\n[firmware]\nversion = \"0.3.1\"\n",
            Some("0.3.1/rp2350/notrace"),
            false,
        ),
    ] {
        let manifest = dir.join("wasmicon.toml");
        std::fs::write(&manifest, toml).expect("cannot write");
        let mut o = opts(app.clone(), Some("rp2350"));
        o.manifest = Some(manifest::load(&manifest).expect("loads"));
        let plan = prepared(&o);
        assert_eq!(plan.expect.pin.as_deref(), pin, "{toml}");
        assert_eq!(plan.expect.jit, jit, "{toml}");
        assert_eq!(plan.expect.reads_board(), pin.is_some() || jit, "{toml}");
    }
    // No manifest: as before, no read.
    assert!(
        !prepared(&opts(app.clone(), Some("rp2350")))
            .expect
            .reads_board()
    );

    // The drivers come from the board's tables, for what the app imports:
    // blink opens none, touch-demo the display and the touch panel.
    let toml = repo_root().join("apps/touch-demo-rs/wasmicon.toml");
    let mut o = opts(app, Some("esp32s3"));
    o.manifest = Some(manifest::load(&toml).expect("loads"));
    assert_eq!(prepared(&o).expect.drivers, vec![]);
    assert_eq!(prepared(&o).expect.devices, Vec::<&str>::new());
    let touch = dir.join("touch.wasm");
    std::fs::write(&touch, build("touch-demo-rs")).expect("cannot write");
    o.path = touch;
    assert_eq!(
        prepared(&o).expect.drivers,
        vec![("display", "ili9341"), ("touch", "xpt2046")]
    );
    assert_eq!(prepared(&o).expect.devices, vec!["display", "touch"]);
}

#[test]
fn the_gate_stops_on_the_wrong_build_and_only_then() {
    use deploy::{Expect, Gate, gate};
    use wasmicon_cli::fw::current::BoardBuild::{Build, Predates, Unreadable};
    let pinned = Expect {
        pin: Some("0.3.1/rp2350/trace+jit".to_string()),
        jit: true,
        devices: vec![],
        drivers: vec![],
    };
    let jit = Expect {
        pin: None,
        jit: true,
        devices: vec![],
        drivers: vec![],
    };
    let stops = |e: &Expect, b, want: &str| match gate(e, &b, "rp2350") {
        Gate::Stop(why) => assert!(why.contains(want), "{why}"),
        Gate::Go(_) => panic!("{b:?} should stop"),
    };
    // A pin: exactly the pinned build, read.
    assert_eq!(
        gate(
            &pinned,
            &Build("0.3.1/rp2350/trace+jit".to_string()),
            "rp2350"
        ),
        Gate::Go(None)
    );
    stops(
        &pinned,
        Build("0.3.1/rp2350/trace".to_string()),
        "wasmicon fw flash 0.3.1/rp2350/trace+jit",
    );
    stops(
        &pinned,
        Build("0.3.0/rp2350/trace+jit".to_string()),
        "pins 0.3.1",
    );
    stops(
        &pinned,
        Predates("0.1.0/wasmicon-rp2350".to_string()),
        "before build IDs",
    );
    stops(
        &pinned,
        Unreadable("no board".to_string()),
        "cannot be checked",
    );
    // The JIT without a pin: any build with it; a firmware that cannot be
    // read keeps the note and the `--monitor` check of before.
    assert_eq!(
        gate(
            &jit,
            &Build("0.4.0/rp2350/notrace+jit".to_string()),
            "rp2350"
        ),
        Gate::Go(None)
    );
    stops(
        &jit,
        Build("0.4.0/rp2350/trace".to_string()),
        "--variant trace+jit",
    );
    // A build by hand names no release: build it again with the JIT, or
    // flash the release it came from.
    for want in [
        "cd ports/rp2350 && cargo build --release --features trace,jit",
        "wasmicon fw install 0.4.0 --board rp2350 --variant trace+jit \
         && wasmicon fw flash 0.4.0/rp2350/trace+jit",
    ] {
        stops(&jit, Build("0.4.0+dev/rp2350/trace".to_string()), want);
    }
    assert!(matches!(
        gate(&jit, &Predates("x".to_string()), "rp2350"),
        Gate::Go(Some(_))
    ));
    assert!(matches!(
        gate(&jit, &Unreadable("x".to_string()), "rp2350"),
        Gate::Go(Some(_))
    ));
    // Neither: nothing to check.
    let none = Expect {
        pin: None,
        jit: false,
        devices: vec![],
        drivers: vec![],
    };
    assert_eq!(
        gate(&none, &Unreadable("x".to_string()), "rp2350"),
        Gate::Go(None)
    );
}

#[test]
fn the_driver_gate_stops_on_a_build_without_the_app_s_driver() {
    use deploy::{Expect, Gate, driver_gate};
    use wasmicon_cli::fw::current::BoardBuild::{Build, Predates, Unreadable};
    use wasmicon_cli::fw::manifest::Facts;
    use wasmicon_port::profile;
    let expect = Expect {
        pin: None,
        jit: true,
        devices: vec!["display", "touch"],
        drivers: vec![("display", "ili9341"), ("touch", "xpt2046")],
    };
    let id = Build("0.3.1+local.1a2b/esp32s3/notrace+jit".to_string());
    let every = Facts::of(&profile::ESP32S3);
    assert!(every.display_drivers.iter().any(|d| d == "ili9341"));
    assert_eq!(
        driver_gate(&expect, &id, &Ok(Some(every.clone())), "esp32s3"),
        Gate::Go(None)
    );
    // A local build with only the ST7789: the app's ILI9341 is missing.
    let mut st7789 = every.clone();
    st7789.display_drivers = vec!["st7789".to_string()];
    st7789.touch_drivers = vec![];
    match driver_gate(&expect, &id, &Ok(Some(st7789.clone())), "esp32s3") {
        Gate::Stop(why) => {
            assert!(why.contains("`ili9341` display driver"), "{why}");
            assert!(
                why.contains("`wasmicon fw build --board esp32s3 --variant notrace+jit"),
                "{why}"
            );
            assert!(
                why.contains("`wasmicon fw install 0.3.1 --board esp32s3 --variant notrace+jit`"),
                "{why}"
            );
            assert!(
                why.contains("`wasmicon fw flash 0.3.1/esp32s3/notrace+jit`"),
                "{why}"
            );
        }
        g @ Gate::Go(_) => panic!("should stop: {g:?}"),
    }
    // The display there, the touch panel not.
    let mut no_touch = every.clone();
    no_touch.touch_drivers = vec![];
    assert!(matches!(
        driver_gate(&expect, &id, &Ok(Some(no_touch.clone())), "esp32s3"),
        Gate::Stop(why) if why.contains("`xpt2046` touch driver")
    ));
    // A release without the driver: no release to fall back on, only the
    // build of the port.
    let release = Build("0.3.1/esp32s3/notrace+jit".to_string());
    assert!(matches!(
        driver_gate(&expect, &release, &Ok(Some(st7789.clone())), "esp32s3"),
        Gate::Stop(why) if why.contains("every driver") && !why.contains("fw install")
    ));
    // A manifest that cannot be read: said, with the reason, not judged.
    assert!(matches!(
        driver_gate(&expect, &id, &Err(anyhow::anyhow!("format 9")), "esp32s3"),
        Gate::Go(Some(n)) if n.contains("cannot read") && n.contains("format 9")
    ));
    // No manifest (a build by hand): said, not judged.
    let dev = Build("0.3.1+dev/esp32s3/notrace+jit".to_string());
    assert!(matches!(
        driver_gate(&expect, &dev, &Ok(None), "esp32s3"),
        Gate::Go(Some(n)) if n.contains("not checked")
    ));
    // A board not read, or from before build IDs, and an app that opens
    // no driver: nothing to judge.
    for b in [Predates("x".to_string()), Unreadable("x".to_string())] {
        assert_eq!(
            driver_gate(&expect, &b, &Ok(None), "esp32s3"),
            Gate::Go(None)
        );
    }
    // An app that imports touch with no `[board.<name>.touch]` table: the
    // driver is not known, but a build without any touch driver does not
    // link it.
    let no_table = Expect {
        drivers: vec![("display", "st7789")],
        ..expect.clone()
    };
    let mut st_only = st7789.clone();
    st_only.interfaces.retain(|i| i != "touch");
    assert!(matches!(
        driver_gate(&no_table, &id, &Ok(Some(st_only.clone())), "esp32s3"),
        Gate::Stop(why) if why.contains("imports `touch`") && why.contains("would not link")
    ));
    assert_eq!(
        driver_gate(&no_table, &id, &Ok(Some(every.clone())), "esp32s3"),
        Gate::Go(None)
    );
    let none = Expect {
        devices: vec![],
        drivers: vec![],
        ..expect
    };
    assert_eq!(
        driver_gate(&none, &id, &Ok(Some(st7789.clone())), "esp32s3"),
        Gate::Go(None)
    );
}
