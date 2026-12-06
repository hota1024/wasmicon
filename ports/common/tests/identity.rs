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
    let mut buf = [0u8; identity::LINE_LEN];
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
         if=gpio,i2c,spi,time,console,board,assets,uart,display slot=v1/65536 \
         roles=v7/4096 assets=v1/3076096"
    );
}

#[test]
fn unimplemented_interfaces_and_trace_off_are_visible() {
    // rp2040 has no I2C / SPI yet. A firmware built without trace prints
    // nothing to monitor, so the identity line has to say so.
    let l = line(&profile::RP2040, false);
    assert!(l.contains(" trace=off pages="), "{l}");
    assert!(l.contains(" if=gpio,time,console,board,assets "), "{l}");
    assert!(l.contains(" pages=2 "), "{l}");
}

#[test]
fn the_longest_line_fits_the_ports_buffer() {
    // The port builds the line in `LINE_LEN` bytes; an overflow is silently
    // truncated. The longest line: the longest profile with ` jit`, a build
    // name of `MAX_BUILD` bytes and a long `git describe`, with room to
    // spare for a longer one.
    let fw = "0".repeat(identity::MAX_BUILD);
    let git = "v10.20.30-1234-gba2ce81-dirty";
    for p in profile::PROFILES {
        let mut buf = [0u8; identity::LINE_LEN];
        let mut out = Buf::new(&mut buf);
        identity::describe(
            &Identity {
                profile: p,
                fw: &fw,
                git,
                trace: false,
                jit: true,
            },
            &mut out,
        );
        let len = out.as_bytes().len();
        assert!(len + 32 <= identity::LINE_LEN, "{}: {len} bytes", p.name);
        assert!(out.as_bytes().starts_with(identity::PREFIX.as_bytes()));
    }
}

#[test]
fn a_build_id_names_its_profile() {
    assert!(identity::is_id_of(
        "esp32s3-psram/trace+jit",
        "esp32s3-psram"
    ));
    assert!(identity::is_id_of("rp2350/notrace", "rp2350"));
    assert!(!identity::is_id_of("esp32s3-psram/trace", "esp32s3"));
    assert!(!identity::is_id_of("esp32s3/trace", "esp32s3-psram"));
    assert!(!identity::is_id_of("rp2350", "rp2350"));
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
        l.contains(" if=gpio,i2c,spi,time,console,board,assets,uart,display"),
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
