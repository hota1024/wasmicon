//! `wasmicon`: the one tool app authors touch (docs/app-workflow.md §4).
//!
//! Stage 0 (`new` / `check` / `run` / `monitor` / `trace diff` / `doctor`) and
//! stage 1 (`pack` / `deploy` / `assets pack` / `assets write`) of
//! docs/app-workflow.md §5 are implemented. `size` stays
//! `tools/measure-size.sh` (remaining work: docs/TODO.md §5).
//! Arguments are parsed by hand with a `USAGE` constant, as in `wasmicon-gen`.

use anyhow::{Context, Result, bail};
use std::path::PathBuf;
use std::process::ExitCode;

use wasmicon_cli::{
    assets, boards, check, console, deploy, doctor, manifest, monitor, new as new_cmd, pack,
    run as run_cmd, slots, trace, ui,
};
use wasmicon_port::profile::Profile;

const USAGE: &str = "\
wasmicon - check, run and deploy Wasmicon apps

Usage:
    wasmicon <command> [options]

Commands:
    new <dir>                write an app scaffold
    check <app.wasm>         check that the app runs on a board
    run <app.wasm>           run on the host port (mock HAL)
    pack <app.wasm>          build the slot image the firmware reads
    deploy <app.wasm>        check, then flash to the board's app slot
    assets pack              build the assets slot image from [assets] in wasmicon.toml
    assets write             build it and flash it to the board's assets slot
    monitor                  open the serial port and capture the trace
    trace diff <a> <b>       compare the traces in two serial captures
    trace replay <log>       extract the I2C responses (or the touch / UART reads) from a hardware trace
    doctor                   report which tools are installed
    boards                   list the serial devices connected and what each one is
    slots <app.wasm>         how much of each board's app slot (flash) and arena (RAM) the app takes
    fw install [<ver>]       download a release's firmware for a board (default: [firmware])
    fw build [<ver>]         build a firmware on this machine, with chosen display drivers
    fw list                  the firmware builds on this machine (releases and local builds)
    fw flash [<build>]       flash an installed build (default: the [firmware] pin's); the only
                             command that writes firmware
    fw current               read the build on the board, with no firmware running
    fw release-build <ver>   build a release's firmware files, from a source tree (CI)
    fw manifest <dir> <ver>  write manifest.toml for the files fw release-build left (CI)

Options for new:
    --lang <rust|as>         language (default: rust)
    --board <name>           written to [defaults] board in wasmicon.toml
    --hal <dir>              where the bindings are (default: search upward)

Options for check:
    --board <name>           board to check against
                             rp2040 / rp2350 / esp32s3 / esp32s3-psram /
                             esp32s3-lcd2 / esp32c5 / esp32p4 /
                             esp32p4-psram / host
                             default: [defaults] board in wasmicon.toml,
                             otherwise every board

Options for slots:
    --board <name>           a board to show (repeatable; default: every board with an app slot)
    --jit / --no-jit         count the JIT code in the arena (default: [runtime] jit)

Options for pack:
    -o <file>                output path (default: <input>.bin)
    --board <name>           check that the image fits the slot and print the flash command
    --jit / --no-jit         ask the firmware for the JIT tier, or not (default: [runtime] jit, else off)

Options for deploy:
    --board <name>           target board (default: [defaults] board in wasmicon.toml)
    --no-run                 flash only; do not reset
    --monitor                flash, reset and capture the trace: over RTT with probe-rs
                             on the ESP32 boards, from UART0 on the Pico boards. Needs a
                             firmware built with the trace (fw install --variant trace);
                             stops early on one without (`trace=off`)
    --elf <firmware.elf>     with --monitor on an ESP32 board: the firmware's ELF
                             (default: the installed build the board names, `fw current`)
    --uart                   with --monitor on an ESP32 board: capture UART0 instead
                             (a firmware built with trace-uart)
    -o <file>                where --monitor writes the capture
    --port <dev>             serial port (default: pick from /dev/cu.usb*)
    --flash-baud <n>         flashing speed for espflash boards
                             (default: espflash's, 115200 unless ESPFLASH_BAUD is set)
    --ser <serial>           the Pico to write, by USB serial number (picotool boards;
                             default: the one picotool finds)
    --idle <secs>            --monitor stops after this much silence (default: 3; 0 disables)
    --timeout <secs>         --monitor overall limit (default: none)

Options for fw install:
    --board <name>           the board (default: [defaults] board in wasmicon.toml)
    --variant <v>            trace, trace+jit, notrace, notrace+jit or all
                             (default: notrace, or notrace+jit with [runtime] jit;
                             deploy --monitor and monitor --board need a trace one)

Options for fw build:
    --board <name>           the board (default: [defaults] board in wasmicon.toml)
    --variant <v>            trace, trace+jit, notrace or notrace+jit (default: as fw install)
    --backends <list>        the display drivers to build in, comma-separated, or `none`
                             (default: every driver of the board; the touch panels come
                             with their display's)
    --source <dir>           build this source tree (default: fetch the tag v<ver>);
                             one with uncommitted changes is built but not stored
    --replace                replace a stored build of the same ID whose bytes differ
                             (another toolchain, say); without it that is refused

Options for fw flash and fw current:
    --board <name>           the board (default: [defaults] board in wasmicon.toml); fw flash
                             uses it only without a build, to take the [firmware] pin's
    --port <dev>             serial port of an espflash board
    --ser <serial>           USB serial number of a Pico

Options for assets pack:
    -o <file>                output path (default: assets.bin next to wasmicon.toml)
    --board <name>           check that the image fits the assets slot and print the flash command

Options for assets write:
    --board <name>           target board (default: [defaults] board in wasmicon.toml)
    --port <dev>             serial port (default: pick from /dev/cu.usb*)
    --flash-baud <n>         flashing speed for espflash boards
                             (default: espflash's, 115200 unless ESPFLASH_BAUD is set)
    --ser <serial>           the Pico to write, by USB serial number (picotool boards;
                             default: the one picotool finds)

Options for monitor:
    --board <name>           an ESP32 board: reset it and read the trace over RTT with
                             probe-rs. Without it, UART0 is read (the Pico boards, and
                             an ESP32 firmware built with trace-uart). The firmware must
                             be built with the trace (fw install --variant trace)
    --elf <firmware.elf>     with --board: the firmware's ELF (default: the installed
                             build the board names, `fw current`)
    --uart                   with --board: read UART0 instead of RTT
    --port <dev>             serial port (default: pick from /dev/cu.usb*; for UART0
                             the board's own USB ports are left out)
    --baud <n>               UART0 baud rate (default: 921600, UART0 in every port)
    --console                read the board's USB console instead: the app's console
                             output and the firmware's lines, no trace. Waits for the
                             board and follows it across resets. At a terminal, what
                             you type goes to the app (console.read), and only
                             --idle ends it on silence
    -o <file>                also write to this file besides stdout
    --idle <secs>            stop after this much silence (default: 3; 0 disables)
    --timeout <secs>         overall limit (default: none)

Options for trace diff:
    --ignore <text>          drop the trace lines containing <text> from both logs
                             before comparing (repeatable; for timings and the like)

Options for trace replay:
    -o <file>                output path (default: stdout), in the form run --i2c-replay reads
    --touch                  extract the touch reads instead, in the form run --touch-script reads
    --uart                   extract the UART reads instead, in the form run --uart-replay reads
    --console                extract the console reads instead, in the form run --console-replay reads

Options for run:
    --trace                  print every host call in the docs/abi-spec.md §9 format
    --i2c-replay <file>      recorded I2C responses (the host has no sensor)
    --uart-replay <file>     a board's UART reads to replay (default: UART 1 loops its writes back)
    --console-replay <file>  a board's console reads to replay (default: the console reads stdin)
    --asset <name>=<file>    serve <file> as the asset <name> (repeatable; on top of [assets])
    --display-out <file>     write the mock display's picture (after the last present) as a PNG
    --display-size <W>x<H>   size of the mock display (default 320x240; the Tab5 panel is 720x1280)
    --display-scale <n>      panel pixels per guest pixel on the mock display, 1 to 4 (default 1)
    --touch-script <file>    what the mock touch panel reports, one line per read (`-` or `x,y ...`)
    --jit / --no-jit         compile at load time, or interpret (default: [runtime] jit, else off)

Common:
    -h, --help               this help
    -V, --version            print the version
    --color <when>           style the output: auto (default; only on a terminal), always
                             or never. NO_COLOR and CLICOLOR_FORCE are honored with auto.
                             Traces and other data are never styled

`wasmicon.toml` is read when present (searched upward from the current directory).
`[requirements] pin-roles` is cross-checked against `[board.<name>.roles]`, and
deploy writes the wiring table to the device's config slot together with the app
(the firmware has no default table). `[assets]` names the read-only data the app
opens: run serves the files, assets write flashes them (deploy leaves them alone).

The check uses the real runtime's decode / validate and the import table generated
from wit/. The host is more permissive than every board, so only a check with
`--board <name>` shows that the app runs on hardware (docs/app-workflow.md §4.3).
";

fn main() -> ExitCode {
    match dispatch() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            ui::errln!("{} {e:#}", ui::bad("wasmicon:"));
            ExitCode::FAILURE
        }
    }
}

/// `Ok(true)` when the command passes. A usage error is `Err`.
fn dispatch() -> Result<bool> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    ui::init(ui::take_color(&mut args)?);
    let mut args = args.into_iter();
    let Some(cmd) = args.next() else {
        ui::out!("{USAGE}");
        return Ok(true);
    };

    match cmd.as_str() {
        "-h" | "--help" => {
            ui::out!("{USAGE}");
            Ok(true)
        }
        "-V" | "--version" => {
            ui::outln!("wasmicon {}", env!("CARGO_PKG_VERSION"));
            Ok(true)
        }
        "new" => new_cmd::run(&parse_new(args)?),
        "check" => check::run(&parse_check(args)?),
        "run" => run_cmd::run(&parse_run(args)?),
        "pack" => pack::run(&parse_pack(args)?),
        "deploy" => deploy::run(&parse_deploy(args)?),
        "monitor" => match parse_monitor(args)? {
            Monitor::Uart(o) => monitor::run(&o),
            Monitor::Console(o) => console::run(&o),
            Monitor::Rtt { board, elf, opts } => {
                let target =
                    monitor::rtt_target(board, elf.as_deref(), opts.port.as_deref(), false)?;
                monitor::report(&monitor::run_rtt(&target, &opts)?, opts.source, false)
            }
        },
        "trace" => match parse_trace(args)? {
            TraceCmd::Diff(o) => trace::diff(&o),
            TraceCmd::Replay(o) => trace::replay(&o),
        },
        "assets" => match parse_assets(args)? {
            AssetsCmd::Pack(o) => assets::pack(&o),
            AssetsCmd::Write(o) => assets::write(&o),
        },
        "doctor" => doctor::run(),
        "boards" => match args.next().as_deref() {
            None => boards::run(),
            Some("-h" | "--help") => help(),
            Some(other) => bail!("`boards` takes no argument: `{other}`\n\n{USAGE}"),
        },
        "slots" => slots::run(&parse_slots(args)?),
        "fw" => fw_cmd(args),
        other if other.starts_with('-') => {
            bail!("unknown option `{other}`\n\n{USAGE}")
        }
        other => bail!("unknown command `{other}`\n\n{USAGE}"),
    }
}

fn parse_new(args: impl Iterator<Item = String>) -> Result<new_cmd::Options> {
    let mut dir: Option<PathBuf> = None;
    let mut lang = new_cmd::Lang::Rust;
    let mut board: Option<String> = None;
    let mut hal: Option<PathBuf> = None;

    let mut args = args.peekable();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--lang" => {
                lang = new_cmd::Lang::parse(&args.next().context("--lang needs a value")?)?;
            }
            "--board" => board = Some(args.next().context("--board needs a value")?),
            "--hal" => hal = Some(PathBuf::from(args.next().context("--hal needs a value")?)),
            "-h" | "--help" => help(),
            other if other.starts_with('-') => bail!("unknown option `{other}`\n\n{USAGE}"),
            other => {
                if dir.is_some() {
                    bail!("only one directory can be created: `{other}`");
                }
                dir = Some(PathBuf::from(other));
            }
        }
    }

    let dir = dir.context("pass the directory to create\n\n".to_string() + USAGE)?;
    Ok(new_cmd::Options {
        dir,
        lang,
        board,
        hal,
    })
}

fn parse_slots(args: impl Iterator<Item = String>) -> Result<slots::Options> {
    let mut path: Option<PathBuf> = None;
    let mut boards = Vec::new();
    let mut jit: Option<bool> = None;

    let mut args = args.peekable();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--board" => {
                let name = args.next().context("--board needs a value")?;
                boards.push(pack::resolve_board(&name)?);
            }
            "--jit" => jit = Some(true),
            "--no-jit" => jit = Some(false),
            "-h" | "--help" => help(),
            other if other.starts_with('-') => bail!("unknown option `{other}`\n\n{USAGE}"),
            other => {
                if path.is_some() {
                    bail!("only one .wasm at a time: `{other}`");
                }
                path = Some(PathBuf::from(other));
            }
        }
    }

    let path = path.context("pass the .wasm to measure\n\n".to_string() + USAGE)?;
    // The tier the firmware runs the app with: `[runtime] jit` unless the
    // command line says otherwise, as for `run` and `pack`.
    let manifest = find_manifest()?;
    let jit = jit.unwrap_or_else(|| manifest.as_ref().is_some_and(|m| m.jit));
    Ok(slots::Options {
        path,
        boards,
        jit,
        manifest,
    })
}

fn parse_check(args: impl Iterator<Item = String>) -> Result<check::Options> {
    let mut path: Option<PathBuf> = None;
    let mut board: Option<String> = None;

    let mut args = args.peekable();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--board" => board = Some(args.next().context("--board needs a value")?),
            "-h" | "--help" => help(),
            other if other.starts_with('-') => bail!("unknown option `{other}`\n\n{USAGE}"),
            other => {
                if path.is_some() {
                    bail!("only one .wasm can be checked: `{other}`");
                }
                path = Some(PathBuf::from(other));
            }
        }
    }

    let path = path.context("pass the .wasm to check\n\n".to_string() + USAGE)?;
    // `wasmicon.toml` is searched upward from the current directory (like
    // cargo). It is optional.
    let manifest = find_manifest()?;
    // Without `--board`, use the default from the manifest.
    let board = board.or_else(|| manifest.as_ref().and_then(|m| m.default_board.clone()));
    Ok(check::Options {
        path,
        board,
        manifest,
    })
}

/// Searches upward from the current directory for `wasmicon.toml`
/// (docs/app-workflow.md §4.7).
fn find_manifest() -> Result<Option<manifest::Manifest>> {
    let cwd = std::env::current_dir().context("cannot determine the current directory")?;
    manifest::find(&cwd)
}

fn parse_run(args: impl Iterator<Item = String>) -> Result<run_cmd::Options> {
    let mut path: Option<PathBuf> = None;
    let mut trace_on = false;
    let mut i2c_replay: Option<PathBuf> = None;
    let mut uart_replay: Option<PathBuf> = None;
    let mut console_replay: Option<PathBuf> = None;
    let mut overrides: Vec<(String, PathBuf)> = Vec::new();
    let mut display_out: Option<PathBuf> = None;
    let mut display_size: Option<(u32, u32)> = None;
    let mut display_scale: Option<u32> = None;
    let mut touch_script: Option<PathBuf> = None;
    let mut jit: Option<bool> = None;

    let mut args = args.peekable();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--trace" => trace_on = true,
            "--jit" => jit = Some(true),
            "--no-jit" => jit = Some(false),
            "--i2c-replay" => {
                let v = args.next().context("--i2c-replay needs a value")?;
                i2c_replay = Some(PathBuf::from(v));
            }
            "--uart-replay" => {
                let v = args.next().context("--uart-replay needs a file")?;
                uart_replay = Some(PathBuf::from(v));
            }
            "--console-replay" => {
                let v = args.next().context("--console-replay needs a file")?;
                console_replay = Some(PathBuf::from(v));
            }
            "--display-out" => {
                let v = args.next().context("--display-out needs a file")?;
                display_out = Some(PathBuf::from(v));
            }
            "--display-size" => {
                let v = args.next().context("--display-size needs <W>x<H>")?;
                display_size = Some(parse_display_size(&v)?);
            }
            "--display-scale" => {
                let v = args.next().context("--display-scale needs a number")?;
                display_scale = Some(parse_display_scale(&v)?);
            }
            "--touch-script" => {
                let v = args.next().context("--touch-script needs a file")?;
                touch_script = Some(PathBuf::from(v));
            }
            "--asset" => {
                let v = args.next().context("--asset needs <name>=<file>")?;
                let Some((name, file)) = v.split_once('=') else {
                    bail!("--asset takes <name>=<file>, got `{v}`");
                };
                if !wasmicon_port::assets::valid_name(name.as_bytes()) {
                    bail!(
                        "`{name}` is not a valid asset name (1 to {} of a-z / 0-9 / - / _ / ., \
                         starting with a letter or a digit)",
                        wasmicon_port::assets::MAX_NAME
                    );
                }
                overrides.push((name.to_string(), PathBuf::from(file)));
            }
            "-h" | "--help" => help(),
            other if other.starts_with('-') => bail!("unknown option `{other}`\n\n{USAGE}"),
            other => {
                if path.is_some() {
                    bail!("only one .wasm can be run: `{other}`");
                }
                path = Some(PathBuf::from(other));
            }
        }
    }

    let path = path.context("pass the .wasm to run\n\n".to_string() + USAGE)?;
    // As `check` / `deploy` refuse it for a board (docs/TODO.md §6-10).
    if let Some(n) = display_scale {
        let (w, h) = display_size.unwrap_or(wasmicon_host::hal::MOCK_DISPLAY);
        if w % n != 0 || h % n != 0 {
            bail!("--display-scale {n} does not divide the {w}x{h} display");
        }
    }
    // Without `--i2c-replay`, use the manifest default (already resolved
    // relative to the manifest's directory). The `[assets]` table is the
    // base that `--asset` overrides by name.
    //
    // An unreadable manifest is never ignored. The manifest is
    // `deny_unknown_fields`, so a misspelling such as `i2c_replay` makes
    // `load` fail. Dropping that error would run without a replay and
    // silently diverge from the recorded trace, which is exactly the "I set
    // it but it has no effect" failure `manifest.rs` warns about (`check` and
    // `deploy` propagate the error with `?`; this path once dropped it).
    let manifest = find_manifest()?;
    let i2c_replay = match i2c_replay {
        Some(p) => Some(p),
        None => manifest.as_ref().and_then(|m| m.default_i2c_replay.clone()),
    };
    let uart_replay = match uart_replay {
        Some(p) => Some(p),
        None => manifest
            .as_ref()
            .and_then(|m| m.default_uart_replay.clone()),
    };
    let jit = jit.unwrap_or_else(|| manifest.as_ref().is_some_and(|m| m.jit));
    let mut assets = manifest.map(|m| m.assets).unwrap_or_default();
    for (name, file) in overrides {
        assets.insert(name, file);
    }
    if assets.len() > wasmicon_port::assets::MAX_ENTRIES {
        bail!(
            "{} assets, more than the {} the slot holds",
            assets.len(),
            wasmicon_port::assets::MAX_ENTRIES
        );
    }
    Ok(run_cmd::Options {
        path,
        trace: trace_on,
        i2c_replay,
        uart_replay,
        console_replay,
        assets: assets.into_iter().collect(),
        display_out,
        display_size,
        display_scale,
        touch_script,
        jit,
    })
}

/// 1 to `MAX_SCALE`, as a board's `scale`.
fn parse_display_scale(v: &str) -> Result<u32> {
    let max = wasmicon_port::roles::MAX_SCALE;
    match v.parse::<u32>() {
        Ok(n) if v.bytes().all(|b| b.is_ascii_digit()) && (1..=max).contains(&n) => Ok(n),
        _ => bail!("--display-scale takes 1 to {max}, got `{v}`"),
    }
}

/// `<W>x<H>`, each 1 to 4096: the mock keeps two RGB565 buffers of that size.
fn parse_display_size(v: &str) -> Result<(u32, u32)> {
    // Digits only: `u32::from_str` would also take a leading `+`.
    let parse = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| s.parse::<u32>().ok())
            .flatten()
            .filter(|n| (1..=4096).contains(n))
    };
    match v.split_once('x') {
        Some((w, h)) => match (parse(w), parse(h)) {
            (Some(w), Some(h)) => Ok((w, h)),
            _ => bail!("--display-size takes <W>x<H>, each 1 to 4096, got `{v}`"),
        },
        None => bail!("--display-size takes <W>x<H>, got `{v}`"),
    }
}

fn parse_deploy(args: impl Iterator<Item = String>) -> Result<deploy::Options> {
    let mut path: Option<PathBuf> = None;
    let mut board: Option<String> = None;
    let mut no_run = false;
    let mut monitor = false;
    let mut out: Option<PathBuf> = None;
    let mut port: Option<PathBuf> = None;
    let mut flash_baud = None;
    let mut ser = None;
    let mut idle = Some(monitor::DEFAULT_IDLE);
    let mut timeout = None;
    let mut elf: Option<PathBuf> = None;
    let mut uart = false;
    // The options that only shape the `--monitor` capture, by name.
    let mut capture_only: Vec<&str> = Vec::new();

    let mut args = args.peekable();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--flash-baud" => flash_baud = Some(parse_flash_baud(args.next())?),
            "--ser" => ser = Some(args.next().context("--ser needs a value")?),
            "--idle" => {
                idle = parse_secs("--idle", args.next())?;
                capture_only.push("--idle");
            }
            "--timeout" => {
                timeout = parse_secs("--timeout", args.next())?;
                capture_only.push("--timeout");
            }
            "--board" => board = Some(args.next().context("--board needs a value")?),
            "--no-run" => no_run = true,
            "--monitor" => monitor = true,
            "--elf" => {
                elf = Some(PathBuf::from(
                    args.next().context("--elf needs the firmware's ELF")?,
                ));
                capture_only.push("--elf");
            }
            "--uart" => {
                uart = true;
                capture_only.push("--uart");
            }
            "-o" => {
                out = Some(PathBuf::from(args.next().context("-o needs a value")?));
                capture_only.push("-o");
            }
            "--port" => port = Some(PathBuf::from(args.next().context("--port needs a value")?)),
            "-h" | "--help" => help(),
            other if other.starts_with('-') => bail!("unknown option `{other}`\n\n{USAGE}"),
            other => {
                if path.is_some() {
                    bail!("only one .wasm can be deployed: `{other}`");
                }
                path = Some(PathBuf::from(other));
            }
        }
    }

    let path = path.context("pass the .wasm to deploy\n\n".to_string() + USAGE)?;
    // Accepting them silently would let someone wait for a capture (or a
    // file) that never comes.
    if let Some(opt) = capture_only.first()
        && (!monitor || no_run)
    {
        bail!("{opt} shapes the --monitor capture; it needs --monitor without --no-run");
    }
    Ok(deploy::Options {
        path,
        board,
        manifest: find_manifest()?,
        no_run,
        monitor,
        out,
        port,
        flash_baud,
        idle,
        timeout,
        ser,
        elf,
        uart,
    })
}

/// A number of seconds for `--idle` / `--timeout`. 0 means none: never stop
/// on silence, or no overall limit.
fn parse_secs(name: &str, v: Option<String>) -> Result<Option<std::time::Duration>> {
    let v = v.with_context(|| format!("{name} needs a value"))?;
    let secs: u64 = v
        .parse()
        .with_context(|| format!("{name} is not a number: `{v}`"))?;
    Ok((secs > 0).then(|| std::time::Duration::from_secs(secs)))
}

/// `--flash-baud`'s value. 0 is refused: espflash would fail after
/// connecting, with a message about the ROM loader.
fn parse_flash_baud(v: Option<String>) -> Result<u32> {
    let v = v.context("--flash-baud needs a value")?;
    match v.parse::<u32>() {
        Ok(0) | Err(_) => bail!("--flash-baud is not a positive number: `{v}`"),
        Ok(b) => Ok(b),
    }
}

fn parse_pack(args: impl Iterator<Item = String>) -> Result<pack::Options> {
    let mut path: Option<PathBuf> = None;
    let mut out: Option<PathBuf> = None;
    let mut board: Option<String> = None;
    let mut jit: Option<bool> = None;

    let mut args = args.peekable();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--jit" => jit = Some(true),
            "--no-jit" => jit = Some(false),
            "-o" => out = Some(PathBuf::from(args.next().context("-o needs a value")?)),
            "--board" => board = Some(args.next().context("--board needs a value")?),
            "-h" | "--help" => help(),
            other if other.starts_with('-') => bail!("unknown option `{other}`\n\n{USAGE}"),
            other => {
                if path.is_some() {
                    bail!("only one .wasm can be packed: `{other}`");
                }
                path = Some(PathBuf::from(other));
            }
        }
    }

    let path = path.context("pass the .wasm to pack\n\n".to_string() + USAGE)?;
    // Without `--board`, use the manifest default (docs/app-workflow.md §4.7).
    // An unreadable manifest is an error, for the reason given in `parse_run`.
    // The manifest is read only for what the command line leaves open, so
    // `--board` with `--jit` / `--no-jit` works next to an unreadable one, as
    // `--board` alone did before the flag.
    let manifest = if board.is_none() || jit.is_none() {
        find_manifest()?
    } else {
        None
    };
    let jit = jit.unwrap_or_else(|| manifest.as_ref().is_some_and(|m| m.jit));
    let board = board.or_else(|| manifest.and_then(|m| m.default_board));
    Ok(pack::Options {
        path,
        out,
        board,
        jit,
    })
}

enum Monitor {
    /// UART0; `Options::source` says what `report` suspects when nothing
    /// comes.
    Uart(monitor::Options),
    Console(console::Options),
    Rtt {
        board: &'static Profile,
        elf: Option<PathBuf>,
        opts: monitor::Options,
    },
}

fn parse_monitor(args: impl Iterator<Item = String>) -> Result<Monitor> {
    let mut port: Option<PathBuf> = None;
    let mut baud = None;
    let mut use_console = false;
    let mut elf: Option<PathBuf> = None;
    let mut uart = false;
    let mut board: Option<String> = None;
    let mut out: Option<PathBuf> = None;
    let mut idle = Some(monitor::DEFAULT_IDLE);
    let mut idle_given = false;
    let mut timeout = None;

    let mut args = args.peekable();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--port" => port = Some(PathBuf::from(args.next().context("--port needs a value")?)),
            "-o" => out = Some(PathBuf::from(args.next().context("-o needs a value")?)),
            "--baud" => {
                let v = args.next().context("--baud needs a value")?;
                baud = Some(
                    v.parse()
                        .with_context(|| format!("--baud is not a number: `{v}`"))?,
                );
            }
            "--console" => use_console = true,
            "--elf" => {
                elf = Some(PathBuf::from(
                    args.next().context("--elf needs the firmware's ELF")?,
                ));
            }
            "--uart" => uart = true,
            "--board" => board = Some(args.next().context("--board needs a value")?),
            // 0 means "never stop on silence" (stop with Ctrl-C).
            "--idle" => {
                idle = parse_secs("--idle", args.next())?;
                idle_given = true;
            }
            "--timeout" => timeout = parse_secs("--timeout", args.next())?,
            "-h" | "--help" => help(),
            other => bail!("unknown option `{other}`\n\n{USAGE}"),
        }
    }

    if use_console {
        for (given, name) in [
            (board.is_some(), "--board"),
            (elf.is_some(), "--elf"),
            (uart, "--uart"),
        ] {
            if given {
                bail!(
                    "--console reads the board's USB console (the log, no trace); \
                     {name} is for the trace, pass one"
                );
            }
        }
    }
    if uart && board.is_none() {
        bail!(
            "--uart reads UART0 of the ESP32 board named with --board; without --board, \
             monitor reads UART0 already"
        );
    }
    // An ESP32 board traces over RTT (docs/decisions.md A-16); naming one
    // selects that capture unless `--uart` says the firmware traces on UART0.
    let esp_board = match board.as_deref() {
        Some(name) => {
            let p = pack::resolve_board(name)?;
            if monitor::rtt_chip(p).is_none() {
                bail!(
                    "a Pico's trace is read from UART0 without --board (`wasmicon monitor`); \
                     --board picks the RTT trace of an ESP32 board, and `{}` is not one",
                    p.name
                );
            }
            Some(p)
        }
        None => None,
    };
    if elf.is_some() && (esp_board.is_none() || uart) {
        bail!("--elf is for the RTT trace: pass an ESP32 board with --board, and no --uart");
    }
    if let (Some(board), false) = (esp_board, uart) {
        if baud.is_some() {
            bail!(
                "--baud is for UART0; the RTT trace has no baud rate (pass --uart to read UART0)"
            );
        }
        return Ok(Monitor::Rtt {
            board,
            elf,
            opts: monitor::Options {
                port,
                baud: monitor::DEFAULT_BAUD,
                out,
                idle,
                timeout,
                source: monitor::Source::Rtt,
            },
        });
    }
    if use_console {
        // A CDC device has no baud rate; taking one silently would suggest
        // it does something.
        if baud.is_some() {
            bail!("--baud is for a USB-serial adapter; the board's USB console has no baud rate");
        }
        // Typing at a terminal goes to the board (`console.read`); a
        // conversation has silences, so then only `--idle` ends it.
        let input = std::io::IsTerminal::is_terminal(&std::io::stdin());
        return Ok(Monitor::Console(console::Options {
            port,
            out,
            idle: if input && !idle_given { None } else { idle },
            timeout,
            input,
        }));
    }
    let source = if esp_board.is_some() {
        monitor::Source::UartEsp
    } else {
        monitor::Source::Uart
    };
    Ok(Monitor::Uart(monitor::Options {
        port,
        baud: baud.unwrap_or(monitor::DEFAULT_BAUD),
        out,
        idle,
        timeout,
        source,
    }))
}

enum TraceCmd {
    Diff(trace::Options),
    Replay(trace::ReplayOptions),
}

fn parse_trace(mut args: impl Iterator<Item = String>) -> Result<TraceCmd> {
    let sub = args
        .next()
        .context("trace needs a subcommand: diff or replay")?;
    // Look for help before checking the subcommand (`trace --help` used to be
    // rejected as "not diff").
    if sub == "-h" || sub == "--help" {
        help();
    }
    if sub != "diff" && sub != "replay" {
        bail!("unknown trace subcommand `{sub}` (diff or replay)");
    }
    let mut files: Vec<PathBuf> = Vec::new();
    let mut out: Option<PathBuf> = None;
    let mut ignore: Vec<String> = Vec::new();
    let mut touch = false;
    let mut uart = false;
    let mut console = false;
    while let Some(a) = args.next() {
        match a.as_str() {
            "-h" | "--help" => help(),
            "--ignore" if sub == "diff" => {
                let t = args.next().context("--ignore needs a text")?;
                // An empty text is in every line and would drop the whole trace.
                if t.is_empty() {
                    bail!("--ignore needs a non-empty text");
                }
                ignore.push(t);
            }
            "--touch" if sub == "replay" => touch = true,
            "--uart" if sub == "replay" => uart = true,
            "--console" if sub == "replay" => console = true,
            "-o" if sub == "replay" => {
                out = Some(PathBuf::from(args.next().context("-o needs a file")?));
            }
            other if other.starts_with('-') => bail!("unknown option `{other}`\n\n{USAGE}"),
            other => files.push(PathBuf::from(other)),
        }
    }
    if sub == "replay" {
        let [log] = files.as_slice() else {
            bail!("pass exactly one log to extract from (got {})", files.len());
        };
        if [touch, uart, console].iter().filter(|on| **on).count() > 1 {
            bail!("--touch, --uart and --console extract different reads; pass one");
        }
        return Ok(TraceCmd::Replay(trace::ReplayOptions {
            log: log.clone(),
            out,
            touch,
            uart,
            console,
        }));
    }
    let [a, b] = files.as_slice() else {
        bail!("pass exactly two logs to compare (got {})", files.len());
    };
    Ok(TraceCmd::Diff(trace::Options {
        a: a.clone(),
        b: b.clone(),
        ignore,
    }))
}

enum AssetsCmd {
    Pack(assets::PackOptions),
    Write(assets::WriteOptions),
}

fn parse_assets(mut args: impl Iterator<Item = String>) -> Result<AssetsCmd> {
    let sub = args
        .next()
        .context("assets needs a subcommand: pack or write")?;
    if sub == "-h" || sub == "--help" {
        help();
    }
    if sub != "pack" && sub != "write" {
        bail!("unknown assets subcommand `{sub}` (pack or write)");
    }
    let mut board: Option<String> = None;
    let mut out: Option<PathBuf> = None;
    let mut port: Option<PathBuf> = None;
    let mut flash_baud = None;
    let mut ser = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "-h" | "--help" => help(),
            "--flash-baud" if sub == "write" => flash_baud = Some(parse_flash_baud(args.next())?),
            "--ser" if sub == "write" => ser = Some(args.next().context("--ser needs a value")?),
            "--board" => board = Some(args.next().context("--board needs a value")?),
            "-o" if sub == "pack" => {
                out = Some(PathBuf::from(args.next().context("-o needs a value")?));
            }
            "--port" if sub == "write" => {
                port = Some(PathBuf::from(args.next().context("--port needs a value")?));
            }
            other => bail!("unknown option `{other}`\n\n{USAGE}"),
        }
    }
    // Both read the `[assets]` table, so the manifest is required here
    // (elsewhere it is optional).
    let manifest = find_manifest()?.context(
        "no wasmicon.toml found: assets pack / write read its [assets] table \
         (docs/app-workflow.md §4.7)",
    )?;
    let board = board.or_else(|| manifest.default_board.clone());
    Ok(if sub == "pack" {
        AssetsCmd::Pack(assets::PackOptions {
            manifest,
            board,
            out,
        })
    } else {
        AssetsCmd::Write(assets::WriteOptions {
            manifest,
            board,
            port,
            flash_baud,
            ser,
        })
    })
}

/// `wasmicon fw ...` (docs/firmware-manager.md §11).
fn fw_cmd(mut args: impl Iterator<Item = String>) -> Result<bool> {
    let sub = args.next().context(
        "fw needs a subcommand: install, build, list, flash, current, release-build or manifest",
    )?;
    match sub.as_str() {
        "-h" | "--help" => help(),
        "install" => {
            let mut version = None;
            let mut board = None;
            let mut variant = None;
            while let Some(a) = args.next() {
                match a.as_str() {
                    "--board" => board = Some(args.next().context("--board needs a value")?),
                    "--variant" => variant = Some(args.next().context("--variant needs a value")?),
                    other if other.starts_with('-') => {
                        bail!("unknown option `{other}`\n\n{USAGE}")
                    }
                    other if version.is_none() => version = Some(other.to_string()),
                    other => bail!("unexpected argument `{other}`"),
                }
            }
            // Read only for what the arguments leave open, as in `pack`; `all`
            // still names the default variant to flash, which follows
            // `[runtime] jit` and the pin.
            let project = if version.is_none()
                || board.is_none()
                || variant.as_deref().is_none_or(|v| v == "all")
            {
                find_manifest()?
            } else {
                None
            };
            // Without a version, the project's `[firmware]` pin.
            let pin = project.as_ref().and_then(|m| m.firmware.clone());
            let version = version
                .or_else(|| pin.as_ref().map(|f| f.version.clone()))
                .context("fw install needs the version, or a [firmware] pin in wasmicon.toml")?;
            let board = board
                .or_else(|| project.as_ref().and_then(|m| m.default_board.clone()))
                .context("no board: pass --board or set [defaults] board in wasmicon.toml")?;
            let p = pack::resolve_board(&board)?;
            // A `[runtime] jit` project needs the `+jit` build (docs/TODO.md §8-11);
            // a `[firmware]` pin names its variant, else the default (docs/decisions.md A-20).
            let jit = project.as_ref().is_some_and(|m| m.jit);
            let default = match &pin {
                Some(f) => wasmicon_cli::fw::Variant {
                    trace: f.trace,
                    jit,
                },
                None => wasmicon_cli::fw::Variant::default_for(jit),
            };
            let variants: Vec<wasmicon_cli::fw::Variant> = match variant.as_deref() {
                Some("all") => wasmicon_cli::fw::Variant::ALL.to_vec(),
                Some(v) => vec![wasmicon_cli::fw::Variant::parse(v)?],
                None => vec![default],
            };
            let ids: Vec<String> = variants
                .iter()
                .map(|v| wasmicon_cli::fw::build_id(&version, p, *v))
                .collect();
            let got = wasmicon_cli::fw::store::install(&version, |b| ids.contains(&b.entry.id))?;
            for b in got {
                ui::outln!(
                    "installed {}  {}",
                    ui::em(&b.entry.id),
                    ui::dim(format_args!("({} B)", b.entry.size))
                );
            }
            // With `all`, the one `fw install` would take alone.
            let first = if variants.len() == 1 {
                variants[0]
            } else {
                default
            };
            ui::outln!(
                "  flash with: {}",
                ui::cmd(format_args!(
                    "wasmicon fw flash {}",
                    wasmicon_cli::fw::build_id(&version, p, first)
                ))
            );
            if !first.trace {
                // The default variant runs faster and sends no trace
                // (docs/decisions.md A-20).
                let traced = wasmicon_cli::fw::Variant {
                    trace: true,
                    jit: first.jit,
                };
                if variants.contains(&traced) {
                    ui::outln!(
                        "  {} sends no trace; for deploy --monitor and trace diff flash\n  {}",
                        first.name(),
                        wasmicon_cli::fw::build_id(&version, p, traced)
                    );
                } else {
                    ui::outln!(
                        "  {} sends no trace; for deploy --monitor and trace diff install\n  \
                         --variant {} as well",
                        first.name(),
                        traced.name()
                    );
                }
            }
            Ok(true)
        }
        "build" => {
            let mut version = None;
            let mut board = None;
            let mut variant = None;
            let mut backends = None;
            let mut source = None;
            let mut replace = false;
            while let Some(a) = args.next() {
                match a.as_str() {
                    "--board" => board = Some(args.next().context("--board needs a value")?),
                    "--variant" => variant = Some(args.next().context("--variant needs a value")?),
                    "--backends" => {
                        backends = Some(args.next().context("--backends needs a value")?);
                    }
                    "--source" => {
                        source = Some(PathBuf::from(
                            args.next().context("--source needs a value")?,
                        ));
                    }
                    "--replace" => replace = true,
                    other if other.starts_with('-') => {
                        bail!("unknown option `{other}`\n\n{USAGE}")
                    }
                    other if version.is_none() => version = Some(other.to_string()),
                    other => bail!("unexpected argument `{other}`"),
                }
            }
            let project = if board.is_none() || variant.is_none() {
                find_manifest()?
            } else {
                None
            };
            let board = board
                .or_else(|| project.as_ref().and_then(|m| m.default_board.clone()))
                .context("no board: pass --board or set [defaults] board in wasmicon.toml")?;
            let p = pack::resolve_board(&board)?;
            if p.slot.is_none() {
                bail!("`{}` has no firmware", p.name);
            }
            // The variant `fw install` would take (an adopted default).
            let jit = project.as_ref().is_some_and(|m| m.jit);
            let variant = match (variant, project.as_ref().and_then(|m| m.firmware.as_ref())) {
                (Some(v), _) => wasmicon_cli::fw::Variant::parse(&v)?,
                (None, Some(f)) => wasmicon_cli::fw::Variant {
                    trace: f.trace,
                    jit,
                },
                (None, None) => wasmicon_cli::fw::Variant::default_for(jit),
            };
            use wasmicon_cli::fw::local;
            let backends = local::parse_backends(p, backends.as_deref())?;
            let source = match source {
                Some(s) => s,
                None => {
                    let v = version.as_deref().context(
                        "fw build needs the version to fetch, or --source <dir> for a source tree",
                    )?;
                    // Refused before the fetch, as `local::build` would.
                    if v != local::CLI_VERSION {
                        bail!(
                            "this wasmicon is `{}` and stores builds of its own version only; \
                             build `{v}` with the wasmicon of that version",
                            local::CLI_VERSION
                        );
                    }
                    local::fetch_source(v)?
                }
            };
            match local::build(&local::Options {
                board: p,
                variant,
                backends: backends.clone(),
                source,
                version,
                replace,
            })? {
                local::Outcome::Stored { id, file, size } => {
                    ui::outln!(
                        "built {}  {}",
                        ui::em(&id),
                        ui::dim(format_args!("({size} B)"))
                    );
                    ui::outln!(
                        "  display drivers: {}",
                        if backends.is_empty() {
                            "none".to_string()
                        } else {
                            backends.join(", ")
                        }
                    );
                    ui::outln!("  stored as {}", file.display());
                    ui::outln!(
                        "  flash with: {}",
                        ui::cmd(format_args!("wasmicon fw flash {id}"))
                    );
                }
                local::Outcome::Dirty { id, elf } => {
                    ui::outln!("built {} from a tree with uncommitted changes", ui::em(&id));
                    ui::outln!(
                        "{}",
                        ui::warn(
                            "  it gets no build ID of its own and is not stored \
                             (docs/firmware-manager.md §8)"
                        )
                    );
                    ui::outln!("  ELF: {}", elf.display());
                    ui::outln!(
                        "{}",
                        ui::warn("  commit the changes to build one `fw flash` takes")
                    );
                }
            }
            Ok(true)
        }
        "current" => {
            let mut board = None;
            let mut port = None;
            let mut ser = None;
            while let Some(a) = args.next() {
                match a.as_str() {
                    "--board" => board = Some(args.next().context("--board needs a value")?),
                    "--port" => {
                        port = Some(PathBuf::from(args.next().context("--port needs a value")?));
                    }
                    "--ser" => ser = Some(args.next().context("--ser needs a value")?),
                    other => bail!("unknown option `{other}`\n\n{USAGE}"),
                }
            }
            let board = match board {
                Some(b) => b,
                None => find_manifest()?
                    .and_then(|m| m.default_board)
                    .context("no board: pass --board or set [defaults] board in wasmicon.toml")?,
            };
            use wasmicon_cli::fw::current;
            let id = current::read(&current::Current {
                board: pack::resolve_board(&board)?,
                port,
                ser,
                // `fw current` leaves the firmware running.
                halt: false,
            })?;
            let (version, ..) = wasmicon_cli::fw::parse_id(&id)?;
            let installed =
                wasmicon_cli::fw::store::manifest(&version)?.is_some_and(|m| m.find(&id).is_some());
            ui::outln!(
                "{id}{}",
                if installed {
                    ""
                } else {
                    "  (not installed on this machine)"
                }
            );
            Ok(true)
        }
        "list" => {
            if let Some(extra) = args.next() {
                bail!("unexpected argument `{extra}`");
            }
            let builds = wasmicon_cli::fw::store::list()?;
            if builds.is_empty() {
                ui::outln!(
                    "no firmware installed ({})",
                    ui::cmd("wasmicon fw install <version> --board <name>")
                );
            }
            // A local build's ID is longer than a release's.
            let width = builds
                .iter()
                .map(|(_, b, _)| b.entry.id.len())
                .max()
                .unwrap_or(0);
            for (version, b, path) in builds {
                ui::outln!(
                    "{:<width$} {:<7} sha256 {}  {}",
                    b.entry.id,
                    if version.contains('+') {
                        "local"
                    } else {
                        "release"
                    },
                    &b.entry.sha256[..12.min(b.entry.sha256.len())],
                    path.display()
                );
            }
            Ok(true)
        }
        "flash" => {
            let mut id = None;
            let mut board = None;
            let mut port = None;
            let mut ser = None;
            while let Some(a) = args.next() {
                match a.as_str() {
                    "--board" => board = Some(args.next().context("--board needs a value")?),
                    "--port" => {
                        port = Some(PathBuf::from(args.next().context("--port needs a value")?));
                    }
                    "--ser" => ser = Some(args.next().context("--ser needs a value")?),
                    other if other.starts_with('-') => {
                        bail!("unknown option `{other}`\n\n{USAGE}")
                    }
                    other if id.is_none() => id = Some(other.to_string()),
                    other => bail!("unexpected argument `{other}`"),
                }
            }
            // Without a build, the one the project's `[firmware]` pin names
            // on its board (docs/firmware-manager.md §5).
            let id = match id {
                Some(id) => id,
                None => {
                    let project = find_manifest()?.filter(|m| m.firmware.is_some()).context(
                        "fw flash needs a build ID (as `fw list` prints it), or a [firmware] \
                         pin in wasmicon.toml",
                    )?;
                    let board = board.or_else(|| project.default_board.clone()).context(
                        "no board: pass --board or set [defaults] board in wasmicon.toml",
                    )?;
                    project.pinned_build(pack::resolve_board(&board)?).context(
                        "fw flash needs a build ID, or a [firmware] pin in wasmicon.toml",
                    )?
                }
            };
            wasmicon_cli::fw::flash(&wasmicon_cli::fw::Flash { id, port, ser })
        }
        "release-build" => {
            let mut version = None;
            let mut board = None;
            let mut source = PathBuf::from(".");
            let mut out = PathBuf::from("dist");
            while let Some(a) = args.next() {
                match a.as_str() {
                    "--board" => board = Some(args.next().context("--board needs a value")?),
                    "--source" => {
                        source = PathBuf::from(args.next().context("--source needs a value")?);
                    }
                    "-o" => out = PathBuf::from(args.next().context("-o needs a value")?),
                    other if other.starts_with('-') => {
                        bail!("unknown option `{other}`\n\n{USAGE}")
                    }
                    other if version.is_none() => version = Some(other.to_string()),
                    other => bail!("unexpected argument `{other}`"),
                }
            }
            wasmicon_cli::fw::release_build(&wasmicon_cli::fw::ReleaseBuild {
                version: version.context("fw release-build needs the release version")?,
                board,
                source,
                out,
            })
        }
        "manifest" => {
            let dir = PathBuf::from(args.next().context("fw manifest needs the directory")?);
            let version = args.next().context("fw manifest needs the version")?;
            if let Some(extra) = args.next() {
                bail!("unexpected argument `{extra}`");
            }
            let m = wasmicon_cli::fw::manifest::write(&dir, &version)?;
            ui::outln!(
                "{}  {} builds of {}",
                dir.join("manifest.toml").display(),
                m.builds.len(),
                m.version
            );
            Ok(true)
        }
        other => bail!(
            "unknown fw subcommand `{other}` (install, build, list, flash, current, release-build or manifest)"
        ),
    }
}

fn help() -> ! {
    ui::out!("{USAGE}");
    std::process::exit(0)
}

#[cfg(test)]
mod tests {
    use super::{parse_display_scale, parse_display_size};

    #[test]
    fn display_size_takes_width_x_height_in_range() {
        assert_eq!(parse_display_size("720x1280").unwrap(), (720, 1280));
        assert_eq!(parse_display_size("1x4096").unwrap(), (1, 4096));
        for bad in [
            "720",
            "0x240",
            "320x4097",
            "320x",
            "x240",
            "320X240",
            "-1x2",
            "+720x1280",
        ] {
            assert!(parse_display_size(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn display_scale_takes_1_to_4() {
        assert_eq!(parse_display_scale("1").unwrap(), 1);
        assert_eq!(parse_display_scale("4").unwrap(), 4);
        for bad in ["0", "5", "+2", "2x", ""] {
            assert!(parse_display_scale(bad).is_err(), "{bad}");
        }
    }
}
