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
