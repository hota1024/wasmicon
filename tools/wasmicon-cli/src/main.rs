//! `wasmicon`: the one tool app authors touch (docs/app-workflow.md §4).
//!
//! Stage 0 (`new` / `check` / `run` / `monitor` / `trace diff` / `doctor`) and
//! stage 1 (`pack` / `deploy` / `assets pack` / `assets write`) of
//! docs/app-workflow.md §5 are implemented. `size` stays
//! `tools/measure-size.sh` (remaining work: docs/TODO.md §5).
//!
//! The command line is declared with clap's derive (`Cli`), so each command
//! has its own `--help` and every usage error names the command it is in.
//! The clap types stay in this file: each is turned into the library's own
//! `Options`, which Wasmicon Studio also builds (tools/studio-pack) and which
//! know nothing of clap. The rules clap cannot state (which `monitor` options
//! go together, the defaults `wasmicon.toml` fills in) stay in those
//! conversions.
//!
//! A usage error, from clap or from a conversion, exits with status 2; a
//! command that fails exits with 1.
#![allow(
    rustdoc::broken_intra_doc_links,
    rustdoc::invalid_html_tags,
    reason = "the doc comments on the clap types are the `--help` text, written for a \
              terminal: `[runtime] jit` is a manifest table and `<file>` a value name, \
              not a link or a tag, and Markdown escapes would show in the help"
)]

use anyhow::{Context, Result};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::OnceLock;
use std::time::Duration;

use clap::error::ErrorKind;
use clap::{ArgAction, Args, CommandFactory, FromArgMatches, Parser, Subcommand};
use wasmicon_cli::{
    assets, boards, check, console, deploy, doctor, manifest, monitor, new as new_cmd, pack,
    run as run_cmd, slots, trace, ui,
};
use wasmicon_port::profile::{self, Profile};

/// After the top-level `--help`.
const AFTER_HELP: &str = "\
`wasmicon.toml` is read when present (searched upward from the current directory).
`[requirements] pin-roles` is cross-checked against `[board.<name>.roles]`, and
deploy writes the wiring table to the device's config slot together with the app
(the firmware has no default table). `[assets]` names the read-only data the app
opens: run serves the files, assets write flashes them (deploy leaves them alone).

The check uses the real runtime's decode / validate and the import table generated
from wit/. The host is more permissive than every board, so only a check with
`--board <name>` shows that the app runs on hardware (docs/app-workflow.md §4.3).

Exit status: 0 when the command passes, 1 when it fails (an app that does not fit,
a trace that differs, a board that cannot be reached), 2 for a usage error.

`wasmicon <command> --help` lists the options of a command.";

#[derive(Parser)]
#[command(
    name = "wasmicon",
    version,
    about = "check, run and deploy Wasmicon apps",
    after_long_help = AFTER_HELP,
    // As the hand-written parser did: a repeated option takes the last value.
    args_override_self = true,
    disable_help_flag = true,
    disable_version_flag = true,
    disable_help_subcommand = true,
    // The same width wherever the help goes, so that a pipe gets it as a
    // terminal of 100 columns or more does.
    max_term_width = 100
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Cmd>,
    #[command(flatten)]
    common: Common,
}

/// The options every command takes. Declared here (rather than left to
/// clap's own) so that their help reads like the rest.
#[derive(Args)]
struct Common {
    /// this help (`-h` for a summary)
    #[arg(short, long, action = ArgAction::Help, global = true)]
    help: Option<bool>,
    /// print the version
    #[arg(short = 'V', long, action = ArgAction::Version)]
    version: Option<bool>,
    /// style the output: auto (default; only on a terminal), always or never
    ///
    /// NO_COLOR and CLICOLOR_FORCE are honored with auto. Traces and other
    /// data are never styled
    #[arg(
        long,
        value_name = "when",
        global = true,
        value_parser = ["auto", "always", "never"],
        hide_possible_values = true
    )]
    #[allow(
        dead_code,
        reason = "`ui::take_color` takes the option out before clap runs, since the \
                  choice must be made before clap can print an error; it is declared \
                  only so that the help lists it"
    )]
    color: Option<String>,
    /// print the result as one JSON document on stdout, and everything else
    /// on stderr
    ///
    /// The document has `command`, `ok` (as the exit status), `error` when the
    /// command stopped on one, and the command's own fields. A usage error
    /// (status 2) prints no document
    #[arg(long, global = true)]
    json: bool,
}

#[derive(Subcommand)]
enum Cmd {
    /// write an app scaffold
    New(NewArgs),
    /// check that the app runs on a board
    Check(CheckArgs),
    /// run on the host port (mock HAL)
    Run(RunArgs),
    /// build the slot image the firmware reads
    Pack(PackArgs),
    /// check, then flash to the board's app slot
    Deploy(DeployArgs),
    /// build the assets slot image from [assets] in wasmicon.toml, or flash it
    #[command(subcommand)]
    Assets(AssetsCmd),
    /// open the serial port and capture the trace
    Monitor(MonitorArgs),
    /// compare the traces in two serial captures, or extract a board's reads
    #[command(subcommand)]
    Trace(TraceCmd),
    /// report which tools are installed
    Doctor,
    /// list the serial devices connected and what each one is
    Boards,
    /// how much of each board's app slot (flash) and arena (RAM) the app takes
    Slots(SlotsArgs),
    /// install, build, list and flash firmware (docs/firmware-manager.md §11)
    #[command(subcommand)]
    Fw(FwCmd),
}

#[derive(Args)]
struct NewArgs {
    /// the directory to create; its last component becomes the app name
    #[arg(value_name = "dir")]
    dir: PathBuf,
    /// language (default: rust)
    #[arg(long, value_name = "rust|as", value_parser = parse_lang)]
    lang: Option<new_cmd::Lang>,
    /// written to [defaults] board in wasmicon.toml
    #[arg(long, value_name = "name", value_parser = parse_board)]
    board: Option<String>,
    /// where the bindings are (default: search upward)
    #[arg(long, value_name = "dir")]
    hal: Option<PathBuf>,
}

#[derive(Args)]
struct CheckArgs {
    /// the app to check
    #[arg(value_name = "app.wasm")]
    path: PathBuf,
    /// board to check against
    #[arg(long, value_name = "name", value_parser = parse_board, long_help = board_help(
        "board to check against",
        "default: [defaults] board in wasmicon.toml, otherwise every board",
    ))]
    board: Option<String>,
}

#[derive(Args)]
struct RunArgs {
    /// the app to run
    #[arg(value_name = "app.wasm")]
    path: PathBuf,
    /// print every host call in the docs/abi-spec.md §9 format
    #[arg(long)]
    trace: bool,
    /// recorded I2C responses (the host has no sensor)
    #[arg(long, value_name = "file")]
    i2c_replay: Option<PathBuf>,
    /// a board's UART reads to replay (default: UART 1 loops its writes back)
    #[arg(long, value_name = "file")]
    uart_replay: Option<PathBuf>,
    /// a board's console reads to replay (default: the console reads stdin)
    #[arg(long, value_name = "file")]
    console_replay: Option<PathBuf>,
    /// serve <file> as the asset <name> (repeatable; on top of [assets])
    #[arg(long, value_name = "name=file", value_parser = parse_asset)]
    asset: Vec<(String, PathBuf)>,
    /// write the mock display's picture (after the last present) as a PNG
    #[arg(long, value_name = "file")]
    display_out: Option<PathBuf>,
    /// size of the mock display (default 320x240; the Tab5 panel is 720x1280)
    #[arg(long, value_name = "WxH", value_parser = parse_display_size)]
    display_size: Option<(u32, u32)>,
    /// panel pixels per guest pixel on the mock display, 1 to 4 (default 1)
    #[arg(long, value_name = "n", value_parser = parse_display_scale)]
    display_scale: Option<u32>,
    /// what the mock touch panel reports, one line per read (`-` or `x,y ...`)
    #[arg(long, value_name = "file")]
    touch_script: Option<PathBuf>,
    /// compile at load time (default: [runtime] jit, else interpret)
    #[arg(long, overrides_with = "no_jit")]
    jit: bool,
    /// interpret, whatever [runtime] jit says
    #[arg(long, overrides_with = "jit")]
    no_jit: bool,
}

#[derive(Args)]
struct PackArgs {
    /// the app to pack
    #[arg(value_name = "app.wasm")]
    path: PathBuf,
    /// output path (default: <input>.bin)
    #[arg(short = 'o', value_name = "file")]
    out: Option<PathBuf>,
    /// check that the image fits the slot and print the flash command
    #[arg(long, value_name = "name", value_parser = parse_board)]
    board: Option<String>,
    /// ask the firmware for the JIT tier (default: [runtime] jit, else off)
    #[arg(long, overrides_with = "no_jit")]
    jit: bool,
    /// do not ask for the JIT tier, whatever [runtime] jit says
    #[arg(long, overrides_with = "jit")]
    no_jit: bool,
}

/// The flasher options of the commands that write a slot.
#[derive(Args)]
struct Flasher {
    /// serial port (default: pick from /dev/cu.usb*)
    #[arg(long, value_name = "dev")]
    port: Option<PathBuf>,
    /// flashing speed for espflash boards (default: espflash's, 115200 unless
    /// ESPFLASH_BAUD is set)
    #[arg(long, value_name = "n", value_parser = parse_flash_baud)]
    flash_baud: Option<u32>,
    /// the Pico to write, by USB serial number (picotool boards; default: the
    /// one picotool finds)
    #[arg(long, value_name = "serial")]
    ser: Option<String>,
}

#[derive(Args)]
struct DeployArgs {
    /// the app to deploy
    #[arg(value_name = "app.wasm")]
    path: PathBuf,
    /// target board (default: [defaults] board in wasmicon.toml)
    #[arg(long, value_name = "name", value_parser = parse_board)]
    board: Option<String>,
    /// flash only; do not reset
    #[arg(long)]
    no_run: bool,
    /// flash, reset and capture the trace
    ///
    /// Over RTT with probe-rs on the ESP32 boards, from UART0 on the Pico
    /// boards. Needs a firmware built with the trace (fw install --variant
    /// trace); stops early on one without (`trace=off`)
    #[arg(long)]
    monitor: bool,
    /// with --monitor on an ESP32 board: the firmware's ELF (default: the
    /// installed build the board names, `fw current`)
    #[arg(long, value_name = "firmware.elf")]
    elf: Option<PathBuf>,
    /// with --monitor on an ESP32 board: capture UART0 instead (a firmware
    /// built with trace-uart)
    #[arg(long)]
    uart: bool,
    /// where --monitor writes the capture
    #[arg(short = 'o', value_name = "file")]
    out: Option<PathBuf>,
    #[command(flatten)]
    flasher: Flasher,
    /// --monitor stops after this much silence (default: 3; 0 disables)
    #[arg(long, value_name = "secs")]
    idle: Option<u64>,
    /// --monitor overall limit (default: none)
    #[arg(long, value_name = "secs")]
    timeout: Option<u64>,
}

#[derive(Subcommand)]
enum AssetsCmd {
    /// build the assets slot image from [assets] in wasmicon.toml
    Pack(AssetsPackArgs),
    /// build it and flash it to the board's assets slot
    Write(AssetsWriteArgs),
}

#[derive(Args)]
struct AssetsPackArgs {
    /// output path (default: assets.bin next to wasmicon.toml)
    #[arg(short = 'o', value_name = "file")]
    out: Option<PathBuf>,
    /// check that the image fits the assets slot and print the flash command
    #[arg(long, value_name = "name", value_parser = parse_board)]
    board: Option<String>,
}

#[derive(Args)]
struct AssetsWriteArgs {
    /// target board (default: [defaults] board in wasmicon.toml)
    #[arg(long, value_name = "name", value_parser = parse_board)]
    board: Option<String>,
    #[command(flatten)]
    flasher: Flasher,
}

#[derive(Args)]
struct MonitorArgs {
    /// an ESP32 board: reset it and read the trace over RTT with probe-rs
    ///
    /// Without it, UART0 is read (the Pico boards, and an ESP32 firmware
    /// built with trace-uart). The firmware must be built with the trace
    /// (fw install --variant trace)
    #[arg(long, value_name = "name", value_parser = parse_board)]
    board: Option<String>,
    /// with --board: the firmware's ELF (default: the installed build the
    /// board names, `fw current`)
    #[arg(long, value_name = "firmware.elf")]
    elf: Option<PathBuf>,
    /// with --board: read UART0 instead of RTT
    #[arg(long)]
    uart: bool,
    /// serial port (default: pick from /dev/cu.usb*; for UART0 the board's own
    /// USB ports are left out)
    #[arg(long, value_name = "dev")]
    port: Option<PathBuf>,
    /// UART0 baud rate (default: 921600, UART0 in every port)
    #[arg(long, value_name = "n")]
    baud: Option<u32>,
    /// read the board's USB console instead: the app's output, no trace
    ///
    /// The app's console output and the firmware's lines. Waits for the board and follows it across
    /// resets. At a terminal, what you type goes to the app (console.read),
    /// and only --idle ends it on silence
    #[arg(long)]
    console: bool,
    /// also write to this file besides stdout
    #[arg(short = 'o', value_name = "file")]
    out: Option<PathBuf>,
    /// stop after this much silence (default: 3; 0 disables)
    #[arg(long, value_name = "secs")]
    idle: Option<u64>,
    /// overall limit (default: none)
    #[arg(long, value_name = "secs")]
    timeout: Option<u64>,
}

#[derive(Subcommand)]
enum TraceCmd {
    /// compare the traces in two serial captures
    Diff(DiffArgs),
    /// extract the I2C responses (or the touch / UART / console reads) from a
    /// hardware trace
    Replay(ReplayArgs),
}

#[derive(Args)]
struct DiffArgs {
    /// the first capture
    #[arg(value_name = "a")]
    a: PathBuf,
    /// the second capture
    #[arg(value_name = "b")]
    b: PathBuf,
    /// drop the trace lines containing <text> from both logs before comparing
    /// (repeatable; for timings and the like)
    #[arg(long, value_name = "text", allow_hyphen_values = true, value_parser = parse_ignore)]
    ignore: Vec<String>,
}

#[derive(Args)]
#[command(group = clap::ArgGroup::new("reads").multiple(false))]
struct ReplayArgs {
    /// the capture to extract from
    #[arg(value_name = "log")]
    log: PathBuf,
    /// output path (default: stdout), in the form run --i2c-replay reads
    #[arg(short = 'o', value_name = "file")]
    out: Option<PathBuf>,
    /// extract the touch reads instead, in the form run --touch-script reads
    #[arg(long, group = "reads")]
    touch: bool,
    /// extract the UART reads instead, in the form run --uart-replay reads
    #[arg(long, group = "reads")]
    uart: bool,
    /// extract the console reads instead, in the form run --console-replay reads
    #[arg(long, group = "reads")]
    console: bool,
}

#[derive(Args)]
struct SlotsArgs {
    /// the app to measure
    #[arg(value_name = "app.wasm")]
    path: PathBuf,
    /// a board to show (repeatable; default: every board with an app slot)
    #[arg(long, value_name = "name", value_parser = parse_board)]
    board: Vec<String>,
    /// count the JIT code in the arena (default: [runtime] jit)
    #[arg(long, overrides_with = "no_jit")]
    jit: bool,
    /// do not count it, whatever [runtime] jit says
    #[arg(long, overrides_with = "jit")]
    no_jit: bool,
}

#[derive(Subcommand)]
enum FwCmd {
    /// download a release's firmware for a board (default: [firmware])
    Install(FwInstallArgs),
    /// build a firmware on this machine, with chosen display drivers
    Build(FwBuildArgs),
    /// the firmware builds on this machine (releases and local builds)
    List,
    /// flash an installed build (default: the [firmware] pin's); the only
    /// command that writes firmware
    Flash(FwFlashArgs),
    /// read the build on the board, with no firmware running
    Current(FwCurrentArgs),
    /// build a release's firmware files, from a source tree (CI)
    ReleaseBuild(FwReleaseBuildArgs),
    /// write manifest.toml for the files fw release-build left (CI)
    Manifest(FwManifestArgs),
}

#[derive(Args)]
struct FwInstallArgs {
    /// the release (default: the [firmware] pin's)
    #[arg(value_name = "ver")]
    version: Option<String>,
    /// the board (default: [defaults] board in wasmicon.toml)
    #[arg(long, value_name = "name", value_parser = parse_board)]
    board: Option<String>,
    /// trace, trace+jit, notrace, notrace+jit or all
    ///
    /// Default: notrace, or notrace+jit with [runtime] jit. deploy --monitor
    /// and monitor --board need a trace one
    #[arg(long, value_name = "v")]
    variant: Option<String>,
}

#[derive(Args)]
struct FwBuildArgs {
    /// the version to fetch and build (default: none; pass --source instead)
    #[arg(value_name = "ver")]
    version: Option<String>,
    /// the board (default: [defaults] board in wasmicon.toml)
    #[arg(long, value_name = "name", value_parser = parse_board)]
    board: Option<String>,
    /// trace, trace+jit, notrace or notrace+jit (default: as fw install)
    #[arg(long, value_name = "v")]
    variant: Option<String>,
    /// the display drivers to build in, comma-separated, or `none`
    ///
    /// Default: every driver of the board; the touch panels come with their
    /// display's
    #[arg(long, value_name = "list")]
    backends: Option<String>,
    /// build this source tree (default: fetch the tag v<ver>); one with
    /// uncommitted changes is built but not stored
    #[arg(long, value_name = "dir")]
    source: Option<PathBuf>,
    /// replace a stored build of the same ID whose bytes differ (another
    /// toolchain, say); without it that is refused
    #[arg(long)]
    replace: bool,
}

#[derive(Args)]
struct FwFlashArgs {
    /// the build ID, as `fw list` prints it (default: the [firmware] pin's)
    #[arg(value_name = "build")]
    id: Option<String>,
    /// the board, used only without a build, to take the [firmware] pin's
    /// (default: [defaults] board in wasmicon.toml)
    #[arg(long, value_name = "name", value_parser = parse_board)]
    board: Option<String>,
    /// serial port of an espflash board
    #[arg(long, value_name = "dev")]
    port: Option<PathBuf>,
    /// USB serial number of a Pico
    #[arg(long, value_name = "serial")]
    ser: Option<String>,
}

#[derive(Args)]
struct FwCurrentArgs {
    /// the board (default: [defaults] board in wasmicon.toml)
    #[arg(long, value_name = "name", value_parser = parse_board)]
    board: Option<String>,
    /// serial port of an espflash board
    #[arg(long, value_name = "dev")]
    port: Option<PathBuf>,
    /// USB serial number of a Pico
    #[arg(long, value_name = "serial")]
    ser: Option<String>,
}

#[derive(Args)]
struct FwReleaseBuildArgs {
    /// the release version
    #[arg(value_name = "ver")]
    version: String,
    /// build only this board (default: every board with firmware)
    #[arg(long, value_name = "name", value_parser = parse_board)]
    board: Option<String>,
    /// the source tree
    #[arg(long, value_name = "dir", default_value = ".")]
    source: PathBuf,
    /// where the files go
    #[arg(short = 'o', value_name = "dir", default_value = "dist")]
    out: PathBuf,
}

#[derive(Args)]
struct FwManifestArgs {
    /// the directory fw release-build wrote
    #[arg(value_name = "dir")]
    dir: PathBuf,
    /// the release version
    #[arg(value_name = "ver")]
    version: String,
}

/// `--board`'s long help: `what`, the boards, then `default`.
fn board_help(what: &str, default: &str) -> String {
    let names: Vec<&str> = profile::PROFILES.iter().map(|p| p.name).collect();
    format!("{what}: {}\n{default}", names.join(" / "))
}

fn main() -> ExitCode {
    let result = dispatch();
    if let Err(e) = &result
        && let Some(usage) = e.downcast_ref::<clap::Error>()
    {
        // clap's message, with the usage of the command it is about, and no
        // document: the command did not run.
        // Printing to a closed stderr has nowhere to report to.
        let _ = usage.print();
        return ExitCode::from(u8::try_from(usage.exit_code()).unwrap_or(2));
    }
    let (ok, error) = match result {
        Ok(ok) => (ok, None),
        Err(e) => {
            ui::errln!("{} {e:#}", ui::bad("wasmicon:"));
            (false, Some(format!("{e:#}")))
        }
    };
    if ui::json()
        && let Some(name) = COMMAND.get()
    {
        ui::write_document(&ui::document(name, ok, error));
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// The command that ran, as typed (`check`, `trace diff`, `fw install`), for
/// the `--json` document.
static COMMAND: OnceLock<String> = OnceLock::new();

/// clap's color, set from `--color` once before parsing, so that a usage
/// error found after parsing (`usage`) is styled as clap's own.
static COLOR: OnceLock<clap::ColorChoice> = OnceLock::new();

/// The command with the styles of `ui`.
fn command() -> clap::Command {
    use clap::builder::styling::Styles;
    Cli::command()
        .color(COLOR.get().copied().unwrap_or(clap::ColorChoice::Never))
        .styles(
            Styles::styled()
                .header(ui::STEP)
                .usage(ui::STEP)
                .literal(ui::EM)
                .placeholder(anstyle::Style::new())
                .error(ui::BAD)
                .valid(ui::GOOD)
                .invalid(ui::WARN),
        )
}

/// A usage error that clap cannot find by itself, shown as clap shows its
/// own: the message, then the usage of `wasmicon <path...>`.
fn usage(path: &[&str], msg: impl std::fmt::Display) -> anyhow::Error {
    let mut cmd = command();
    // Gives the subcommands their full name (`wasmicon monitor`).
    cmd.build();
    let mut sub = &mut cmd;
    for name in path {
        sub = sub
            .find_subcommand_mut(name)
            .expect("`usage` is called with a command of `Cli`");
    }
    sub.error(ErrorKind::ArgumentConflict, msg).into()
}

/// The options, in any command, whose value may start with `-`
/// (`--ignore -x`): what follows them is their value, never `--color`.
fn hyphen_value_options(cmd: &clap::Command) -> Vec<String> {
    let mut found = Vec::new();
    for arg in cmd.get_arguments() {
        if arg.is_allow_hyphen_values_set() && arg.get_action().takes_values() {
            found.extend(arg.get_long().map(|l| format!("--{l}")));
            found.extend(arg.get_short().map(|c| format!("-{c}")));
        }
    }
    for sub in cmd.get_subcommands() {
        found.extend(hyphen_value_options(sub));
    }
    found
}

/// `Ok(true)` when the command passes. A usage error is a `clap::Error`.
fn dispatch() -> Result<bool> {
    // `args_os`: a path that is not UTF-8 reaches clap, which accepts it as
    // a path or names it in a usage error, instead of a panic here.
    let mut args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let swallows = hyphen_value_options(&command());
    let choice = ui::take_color(&mut args, |a| swallows.iter().any(|s| s == a))
        .map_err(|e| usage(&[], e))?;
    ui::init(choice);
    COLOR
        .set(match choice {
            ui::Choice::Auto => clap::ColorChoice::Auto,
            ui::Choice::Always => clap::ColorChoice::Always,
            ui::Choice::Never => clap::ColorChoice::Never,
        })
        .expect("`dispatch` runs once");

    let matches = command().try_get_matches_from(std::iter::once("wasmicon".into()).chain(args))?;
    let cli = Cli::from_arg_matches(&matches)?;
    if cli.common.json && cli.command.is_some() {
        let mut path = Vec::new();
        let mut m = &matches;
        while let Some((name, sub)) = m.subcommand() {
            path.push(name);
            m = sub;
        }
        COMMAND.set(path.join(" ")).expect("`dispatch` runs once");
        ui::set_json();
    }
    let Some(cmd) = cli.command else {
        // Through `ui`, so a closed pipe ends it quietly as any other output.
        ui::out!("{}", command().render_long_help().ansi());
        return Ok(true);
    };

    match cmd {
        Cmd::New(a) => new_cmd::run(&new_options(a)),
        Cmd::Check(a) => check::run(&check_options(a)?),
        Cmd::Run(a) => run_cmd::run(&run_options(a)?),
        Cmd::Pack(a) => pack::run(&pack_options(a)?),
        Cmd::Deploy(a) => deploy::run(&deploy_options(a)?),
        Cmd::Monitor(a) => match monitor_options(a)? {
            Monitor::Uart(o) => monitor::run(&o),
            Monitor::Console(o) => console::run(&o),
            Monitor::Rtt { board, elf, opts } => {
                let target =
                    monitor::rtt_target(board, elf.as_deref(), opts.port.as_deref(), false)?;
                monitor::report(&monitor::run_rtt(&target, &opts)?, opts.source, false)
            }
        },
        Cmd::Trace(TraceCmd::Diff(a)) => trace::diff(&trace::Options {
            a: a.a,
            b: a.b,
            ignore: a.ignore,
        }),
        Cmd::Trace(TraceCmd::Replay(a)) => trace::replay(&trace::ReplayOptions {
            log: a.log,
            out: a.out,
            touch: a.touch,
            uart: a.uart,
            console: a.console,
        }),
        Cmd::Assets(AssetsCmd::Pack(a)) => {
            let manifest = assets_manifest()?;
            assets::pack(&assets::PackOptions {
                board: a.board.or_else(|| manifest.default_board.clone()),
                manifest,
                out: a.out,
            })
        }
        Cmd::Assets(AssetsCmd::Write(a)) => {
            let manifest = assets_manifest()?;
            assets::write(&assets::WriteOptions {
                board: a.board.or_else(|| manifest.default_board.clone()),
                manifest,
                port: a.flasher.port,
                flash_baud: a.flasher.flash_baud,
                ser: a.flasher.ser,
            })
        }
        Cmd::Doctor => doctor::run(),
        Cmd::Boards => boards::run(),
        Cmd::Slots(a) => slots::run(&slots_options(a)?),
        Cmd::Fw(c) => fw_cmd(c),
    }
}

/// `--jit` / `--no-jit`: `None` when neither is given, so that `[runtime]
/// jit` decides. Each overrides the other, so the last one given wins.
fn tier(jit: bool, no_jit: bool) -> Option<bool> {
    match (jit, no_jit) {
        (true, _) => Some(true),
        (_, true) => Some(false),
        _ => None,
    }
}

/// `--idle` / `--timeout`: 0 means none, never stop on silence or no overall
/// limit.
fn secs(v: u64) -> Option<Duration> {
    (v > 0).then(|| Duration::from_secs(v))
}

/// A `--board` value: a board name is a usage error when no board has it,
/// as a typo in any other option is.
fn parse_board(v: &str) -> Result<String, String> {
    pack::resolve_board(v)
        .map(|_| v.to_string())
        .map_err(|e| e.to_string())
}

fn parse_lang(v: &str) -> Result<new_cmd::Lang, String> {
    new_cmd::Lang::parse(v).map_err(|e| e.to_string())
}

/// `--ignore`'s text. An empty text is in every line and would drop the whole
/// trace.
fn parse_ignore(v: &str) -> Result<String, String> {
    if v.is_empty() {
        return Err("needs a non-empty text".to_string());
    }
    Ok(v.to_string())
}

/// `--asset <name>=<file>`.
fn parse_asset(v: &str) -> Result<(String, PathBuf), String> {
    let Some((name, file)) = v.split_once('=') else {
        return Err("not <name>=<file>".to_string());
    };
    if !wasmicon_port::assets::valid_name(name.as_bytes()) {
        return Err(format!(
            "`{name}` is not a valid asset name (1 to {} of a-z / 0-9 / - / _ / ., \
             starting with a letter or a digit)",
            wasmicon_port::assets::MAX_NAME
        ));
    }
    Ok((name.to_string(), PathBuf::from(file)))
}

/// 1 to `MAX_SCALE`, as a board's `scale`.
fn parse_display_scale(v: &str) -> Result<u32, String> {
    let max = wasmicon_port::roles::MAX_SCALE;
    match v.parse::<u32>() {
        Ok(n) if v.bytes().all(|b| b.is_ascii_digit()) && (1..=max).contains(&n) => Ok(n),
        _ => Err(format!("takes 1 to {max}")),
    }
}

/// `<W>x<H>`, each 1 to 4096: the mock keeps two RGB565 buffers of that size.
fn parse_display_size(v: &str) -> Result<(u32, u32), String> {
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
            _ => Err("takes <W>x<H>, each 1 to 4096".to_string()),
        },
        None => Err("takes <W>x<H>".to_string()),
    }
}

/// `--flash-baud`'s value. 0 is refused: espflash would fail after
/// connecting, with a message about the ROM loader.
fn parse_flash_baud(v: &str) -> Result<u32, String> {
    match v.parse::<u32>() {
        Ok(0) | Err(_) => Err("not a positive number".to_string()),
        Ok(b) => Ok(b),
    }
}

/// Searches upward from the current directory for `wasmicon.toml`
/// (docs/app-workflow.md §4.7).
fn find_manifest() -> Result<Option<manifest::Manifest>> {
    let cwd = std::env::current_dir().context("cannot determine the current directory")?;
    manifest::find(&cwd)
}

fn new_options(a: NewArgs) -> new_cmd::Options {
    new_cmd::Options {
        dir: a.dir,
        lang: a.lang.unwrap_or(new_cmd::Lang::Rust),
        board: a.board,
        hal: a.hal,
    }
}

fn check_options(a: CheckArgs) -> Result<check::Options> {
    // `wasmicon.toml` is searched upward from the current directory (like
    // cargo). It is optional.
    let manifest = find_manifest()?;
    // Without `--board`, use the default from the manifest.
    let board = a
        .board
        .or_else(|| manifest.as_ref().and_then(|m| m.default_board.clone()));
    Ok(check::Options {
        path: a.path,
        board,
        manifest,
    })
}

fn slots_options(a: SlotsArgs) -> Result<slots::Options> {
    let boards = a
        .board
        .iter()
        .map(|name| pack::resolve_board(name))
        .collect::<Result<_>>()?;
    // The tier the firmware runs the app with: `[runtime] jit` unless the
    // command line says otherwise, as for `run` and `pack`.
    let mut manifest = find_manifest()?;
    let jit = tier(a.jit, a.no_jit).unwrap_or_else(|| manifest.as_ref().is_some_and(|m| m.jit));
    // A `[firmware]` pin names the `+jit` build by `[runtime] jit`
    // (`Manifest::pinned_build`); the tier asked for here picks the build
    // measured, or `--no-jit` would show the arena of a JIT build.
    if let Some(m) = &mut manifest {
        m.jit = jit;
    }
    Ok(slots::Options {
        path: a.path,
        boards,
        jit,
        manifest,
    })
}

fn run_options(a: RunArgs) -> Result<run_cmd::Options> {
    // As `check` / `deploy` refuse it for a board (docs/TODO.md §6-10).
    if let Some(n) = a.display_scale {
        let (w, h) = a.display_size.unwrap_or(wasmicon_host::hal::MOCK_DISPLAY);
        if w % n != 0 || h % n != 0 {
            return Err(usage(
                &["run"],
                format!("--display-scale {n} does not divide the {w}x{h} display"),
            ));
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
    let i2c_replay = match a.i2c_replay {
        Some(p) => Some(p),
        None => manifest.as_ref().and_then(|m| m.default_i2c_replay.clone()),
    };
    let uart_replay = match a.uart_replay {
        Some(p) => Some(p),
        None => manifest
            .as_ref()
            .and_then(|m| m.default_uart_replay.clone()),
    };
    let jit = tier(a.jit, a.no_jit).unwrap_or_else(|| manifest.as_ref().is_some_and(|m| m.jit));
    let mut assets = manifest.map(|m| m.assets).unwrap_or_default();
    for (name, file) in a.asset {
        assets.insert(name, file);
    }
    if assets.len() > wasmicon_port::assets::MAX_ENTRIES {
        anyhow::bail!(
            "{} assets, more than the {} the slot holds",
            assets.len(),
            wasmicon_port::assets::MAX_ENTRIES
        );
    }
    Ok(run_cmd::Options {
        path: a.path,
        trace: a.trace,
        i2c_replay,
        uart_replay,
        console_replay: a.console_replay,
        assets: assets.into_iter().collect(),
        display_out: a.display_out,
        display_size: a.display_size,
        display_scale: a.display_scale,
        touch_script: a.touch_script,
        jit,
    })
}

fn deploy_options(a: DeployArgs) -> Result<deploy::Options> {
    // Accepting them silently would let someone wait for a capture (or a
    // file) that never comes.
    let capture_only = [
        (a.idle.is_some(), "--idle"),
        (a.timeout.is_some(), "--timeout"),
        (a.elf.is_some(), "--elf"),
        (a.uart, "--uart"),
        (a.out.is_some(), "-o"),
    ];
    if let Some((_, opt)) = capture_only.iter().find(|(given, _)| *given)
        && (!a.monitor || a.no_run)
    {
        return Err(usage(
            &["deploy"],
            format!("{opt} shapes the --monitor capture; it needs --monitor without --no-run"),
        ));
    }
    Ok(deploy::Options {
        path: a.path,
        board: a.board,
        manifest: find_manifest()?,
        no_run: a.no_run,
        monitor: a.monitor,
        out: a.out,
        port: a.flasher.port,
        flash_baud: a.flasher.flash_baud,
        idle: secs(a.idle.unwrap_or(monitor::DEFAULT_IDLE.as_secs())),
        timeout: a.timeout.and_then(secs),
        ser: a.flasher.ser,
        elf: a.elf,
        uart: a.uart,
    })
}

fn pack_options(a: PackArgs) -> Result<pack::Options> {
    let jit = tier(a.jit, a.no_jit);
    // Without `--board`, use the manifest default (docs/app-workflow.md §4.7).
    // An unreadable manifest is an error, for the reason given in
    // `run_options`. The manifest is read only for what the command line
    // leaves open, so `--board` with `--jit` / `--no-jit` works next to an
    // unreadable one, as `--board` alone did before the flag.
    let manifest = if a.board.is_none() || jit.is_none() {
        find_manifest()?
    } else {
        None
    };
    let jit = jit.unwrap_or_else(|| manifest.as_ref().is_some_and(|m| m.jit));
    let board = a.board.or_else(|| manifest.and_then(|m| m.default_board));
    Ok(pack::Options {
        path: a.path,
        out: a.out,
        board,
        jit,
    })
}

/// `assets pack` / `write` read the `[assets]` table, so the manifest is
/// required here (elsewhere it is optional).
fn assets_manifest() -> Result<manifest::Manifest> {
    find_manifest()?.context(
        "no wasmicon.toml found: assets pack / write read its [assets] table \
         (docs/app-workflow.md §4.7)",
    )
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

fn monitor_options(a: MonitorArgs) -> Result<Monitor> {
    let conflict = |msg: &str| usage(&["monitor"], msg);
    if a.console {
        for (given, name) in [
            (a.board.is_some(), "--board"),
            (a.elf.is_some(), "--elf"),
            (a.uart, "--uart"),
        ] {
            if given {
                return Err(conflict(&format!(
                    "--console reads the board's USB console (the log, no trace); \
                     {name} is for the trace, pass one"
                )));
            }
        }
    }
    if a.uart && a.board.is_none() {
        return Err(conflict(
            "--uart reads UART0 of the ESP32 board named with --board; without --board, \
             monitor reads UART0 already",
        ));
    }
    // An ESP32 board traces over RTT (docs/decisions.md A-16); naming one
    // selects that capture unless `--uart` says the firmware traces on UART0.
    let esp_board = match a.board.as_deref() {
        Some(name) => {
            let p = pack::resolve_board(name)?;
            if monitor::rtt_chip(p).is_none() {
                return Err(conflict(&format!(
                    "a Pico's trace is read from UART0 without --board (`wasmicon monitor`); \
                     --board picks the RTT trace of an ESP32 board, and `{}` is not one",
                    p.name
                )));
            }
            Some(p)
        }
        None => None,
    };
    if a.elf.is_some() && (esp_board.is_none() || a.uart) {
        return Err(conflict(
            "--elf is for the RTT trace: pass an ESP32 board with --board, and no --uart",
        ));
    }
    // 0 means "never stop on silence" (stop with Ctrl-C).
    let idle = secs(a.idle.unwrap_or(monitor::DEFAULT_IDLE.as_secs()));
    let timeout = a.timeout.and_then(secs);
    if let (Some(board), false) = (esp_board, a.uart) {
        if a.baud.is_some() {
            return Err(conflict(
                "--baud is for UART0; the RTT trace has no baud rate (pass --uart to read UART0)",
            ));
        }
        return Ok(Monitor::Rtt {
            board,
            elf: a.elf,
            opts: monitor::Options {
                port: a.port,
                baud: monitor::DEFAULT_BAUD,
                out: a.out,
                idle,
                timeout,
                source: monitor::Source::Rtt,
            },
        });
    }
    if a.console {
        // A CDC device has no baud rate; taking one silently would suggest
        // it does something.
        if a.baud.is_some() {
            return Err(conflict(
                "--baud is for a USB-serial adapter; the board's USB console has no baud rate",
            ));
        }
        // Typing at a terminal goes to the board (`console.read`); a
        // conversation has silences, so then only `--idle` ends it.
        let input = std::io::IsTerminal::is_terminal(&std::io::stdin());
        return Ok(Monitor::Console(console::Options {
            port: a.port,
            out: a.out,
            idle: if input && a.idle.is_none() {
                None
            } else {
                idle
            },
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
        port: a.port,
        baud: a.baud.unwrap_or(monitor::DEFAULT_BAUD),
        out: a.out,
        idle,
        timeout,
        source,
    }))
}

/// `wasmicon fw ...` (docs/firmware-manager.md §11).
fn fw_cmd(cmd: FwCmd) -> Result<bool> {
    use wasmicon_cli::fw;
    match cmd {
        FwCmd::Install(a) => fw_install(a),
        FwCmd::Build(a) => fw_build(a),
        FwCmd::Current(a) => {
            let board = match a.board {
                Some(b) => b,
                None => find_manifest()?
                    .and_then(|m| m.default_board)
                    .context("no board: pass --board or set [defaults] board in wasmicon.toml")?,
            };
            let p = pack::resolve_board(&board)?;
            ui::record("board", p.name);
            let id = fw::current::read(&fw::current::Current {
                board: p,
                port: a.port,
                ser: a.ser,
                // `fw current` leaves the firmware running.
                halt: false,
            })?;
            let (version, ..) = fw::parse_id(&id)?;
            let installed = fw::store::manifest(&version)?.is_some_and(|m| m.find(&id).is_some());
            ui::record("id", &id);
            ui::record("version", &version);
            ui::record("installed", &installed);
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
        FwCmd::List => {
            let builds = fw::store::list()?;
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
        FwCmd::Flash(a) => {
            // Without a build, the one the project's `[firmware]` pin names
            // on its board (docs/firmware-manager.md §5).
            let id = match a.id {
                Some(id) => id,
                None => {
                    let project = find_manifest()?.filter(|m| m.firmware.is_some()).context(
                        "fw flash needs a build ID (as `fw list` prints it), or a [firmware] \
                         pin in wasmicon.toml",
                    )?;
                    let board = a.board.or_else(|| project.default_board.clone()).context(
                        "no board: pass --board or set [defaults] board in wasmicon.toml",
                    )?;
                    project.pinned_build(pack::resolve_board(&board)?).context(
                        "fw flash needs a build ID, or a [firmware] pin in wasmicon.toml",
                    )?
                }
            };
            fw::flash(&fw::Flash {
                id,
                port: a.port,
                ser: a.ser,
            })
        }
        FwCmd::ReleaseBuild(a) => fw::release_build(&fw::ReleaseBuild {
            version: a.version,
            board: a.board,
            source: a.source,
            out: a.out,
        }),
        FwCmd::Manifest(a) => {
            let m = fw::manifest::write(&a.dir, &a.version)?;
            ui::outln!(
                "{}  {} builds of {}",
                a.dir.join("manifest.toml").display(),
                m.builds.len(),
                m.version
            );
            Ok(true)
        }
    }
}

fn fw_install(a: FwInstallArgs) -> Result<bool> {
    use wasmicon_cli::fw::{self, Variant};
    // Read only for what the arguments leave open, as in `pack`; `all` still
    // names the default variant to flash, which follows `[runtime] jit` and
    // the pin.
    let project = if a.version.is_none()
        || a.board.is_none()
        || a.variant.as_deref().is_none_or(|v| v == "all")
    {
        find_manifest()?
    } else {
        None
    };
    // Without a version, the project's `[firmware]` pin.
    let pin = project.as_ref().and_then(|m| m.firmware.clone());
    let version = a
        .version
        .or_else(|| pin.as_ref().map(|f| f.version.clone()))
        .context("fw install needs the version, or a [firmware] pin in wasmicon.toml")?;
    let board = a
        .board
        .or_else(|| project.as_ref().and_then(|m| m.default_board.clone()))
        .context("no board: pass --board or set [defaults] board in wasmicon.toml")?;
    let p = pack::resolve_board(&board)?;
    // A `[runtime] jit` project needs the `+jit` build (docs/TODO.md §8-11);
    // a `[firmware]` pin names its variant, else the default (docs/decisions.md A-20).
    let jit = project.as_ref().is_some_and(|m| m.jit);
    let default = match &pin {
        Some(f) => Variant {
            trace: f.trace,
            jit,
        },
        None => Variant::default_for(jit),
    };
    let variants: Vec<Variant> = match a.variant.as_deref() {
        Some("all") => Variant::ALL.to_vec(),
        Some(v) => vec![Variant::parse(v)?],
        None => vec![default],
    };
    let ids: Vec<String> = variants
        .iter()
        .map(|v| fw::build_id(&version, p, *v))
        .collect();
    let got = fw::store::install(&version, |b| ids.contains(&b.entry.id))?;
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
            fw::build_id(&version, p, first)
        ))
    );
    if !first.trace {
        // The default variant runs faster and sends no trace
        // (docs/decisions.md A-20).
        let traced = Variant {
            trace: true,
            jit: first.jit,
        };
        if variants.contains(&traced) {
            ui::outln!(
                "  {} sends no trace; for deploy --monitor and trace diff flash\n  {}",
                first.name(),
                fw::build_id(&version, p, traced)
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

fn fw_build(a: FwBuildArgs) -> Result<bool> {
    use wasmicon_cli::fw::{Variant, local};
    let project = if a.board.is_none() || a.variant.is_none() {
        find_manifest()?
    } else {
        None
    };
    let board = a
        .board
        .or_else(|| project.as_ref().and_then(|m| m.default_board.clone()))
        .context("no board: pass --board or set [defaults] board in wasmicon.toml")?;
    let p = pack::resolve_board(&board)?;
    if p.slot.is_none() {
        anyhow::bail!("`{}` has no firmware", p.name);
    }
    // The variant `fw install` would take (an adopted default).
    let jit = project.as_ref().is_some_and(|m| m.jit);
    let variant = match (
        a.variant,
        project.as_ref().and_then(|m| m.firmware.as_ref()),
    ) {
        (Some(v), _) => Variant::parse(&v)?,
        (None, Some(f)) => Variant {
            trace: f.trace,
            jit,
        },
        (None, None) => Variant::default_for(jit),
    };
    let backends = local::parse_backends(p, a.backends.as_deref())?;
    let source = match a.source {
        Some(s) => s,
        None => {
            let Some(v) = a.version.as_deref() else {
                return Err(usage(
                    &["fw", "build"],
                    "fw build needs the version to fetch, or --source <dir> for a source tree",
                ));
            };
            // Refused before the fetch, as `local::build` would.
            if v != local::CLI_VERSION {
                anyhow::bail!(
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
        version: a.version,
        replace: a.replace,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_is_well_formed() {
        // clap's own checks: no two options share a name, every
        // `overrides_with` names an option, and so on.
        command().debug_assert();
    }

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

    fn parse(args: &[&str]) -> Cmd {
        let m = command()
            .try_get_matches_from(std::iter::once(&"wasmicon").chain(args))
            .unwrap();
        Cli::from_arg_matches(&m).unwrap().command.unwrap()
    }

    #[test]
    fn only_options_that_take_any_text_hide_color() {
        // `--ignore --color` ignores the text `--color` (trace diff); an
        // option such as `--board` refuses `--color` as its value anyway.
        let found = hyphen_value_options(&command());
        assert!(found.iter().any(|o| o == "--ignore"), "{found:?}");
        assert!(!found.iter().any(|o| o == "--board"), "{found:?}");
    }

    #[test]
    fn a_repeated_option_takes_the_last_value_and_a_list_keeps_all() {
        let Cmd::Check(a) = parse(&["check", "a.wasm", "--board", "rp2350", "--board", "esp32s3"])
        else {
            unreachable!()
        };
        assert_eq!(a.board.as_deref(), Some("esp32s3"));
        let Cmd::Trace(TraceCmd::Diff(a)) =
            parse(&["trace", "diff", "a", "b", "--ignore", "x", "--ignore", "-y"])
        else {
            unreachable!()
        };
        assert_eq!(a.ignore, ["x", "-y"]);
    }

    #[test]
    fn the_last_of_jit_and_no_jit_wins() {
        let jit = |args: &[&str]| {
            let mut all = vec!["pack", "a.wasm"];
            all.extend_from_slice(args);
            match parse(&all) {
                Cmd::Pack(a) => tier(a.jit, a.no_jit),
                _ => unreachable!(),
            }
        };
        assert_eq!(jit(&[]), None);
        assert_eq!(jit(&["--jit"]), Some(true));
        assert_eq!(jit(&["--jit", "--no-jit"]), Some(false));
        assert_eq!(jit(&["--no-jit", "--jit"]), Some(true));
    }
}
