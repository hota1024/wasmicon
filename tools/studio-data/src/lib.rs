//! Builds the JSON files Wasmicon Studio reads from the Rust sources of truth.
//!
//! - `boards.json` comes from `wasmicon_port::profile::PROFILES`: GPIO count,
//!   reserved pins, default bus pins and the pins each bus signal may be moved
//!   to. Studio never keeps its own copy of these, so a profile change cannot
//!   drift from what `check` and `deploy` accept.
//! - `scaffold-as.json` is what `wasmicon new --lang as` writes, captured by
//!   running `new::create` in a temporary directory outside the repository (so
//!   the bindings are referenced as `@wasmicon/hal`, as Studio resolves them).
//!   The app name is a placeholder that Studio substitutes.
//! - Each circuit board's header layout (`layouts/<wiring>.toml`, module
//!   `layouts`) goes into `boards.json` with the board, checked against it.

use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub mod layouts;

use wasmicon_cli::new;
use wasmicon_port::profile::{self, Flasher, Profile};
use wasmicon_port::roles::{PinMux, Signal, UartSignal};

/// Placeholder app name written into the scaffold. Studio replaces it.
pub const NAME_TOKEN: &str = "wasmicon-studio-app";

/// One file to write, relative to the repository root.
pub struct Output {
    pub path: PathBuf,
    pub contents: String,
}

/// Returns every output, rooted at `root`.
///
/// # Errors
/// When the scaffold cannot be written to or read from the temporary directory.
pub fn outputs(root: &Path) -> Result<Vec<Output>> {
    let dir = root.join("studio/src/generated");
    Ok(vec![
        Output {
            path: dir.join("boards.json"),
            contents: pretty(&boards()?),
        },
        Output {
            path: dir.join("scaffold-as.json"),
            contents: pretty(&scaffold_as()?),
        },
    ])
}

fn pretty(v: &Value) -> String {
    let mut s = serde_json::to_string_pretty(v).expect("a JSON value always serializes");
    s.push('\n');
    s
}

/// Board data, without the host mock (it has no pins and no flash).
fn boards() -> Result<Value> {
    let list = profile::PROFILES
        .iter()
        .filter(|p| p.slot.is_some())
        .map(|p| board(p))
        .collect::<Result<Vec<Value>>>()?;
    Ok(json!({ "boards": list }))
}

fn board(p: &Profile) -> Result<Value> {
    let (flasher, chip) = match p.slot.map(|s| s.flasher) {
        Some(Flasher::Picotool) => ("picotool", None),
        Some(Flasher::Espflash { chip }) => ("espflash", Some(chip)),
        None => ("none", None),
    };
    let pins = 0..p.gpio_count;
    let routes =
        |s: Signal| -> Vec<u32> { pins.clone().filter(|&g| p.pin_mux.routes(s, g)).collect() };
    let routes_uart = |s: UartSignal| -> Vec<u32> {
        pins.clone()
            .filter(|&g| p.pin_mux.routes_uart(s, g))
            .collect()
    };
    let i = &p.interfaces;
    let layout = layouts::for_profile(p)?;
    Ok(json!({
        "name": p.name,
        "wiring": p.wiring,
        "flasher": flasher,
        "chip": chip,
        "gpioCount": p.gpio_count,
        "reserved": p.reserved,
        "fixedBusPins": p.fixed_bus_pins,
        "buses": {
            "spi0": p.buses.spi0.map(|s| json!({ "sck": s.sck, "mosi": s.mosi, "miso": s.miso })),
            "i2c0": p.buses.i2c0.map(|s| json!({ "sda": s.sda, "scl": s.scl })),
        },
        "pinMux": match p.pin_mux {
            PinMux::Fixed => "fixed",
            PinMux::Matrix => "matrix",
            PinMux::Rp2 => "rp2",
        },
        "routes": {
            "sck": routes(Signal::Sck),
            "mosi": routes(Signal::Mosi),
            "miso": routes(Signal::Miso),
            "sda": routes(Signal::Sda),
            "scl": routes(Signal::Scl),
            "tx": routes_uart(UartSignal::Tx),
            "rx": routes_uart(UartSignal::Rx),
        },
        "interfaces": {
            "gpio": i.gpio,
            "i2c": i.i2c,
            "spi": i.spi,
            "time": i.time,
            "console": i.console,
            "board": i.board,
            "assets": i.assets,
            "display": i.display,
            "touch": i.touch,
            "uart": i.uart,
        },
        "displayDrivers": i.display_drivers,
        "touchDrivers": i.touch_drivers,
        "maxMemoryPages": p.config.max_memory_pages,
        "appSlotBytes": p.slot.map(|s| s.len),
        // A firmware image must end below this flash offset, or flashing it
        // overwrites the app slot (docs/firmware-manager.md §10).
        "appSlotOffset": p.slot.map(|s| s.offset),
        "layout": layout,
    }))
}

/// The AssemblyScript scaffold, once without a default board and once per
/// wiring board (only `wasmicon.toml` differs between them).
fn scaffold_as() -> Result<Value> {
    let base = std::env::temp_dir().join(format!("wasmicon-studio-data-{}", std::process::id()));
    let result = scaffold_in(&base);
    // Best effort: a leftover temporary directory is harmless.
    let _ = std::fs::remove_dir_all(&base);
    result
}

fn scaffold_in(base: &Path) -> Result<Value> {
    let mut boards: Vec<&str> = profile::PROFILES
        .iter()
        .filter(|p| p.slot.is_some() && p.wiring == p.name)
        .map(|p| p.name)
        .collect();
    boards.sort_unstable();

    let mut files = serde_json::Map::new();
    let mut manifests = serde_json::Map::new();
    for board in std::iter::once(None).chain(boards.iter().map(|b| Some(*b))) {
        let dir = base.join(board.unwrap_or("none")).join(NAME_TOKEN);
        let created = new::create(&new::Options {
            dir: dir.clone(),
            lang: new::Lang::AssemblyScript,
            board: board.map(str::to_string),
            hal: None,
        })?;
        for rel in &created.files {
            let body = std::fs::read_to_string(dir.join(rel))
                .with_context(|| format!("cannot read `{}`", rel.display()))?;
            let key = rel.to_string_lossy().replace('\\', "/");
            if key == "wasmicon.toml" {
                manifests.insert(board.unwrap_or("").to_string(), Value::String(body));
            } else if board.is_none() {
                files.insert(key, Value::String(body));
            }
        }
    }
    Ok(json!({
        "nameToken": NAME_TOKEN,
        "fileNameToken": NAME_TOKEN.replace('-', "_"),
        "files": files,
        "manifests": manifests,
    }))
}
