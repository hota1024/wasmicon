//! Prints, as JSON, the regions `wasmicon deploy` writes for an app, for
//! Studio's test to compare its wasm build against (studio/src/core/pack).
//!
//! Usage: `cargo run -p studio-pack --example deploy_regions -- <app.wasm> <board>`.
//! The `wasmicon.toml` next to the app, if any, is used. `deploy::prepare`
//! writes its flasher files next to the app, so pass a scratch directory.

use std::path::PathBuf;

use anyhow::{Context, Result};
use wasmicon_cli::{deploy, manifest, pack};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let path = PathBuf::from(
        args.next()
            .context("usage: deploy_regions <app.wasm> <board>")?,
    );
    let board = args
        .next()
        .context("usage: deploy_regions <app.wasm> <board>")?;
    let dir = path.parent().context("the app has no directory")?;
    let m = manifest::find(dir)?;
    let plan = deploy::prepare(&deploy::Options {
        path: path.clone(),
        board: Some(board.clone()),
        manifest: m,
        no_run: true,
        monitor: false,
        out: None,
        port: None,
        flash_baud: None,
        idle: None,
        timeout: None,
        ser: None,
        elf: None,
        uart: false,
    })?;
    let p = pack::resolve_board(&board)?;
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
    let regions: Vec<serde_json::Value> = plan
        .regions
        .iter()
        .map(|r| serde_json::json!({ "what": r.what, "offset": r.offset, "hex": hex(&r.bytes) }))
        .collect();
    let out = serde_json::json!({
        "regions": regions,
        "appSlot": p.slot.map(|s| s.offset),
        "configSlot": p.role_slot.map(|s| s.offset),
    });
    println!("{out}");
    Ok(())
}
