//! `wasmicon run`: runs an app on the host port (docs/app-workflow.md §4.2).
//!
//! It only calls `run_wasm_opts` of `wasmicon-host`. The crate stays and is
//! used as a library (`verify/differential` depends on it too).
//!
//! The host is more permissive than every board (`Config::DEFAULT` = 65536
//! pages). An app can pass here and fail validate on hardware, so the
//! hardware verdict comes from `wasmicon check --board <board>`
//! (docs/app-workflow.md §4.3).

use crate::ui;
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use wasmicon_host::Usage;
use wasmicon_port::profile::{self, Profile};

pub struct Options {
    pub path: PathBuf,
    /// Print every host call to stdout in the docs/abi-spec.md §9 format.
    pub trace: bool,
    /// Recorded I2C responses. The host has no real sensor, so what reads
    /// return comes from a file (`verify/sht4x-replay.txt`).
    pub i2c_replay: Option<PathBuf>,
    /// A board's UART reads to replay (`wasmicon trace replay --uart`).
    /// `None`: `uart.port` index 1 is a loopback of its own writes.
    pub uart_replay: Option<PathBuf>,
    /// A board's console reads to replay (`wasmicon trace replay
    /// --console`). `None`: `console.read` reads stdin.
    pub console_replay: Option<PathBuf>,
    /// Assets the guest may open, as `(name, file)`: the `[assets]` table of
    /// `wasmicon.toml` with `--asset` applied on top
    /// (docs/app-workflow.md §3.10).
    pub assets: Vec<(String, PathBuf)>,
    /// Where to write the mock display's visible picture as a PNG after the
    /// run (docs/device-layer.md §5.3).
    pub display_out: Option<PathBuf>,
    /// Size of the mock display; `None` is the 320x240 default.
    pub display_size: Option<(u32, u32)>,
    /// Panel pixels per guest pixel on the mock display, as a board's
    /// `scale` (docs/TODO.md §6-10); `None` is 1.
    pub display_scale: Option<u32>,
    /// What the mock touch panel reports, one line per read
    /// (docs/device-layer.md §11.4). `None`: nothing touches it.
    pub touch_script: Option<PathBuf>,
    /// Run through the JIT tier (docs/decisions.md A-14).
    pub jit: bool,
}

/// Runs the app. `true` when it finishes without a trap.
///
/// # Errors
/// When a file cannot be read. A guest trap is `Ok(false)` (it is not a
/// usage error).
pub fn run(opts: &Options) -> Result<bool> {
    ui::record("file", &opts.path);
    ui::record("jit", &opts.jit);
    let wasm = std::fs::read(&opts.path)
        .with_context(|| format!("cannot read `{}`", opts.path.display()))?;

    // Without `--i2c-replay`, the environment variable is consulted. The
    // `ports/host` binary reads it (the capture procedure in
    // docs/verification-report.md §6), so if the CLI ignored it, the run
    // would silently fall back to "no sensor" and the trace would diverge
    // from the recorded lines.
    let from_env = std::env::var("WASMICON_I2C_REPLAY").ok().map(PathBuf::from);
    let replay_path = opts.i2c_replay.clone().or(from_env);
    let i2c_replay = match &replay_path {
        None => Vec::new(),
        Some(p) => wasmicon_host::load_i2c_replay(p)
            .with_context(|| format!("cannot read `{}`", p.display()))?,
    };

    let uart_replay = match &opts.uart_replay {
        None => None,
        Some(p) => Some(load_uart_replay(p)?),
    };

    // Stdin unless a replay is given: piped input makes a scripted run, and
    // a closed stdin times every read out at once (docs/console-proposal.md §3.4).
    let console_input = match &opts.console_replay {
        None => wasmicon_host::hal::ConsoleInput::Stdin,
        Some(p) => wasmicon_host::hal::ConsoleInput::Replay(load_console_replay(p)?),
    };

    let touch_script = match &opts.touch_script {
        None => Vec::new(),
        Some(p) => {
            // In guest pixels, as a board's trace records them.
            let (w, h) = opts
                .display_size
                .unwrap_or(wasmicon_host::hal::MOCK_DISPLAY);
            let n = opts.display_scale.unwrap_or(1);
            load_touch_script(p, (w / n, h / n))?
        }
    };

    // A missing asset file stops the run. Silently serving fewer assets than
    // the table names would make the guest's `not-found` look like its own
    // mistake.
    let mut assets = Vec::new();
    for (name, path) in &opts.assets {
        let body = std::fs::read(path)
            .with_context(|| format!("cannot read asset `{name}` at `{}`", path.display()))?;
        assets.push((name.clone(), body));
    }

    let host_opts = wasmicon_host::Options {
        trace: opts.trace,
        i2c_replay,
        spi_unsupported: false,
        assets,
        no_display: false,
        display_size: opts.display_size,
        display_scale: opts.display_scale,
        display: None,
        bus_log: false,
        no_touch: false,
        touch_script,
        jit: opts.jit,
        uart_replay,
        // Stdout is the trace with --trace; guest bytes beside it could read
        // as trace lines (docs/console-proposal.md §3.3). With `--json` it
        // is the document's.
        console_echo: if opts.trace || ui::json() {
            wasmicon_host::hal::ConsoleEcho::Stderr
        } else {
            wasmicon_host::hal::ConsoleEcho::Stdout
        },
        console_input,
    };

    // The entry point that returns the trace even on failure. A trap is
    // exactly when the trace is wanted (which host call diverged is only
    // there).
    let (out, result) = wasmicon_host::run_wasm_capture(&wasm, host_opts);
    if opts.trace {
        if ui::json() {
            // In the document only: a trace can be long, and the same lines
            // again on stderr would bury the status lines.
            ui::record("trace", &out.trace.lines().collect::<Vec<_>>());
        } else {
            ui::data(format_args!("{}", out.trace));
        }
    }
    if let Some(u) = &out.usage {
        ui::record("usage", &UsageRecord::of(u, profile::PROFILES));
    }
    if let (Some(path), Some(frame)) = (&opts.display_out, &out.frame) {
        std::fs::write(path, crate::png::encode(frame))
            .with_context(|| format!("cannot write `{}`", path.display()))?;
        ui::record(
            "display_out",
            &DisplayOut {
                path,
                width: frame.width,
                height: frame.height,
            },
        );
        ui::errln!(
            "display: {}x{} -> {}",
            frame.width,
            frame.height,
            ui::em(path.display())
        );
    }
    // stderr, so stdout stays the trace that `trace diff` compares.
    if let Some(u) = &out.usage {
        for line in usage_report(u, profile::PROFILES) {
            ui::errln!("{line}");
        }
        if let Err(wasmicon_core::Error::Exhausted("call stack exhausted")) = &result {
            // The run stopped at the host's own limit, so the depth it would
            // have needed is not known.
            ui::errln!(
                "{}",
                ui::warn("  max_call_depth is the host's limit: the run needed more")
            );
        }
    }
    ui::record(
        "trap",
        &result.as_ref().err().map(|e| Trap {
            reason: e.reason(),
            kind: e.kind().name(),
        }),
    );
    match result {
        Ok(()) => Ok(true),
        Err(e) => {
            // docs/decisions.md A-04: after a trap, log the reason and halt.
            ui::errln!(
                "{} {} [{}]",
                ui::bad("wasmicon:"),
                e.reason(),
                e.kind().name()
            );
            if opts.trace && !ui::json() {
                let n = out.trace.lines().count();
                ui::errln!(
                    "{}",
                    ui::dim(format_args!(
                        "  the {n} trace lines up to this point went to stdout"
                    ))
                );
            }
            Ok(false)
        }
    }
}

/// The `display_out` field of the `--json` document.
#[derive(serde::Serialize)]
struct DisplayOut<'a> {
    path: &'a Path,
    width: u32,
    height: u32,
}

/// The `trap` field of the `--json` document (`null` without a trap).
#[derive(serde::Serialize)]
struct Trap {
    reason: &'static str,
    kind: &'static str,
}

/// The `usage` field of the `--json` document: what `usage_report` says,
/// as numbers.
#[derive(serde::Serialize)]
struct UsageRecord {
    max_control_depth: u32,
    max_value_stack: u32,
    max_locals: u32,
    max_call_depth: u32,
    operand_stack_slots: u32,
    /// Every limit of a board that the run went over; empty when it fits
    /// every board.
    over: Vec<Over>,
}

#[derive(serde::Serialize)]
struct Over {
    board: &'static str,
    field: &'static str,
    need: u32,
    limit: usize,
}

impl UsageRecord {
    fn of(u: &Usage, boards: &[&Profile]) -> Self {
        let over = boards
            .iter()
            .filter(|p| p.name != profile::HOST.name)
            .flat_map(|p| {
                u.over(&p.config)
                    .into_iter()
                    .map(|(field, need, limit)| Over {
                        board: p.name,
                        field,
                        need,
                        limit,
                    })
            })
            .collect();
        UsageRecord {
            max_control_depth: u.max_control_depth,
            max_value_stack: u.max_value_stack,
            max_locals: u.max_locals,
            max_call_depth: u.max_call_depth,
            operand_stack_slots: u.operand_stack_slots,
            over,
        }
    }
}

/// Reads a UART replay (`wasmicon trace replay --uart`).
///
/// # Errors
/// When the file cannot be read or a line does not parse.
pub fn load_uart_replay(path: &Path) -> Result<Vec<wasmicon_host::hal::UartReply>> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("cannot read `{}`", path.display()))?;
    wasmicon_host::parse_uart_replay(&text)
        .map_err(|(line, why)| anyhow::anyhow!("{}:{line}: {why}", path.display()))
}

/// Reads a console replay (`wasmicon trace replay --console`).
///
/// # Errors
/// When the file cannot be read or a line does not parse.
pub fn load_console_replay(path: &Path) -> Result<Vec<wasmicon_host::hal::UartReply>> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("cannot read `{}`", path.display()))?;
    wasmicon_host::parse_console_replay(&text)
        .map_err(|(line, why)| anyhow::anyhow!("{}:{line}: {why}", path.display()))
}

/// Reads a touch script and checks it against the mock display's size.
///
/// # Errors
/// When the file cannot be read, a line does not parse, or a point is
/// outside the display.
pub fn load_touch_script(path: &Path, size: (u32, u32)) -> Result<wasmicon_host::hal::TouchScript> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("cannot read `{}`", path.display()))?;
    let script = wasmicon_host::parse_touch_script(&text)
        .map_err(|(line, why)| anyhow::anyhow!("{}:{line}: {why}", path.display()))?;
    if let Some((i, x, y)) = wasmicon_host::touch_outside(&script, size) {
        anyhow::bail!(
            "{}: read {} touches ({x}, {y}), outside the {}x{} display",
            path.display(),
            i + 1,
            size.0,
            size.1
        );
    }
    Ok(script)
}

/// What the run needed against every board's `Config`.
///
/// `check` can judge the validate-time limits, but call depth and the operand
/// stack depend on the path a run takes, so a module that passes `check` can
/// still trap on a board. A board run with other input (a sensor, a button)
/// can go deeper than this host run.
#[must_use]
pub fn usage_report(u: &Usage, boards: &[&Profile]) -> Vec<String> {
    let mut lines = vec![format!(
        "usage: max_control_depth {}, max_value_stack {}, max_locals {}, \
         max_call_depth {}, operand_stack_slots {}",
        u.max_control_depth,
        u.max_value_stack,
        u.max_locals,
        u.max_call_depth,
        u.operand_stack_slots
    )];
    for p in boards.iter().filter(|p| p.name != profile::HOST.name) {
        let over: Vec<String> = u
            .over(&p.config)
            .into_iter()
            .map(|(field, need, limit)| format!("{field} {need} > {limit}"))
            .collect();
        if !over.is_empty() {
            lines.push(format!("  over {}: {}", p.name, over.join(", ")));
        }
    }
    if lines.len() == 1 {
        lines.push("  within every board's limits".to_string());
    }
    lines
}
