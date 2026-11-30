//! Locks in the one-line identity the firmware reports (docs/app-workflow.md §3.8).
//!
//! `trace diff` finds this line by `identity::PREFIX` to compare two logs, so a
//! change of shape would silently disable that check.

use wasmicon_port::fmt::Buf;
use wasmicon_port::identity::{self, Identity};
use wasmicon_port::profile;

fn line(p: &'static profile::Profile, trace: bool) -> String {
    line_jit(p, trace, false)
}

fn line_jit(p: &'static profile::Profile, trace: bool, jit: bool) -> String {
    let mut buf = [0u8; 256];
    let mut out = Buf::new(&mut buf);
    identity::describe(
        &Identity {
            profile: p,
            fw: "0.1.0",
            git: "ba2ce81-dirty",
            trace,
            jit,
        },
        &mut out,
    );
    String::from_utf8(out.as_bytes().to_vec()).expect("ASCII")
}

#[test]
fn every_axis_is_named() {
    assert_eq!(
        line(&profile::RP2350, true),
        "wasmicon id rp2350 fw=0.1.0 git=ba2ce81-dirty abi=wasmicon:hal@0.1.0 \
         device=wasmicon:device@0.1.0 trace=on pages=4 \
         if=gpio,i2c,spi,time,log,board,assets,display slot=v1/65536 \
         roles=v6/4096 assets=v1/3076096"
    );
}

#[test]
fn unimplemented_interfaces_and_trace_off_are_visible() {
    // rp2040 has no I2C / SPI yet. A firmware built without trace prints
    // nothing to monitor, so the identity line has to say so.
    let l = line(&profile::RP2040, false);
    assert!(l.contains(" trace=off pages="), "{l}");
    assert!(l.contains(" if=gpio,time,log,board,assets "), "{l}");
    assert!(l.contains(" pages=2 "), "{l}");
}

#[test]
fn the_longest_line_fits_the_ports_buffer() {
    // The port builds the line in a 256-byte buffer; an overflow is silently
    // truncated. 24 bytes are kept free for a long `git describe`
    // (`v0.1.0-123-gba2ce81-dirty` is 26 bytes against the 13 used here, so
    // 13 more) with room to spare.
    for p in profile::PROFILES {
        let l = line_jit(p, false, true);
        assert!(l.len() < 232, "{}: {} bytes", p.name, l.len());
        assert!(l.starts_with(identity::PREFIX));
    }
}

#[test]
fn a_port_with_a_display_names_the_device_package() {
    // The host has the mock, the SPI boards the ILI9341 backend; rp2040 has
    // no SPI and so no display.
    let l = line(&profile::HOST, true);
    assert!(
        l.contains(" abi=wasmicon:hal@0.1.0 device=wasmicon:device@0.1.0 "),
        "{l}"
    );
    assert!(
        l.contains(" if=gpio,i2c,spi,time,log,board,assets,display"),
        "{l}"
    );
    assert!(line(&profile::RP2350, true).contains(" device=wasmicon:device@0.1.0 "));
    assert!(!line(&profile::RP2040, true).contains("device="));
}

#[test]
fn a_firmware_with_the_jit_says_so() {
    // Without it, an app that asks for the JIT runs interpreted
    // (docs/decisions.md A-14), so the line tells the two firmwares apart.
    assert!(line_jit(&profile::ESP32S3, true, true).contains(" trace=on jit pages="));
    assert!(!line(&profile::ESP32S3, true).contains(" jit"));
}
