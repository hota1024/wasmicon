//! Runs `wasmicon deploy`'s decision for Wasmicon Studio: the check and the
//! app and config slot regions (docs/app-workflow.md §3.4, §3.9), from the
//! CLI's own code built for wasm32-unknown-unknown.
//!
//! - Nothing here decides anything: `plan` calls `deploy::decide`, the
//!   function `deploy` runs between reading the app and handing files to the
//!   flasher, so the regions are byte-identical to what `deploy` writes.
//! - The browser has no files and no firmware store. A `[firmware]` pin is
//!   judged against the built-in profile, as `deploy` does for a pin that is
//!   not installed, and `deploy`'s read of the board's build (pin, JIT) is
//!   left to the caller (`Outcome::pin`, `Outcome::jit`).
//! - The interface is a plain C ABI with no binding generator:
//!   `studio_pack_alloc` / `studio_pack_free` for buffers and
//!   `studio_pack_plan`, whose result `encode` lays out.

#![warn(clippy::undocumented_unsafe_blocks)]

use std::path::Path;

use wasmicon_cli::{check, deploy, manifest, pack};

/// How the messages name the app (`deploy` names its path).
pub const APP_NAME: &str = "app.wasm";

/// One stretch of flash to write.
pub struct Region {
    /// `app slot` or `config slot`.
    pub what: String,
    /// Offset from the start of flash.
    pub offset: u32,
    /// Whole 4 KiB sectors (`pack::regions`).
    pub bytes: Vec<u8>,
}

/// What `deploy` would do for an app on a board.
pub struct Outcome {
    /// Whether `deploy` would write; `regions` is empty otherwise.
    pub ok: bool,
    /// Why it would not, as the CLI prints the error (`wasmicon: ` left
    /// out).
    pub problems: Vec<String>,
    /// When the check fails: the report of `wasmicon check --board`, line by
    /// line, without the `[assets]` rows (the browser has no asset files,
    /// and `deploy` does not look at them).
    pub check: Vec<String>,
    /// The summary `deploy` prints before flashing, without the lines about
    /// the flasher and its files.
    pub summary: Vec<String>,
    /// The app slot, then the config slot.
    pub regions: Vec<Region>,
    /// The build `[firmware]` pins on this board, which `deploy` checks the
    /// board runs before writing.
    pub pin: Option<String>,
    /// `[runtime] jit`: `deploy` reads the board's build first and refuses
    /// one without the JIT tier.
    pub jit: bool,
}

impl Outcome {
    fn refused(problem: String, check: Vec<String>) -> Self {
        Outcome {
            ok: false,
            problems: vec![problem],
            check,
            summary: Vec::new(),
            regions: Vec::new(),
            pin: None,
            jit: false,
        }
    }
}

/// Decides what `deploy` writes for `app` on `board`, with the text of
/// `wasmicon.toml` (`None` = no manifest). An empty `board` takes the
/// manifest's `[defaults] board`, as `deploy` does without `--board`.
#[must_use]
pub fn plan(app: &[u8], manifest_text: Option<&str>, board: &str) -> Outcome {
    let manifest = match manifest_text {
        None => None,
        Some(text) => match manifest::parse(text, Path::new(manifest::FILE_NAME)) {
            Ok(m) => Some(m),
            Err(e) => return Outcome::refused(format!("{e:#}"), Vec::new()),
        },
    };
    let name = if board.is_empty() {
        manifest.as_ref().and_then(|m| m.default_board.clone())
    } else {
        Some(board.to_string())
    };
    // The same words as `deploy::prepare`.
    let Some(name) = name else {
        return Outcome::refused(
            "no target board: pass --board or set [defaults] board in wasmicon.toml".to_string(),
            Vec::new(),
        );
    };
    let board = match pack::resolve_board(&name) {
        Ok(b) => b,
        Err(e) => return Outcome::refused(format!("{e:#}"), Vec::new()),
    };
    let decided = deploy::decide(
        app,
        APP_NAME,
        board,
        manifest.as_ref(),
        deploy::Flags::default(),
        no_store,
    );
    let plan = match decided {
        Ok(p) => p,
        Err(e) => {
            return Outcome::refused(
                format!("{e:#}"),
                check_report(app, board, manifest.as_ref()),
            );
        }
    };
    let mut summary = vec![deploy::head_line(&plan, APP_NAME)];
    summary.extend(plan.regions.iter().map(deploy::region_line));
    summary.extend(deploy::detail_lines(&plan));
    Outcome {
        ok: true,
        problems: Vec::new(),
        check: Vec::new(),
        summary,
        pin: plan.expect.pin.clone(),
        jit: plan.expect.jit,
        regions: plan
            .regions
            .into_iter()
            .map(|r| Region {
                what: r.what.to_string(),
                offset: r.offset,
                bytes: r.bytes,
            })
            .collect(),
    }
}

/// The firmware store as the browser sees it: nothing installed.
#[allow(clippy::unnecessary_wraps)]
fn no_store(_version: &str) -> anyhow::Result<Option<wasmicon_cli::fw::manifest::Manifest>> {
    Ok(None)
}

/// `wasmicon check --board <board>` on the app, split into lines. Empty when
/// even the report cannot be made (the error already says why).
fn check_report(
    app: &[u8],
    board: &'static wasmicon_port::profile::Profile,
    manifest: Option<&manifest::Manifest>,
) -> Vec<String> {
    let mut text = String::new();
    let made = check::report(app, APP_NAME, &[board], manifest, &[], no_store, &mut |s| {
        text.push_str(s)
    });
    if made.is_err() {
        return Vec::new();
    }
    text.lines().map(str::to_string).collect()
}

/// Lays out an outcome for the C ABI: the total length (u32, little
/// endian, these 8 bytes included), the length of the JSON (u32), the JSON,
/// then the bytes of every region back to back. Each region in the JSON
/// gives `what`, `offset`, and `start` and `len` in the bytes after the
/// JSON.
///
/// # Panics
/// When the result reaches 4 GiB, which no slot comes near.
#[must_use]
pub fn encode(o: &Outcome) -> Vec<u8> {
    let mut start = 0usize;
    let regions: Vec<serde_json::Value> = o
        .regions
        .iter()
        .map(|r| {
            let v = serde_json::json!({
                "what": r.what,
                "offset": r.offset,
                "start": start,
                "len": r.bytes.len(),
            });
            start += r.bytes.len();
            v
        })
        .collect();
    let json = serde_json::json!({
        "ok": o.ok,
        "problems": o.problems,
        "check": o.check,
        "summary": o.summary,
        "regions": regions,
        "pin": o.pin,
        "jit": o.jit,
    })
    .to_string();
    let total = 8 + json.len() + start;
    let mut out = Vec::with_capacity(total);
    let len32 = |n: usize| u32::try_from(n).expect("the result fits in 4 GiB");
    out.extend_from_slice(&len32(total).to_le_bytes());
    out.extend_from_slice(&len32(json.len()).to_le_bytes());
    out.extend_from_slice(json.as_bytes());
    for r in &o.regions {
        out.extend_from_slice(&r.bytes);
    }
    out
}

/// Allocates `len` zeroed bytes for the caller to fill (the app, the
/// manifest text, the board name). Free it with `studio_pack_free`.
#[unsafe(no_mangle)]
pub extern "C" fn studio_pack_alloc(len: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; len].into_boxed_slice()).cast::<u8>()
}

/// Frees a buffer from `studio_pack_alloc`, or a result of
/// `studio_pack_plan` (`len` = the total length in its first 4 bytes).
///
/// # Safety
/// `ptr` and `len` are exactly what one of those calls returned (the
/// pointer, and the length asked for or the result's total length), and
/// the buffer is not used or freed again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn studio_pack_free(ptr: *mut u8, len: usize) {
    // SAFETY: by the caller's contract, `ptr` came from `Box::into_raw` of a
    // boxed `[u8]` of exactly `len` bytes (`studio_pack_alloc`, or
    // `into_result` below) and is freed only here, once, so rebuilding that
    // box and dropping it releases the same allocation with the same layout.
    drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)) });
}

/// Runs `plan` and returns the result laid out by `encode`, in a buffer the
/// caller frees with `studio_pack_free`. `manifest_len` 0 means no
/// manifest; `board_len` 0 means the manifest's default board.
///
/// # Safety
/// Each pointer, when its length is not 0, points to that many readable
/// bytes (a buffer from `studio_pack_alloc`) that nothing writes during the
/// call. The manifest text and the board name are UTF-8; text that is not
/// is reported as a problem.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn studio_pack_plan(
    app: *const u8,
    app_len: usize,
    manifest: *const u8,
    manifest_len: usize,
    board: *const u8,
    board_len: usize,
) -> *mut u8 {
    // SAFETY: each pair is a readable, unaliased buffer of its length by the
    // caller's contract (`input` reads nothing when the length is 0).
    let (app, manifest, board) = unsafe {
        (
            input(app, app_len),
            input(manifest, manifest_len),
            input(board, board_len),
        )
    };
    let outcome = match (std::str::from_utf8(manifest), std::str::from_utf8(board)) {
        (Ok(m), Ok(b)) => plan(app, (!m.is_empty()).then_some(m), b),
        _ => Outcome::refused(
            "the manifest text or the board name is not UTF-8".to_string(),
            Vec::new(),
        ),
    };
    into_result(encode(&outcome))
}

/// The bytes at `ptr`, or none when `len` is 0 (the pointer may then be
/// anything, null included).
///
/// # Safety
/// When `len` is not 0, `ptr` points to `len` readable bytes that nothing
/// writes while the slice lives.
unsafe fn input<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if len == 0 {
        return &[];
    }
    // SAFETY: `len` is not 0, and the caller guarantees `ptr` points to
    // `len` readable bytes that stay unchanged while the slice is used; u8
    // has alignment 1, so any non-null pointer is aligned.
    unsafe { std::slice::from_raw_parts(ptr, len) }
}

/// Hands a result to the caller; its first 4 bytes give the length
/// `studio_pack_free` needs.
fn into_result(bytes: Vec<u8>) -> *mut u8 {
    Box::into_raw(bytes.into_boxed_slice()).cast::<u8>()
}
