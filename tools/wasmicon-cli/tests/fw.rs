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
            "--no-default-features",
            "--features",
            "jit,lcd2"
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
    assert_eq!(args, ["build", "--release", "--no-default-features"]);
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
