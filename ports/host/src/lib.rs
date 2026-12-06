//! PC port. Loads a `.wasm` and runs it on the mock HAL.
//!
//! Runs a guest on the host and collects its trace (docs/abi-spec.md §9). The
//! host tests and the `wasmicon` CLI build on this.

pub mod assets;
pub mod hal;

use wasmicon_core::validate::Validated;
use wasmicon_core::{Arena, Config, Error, Exec, decode, instantiate, invoke, jit, validate};
use wasmicon_port::Hal;

/// Arena size. The remainder becomes linear memory. `profile::HOST` is the source of truth.
pub const ARENA: usize = wasmicon_port::profile::HOST.arena;
/// Working memory used only during validation. `profile::HOST` is the source of truth.
pub const SCRATCH: usize = wasmicon_port::profile::HOST.scratch;

/// Result of a run.
pub struct Outcome {
    /// Trace in the docs/abi-spec.md §9 format.
    pub trace: String,
    /// What the guest needed of each `Config` limit. `None` when decode or
    /// validate failed. Includes the calls up to a trap.
    pub usage: Option<Usage>,
    /// The mock display's visible picture after the run (`None` with
    /// `Options::no_display`).
    pub frame: Option<hal::Frame>,
    /// GPIO and SPI output of the run, with `Options::bus_log`.
    pub bus_log: Vec<hal::BusEvent>,
    /// Every byte the guest wrote to the console, with `ConsoleEcho::Quiet`
    /// (the default); empty when it went to stdout or stderr.
    pub console: Vec<u8>,
}

/// The most of each stack-like `Config` limit a module or run needed. Fields
/// are named after the `Config` field they size, so a board fits when every
/// field is at most that board's value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    /// Deepest block nesting in any function (validate).
    pub max_control_depth: u32,
    /// Highest operand stack in any function (validate).
    pub max_value_stack: u32,
    /// Most parameters plus locals in any function (validate).
    pub max_locals: u32,
    /// Deepest call chain (run time; 0 until something is invoked).
    pub max_call_depth: u32,
    /// Most operand slots reserved at once (run time).
    pub operand_stack_slots: u32,
}

impl Usage {
    /// The validate-time fields; the run-time ones stay 0.
    #[must_use]
    pub fn of_module(v: &Validated<'_>) -> Self {
        Usage {
            max_control_depth: v.max_control,
            max_value_stack: v.funcs.iter().map(|f| f.max_stack).max().unwrap_or(0),
            max_locals: v.funcs.iter().map(|f| f.frame_slots).max().unwrap_or(0),
            ..Usage::default()
        }
    }

    /// The limits of `cfg` this usage is over, as `(field, needed, limit)`.
    #[must_use]
    pub fn over(&self, cfg: &Config) -> Vec<(&'static str, u32, usize)> {
        [
            (
                "max_control_depth",
                self.max_control_depth,
                cfg.max_control_depth,
            ),
            ("max_value_stack", self.max_value_stack, cfg.max_value_stack),
            ("max_locals", self.max_locals, cfg.max_locals),
            ("max_call_depth", self.max_call_depth, cfg.max_call_depth),
            (
                "operand_stack_slots",
                self.operand_stack_slots,
                cfg.operand_stack_slots,
            ),
        ]
        .into_iter()
        .filter(|&(_, need, limit)| need as usize > limit)
        .collect()
    }
}

/// The lines of a replay or script file that hold an entry, trimmed, with
/// their line numbers from 1. Empty lines and lines starting with `#` are
/// skipped.
fn entries(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.lines()
        .enumerate()
        .map(|(n, line)| (n + 1, line.trim()))
        .filter(|(_, line)| !line.is_empty() && !line.starts_with('#'))
}

/// How `hex_bytes` reads one token.
#[derive(Clone, Copy)]
enum HexToken {
    /// Exactly two hex digits, as `wasmicon trace replay` writes them (the
    /// UART replay, which never had another form).
    TwoDigits,
    /// Whatever `u8::from_str_radix(_, 16)` takes: one or more hex digits
    /// with a value below 256 and an optional leading `+` (`0`, `a`, `+a`,
    /// `00ff`). The I2C replay has always read this, and hand-written
    /// replays may rely on it.
    Radix,
}

/// One line of bytes separated by whitespace, each token read as `form`
/// says. `None` if a token is not a byte.
fn hex_bytes(line: &str, form: HexToken) -> Option<Vec<u8>> {
    line.split_whitespace()
        .map(|t| match form {
            HexToken::TwoDigits if t.len() != 2 || !t.bytes().all(|b| b.is_ascii_hexdigit()) => {
                None
            }
            _ => u8::from_str_radix(t, 16).ok(),
        })
        .collect()
}

/// Loads recorded I2C responses (`wasmicon trace replay`).
///
/// One response per line, as hex bytes separated by spaces (`wasmicon trace
/// replay` writes two digits each; `HexToken::Radix` says what else is
/// read). Lines starting with `#` and empty lines are ignored.
///
/// # Errors
/// The file cannot be read, or a line is not hex bytes (the message names
/// the line, from 1).
pub fn load_i2c_replay(path: &std::path::Path) -> std::io::Result<Vec<Vec<u8>>> {
    let text = std::fs::read_to_string(path)?;
    entries(&text)
        .map(|(n, line)| {
            hex_bytes(line, HexToken::Radix).ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("line {n}: not hex bytes"),
                )
            })
        })
        .collect()
}

/// Parses a UART replay (`wasmicon trace replay --uart`).
///
/// One line per `uart.port.read` that reached the board, in order: the bytes
/// it returned as hex bytes of exactly two digits separated by spaces, or
/// `timeout` or `io`.
/// Lines starting with `#` and empty lines are ignored.
///
/// # Errors
/// The line number (from 1) and the reason, for the first line that does not parse.
pub fn parse_uart_replay(text: &str) -> Result<Vec<hal::UartReply>, (usize, &'static str)> {
    let mut out = Vec::new();
    for (n, line) in entries(text) {
        let reply = match line {
            "timeout" => hal::UartReply::Timeout,
            "io" => hal::UartReply::Io,
            _ => {
                let bytes = hex_bytes(line, HexToken::TwoDigits)
                    .ok_or((n, "not hex bytes, `timeout` or `io`"))?;
                if bytes.len() > wasmicon_port::UART_MAX_READ {
                    return Err((n, "more than 32 bytes"));
                }
                hal::UartReply::Bytes(bytes)
            }
        };
        out.push(reply);
    }
    Ok(out)
}

/// Parses a console replay (`wasmicon trace replay --console`): the format
/// of `parse_uart_replay` without `io`, which the console never reports.
///
/// # Errors
/// The line number (from 1) and the reason, for the first line that does not parse.
pub fn parse_console_replay(text: &str) -> Result<Vec<hal::UartReply>, (usize, &'static str)> {
    let replies = parse_uart_replay(text)?;
    if let Some(i) = replies.iter().position(|r| matches!(r, hal::UartReply::Io)) {
        // `entries` skips comments and empty lines, so find the line again.
        let n = entries(text).nth(i).map_or(i + 1, |(n, _)| n);
        return Err((n, "not hex bytes or `timeout`"));
    }
    Ok(replies)
}

/// Parses a touch script (docs/device-layer.md §11.4).
///
/// One line per `touch.panel.read`: `-` for no touch, or up to
/// `MAX_TOUCH_POINTS` points `x,y` separated by spaces, in display pixels.
/// Lines starting with `#` and empty lines are ignored.
///
/// # Errors
/// The line number (from 1) and the reason, for the first line that does not parse.
pub fn parse_touch_script(text: &str) -> Result<hal::TouchScript, (usize, &'static str)> {
    let mut out = Vec::new();
    for (n, line) in entries(text) {
        if line == "-" {
            out.push(Vec::new());
            continue;
        }
        let mut points = Vec::new();
        for tok in line.split_whitespace() {
            let parsed = tok
                .split_once(',')
                .and_then(|(x, y)| Some((x.parse::<u16>().ok()?, y.parse::<u16>().ok()?)));
            let Some(p) = parsed else {
                return Err((n, "a point is not `x,y` with x and y from 0 to 65535"));
            };
            points.push(p);
        }
        if points.len() > wasmicon_port::MAX_TOUCH_POINTS {
            return Err((n, "more than 8 points"));
        }
        out.push(points);
    }
    Ok(out)
}

/// The first point of `script` outside a `width` x `height` display, as
/// `(entry, x, y)`, entries counted from 0.
#[must_use]
pub fn touch_outside(
    script: &hal::TouchScript,
    (width, height): (u32, u32),
) -> Option<(usize, u16, u16)> {
    script.iter().enumerate().find_map(|(i, points)| {
        points
            .iter()
            .find(|&&(x, y)| u32::from(x) >= width || u32::from(y) >= height)
            .map(|&(x, y)| (i, x, y))
    })
}

/// The display scale a run uses: `display_scale`, else the display entry's,
/// else 1; always 1 to `MAX_SCALE`.
#[must_use]
pub fn scale_of(opts: &Options) -> u32 {
    opts.display_scale
        .or(opts.display.map(|d| d.scale()))
        .unwrap_or(1)
        .clamp(1, wasmicon_port::roles::MAX_SCALE)
}

/// A touch script in guest pixels as the panel pixels the mock reports at
/// `scale`. `touch_outside` has checked it against the guest size, so the
/// products fit the panel.
#[must_use]
pub fn script_on_panel(script: &hal::TouchScript, scale: u32) -> hal::TouchScript {
    let n = scale as u16;
    script
        .iter()
        .map(|points| points.iter().map(|&(x, y)| (x * n, y * n)).collect())
        .collect()
}

/// Loads a `.wasm` and calls `run`.
///
/// I2C responses come from the file named by the `WASMICON_I2C_REPLAY`
/// environment variable.
///
/// # Errors
/// Decoding, validation, instantiation or execution failed.
pub fn run_wasm(wasm: &[u8], trace: bool) -> Result<Outcome, Error> {
    // Do not silently turn a configuration mistake into "no sensor": print the reason.
    let replay = match std::env::var("WASMICON_I2C_REPLAY") {
        Err(_) => Vec::new(),
        Ok(path) => match load_i2c_replay(std::path::Path::new(&path)) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("wasmicon: cannot read WASMICON_I2C_REPLAY={path}: {e}");
                Vec::new()
            }
        },
    };
    run_wasm_with(wasm, trace, replay)
}

/// Run options.
#[derive(Clone, Default)]
pub struct Options {
    /// Whether to collect the trace.
    pub trace: bool,
    /// Responses returned to I2C reads, in order. Empty means `Nack`.
    pub i2c_replay: Vec<Vec<u8>>,
    /// Makes SPI return `unsupported`, as a port without SPI does, to test the
    /// failure path.
    pub spi_unsupported: bool,
    /// Assets the guest may open, as `(name, body)`: the files behind the
    /// `[assets]` table of `wasmicon.toml` (docs/app-workflow.md §3.10).
    pub assets: Vec<(String, Vec<u8>)>,
    /// Removes the mock display, as on a firmware without one, so the display
    /// imports do not link (docs/device-layer.md §6).
    pub no_display: bool,
    /// Size of the mock display; `None` is `hal::MOCK_DISPLAY` (320x240).
    pub display_size: Option<(u32, u32)>,
    /// Panel pixels per guest pixel on the mock display, as a board's
    /// `scale=` (docs/TODO.md §6-10); `None` is 1, or the `display` entry's.
    /// The picture and the touch script stay in panel pixels.
    pub display_scale: Option<u32>,
    /// The config slot's display entry, as a board would read it
    /// (docs/device-layer.md §5.2). An ILI9341 entry runs that backend over
    /// the mock SPI and GPIO instead of the mock display.
    pub display: Option<wasmicon_port::roles::DisplayConfig>,
    /// Records the GPIO and SPI output (`Outcome::bus_log`).
    pub bus_log: bool,
    /// Removes the mock touch panel, as on a firmware without touch, so the
    /// touch imports do not link (docs/device-layer.md §6).
    pub no_touch: bool,
    /// What the mock touch panel reports, one entry per read
    /// (`parse_touch_script`). Empty means nothing touches it.
    pub touch_script: hal::TouchScript,
    /// Compiles the module with the JIT tier before running it, as a board
    /// does for an app with `[runtime] jit = true` (docs/decisions.md A-14).
    pub jit: bool,
    /// What `uart.port` index 1 answers its reads with, one reply per read
    /// (`parse_uart_replay`). `None` makes it a loopback of its own writes.
    pub uart_replay: Option<Vec<hal::UartReply>>,
    /// Where `console.write` bytes go besides `Outcome::console`.
    pub console_echo: hal::ConsoleEcho,
    /// What `console.read` reads.
    pub console_input: hal::ConsoleInput,
}

/// Runs with explicit recorded I2C responses.
///
/// # Errors
/// Decoding, validation, instantiation or execution failed.
pub fn run_wasm_with(wasm: &[u8], trace: bool, i2c_replay: Vec<Vec<u8>>) -> Result<Outcome, Error> {
    run_wasm_opts(
        wasm,
        Options {
            trace,
            i2c_replay,
            spi_unsupported: false,
            assets: Vec::new(),
            no_display: false,
            display_size: None,
            display_scale: None,
            display: None,
            bus_log: false,
            no_touch: false,
            touch_script: Vec::new(),
            jit: false,
            uart_replay: None,
            console_echo: hal::ConsoleEcho::Quiet,
            console_input: hal::ConsoleInput::Nothing,
        },
    )
}

/// Runs with explicit options.
///
/// # Errors
/// Decoding, validation, instantiation or execution failed.
pub fn run_wasm_opts(wasm: &[u8], opts: Options) -> Result<Outcome, Error> {
    let (outcome, result) = run_wasm_capture(wasm, opts);
    result?;
    Ok(outcome)
}

/// Runs and returns the collected trace even on failure.
///
/// `run_wasm_opts` returns failures as `Err`, which discards the trace
/// collected up to that point. A trap is exactly when the trace matters (only
/// it shows at which host call the runs diverged), so this entry point returns
/// both. `wasmicon run --trace` uses it.
///
/// When the second element is `Err`, the first still holds every line up to
/// the failure.
///
/// # Panics
/// When `opts.assets` has a name outside the grammar, a duplicate, or more
/// than eight entries, or when `opts.touch_script` has a point outside the
/// mock display (`touch_outside`). The CLI checks both before it gets here.
pub fn run_wasm_capture(wasm: &[u8], opts: Options) -> (Outcome, Result<(), Error>) {
    let scale = scale_of(&opts);
    let (trace, i2c_replay, spi_unsupported) = (opts.trace, opts.i2c_replay, opts.spi_unsupported);
    // The same image the CLI writes to a board (docs/app-workflow.md §3.10),
    // so the host and the boards read one layout.
    let image = match assets::image(&opts.assets) {
        Ok(image) => image,
        Err(e) => panic!("invalid assets list: {}", e.reason()),
    };
    let dir = match assets::directory(&image) {
        Ok(dir) => dir,
        Err(e) => panic!("the assets image does not parse: {}", e.reason()),
    };
    let size = opts.display_size.unwrap_or(hal::MOCK_DISPLAY);
    // The script is in guest pixels, as a board's trace records the points
    // (docs/device-layer.md §11.5), so `trace replay --touch` replays as is.
    // The mock reports panel pixels, like a board's controller, and `Hal`
    // divides them again.
    let guest = (size.0 / scale, size.1 / scale);
    if let Some((i, x, y)) = touch_outside(&opts.touch_script, guest) {
        panic!(
            "touch script entry {i}: ({x}, {y}) is outside the {}x{} display",
            guest.0, guest.1
        );
    }
    let touch_script = script_on_panel(&opts.touch_script, scale);
    let mut buf = vec![0u8; ARENA];
    let mut scratch_buf = vec![0u8; SCRATCH];
    let mut arena = Arena::new(&mut buf);
    let mut scratch = Arena::new(&mut scratch_buf);
    // The host is looser than every board (max_memory_pages = 65536). To check
    // against a board's limits use profile::<board>.config
    // (docs/app-workflow.md §4.3).
    let cfg = wasmicon_port::profile::HOST.config;

    let mut hal = Hal::new(
        hal::HostBoard::new()
            .with_i2c_replay(i2c_replay)
            .with_spi_unsupported(spi_unsupported)
            .with_display(!opts.no_display)
            .with_display_size(size)
            .with_touch(!opts.no_touch)
            .with_touch_script(touch_script)
            .with_bus_log(opts.bus_log)
            .with_uart_replay(opts.uart_replay)
            .with_console_echo(opts.console_echo)
            .with_console_input(opts.console_input)
            .with_assets(image),
        trace,
    )
    .with_roles(hal::host_roles())
    .with_display(opts.display)
    .with_assets(dir);
    if opts.display_scale.is_some() {
        hal = hal.with_scale(scale);
    }

    // A failure before the guest starts (decode / validate / Exec / instantiate)
    // leaves the trace empty; a failure afterwards leaves every line so far in
    // hal. One block folds both into the same shape.
    let mut usage = None;
    let result: Result<(), Error> = 'guest: {
        let m = match decode::decode(wasm, &mut arena) {
            Ok(m) => m,
            Err(e) => break 'guest Err(e),
        };
        let v = match validate::validate(&m, &cfg, &mut arena, &mut scratch) {
            Ok(v) => v,
            Err(e) => break 'guest Err(e),
        };
        usage = Some(Usage::of_module(&v));
        // Exec must be allocated before linear memory (the rest of the arena).
        let mut exec = match Exec::new(&cfg, &mut arena) {
            Ok(e) => e,
            Err(e) => break 'guest Err(e),
        };
        // Before `instantiate`, which hands the rest of the arena to memory.
        let compiled = if opts.jit {
            match jit::compile(&m, &v, &mut arena, &mut scratch) {
                Ok(c) => Some(c),
                Err(e) => break 'guest Err(e),
            }
        } else {
            None
        };
        let mut inst = match instantiate(m, v, &cfg, &mut arena, &mut hal) {
            Ok(i) => i,
            Err(e) => break 'guest Err(e),
        };
        inst.jit = compiled;

        let ran = 'run: {
            if let Some(start) = inst.module.start
                && let Err(e) = invoke(&mut inst, &mut exec, &mut hal, start, &[], &mut [])
            {
                break 'run Err(e);
            }
            let Some(run) = inst.export_func("run") else {
                break 'run Err(Error::Unlinkable(
                    "missing export `run` (docs/abi-spec.md §3.3)",
                ));
            };
            invoke(&mut inst, &mut exec, &mut hal, run, &[], &mut [])
        };

        // docs/abi-spec.md §5.2, §6.6: once `run` returns (even by a trap), drop
        // every remaining handle. Called at the same point as on the board ports.
        // No trace line is added (`Hal::release_all`).
        hal.release_all();
        if let Some(u) = usage.as_mut() {
            let peak = exec.peak();
            u.max_call_depth = peak.call_depth;
            u.operand_stack_slots = peak.operand_slots;
        }
        ran
    };

    let outcome = Outcome {
        trace: hal.board_mut().trace_output().to_string(),
        usage,
        frame: hal.board_mut().frame().cloned(),
        bus_log: hal.board_mut().bus_log().to_vec(),
        console: hal.board_mut().console_output().to_vec(),
    };
    (outcome, result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uart_replay_bytes_are_two_hex_digits_each() {
        let two = HexToken::TwoDigits;
        assert_eq!(hex_bytes("67 54 C0", two), Some(vec![0x67, 0x54, 0xc0]));
        for bad in ["7", "a", "+a", "0x12", "123", "00a", "zz"] {
            assert_eq!(hex_bytes(bad, two), None, "{bad}");
        }
    }

    #[test]
    fn i2c_replay_bytes_are_what_from_str_radix_reads() {
        let radix = HexToken::Radix;
        assert_eq!(
            hex_bytes("0 a +a 7F 00ff 67", radix),
            Some(vec![0, 0x0a, 0x0a, 0x7f, 0xff, 0x67])
        );
        for bad in ["-1", "100", "0x12", "zz", "+", "a,b"] {
            assert_eq!(hex_bytes(bad, radix), None, "{bad}");
        }
    }

    #[test]
    fn i2c_and_uart_replays_read_two_digit_lines_alike() {
        let text = "# comment\n\n  67 54 c0  \n";
        let path = std::env::temp_dir().join(format!("wasmicon-replay-{}.txt", std::process::id()));
        std::fs::write(&path, text).expect("writes the replay");
        let i2c = load_i2c_replay(&path);
        let _ = std::fs::remove_file(&path);
        assert_eq!(i2c.expect("parses"), [vec![0x67, 0x54, 0xc0]]);
        assert!(matches!(
            parse_uart_replay(text).expect("parses").as_slice(),
            [hal::UartReply::Bytes(b)] if b == &[0x67, 0x54, 0xc0]
        ));
        assert_eq!(parse_uart_replay("# x\n+a\n").err().map(|e| e.0), Some(2));
        // The I2C replay reads one-digit and `+` bytes as it always did.
        let path =
            std::env::temp_dir().join(format!("wasmicon-replay-short-{}.txt", std::process::id()));
        std::fs::write(&path, "0 a +a\n").expect("writes the replay");
        let i2c = load_i2c_replay(&path);
        let _ = std::fs::remove_file(&path);
        assert_eq!(i2c.expect("parses"), [vec![0, 0x0a, 0x0a]]);
    }
}
