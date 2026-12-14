//! `wasmicon trace diff`: extracts the traces from two serial captures and
//! compares them (the two-board determinism check, docs/decisions.md D-10).
//! `wasmicon trace replay`: extracts the I2C responses from a hardware trace
//! in the form `run --i2c-replay` reads (to replace `verify/sht4x-replay.txt`),
//! or the touch reads (`run --touch-script`), or the UART reads
//! (`run --uart-replay`).
//!
//! The normalization rules are identical to `verify/diff-traces.sh`. CI keeps
//! running that script's `--self-test`, and `tests/trace.rs` checks that the
//! two give the same verdict (the same shape as `tools/check-sigs.sh`
//! cross-checking `wit2sig.py`). Fixing one side alone fails.
//!
//! There are only two rules:
//!
//! - Drop CR and NUL. A board's serial port emits NUL as line noise at reset
//!   or power-on. Left in, `grep` treats the file as binary and returns one
//!   line (docs/verification-report.md §8).
//! - Keep only lines starting with `>` or `<`. Banners and the guest's
//!   console output differ per board, so they are dropped. That is safe
//!   because the guest's bytes appear in the trace as the `console.write`
//!   host call, and a build that traces on a stream writes no guest bytes to
//!   it, so none can pass for a trace line (docs/decisions.md A-21).
//!
//! The firmware identity (`wasmicon id ...`; docs/app-workflow.md §3.8) is
//! not compared, but a warning is printed when the two logs disagree. The
//! match / mismatch verdict does not change (it stays the same as
//! `verify/diff-traces.sh`). This says up front whether "same `.wasm`,
//! different trace" might come from different firmware.
//!
//! `--ignore <text>` is the one addition the script does not have, for an
//! app that logs timings (docs/verification-report.md §30). After
//! normalizing, it drops from both sides every host call (the `>` line and
//! the `<` result lines under it) in which some line contains the text. Two
//! logs that lose a different number of lines do not match: one side made
//! calls the other did not. Without `--ignore` the verdict is the script's,
//! and `tests/trace.rs` cross-checks only that case.
//!
//! Zero trace lines is a failure. Two empty traces compare equal as strings,
//! but that is "nothing was compared", not "identical". This verdict is used
//! as a completion criterion, so a silent success is the worst way to break.

use crate::ui;
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use wasmicon_host::hal::UartReply;

pub struct Options {
    pub a: PathBuf,
    pub b: PathBuf,
    /// `--ignore`: drop the lines containing any of these from both traces.
    pub ignore: Vec<String>,
}

pub struct ReplayOptions {
    pub log: PathBuf,
    /// Output path. `None` = stdout.
    pub out: Option<PathBuf>,
    /// Extract the touch reads (`run --touch-script`) instead of the I2C reads.
    pub touch: bool,
    /// Extract the UART reads (`run --uart-replay`) instead of the I2C reads.
    pub uart: bool,
    /// Extract the console reads (`run --console-replay`) instead of the I2C
    /// reads.
    pub console: bool,
}

/// A normalized trace.
///
/// Lines are `Vec<u8>`. Converting to `String` turns every non-UTF-8 byte
/// into `U+FFFD`, so two captures with different noise would compare as
/// identical (noise on the serial port is the premise of this code; that is
/// why NUL is dropped). `from_utf8_lossy` is used only for display.
pub struct Trace {
    pub lines: Vec<Vec<u8>>,
    /// The `! dropped <n>` marks of the capture (docs/abi-spec.md §9):
    /// `(k, n)` = the port dropped `n` trace lines just before trace line
    /// `k` (1-based; one past the last line when nothing followed).
    pub dropped: Vec<(usize, u64)>,
}

/// Extracts the trace lines from a serial capture.
///
/// Same as `normalize()` in `verify/diff-traces.sh`: drop CR and NUL, keep
/// lines starting with `>` / `<`.
#[must_use]
pub fn normalize(bytes: &[u8]) -> Trace {
    let cleaned: Vec<u8> = bytes
        .iter()
        .copied()
        .filter(|b| *b != b'\r' && *b != 0)
        .collect();
    let mut t = Trace {
        lines: Vec::new(),
        dropped: Vec::new(),
    };
    let mark = wasmicon_port::serial::DROPPED_MARK.as_bytes();
    for l in cleaned.split(|b| *b == b'\n') {
        if matches!(l.first(), Some(b'>' | b'<')) {
            t.lines.push(l.to_vec());
        } else if let Some(n) = l.strip_prefix(mark) {
            // An unreadable count still means lines are missing.
            let n = std::str::from_utf8(n)
                .ok()
                .and_then(|n| n.trim().parse().ok())
                .unwrap_or(0);
            t.dropped.push((t.lines.len() + 1, n));
        }
    }
    t
}

/// Drops every host call in which a line contains one of `ignore`.
///
/// A call is a `>` line and the `<` lines that follow it
/// (docs/abi-spec.md §9), so a call and its result go together: dropping
/// the `>` line of a timing log must not leave its `<` behind, and naming a
/// call drops its result too. `<` lines before the first `>` count as a
/// call of their own.
///
/// Returns the 1-based line numbers (in the trace before dropping) of the
/// lines that are left, so that a divergence can be reported where it is in
/// the log. Empty texts are skipped (they are in every line).
///
/// A plain byte substring, not a pattern: what differs by design is usually
/// a fixed label in the guest's log text (`"frame ms="`), and a regex would
/// be the CLI's first dependency for it.
pub fn drop_calls(t: &mut Trace, ignore: &[String]) -> Vec<usize> {
    let hit = |l: &[u8]| {
        ignore
            .iter()
            .any(|text| !text.is_empty() && contains(l, text.as_bytes()))
    };
    let lines = std::mem::take(&mut t.lines);
    let mut kept_at = Vec::new();
    let mut start = 0;
    while start < lines.len() {
        let end = start
            + 1
            + lines[start + 1..]
                .iter()
                .take_while(|l| l.first() != Some(&b'>'))
                .count();
        if !lines[start..end].iter().any(|l| hit(l)) {
            for (i, l) in lines[start..end].iter().enumerate() {
                t.lines.push(l.clone());
                kept_at.push(start + i + 1);
            }
        }
        start = end;
    }
    kept_at
}

/// The first position (0-based) where the traces differ. `None` when
/// identical.
#[must_use]
pub fn first_divergence(a: &Trace, b: &Trace) -> Option<usize> {
    for (i, (x, y)) in a.lines.iter().zip(&b.lines).enumerate() {
        if x != y {
            return Some(i);
        }
    }
    if a.lines.len() == b.lines.len() {
        None
    } else {
        Some(a.lines.len().min(b.lines.len()))
    }
}

/// Compares two captures. `true` when the traces match.
///
/// # Errors
/// When a file cannot be read, or one of them yields no trace line.
pub fn diff(opts: &Options) -> Result<bool> {
    ui::record("a", &opts.a);
    ui::record("b", &opts.b);
    let mut a = read(&opts.a)?;
    let mut b = read(&opts.b)?;
    ui::record("lines_a", &a.lines.len());
    ui::record("lines_b", &b.lines.len());
    warn_on_firmware_mismatch(opts)?;
    let dropped: Vec<Dropped> = [(&opts.a, &a), (&opts.b, &b)]
        .into_iter()
        .flat_map(|(log, t)| {
            t.dropped.iter().map(move |&(before_line, lines)| Dropped {
                log,
                before_line,
                lines,
            })
        })
        .collect();
    ui::record("dropped", &dropped);
    // Set before every verdict below, so a refused comparison says so too.
    ui::record("match", &false);

    // A capture with lines the port dropped is not the whole trace, so the
    // first missing line would read as a firmware difference. Say so
    // instead of comparing.
    let mut incomplete = false;
    for (path, t) in [(&opts.a, &a), (&opts.b, &b)] {
        for &(k, n) in &t.dropped {
            ui::errln!(
                "{} {} is missing {n} lines before trace line {k} \
                 (`! dropped`, docs/abi-spec.md §9)",
                ui::bad("incomplete:"),
                path.display()
            );
            incomplete = true;
        }
    }
    if incomplete {
        ui::errln!(
            "{}",
            ui::warn(
                "  the port dropped them while no reader kept up (RTT with no debugger attached);\n  \
                 capture again from the reset: wasmicon monitor --board <board> (or deploy --monitor)"
            )
        );
        return Ok(false);
    }

    // Where each compared line sits in the trace before `--ignore`, so the
    // divergence is reported at a line the reader can find.
    let (mut at_a, mut at_b): (Vec<usize>, Vec<usize>) =
        ((1..=a.lines.len()).collect(), (1..=b.lines.len()).collect());
    if !opts.ignore.is_empty() {
        let (na, nb) = (a.lines.len(), b.lines.len());
        at_a = drop_calls(&mut a, &opts.ignore);
        at_b = drop_calls(&mut b, &opts.ignore);
        let (da, db) = (na - a.lines.len(), nb - b.lines.len());
        ui::record("ignored_a", &da);
        ui::record("ignored_b", &db);
        ui::errln!(
            "ignored: {da} lines of {}, {db} lines of {}",
            opts.a.display(),
            opts.b.display()
        );
        if a.lines.is_empty() || b.lines.is_empty() {
            bail!("--ignore dropped every trace line of one log; nothing is left to compare");
        }
        // One side made calls the other did not. What is left may still
        // line up, so this is checked on its own.
        if da != db {
            ui::errln!(
                "{} --ignore dropped {da} lines from the first log and {db} from the second",
                ui::bad("mismatch:")
            );
            return Ok(false);
        }
    }

    let divergence = first_divergence(&a, &b);
    ui::record("first_divergence", &None::<Divergence>);
    match divergence {
        None => {
            ui::record("match", &true);
            ui::outln!(
                "{} {} lines ({} and {})",
                ui::good("match:"),
                a.lines.len(),
                opts.a.display(),
                opts.b.display()
            );
            Ok(true)
        }
        Some(i) => {
            ui::errln!(
                "{} {} has {} lines, {} has {} lines",
                ui::bad("mismatch:"),
                opts.a.display(),
                a.lines.len(),
                opts.b.display(),
                b.lines.len()
            );
            // A trace is append-only, so the first divergence is closest to
            // the cause. Numbers are trace lines (the `>` / `<` lines), as
            // without `--ignore`.
            // Past the end of the shorter trace: the line after its last.
            let line = |at: &[usize]| {
                at.get(i)
                    .copied()
                    .unwrap_or_else(|| at.last().map_or(1, |n| n + 1))
            };
            let (la, lb) = (line(&at_a), line(&at_b));
            let text = |t: &Trace| {
                t.lines
                    .get(i)
                    .map(|l| String::from_utf8_lossy(l).into_owned())
            };
            ui::record(
                "first_divergence",
                &Divergence {
                    line_a: la,
                    line_b: lb,
                    a: text(&a),
                    b: text(&b),
                },
            );
            if la == lb {
                ui::errln!("  {} line {la}", ui::warn("first divergence:"));
            } else {
                ui::errln!(
                    "  {} line {la} of the first, line {lb} of the second",
                    ui::warn("first divergence:")
                );
            }
            // Trace text, so raw: never styled, never stripped.
            ui::data_err(format_args!("    {}  {}\n", short(&opts.a), at(&a, i)));
            ui::data_err(format_args!("    {}  {}\n", short(&opts.b), at(&b, i)));
            Ok(false)
        }
    }
}

/// A `! dropped` mark in the `--json` document of `trace diff`.
#[derive(serde::Serialize)]
struct Dropped<'a> {
    log: &'a Path,
    /// The trace line (1-based) the missing lines came before.
    before_line: usize,
    lines: u64,
}

/// The `first_divergence` field of `trace diff`'s `--json` document.
#[derive(serde::Serialize)]
struct Divergence {
    /// Trace lines (1-based) in each log, before `--ignore` dropped any.
    line_a: usize,
    line_b: usize,
    /// The diverging lines; `null` where that trace has ended.
    a: Option<String>,
    b: Option<String>,
}

/// The firmware identity in a log (the last one). `None` when there is none.
///
/// One log can contain several boots (the automatic reset after flashing,
/// then RST), so the last one, closest to the trace, is taken. The host's
/// `run --trace` has none.
#[must_use]
pub fn firmware_identity(bytes: &[u8]) -> Option<String> {
    let prefix = wasmicon_port::identity::PREFIX.as_bytes();
    bytes
        .split(|b| *b == b'\n')
        .rev()
        .map(|l| {
            l.iter()
                .copied()
                .filter(|b| *b != b'\r' && *b != 0)
                .collect::<Vec<u8>>()
        })
        .find(|l| l.starts_with(prefix))
        .map(|l| String::from_utf8_lossy(&l).into_owned())
}

/// The words of a firmware identity line that the CLI acts on
/// (`identity::describe`): the one place that reads them, for `monitor`
/// and `trace`. `verify/diff-traces.sh` matches ` trace=off` on its own, in
/// `sh`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IdLine<'a> {
    /// The board profile, the first word.
    pub profile: &'a str,
    /// The build name (`fw=`): a release, a local build's name, or
    /// `<package version>+dev` for a build by hand.
    pub fw: Option<&'a str>,
    /// `trace=off`: built without the trace (docs/decisions.md A-20).
    pub trace_off: bool,
    /// ` jit`: built with the JIT tier.
    pub jit: bool,
}

impl<'a> IdLine<'a> {
    /// Reads `line`, which must start with `identity::PREFIX`.
    #[must_use]
    pub fn parse(line: &'a str) -> Option<Self> {
        let mut words = line
            .strip_prefix(wasmicon_port::identity::PREFIX)?
            .split(' ');
        let mut id = IdLine {
            profile: words.next().filter(|w| !w.is_empty())?,
            fw: None,
            trace_off: false,
            jit: false,
        };
        for w in words {
            if let Some(v) = w.strip_prefix("fw=") {
                id.fw = Some(v);
            }
            id.trace_off |= w == "trace=off";
            id.jit |= w == "jit";
        }
        Some(id)
    }
}

/// Warns when the two logs name different firmware (the verdict is unchanged).
fn warn_on_firmware_mismatch(opts: &Options) -> Result<()> {
    let ida = firmware_identity(&std::fs::read(&opts.a)?);
    let idb = firmware_identity(&std::fs::read(&opts.b)?);
    ui::record("firmware_a", &ida);
    ui::record("firmware_b", &idb);
    if let (Some(x), Some(y)) = (&ida, &idb)
        && x != y
    {
        ui::errln!(
            "{} the two logs come from different firmware (a possible cause of trace \
             differences)",
            ui::warn("warning:")
        );
        // The id lines as the boards sent them (`ui::data_err`).
        ui::data_err(format_args!("    {}  {x}\n", short(&opts.a)));
        ui::data_err(format_args!("    {}  {y}\n", short(&opts.b)));
    }
    Ok(())
}

/// Detail lines show only the file name (the full path is in the heading).
fn short(p: &Path) -> String {
    p.file_name()
        .unwrap_or(p.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn at(t: &Trace, i: usize) -> String {
    t.lines.get(i).map_or_else(
        || "(ends here)".to_string(),
        |l| String::from_utf8_lossy(l).into_owned(),
    )
}

/// Reads and normalizes. A capture whose identity line says `trace=off` is
/// an error, and so is one with zero trace lines.
///
/// `trace=off` is checked first, whatever lines are left: such a build
/// copies the guest's console bytes to UART0 (docs/decisions.md A-21), and a
/// guest line that starts with `> ` would otherwise pass for a trace line,
/// so two such captures could compare as a match.
fn read(path: &Path) -> Result<Trace> {
    let bytes = std::fs::read(path).with_context(|| format!("cannot read `{}`", path.display()))?;
    let t = normalize(&bytes);
    {
        // The firmware says why there is no trace: a build without it, the
        // default one (docs/decisions.md A-20).
        let identity = firmware_identity(&bytes);
        if let Some(id) = identity
            .as_deref()
            .and_then(IdLine::parse)
            .filter(|id| id.trace_off)
        {
            let fix = match crate::pack::resolve_board(id.profile) {
                Ok(p) => crate::fw::trace_fix(
                    p,
                    id.fw.and_then(crate::fw::installed_release),
                    id.jit,
                    false,
                ),
                Err(_) => "flash a firmware built with the trace (`--variant trace` of \
                           `wasmicon fw install`, or a port built with `--features trace`)"
                    .to_string(),
            };
            bail!(
                "no trace in `{}`: its firmware says `trace=off`, a build without the trace\n  \
                 (the default build). To capture one, {fix}",
                path.display()
            );
        }
    }
    if t.lines.is_empty() {
        bail!(
            "no trace line found in `{}`.\n  \
             Lines starting with '> ' / '< ' (docs/abi-spec.md §9) are required. Check that\n  \
             the capture was not cut short and that no timestamp prefixes each line",
            path.display()
        );
    }
    Ok(t)
}

/// The result line that follows each call line `is_call` picks, in trace
/// order (docs/abi-spec.md §9: a call line, then its result). The line
/// after a call is its result whatever it holds, so it is never itself
/// taken as a call; a call on the last line has no result and ends the list.
fn call_results<'a>(
    t: &'a Trace,
    is_call: impl Fn(&[u8]) -> bool + 'a,
) -> impl Iterator<Item = &'a [u8]> + 'a {
    let mut lines = t.lines.iter();
    core::iter::from_fn(move || {
        loop {
            let line = lines.next()?;
            if is_call(line) {
                return lines.next().map(Vec::as_slice);
            }
        }
    })
}

/// Extracts the bytes received by each I2C read, in trace order.
///
/// Picks the `data=0x...` of the result line that follows each `i2c.read` /
/// `i2c.write-read` call line (docs/abi-spec.md §9). The host consumes one
/// replay line per read (`ports/host/src/hal.rs`), so the same order is the
/// replay as is. A failed read (non-zero status) is skipped, since the host
/// does not consume a line for it either.
///
/// # Errors
/// When a read longer than 32 bytes was folded into a CRC (the original
/// bytes are not in the trace).
pub fn i2c_reads(t: &Trace) -> Result<Vec<Vec<u8>>> {
    let mut out = Vec::new();
    let is_read = |line: &[u8]| {
        line.starts_with(b"> wasmicon:hal/i2c@")
            && (contains(line, b"/[method]bus.read(")
                || contains(line, b"/[method]bus.write-read("))
    };
    for result in call_results(t, is_read) {
        if !result.starts_with(b"< 0 ") {
            continue;
        }
        match read_data(result) {
            Ok(bytes) => out.push(bytes),
            Err(DataFault::Missing) => bail!(
                "a read result has no data=: {}\n  \
                 check whether the trace came from firmware that predates data=",
                String::from_utf8_lossy(result)
            ),
            Err(DataFault::Incomplete) => bail!(
                "the read's bytes are not fully recorded (reads over 32 bytes are folded into \
                 a CRC): {}",
                String::from_utf8_lossy(result)
            ),
        }
    }
    Ok(out)
}

/// Extracts the points of each touch read, in trace order.
///
/// Picks the `data=0x...` of the result line that follows each
/// `touch.panel.read` call line (docs/abi-spec.md §9): 4 bytes per point, x
/// then y, high byte first. The mock consumes one script line per successful
/// read (`ports/host/src/hal.rs`). A failed read is skipped: the mock never
/// fails one, so a trace with a failed read does not replay exactly.
///
/// # Errors
/// When a successful read has no complete `data=`. A port returns at most 8
/// points, 32 bytes, so a CRC-folded result means the trace is broken.
pub fn touch_reads(t: &Trace) -> Result<Vec<Vec<(u16, u16)>>> {
    let mut out = Vec::new();
    let is_read = |line: &[u8]| {
        line.starts_with(b"> wasmicon:device/touch@") && contains(line, b"/[method]panel.read(")
    };
    for result in call_results(t, is_read) {
        if !result.starts_with(b"< 0 ") {
            continue;
        }
        let Some(bytes) = read_data(result).ok().filter(|b| b.len() % 4 == 0) else {
            bail!(
                "a touch read result is not 4 bytes per point: {}",
                String::from_utf8_lossy(result)
            );
        };
        let points = bytes
            .chunks(4)
            .map(|p| {
                (
                    u16::from_be_bytes([p[0], p[1]]),
                    u16::from_be_bytes([p[2], p[3]]),
                )
            })
            .collect();
        out.push(points);
    }
    Ok(out)
}

/// Extracts the result of each UART read, in trace order, as the replay
/// lines the host mock answers with (`UartReply`).
///
/// Picks the result line that follows each `uart.port.read` call line
/// (docs/abi-spec.md §9): the `data=0x...` of a success, or `timeout` / `io`.
/// The host mock consumes one replay line per read that reaches the board
/// (`ports/host/src/hal.rs`); any other failure (a bad handle or length) is
/// refused before the board and skipped here, as the host refuses it too.
///
/// # Errors
/// When a successful read has no complete `data=` (a read is at most 32
/// bytes, so a CRC-folded result means the trace is broken).
pub fn uart_reads(t: &Trace) -> Result<Vec<UartReply>> {
    reads_of(t, "uart", |line| {
        line.starts_with(b"> wasmicon:hal/uart@") && contains(line, b"/[method]port.read(")
    })
}

/// Extracts the result of each `console.read`, in trace order, as
/// `uart_reads` does for the UART (the console never reports `io`).
///
/// # Errors
/// As `uart_reads`.
pub fn console_reads(t: &Trace) -> Result<Vec<UartReply>> {
    reads_of(t, "console", |line| {
        line.starts_with(b"> wasmicon:hal/console@") && contains(line, b"/read(")
    })
}

/// The reads of the calls `is_read` picks, as replay lines.
fn reads_of(t: &Trace, what: &str, is_read: impl Fn(&[u8]) -> bool) -> Result<Vec<UartReply>> {
    let timeout = format!(
        "< {}",
        wasmicon_core::generated::ErrorCode::Timeout.status()
    );
    let io = format!("< {}", wasmicon_core::generated::ErrorCode::Io.status());
    let mut out = Vec::new();
    for result in call_results(t, is_read) {
        if result == timeout.as_bytes() {
            out.push(UartReply::Timeout);
            continue;
        }
        if result == io.as_bytes() {
            out.push(UartReply::Io);
            continue;
        }
        if !result.starts_with(b"< 0 ") {
            continue;
        }
        let Some(bytes) = read_data(result).ok().filter(|b| !b.is_empty()) else {
            bail!(
                "a {what} read result does not carry its bytes in full: {}",
                String::from_utf8_lossy(result)
            );
        };
        out.push(UartReply::Bytes(bytes));
    }
    Ok(out)
}

/// The form `run --uart-replay` reads (one line per read: hex bytes
/// separated by spaces, `timeout` or `io`).
#[must_use]
pub fn format_uart_replay(reads: &[UartReply], source: &str) -> String {
    let mut s = format!("# UART reads extracted from {source} by wasmicon trace replay --uart.\n");
    s.push_str(
        "# One line per uart read: the bytes in hex separated by spaces, `timeout` or `io`.\n",
    );
    for r in reads {
        match r {
            UartReply::Bytes(b) => {
                let line: Vec<String> = b.iter().map(|b| format!("{b:02x}")).collect();
                s.push_str(&line.join(" "));
            }
            UartReply::Timeout => s.push_str("timeout"),
            UartReply::Io => s.push_str("io"),
        }
        s.push('\n');
    }
    s
}

/// The form `run --console-replay` reads: the UART form without `io`.
#[must_use]
pub fn format_console_replay(reads: &[UartReply], source: &str) -> String {
    let mut s =
        format!("# Console reads extracted from {source} by wasmicon trace replay --console.\n");
    s.push_str(
        "# One line per console read: the bytes in hex separated by spaces, or `timeout`.\n",
    );
    for r in reads {
        match r {
            UartReply::Bytes(b) => {
                let line: Vec<String> = b.iter().map(|b| format!("{b:02x}")).collect();
                s.push_str(&line.join(" "));
            }
            UartReply::Timeout | UartReply::Io => s.push_str("timeout"),
        }
        s.push('\n');
    }
    s
}

/// The form `run --touch-script` reads (one line per read: `-`, or `x,y`
/// points separated by spaces).
#[must_use]
pub fn format_touch_script(reads: &[Vec<(u16, u16)>], source: &str) -> String {
    let mut s =
        format!("# Touch reads extracted from {source} by wasmicon trace replay --touch.\n");
    s.push_str("# One line per touch read: `-` for no touch, or x,y points in display pixels.\n");
    for r in reads {
        if r.is_empty() {
            s.push('-');
        } else {
            let line: Vec<String> = r.iter().map(|(x, y)| format!("{x},{y}")).collect();
            s.push_str(&line.join(" "));
        }
        s.push('\n');
    }
    s
}

/// The form `run --i2c-replay` reads (one line per read, hex bytes separated
/// by spaces).
#[must_use]
pub fn format_replay(reads: &[Vec<u8>], source: &str) -> String {
    let mut s = format!("# I2C responses extracted from {source} by wasmicon trace replay.\n");
    s.push_str("# One line per i2c read: the bytes to return, in hex, separated by spaces.\n");
    for r in reads {
        let line: Vec<String> = r.iter().map(|b| format!("{b:02x}")).collect();
        s.push_str(&line.join(" "));
        s.push('\n');
    }
    s
}

/// Writes the replay extracted from a trace.
///
/// # Errors
/// When a file cannot be read or written, the log has no trace line, it
/// lost lines (`! dropped`), or it has no successful read.
pub fn replay(opts: &ReplayOptions) -> Result<bool> {
    let kind = if opts.uart {
        "uart"
    } else if opts.console {
        "console"
    } else if opts.touch {
        "touch"
    } else {
        "i2c"
    };
    ui::record("log", &opts.log);
    ui::record("kind", kind);
    ui::record("out", &opts.out);
    let t = read(&opts.log)?;
    // A capture with dropped lines may have lost reads: replayed, every read
    // after the gap would return the wrong bytes.
    if let Some(&(k, n)) = t.dropped.first() {
        bail!(
            "`{}` is missing {n} lines before trace line {k} (`! dropped`, docs/abi-spec.md §9), \
             so reads may be missing too; capture again from the reset (wasmicon monitor --board <board>)",
            opts.log.display()
        );
    }
    if opts.uart {
        let reads = uart_reads(&t)?;
        if reads.is_empty() {
            bail!("no uart read in `{}`", opts.log.display());
        }
        let text = format_uart_replay(&reads, &short(&opts.log));
        return write_replay(opts.out.as_deref(), &text, reads.len());
    }
    if opts.console {
        let reads = console_reads(&t)?;
        if reads.is_empty() {
            bail!("no console read in `{}`", opts.log.display());
        }
        let text = format_console_replay(&reads, &short(&opts.log));
        return write_replay(opts.out.as_deref(), &text, reads.len());
    }
    if opts.touch {
        let reads = touch_reads(&t)?;
        if reads.is_empty() {
            bail!("no touch read in `{}`", opts.log.display());
        }
        let text = format_touch_script(&reads, &short(&opts.log));
        return write_replay(opts.out.as_deref(), &text, reads.len());
    }
    let reads = i2c_reads(&t)?;
    // Zero reads never become an empty replay silently. Run on the host, it
    // would mean "no sensor" and a capture failure would show up as a
    // different symptom.
    if reads.is_empty() {
        bail!("no successful I2C read in `{}`", opts.log.display());
    }
    let text = format_replay(&reads, &short(&opts.log));
    write_replay(opts.out.as_deref(), &text, reads.len())
}

fn write_replay(out: Option<&Path>, text: &str, reads: usize) -> Result<bool> {
    ui::record("reads", &reads);
    match out {
        Some(p) => {
            std::fs::write(p, text).with_context(|| format!("cannot write `{}`", p.display()))?;
            ui::errln!("wrote {reads} reads to {}", ui::em(p.display()));
        }
        // Data: a replay file a person or a tool reads back. Short, so it
        // stays on stderr with `--json` as well.
        None => {
            ui::record("replay", text);
            ui::data(format_args!("{text}"));
        }
    }
    Ok(true)
}

/// Why a read's result line does not give its bytes (`read_data`).
#[derive(Debug, PartialEq, Eq)]
enum DataFault {
    /// No `data=0x` at all.
    Missing,
    /// An odd number of hex digits, or a read over 32 bytes folded into a
    /// CRC (`..len=`): the bytes are not all in the trace.
    Incomplete,
}

/// The bytes of a read's result line: the hex digits after `data=0x`
/// (docs/abi-spec.md §9), which may be none.
fn read_data(result: &[u8]) -> std::result::Result<Vec<u8>, DataFault> {
    let hex = after(result, b"data=0x").ok_or(DataFault::Missing)?;
    let digits = hex.iter().take_while(|b| b.is_ascii_hexdigit()).count();
    if digits % 2 != 0 || after(result, b"..len=").is_some() {
        return Err(DataFault::Incomplete);
    }
    let nibble = |b: u8| (b as char).to_digit(16).unwrap_or(0) as u8;
    Ok(hex[..digits]
        .chunks(2)
        .map(|p| nibble(p[0]) << 4 | nibble(p[1]))
        .collect())
}

/// Whether `needle` occurs in `hay`.
pub(crate) fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// Everything after `needle` up to the end of the line.
fn after<'a>(hay: &'a [u8], needle: &[u8]) -> Option<&'a [u8]> {
    hay.windows(needle.len())
        .position(|w| w == needle)
        .map(|i| &hay[i + needle.len()..])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Converts to text for easier comparison (tests only).
    fn text(t: &Trace) -> Vec<String> {
        t.lines
            .iter()
            .map(|l| String::from_utf8_lossy(l).into_owned())
            .collect()
    }

    #[test]
    fn drops_banners_and_guest_logs() {
        let raw = b"wasmicon rp2040\n[info] blink start\n> a/b(1)\n< 0 [1]\n";
        assert_eq!(text(&normalize(raw)), ["> a/b(1)", "< 0 [1]"]);
    }

    #[test]
    fn line_noise_is_not_folded_into_one_character() {
        // Two captures that differ in a non-UTF-8 byte must not match. As
        // Strings both would become U+FFFD and compare equal.
        let a = normalize(b"> a/b(1)\xff\n< 0 [1]\n");
        let b = normalize(b"> a/b(1)\xfe\n< 0 [1]\n");
        assert_eq!(a.lines.len(), 2);
        assert_eq!(first_divergence(&a, &b), Some(0), "differs on line 1");
    }

    #[test]
    fn drops_cr_and_nul() {
        // A board's serial port emits NUL (docs/verification-report.md §8).
        let raw = b"wasmicon esp32s3\r\n\0\0[info] x\r\n\0> a/b(1)\r\n< 0 [1]\r\n";
        assert_eq!(text(&normalize(raw)), ["> a/b(1)", "< 0 [1]"]);
    }

    #[test]
    fn finds_the_first_divergence() {
        let a = normalize(b"> x\n< 0\n> y\n");
        let b = normalize(b"> x\n< 0\n> z\n");
        assert_eq!(first_divergence(&a, &b), Some(2));
        assert_eq!(first_divergence(&a, &a), None);
    }

    #[test]
    fn a_shorter_trace_diverges_at_its_end() {
        let a = normalize(b"> x\n< 0\n> y\n");
        let b = normalize(b"> x\n< 0\n");
        assert_eq!(first_divergence(&a, &b), Some(2));
    }

    #[test]
    fn extracts_i2c_reads_in_order() {
        let t = normalize(
            b"> wasmicon:hal/i2c@0.1.0/[method]bus.write(1, 68, 0xfd)\n< 0\n\
              > wasmicon:hal/i2c@0.1.0/[method]bus.read(1, 68, 6)\n< 0 [len=6 data=0x6421e074e970]\n\
              > wasmicon:hal/i2c@0.1.0/[method]bus.read(1, 68, 2)\n< 3\n\
              > wasmicon:hal/i2c@0.1.0/[method]bus.write-read(1, 68, 0x89, 2)\n< 0 [len=2 data=0xabcd]\n",
        );
        let reads = i2c_reads(&t).expect("parses");
        // The failed read (< 3) is skipped; the host does not consume a
        // line for it either.
        assert_eq!(
            reads,
            [vec![0x64, 0x21, 0xe0, 0x74, 0xe9, 0x70], vec![0xab, 0xcd]]
        );
        assert_eq!(
            format_replay(&reads, "x.log")
                .lines()
                .filter(|l| !l.starts_with('#'))
                .collect::<Vec<_>>(),
            ["64 21 e0 74 e9 70", "ab cd"]
        );
    }

    #[test]
    fn extracts_uart_reads_in_order() {
        let t = normalize(
            b"> wasmicon:hal/uart@0.1.0/[static]port.open(1, 115200, 0, 0)\n< 0 [1]\n\
              > wasmicon:hal/uart@0.1.0/[method]port.write(1, 0x68656c6c6f)\n< 0\n\
              > wasmicon:hal/uart@0.1.0/[method]port.read(1, 5, 100)\n< 0 [len=5 data=0x68656c6c6f]\n\
              > wasmicon:hal/uart@0.1.0/[method]port.read(1, 1, 0)\n< 4\n\
              > wasmicon:hal/uart@0.1.0/[method]port.read(1, 0, 0)\n< 1\n\
              > wasmicon:hal/uart@0.1.0/[method]port.read(1, 2, 10)\n< 6\n\
              > wasmicon:hal/i2c@0.1.0/[method]bus.read(1, 68, 2)\n< 0 [len=2 data=0xabcd]\n",
        );
        let reads = uart_reads(&t).expect("parses");
        // The read refused for its length (< 1) never reached the board,
        // and the I2C read is not a UART read.
        assert_eq!(
            reads,
            [
                UartReply::Bytes(b"hello".to_vec()),
                UartReply::Timeout,
                UartReply::Io
            ]
        );
        assert_eq!(
            format_uart_replay(&reads, "x.log")
                .lines()
                .filter(|l| !l.starts_with('#'))
                .collect::<Vec<_>>(),
            ["68 65 6c 6c 6f", "timeout", "io"]
        );
        // And the host reads that form back.
        let back =
            wasmicon_host::parse_uart_replay(&format_uart_replay(&reads, "x.log")).expect("parses");
        assert_eq!(
            back,
            [
                UartReply::Bytes(b"hello".to_vec()),
                UartReply::Timeout,
                UartReply::Io
            ]
        );
    }

    #[test]
    fn a_folded_uart_read_is_an_error() {
        let t = normalize(
            b"> wasmicon:hal/uart@0.1.0/[method]port.read(1, 40, 0)\n\
              < 0 [len=40 data=0x00112233445566778899aabbccddeeff..len=40 crc32=01234567]\n",
        );
        assert!(uart_reads(&t).is_err());
    }

    #[test]
    fn a_trace_without_data_is_an_error() {
        // A trace from firmware that predates data=. Never silently empty.
        let t = normalize(b"> wasmicon:hal/i2c@0.1.0/[method]bus.read(1, 68, 6)\n< 0 [len=6]\n");
        assert!(i2c_reads(&t).is_err());
    }

    #[test]
    fn read_data_tells_missing_from_incomplete() {
        assert_eq!(read_data(b"< 0 [len=2 data=0xAbcd]"), Ok(vec![0xab, 0xcd]));
        assert_eq!(read_data(b"< 0 [len=0 data=0x]"), Ok(vec![]));
        assert_eq!(read_data(b"< 0 [len=2]"), Err(DataFault::Missing));
        assert_eq!(read_data(b"< 0 [data=0xabc]"), Err(DataFault::Incomplete));
        assert_eq!(
            read_data(b"< 0 [len=40 data=0x0011..len=40 crc32=01234567]"),
            Err(DataFault::Incomplete)
        );
    }

    #[test]
    fn a_folded_read_is_an_error() {
        let t = normalize(
            b"> wasmicon:hal/i2c@0.1.0/[method]bus.read(1, 68, 40)\n\
              < 0 [len=40 data=0x00112233445566778899aabbccddeeff..len=40 crc32=01234567]\n",
        );
        assert!(i2c_reads(&t).is_err());
    }

    #[test]
    fn the_identity_line_gives_the_words_the_cli_acts_on() {
        let id = IdLine::parse(
            "wasmicon id esp32s3-psram fw=0.3.1+local.1a2b git=x abi=wasmicon:hal@0.1.0 \
             trace=off jit pages=112",
        )
        .expect("an identity line");
        assert_eq!(
            id,
            IdLine {
                profile: "esp32s3-psram",
                fw: Some("0.3.1+local.1a2b"),
                trace_off: true,
                jit: true,
            }
        );
        let id = IdLine::parse("wasmicon id rp2350 fw=0.1.0 trace=on pages=4").expect("parsed");
        assert!(!id.trace_off && !id.jit);
        // `trace=off` inside another word, or a line that is not the
        // identity, says nothing.
        assert!(
            !IdLine::parse("wasmicon id rp2350 x=trace=off")
                .expect("parsed")
                .trace_off
        );
        assert_eq!(IdLine::parse("[info] wasmicon id rp2350 trace=off"), None);
        assert_eq!(IdLine::parse("wasmicon id "), None);
    }

    #[test]
    fn the_last_firmware_identity_is_taken() {
        // A log with two boots: the automatic reset after flashing, then RST.
        let log = b"wasmicon esp32s3\r\nwasmicon id esp32s3 fw=0.1.0 git=aaaaaaa\r\n\0\
                    wasmicon esp32s3\r\nwasmicon id esp32s3 fw=0.1.0 git=bbbbbbb-dirty\r\n> a/b(1)\r\n";
        assert_eq!(
            firmware_identity(log).as_deref(),
            Some("wasmicon id esp32s3 fw=0.1.0 git=bbbbbbb-dirty")
        );
        // The host's run --trace has no identity.
        assert_eq!(firmware_identity(b"> a/b(1)\n< 0\n"), None);
    }
}
