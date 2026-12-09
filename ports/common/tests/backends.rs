//! Locks in what a build without a display backend does with a config slot
//! that names it (docs/firmware-manager.md §8): the entry and the roles stay,
//! the boot line says the backend is not in this firmware, and the profile
//! stops offering the interface.

use wasmicon_port::backends;
use wasmicon_port::fmt::Buf;
use wasmicon_port::profile;
use wasmicon_port::roles::{self, DisplayConfig, Limits, TouchConfig};

/// The boot line of a table with one role, an ILI9341 entry and an XPT2046
/// touch entry over it, read back through the slot format.
fn boot_line() -> String {
    let limits = Limits::of(&profile::ESP32S3);
    let mut w = roles::Wiring::EMPTY;
    w.roles = roles::from_table(&[("led", 2)], &limits)
        .unwrap_or_else(|e| panic!("bad table: {}", e.reason()));
    w.display = Some(DisplayConfig::Ili9341 {
        spi: 0,
        cs: 10,
        dc: 14,
        rst: 15,
        rotation: 90,
        scale: 1,
    });
    w.touch = Some(TouchConfig::Xpt2046 {
        cs: 16,
        irq: Some(17),
        x_min: 220,
        x_max: 3830,
        y_min: 3900,
        y_max: 340,
    });
    let mut body = [0u8; roles::MAX_BODY];
    let n = roles::encode_body(&w, &mut body);
    let back = roles::parse_body(&body[..n], w.version(), &limits)
        .unwrap_or_else(|e| panic!("cannot parse: {}", e.reason()));
    assert_eq!(
        back.roles.len(),
        1,
        "the roles survive whatever the build carries"
    );
    assert_eq!(back.display, w.display);
    assert_eq!(back.touch, w.touch);
    let mut line = [0u8; roles::DESCRIBE_LEN];
    let mut out = Buf::new(&mut line);
    roles::describe(&Ok(back), &mut out);
    String::from_utf8(out.as_bytes().to_vec()).unwrap()
}

#[test]
fn the_boot_line_names_a_backend_the_build_leaves_out() {
    let line = boot_line();
    assert!(
        line.starts_with("wasmicon: roles led=2 display=ili9341 "),
        "{line}"
    );
    let display_note = line.contains(&format!("rotation=90{}", roles::NOT_BUILT));
    assert_eq!(display_note, !backends::has_display("ili9341"), "{line}");
    assert_eq!(
        line.ends_with(roles::NOT_BUILT),
        !backends::has_touch("xpt2046"),
        "{line}"
    );
}

#[test]
fn the_lists_follow_the_features() {
    assert_eq!(
        backends::has_display("ili9341"),
        cfg!(feature = "backend-ili9341")
    );
    assert_eq!(
        backends::has_display("st7789"),
        cfg!(feature = "backend-st7789")
    );
    assert_eq!(
        backends::has_display("tab5"),
        cfg!(feature = "backend-tab5")
    );
    // The XPT2046 shares the ILI9341's bus object, so it comes with it.
    assert_eq!(
        backends::has_touch("xpt2046"),
        cfg!(feature = "backend-ili9341")
    );
    assert_eq!(backends::has_touch("tab5"), cfg!(feature = "backend-tab5"));
    for d in backends::DISPLAY {
        assert!(
            DisplayConfig::DRIVERS.contains(d),
            "unknown display driver `{d}`"
        );
    }
    for t in backends::TOUCH {
        assert!(
            TouchConfig::DRIVERS.contains(t),
            "unknown touch driver `{t}`"
        );
    }
}

#[test]
fn a_profile_offers_the_display_only_with_a_driver_built_in() {
    let s3 = profile::ESP32S3.interfaces;
    assert_eq!(
        s3.display_built(),
        cfg!(any(feature = "backend-ili9341", feature = "backend-st7789"))
    );
    assert_eq!(s3.touch_built(), cfg!(feature = "backend-ili9341"));
    let p4 = profile::ESP32P4.interfaces;
    assert_eq!(
        p4.display_built(),
        cfg!(any(
            feature = "backend-ili9341",
            feature = "backend-st7789",
            feature = "backend-tab5"
        ))
    );
    assert_eq!(p4.touch_built(), cfg!(feature = "backend-tab5"));
    // The RP2040 has no display, whatever the build carries.
    assert!(!profile::RP2040.interfaces.display_built());
}

#[test]
fn every_touch_driver_comes_with_the_display_backend_the_table_names() {
    // What this build carries agrees with the table `fw build` reads.
    for (touch, display) in backends::TOUCH_WITH {
        assert_eq!(
            backends::has_touch(touch),
            backends::has_display(display),
            "{touch} and {display}"
        );
    }
    for t in backends::TOUCH {
        assert!(
            backends::TOUCH_WITH.iter().any(|(n, _)| n == t),
            "{t} is not in TOUCH_WITH"
        );
    }
}
