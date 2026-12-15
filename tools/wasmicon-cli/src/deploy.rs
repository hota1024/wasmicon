//! `wasmicon deploy`: sends an app to the board's slot (docs/app-workflow.md §3.5).
//!
//! Stage 1 hands the image to an external flasher. A Pico is flashed with
//! `picotool load -F` and started with `picotool reboot`: a firmware with the
//! picotool reset interface (`ports/rp2350`, docs/decisions.md A-11) reboots
//! into BOOTSEL when asked, so only a board running other firmware still
//! needs the button. The USB control channel (stage 2) is a separate item.
//!
//! Only the sectors that hold the app and the config slot are written, not
//! the whole app slot (`pack::regions`).
//!
//! `check` runs before anything is sent. If an app that does not run on that
//! board were written to the slot, the failure would show only on hardware
//! (docs/app-workflow.md §4.3). If `check` fails, nothing is flashed.
//!
//! The verdict and the image preparation (`prepare`) are separate from the
//! flasher call (`run`); the former can be called from tests.

use crate::ui;
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;

use wasmicon_port::profile::{Flasher, Profile, Slot};

use crate::manifest::Manifest;
use crate::{check, monitor, pack};
use wasmicon_port::roles::Wiring;

pub struct Options {
    pub path: PathBuf,
    /// Target board: `--board` or `[defaults] board` in `wasmicon.toml`.
    /// Required (otherwise there is no way to know where to write).
    pub board: Option<String>,
    /// `wasmicon.toml`. `[requirements] pin-roles`, when present, is
    /// cross-checked.
    pub manifest: Option<Manifest>,
    /// Do not reset after flashing (the default resets and runs).
    pub no_run: bool,
    /// After flashing and resetting, capture the trace.
    pub monitor: bool,
    /// Where `--monitor` writes the capture (`None` = stdout only).
    pub out: Option<PathBuf>,
    /// Serial port for `--monitor` (`None` = pick from `/dev/cu.usb*`).
    pub port: Option<PathBuf>,
    /// `--flash-baud`: the speed espflash flashes at (`None` = espflash's
    /// own choice: `ESPFLASH_BAUD` when set, otherwise 115200). Not the
    /// firmware's UART speed, which `--monitor` always reads at
    /// `monitor::DEFAULT_BAUD`.
    pub flash_baud: Option<u32>,
    /// `--idle`: silence that ends the `--monitor` capture (`None` = never).
    pub idle: Option<std::time::Duration>,
    /// `--timeout`: overall limit of the `--monitor` capture (`None` = none).
    pub timeout: Option<std::time::Duration>,
    /// `--ser`: the USB serial number of the Pico to write (`None` = the one
    /// picotool finds; it refuses when it finds several).
    pub ser: Option<String>,
    /// `--elf`: the firmware's ELF for the RTT capture of an ESP32 board
    /// (`None` = the installed build the board names, `fw current`).
    pub elf: Option<PathBuf>,
    /// `--uart`: capture UART0 on an ESP32 board instead of RTT (a firmware
    /// built with `trace-uart`).
    pub uart: bool,
}

/// Everything decided before flashing. The only side effect is writing the
/// image.
///
/// No `Debug`: `Profile` / `Slot` on the port side do not implement it (the
/// port avoids `core::fmt`). Tests take the fields out with `match`.
pub struct Plan {
    pub board: &'static Profile,
    pub slot: Slot,
    /// What has meaning in flash: the app image, then the config slot, each
    /// padded to whole sectors (`pack::regions`).
    pub regions: [pack::Region; 2],
    /// The files handed to the flasher, in the order they are written (one
    /// flasher call each, `Write`). Empty from `decide`, which writes no
    /// file.
    pub writes: Vec<Write>,
    pub wasm_len: usize,
    /// The slot image: header + wasm.
    pub image_len: usize,
    pub crc: u32,
    /// The image asks for the JIT tier (`slot::FLAG_JIT`).
    pub jit: bool,
    /// What the project asks of the board's firmware (pin, JIT).
    pub expect: Expect,
    /// Which limits the app was judged against, when there is a pin.
    pub judged_note: Option<String>,
    /// The wiring table written alongside (`lcd-cs=17 ...`). `None` = no
    /// roles handed out.
    pub roles: Option<String>,
    /// The display entry written alongside (`ili9341 spi=0 ...`), if any
    /// (docs/device-layer.md §5.2).
    pub display: Option<String>,
    /// The touch entry written alongside (`tab5`), if any
    /// (docs/device-layer.md §11.3).
    pub touch: Option<String>,
    /// The bus pins written alongside (`spi0=sck=1 ...`), if the table
    /// moves any (docs/abi-spec.md §8).
    pub buses: Option<String>,
    /// The pins of the guest's UART written alongside (`uart1=tx=17 rx=18`),
    /// if the table gives them and the app imports `uart`
    /// (docs/abi-spec.md §8).
    pub uart: Option<String>,
}

/// One file handed to the flasher.
pub struct Write {
    pub path: PathBuf,
    /// Where `write-bin` puts it. `None` for a UF2 file, which carries its
    /// own addresses.
    pub offset: Option<u32>,
    /// Bytes it puts in flash (a UF2 file is twice this size).
    pub flash_len: usize,
}

/// How to flash. Decided by the flasher, not by the board name.
///
/// Split out of `run` because it is the only branch that can be tested (the
/// part that calls the external flasher needs hardware).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Mode {
    /// Do not run after writing: `espflash --after no-reset` on the last
    /// call too, and no `picotool reboot` after `picotool load -F`.
    pub keep_halted: bool,
    /// Hand reset and capture to `espflash monitor`.
    pub hand_off: bool,
    /// Flashing and the trace share one serial port.
    pub shared_port: bool,
    /// Capture the trace over RTT (`monitor::run_rtt`), the default for an
    /// ESP32 board (docs/decisions.md A-16).
    pub rtt: bool,
}

impl Mode {
    /// Decides from the options and the flasher.
    #[must_use]
    pub fn of(opts: &Options, flasher: Flasher) -> Self {
        // A board with a shared port leaves the capture to the same tool
        // (docs/verification-report.md §10).
        let shared_port = matches!(flasher, Flasher::Espflash { .. });
        // An ESP32 board traces over RTT (docs/decisions.md A-16), captured
        // by `monitor::run_rtt`, which resets by itself; `--uart` hands the
        // UART0 capture to espflash as before.
        let capture = opts.monitor && !opts.no_run;
        let rtt = capture && shared_port && !opts.uart;
        let hand_off = capture && shared_port && opts.uart;
        Mode {
            // `--no-run` must not run the app either. `espflash write-bin`
            // does `--after hard-reset` by default, and `deploy` follows
            // `picotool load` with `picotool reboot`, so
            // without this the app runs right after flashing while the output
            // says "runs on the next reset" (a lie). Nobody wants that before
            // attaching a probe or on a board wired to a motor.
            keep_halted: hand_off || rtt || opts.no_run,
            hand_off,
            shared_port,
            rtt,
        }
    }
}

/// Checks the app and prepares the image.
///
/// # Errors
/// When no board is named, the slot location is not decided, the image does
/// not fit the slot, `check` fails, or a file cannot be read or written.
pub fn prepare(opts: &Options) -> Result<Plan> {
    let Some(name) = opts
        .board
        .clone()
        .or_else(|| opts.manifest.as_ref().and_then(|m| m.default_board.clone()))
    else {
        bail!("no target board: pass --board or set [defaults] board in wasmicon.toml");
    };
    let board = pack::resolve_board(&name)?;
    ui::record("board", board.name);
    // Lossy: a path that is not UTF-8 would make serde fail.
    ui::record("app", &opts.path.to_string_lossy());

    let wasm = std::fs::read(&opts.path)
        .with_context(|| format!("cannot read `{}`", opts.path.display()))?;

    let mut plan = decide(
        &wasm,
        &opts.path.display().to_string(),
        board,
        opts.manifest.as_ref(),
        Flags {
            flash_baud: opts.flash_baud,
            ser: opts.ser.as_deref(),
        },
        crate::fw::store::manifest,
    )?;
    plan.writes = write_files(&opts.path, plan.slot.flasher, &plan.regions)?;
    record_plan(&plan);
    Ok(plan)
}

/// The flasher options `decide` refuses before anything is written.
#[derive(Clone, Copy, Default)]
pub struct Flags<'a> {
    /// `--flash-baud`.
    pub flash_baud: Option<u32>,
    /// `--ser`.
    pub ser: Option<&'a str>,
}

/// Checks the app and decides what goes to flash, without touching any
/// file: the part of `prepare` that Wasmicon Studio runs too
/// (tools/studio-pack), so the bytes it flashes are the ones `deploy`
/// writes. `writes` is left empty.
///
/// `shown` names the app in the messages (`prepare` passes its path).
/// `installed` looks up the release manifest installed for a version, as
/// `fw::store::manifest` does (`fw::judged_profile_from`).
///
/// # Errors
/// When `check` fails, the image does not fit the slot, a flasher option
/// does not apply to the board's flasher, the wiring table is invalid, or a
/// pinned build cannot read the config slot.
pub fn decide(
    wasm: &[u8],
    shown: &str,
    board: &'static Profile,
    manifest: Option<&Manifest>,
    flags: Flags<'_>,
    installed: impl Fn(&str) -> Result<Option<crate::fw::manifest::Manifest>>,
) -> Result<Plan> {
    // Never flash what does not run. Declared role names are part of the
    // guarantee (docs/app-workflow.md §4.7).
    // `check_passed` is recorded at each verdict so that the document of a
    // deploy that stopped on one tells it from a deploy that stopped on
    // something else (a pin, the wiring).
    let facts = check::facts(wasm).inspect_err(|_| ui::record("check_passed", &false))?;
    let declared: Option<&[String]> = manifest
        .filter(|m| !m.pin_roles.is_empty())
        .map(|m| m.pin_roles.as_slice());
    let provided = check::provided_roles(board, manifest);
    if facts.failures() > 0 {
        ui::record("check_passed", &false);
        bail!(
            "check failed ({} failures common to every board); see `wasmicon check {shown}`",
            facts.failures(),
        );
    }
    let tables = check::Tables::of(manifest, board);
    // With a `[firmware]` pin, the pinned build's limits (docs/firmware-manager.md §7).
    let (judged, pinned_facts, judged_note) =
        crate::fw::judged_profile_from(manifest, board, installed)?;
    let verdict = check::judge(wasm, judged, &facts, declared, &provided, tables);
    if !verdict.is_ok() {
        ui::record("check_passed", &false);
        bail!(
            "check failed ({} failures on {}); see `wasmicon check {shown} --board {}`",
            verdict.fails(),
            board.name,
            board.name
        );
    }

    // `[runtime] jit` goes in the app slot header (`slot::FLAG_JIT`,
    // docs/decisions.md A-14), not in the config slot. The compiled code
    // shares the arena with linear memory, so an app that fits interpreted
    // may not fit with the JIT: check that too before flashing, as `check`
    // does.
    let jit = manifest.is_some_and(|m| m.jit);
    if jit && let Err((_, e)) = check::instantiate_tier(wasm, judged, true) {
        ui::record("check_passed", &false);
        bail!(
            "the JIT tier does not fit on {}: {e}; see `wasmicon check {shown} --board {}`",
            board.name,
            board.name
        );
    }
    ui::record("check_passed", &true);
    let app = pack::build(wasm, jit);
    let slot = pack::fits(board, app.len())?;
    check_flash_baud(flags.flash_baud, slot.flasher)?;
    check_ser(flags.ser, slot.flasher)?;
    // The wiring table (docs/app-workflow.md §3.9). The firmware has no
    // default table, so it is written every time. The UART line only for an
    // app that imports `uart`: it needs format version 7, which an older
    // firmware refuses whole, roles and all.
    let wiring = match manifest {
        Some(m) => m.wiring(board, facts.per_iface.contains_key("uart"))?,
        None => Wiring::EMPTY,
    };
    if let Some(f) = &pinned_facts {
        crate::fw::check_formats(f, wiring.version())?;
    }
    let regions = pack::regions(&app, board, &wiring)?;

    Ok(Plan {
        board,
        slot,
        regions,
        writes: Vec::new(),
        wasm_len: wasm.len(),
        image_len: app.len(),
        crc: pack::crc_of(&app),
        jit,
        judged_note,
        expect: Expect {
            pin: manifest.and_then(|m| m.pinned_build(board)),
            jit,
            devices: [
                ("display", board.interfaces.display),
                ("touch", board.interfaces.touch),
            ]
            .into_iter()
            .filter(|(iface, on)| *on && facts.per_iface.contains_key(*iface))
            .map(|(iface, _)| iface)
            .collect(),
            drivers: [
                ("display", wiring.display.map(|d| d.driver())),
                ("touch", wiring.touch.map(|t| t.driver())),
            ]
            .into_iter()
            .filter(|(iface, _)| facts.per_iface.contains_key(*iface))
            .filter_map(|(iface, d)| Some((iface, d?)))
            .collect(),
        },
        roles: pack::describe_roles(&wiring.roles),
        display: pack::describe_display(&wiring),
        touch: pack::describe_touch(&wiring),
        buses: pack::describe_buses(&wiring),
        uart: wiring.uart1.map(pack::describe_uart),
    })
}

/// Writes the files the flasher takes next to the app and returns them in
/// the order they are flashed. They are kept so the same write can be
/// repeated and the CRC cross-checked against the device's log.
///
/// The names that only `deploy` writes (`<app>.uf2`, `<app>.config.bin`)
/// are removed when this deploy does not write them, so a file left by a
/// deploy to another board is never mistaken for this one's.
fn write_files(app: &Path, flasher: Flasher, regions: &[pack::Region; 2]) -> Result<Vec<Write>> {
    let put = |path: PathBuf, parts: &[&[u8]], offset: Option<u32>| -> Result<Write> {
        let bytes = parts.concat();
        std::fs::write(&path, &bytes)
            .with_context(|| format!("cannot write `{}`", path.display()))?;
        Ok(Write {
            path,
            offset,
            flash_len: if offset.is_some() {
                bytes.len()
            } else {
                bytes.len() / 2
            },
        })
    };
    let [a, c] = regions;
    let writes = match flasher {
        Flasher::Picotool => vec![put(
            app.with_extension("uf2"),
            &[&pack::uf2(regions)?],
            None,
        )?],
        // Fill the gap with erased bytes and write both in one call.
        Flasher::Espflash { .. } if merges(regions) => {
            let gap = vec![0xff; (c.offset - a.offset) as usize - a.bytes.len()];
            vec![put(
                app.with_extension("bin"),
                &[&a.bytes, &gap, &c.bytes],
                Some(a.offset),
            )?]
        }
        Flasher::Espflash { .. } => vec![
            put(app.with_extension("bin"), &[&a.bytes], Some(a.offset))?,
            put(
                app.with_extension("config.bin"),
                &[&c.bytes],
                Some(c.offset),
            )?,
        ],
    };
    for stale in [app.with_extension("uf2"), app.with_extension("config.bin")] {
        if !writes.iter().any(|w| w.path == stale) {
            match std::fs::remove_file(&stale) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    return Err(e).with_context(|| format!("cannot remove `{}`", stale.display()));
                }
                _ => {}
            }
        }
    }
    Ok(writes)
}

/// Checks, then flashes.
///
/// # Errors
/// When `prepare` fails. A flasher failure is `Ok(false)` (it is not a usage
/// error).
/// Printed under `buses:`. A firmware built before the bus lines refuses
/// the whole table (`roles format version not supported`) and runs with no
/// roles and its default pins.
pub const BUS_FIRMWARE_NOTE: &str = "  note: bus lines need a firmware whose `wasmicon id` line says \
     `roles=v6` or later;\n        an older one boots with no roles. Flash the firmware first \
     if it predates them";

/// Printed under `uart:`. A firmware built before the UART line refuses the
/// whole table (`roles format version not supported`) and runs with no roles.
pub const UART_FIRMWARE_NOTE: &str = "  note: the uart line needs a firmware whose `wasmicon id` line \
     says `roles=v7` or later;\n        an older one boots with no roles. Flash the firmware first \
     if it predates it";

pub fn run(opts: &Options) -> Result<bool> {
    // Set to `true` once the flasher succeeds, so the document of a deploy
    // that stopped anywhere before says the write did not complete.
    ui::record("flashed", &false);
    let plan = prepare(opts)?;

    print_summary(&plan, opts);
    for line in detail_lines(&plan) {
        ui::outln!("{line}");
    }

    let mode = Mode::of(opts, plan.slot.flasher);
    // Settled before anything is flashed, like every other bad option: the
    // app is flashed halted for the RTT capture, so a failure after the
    // write would leave the board parked in its bootloader.
    let rtt = if mode.rtt {
        Some(monitor::rtt_target(
            plan.board,
            opts.elf.as_deref(),
            opts.port.as_deref(),
            plan.jit,
        )?)
    } else {
        if opts.elf.is_some() {
            bail!("--elf is for the RTT capture of an ESP32 board (--monitor without --uart)");
        }
        if opts.uart && !mode.shared_port {
            bail!("--uart is for an ESP32 board; a Pico's trace is always on UART0");
        }
        None
    };

    // Several espflash calls must reach the same board. Without `--port`
    // espflash picks a port on each call (and asks, on a terminal), so pick
    // it once here.
    let port = match (opts.port.clone(), plan.writes.len(), plan.slot.flasher) {
        // The RTT capture flashes through the port it resets and reads through.
        _ if rtt.is_some() => rtt.as_ref().map(|t| t.port.clone()),
        (None, 2.., Flasher::Espflash { .. }) => Some(
            monitor::choose_flash(&monitor::ports())
                .context("the espflash calls must reach one board")?,
        ),
        (p, ..) => p,
    };

    // A pinned or JIT project: read the board's build first, and write
    // nothing when it is the wrong one (docs/decisions.md A-15) or, by its
    // manifest, lacks a driver the app opens (`driver_gate`). Other
    // projects make exactly the calls of before. The RTT capture has read
    // and checked the board already and left an ESP chip halted in its
    // bootloader; this read keeps it there, and a stop restarts it.
    if plan.expect.reads_board() {
        let halt = rtt.is_some();
        let board = crate::fw::current::read_build(&crate::fw::current::Current {
            board: plan.board,
            port: port.clone(),
            ser: opts.ser.clone(),
            halt,
        })?;
        let built = match &board {
            crate::fw::current::BoardBuild::Build(id) => crate::fw::build_facts(id),
            _ => Ok(None),
        };
        let (gate, drivers) = (
            gate(&plan.expect, &board, plan.board.name),
            driver_gate(&plan.expect, &board, &built, plan.board.name),
        );
        match (gate, drivers) {
            (Gate::Stop(why), _) | (_, Gate::Stop(why)) => {
                if let (true, Some(chip), Some(p)) =
                    (halt, monitor::rtt_chip(plan.board), port.as_deref())
                    && !monitor::espflash_reset(chip, p)
                {
                    ui::errln!(
                        "{}",
                        ui::warn(
                            "  the board may be left in its bootloader by the read; press RST"
                        )
                    );
                }
                bail!("{why}");
            }
            (Gate::Go(note), Gate::Go(drivers)) => {
                if let crate::fw::current::BoardBuild::Build(id) = &board {
                    ui::record("board_build", id);
                    ui::outln!("  board runs: {}", ui::em(id));
                }
                if let Some(n) = drivers {
                    ui::outln!("{n}");
                }
                if let Some(n) = note {
                    ui::outln!("{n}");
                    ui::outln!(
                        "       a firmware built without it runs the app interpreted; build one: {}",
                        ui::cmd(if opts.monitor && !opts.no_run {
                            jit_trace_build_command(plan.board, opts.uart)
                        } else {
                            jit_build_command(plan.board)
                        })
                    );
                }
            }
        }
    }

    // With `--monitor` on a board whose trace has its own port, open the port
    // and set the baud rate before anything is flashed: the app starts right
    // after the write (`picotool reboot`). Setting it while data flows mixes
    // up the lines (item 2 in the `monitor` module docs).
    let session = if opts.monitor && !opts.no_run && !mode.shared_port {
        let port = monitor::choose(&monitor::ports(), opts.port.as_deref())?;
        let s = monitor::open(&port, monitor::DEFAULT_BAUD)?;
        ui::errln!("opened {} (before flashing)", ui::em(s.port().display()));
        Some(s)
    } else {
        None
    };

    // Stage 1 uses an external flasher (docs/app-workflow.md §3.5). The tool
    // differs per board.
    let ser = opts.ser.as_deref();
    if !write_slot(
        &plan,
        port.as_deref(),
        ser,
        mode.keep_halted,
        opts.flash_baud,
    )? {
        return Ok(false);
    }
    ui::record("flashed", &true);

    if opts.no_run {
        ui::outln!("{} written; the app runs on the next reset", ui::good("->"));
        return Ok(true);
    }

    if let Some(target) = &rtt {
        ui::outln!(
            "{} resetting and capturing the trace over RTT:",
            ui::step("->")
        );
        let taken = monitor::run_rtt(
            target,
            &monitor::Options {
                port: None,
                baud: monitor::DEFAULT_BAUD,
                out: opts.out.clone(),
                idle: opts.idle,
                timeout: opts.timeout,
                source: monitor::Source::Rtt,
            },
        );
        if taken.is_err() {
            ui::errln!(
                "{}",
                ui::warn(
                    "  the board may be parked in the bootloader (flashed with --after no-reset).\n  \
                 press RST or run deploy again"
                )
            );
        }
        // The firmware's own lines go to RTT too, so the boot log's JIT line
        // is there to judge.
        return judge_capture(&plan, &taken?, monitor::Source::Rtt);
    }

    // Only espflash hands off, so the chip name is there.
    if let (true, Flasher::Espflash { chip }) = (mode.hand_off, plan.slot.flasher) {
        // `espflash monitor` resets through DTR/RTS and then reads. The port
        // is not opened here (an open port makes espflash fail with
        // `Resource busy`).
        ui::outln!(
            "{} handing reset and capture to espflash monitor:",
            ui::step("->")
        );
        let args = espflash_monitor_args(chip, port.as_deref());
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let taken = monitor::capture_cmd_stats(
            "espflash",
            &args,
            &monitor::Options {
                port: None,
                baud: monitor::DEFAULT_BAUD,
                out: opts.out.clone(),
                idle: opts.idle,
                timeout: opts.timeout,
                source: monitor::Source::UartEsp,
            },
        );
        if taken.is_err() {
            // The image was flashed with `--after no-reset`, so the board is
            // parked in the bootloader. Exiting silently looks like "powered
            // but nothing comes out" (`espflash reset` does not help: it
            // never exits; docs/verification-report.md §10).
            ui::errln!(
                "{}",
                ui::warn(
                    "  the board is parked in the bootloader (flashed with --after no-reset).\n  \
                 press EN or run deploy again"
                )
            );
        }
        return judge_capture(&plan, &taken?, monitor::Source::UartEsp);
    }

    // Both flashers have started the app by now (`write-bin` resets,
    // `picotool reboot` runs it).
    let Some(session) = session else {
        ui::outln!("{} running. To capture the trace:", ui::good("->"));
        if mode.shared_port {
            // An ESP32 board traces over RTT (docs/decisions.md A-16).
            ui::outln!(
                "    {}   {}",
                ui::cmd(format_args!(
                    "wasmicon monitor --board {} -o app.log",
                    plan.board.name
                )),
                ui::dim("# resets the board")
            );
        } else {
            ui::outln!(
                "    {}   {}",
                ui::cmd("wasmicon monitor -o app.log"),
                ui::dim("# then reset the board")
            );
        }
        ui::outln!(
            "{}",
            ui::dim("  next time, deploy --monitor does both in one step")
        );
        // The default build has no trace (docs/decisions.md A-20); the app
        // runs on it all the same, so this is only said.
        ui::outln!(
            "  both need a firmware built with the trace (`wasmicon fw install` with `--variant {}`)",
            crate::fw::Variant {
                trace: true,
                jit: plan.jit
            }
            .name()
        );
        return Ok(true);
    };

    ui::outln!("{} running; capturing the trace:", ui::step("->"));
    let stats = monitor::capture_stats(
        session,
        &monitor::Options {
            port: None,
            baud: monitor::DEFAULT_BAUD,
            out: opts.out.clone(),
            idle: opts.idle,
            timeout: opts.timeout,
            source: monitor::Source::UartPico,
        },
    )?;
    // Only a Pico board gets here: an ESP32 board shares its port (RTT or
    // the espflash hand-off above).
    judge_capture(&plan, &stats, monitor::Source::UartPico)
}

/// What `deploy` asks of the firmware on the board, from the project.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Expect {
    /// The build ID the `[firmware]` pin names on this board.
    pub pin: Option<String>,
    /// `[runtime] jit`: the firmware needs the JIT tier.
    pub jit: bool,
    /// The device interfaces (`display`, `touch`) the app imports that the
    /// board has: a firmware built without any driver of one does not
    /// link the app (docs/firmware-manager.md §8).
    pub devices: Vec<&'static str>,
    /// The device backends the app opens: the interface (`display`,
    /// `touch`) and the driver its `[board.<name>.*]` table names. Only for
    /// an interface the app imports.
    pub drivers: Vec<(&'static str, &'static str)>,
}

impl Expect {
    /// Whether the board has to be read before writing. A project with
    /// neither a pin nor the JIT deploys exactly as before, with no read.
    #[must_use]
    pub fn reads_board(&self) -> bool {
        self.pin.is_some() || self.jit
    }
}

/// `deploy`'s verdict on the board's firmware, before anything is written.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Gate {
    /// Write; with a note to print first, if any.
    Go(Option<String>),
    /// Write nothing; the reason names the fix.
    Stop(String),
}

/// Decides whether `deploy` writes, from what the project expects and what
/// the board's firmware says it is (docs/decisions.md A-15):
///
/// - with a pin, the board must run exactly the pinned build; a board that
///   cannot be read, or runs a firmware from before the build ID, stops it
/// - without a pin, a `[runtime] jit` app stops only on a build read
///   without the JIT; when the board cannot be read, the note of before
///   stands and `--monitor` still checks the boot log (`judge_capture`)
#[must_use]
pub fn gate(expect: &Expect, board: &crate::fw::current::BoardBuild, name: &str) -> Gate {
    use crate::fw::current::BoardBuild;
    let flash = |id: &str| {
        let version = id.split('/').next().unwrap_or(id);
        format!(
            "wasmicon fw install {version} --board {name} --variant {} && wasmicon fw flash {id}",
            id.rsplit('/').next().unwrap_or("trace")
        )
    };
    if let Some(pin) = &expect.pin {
        return match board {
            BoardBuild::Build(id) if id == pin => Gate::Go(None),
            BoardBuild::Build(id) => Gate::Stop(format!(
                "{name} runs {id}, but wasmicon.toml pins {pin}; flash the pinned build first:\n    {}",
                flash(pin)
            )),
            BoardBuild::Predates(raw) => Gate::Stop(format!(
                "{name} runs a firmware from before build IDs (`{raw}`), but wasmicon.toml pins \
                 {pin}; flash the pinned build first:\n    {}",
                flash(pin)
            )),
            BoardBuild::Unreadable(why) => Gate::Stop(format!(
                "cannot read the firmware on {name} ({why}), so the pin on {pin} cannot be \
                 checked; nothing was written"
            )),
        };
    }
    if expect.jit {
        return match board {
            BoardBuild::Build(id) if id.ends_with("+jit") => Gate::Go(None),
            BoardBuild::Build(id) => {
                let want = format!("{id}+jit");
                let fix = match not_a_release(id) {
                    // A build by hand or a local build names no release to
                    // install: build the port again with the JIT, or flash
                    // the release it was made from.
                    Some((release, rest)) => {
                        let rebuild = crate::pack::resolve_board(name)
                            .ok()
                            .zip(crate::fw::Variant::parse(&format!("{}+jit", leaf(id))).ok())
                            .map(|(p, v)| crate::fw::variant_build_command(p, v));
                        let release = flash(&format!("{release}/{rest}+jit"));
                        match rebuild {
                            Some(cmd) => format!("{cmd}\n  or a release's:\n    {release}"),
                            None => release,
                        }
                    }
                    None => flash(&want),
                };
                Gate::Stop(format!(
                    "the app asks for the JIT, but {name} runs {id}, which has none; \
                     flash a JIT build first:\n    {fix}"
                ))
            }
            BoardBuild::Predates(_) | BoardBuild::Unreadable(_) => Gate::Go(Some(
                "  jit: the board's build could not be read; --monitor checks the boot log for the JIT"
                    .to_string(),
            )),
        };
    }
    Gate::Go(None)
}

/// The release a build ID was made from and the rest of the ID, when the
/// ID is not a release's: a local build (`0.3.1+local.<hash>/...`) or a
/// build by hand (`0.3.1+dev/...`), which `fw install` cannot fetch.
fn not_a_release(id: &str) -> Option<(&str, &str)> {
    let (version, rest) = id.split_once('/')?;
    let (release, _) = version.split_once('+')?;
    Some((release, rest))
}

/// The last part of a build ID, its variant.
fn leaf(id: &str) -> &str {
    id.rsplit('/').next().unwrap_or(id)
}

/// Decides whether the board's firmware has the device interfaces the app
/// imports (`Expect::devices`) and the device backends it opens
/// (`Expect::drivers`), from the manifest of the build it runs
/// (`built`, docs/firmware-manager.md §7): a build without it answers
/// `open` with `unsupported`, or, with no driver of the interface at all,
/// does not link the app. A release has every backend of its board; a
/// local build may not (docs/firmware-manager.md §8). Without a manifest
/// for the build, as for a build by hand, or one that cannot be read, it
/// is not judged and said so; a
/// board that was not read, or runs a firmware from before build IDs, is
/// not judged either.
#[must_use]
pub fn driver_gate(
    expect: &Expect,
    board: &crate::fw::current::BoardBuild,
    built: &Result<Option<crate::fw::manifest::Facts>>,
    name: &str,
) -> Gate {
    let crate::fw::current::BoardBuild::Build(id) = board else {
        return Gate::Go(None);
    };
    if expect.devices.is_empty() && expect.drivers.is_empty() {
        return Gate::Go(None);
    }
    let list = || {
        let mut l: Vec<&str> = expect.devices.clone();
        for (iface, d) in &expect.drivers {
            l.retain(|x| x != iface);
            l.push(d);
        }
        l.join(", ")
    };
    let f = match built {
        Ok(Some(f)) => f,
        Ok(None) => {
            return Gate::Go(Some(format!(
                "  drivers: no manifest of `{id}` on this machine, so whether it has {} is not \
                 checked",
                list()
            )));
        }
        Err(e) => {
            return Gate::Go(Some(format!(
                "  drivers: cannot read the manifest of `{id}` ({e:#}), so whether it has {} is \
                 not checked",
                list()
            )));
        }
    };
    // `fw build` without --backends builds every driver.
    let fix = || {
        let rebuild = format!(
            "\n  build it with every driver: `wasmicon fw build --board {name} --variant {} \
             --source <dir>`, then `wasmicon fw flash` the ID it prints",
            leaf(id)
        );
        let release = match not_a_release(id) {
            Some((release, rest)) => format!(
                "\n  or flash the release it was made from, which has every driver: \
                 `wasmicon fw install {release} --board {name} --variant {v}` and \
                 `wasmicon fw flash {release}/{rest}`",
                v = leaf(id)
            ),
            None => String::new(),
        };
        format!("{rebuild}{release}")
    };
    // An interface with no driver at all is not in the firmware, and the
    // app does not link, whether or not the project names a driver for it.
    for iface in &expect.devices {
        if !f.interfaces.iter().any(|i| i == iface) {
            return Gate::Stop(format!(
                "the app imports `{iface}`, but `{name}` runs `{id}`, which was built without \
                 any {iface} driver, so the app would not link{}",
                fix()
            ));
        }
    }
    for (iface, d) in &expect.drivers {
        let has = if *iface == "touch" {
            &f.touch_drivers
        } else {
            &f.display_drivers
        };
        if !has.iter().any(|h| h == d) {
            return Gate::Stop(format!(
                "the app opens the `{d}` {iface} driver, but `{name}` runs `{id}`, which was \
                 built without it{}",
                fix()
            ));
        }
    }
    Gate::Go(None)
}

/// Judges a `--monitor` capture: usable, and for a `[runtime] jit` app, run
/// by a firmware that has the JIT. Before flashing, `deploy` cannot tell
/// which firmware the board has (it only prints a note); the
/// boot log says it, so this is where a JIT app on a firmware without the
/// tier fails (docs/decisions.md A-14).
///
/// # Errors
/// As `monitor::report`.
pub fn judge_capture(plan: &Plan, stats: &monitor::Stats, source: monitor::Source) -> Result<bool> {
    // `monitor::report` records the capture itself.
    let usable = monitor::report(stats, source, plan.jit)?;
    let ok = usable && !(plan.jit && stats.no_jit);
    ui::record("capture_ok", &ok);
    if plan.jit && stats.no_jit {
        ui::errln!(
            "{}\n    {}",
            ui::warn(format_args!(
                "  the app asks for the JIT, but the firmware on {} has none, so it ran interpreted.\n  \
                 Build and flash a firmware with the tier, then deploy again:",
                plan.board.name
            )),
            ui::cmd(jit_trace_build_command(
                plan.board,
                source != monitor::Source::Rtt
            ))
        );
        return Ok(false);
    }
    Ok(usable)
}

/// A file handed to the flasher, in the `--json` document.
#[derive(serde::Serialize)]
struct WriteJson {
    path: String,
    /// `None` for a UF2 file, which carries its own addresses.
    offset: Option<u32>,
    flash_len: usize,
}

/// Records the plan, before anything is flashed, so the document of a
/// deploy that stops at the flasher or the capture still says what it was
/// about to write.
fn record_plan(plan: &Plan) {
    ui::record("wasm_len", &plan.wasm_len);
    ui::record("image_len", &plan.image_len);
    ui::record("crc32", &plan.crc);
    ui::record("jit", &plan.jit);
    ui::record("slot", &pack::SlotJson::from(plan.slot));
    let regions: Vec<pack::RegionJson> = plan.regions.iter().map(pack::RegionJson::from).collect();
    ui::record("regions", &regions);
    let writes: Vec<WriteJson> = plan
        .writes
        .iter()
        .map(|w| WriteJson {
            path: w.path.to_string_lossy().into_owned(),
            offset: w.offset,
            flash_len: w.flash_len,
        })
        .collect();
    ui::record("files", &writes);
    ui::record("flash_len", &plan.flash_len());
}

/// The command that builds a firmware with the JIT tier for `board`, from
/// the repository root (`fw::build_command`).
#[must_use]
pub fn jit_build_command(board: &Profile) -> String {
    crate::fw::variant_build_command(
        board,
        crate::fw::Variant {
            trace: false,
            jit: true,
        },
    )
}

/// `jit_build_command` with the trace too, for what `deploy --monitor`
/// prints: the default build has none (docs/decisions.md A-20). `uart`: the
/// capture reads UART0, which an ESP32 board traces on with `trace-uart`
/// (`fw::trace_build_command`).
#[must_use]
pub fn jit_trace_build_command(board: &Profile, uart: bool) -> String {
    crate::fw::trace_build_command(board, true, uart)
}

/// Prints what is about to be written. The byte counts are what reaches
/// flash, region by region; the files handed to the flasher are named after
/// them (a UF2 file is twice the size of what it writes).
///
/// Offsets are flash offsets. The absolute address picotool works with
/// means nothing on the ESP32 boards, which flash by offset.
fn print_summary(plan: &Plan, opts: &Options) {
    ui::outln!("{}", head_line(plan, &opts.path.display().to_string()));
    let how = match (plan.slot.flasher, plan.writes.len()) {
        (Flasher::Picotool, _) => "one picotool load".to_string(),
        (Flasher::Espflash { .. }, 1) => "one espflash write-bin call".to_string(),
        (Flasher::Espflash { .. }, n) => format!("{n} espflash write-bin calls"),
    };
    ui::outln!("  writes {} B to flash in {how}:", plan.flash_len());
    for r in &plan.regions {
        ui::outln!("{}", region_line(r));
    }
    let gap = plan.flash_len() - plan.regions.iter().map(|r| r.bytes.len()).sum::<usize>();
    if gap > 0 {
        ui::outln!(
            "    {:<11} {:>9}  {gap:>6} B of 0xff, so both go in one call",
            "gap",
            ""
        );
    }
    let files: Vec<String> = plan
        .writes
        .iter()
        .map(|w| w.path.display().to_string())
        .collect();
    ui::outln!("  files: {}", files.join(", "));
}

/// The first line of the summary: the app, the board, the wasm size and the
/// image's CRC, which the device's log repeats.
#[must_use]
pub fn head_line(plan: &Plan, shown: &str) -> String {
    format!(
        "{shown} -> {}  wasm {} B, crc32 {:08x}",
        plan.board.name, plan.wasm_len, plan.crc
    )
}

/// One region of the summary: where it goes, its size in flash and how much
/// of it has meaning.
#[must_use]
pub fn region_line(r: &pack::Region) -> String {
    format!(
        "    {:<11} +{:#08x}  {:>6} B ({} B used)",
        r.what,
        r.offset,
        r.bytes.len(),
        r.content
    )
}

/// The lines after the regions: the wiring table, the bus and UART pins it
/// moves (with what they need of the firmware), the display and touch
/// entries, the pin and which limits judged the app.
#[must_use]
pub fn detail_lines(plan: &Plan) -> Vec<String> {
    let mut lines = vec![match &plan.roles {
        Some(r) => format!("  wiring: {r}"),
        None => format!(
            "  wiring: none (no roles handed out; see [board.{}.roles] in wasmicon.toml)",
            plan.board.wiring
        ),
    }];
    // Only when moved: a table without bus lines keeps the firmware's pins.
    // deploy writes the slots without reading the firmware, so it cannot
    // tell whether the firmware reads bus lines; it says what to look for.
    if let Some(b) = &plan.buses {
        lines.push(format!("  buses: {b}"));
        lines.push(BUS_FIRMWARE_NOTE.to_string());
    }
    if let Some(u) = &plan.uart {
        lines.push(format!("  uart: {u}"));
        lines.push(UART_FIRMWARE_NOTE.to_string());
    }
    if let Some(d) = &plan.display {
        lines.push(format!("  display: {d}"));
    }
    if let Some(t) = &plan.touch {
        lines.push(format!("  touch: {t}"));
    }
    if let Some(pin) = &plan.expect.pin {
        lines.push(format!("  firmware: {pin} (pinned)"));
    }
    if let Some(n) = &plan.judged_note {
        lines.push(format!("  {n}"));
    }
    lines
}

impl Plan {
    /// Bytes that reach flash: the regions, whole sectors each, and the gap
    /// between them when it is filled to make one call.
    #[must_use]
    pub fn flash_len(&self) -> usize {
        self.writes.iter().map(|w| w.flash_len).sum()
    }
}

/// Writes the app and config regions. The tool differs per board.
fn write_slot(
    plan: &Plan,
    port: Option<&Path>,
    ser: Option<&str>,
    keep_halted: bool,
    flash_baud: Option<u32>,
) -> Result<bool> {
    match plan.slot.flasher {
        // Both regions in one UF2, so one write. `-x` cannot start the app
        // from a UF2 that holds no executable image (picotool 2.3.1 fails
        // with "Cannot execute as file does not contain a valid RP2
        // executable image" after writing), so the write leaves the board in
        // BOOTSEL (`-F`, whether it was running or already there) and a
        // separate reboot starts the app once.
        Flasher::Picotool => {
            let file = plan.writes[0].path.to_string_lossy().into_owned();
            if !picotool(&picotool_load_uf2_args(&file, ser))? {
                return Ok(false);
            }
            if keep_halted {
                return Ok(true);
            }
            let reboot = with_ser(vec!["reboot".to_string()], ser);
            let reboot: Vec<&str> = reboot.iter().map(String::as_str).collect();
            let ok = spawn("picotool", &reboot)?;
            if !ok {
                ui::errln!(
                    "{}",
                    ui::warn(
                        "  the app is written but the board is still in BOOTSEL; \
                     run `picotool reboot` or deploy again"
                    )
                );
            }
            Ok(ok)
        }
        // `write-bin` takes one file at one offset, so one call per region.
        Flasher::Espflash { .. } => {
            let writes: Vec<(u32, String)> = plan
                .writes
                .iter()
                .map(|w| {
                    (
                        w.offset.unwrap_or(plan.regions[0].offset),
                        w.path.to_string_lossy().into_owned(),
                    )
                })
                .collect();
            let calls = espflash_calls(&writes, port, keep_halted, flash_baud);
            for (i, args) in calls.iter().enumerate() {
                if !espflash(args, flash_baud)? {
                    if i == 0 && calls.len() > 1 {
                        // Partway through the app, the slot fails its CRC and
                        // the firmware parks; before it, the old app and its
                        // table are intact.
                        ui::errln!(
                            "{}",
                            ui::warn(
                                "  nothing past the app was written; the board may be parked in \
                             its loader. deploy again"
                            )
                        );
                    } else if i > 0 {
                        // The new app with the previous table: on a reset it
                        // would drive the pins of another app's wiring.
                        ui::errln!(
                            "{}",
                            ui::warn(
                                "  the app is written but its config slot is not. do not reset \
                             the board (the new app would run with the previous wiring \
                             table); it is parked in its loader. deploy again"
                            )
                        );
                    }
                    return Ok(false);
                }
            }
            Ok(true)
        }
    }
}

/// The largest gap between the app and the config region that `deploy`
/// fills with `0xff` to write both in one espflash call.
///
/// A second `write-bin` call, connecting with the default reset, costs
/// about 0.9 s on the ESP32-C5 and 1.2 s on the ESP32-S3, more than erasing
/// and writing a gap this size. On the ESP32-C5 (64 KiB slot) one call of
/// 68 KiB took 1.776 s against 2.485 s for two calls of 12 KiB; on the
/// ESP32-S3 (1 MiB slot) two calls took 2.813 s against 7.636 s for one
/// (docs/verification-report.md §48, docs/verification-report.md §49).
pub const MERGE_GAP: u32 = 64 * 1024;

/// Whether the two regions go to espflash as one file (`MERGE_GAP`).
#[must_use]
pub fn merges(regions: &[pack::Region; 2]) -> bool {
    let app_end = regions[0].offset + regions[0].bytes.len() as u32;
    regions[1].offset >= app_end && regions[1].offset - app_end <= MERGE_GAP
}

/// The `espflash write-bin` calls for `(offset, file)` in order.
///
/// Every call but the last leaves the chip in its loader (`--after
/// no-reset`), so the app does not start between the app and the config
/// slot. Each call connects with espflash's default reset. Skipping it on
/// the later calls (`--before no-reset`) saved about 0.17 s on the ESP32-S3
/// but failed to connect on the ESP32-C5 and left that chip answering no
/// connection until its RESET button (docs/verification-report.md §49).
#[must_use]
pub fn espflash_calls(
    writes: &[(u32, String)],
    port: Option<&Path>,
    keep_halted: bool,
    flash_baud: Option<u32>,
) -> Vec<Vec<String>> {
    let last = writes.len().saturating_sub(1);
    writes
        .iter()
        .enumerate()
        .map(|(i, (offset, file))| {
            espflash_write_args(*offset, file, port, i < last || keep_halted, flash_baud)
        })
        .collect()
}

/// Refuses `--flash-baud` for a flasher that has no such setting, before
/// anything is written. picotool talks USB, so a speed would be silently
/// ignored and the next slow flash would look like a bug.
///
/// # Errors
/// When a speed is given for a picotool board.
pub fn check_flash_baud(flash_baud: Option<u32>, flasher: Flasher) -> Result<()> {
    // A `match`, so that a new flasher has to decide.
    match (flash_baud, flasher) {
        (None, _) | (Some(_), Flasher::Espflash { .. }) => Ok(()),
        (Some(_), Flasher::Picotool) => {
            bail!("--flash-baud is for boards flashed with espflash; picotool has no speed to set")
        }
    }
}

/// Refuses `--ser` for a board that espflash writes, which a serial port
/// (`--port`) selects instead.
///
/// # Errors
/// When a serial number is given for an espflash board.
pub fn check_ser(ser: Option<&str>, flasher: Flasher) -> Result<()> {
    match (ser, flasher) {
        (None, _) | (Some(_), Flasher::Picotool) => Ok(()),
        (Some(_), Flasher::Espflash { .. }) => {
            bail!("--ser picks a Pico for picotool; an espflash board is picked with --port")
        }
    }
}

/// Appends picotool's device filter. The serial number of a Pico is its chip
/// id, the same in BOOTSEL and under a wasmicon firmware with the USB console
/// (docs/decisions.md A-12), so one value selects the board in both states.
fn with_ser(mut args: Vec<String>, ser: Option<&str>) -> Vec<String> {
    if let Some(s) = ser {
        args.extend(["--ser".to_string(), s.to_string()]);
    }
    args
}

/// The arguments of `espflash monitor` for the capture after a deploy.
///
/// `--monitor-baud`: UART0 runs at `monitor::DEFAULT_BAUD`, and espflash
/// would read at its own default, 115200.
///
/// `--no-addresses`: by default espflash rewrites what it reads, appending
/// a symbol line in color after any text that looks like a code address. A
/// `blob.read` result whose data starts with `0x40004800` gained two lines
/// and a color code before the next call (docs/verification-report.md §32),
/// so the capture was no longer the trace the board printed.
#[must_use]
pub fn espflash_monitor_args(chip: &str, port: Option<&Path>) -> Vec<String> {
    let mut args = ["monitor", "-c", chip, "--non-interactive", "--no-addresses"]
        .map(str::to_string)
        .to_vec();
    // UART0's speed (`--baud` would be the ROM loader's, which flashing uses).
    args.extend([
        "--monitor-baud".to_string(),
        monitor::DEFAULT_BAUD.to_string(),
    ]);
    if let Some(dev) = port {
        args.extend(["--port".to_string(), dev.to_string_lossy().into_owned()]);
    }
    args
}

/// The arguments of `espflash write-bin` for one image.
///
/// `--baud` raises only the flashing speed: espflash switches the ROM
/// loader to it after connecting at 115200, and the native USB port of an
/// ESP32-S3 ignores it. A 4.2 MB assets image took 202 s at 115200
/// (docs/verification-report.md §30).
#[must_use]
pub fn espflash_write_args(
    offset: u32,
    image: &str,
    port: Option<&Path>,
    keep_halted: bool,
    flash_baud: Option<u32>,
) -> Vec<String> {
    let mut args = vec!["write-bin".to_string()];
    if let Some(dev) = port {
        args.extend(["--port".to_string(), dev.to_string_lossy().into_owned()]);
    }
    if let Some(b) = flash_baud {
        args.extend(["--baud".to_string(), b.to_string()]);
    }
    // With `--monitor` the board is not reset here. If it ran now, the output
    // would be over before the port is opened
    // (docs/verification-report.md §10). `espflash monitor` does the reset.
    if keep_halted {
        args.extend(["--after".to_string(), "no-reset".to_string()]);
    }
    args.extend([format!("{offset:#x}"), image.to_string()]);
    args
}

/// Writes `image` at `offset` of flash with the board's flasher. `deploy`
/// uses it for the app slot, `assets write` for the assets slot
/// (docs/app-workflow.md §3.10).
///
/// # Errors
/// When the flasher cannot be started. A flasher that runs and fails is
/// `Ok(false)`.
pub fn write_at(
    flasher: Flasher,
    offset: u32,
    image: &Path,
    port: Option<&Path>,
    ser: Option<&str>,
    keep_halted: bool,
    flash_baud: Option<u32>,
) -> Result<bool> {
    let image = image.to_string_lossy().into_owned();
    // Never branch on the board name string. The profile carries the tool, so
    // a new port cannot fall into a default branch.
    match flasher {
        // ESP32-S3 enters the ROM bootloader through DTR/RTS, so no button is
        // needed. `write-bin` takes a flash offset.
        Flasher::Espflash { .. } => {
            // `write-bin` takes a flash offset (unlike picotool's `-o`, which
            // is an address). It does `--after hard-reset` by default, so
            // reset is not called separately: `espflash reset` never exits,
            // keeps DTR/RTS asserted and leaves the board parked in download
            // mode (seen on hardware; docs/verification-report.md §10).
            let args = espflash_write_args(offset, &image, port, keep_halted, flash_baud);
            espflash(&args, flash_baud)
        }
        // A Pico in BOOTSEL, or running a firmware with the picotool reset
        // interface, which `-f` / `-F` reboot into BOOTSEL first.
        Flasher::Picotool => {
            let addr = pack::XIP_BASE + u64::from(offset);
            picotool(&picotool_load_args(&image, addr, keep_halted, ser))
        }
    }
}

/// Runs espflash and explains the usual causes of a failure.
fn espflash(args: &[String], flash_baud: Option<u32>) -> Result<bool> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let ok = spawn("espflash", &args)?;
    if !ok {
        ui::errln!(
            "{}",
            ui::warn("  if several serial ports exist, pick one with --port")
        );
        if let Some(b) = flash_baud {
            ui::errln!(
                "{}",
                ui::warn(format_args!(
                    "  if it failed partway, the USB-serial bridge may not hold {b} baud; \
                 try a lower --flash-baud"
                ))
            );
        }
    }
    Ok(ok)
}

/// Runs picotool and explains the usual cause of a failure.
fn picotool(args: &[String]) -> Result<bool> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let ok = spawn("picotool", &args)?;
    if !ok {
        ui::errln!(
            "{}",
            ui::warn(
                "  picotool reaches a board in BOOTSEL, or one running wasmicon firmware\n  \
             with the reset interface. Other firmware: hold BOOTSEL while plugging in\n  \
             USB, then run again. With several Picos connected, pick one with --ser\n  \
             (its USB serial number, which `picotool info -a` lists)"
            )
        );
    }
    Ok(ok)
}

/// The arguments of `picotool load` for a UF2 file (`pack::uf2`), which
/// carries its own addresses. `-F` reboots a running firmware into BOOTSEL
/// through its reset interface and leaves it there; a board already in
/// BOOTSEL stays there too.
#[must_use]
pub fn picotool_load_uf2_args(file: &str, ser: Option<&str>) -> Vec<String> {
    let args = ["load", file, "-t", "uf2", "-F"]
        .map(str::to_string)
        .to_vec();
    with_ser(args, ser)
}

/// The arguments of `picotool load` for one image at `addr`.
///
/// `-t bin` is explicit so the file type does not depend on the extension.
/// `-o` is an address, as picotool's help says ("Load offset (memory
/// address)"); an offset is rejected. `-f` reboots a running firmware into
/// BOOTSEL through its reset interface and back into the app afterwards,
/// and `-x` starts the app for a board that was in BOOTSEL already, so the
/// app starts once either way. `keep_halted` uses `-F` instead, which leaves
/// the board in BOOTSEL.
#[must_use]
pub fn picotool_load_args(
    image: &str,
    addr: u64,
    keep_halted: bool,
    ser: Option<&str>,
) -> Vec<String> {
    let mut args = ["load", image, "-t", "bin", "-o"]
        .map(str::to_string)
        .to_vec();
    args.push(format!("{addr:#x}"));
    if keep_halted {
        args.push("-F".to_string());
    } else {
        args.extend(["-f".to_string(), "-x".to_string()]);
    }
    with_ser(args, ser)
}

/// Runs an external command. Not found is an error; failure is `false`.
fn spawn(cmd: &str, args: &[&str]) -> Result<bool> {
    let status = Command::new(cmd)
        .args(args)
        .stdout(crate::ui::child_stdout())
        .status()
        .with_context(|| {
            format!("cannot start {cmd} (run `wasmicon doctor` to see what is installed)")
        })?;
    Ok(status.success())
}
