//! `wasmicon slots`: how much of each board's app slot (flash) and arena
//! (RAM) an app takes, drawn as bars.
//!
//! `check --board` gives the verdict; this shows the room around it, for the
//! boards side by side, so that "fits, but only just" is visible before the
//! app grows past it. Nothing here touches a board: the capacities are the
//! board profiles' (`ports/common/src/profile.rs`), and the arena is measured
//! by running `check`'s own decode / validate / `Exec` / instantiate sequence
//! in a buffer of the board's size (`check::arena_use`).

use std::path::PathBuf;

use anstyle::{AnsiColor, Style};
use anyhow::{Context, Result};
use wasmicon_port::profile::{self, Profile, SlotRead};
use wasmicon_port::slot;

use crate::check::{self, ArenaUse};
use crate::ui;

pub struct Options {
    pub path: PathBuf,
    /// The boards to show; every board with an app slot when empty.
    pub boards: Vec<&'static Profile>,
    /// Whether the firmware compiles the app with the JIT tier (`[runtime]
    /// jit`), whose code shares the arena.
    pub jit: bool,
    /// `wasmicon.toml`, for its `[firmware]` pin: the pinned build's arena
    /// and limits are measured, as `check` judges with them.
    pub manifest: Option<crate::manifest::Manifest>,
}

/// Width of a bar in characters.
const BAR: usize = 24;

/// Use above which a bar turns yellow, and red at `FULL`. Only a hint for the
/// eye: `check` decides what fits.
const TIGHT: f64 = 0.75;
const FULL: f64 = 0.9;

/// The color of each kind of bar while it has room, so that flash and RAM
/// read apart at a glance. Neither is green, cyan, yellow or red, which the
/// rest of the output gives a meaning (`ui`).
const SLOT: Style = AnsiColor::Blue.on_default();
const ARENA: Style = AnsiColor::Magenta.on_default();

/// `true` when the app fits every board shown.
///
/// # Errors
/// When the file cannot be read, or a `[firmware]` pin cannot be judged.
pub fn run(opts: &Options) -> Result<bool> {
    let wasm = std::fs::read(&opts.path)
        .with_context(|| format!("cannot read `{}`", opts.path.display()))?;
    let boards: Vec<&Profile> = if opts.boards.is_empty() {
        profile::PROFILES
            .iter()
            .copied()
            .filter(|p| p.slot.is_some())
            .collect()
    } else {
        opts.boards.clone()
    };

    let name = opts.path.file_name().unwrap_or(opts.path.as_os_str());
    ui::outln!(
        "{}  {}",
        ui::em(name.to_string_lossy()),
        ui::dim(format_args!(
            "wasm {} B, slot image {} B{}",
            check::thousands(wasm.len()),
            check::thousands(slot::image_len(wasm.len())),
            if opts.jit { ", JIT tier" } else { "" }
        ))
    );

    ui::record("file", &opts.path);
    ui::record("wasm_len", &wasm.len());
    ui::record("image_len", &slot::image_len(wasm.len()));
    ui::record("jit", &opts.jit);

    let mut fits = true;
    let mut shown = Vec::new();
    for board in boards {
        // The same profile `check` judges with (docs/firmware-manager.md §7).
        let (p, _, note) = crate::fw::judged_profile_from(
            opts.manifest.as_ref(),
            board,
            crate::fw::store::manifest,
        )?;
        ui::outln!();
        ui::outln!("{}", ui::step(board.name));
        if let Some(n) = &note {
            ui::outln!("{}", ui::dim(n));
        }
        let mut b = BoardJson {
            board: board.name,
            note,
            slot: None,
            arena: None,
            arena_error: None,
        };
        fits &= slot_line(&wasm, p, &mut b);
        fits &= arena_lines(&wasm, p, opts.jit, &mut b);
        shown.push(b);
        ui::record("boards", &shown);
    }
    ui::outln!();
    ui::outln!(
        "{}",
        ui::dim(format_args!(
            "  the verdict is `wasmicon check {} --board <board>`",
            opts.path.display()
        ))
    );
    Ok(fits)
}

/// A board in the `--json` document. `slot` is `None` on a board with no app
/// slot (the host); `arena` is `None` when the app does not start, and
/// `arena_error` says why.
#[derive(serde::Serialize)]
struct BoardJson {
    board: &'static str,
    /// Which profile was measured, with a `[firmware]` pin.
    note: Option<String>,
    slot: Option<SlotJson>,
    arena: Option<ArenaJson>,
    arena_error: Option<String>,
}

#[derive(serde::Serialize)]
struct SlotJson {
    used: usize,
    capacity: usize,
    fits: bool,
}

#[derive(serde::Serialize)]
struct ArenaJson {
    used: usize,
    capacity: usize,
    app_copy: usize,
    runtime: usize,
    /// The JIT code, part of `runtime`.
    jit_code: Option<usize>,
    memory: usize,
    grow_pages: u32,
}

/// The app slot line. `false` when the image does not fit.
fn slot_line(wasm: &[u8], p: &Profile, b: &mut BoardJson) -> bool {
    let Some(sl) = p.slot else {
        ui::outln!(
            "  {:<9} {}",
            "app slot",
            ui::dim("none (the host reads the file)")
        );
        return true;
    };
    let image = slot::image_len(wasm.len());
    let cap = sl.len as usize;
    b.slot = Some(SlotJson {
        used: image,
        capacity: cap,
        fits: image <= cap,
    });
    ui::outln!(
        "  {}  {}  {}",
        ui::styled(SLOT, "app slot"),
        bar(image, cap, SLOT),
        amount(image, cap)
    );
    if image > cap {
        ui::outln!(
            "  {:<9} {}",
            "",
            ui::bad(format_args!(
                "<- does not fit: {} B over",
                check::thousands(image - cap)
            ))
        );
        return false;
    }
    true
}

/// The arena line and its breakdown. `false` when the app does not start.
fn arena_lines(wasm: &[u8], p: &Profile, jit: bool, b: &mut BoardJson) -> bool {
    match check::arena_use(wasm, p, jit) {
        Ok(u) => {
            b.arena = Some(ArenaJson {
                used: u.used(),
                capacity: u.capacity,
                app_copy: u.app_copy,
                runtime: u.runtime,
                jit_code: u.compiled,
                memory: u.memory,
                grow_pages: u.grow_pages,
            });
            ui::outln!(
                "  {}     {}  {}",
                ui::styled(ARENA, "arena"),
                bar(u.used(), u.capacity, ARENA),
                amount(u.used(), u.capacity)
            );
            ui::outln!("  {:<9} {}", "", ui::dim(breakdown(&u, p)));
            true
        }
        Err((stage, why)) => {
            b.arena_error = Some(format!("{}: {why}", stage.label()));
            ui::outln!(
                "  {:<9} {}",
                "arena",
                ui::bad(format_args!("<- does not start: {} ({why})", stage.label()))
            );
            false
        }
    }
}

/// What the arena holds, so a full bar says where to cut.
fn breakdown(u: &ArenaUse, p: &Profile) -> String {
    let pages = u.memory / wasmicon_core::instance::PAGE_SIZE;
    let mut parts = Vec::new();
    match p.slot.map(|sl| sl.read) {
        Some(SlotRead::Copy) => parts.push(format!("app copy {}", size(u.app_copy))),
        Some(SlotRead::Xip) => parts.push("app read from flash".to_string()),
        None => {}
    }
    parts.push(format!("runtime {}", size(u.runtime)));
    if let Some(code) = u.compiled {
        parts.push(format!("of which JIT code {}", size(code)));
    }
    parts.push(format!(
        "memory {pages} page{} ({})",
        if pages == 1 { "" } else { "s" },
        size(u.memory)
    ));
    let page = wasmicon_core::instance::PAGE_SIZE;
    parts.push(format!(
        "memory.grow can add {} page{} ({})",
        u.grow_pages,
        if u.grow_pages == 1 { "" } else { "s" },
        size(u.grow_pages as usize * page)
    ));
    parts.join(", ")
}

/// `used of cap  pct`, right-aligned so the percentages line up.
fn amount(used: usize, cap: usize) -> String {
    format!(
        "{:>10} of {:<8} {:>6}",
        size(used),
        size(cap),
        format!("{:.1}%", ratio(used, cap) * 100.0)
    )
}

fn ratio(used: usize, cap: usize) -> f64 {
    if cap == 0 {
        return 1.0;
    }
    #[allow(clippy::cast_precision_loss, reason = "sizes are far below 2^52")]
    let r = used as f64 / cap as f64;
    r
}

/// A bar of `BAR` whole cells: full blocks for the part in use, in `color`
/// until it is nearly full (yellow, then red), and shaded ones for the rest,
/// dimmed. The two read apart without color too. Never padded (see
/// `ui::Painted`).
fn bar(used: usize, cap: usize, color: Style) -> String {
    let r = ratio(used, cap);
    let text = bar_text(r);
    let split = text.find('░').unwrap_or(text.len());
    let (filled, empty) = text.split_at(split);
    let filled = if r >= FULL {
        ui::bad(filled)
    } else if r >= TIGHT {
        ui::warn(filled)
    } else {
        ui::styled(color, filled)
    };
    format!("{filled}{}", ui::dim(empty))
}

/// Whole cells only: a partly filled block (`▏` ... `▉`) leaves the rest of
/// its cell empty, which terminal fonts draw as a hole in the bar. The
/// percentage beside the bar gives what a cell cannot.
fn bar_text(r: f64) -> String {
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "r is clamped to 0..=1, so the product is 0..=BAR"
    )]
    let cells = (r.clamp(0.0, 1.0) * BAR as f64).round() as usize;
    // Anything in use shows at least one cell: an empty bar would read as
    // "nothing there".
    let cells = if cells == 0 && r > 0.0 { 1 } else { cells };
    "█".repeat(cells) + &"░".repeat(BAR - cells)
}

/// A size as people say it: bytes below 10 KiB, else KiB or MiB.
fn size(n: usize) -> String {
    const KIB: usize = 1024;
    const MIB: usize = 1024 * 1024;
    #[allow(clippy::cast_precision_loss, reason = "sizes are far below 2^52")]
    let unit = |d: usize, u: &str| {
        let v = n as f64 / d as f64;
        // `74.0 KiB` reads as a measurement more exact than it is.
        let text = format!("{v:.1}");
        format!("{} {u}", text.strip_suffix(".0").unwrap_or(&text))
    };
    if n >= MIB {
        unit(MIB, "MiB")
    } else if n >= 10 * KIB {
        unit(KIB, "KiB")
    } else {
        format!("{} B", check::thousands(n))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_have_a_fixed_width_and_show_any_use() {
        for r in [0.0, 0.0001, 0.3, 0.5, 0.999, 1.0, 1.7] {
            assert_eq!(bar_text(r).chars().count(), BAR, "{r}");
        }
        assert_eq!(bar_text(0.0), "░".repeat(BAR));
        assert!(bar_text(0.0001).starts_with("█░"));
        assert_eq!(bar_text(0.5), "█".repeat(BAR / 2) + &"░".repeat(BAR / 2));
        assert_eq!(bar_text(1.7), "█".repeat(BAR));
    }

    #[test]
    fn sizes_read_like_people_say_them() {
        assert_eq!(size(1413), "1,413 B");
        assert_eq!(size(64 * 1024), "64 KiB");
        assert_eq!(size(130 * 1024 + 512), "130.5 KiB");
        assert_eq!(size(1 << 20), "1 MiB");
        assert_eq!(size(8 << 20), "8 MiB");
    }

    #[test]
    fn a_copying_board_counts_the_app_in_its_arena() {
        // The hand-built module of `tests/run.rs`: one page of memory.
        let wasm: &[u8] = &[
            0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, // header
            0x01, 0x04, 0x01, 0x60, 0x00, 0x00, // type: () -> ()
            0x03, 0x02, 0x01, 0x00, // one function
            0x05, 0x03, 0x01, 0x00, 0x01, // memory 1
            0x07, 0x10, 0x02, 0x03, b'r', b'u', b'n', 0x00, 0x00, // export "run"
            0x06, b'm', b'e', b'm', b'o', b'r', b'y', 0x02, 0x00, // export "memory"
            0x0a, 0x04, 0x01, 0x02, 0x00, 0x0b, // code: empty
        ];
        let copy = check::arena_use(wasm, &profile::ESP32S3, false)
            .map_err(|(_, e)| e)
            .unwrap();
        assert_eq!(copy.app_copy, wasm.len());
        assert_eq!(copy.memory, wasmicon_core::instance::PAGE_SIZE);
        assert!(copy.runtime > 0 && copy.used() < copy.capacity);
        let xip = check::arena_use(wasm, &profile::RP2350, false)
            .map_err(|(_, e)| e)
            .unwrap();
        assert_eq!(xip.app_copy, 0);
        assert!(breakdown(&xip, &profile::RP2350).starts_with("app read from flash"));
    }
}
