//! `wasmicon monitor`: opens the serial port and captures the trace
//! (docs/app-workflow.md §4.2).
//!
//! Three things go wrong in this procedure. All three happened on hardware
//! (docs/verification-report.md §9), so they are contained here.
//!
//! 1. Apply `stty` while the port is open. On macOS, `stty -f` opens the
//!    device, configures it and closes it, so the settings do not persist
//!    (the next open is back at 9600). One capture came out as pure noise
//!    that way. Open the port first and keep the handle while applying it.
//! 2. Apply it before the data starts. Configuring while bytes flow mixes up
//!    the lines and drops bytes. So `monitor` opens and configures first and
//!    the caller resets the board afterwards (`deploy --monitor` does it in
//!    that order).
//! 3. Treat the data as bytes. NUL and line noise arrive at the moment of
//!    reset. Converting to `String` mangles non-UTF-8 bytes, so a line is a
//!    `Vec<u8>` (same reason as in `trace`).
//!
//! The capture ends on silence. When the app returns from `run`, the firmware
//! parks and nothing more arrives, so "N seconds without data" is the natural
//! end. Waiting for Ctrl-C alone cannot be automated.
//!
//! `monitor` stamps nothing on the capture. The record of origin is the
//! `wasmicon id ...` line the firmware prints after its banner
//! (docs/app-workflow.md §3.8); `trace diff` warns when two logs disagree
//! on it.

use crate::ui;
use anyhow::{Context, Result, bail};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use wasmicon_port::profile::{Flasher, Profile};

use wasmicon_port::tier;

/// Default baud rate: UART0's in every port.
pub const DEFAULT_BAUD: u32 = wasmicon_port::serial::UART_BAUD;

/// Default silence that ends the capture.
pub const DEFAULT_IDLE: Duration = Duration::from_secs(3);

pub struct Options {
    /// `--port`. `None` picks from `/dev/cu.usb*`.
    pub port: Option<PathBuf>,
    pub baud: u32,
    /// `-o`. Also written to this file, besides stdout.
    pub out: Option<PathBuf>,
    /// Silence that ends the capture. `None` never ends (stop with Ctrl-C).
    pub idle: Option<Duration>,
    /// Overall limit. `None` = none.
    pub timeout: Option<Duration>,
    /// Where the capture comes from: what `report` suspects when it is
    /// empty, and whether a `trace=off` identity line ends it
    /// (`Source::stops_without_trace`).
    pub source: Source,
}

/// Result of a capture.
pub struct Stats {
    pub bytes: usize,
    /// Lines starting with `>` / `<` (trace lines, docs/abi-spec.md §9).
    pub trace_lines: usize,
    /// The firmware said it has no JIT tier for an app that asks for one
    /// (`tier::NOT_BUILT_IN`, docs/decisions.md A-14).
    pub no_jit: bool,
    /// `! dropped <n>` lines: the port dropped lines while no reader kept up
    /// (docs/abi-spec.md §9), so the capture is not the whole trace.
    pub dropped: usize,
    /// The firmware's identity line, when it says `trace=off`: a build
    /// without the trace, the default one (docs/decisions.md A-20).
    pub trace_off: Option<String>,
    /// Why it stopped.
    pub stopped: Stopped,
}

#[derive(PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stopped {
    /// Silence (the app finished and the firmware parked).
    Idle,
    /// The overall limit was reached.
    Timeout,
    /// The other end closed (USB unplugged).
    Closed,
    /// The firmware said `trace=off` (`Source::stops_without_trace`).
    NoTrace,
}

impl Stopped {
    #[must_use]
    pub fn reason(&self) -> &'static str {
        match self {
            Stopped::Idle => "went silent",
            Stopped::Timeout => "hit the time limit",
            Stopped::Closed => "port closed (USB unplugged)",
            Stopped::NoTrace => "stopped at the identity line",
        }
    }
}

/// An open serial port, after `stty` has been applied.
pub struct Session {
    port: PathBuf,
    file: std::fs::File,
}

impl Session {
    #[must_use]
    pub fn port(&self) -> &Path {
        &self.port
    }

    /// The open port, for `console`, which reads it with timeouts.
    #[cfg(feature = "host")]
    pub(crate) fn into_file(self) -> std::fs::File {
        self.file
    }
}

/// A serial port and, for a USB one, who is behind it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortInfo {
    pub path: PathBuf,
    pub usb: Option<Usb>,
}

/// The USB identity of a serial port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Usb {
    pub vid: u16,
    pub pid: u16,
    pub product: Option<String>,
    /// The USB serial number; the firmware's is the chip id.
    pub serial: Option<String>,
    /// The interface the tty belongs to. macOS reports the CDC data
    /// interface, Linux the communication interface before it.
    pub interface: Option<u8>,
}

/// What a port of the wasmicon firmware's own USB device is
/// (docs/decisions.md A-11, A-12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Own {
    /// The console: the guest `log` and the firmware's lines, no trace.
    Console,
    /// The control channel of docs/app-workflow.md §3.6.
    Control,
}

/// Raspberry Pi's VID, which the firmware uses for now (docs/decisions.md
/// A-12). The PID is temporary, so the product string decides.
pub const OWN_VID: u16 = 0x2E8A;

/// The start of the firmware's product string (`wasmicon rp2350`).
pub(crate) const OWN_PRODUCT: &str = "wasmicon ";

/// The ESP chips' USB-Serial-JTAG: Espressif's fixed identity, which the
/// firmware cannot change. Its CDC pair is the board's console on the ESP
/// ports (docs/decisions.md A-18); it matches any ESP board, since that is
/// the board's only console.
const USB_SERIAL_JTAG: (u16, u16) = (0x303A, 0x1001);

impl PortInfo {
    /// Which port of the firmware's own USB device this is, if it is one.
    /// The console is the first CDC pair (interfaces 0 and 1), the control
    /// channel the second (2 and 3); the tty hangs off a different one of the
    /// pair on macOS and Linux.
    #[must_use]
    pub fn own(&self) -> Option<Own> {
        let usb = self.usb.as_ref()?;
        if self.is_usb_serial_jtag() {
            return matches!(usb.interface?, 0 | 1).then_some(Own::Console);
        }
        let ours = usb.vid == OWN_VID
            && usb
                .product
                .as_deref()
                .is_some_and(|p| p.starts_with(OWN_PRODUCT));
        match (ours, usb.interface?) {
            (true, 0 | 1) => Some(Own::Console),
            (true, 2 | 3) => Some(Own::Control),
            _ => None,
        }
    }

    /// An ESP chip's USB-Serial-JTAG. Its DTR and RTS reset the chip and pick
    /// download mode, so nothing may toggle them on this port.
    #[must_use]
    pub fn is_usb_serial_jtag(&self) -> bool {
        self.usb
            .as_ref()
            .is_some_and(|u| (u.vid, u.pid) == USB_SERIAL_JTAG)
    }

    /// The path and who is behind it, for a list of candidates.
    #[must_use]
    pub fn describe(&self) -> String {
        let path = self.path.display();
        let Some(usb) = &self.usb else {
            return path.to_string();
        };
        let who = usb.product.as_deref().unwrap_or("unknown device");
        let role = match self.own() {
            Some(Own::Console) => " console",
            Some(Own::Control) => " control",
            None => "",
        };
        format!("{path}  {who}{role} ({:04x}:{:04x})", usb.vid, usb.pid)
    }
}

/// Lists the candidate serial ports.
///
/// Not hard-coded to `usbserial`: the name depends on the bridge chip (the
/// ESP32-S3 at hand has a CH343 and shows up as `usbmodem`;
/// docs/TODO.md §1.1).
#[must_use]
pub fn ports() -> Vec<PortInfo> {
    let Ok(found) = serialport::available_ports() else {
        return Vec::new();
    };
    let mut found: Vec<PortInfo> = found
        .into_iter()
        .filter(|p| {
            let name = Path::new(&p.port_name)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            PREFIXES.iter().any(|prefix| name.starts_with(prefix))
        })
        .map(|p| PortInfo {
            path: PathBuf::from(&p.port_name),
            usb: match p.port_type {
                serialport::SerialPortType::UsbPort(u) => Some(Usb {
                    vid: u.vid,
                    pid: u.pid,
                    product: u.product,
                    serial: u.serial_number,
                    interface: u.interface,
                }),
                _ => None,
            },
        })
        .collect();
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

/// Prefixes of port names.
///
/// Not macOS only. `open` has a branch for Linux's `stty -F`, and with only
/// `cu.usb` here Linux would find zero candidates and blame the wiring
/// ("plug in a USB-serial adapter"); there the names are `ttyUSB*` /
/// `ttyACM*`.
const PREFIXES: &[&str] = &["cu.usb", "ttyUSB", "ttyACM"];

/// Decides which port carries the trace.
///
/// The firmware's own USB ports never do: the trace stays on UART0
/// (docs/TODO.md §5-11), so they are left out before counting. One candidate
/// left is used as is. With several and no explicit choice, none is picked
/// (opening the wrong port silently produces "nothing comes out" and sends
/// people to check the wiring).
///
/// # Errors
/// When there is no candidate, or several and no explicit choice.
pub fn choose(candidates: &[PortInfo], explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(p) = explicit {
        return Ok(p.to_path_buf());
    }
    let uart: Vec<&PortInfo> = candidates.iter().filter(|p| p.own().is_none()).collect();
    match uart.as_slice() {
        // An ESP board on its own USB: its firmware traces over RTT, so
        // "connect an adapter" would send people to the wiring for nothing.
        [] if !candidates.is_empty() && candidates.iter().all(PortInfo::is_usb_serial_jtag) => {
            bail!(
                "no USB-serial adapter found; only an ESP board's own USB-Serial-JTAG:\n  {}\n  \
                 read the trace over RTT with `wasmicon monitor --board <board>`,\n  \
                 and the log and the firmware's lines with `wasmicon monitor --console`;\n  \
                 UART0 (a `trace-uart` build) needs an adapter on the board's TX",
                list(candidates)
            )
        }
        [] if candidates.iter().any(|p| p.own() == Some(Own::Console)) => bail!(
            "no USB-serial adapter found; only the board's own USB ports:\n  {}\n  \
             the trace goes out on UART0 only. Connect an adapter to the board's TX;\n  \
             the board's USB console carries the log and the firmware's lines, not the trace",
            list(candidates)
        ),
        [] => bail!(
            "no serial port found (no /dev/cu.usb*).\n  \
             plug in a USB-serial adapter and connect the board's TX"
        ),
        [one] => Ok(one.path.clone()),
        many => bail!(
            "{} serial ports found; pick one with --port:\n  {}",
            many.len(),
            list(many.iter().copied())
        ),
    }
}

/// Picks the port espflash writes through when none is named: a USB-serial
/// bridge or an ESP chip's own USB-Serial-JTAG, never a Pico's console.
///
/// # Errors
/// When there is none, or several.
pub fn choose_flash(candidates: &[PortInfo]) -> Result<PathBuf> {
    let flash: Vec<&PortInfo> = candidates
        .iter()
        .filter(|p| p.own().is_none() || p.is_usb_serial_jtag())
        .collect();
    match flash.as_slice() {
        [] => bail!("no serial port to flash through found (no /dev/cu.usb*)"),
        [one] => Ok(one.path.clone()),
        many => bail!(
            "{} serial ports found; pick one with --port:\n  {}",
            many.len(),
            list(many.iter().copied())
        ),
    }
}

/// One port per line, with who is behind it.
fn list<'a>(ports: impl IntoIterator<Item = &'a PortInfo>) -> String {
    let lines: Vec<String> = ports.into_iter().map(PortInfo::describe).collect();
    lines.join("\n  ")
}

/// Opens the port and sets the baud rate.
///
/// The order matters: open first, then apply `stty` while holding the handle
/// (closing resets the settings; item 1 in the module docs).
///
/// # Errors
/// When the port cannot be opened, or `stty` is missing or fails.
pub fn open(port: &Path, baud: u32) -> Result<Session> {
    open_for(port, baud, false)
}

/// As `open`, but for writing too when `write` (`monitor --console` sending
/// what is typed): a descriptor opened read-only refuses every write.
///
/// # Errors
/// As `open`.
pub fn open_for(port: &Path, baud: u32, write: bool) -> Result<Session> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(write)
        .open(port)
        .with_context(|| format!("cannot open `{}`", port.display()))?;

    // The handle stays open here. `stty` is applied to the same device.
    let flag = if cfg!(target_os = "linux") {
        "-F"
    } else {
        "-f"
    };
    let status = Command::new("stty")
        .args([
            flag,
            &port.to_string_lossy(),
            &baud.to_string(),
            "raw",
            "-echo",
        ])
        .status()
        .context("cannot start stty")?;
    if !status.success() {
        bail!("cannot set `{}` to {baud} baud", port.display());
    }
    Ok(Session {
        port: port.to_path_buf(),
        file,
    })
}

/// Reads continuously and forwards to `sink`.
///
/// Lines are kept as bytes (item 3 in the module docs). Only lines starting
/// with `>` / `<` are counted.
///
/// # Errors
/// When writing fails.
pub fn stream<R: Read + Send + 'static>(
    src: R,
    sink: &mut dyn Write,
    idle: Option<Duration>,
    timeout: Option<Duration>,
) -> Result<Stats> {
    stream_with(src, sink, idle, timeout, Source::Uart)
}

/// `stream` for a capture from `source`: it ends as soon as the firmware's
/// identity line says `trace=off` when the source stops there
/// (`Source::stops_without_trace`), and otherwise says it at once.
///
/// # Errors
/// When writing fails.
pub fn stream_with<R: Read + Send + 'static>(
    src: R,
    sink: &mut dyn Write,
    idle: Option<Duration>,
    timeout: Option<Duration>,
    source: Source,
) -> Result<Stats> {
    // Reading happens on another thread and arrives through a channel so
    // that it can be timed (a serial read blocks, so a timer alone cannot
    // break out of it).
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut src = src;
        let mut buf = [0u8; 4096];
        loop {
            match src.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    });

    let started = Instant::now();
    let mut bytes = 0usize;
    let mut trace_lines = 0usize;
    let mut no_jit = false;
    let mut dropped = 0usize;
    let mut trace_off: Option<String> = None;
    let mut said_trace_off = false;
    let mark = wasmicon_port::serial::DROPPED_MARK.as_bytes();
    let mut partial: Vec<u8> = Vec::new();
    let stopped;

    loop {
        if let Some(limit) = timeout
            && started.elapsed() >= limit
        {
            stopped = Stopped::Timeout;
            break;
        }
        // The wait used to detect silence, capped by what is left of the
        // overall limit.
        let wait = idle.unwrap_or(Duration::from_secs(3600));
        let wait = match timeout {
            Some(limit) => wait.min(limit.saturating_sub(started.elapsed())),
            None => wait,
        };
        match rx.recv_timeout(wait) {
            Ok(chunk) => {
                bytes += chunk.len();
                sink.write_all(&chunk).context("cannot write the capture")?;
                sink.flush().context("cannot write the capture")?;
                scan_lines(&chunk, &mut partial, |line| {
                    trace_lines += usize::from(is_trace(line));
                    no_jit |= line.ends_with(tier::NOT_BUILT_IN);
                    dropped += usize::from(line.starts_with(mark));
                    if trace_off.is_none() && says_trace_off(line) {
                        trace_off = Some(String::from_utf8_lossy(line).into_owned());
                    }
                });
                if let Some(line) = &trace_off {
                    if source.stops_without_trace() {
                        stopped = Stopped::NoTrace;
                        break;
                    }
                    if !said_trace_off {
                        // Plain `monitor` reads on, for the log on UART0;
                        // an app that logs without a pause never lets it
                        // end on silence, so the fix is said now.
                        // Quotes the board's line, so raw (`ui::data_err`).
                        ui::data_err(format_args!("{}\n", trace_off_hint(line, source, false)));
                        ui::errln!("{}", ui::dim("  (reading on: UART0 carries the log too)"));
                        said_trace_off = true;
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // Hitting the overall limit must not be reported as silence.
                // The wait is capped by what is left of the limit, so a
                // `recv_timeout` expiry alone does not say which one it was.
                // The limit is checked first. Otherwise a capture cut off
                // mid-stream reports "went silent" and looks like a clean
                // end (and since `--idle` is on by default, `Timeout` was in
                // practice never reported).
                if timeout.is_some_and(|limit| started.elapsed() >= limit) {
                    stopped = Stopped::Timeout;
                    break;
                }
                if idle.is_some() {
                    stopped = Stopped::Idle;
                    break;
                }
                // Silence does not end this capture. Back to the limit check.
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                stopped = Stopped::Closed;
                break;
            }
        }
    }

    Ok(Stats {
        bytes,
        trace_lines,
        no_jit,
        dropped,
        trace_off,
        stopped,
    })
}

/// Whether `line` is the firmware's identity line of a build without the
/// trace (` trace=off`, `identity::describe`).
fn says_trace_off(line: &[u8]) -> bool {
    // Lossy, as the line is kept: a noise byte elsewhere in it must not
    // hide the word.
    crate::trace::IdLine::parse(&String::from_utf8_lossy(line)).is_some_and(|id| id.trace_off)
}

/// What `report` says about a capture whose firmware said `trace=off` in its
/// identity line `line`: there is no trace to capture, and how to get a
/// firmware that sends one (`fw::trace_fix`). The profile and the JIT come
/// from the line; `release` is the release it names (`fw::installed_release`);
/// `jit` adds the app's `[runtime] jit`; `source` says whether UART0 or RTT
/// is read.
#[must_use]
pub fn no_trace_hint(line: &str, release: Option<&str>, source: Source, jit: bool) -> String {
    let id = crate::trace::IdLine::parse(line);
    let profile = id.and_then(|i| crate::pack::resolve_board(i.profile).ok());
    let jit = jit || id.is_some_and(|i| i.jit);
    let fix = match profile {
        Some(p) => crate::fw::trace_fix(p, release, jit, source != Source::Rtt),
        None => "flash a firmware built with the trace (`--variant trace` of \
                 `wasmicon fw install`, or a port built with `--features trace`;\n  \
                 `trace-uart` for an ESP32 board read on UART0)"
            .to_string(),
    };
    format!(
        "  the firmware says `trace=off`: it was built without the trace (the default build),\n  \
         so there is no trace to capture. To get one, {fix}\n  \
         the log and the firmware's lines of this build: `wasmicon monitor --console`"
    )
}

/// `no_trace_hint` with the release the line names, when it is installed
/// (`fw::installed_release`).
fn trace_off_hint(line: &str, source: Source, jit: bool) -> String {
    let release = crate::trace::IdLine::parse(line)
        .and_then(|id| id.fw)
        .and_then(crate::fw::installed_release);
    no_trace_hint(line, release, source, jit)
}

/// Hands every whole line of `chunk` to `on_line`, joining lines that span
/// chunks through `partial`. CR and NUL are dropped (same rule as
/// `trace::normalize`).
fn scan_lines(chunk: &[u8], partial: &mut Vec<u8>, mut on_line: impl FnMut(&[u8])) {
    for b in chunk {
        if *b == b'\n' {
            let line: Vec<u8> = partial
                .iter()
                .copied()
                .filter(|c| *c != b'\r' && *c != 0)
                .collect();
            on_line(&line);
            partial.clear();
        } else {
            partial.push(*b);
        }
    }
}

/// A trace line starts with `>` / `<` (docs/abi-spec.md §9).
fn is_trace(line: &[u8]) -> bool {
    matches!(line.first(), Some(b'>' | b'<'))
}

/// Counts trace lines (`scan_lines`).
#[cfg(test)]
fn count_trace_lines(chunk: &[u8], partial: &mut Vec<u8>) -> usize {
    let mut n = 0;
    scan_lines(chunk, partial, |line| n += usize::from(is_trace(line)));
    n
}

/// Captures UART0; `opts.source` says what `report` suspects when nothing
/// comes.
///
/// # Errors
/// When no port can be chosen or opened, or writing fails.
pub fn run(opts: &Options) -> Result<bool> {
    let port = choose(&ports(), opts.port.as_deref())?;
    ui::record("port", &port);
    ui::record("baud", &opts.baud);
    let session = open(&port, opts.baud)?;
    ui::errln!(
        "opened {} at {} baud; reset the board to start the output",
        ui::em(session.port().display()),
        opts.baud
    );
    capture(session, opts)
}

/// Captures from an already open port.
///
/// `deploy --monitor` must open the port before the reset, so opening is
/// separate from capturing (item 2 in the module docs).
///
/// # Errors
/// When writing fails.
pub fn capture(session: Session, opts: &Options) -> Result<bool> {
    report(&capture_stats(session, opts)?, opts.source, false)
}

/// `capture`, returning what was seen instead of judging it (for `deploy`).
///
/// # Errors
/// When writing fails.
pub fn capture_stats(session: Session, opts: &Options) -> Result<Stats> {
    ui::record("capture_file", &opts.out);
    if let Some(idle) = opts.idle {
        ui::errln!(
            "{}",
            ui::dim(format_args!(
                "(stops after {} s of silence)",
                idle.as_secs()
            ))
        );
    }

    let mut sink = Sink::new(opts.out.as_deref())?;
    let stats = stream_with(
        session.file,
        &mut sink,
        opts.idle,
        opts.timeout,
        opts.source,
    )?;
    sink.finish()?;
    Ok(stats)
}

/// Lets a tool open the port and captures from that tool's stdout.
///
/// This exists for ESP32-S3. That board flashes, resets and traces through
/// one port, and the reset needs DTR/RTS (`monitor` only applies `stty`, so
/// it cannot reset by itself). The whole port is handed to a tool that does
/// both (`espflash monitor`) and its output is counted here
/// (docs/verification-report.md §10).
///
/// # Errors
/// When the tool cannot be started or writing fails.
pub fn capture_cmd(cmd: &str, args: &[&str], opts: &Options) -> Result<bool> {
    report(&capture_cmd_stats(cmd, args, opts)?, opts.source, false)
}

/// `capture_cmd`, returning what was seen instead of judging it (for
/// `deploy`).
///
/// # Errors
/// As `capture_cmd`.
pub fn capture_cmd_stats(cmd: &str, args: &[&str], opts: &Options) -> Result<Stats> {
    ui::record("capture_file", &opts.out);
    if let Some(idle) = opts.idle {
        ui::errln!(
            "{}",
            ui::dim(format_args!(
                "(stops after {} s of silence)",
                idle.as_secs()
            ))
        );
    }

    // Before the tool starts: a capture file that cannot be written must not
    // leave the tool running with nobody reading its output, which ends it
    // without its clean-up (`stop`).
    let mut sink = Sink::new(opts.out.as_deref())?;

    // stderr is passed through (the tool's progress and failure reasons go
    // there).
    let mut child = Command::new(cmd)
        .args(args)
        .stdout(Stdio::piped())
        .spawn()
        .with_context(|| {
            format!("cannot start {cmd} (run `wasmicon doctor` to see what is installed)")
        })?;
    let out = child
        .stdout
        .take()
        .with_context(|| format!("cannot take the stdout of {cmd}"))?;

    // Whatever happens to the capture, the tool is stopped through `stop`.
    let streamed = stream_with(out, &mut sink, opts.idle, opts.timeout, opts.source);
    let finished = sink.finish();

    // Check first whether the tool has already died. When `espflash` exits at
    // once because it cannot open the port (`Resource busy`, wrong `--port`),
    // `stream` sees 0 bytes and `Disconnected`, and `report` returns
    // `Ok(false)` as "no trace line at all". The caller then cannot tell "the
    // tool failed" from "it ran but produced no trace" (`deploy` uses
    // `is_err()` to print the "board is parked in the bootloader" hint, which
    // is exactly the case that would be lost).
    let failed = match child.try_wait() {
        Ok(Some(status)) => !status.success(),
        // Still alive = the capture ended, so stop it.
        Ok(None) => {
            stop(&mut child);
            false
        }
        Err(_) => false,
    };
    if failed {
        bail!("{cmd} failed (see the output above)");
    }
    let stats = streamed?;
    finished?;
    Ok(stats)
}

/// Stops a capture tool: SIGINT first, as Ctrl-C would, then a kill if it
/// is still running after a few seconds.
///
/// A kill skips the tool's own clean-up. probe-rs then leaves the chip's
/// debug module active, so an RTT-trace firmware keeps seeing a debugger
/// and waits for a reader that is gone, even across `espflash reset`
/// (docs/verification-report.md §57).
fn stop(child: &mut std::process::Child) {
    let interrupted = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .is_ok_and(|s| s.success());
    if interrupted {
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            if matches!(child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// The probe-rs chip name for RTT on `board`: the ESP chips, whose
/// USB-Serial-JTAG carries the probe (docs/decisions.md A-16). `None` for a
/// board with no RTT path yet (the Pico boards would need an SWD probe), whose
/// trace is on UART0.
#[must_use]
pub fn rtt_chip(board: &Profile) -> Option<&'static str> {
    match board.slot.map(|s| s.flasher) {
        Some(Flasher::Espflash { chip }) => Some(chip),
        _ => None,
    }
}

/// The `--probe` selector of the probe behind a serial port, when the port
/// is an ESP chip's USB-Serial-JTAG with a serial number. probe-rs lists
/// such a probe as `303a:1001:<serial>` (the serial is the chip's MAC), so
/// the probe is the board the port resets, even with several connected.
#[must_use]
pub fn probe_selector(port: &PortInfo) -> Option<String> {
    let usb = port.usb.as_ref()?;
    if (usb.vid, usb.pid) != USB_SERIAL_JTAG {
        return None;
    }
    let serial = usb.serial.as_deref()?;
    Some(format!("{:04x}:{:04x}:{serial}", usb.vid, usb.pid))
}

/// Decides which port an RTT capture goes through when no `--port` is
/// given: the one ESP chip's USB-Serial-JTAG. USB-serial bridges are not
/// counted, so a board with both its own USB and a USB-UART bridge plugged
/// in (the Freenove ESP32-S3) is not refused for having two ports.
///
/// # Errors
/// When there is no USB-Serial-JTAG port, or several.
pub fn choose_usb_jtag(candidates: &[PortInfo]) -> Result<PathBuf> {
    let jtag: Vec<&PortInfo> = candidates
        .iter()
        .filter(|p| p.is_usb_serial_jtag())
        .collect();
    match jtag.as_slice() {
        [] => bail!(
            "no ESP32 USB-Serial-JTAG port found ({:04x}:{:04x}): the RTT trace is read through \
             the board's own USB port, which carries the probe.\n  \
             plug in the board's USB port (not the USB-UART one), or capture UART0 with --uart",
            USB_SERIAL_JTAG.0,
            USB_SERIAL_JTAG.1
        ),
        [one] => Ok(one.path.clone()),
        many => bail!(
            "{} ESP32 USB-Serial-JTAG ports found; pick one with --port:\n  {}",
            many.len(),
            list(many.iter().copied())
        ),
    }
}

/// Fails unless probe-rs can be started, before anything is flashed: the
/// RTT capture runs it last, after the write and the reset.
fn check_probe_rs() -> Result<()> {
    let ok = Command::new("probe-rs")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        bail!(
            "the RTT trace is read with probe-rs, which cannot be started; install it \
             (https://probe.rs, `cargo install probe-rs-tools`, see `wasmicon doctor`),\n  \
             or capture UART0 with --uart (a firmware built with `trace-uart`)"
        );
    }
    Ok(())
}

/// Checks the build ID read from the board before its ELF is used for an
/// RTT capture: the build must send a trace and be for `board`. `jit`: the
/// app asks for the JIT, so the fix names a build with it.
///
/// # Errors
/// When `id` is not a build ID, is a `notrace` build, or names another
/// profile than `board`.
pub fn check_board_build(id: &str, board: &Profile, jit: bool) -> Result<()> {
    let (version, p, variant) = crate::fw::parse_id(id)?;
    let release = crate::fw::installed_release(&version);
    let jit = jit || variant.jit;
    if p.name != board.name {
        bail!(
            "the board runs `{id}`, a firmware for `{}`, not `{}`: pass the board it is with \
             --board,\n  or {}",
            p.name,
            board.name,
            crate::fw::trace_fix(board, release, jit, false)
        );
    }
    if !variant.trace {
        // The default variant (docs/decisions.md A-20): said before anything
        // is flashed or reset.
        bail!(
            "the board runs `{id}`, which sends no trace (a `notrace` build, the default);\n  {}",
            crate::fw::trace_fix(p, release, jit, false)
        );
    }
    Ok(())
}

/// Whether an ELF holds the RTT control block that probe-rs looks for, by
/// its symbol name in the string table: only a build with `trace` and
/// without `trace-uart` links rtt-target, which defines it
/// (docs/verification-report.md §68).
#[must_use]
pub fn has_rtt_block(elf: &[u8]) -> bool {
    crate::trace::contains(elf, b"\0_SEGGER_RTT\0")
}

/// The `probe-rs attach` arguments that print the RTT trace as it comes:
/// no timestamp or location, so the lines are the trace itself.
#[must_use]
pub fn probe_rs_attach_args(chip: &str, elf: &Path, probe: Option<&str>) -> Vec<String> {
    let mut args = vec![
        "attach".to_string(),
        "--chip".to_string(),
        chip.to_string(),
        "--no-timestamps".to_string(),
        "--no-location".to_string(),
    ];
    if let Some(p) = probe {
        args.extend(["--probe".to_string(), p.to_string()]);
    }
    args.push(elf.to_string_lossy().into_owned());
    args
}

/// Where an RTT capture goes, settled before anything is flashed or reset.
#[derive(Debug)]
pub struct RttTarget {
    /// The probe-rs chip name (`rtt_chip`).
    pub chip: &'static str,
    /// The firmware's ELF: probe-rs finds the RTT control block through it.
    pub elf: PathBuf,
    /// The board's own USB port (USB-Serial-JTAG): espflash flashes and
    /// resets through it.
    pub port: PathBuf,
    /// The probe behind `port` (`probe_selector`).
    pub probe: String,
}

/// Settles an RTT capture: one port is chosen, it is an ESP chip's
/// USB-Serial-JTAG with its probe behind it, the board runs a trace build,
/// and the firmware's ELF is known: `elf`, or the installed build that the
/// board names (`board_elf`). `deploy` calls this before flashing, so a
/// wrong `--elf` or `--port`, or a `notrace` build, stops before the board
/// is left halted in its bootloader.
///
/// A USB-serial bridge such as the CH343 is refused: espflash's reset
/// through it may never return (docs/verification-report.md §10), and with
/// no probe behind the port probe-rs could attach to another board.
///
/// # Errors
/// When the board has no RTT path, `elf` is not a file, no single port can be
/// chosen, the port is not a USB-Serial-JTAG with a serial number, probe-rs
/// cannot be started, the board runs a build without the trace or for
/// another profile, or no ELF can be found for the firmware on the board.
pub fn rtt_target(
    board: &'static Profile,
    elf: Option<&Path>,
    port: Option<&Path>,
    jit: bool,
) -> Result<RttTarget> {
    let Some(chip) = rtt_chip(board) else {
        bail!(
            "the RTT trace needs a board whose USB carries a debug probe (the ESP32 boards); \
             `{}` would need an SWD probe, which wasmicon does not drive yet",
            board.name
        );
    };
    if let Some(e) = elf {
        if !e.is_file() {
            bail!(
                "--elf needs the firmware's ELF, as flashed: `{}` is not a file",
                e.display()
            );
        }
        let bytes = std::fs::read(e).with_context(|| format!("cannot read `{}`", e.display()))?;
        if !has_rtt_block(&bytes) {
            bail!(
                "`{}` has no RTT control block (`_SEGGER_RTT`): a firmware built without `trace`\n  \
                 (the default build) sends no trace, and one with `trace-uart` sends it to UART0\n  \
                 (read with --uart). To get one over RTT, {}",
                e.display(),
                crate::fw::trace_fix(board, None, jit, false)
            );
        }
    }
    // One port for both tools: espflash resets through it, and the probe
    // behind it is the one probe-rs reads. With several boards and no
    // `--port`, `choose_usb_jtag` refuses rather than guess.
    let all = ports();
    let dev = match port {
        Some(p) => p.to_path_buf(),
        None => choose_usb_jtag(&all)?,
    };
    let Some(info) = all.iter().find(|p| p.path == dev) else {
        bail!("`{}` is not a serial port on this machine", dev.display());
    };
    let Some(probe) = probe_selector(info) else {
        bail!(
            "the RTT trace needs the board's own USB port (USB-Serial-JTAG, {:04x}:{:04x}), \
             which carries the probe;\n  `{}` is not one. Pass that port with --port, or \
             capture UART0 with --uart",
            USB_SERIAL_JTAG.0,
            USB_SERIAL_JTAG.1,
            info.describe()
        );
    };
    check_probe_rs()?;
    let elf = board_elf(board, &dev, elf, jit)?;
    Ok(RttTarget {
        chip,
        elf,
        port: dev,
        probe,
    })
}

/// Whether build ID `id` names a build by hand: one made in a port's
/// workspace without `WASMICON_BUILD`, which names itself
/// `<package version>+dev` (`ports/common/build/git.rs`). No installed file
/// is its ELF.
#[must_use]
pub fn is_hand_build(id: &str) -> bool {
    id.split('/').next().is_some_and(|v| v.ends_with("+dev"))
}

/// Why the RTT capture of a build by hand needs `--elf`, and the file a
/// build in the port's workspace leaves, when the current directory is the
/// repository. The build command keeps the JIT the build has or the app
/// asks for (`jit`).
#[must_use]
pub fn hand_build_hint(id: &str, board: &Profile, jit: bool) -> String {
    let jit = jit || id.ends_with("+jit");
    let file = crate::fw::elf_path(Path::new(""), board).map_or_else(
        |_| {
            let (dir, _) = crate::fw::port_of(board);
            format!("ports/{dir}/target/<target>/release/wasmicon-{dir}")
        },
        |p| p.display().to_string(),
    );
    format!(
        "the board runs `{id}`, a build by hand, which no installed build matches: \
         pass its ELF with --elf\n  (`{}` leaves it at `{file}`)",
        crate::fw::trace_build_command(board, jit, false)
    )
}

/// The ELF of the firmware on the board: its build ID, read in the flasher
/// session (`fw current`), and that build as installed on this machine
/// (`fw install`, docs/decisions.md A-15), or `elf` when given. The ESP
/// release file is the ELF.
///
/// The build ID is checked with `elf` too (`check_board_build`): an ELF
/// with the RTT control block says nothing of what the board runs, and a
/// `notrace` build on it must be refused before anything is written
/// (docs/decisions.md A-20), not end in "no trace line at all". With `elf`
/// a build ID that cannot be read (a firmware from before it) is only
/// said: `--elf` asked for no read before.
///
/// The read leaves the chip in its bootloader (`halt`): `deploy` writes the
/// new app next, and `run_rtt` resets the board itself. When no ELF comes
/// of it, nothing follows, so this resets the board.
///
/// # Errors
/// When the build sends no trace or is for another profile
/// (`check_board_build`), or, without `elf`, the build ID cannot be read or
/// that build is not installed.
fn board_elf(
    board: &'static Profile,
    port: &Path,
    elf: Option<&Path>,
    jit: bool,
) -> Result<PathBuf> {
    let hint = "the RTT trace needs the firmware's ELF, to find its RTT control block: \
                pass --elf <file>, or flash an installed build with `wasmicon fw flash`; \
                a firmware built with `trace-uart` is read with --uart";
    let read = crate::fw::current::read(&crate::fw::current::Current {
        board,
        port: Some(port.to_path_buf()),
        ser: None,
        halt: true,
    });
    let found = match (read, elf) {
        (Ok(id), elf) => {
            ui::errln!("the board runs `{}`", ui::em(&id));
            check_board_build(&id, board, jit).and_then(|()| match elf {
                Some(e) => Ok(e.to_path_buf()),
                None if is_hand_build(&id) => bail!("{}", hand_build_hint(&id, board, jit)),
                None => crate::fw::installed_elf(&id).context(hint),
            })
        }
        (Err(e), Some(elf)) => {
            ui::errln!(
                "{}",
                ui::warn(format_args!(
                    "  cannot read the board's build ID ({e:#});\n  \
                     going on with `{}` unchecked",
                    elf.display()
                ))
            );
            return Ok(elf.to_path_buf());
        }
        (Err(e), None) => Err(e.context(hint)),
    };
    if found.is_err() {
        // Nothing was flashed, but a read that reached the chip left it
        // halted in its bootloader: start the firmware again, so the board
        // runs what it ran before. `espflash reset` returns on a
        // USB-Serial-JTAG port, which `rtt_target` checked; it hung on a
        // CH343 (docs/verification-report.md §10). Without it the board
        // stayed in its bootloader (docs/verification-report.md §78).
        if let Some(chip) = rtt_chip(board) {
            if !espflash_reset(chip, port) {
                ui::errln!(
                    "{}",
                    ui::warn(
                        "  the board may be left in its bootloader by the read; press RST to run it"
                    )
                );
            }
        }
    }
    let found = found?;
    if elf.is_none() {
        // A build by hand names itself `+dev` and never gets here; a
        // release file can still have been replaced in the store by hand,
        // so the file used is said, and `report` suspects it when nothing
        // comes.
        ui::errln!(
            "reading RTT with {}; pass --elf for a build of your own",
            ui::em(found.display())
        );
    }
    Ok(found)
}

/// Resets the board with `espflash reset` and captures over RTT with
/// `probe-rs attach` (docs/decisions.md A-16).
///
/// The reset comes first: attached before it, probe-rs would first print
/// what the previous run left unread in the buffer. The firmware keeps the
/// boot lines and the trace of the second before the probe arrives in its
/// 16 KiB buffer, and marks any line it had to drop (`! dropped`,
/// docs/abi-spec.md §9).
///
/// # Errors
/// When the reset fails, probe-rs cannot start, or writing fails.
pub fn run_rtt(target: &RttTarget, opts: &Options) -> Result<Stats> {
    ui::record("port", &target.port);
    ui::record("elf", &target.elf);
    let status = espflash_reset_status(target.chip, &target.port)
        .context("cannot start espflash (run `wasmicon doctor` to see what is installed)")?;
    if !status.success() {
        bail!("espflash reset failed (see the output above)");
    }
    ui::errln!("reset; attaching probe-rs to the {}", target.chip);
    let args = probe_rs_attach_args(target.chip, &target.elf, Some(&target.probe));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    capture_cmd_stats("probe-rs", &args, opts)
}

/// Runs `espflash reset` on a USB-Serial-JTAG port, which starts the
/// firmware.
fn espflash_reset_status(chip: &str, port: &Path) -> std::io::Result<std::process::ExitStatus> {
    Command::new("espflash")
        .args(["reset", "--chip", chip])
        .arg("--port")
        .arg(port)
        .stdout(ui::child_stdout())
        .status()
}

/// `espflash_reset_status`, reduced to whether the board was reset.
pub(crate) fn espflash_reset(chip: &str, port: &Path) -> bool {
    espflash_reset_status(chip, port).is_ok_and(|s| s.success())
}

/// Where a capture came from, for what `report` suspects when it is empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// UART0 through a USB-serial bridge, of a board not named (`monitor`
    /// without `--board`).
    Uart,
    /// UART0 of a Pico board, where a firmware built with `trace` traces.
    UartPico,
    /// UART0 of an ESP32 board (`--uart`), whose firmware traces there only
    /// when built with `trace-uart`.
    UartEsp,
    /// RTT through the chip's USB-Serial-JTAG (an ESP32 board).
    Rtt,
}

impl Source {
    /// Whether a `trace=off` identity line ends the capture: for every
    /// capture that exists for the trace (`deploy --monitor`, `monitor
    /// --board`). Plain `monitor` (`Uart`) reads on, since UART0 carries the
    /// log too.
    #[must_use]
    pub fn stops_without_trace(self) -> bool {
        self != Source::Uart
    }
}

/// Prints the capture result and returns whether the capture is usable: it
/// has trace lines and lost none (`! dropped`). `jit`: the app asks for the
/// JIT, so a fix names a build with it.
///
/// # Errors
/// None today; `Result` keeps the callers' shape.
pub fn report(stats: &Stats, source: Source, jit: bool) -> Result<bool> {
    let usable = report_text(stats, source, jit);
    ui::record(
        "capture",
        &Capture {
            source,
            bytes: stats.bytes,
            trace_lines: stats.trace_lines,
            dropped: stats.dropped,
            trace_off: stats.trace_off.as_deref(),
            no_jit: stats.no_jit,
            stopped: &stats.stopped,
            usable,
        },
    );
    Ok(usable)
}

/// The `capture` field of the `--json` document: what `report` judged.
/// `deploy --monitor` gets it too, as it judges its capture with `report`.
#[derive(serde::Serialize)]
struct Capture<'a> {
    source: Source,
    bytes: usize,
    trace_lines: usize,
    /// How many `! dropped` marks the capture holds.
    dropped: usize,
    /// The firmware's identity line when it says `trace=off`.
    trace_off: Option<&'a str>,
    no_jit: bool,
    stopped: &'a Stopped,
    /// Trace lines and none lost: what `trace diff` will take.
    usable: bool,
}

/// `report` without the record: prints and judges.
fn report_text(stats: &Stats, source: Source, jit: bool) -> bool {
    ui::errln!(
        "{}: {} B / {} trace lines",
        stats.stopped.reason(),
        stats.bytes,
        stats.trace_lines
    );
    if stats.trace_lines == 0 {
        // The firmware said why: a build without the trace.
        if let Some(line) = &stats.trace_off {
            // Plain `monitor` gave it when the line came too, maybe far
            // above a long log; said again here, where the capture ends.
            // Quotes the board's line, so raw (`ui::data_err`).
            ui::data_err(format_args!("{}\n", trace_off_hint(line, source, jit)));
            return false;
        }
        // "Nothing captured" is never a silent success
        // (docs/verification-report.md §9).
        let uart = "  no trace line at all. Suspect one of: wrong baud rate (everything is noise),\n  \
                    wrong port, board not reset, or firmware flashed with the trace feature off.";
        match source {
            Source::Uart => ui::errln!(
                "{}",
                ui::warn(format_args!(
                    "{uart}\n  \
                     An ESP32 firmware sends its trace over RTT unless built with `trace-uart`:\n  \
                     wasmicon monitor --board <board>"
                ))
            ),
            Source::UartPico => ui::errln!("{}", ui::warn(uart)),
            Source::UartEsp => ui::errln!(
                "{}",
                ui::warn(format_args!(
                    "{uart}\n  \
                     An ESP32 firmware traces on UART0 only when built with `trace-uart`;\n  \
                     one built with `trace` alone traces over RTT (drop --uart)"
                ))
            ),
            Source::Rtt => ui::errln!(
                "{}",
                ui::warn(
                    "  no trace line at all. Suspect one of: an ELF that is not the flashed firmware,\n  \
                     a firmware built without `trace` or with `trace-uart` (read with --uart),\n  \
                     or a board that did not boot"
                )
            ),
        }
        return false;
    }
    if stats.dropped > 0 {
        ui::errln!(
            "{}",
            ui::warn(format_args!(
                "  incomplete: the port dropped lines {} time(s) (`! dropped`, docs/abi-spec.md §9);\n  \
                 the reader came late or fell behind, so `trace diff` will refuse this capture",
                stats.dropped
            ))
        );
        return false;
    }
    true
}

/// Writes to stdout and, when given, to a file as well. `console` writes
/// through it too.
pub(crate) struct Sink {
    file: Option<std::fs::File>,
}

impl Sink {
    pub(crate) fn new(path: Option<&Path>) -> Result<Self> {
        let file = match path {
            None => None,
            Some(p) => Some(
                std::fs::File::create(p)
                    .with_context(|| format!("cannot write `{}`", p.display()))?,
            ),
        };
        Ok(Sink { file })
    }

    pub(crate) fn finish(&mut self) -> Result<()> {
        if let Some(f) = &mut self.file {
            f.flush().context("cannot write the capture")?;
        }
        Ok(())
    }
}

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        // With `--json` the board's bytes go to stderr: stdout is the
        // document's.
        if ui::json() {
            std::io::stderr().write_all(buf)?;
        } else {
            std::io::stdout().write_all(buf)?;
        }
        if let Some(f) = &mut self.file {
            f.write_all(buf)?;
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if ui::json() {
            std::io::stderr().flush()?;
        } else {
            std::io::stdout().flush()?;
        }
        if let Some(f) = &mut self.file {
            f.flush()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bare(path: &str) -> PortInfo {
        PortInfo {
            path: PathBuf::from(path),
            usb: None,
        }
    }

    fn usb(path: &str, vid: u16, pid: u16, product: &str, interface: u8) -> PortInfo {
        PortInfo {
            path: PathBuf::from(path),
            usb: Some(Usb {
                vid,
                pid,
                product: Some(product.to_string()),
                serial: None,
                interface: Some(interface),
            }),
        }
    }

    /// The CP2102N on UART0 and a Pico 2 W running the firmware, as macOS
    /// lists them (docs/verification-report.md §42): the ttys hang off the
    /// CDC data interfaces 1 and 3.
    fn adapter_and_board_on_macos() -> Vec<PortInfo> {
        vec![
            usb("/dev/cu.usbmodem1101", 0x2E8A, 0x0009, "wasmicon rp2350", 1),
            usb("/dev/cu.usbmodem1103", 0x2E8A, 0x0009, "wasmicon rp2350", 3),
            usb(
                "/dev/cu.usbserial-1140",
                0x10C4,
                0xEA60,
                "CP2102N USB to UART Bridge Controller",
                0,
            ),
        ]
    }

    #[test]
    fn one_candidate_needs_no_choice() {
        let c = [bare("/dev/cu.usbserial-1")];
        assert_eq!(choose(&c, None).expect("chooses"), c[0].path);
    }

    #[test]
    fn several_candidates_are_not_guessed() {
        // Opening the wrong port silently produces "nothing comes out" and
        // sends people to check the wiring.
        let c = [bare("/dev/cu.usbserial-1"), bare("/dev/cu.usbmodem2")];
        let e = choose(&c, None).expect_err("does not choose");
        let msg = format!("{e:#}");
        assert!(msg.contains("--port"), "{msg}");
        assert!(msg.contains("usbmodem2"), "lists the candidates: {msg}");
    }

    #[test]
    fn an_explicit_port_wins() {
        let c = [bare("/dev/cu.usbserial-1")];
        let want = PathBuf::from("/dev/cu.usbmodem9");
        assert_eq!(choose(&c, Some(&want)).expect("chooses"), want);
    }

    #[test]
    fn no_candidate_says_what_to_do() {
        let e = choose(&[], None).expect_err("none");
        assert!(format!("{e:#}").contains("USB-serial adapter"), "{e:#}");
    }

    #[test]
    fn the_boards_own_ports_are_not_the_trace() {
        // The trace stays on UART0, so with the adapter and the board both
        // plugged in the adapter is the one candidate.
        let c = adapter_and_board_on_macos();
        assert_eq!(
            choose(&c, None).expect("chooses"),
            PathBuf::from("/dev/cu.usbserial-1140")
        );
    }

    #[test]
    fn rtt_and_flashing_choose_among_the_esp_boards_own_ports() {
        // An ESP board's USB-Serial-JTAG is its console, so `choose` (UART0)
        // leaves it out; the RTT capture takes only it, and flashing takes it
        // or a bridge, never a Pico's console.
        let esp = usb(
            "/dev/cu.usbmodem11401",
            0x303A,
            0x1001,
            "USB JTAG/serial debug unit",
            1,
        );
        let mut c = adapter_and_board_on_macos();
        c.push(esp.clone());
        assert_eq!(choose_usb_jtag(&c).expect("chooses"), esp.path);
        let e = choose_flash(&c).expect_err("the bridge and the ESP board");
        assert!(format!("{e:#}").contains("--port"), "{e:#}");
        assert!(
            !format!("{e:#}").contains("usbmodem1101"),
            "a Pico console: {e:#}"
        );
        assert_eq!(
            choose_flash(std::slice::from_ref(&esp)).expect("chooses"),
            esp.path
        );
        assert!(choose_usb_jtag(&adapter_and_board_on_macos()).is_err());
        let two = [
            esp.clone(),
            usb(
                "/dev/cu.usbmodem1101",
                0x303A,
                0x1001,
                "USB JTAG/serial debug unit",
                1,
            ),
        ];
        assert!(format!("{:#}", choose_usb_jtag(&two).expect_err("two")).contains("--port"));
    }

    #[test]
    fn linux_names_the_communication_interfaces() {
        // On Linux the ttyACM hangs off the CDC communication interface
        // (0 and 2), on macOS off the data interface (1 and 3).
        let console = usb("/dev/ttyACM0", 0x2E8A, 0x0009, "wasmicon rp2350", 0);
        let control = usb("/dev/ttyACM1", 0x2E8A, 0x0009, "wasmicon rp2350", 2);
        assert_eq!(console.own(), Some(Own::Console));
        assert_eq!(control.own(), Some(Own::Control));
        let mac = adapter_and_board_on_macos();
        assert_eq!(mac[0].own(), Some(Own::Console));
        assert_eq!(mac[1].own(), Some(Own::Control));
        assert_eq!(mac[2].own(), None);
    }

    #[test]
    fn an_esp_usb_serial_jtag_is_a_console() {
        // Espressif's fixed identity; the tty hangs off the CDC pair.
        let usj = usb(
            "/dev/cu.usbmodem101",
            0x303A,
            0x1001,
            "USB JTAG/serial debug unit",
            0,
        );
        assert_eq!(usj.own(), Some(Own::Console));
        assert!(usj.is_usb_serial_jtag());
        // So the trace port of a Freenove board is the CH343, not this one.
        let ch343 = usb(
            "/dev/cu.usbmodem5C63",
            0x1A86,
            0x55D3,
            "USB Single Serial",
            0,
        );
        let c = [usj, ch343];
        assert_eq!(
            choose(&c, None).expect("chooses"),
            PathBuf::from("/dev/cu.usbmodem5C63")
        );
    }

    #[test]
    fn other_firmware_under_the_same_vid_is_not_ours() {
        // pico-sdk's stdio USB uses the same VID / PID; the product string
        // tells them apart.
        let sdk = usb("/dev/cu.usbmodem1101", 0x2E8A, 0x0009, "Pico", 0);
        assert_eq!(sdk.own(), None);
    }

    #[test]
    fn only_the_board_says_where_the_trace_is() {
        // Without the adapter, "plug in an adapter" alone would be read as
        // a wiring problem; say that the trace is on UART0 only.
        let c: Vec<PortInfo> = adapter_and_board_on_macos().into_iter().take(2).collect();
        let msg = format!("{:#}", choose(&c, None).expect_err("none"));
        assert!(msg.contains("UART0"), "{msg}");
        assert!(msg.contains("wasmicon rp2350 console"), "lists them: {msg}");
    }

    #[test]
    fn only_an_esp_board_says_rtt_and_console() {
        // An ESP board on its own USB-C: its trace is on RTT and its log on
        // the console, so plain `monitor` points there, not at the wiring.
        let c = [usb(
            "/dev/cu.usbmodem101",
            0x303A,
            0x1001,
            "USB JTAG/serial debug unit",
            0,
        )];
        let msg = format!("{:#}", choose(&c, None).expect_err("none"));
        assert!(msg.contains("monitor --board <board>"), "{msg}");
        assert!(msg.contains("monitor --console"), "{msg}");
        assert!(msg.contains("usbmodem101"), "lists it: {msg}");
        // With a Pico console beside it the trace is on UART0, as before.
        let mut c = c.to_vec();
        c.extend(adapter_and_board_on_macos().into_iter().take(1));
        let msg = format!("{:#}", choose(&c, None).expect_err("none"));
        assert!(msg.contains("UART0"), "{msg}");
        assert!(!msg.contains("--console"), "{msg}");
    }

    #[test]
    fn candidates_are_listed_with_who_they_are() {
        let mut c = adapter_and_board_on_macos();
        c.push(bare("/dev/cu.usbserial-9"));
        let msg = format!("{:#}", choose(&c, None).expect_err("two adapters"));
        assert!(msg.contains("CP2102N"), "{msg}");
        assert!(
            !msg.contains("usbmodem1101"),
            "the board's own ports are left out: {msg}"
        );
    }

    /// An ESP chip's USB-Serial-JTAG and the CH343 USB-UART bridge of the
    /// same Freenove ESP32-S3, both plugged in.
    fn freenove_s3_both_ports() -> Vec<PortInfo> {
        vec![
            usb(
                "/dev/cu.usbmodem1101",
                0x303A,
                0x1001,
                "USB JTAG/serial debug unit",
                0,
            ),
            usb(
                "/dev/cu.usbmodem5B901647841",
                0x1A86,
                0x55D3,
                "USB Single Serial",
                0,
            ),
        ]
    }

    #[test]
    fn rtt_takes_the_usb_jtag_port_beside_a_bridge() {
        // The USB-Serial-JTAG is the board's own console, so `choose`
        // (UART0) takes the CH343, and the RTT capture takes the other one.
        let c = freenove_s3_both_ports();
        assert_eq!(
            choose(&c, None).expect("chooses"),
            PathBuf::from("/dev/cu.usbmodem5B901647841")
        );
        assert_eq!(
            choose_usb_jtag(&c).expect("chooses"),
            PathBuf::from("/dev/cu.usbmodem1101")
        );
    }

    #[test]
    fn rtt_with_no_usb_jtag_port_says_where_rtt_comes_from() {
        let c = [
            bare("/dev/cu.usbserial-1"),
            usb("/dev/cu.usbmodem2", 0x1A86, 0x55D3, "USB Single Serial", 0),
        ];
        for c in [&c[..], &[]] {
            let msg = format!("{:#}", choose_usb_jtag(c).expect_err("none"));
            assert!(msg.contains("USB-Serial-JTAG"), "{msg}");
            assert!(msg.contains("--uart"), "{msg}");
            assert!(!msg.contains("USB-serial adapter"), "{msg}");
        }
    }

    #[test]
    fn rtt_with_several_usb_jtag_ports_is_not_guessed() {
        let mut c = freenove_s3_both_ports();
        c.push(usb(
            "/dev/cu.usbmodem2101",
            0x303A,
            0x1001,
            "USB JTAG/serial debug unit",
            0,
        ));
        let msg = format!("{:#}", choose_usb_jtag(&c).expect_err("two boards"));
        assert!(msg.contains("--port"), "{msg}");
        assert!(
            msg.contains("usbmodem2101") && msg.contains("usbmodem1101"),
            "{msg}"
        );
        assert!(
            !msg.contains("5B901647841"),
            "the bridge is left out: {msg}"
        );
    }

    #[test]
    fn a_build_by_hand_is_told_to_pass_its_elf() {
        use wasmicon_port::profile;
        assert!(is_hand_build("0.1.0+dev/esp32s3/trace"));
        assert!(!is_hand_build("0.1.0/esp32s3/trace"));
        assert!(!is_hand_build("0.1.0+local.1a2b/esp32s3/trace"));
        let hint = hand_build_hint("0.1.0+dev/esp32s3/trace", &profile::ESP32S3, false);
        assert!(hint.contains("--elf"), "{hint}");
        assert!(hint.contains("wasmicon-esp32s3"), "{hint}");
        assert!(hint.contains("build.sh"), "{hint}");
        assert!(hint.contains("--features trace`"), "{hint}");
        // The JIT the build has, or the app asks for, is kept.
        for (id, jit) in [
            ("0.1.0+dev/esp32s3/trace+jit", false),
            ("0.1.0+dev/esp32s3/trace", true),
        ] {
            let hint = hand_build_hint(id, &profile::ESP32S3, jit);
            assert!(hint.contains("trace,jit"), "{hint}");
        }
        // A build by hand is never taken for the release it was made from.
        assert_eq!(crate::fw::installed_release("0.1.0+dev"), None);
    }

    #[test]
    fn rtt_needs_a_trace_build_for_the_named_board() {
        use wasmicon_port::profile;
        assert!(check_board_build("0.3.1/esp32s3/trace", &profile::ESP32S3, false).is_ok());
        assert!(check_board_build("0.3.1/esp32s3/trace+jit", &profile::ESP32S3, true).is_ok());

        // Whether 0.3.1 is named as a release depends on the store
        // (`fw::installed_release`); the variant and the build do not.
        let msg = format!(
            "{:#}",
            check_board_build("0.3.1/esp32s3/notrace+jit", &profile::ESP32S3, false)
                .expect_err("notrace")
        );
        assert!(
            msg.contains("runs `0.3.1/esp32s3/notrace+jit`, which sends no trace"),
            "{msg}"
        );
        // The install comes first: the default variant is `notrace`
        // (docs/decisions.md A-20), so the trace build may not be installed.
        assert!(
            msg.contains("--board esp32s3 --variant trace+jit`"),
            "{msg}"
        );
        assert!(msg.contains("/esp32s3/trace+jit`"), "{msg}");
        assert!(msg.contains("--features trace,jit`"), "{msg}");
        // The app's `[runtime] jit` asks for the JIT too.
        let msg = format!(
            "{:#}",
            check_board_build("0.3.1/esp32s3/notrace", &profile::ESP32S3, true)
                .expect_err("notrace")
        );
        assert!(msg.contains("--variant trace+jit`"), "{msg}");

        // Another profile: the fix is for the board named, with the install.
        let msg = format!(
            "{:#}",
            check_board_build("0.3.1/esp32s3-psram/trace", &profile::ESP32S3, false)
                .expect_err("another profile")
        );
        assert!(msg.contains("for `esp32s3-psram`, not `esp32s3`"), "{msg}");
        assert!(
            msg.contains("--board esp32s3 --variant trace`")
                && msg.contains("sh ports/esp32s3/build.sh build --release --features trace`"),
            "{msg}"
        );

        assert!(check_board_build("0.3.1/esp32c5/trace", &profile::ESP32P4, false).is_err());
        assert!(check_board_build("unknown", &profile::ESP32S3, false).is_err());
    }

    #[test]
    fn a_noise_byte_does_not_hide_trace_off() {
        assert!(says_trace_off(
            b"wasmicon id rp2350 fw=0.1.0\xff trace=off pages=4"
        ));
        assert!(!says_trace_off(
            b"wasmicon id rp2350 fw=0.1.0\xff trace=on pages=4"
        ));
    }

    #[test]
    fn trace_lines_are_counted_across_chunks() {
        // A line split across chunks is still counted.
        let mut partial = Vec::new();
        let mut n = count_trace_lines(b"wasmicon rp2350\n> a/b(1)\n< 0 ", &mut partial);
        assert_eq!(n, 1, "the banner is not counted");
        n += count_trace_lines(b"[1]\n", &mut partial);
        assert_eq!(n, 2, "a line spanning chunks is counted");
    }

    #[test]
    fn noise_does_not_break_the_count() {
        // NUL and CR from the moment of reset are dropped before counting
        // (docs/verification-report.md §9).
        let mut partial = Vec::new();
        let n = count_trace_lines(b"\0\0> a/b(1)\r\n\0< 0\r\n", &mut partial);
        assert_eq!(n, 2);
    }

    #[test]
    fn the_no_jit_line_is_seen() {
        // A firmware without the tier says so at boot for a JIT app
        // (`tier::NOT_BUILT_IN`); `deploy --monitor` fails on it.
        let mut log = b"wasmicon id rp2350 fw=0.1.0\r\n".to_vec();
        log.extend_from_slice(tier::NOT_BUILT_IN);
        log.extend_from_slice(b"\r\n> a/b(1)\n< 0\n");
        let mut out = Vec::new();
        let stats = stream(std::io::Cursor::new(log), &mut out, None, None).expect("streams");
        assert!(stats.no_jit);
        assert_eq!(stats.trace_lines, 2);
        let stats = stream(
            std::io::Cursor::new(b"wasmicon id rp2350 jit\n> a/b(1)\n".to_vec()),
            &mut out,
            None,
            None,
        )
        .expect("streams");
        assert!(!stats.no_jit);
    }

    #[test]
    fn silence_ends_the_capture() {
        // Silence ends it (the app finished and the firmware parked).
        let (_tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        // A `Read` that stays empty and never closes, standing in for a pipe
        // that sends nothing.
        struct Quiet(std::sync::mpsc::Receiver<Vec<u8>>);
        impl Read for Quiet {
            fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
                // Nothing is ever sent, so this blocks forever (like a
                // serial port).
                match self.0.recv() {
                    Ok(_) | Err(_) => Ok(0),
                }
            }
        }
        let mut out = Vec::new();
        let stats = stream(
            Quiet(rx),
            &mut out,
            Some(Duration::from_millis(50)),
            Some(Duration::from_secs(5)),
        )
        .expect("reads");
        assert!(stats.stopped == Stopped::Idle, "{}", stats.stopped.reason());
        assert_eq!(stats.bytes, 0);
    }

    #[test]
    fn what_comes_in_is_written_out() {
        let data = b"wasmicon rp2350\n> a/b(1)\n< 0 [1]\n".to_vec();
        let mut out = Vec::new();
        let stats = stream(
            std::io::Cursor::new(data.clone()),
            &mut out,
            Some(Duration::from_millis(50)),
            None,
        )
        .expect("reads");
        assert_eq!(out, data, "bytes are forwarded unchanged");
        assert_eq!(stats.trace_lines, 2);
        assert_eq!(stats.bytes, data.len());
    }
}
