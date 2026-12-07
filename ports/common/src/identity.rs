//! Firmware identity (docs/app-workflow.md §3.8).
//!
//! At boot the firmware reports itself in one line right after the banner.
//! Compatibility cannot be expressed by a single version
//! (docs/app-workflow.md §3.8), so each axis is listed separately. `fw` and
//! `git` only say which build this is; they play no part in the compatibility
//! check.
//!
//! The line is not a trace line (`>` / `<`), so `trace diff` does not compare
//! it. Instead `trace diff` warns when this line differs between two logs.

use crate::fmt::Buf;
use crate::profile::Profile;

/// Start of the line. `trace diff` uses it to find the identity line.
pub const PREFIX: &str = "wasmicon id ";

/// Size of the buffer the ports build the line in. A test holds the longest
/// line, with a build name of `MAX_BUILD` bytes and a long `git describe`,
/// under it.
pub const LINE_LEN: usize = 336;

/// Longest build name (`fw=`): what the ESP app descriptor holds, which the
/// build script enforces (`ports/common/build/git.rs`).
pub const MAX_BUILD: usize = 31;

/// Whether the build ID `id` (`<profile>/<variant>`, the build script's
/// `WASMICON_ID`) names `profile`. Each port asserts it at compile time, so
/// the ID that `wasmicon fw current` reads from flash names the profile the
/// firmware runs (docs/firmware-manager.md §4).
#[must_use]
pub const fn is_id_of(id: &str, profile: &str) -> bool {
    let (id, p) = (id.as_bytes(), profile.as_bytes());
    if id.len() <= p.len() || id[p.len()] != b'/' {
        return false;
    }
    let mut i = 0;
    while i < p.len() {
        if id[i] != p[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// What the firmware reports. Built by the port's `main.rs`.
pub struct Identity<'a> {
    /// Board profile (name, memory limits, implemented interfaces, slots).
    pub profile: &'static Profile,
    /// Build name (`WASMICON_BUILD` from the build script: the release
    /// version, a local build's name, or `<CARGO_PKG_VERSION>+dev` for a
    /// build by hand).
    pub fw: &'a str,
    /// `git describe --always --dirty` at build time (filled in by `build.rs`).
    pub git: &'a str,
    /// Whether the firmware was built with the `trace` feature. A firmware
    /// without it prints nothing to `monitor`, so saying `trace=off` saves
    /// suspecting the wiring.
    pub trace: bool,
    /// Whether the firmware was built with the `jit` feature. Without it an
    /// app that asks for the JIT is interpreted (`tier::NOT_BUILT_IN`).
    pub jit: bool,
}

/// Builds the line (without a newline) in `LINE_LEN` bytes.
///
/// ```text
/// wasmicon id rp2350 fw=0.1.0 git=ba2ce81-dirty abi=wasmicon:hal@0.1.0 device=wasmicon:device@0.1.0 trace=on pages=4 if=gpio,i2c,spi,time,console,board,assets,uart,display slot=v1/65536 roles=v7/4096 assets=v1/3076096
/// ```
pub fn describe(id: &Identity<'_>, out: &mut Buf<'_>) {
    let p = id.profile;
    out.str(PREFIX);
    out.str(p.name);
    out.str(" fw=");
    out.str(id.fw);
    out.str(" git=");
    out.str(id.git);
    out.str(" abi=");
    out.str(wasmicon_core::generated::PACKAGE);
    // The device layer moves independently of the HAL (docs/decisions.md D-05),
    // so a port that implements a device interface names its version too.
    if p.interfaces.display_built() || p.interfaces.touch_built() {
        out.str(" device=");
        out.str(wasmicon_core::generated::DEVICE_PACKAGE);
    }
    out.str(if id.trace { " trace=on" } else { " trace=off" });
    // Only when built in: the longest line (esp32s3-psram) keeps 16 bytes
    // under the bound of tests/identity.rs, and an explicit `jit=off` costs
    // 8 on every line.
    if id.jit {
        out.str(" jit");
    }
    out.str(" pages=");
    out.u32(p.config.max_memory_pages);
    out.str(" if=");
    let i = p.interfaces;
    let mut first = true;
    for (on, name) in [
        (i.gpio, "gpio"),
        (i.i2c, "i2c"),
        (i.spi, "spi"),
        (i.time, "time"),
        (i.console, "console"),
        (i.board, "board"),
        (i.assets, "assets"),
        (i.uart, "uart"),
        (i.display_built(), "display"),
        (i.touch_built(), "touch"),
    ] {
        if on {
            if !first {
                out.byte(b',');
            }
            out.str(name);
            first = false;
        }
    }
    if let Some(s) = p.slot {
        out.str(" slot=v");
        out.u32(u32::from(crate::slot::FORMAT_VERSION));
        out.byte(b'/');
        out.u32(s.len);
    }
    if let Some(r) = p.role_slot {
        out.str(" roles=v");
        out.u32(u32::from(crate::roles::FORMAT_VERSION));
        out.byte(b'/');
        out.u32(r.len);
    }
    if let Some(a) = p.assets {
        out.str(" assets=v");
        out.u32(u32::from(crate::assets::FORMAT_VERSION));
        out.byte(b'/');
        out.u32(a.len);
    }
}
