//! Locks in how `wasmicon fw` names, builds and describes firmware
//! (docs/firmware-manager.md §4, §9).

use std::path::{Path, PathBuf};

use wasmicon_cli::fw::{self, Variant, manifest};
use wasmicon_port::profile;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root not found")
}

fn tmp(name: &str) -> PathBuf {
    let dir = repo_root().join("target/tmp/fw").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("cannot create the temp dir");
    dir
}

#[test]
fn variants_read_back_and_files_keep_to_asset_characters() {
    for v in Variant::ALL {
        assert_eq!(Variant::parse(&v.name()).expect("parses"), v);
    }
    assert!(Variant::parse("jit").is_err());
    let name = fw::file_name(
        "0.3.1",
        &profile::ESP32S3_PSRAM,
        Variant {
            trace: false,
            jit: true,
        },
    );
    assert_eq!(name, "wasmicon-esp32s3-psram-notrace-jit-0.3.1.elf");
    assert!(
        name.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    );
}

#[test]
fn the_port_of_a_profile_is_what_its_build_script_names() {
    // `ports/common/build/git.rs` derives the profile from the port and its
    // `psram` / `lcd2` feature; the firmware asserts it matches its own.
    for p in fw::firmware_profiles() {
        let (dir, feature) = fw::port_of(p);
        let named = match feature {
            Some(f) => format!("{dir}-{f}"),
            None => dir.to_string(),
        };
        assert_eq!(named, p.name);
    }
}

#[test]
fn a_build_names_its_variant_features_only() {
    let (cmd, args) = fw::build_argv(
        &profile::ESP32S3_LCD2,
        Variant {
            trace: false,
            jit: true,
        },
    );
    assert_eq!(cmd, "sh");
    assert_eq!(
        args,
        [
            "ports/esp32s3/build.sh",
            "build",
            "--release",
            "--locked",
            "--no-default-features",
            "--features",
            "jit,lcd2,backend-ili9341,backend-st7789"
        ]
    );
    let (cmd, args) = fw::build_argv(
        &profile::RP2350,
        Variant {
            trace: false,
            jit: false,
        },
    );
    assert_eq!(cmd, "cargo");
    assert_eq!(
        args,
        [
            "build",
            "--release",
            "--locked",
            "--no-default-features",
            "--features",
            "backend-ili9341,backend-st7789"
        ]
    );
    // The RP2040 has no display, so no backend to keep.
    let (_, args) = fw::build_argv(
        &profile::RP2040,
        Variant {
            trace: true,
            jit: false,
        },
    );
    assert_eq!(
        args,
        [
            "build",
            "--release",
            "--locked",
            "--no-default-features",
            "--features",
            "trace"
        ]
    );
}

/// A release build keeps every backend through `--no-default-features`, so
/// each feature `backend_features` names must exist in the port and be one of
/// its defaults (docs/firmware-manager.md §8).
#[test]
fn every_backend_feature_is_a_default_of_its_port() {
    let root = repo_root();
    for p in fw::firmware_profiles() {
        let (dir, _) = fw::port_of(p);
        let toml = std::fs::read_to_string(root.join("ports").join(dir).join("Cargo.toml"))
            .expect("reads the port manifest");
        let default = toml
            .lines()
            .find(|l| l.starts_with("default = "))
            .unwrap_or_else(|| panic!("{dir}: no default features"));
        for f in fw::backend_features(p) {
            assert!(
                toml.lines()
                    .any(|l| l.starts_with(&format!("{f} = [\"wasmicon-port/{f}\"]"))),
                "{}: ports/{dir} has no feature `{f}` forwarded to wasmicon-port",
                p.name
            );
            assert!(
                default.contains(&format!("\"{f}\"")),
                "{}: `{f}` is not a default of ports/{dir}",
                p.name
            );
        }
    }
}

#[test]
fn the_elf_comes_from_the_port_target() {
    let root = repo_root();
    assert_eq!(
        fw::elf_path(&root, &profile::RP2350).expect("reads the config"),
        root.join("ports/rp2350/target/thumbv8m.main-none-eabihf/release/wasmicon-rp2350")
    );
    assert_eq!(
        fw::elf_path(&root, &profile::ESP32S3_PSRAM).expect("reads the config"),
        root.join("ports/esp32s3/target/xtensa-esp32s3-none-elf/release/wasmicon-esp32s3")
    );
}

fn entry(version: &str, p: &profile::Profile, v: Variant) -> manifest::Entry {
    manifest::Entry {
        id: fw::build_id(version, p, v),
        profile: p.name.to_string(),
        variant: v.name(),
        file: fw::file_name(version, p, v),
        sha256: "00".repeat(32),
        size: 1234,
        git: "v0.3.1-0-gba2ce81".to_string(),
        flash: Vec::new(),
    }
}

#[test]
fn a_manifest_gathers_the_entries_and_reads_back() {
    let dir = tmp("manifest");
    for (p, v) in [
        (&profile::RP2350, Variant::ALL[0]),
        (&profile::ESP32S3_PSRAM, Variant::ALL[3]),
    ] {
        let e = entry("0.3.1", p, v);
        std::fs::write(
            dir.join(format!("{}.toml", e.file)),
            toml::to_string(&e).expect("serializes"),
        )
        .expect("writes");
    }
    let m = manifest::write(&dir, "0.3.1").expect("writes the manifest");
    let text = std::fs::read_to_string(dir.join("manifest.toml")).expect("reads");
    let back = manifest::Manifest::parse(&text).expect("parses");
    assert_eq!(back, m);
    let b = back
        .find("0.3.1/esp32s3-psram/notrace+jit")
        .expect("has the build");
    assert_eq!(b.facts.flasher, "espflash:esp32s3");
    assert_eq!(b.facts.arena as usize, profile::ESP32S3_PSRAM.arena);
    assert_eq!(
        b.facts.max_memory_pages,
        profile::ESP32S3_PSRAM.config.max_memory_pages
    );
    assert!(back.find("0.3.1/rp2350/trace").is_some());
}

#[test]
fn a_manifest_from_a_newer_cli_or_of_mixed_versions_is_refused() {
    let dir = tmp("refused");
    let e = entry("0.3.1", &profile::RP2350, Variant::ALL[0]);
    std::fs::write(dir.join("a.toml"), toml::to_string(&e).expect("serializes")).expect("writes");
    let e = manifest::write(&dir, "0.4.0").expect_err("the entry is 0.3.1");
    assert!(
        format!("{e:#}").contains("is not of version 0.4.0"),
        "{e:#}"
    );
    let m = manifest::write(&dir, "0.3.1").expect("writes");
    let text = toml::to_string(&manifest::Manifest { format: 99, ..m }).expect("serializes");
    let e = manifest::Manifest::parse(&text).expect_err("format 99");
    assert!(
        format!("{e:#}").contains("newer than this wasmicon"),
        "{e:#}"
    );
}

/// A release laid out as `fw release-build` and `fw manifest` leave it, with
/// stand-in files, for `WASMICON_FW_SOURCE`.
fn fake_release(name: &str, version: &str, builds: &[(&profile::Profile, Variant)]) -> PathBuf {
    let dir = tmp(name).join("dist");
    std::fs::create_dir_all(&dir).expect("creates");
    for (p, v) in builds {
        let file = fw::file_name(version, p, *v);
        let body = format!("firmware {}", fw::build_id(version, p, *v));
        std::fs::write(dir.join(&file), &body).expect("writes");
        let e = manifest::Entry {
            id: fw::build_id(version, p, *v),
            profile: p.name.to_string(),
            variant: v.name(),
            sha256: fw::sha256_file(&dir.join(&file)).expect("hashes"),
            size: body.len() as u64,
            file: file.clone(),
            git: "test".to_string(),
            flash: Vec::new(),
        };
        std::fs::write(
            dir.join(format!("{file}.toml")),
            toml::to_string(&e).expect("serializes"),
        )
        .expect("writes");
    }
    manifest::write(&dir, version).expect("writes the manifest");
    dir
}

/// Runs `wasmicon` with the store in `home` and releases from `source`.
fn wasmicon(home: &Path, source: &Path, args: &[&str]) -> (bool, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_wasmicon"))
        .args(args)
        .current_dir(home)
        .env("WASMICON_HOME", home)
        .env("WASMICON_FW_SOURCE", source)
        .output()
        .expect("runs");
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    (out.status.success(), text)
}

#[test]
fn install_takes_the_board_s_build_and_checks_its_hash() {
    let source = fake_release(
        "install",
        "0.3.1",
        &[
            (&profile::RP2350, Variant::ALL[0]),
            (&profile::RP2350, Variant::ALL[1]),
            (&profile::RP2350, Variant::ALL[2]),
            (&profile::ESP32C5, Variant::ALL[0]),
        ],
    );
    let home = source.parent().expect("parent").join("home");
    std::fs::create_dir_all(&home).expect("creates");

    // The default variant has no trace (docs/decisions.md A-20), and the
    // output says how to get one that has.
    let (ok, out) = wasmicon(
        &home,
        &source,
        &["fw", "install", "0.3.1", "--board", "rp2350"],
    );
    assert!(ok, "{out}");
    assert!(out.contains("installed 0.3.1/rp2350/notrace "), "{out}");
    assert!(
        out.contains("fw flash 0.3.1/rp2350/notrace\n") && out.contains("--variant trace "),
        "{out}"
    );
    let (ok, out) = wasmicon(&home, &source, &["fw", "list"]);
    assert!(ok, "{out}");
    assert!(out.contains("0.3.1/rp2350/notrace "), "{out}");
    assert!(!out.contains("/trace"), "only the default variant: {out}");

    // The trace variant on request.
    let (ok, out) = wasmicon(
        &home,
        &source,
        &[
            "fw",
            "install",
            "0.3.1",
            "--board",
            "rp2350",
            "--variant",
            "trace",
        ],
    );
    assert!(ok, "{out}");
    assert!(out.contains("fw flash 0.3.1/rp2350/trace\n"), "{out}");
    assert!(!out.contains("sends no trace"), "{out}");

    // The JIT variant on request.
    let (ok, out) = wasmicon(
        &home,
        &source,
        &[
            "fw",
            "install",
            "0.3.1",
            "--board",
            "rp2350",
            "--variant",
            "trace+jit",
        ],
    );
    assert!(ok, "{out}");
    let (_, out) = wasmicon(&home, &source, &["fw", "list"]);
    assert!(out.contains("0.3.1/rp2350/trace+jit"), "{out}");

    // A build the release does not have.
    let (ok, out) = wasmicon(
        &home,
        &source,
        &["fw", "install", "0.3.1", "--board", "rp2040"],
    );
    assert!(!ok && out.contains("no build that matches"), "{out}");

    // A file changed in the store is not flashed.
    let file =
        home.join("firmware/0.3.1")
            .join(fw::file_name("0.3.1", &profile::RP2350, Variant::ALL[0]));
    std::fs::write(&file, "tampered").expect("writes");
    let (ok, out) = wasmicon(&home, &source, &["fw", "flash", "0.3.1/rp2350/trace"]);
    assert!(!ok && out.contains("does not match its manifest"), "{out}");

    // Not installed yet: the error names the install, with the variant,
    // which is not the default one.
    let (ok, out) = wasmicon(&home, &source, &["fw", "flash", "0.3.1/esp32c5/trace"]);
    assert!(
        !ok && out.contains("fw install 0.3.1 --board esp32c5 --variant trace`"),
        "{out}"
    );
    // A version with no manifest in the store at all: the same message
    // (`fw::installed_build`, which the RTT capture's ELF lookup shares).
    let (ok, out) = wasmicon(&home, &source, &["fw", "flash", "0.9.9/esp32c5/trace"]);
    assert!(
        !ok && out.contains("`0.9.9/esp32c5/trace` is not installed")
            && out.contains("fw install 0.9.9 --board esp32c5"),
        "{out}"
    );
}

#[test]
fn install_all_names_the_default_and_the_trace_build_to_flash() {
    let builds: Vec<(&profile::Profile, Variant)> = Variant::ALL
        .iter()
        .map(|v| (&profile::RP2350, *v))
        .collect();
    let source = fake_release("install-all", "0.3.1", &builds);
    let home = source.parent().expect("parent").join("home");
    std::fs::create_dir_all(&home).expect("creates");

    // Every variant is installed, so the trace one is not asked for again;
    // the output names it to flash instead.
    let args = [
        "fw",
        "install",
        "0.3.1",
        "--board",
        "rp2350",
        "--variant",
        "all",
    ];
    let (ok, out) = wasmicon(&home, &source, &args);
    assert!(ok, "{out}");
    assert!(out.contains("fw flash 0.3.1/rp2350/notrace\n"), "{out}");
    assert!(
        out.contains("notrace sends no trace; for deploy --monitor and trace diff flash\n  0.3.1/rp2350/trace\n"),
        "{out}"
    );
    assert!(!out.contains("as well"), "{out}");

    // With `--board`, a `[runtime] jit` project is still read for the
    // variant to flash.
    std::fs::write(
        home.join("wasmicon.toml"),
        "version = 1\n[runtime]\njit = true\n",
    )
    .expect("writes");
    let (ok, out) = wasmicon(&home, &source, &args);
    assert!(ok, "{out}");
    assert!(
        out.contains("fw flash 0.3.1/rp2350/notrace+jit\n")
            && out.contains("trace diff flash\n  0.3.1/rp2350/trace+jit\n"),
        "{out}"
    );
}

#[test]
fn a_trace_fix_names_a_release_only_when_it_is_installed() {
    // A build by hand names itself `<version>+dev` and a local build
    // `+local.<hash>`: neither names a release. A bare version is a release
    // only when the store has it (`fw::installed_release`).
    // `trace diff` gives the fix for a `trace=off` capture without a board.
    let source = fake_release(
        "fix-release",
        "0.3.1",
        &[(&profile::RP2350, Variant::ALL[2])],
    );
    let home = source.parent().expect("parent").join("home");
    std::fs::create_dir_all(&home).expect("creates");
    let (ok, out) = wasmicon(
        &home,
        &source,
        &["fw", "install", "0.3.1", "--board", "rp2350"],
    );
    assert!(ok, "{out}");
    let traced = home.join("a.log");
    std::fs::write(&traced, "> a/b(1)\n< 0\n").expect("writes");
    let diff = |fw: &str| {
        let off = home.join("off.log");
        std::fs::write(
            &off,
            format!("wasmicon id rp2350 fw={fw} git=x trace=off pages=4\n[info] hi\n"),
        )
        .expect("writes");
        let (ok, out) = wasmicon(
            &home,
            &source,
            &[
                "trace",
                "diff",
                traced.to_str().expect("utf-8"),
                off.to_str().expect("utf-8"),
            ],
        );
        assert!(!ok, "{out}");
        out
    };
    let out = diff("0.3.1");
    assert!(
        out.contains("install and flash its trace build: `wasmicon fw install 0.3.1 --board rp2350 --variant trace`"),
        "{out}"
    );
    for name in ["0.1.0", "0.3.1+dev", "0.3.1+local.1a2b"] {
        let out = diff(name);
        assert!(
            out.contains("build the port with `trace`: `cd ports/rp2350")
                && out.contains("`wasmicon fw install <version> --board rp2350 --variant trace`"),
            "{name}: {out}"
        );
    }
}

#[test]
fn a_download_that_does_not_match_is_not_kept() {
    let source = fake_release("corrupt", "0.3.1", &[(&profile::RP2350, Variant::ALL[0])]);
    let file = source.join(fw::file_name("0.3.1", &profile::RP2350, Variant::ALL[0]));
    std::fs::write(&file, "changed after the manifest").expect("writes");
    let home = source.parent().expect("parent").join("home");
    std::fs::create_dir_all(&home).expect("creates");
    let (ok, out) = wasmicon(
        &home,
        &source,
        &[
            "fw",
            "install",
            "0.3.1",
            "--board",
            "rp2350",
            "--variant",
            "trace",
        ],
    );
    assert!(!ok && out.contains("does not match the manifest"), "{out}");
    let (_, out) = wasmicon(&home, &source, &["fw", "list"]);
    assert!(out.contains("no firmware installed"), "{out}");
}

#[test]
fn a_build_id_is_checked_before_anything_runs() {
    assert!(fw::parse_id("0.3.1/rp2350/trace+jit").is_ok());
    assert!(fw::parse_id("0.3.1/host/trace").is_err());
    assert!(fw::parse_id("0.3.1/rp2350").is_err());
    assert!(fw::parse_id("../x/rp2350/trace").is_err());
}

#[test]
fn the_board_s_build_is_read_from_an_esp_image_head() {
    use wasmicon_cli::fw::current;
    let mut head = vec![0u8; current::ESP_HEAD_LEN];
    head[0] = 0xE9;
    head[0x20..0x24].copy_from_slice(&0xABCD_5432u32.to_le_bytes());
    head[0x30..0x35].copy_from_slice(b"0.3.1");
    head[0x50..0x63].copy_from_slice(b"esp32c5/notrace+jit");
    let pair = current::parse_esp_head(&head).expect("parses");
    assert_eq!(
        current::build_id(pair).expect("a build ID"),
        "0.3.1/esp32c5/notrace+jit"
    );
    // A firmware from before the build ID names its package instead.
    head[0x50..0x63].fill(0);
    head[0x50..0x60].copy_from_slice(b"wasmicon-esp32c5");
    let pair = current::parse_esp_head(&head).expect("parses");
    let e = current::build_id(pair).expect_err("no build ID");
    assert!(format!("{e:#}").contains("predates `fw`"), "{e:#}");
    // Erased flash.
    assert!(current::parse_esp_head(&[0xff; current::ESP_HEAD_LEN]).is_err());
}

#[test]
fn the_board_s_build_is_read_from_picotool_info() {
    use wasmicon_cli::fw::current;
    // The shape of `picotool info` (2.x) for a wasmicon firmware.
    let text = "Program Information\n name:                rp2350/trace+jit\n \
                version:             0.3.1\n binary start:        0x10000000\n";
    let pair = current::parse_picotool_info(text).expect("parses");
    assert_eq!(
        current::build_id(pair).expect("a build ID"),
        "0.3.1/rp2350/trace+jit"
    );
    assert!(current::parse_picotool_info("Program Information\n none\n").is_err());
}

/// `(module (memory (export "memory") 1) (func (export "run")))`: one page
/// of linear memory.
const ONE_PAGE: &[u8] = &[
    0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, 0x01, 0x04, 0x01, 0x60, 0x00, 0x00, 0x03, 0x02,
    0x01, 0x00, 0x05, 0x03, 0x01, 0x00, 0x01, 0x07, 0x10, 0x02, 0x03, 0x72, 0x75, 0x6e, 0x00, 0x00,
    0x06, 0x6d, 0x65, 0x6d, 0x6f, 0x72, 0x79, 0x02, 0x00, 0x0a, 0x04, 0x01, 0x02, 0x00, 0x0b,
];

#[test]
fn check_judges_a_pinned_project_by_its_build_s_manifest() {
    let dir = tmp("pinned-check");
    let home = dir.join("home");
    // An installed 0.3.1 whose rp2350 build has a 4 KiB arena, too small
    // for one page of linear memory, unlike the built-in profile.
    let store = home.join("firmware/0.3.1");
    std::fs::create_dir_all(&store).expect("creates");
    let e = entry("0.3.1", &profile::RP2350, Variant::ALL[2]);
    std::fs::write(
        store.join("e.toml"),
        toml::to_string(&e).expect("serializes"),
    )
    .expect("writes");
    let mut m = manifest::write(&store, "0.3.1").expect("writes");
    m.builds[0].facts.arena = 4096;
    std::fs::write(
        store.join("manifest.toml"),
        toml::to_string(&m).expect("serializes"),
    )
    .expect("writes");

    let project = dir.join("app");
    std::fs::create_dir_all(&project).expect("creates");
    std::fs::write(project.join("app.wasm"), ONE_PAGE).expect("writes");
    let run = |toml: &str| {
        std::fs::write(project.join("wasmicon.toml"), toml).expect("writes");
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_wasmicon"))
            .args(["check", "app.wasm", "--board", "rp2350"])
            .current_dir(&project)
            .env("WASMICON_HOME", &home)
            .output()
            .expect("runs");
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned()
                + &String::from_utf8_lossy(&out.stderr),
        )
    };
    let (ok, out) = run("version = 1\n");
    assert!(ok, "the built-in profile fits it: {out}");
    let (ok, out) = run("version = 1\n[firmware]\nversion = \"0.3.1\"\n");
    assert!(!ok, "the pinned build's arena does not: {out}");
    assert!(out.contains("judged against 0.3.1/rp2350/notrace"), "{out}");
    let (ok, out) = run("version = 1\n[firmware]\nversion = \"0.4.0\"\n");
    assert!(ok, "{out}");
    assert!(
        out.contains("0.4.0/rp2350/notrace is not installed"),
        "{out}"
    );
}

#[test]
fn a_build_that_reads_an_older_config_format_is_refused() {
    let dir = tmp("formats");
    let e = entry("0.3.1", &profile::RP2350, Variant::ALL[0]);
    std::fs::write(dir.join("e.toml"), toml::to_string(&e).expect("ser")).expect("writes");
    let mut f = manifest::write(&dir, "0.3.1").expect("writes").builds[0]
        .facts
        .clone();
    assert!(fw::check_formats(&f, 6).is_ok());
    f.roles_format = 4;
    let e = fw::check_formats(&f, 6).expect_err("format 6 over a build that reads 4");
    assert!(format!("{e:#}").contains("reads up to 4"), "{e:#}");
    assert!(fw::check_formats(&f, 3).is_ok());
}

#[test]
fn install_without_a_version_takes_the_pin() {
    let source = fake_release(
        "pin-install",
        "0.3.1",
        &[
            (&profile::RP2350, Variant::ALL[1]),
            (&profile::RP2350, Variant::ALL[3]),
        ],
    );
    let home = source.parent().expect("parent").join("home");
    std::fs::create_dir_all(&home).expect("creates");
    std::fs::write(
        home.join("wasmicon.toml"),
        "version = 1\n[defaults]\nboard = \"rp2350\"\n[firmware]\nversion = \"0.3.1\"\n\
         [runtime]\njit = true\n",
    )
    .expect("writes");
    let (ok, out) = wasmicon(&home, &source, &["fw", "install"]);
    assert!(ok, "{out}");
    assert!(out.contains("installed 0.3.1/rp2350/notrace+jit"), "{out}");
    assert!(
        out.contains("wasmicon fw flash 0.3.1/rp2350/notrace+jit"),
        "{out}"
    );

    // Without a pin, `fw flash` needs the build named.
    std::fs::write(home.join("wasmicon.toml"), "version = 1\n").expect("writes");
    let (ok, out) = wasmicon(&home, &source, &["fw", "flash"]);
    assert!(!ok && out.contains("needs a build ID"), "{out}");
}

/// A source tree of one port, `ports/rp2350`, committed in a git repository
/// of its own and tagged with the CLI's version (the only one `fw build`
/// stores), and a `cargo` that stands in for the build: it logs its
/// arguments and the build name to `cargo.log` and leaves a file where the
/// port's ELF goes, which `$SALT` changes as another toolchain would. The
/// RP2350's firmware is not measured against its slot, so the file need not
/// be an ELF. Git runs without the user's configuration (`isolated_git`).
fn fake_source(name: &str) -> (PathBuf, PathBuf) {
    let v = env!("CARGO_PKG_VERSION");
    let dir = tmp(name);
    let src = dir.join("src");
    let port = src.join("ports/rp2350");
    std::fs::create_dir_all(port.join(".cargo")).expect("creates");
    std::fs::write(
        port.join("Cargo.toml"),
        format!("[package]\nversion = \"{v}\"\n"),
    )
    .expect("writes");
    std::fs::write(
        port.join(".cargo/config.toml"),
        "[build]\ntarget = \"thumbv8m.main-none-eabihf\"\n",
    )
    .expect("writes");
    std::fs::write(src.join(".gitignore"), "target/\n").expect("writes");
    git_in(&src, &["init", "--quiet"]);
    git_in(&src, &["add", "."]);
    git_in(&src, &["commit", "--quiet", "-m", "port"]);
    git_in(&src, &["tag", &format!("v{v}")]);
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).expect("creates");
    let cargo = bin.join("cargo");
    std::fs::write(
        &cargo,
        "#!/bin/sh\n\
         echo \"$* WASMICON_BUILD=$WASMICON_BUILD\" >> \"$LOG\"\n\
         out=target/thumbv8m.main-none-eabihf/release\n\
         mkdir -p $out\n\
         printf '%s %s%s' \"$WASMICON_BUILD\" \"$*\" \"$SALT\" > $out/wasmicon-rp2350\n",
    )
    .expect("writes");
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    (src, bin)
}

/// Sets `c` to run git without the user's or the system's configuration,
/// which may sign commits and tags or hide untracked files.
fn isolated_git(c: &mut std::process::Command) -> &mut std::process::Command {
    c.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
}

/// Runs git in `dir`, isolated, and asserts it succeeds.
fn git_in(dir: &Path, args: &[&str]) {
    let ok = isolated_git(
        std::process::Command::new("git")
            .args(args)
            .current_dir(dir),
    )
    .status()
    .expect("runs git")
    .success();
    assert!(ok, "git {args:?}");
}

#[test]
fn fw_build_stores_a_local_build_named_by_its_commit_and_backends() {
    let v = env!("CARGO_PKG_VERSION");
    let (src, bin) = fake_source("local-build");
    let home = src.parent().expect("parent").join("home");
    std::fs::create_dir_all(&home).expect("creates");
    let log = home.join("cargo.log");
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let run_with = |args: &[&str], env: &[(&str, &str)]| {
        let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_wasmicon"));
        c.args(args)
            .current_dir(&home)
            .env("WASMICON_HOME", &home)
            .env("WASMICON_FW_REPO", &src)
            .env("PATH", &path)
            .env("LOG", &log)
            .env("SALT", "");
        for (k, val) in env {
            c.env(k, val);
        }
        let out = isolated_git(&mut c).output().expect("runs");
        (
            out.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    };
    let run = |args: &[&str]| run_with(args, &[]);
    let s = src.to_str().expect("utf-8");
    let built = |out: &str| -> String {
        out.lines()
            .find_map(|l| l.strip_prefix("built "))
            .and_then(|l| l.split_whitespace().next())
            .unwrap_or_else(|| panic!("no build in: {out}"))
            .to_string()
    };

    // One driver: the default features off, its feature on, a local name.
    let (ok, out) = run(&[
        "fw",
        "build",
        "--board",
        "rp2350",
        "--source",
        s,
        "--backends",
        "st7789",
    ]);
    assert!(ok, "{out}");
    let st = built(&out);
    assert!(
        st.starts_with(&format!("{v}+local.")) && st.ends_with("/rp2350/notrace"),
        "{st}"
    );
    let logged = std::fs::read_to_string(&log).expect("cargo ran");
    assert!(
        logged
            .contains("build --release --locked --no-default-features --features backend-st7789 ")
            && logged.contains(&format!(
                "WASMICON_BUILD={}",
                st.split('/').next().expect("name")
            )),
        "{logged}"
    );
    // In the store with facts of what is built in; `fw list` calls it local.
    let version = st.split('/').next().expect("name");
    let text = std::fs::read_to_string(home.join("firmware").join(version).join("manifest.toml"))
        .expect("stored");
    let m = fw::manifest::Manifest::parse(&text).expect("reads");
    let b = m.find(&st).expect("listed");
    assert_eq!(b.facts.display_drivers, ["st7789"]);
    assert!(b.facts.touch_drivers.is_empty());
    let (ok, out) = run(&["fw", "list"]);
    assert!(ok && out.contains(&st) && out.contains(" local "), "{out}");

    // Every driver by name is the build without --backends; a second
    // variant joins the same manifest.
    let (ok, out) = run(&["fw", "build", "--board", "rp2350", "--source", s]);
    assert!(ok, "{out}");
    let every = built(&out);
    assert_ne!(every, st);
    let (ok, out) = run(&[
        "fw",
        "build",
        "--board",
        "rp2350",
        "--source",
        s,
        "--backends",
        "ili9341,st7789",
        "--variant",
        "trace",
    ]);
    assert!(ok, "{out}");
    let traced = built(&out);
    assert_eq!(traced, every.replace("/notrace", "/trace"));
    let version = every.split('/').next().expect("name");
    let text = std::fs::read_to_string(home.join("firmware").join(version).join("manifest.toml"))
        .expect("stored");
    assert_eq!(
        fw::manifest::Manifest::parse(&text)
            .expect("reads")
            .builds
            .len(),
        2
    );

    // A version other than the port's is refused before building.
    let (ok, out) = run(&["fw", "build", "0.9.9", "--board", "rp2350", "--source", s]);
    assert!(!ok && out.contains("not `0.9.9`"), "{out}");

    // Without --source, the tag of the version is fetched and built.
    let (ok, out) = run(&["fw", "build", v, "--board", "rp2350"]);
    assert!(ok, "{out}");
    assert_eq!(built(&out), every);
    assert!(home.join(format!("src/v{v}/.git")).exists());
    // Another version: its facts would be this CLI's, so refused, before
    // fetching anything.
    let (ok, out) = run(&["fw", "build", "0.0.9", "--board", "rp2350"]);
    assert!(
        !ok && out.contains("stores builds of its own version only"),
        "{out}"
    );
    assert!(!home.join("src/v0.0.9").exists());
    // The clone is used again only for the same repository.
    let (ok, out) = run_with(
        &["fw", "build", v, "--board", "rp2350"],
        &[("WASMICON_FW_REPO", "/elsewhere")],
    );
    assert!(!ok && out.contains("remove it to fetch again"), "{out}");

    // The same ID with other bytes (another toolchain) is not replaced
    // without --replace; nothing of the attempt is left behind.
    let again = ["fw", "build", "--board", "rp2350", "--source", s];
    let (ok, out) = run_with(&again, &[("SALT", "x")]);
    assert!(
        !ok && out.contains("stored already with other bytes"),
        "{out}"
    );
    let (ok, out) = run_with(&[&again[..], &["--replace"][..]].concat(), &[("SALT", "x")]);
    assert!(ok, "{out}");
    let left: Vec<_> = std::fs::read_dir(home.join("firmware").join(version))
        .expect("reads")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".part") || n == ".lock")
        .collect();
    assert!(left.is_empty(), "{left:?}");
    // The same bytes again: nothing to refuse.
    let (ok, out) = run_with(&again, &[("SALT", "x")]);
    assert!(ok, "{out}");

    // Uncommitted changes, untracked ones too, even when the user's git
    // hides untracked files: built as a build by hand, not stored.
    git_in(&src, &["config", "status.showUntrackedFiles", "no"]);
    std::fs::write(src.join("ports/rp2350/new.rs"), "// new\n").expect("writes");
    let (ok, out) = run(&["fw", "build", "--board", "rp2350", "--source", s]);
    assert!(ok, "{out}");
    assert!(
        out.contains(&format!(
            "built {v}+dev/rp2350/notrace from a tree with uncommitted changes"
        )),
        "{out}"
    );
    assert!(!home.join(format!("firmware/{v}+dev")).exists());
    std::fs::remove_file(src.join("ports/rp2350/new.rs")).expect("removes");
    // The root Cargo.toml, which the ports inherit from, counts too.
    std::fs::write(src.join("Cargo.toml"), "[workspace]\n").expect("writes");
    let (ok, out) = run(&["fw", "build", "--board", "rp2350", "--source", s]);
    assert!(ok && out.contains("uncommitted changes"), "{out}");
    std::fs::remove_file(src.join("Cargo.toml")).expect("removes");

    // A source of another version than the CLI's is not stored.
    std::fs::write(
        src.join("ports/rp2350/Cargo.toml"),
        "[package]\nversion = \"0.0.9\"\n",
    )
    .expect("writes");
    git_in(&src, &["commit", "--quiet", "-am", "another version"]);
    let (ok, out) = run(&["fw", "build", "--board", "rp2350", "--source", s]);
    assert!(!ok && out.contains("but this wasmicon is"), "{out}");
}

/// A download through curl (a `file://` source takes the same path as
/// HTTPS) draws no progress line into a pipe, with or without color: the
/// progress is for a terminal only (src/ui.rs), so a log gets no carriage
/// returns and no escapes.
#[test]
fn a_download_into_a_pipe_draws_no_progress() {
    let source = fake_release(
        "pipe-progress",
        "0.3.1",
        &Variant::ALL.map(|v| (&profile::RP2350, v)),
    );
    let home = source.parent().expect("parent").join("home");
    std::fs::create_dir_all(&home).expect("creates");
    // The URL is `<base>/v<version>/<file>`, as on GitHub Releases.
    let base = source.parent().expect("parent").join("releases");
    std::fs::create_dir_all(&base).expect("creates");
    let _ = std::os::unix::fs::symlink(&source, base.join("v0.3.1"));
    let url = format!("file://{}", base.display());
    for color in ["auto", "always"] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_wasmicon"))
            .args([
                "fw", "install", "0.3.1", "--board", "rp2350", "--color", color,
            ])
            .current_dir(&home)
            .env("WASMICON_HOME", &home)
            .env("WASMICON_FW_SOURCE", &url)
            .output()
            .expect("runs");
        assert!(out.status.success(), "{out:?}");
        assert!(!out.stderr.contains(&b'\r'), "{color}: {out:?}");
        if color == "auto" {
            assert!(!out.stderr.contains(&0x1b), "{out:?}");
        }
        let _ = std::fs::remove_dir_all(home.join("firmware"));
    }

    // A failed download says what curl said, on the error line.
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_wasmicon"))
        .args(["fw", "install", "0.9.9", "--board", "rp2350"])
        .current_dir(&home)
        .env("WASMICON_HOME", &home)
        .env("WASMICON_FW_SOURCE", &url)
        .output()
        .expect("runs");
    let e = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{e}");
    assert!(
        e.contains("cannot download") && e.contains("curl: ("),
        "{e}"
    );
}
