//! Locks in that Studio's plan writes exactly what `wasmicon deploy` writes.
//!
//! Each real app under `apps/` is planned through the C ABI, as the browser
//! calls it, and compared byte for byte with the regions `deploy::prepare`
//! hands the flasher (docs/app-workflow.md §3.4, §3.9). A failing check must
//! give no regions and the CLI's own words.

use std::path::{Path, PathBuf};
use std::process::Command;

use wasmicon_cli::{deploy, manifest};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root not found")
}

/// Builds an app in the guest workspace and returns the `.wasm`.
fn build(pkg: &str) -> Vec<u8> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = repo_root();
    let status = Command::new("cargo")
        .current_dir(root.join("apps"))
        .env_remove("RUSTUP_TOOLCHAIN")
        .args(["build", "--release", "-p", pkg])
        .status()
        .expect("cannot start cargo");
    assert!(status.success(), "building {pkg} failed");
    let wasm = root
        .join("apps/target/wasm32-unknown-unknown/release")
        .join(format!("{}.wasm", pkg.replace('-', "_")));
    std::fs::read(&wasm).unwrap_or_else(|e| panic!("cannot read {}: {e}", wasm.display()))
}

/// What the C ABI returns, decoded as Studio decodes it.
struct Decoded {
    json: serde_json::Value,
    regions: Vec<(String, u32, Vec<u8>)>,
}

fn plan_via_abi(app: &[u8], manifest: &str, board: &str) -> Decoded {
    let put = |bytes: &[u8]| {
        let p = studio_pack::studio_pack_alloc(bytes.len());
        // SAFETY: `p` is a fresh allocation of exactly `bytes.len()` bytes
        // from `studio_pack_alloc`, which does not overlap `bytes`.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len()) };
        (p, bytes.len())
    };
    let (a, m, b) = (put(app), put(manifest.as_bytes()), put(board.as_bytes()));
    // SAFETY: every pair is a buffer from `studio_pack_alloc` of its length,
    // filled above and not written during the call.
    let r = unsafe { studio_pack::studio_pack_plan(a.0, a.1, m.0, m.1, b.0, b.1) };
    // SAFETY: a result starts with its total length as 4 bytes, and the
    // buffer is that long.
    let total = u32::from_le_bytes(unsafe { *r.cast::<[u8; 4]>() }) as usize;
    // SAFETY: the result buffer is `total` bytes long and nothing else uses it.
    let out = unsafe { std::slice::from_raw_parts(r, total) }.to_vec();
    for (p, len) in [a, m, b, (r, total)] {
        // SAFETY: each pointer and length is what `studio_pack_alloc` or
        // `studio_pack_plan` returned, freed once here.
        unsafe { studio_pack::studio_pack_free(p, len) };
    }
    let json_len = u32::from_le_bytes(out[4..8].try_into().expect("4 bytes")) as usize;
    let json: serde_json::Value =
        serde_json::from_slice(&out[8..8 + json_len]).expect("the result has valid JSON");
    let bytes = &out[8 + json_len..];
    let regions = json["regions"]
        .as_array()
        .expect("regions")
        .iter()
        .map(|r| {
            let (start, len) = (
                r["start"].as_u64().expect("start") as usize,
                r["len"].as_u64().expect("len") as usize,
            );
            (
                r["what"].as_str().expect("what").to_string(),
                u32::try_from(r["offset"].as_u64().expect("offset")).expect("u32"),
                bytes[start..start + len].to_vec(),
            )
        })
        .collect();
    Decoded { json, regions }
}

/// The regions `deploy` writes for `wasm` with the app's own manifest.
fn deployed(pkg: &str, wasm: &[u8], board: &str) -> Vec<(String, u32, Vec<u8>)> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("studio-pack-{pkg}-{board}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("cannot create the work directory");
    let path = dir.join("app.wasm");
    std::fs::write(&path, wasm).expect("cannot write the app");
    let m = manifest::load(&repo_root().join("apps").join(pkg).join(manifest::FILE_NAME))
        .unwrap_or_else(|e| panic!("{e:#}"));
    let plan = deploy::prepare(&deploy::Options {
        path,
        board: Some(board.to_string()),
        manifest: Some(m),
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
    })
    .unwrap_or_else(|e| panic!("deploy refuses {pkg} on {board}: {e:#}"));
    plan.regions
        .into_iter()
        .map(|r| (r.what.to_string(), r.offset, r.bytes))
        .collect()
}

#[test]
fn the_regions_are_the_ones_deploy_writes() {
    // A role table, a UART line and a display entry: each part of the
    // config slot.
    for pkg in ["blink-rs", "uart-hello-rs", "display-demo-rs"] {
        let wasm = build(pkg);
        let text =
            std::fs::read_to_string(repo_root().join("apps").join(pkg).join("wasmicon.toml"))
                .expect("the app has a manifest");
        for board in ["rp2350", "esp32s3"] {
            let got = plan_via_abi(&wasm, &text, board);
            assert_eq!(got.json["ok"], true, "{pkg} on {board}: {}", got.json);
            let want = deployed(pkg, &wasm, board);
            assert_eq!(got.regions.len(), 2);
            for (g, w) in got.regions.iter().zip(&want) {
                assert_eq!((&g.0, g.1), (&w.0, w.1), "{pkg} on {board}");
                assert!(g.2 == w.2, "{pkg} on {board}: the {} differs", g.0);
            }
            let summary = got.json["summary"].to_string();
            assert!(
                summary.contains(&format!("app.wasm -> {board}")),
                "{summary}"
            );
        }
    }
}

#[test]
fn a_failing_check_gives_no_regions_and_the_cli_words() {
    let wasm = build("blink-rs");
    // The role is declared but no table hands it out on this board.
    let text = "version = 1\n[requirements]\npin-roles = [\"led\"]\n";
    let got = plan_via_abi(&wasm, text, "rp2350");
    assert_eq!(got.json["ok"], false);
    assert!(got.regions.is_empty());
    let problems = got.json["problems"].to_string();
    assert!(
        problems.contains(
            "check failed (1 failures on rp2350); see `wasmicon check app.wasm --board rp2350`"
        ),
        "{problems}"
    );
    let report = got.json["check"].to_string();
    assert!(report.contains("[rp2350]"), "{report}");
    assert!(
        report.contains("not in the rp2350 wiring table: led"),
        "{report}"
    );
}

#[test]
fn a_bad_manifest_or_board_is_refused_as_the_cli_refuses_it() {
    let wasm = build("blink-rs");
    let got = plan_via_abi(&wasm, "version = 1\nunknown = 2\n", "rp2350");
    assert_eq!(got.json["ok"], false);
    let problems = got.json["problems"].to_string();
    assert!(
        problems.contains("cannot read `wasmicon.toml` (unknown key or wrong type)"),
        "{problems}"
    );

    let got = plan_via_abi(&wasm, "", "no-such-board");
    assert!(
        got.json["problems"]
            .to_string()
            .contains("unknown board `no-such-board`")
    );

    // No board and no `[defaults] board`: deploy's own message.
    let got = plan_via_abi(&wasm, "", "");
    assert!(got.json["problems"].to_string().contains("no target board"));

    // Not a module at all.
    let got = plan_via_abi(b"not wasm", "", "rp2350");
    assert_eq!(got.json["ok"], false);
    assert!(got.regions.is_empty());
}

#[test]
fn a_pin_is_judged_against_the_built_in_profile() {
    let wasm = build("blink-rs");
    let mut text = std::fs::read_to_string(repo_root().join("apps/blink-rs/wasmicon.toml"))
        .expect("the app has a manifest");
    text.push_str("\n[firmware]\nversion = \"0.1.0\"\n");
    let got = plan_via_abi(&wasm, &text, "rp2350");
    assert_eq!(got.json["ok"], true, "{}", got.json);
    assert!(
        got.json["pin"]
            .as_str()
            .is_some_and(|p| p.starts_with("0.1.0/rp2350")),
        "{}",
        got.json
    );
    assert!(
        got.json["summary"].to_string().contains("is not installed"),
        "{}",
        got.json
    );
}
