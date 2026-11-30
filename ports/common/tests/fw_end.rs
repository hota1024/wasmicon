//! Ties the build-time checks that keep a firmware out of the app slot to
//! the slot the profiles define (docs/firmware-manager.md §10).
//!
//! The Pico ports assert in their `memory.x`; the ESP ports measure the image
//! in `tools/flash-esp.sh`, their cargo runner. Both carry the slot address
//! as a literal, since a linker script and a shell script cannot read
//! `profile.rs`; this test fails when the two drift apart.

use std::path::{Path, PathBuf};

use wasmicon_port::profile::{self, Flasher};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(rel: &str) -> String {
    let path = repo().join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {rel}: {e}"))
}

/// Start of XIP on the RP2040 / RP2350, where flash offset 0 is mapped.
const XIP_BASE: u32 = 0x1000_0000;

#[test]
fn every_flashed_board_checks_its_firmware_against_its_slot() {
    let script = read("tools/flash-esp.sh");
    for p in profile::PROFILES {
        let Some(slot) = p.slot else {
            continue;
        };
        match slot.flasher {
            Flasher::Picotool => {
                let memory = read(&format!("ports/{}/memory.x", p.name));
                let want = format!("WASMICON_APP_SLOT = {:#x};", XIP_BASE + slot.offset);
                assert!(
                    memory.contains(&want),
                    "{}: memory.x lacks `{want}`",
                    p.name
                );
                assert!(memory.contains("ASSERT(__flash_binary_end <= WASMICON_APP_SLOT"));
            }
            Flasher::Espflash { chip } => {
                let want = format!("slot_at=$(({:#x}))", slot.offset);
                assert!(
                    script.contains(&want),
                    "{}: flash-esp.sh lacks `{want}`",
                    p.name
                );
                // The port the profile's firmware is built from runs the
                // script for its chip.
                let port = p.name.split('-').next().unwrap_or(p.name);
                let config = read(&format!("ports/{port}/.cargo/config.toml"));
                let runner = format!("runner = [\"../../tools/flash-esp.sh\", \"{chip}\"]");
                assert!(config.contains(&runner), "{port}: no `{runner}`");
            }
        }
    }
}

/// The `version = "..."` line of a manifest's `[package]`, or of the root
/// `[workspace.package]`.
fn package_version(toml: &str) -> Option<String> {
    toml.lines()
        .find_map(|l| l.strip_prefix("version = \""))
        .map(|v| v.trim_end_matches('"').to_string())
}

#[test]
fn every_port_has_the_workspace_version() {
    // One version for every port (docs/TODO.md §8-3): the release job builds
    // all of them under one tag and compares each to it.
    let want = package_version(&read("Cargo.toml")).expect("workspace version");
    for port in ["rp2040", "rp2350", "esp32s3", "esp32c5", "esp32p4"] {
        let got = package_version(&read(&format!("ports/{port}/Cargo.toml")));
        assert_eq!(got.as_deref(), Some(want.as_str()), "ports/{port}");
    }
}
