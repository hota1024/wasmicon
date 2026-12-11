//! `wasmicon.toml`: the one configuration file per project (docs/app-workflow.md §4.7).
//!
//! It holds what the app needs and how each board is wired. `deploy` writes
//! the wiring table (`[board.<name>.roles]`) to the config slot, and the
//! firmware answers `pin-by-role` from that table alone (it has no default
//! table; docs/app-workflow.md §3.9).
//!
//! ```toml
//! version = 1
//!
//! [requirements]
//! # Role names this app looks up through `board.pin-by-role`. No numbers here
//! pin-roles = ["lcd-cs", "lcd-dc", "lcd-rst"]
//!
//! [defaults]
//! board = "rp2350"
//! i2c-replay = "fixtures/sht4x.txt"
//! uart-replay = "fixtures/uart.txt"
//!
//! [board.rp2350.roles]   # the wiring on the desk; deploy writes it to the config slot
//! lcd-cs = 17
//! lcd-dc = 20
//! lcd-rst = 21
//!
//! [board.esp32s3.display] # the board's display backend (docs/device-layer.md §5.2)
//! driver = "ili9341"
//! cs = 10
//! dc = 14
//! rst = 15
//!
//! [board.esp32p4.display]
//! driver = "tab5"
//!
//! [board.esp32p4.touch]   # the touch panel over it (docs/device-layer.md §11.3)
//! driver = "tab5"
//!
//! [board.esp32s3.spi.0]   # moves spi.bus 0 off the firmware's default pins
//! sck = 1                 # (docs/abi-spec.md §8)
//! mosi = 2
//! miso = 3
//!
//! [board.esp32s3.i2c.0]   # likewise i2c.bus 0
//! sda = 4
//! scl = 5
//!
//! [board.esp32s3.uart.1]  # the guest's UART pins; no firmware has a default
//! tx = 17                 # (docs/abi-spec.md §8)
//! rx = 18
//!
//! [assets]               # read-only data the app opens; assets write flashes it
//! "font.psf" = "assets/terminus-12.psf"
//!
//! [runtime]
//! jit = true             # compile at load time instead of interpreting (docs/decisions.md A-14)
//! ```
//!
//! Schema rules (docs/app-workflow.md §4.7):
//!
//! - Nothing derivable is written. The app name and language come from
//!   `Cargo.toml` / `asconfig.json` (a second copy always drifts).
//! - One file per app, even inside a workspace.
//! - Requirements only. "Works without `led`" degradation is not expressed
//!   in v0.1.
//! - Role names are free-form; the firmware has no vocabulary. Up to 16
//!   characters of `a-z` / `0-9` / `-`, starting with a lowercase letter
//!   (`wasmicon_port::roles::valid_name`).
//! - "This board has no such role" is `"none"` (same as omitting the key:
//!   nothing is handed out).
//! - Asset names follow `wasmicon_port::assets::valid_name` (1 to 32 of
//!   `a-z` / `0-9` / `-` / `_` / `.`, starting with a letter or a digit); a
//!   name with a `.` is a quoted key. At most 8 assets. What the app can
//!   open on a device is exactly this table (`assets write` replaces the
//!   slot with it), so there is no separate declaration.
//! - Paths are relative to the directory of `wasmicon.toml`. Relative to the
//!   CLI's cwd they would break depending on where the CLI is run from.
//! - Unknown keys are errors. Ignoring them silently hides "I set it but it
//!   has no effect".
//! - A `version` newer than the CLI supports is an error; an older one is
//!   accepted.
//! - The file is optional. `check` / `run` work without it.

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use wasmicon_port::assets;
use wasmicon_port::profile::{self, Profile};
use wasmicon_port::roles::{
    self, Bus, BusError, Buses, DisplayConfig, I2cPins, Limits, MAX_SCALE, PinFault, RoleMap,
    Signal, SpiPins, TouchConfig, UartError, UartFault, UartPins, UartSignal, Wiring,
};

/// The `version` this CLI can read.
pub const SUPPORTED_VERSION: u32 = 1;

/// File name. Searched upward, like `cargo` does.
pub const FILE_NAME: &str = "wasmicon.toml";

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Raw {
    version: u32,
    #[serde(default)]
    requirements: RawRequirements,
    #[serde(default)]
    defaults: RawDefaults,
    /// `[board.<name>.roles]`.
    #[serde(default)]
    board: BTreeMap<String, RawBoard>,
    /// `[assets]`: asset name -> file.
    #[serde(default)]
    assets: BTreeMap<String, PathBuf>,
    #[serde(default)]
    runtime: RawRuntime,
    /// `[firmware]`: the release this project runs on.
    firmware: Option<RawFirmware>,
}

/// `[firmware]` (docs/firmware-manager.md §5).
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct RawFirmware {
    version: String,
    variant: Option<String>,
}

/// `[runtime]`: how the firmware runs the app, the same on every board.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct RawRuntime {
    #[serde(default)]
    jit: bool,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct RawRequirements {
    /// Role names this app looks up through `pin-by-role`.
    #[serde(default)]
    pin_roles: Vec<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct RawDefaults {
    board: Option<String>,
    i2c_replay: Option<PathBuf>,
    uart_replay: Option<PathBuf>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct RawBoard {
    /// Role name -> GPIO number, or `"none"`.
    #[serde(default)]
    roles: BTreeMap<String, toml::Value>,
    /// `[board.<name>.display]`.
    display: Option<RawDisplay>,
    /// `[board.<name>.touch]`.
    touch: Option<RawTouch>,
    /// `[board.<name>.spi.<index>]`: bus index -> pins. Read as plain
    /// values so that an index other than 0 is refused for that reason, not
    /// for a key it lacks (`build_buses`).
    #[serde(default)]
    spi: BTreeMap<String, toml::Value>,
    /// `[board.<name>.i2c.<index>]`: bus index -> pins.
    #[serde(default)]
    i2c: BTreeMap<String, toml::Value>,
    /// `[board.<name>.uart.<index>]`: UART index -> pins.
    #[serde(default)]
    uart: BTreeMap<String, toml::Value>,
}

/// `[board.<name>.uart.1]` (docs/abi-spec.md §8). Both pins: the guest's UART
/// has no default pins on any firmware.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawUart {
    tx: u32,
    rx: u32,
}

/// `[board.<name>.spi.0]` (docs/abi-spec.md §8). All three pins: an SPI bus
/// without MISO would read something different per chip.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSpi {
    sck: u32,
    mosi: u32,
    miso: u32,
}

/// `[board.<name>.i2c.0]` (docs/abi-spec.md §8).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawI2c {
    sda: u32,
    scl: u32,
}

/// `[board.<name>.touch]` (docs/device-layer.md §11.3).
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct RawTouch {
    /// `"tab5"` or `"xpt2046"`.
    driver: String,
    /// XPT2046 chip select; required.
    cs: Option<u32>,
    /// XPT2046 PENIRQ; optional.
    irq: Option<u32>,
    /// XPT2046 raw readings at the panel's edges at rotation 0; required.
    x_min: Option<u32>,
    x_max: Option<u32>,
    y_min: Option<u32>,
    y_max: Option<u32>,
}

/// `[board.<name>.display]` (docs/device-layer.md §5.2).
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct RawDisplay {
    /// `"ili9341"`, `"st7789"` or `"tab5"`.
    driver: String,
    /// SPI bus index; default 0.
    spi: Option<u32>,
    cs: Option<u32>,
    dc: Option<u32>,
    /// Required for the ILI9341, optional for the ST7789.
    rst: Option<u32>,
    /// Backlight GPIO, driven high once the panel is on; ST7789 only.
    bl: Option<u32>,
    /// 0, 90, 180 or 270; default 90 (320x240 landscape, as the apps draw).
    rotation: Option<u32>,
    /// Panel pixels per guest pixel in each direction, 1 to 4; default 1
    /// (docs/TODO.md §6-10).
    scale: Option<u32>,
}

/// A loaded `wasmicon.toml`.
#[derive(Debug)]
pub struct Manifest {
    /// Directory of the file. Relative paths resolve against it.
    pub dir: PathBuf,
    /// Role names this app looks up (a declaration; check / deploy cross-check
    /// them against the wiring table).
    pub pin_roles: Vec<String>,
    /// Board used when `--board` is absent.
    pub default_board: Option<String>,
    /// File used when `--i2c-replay` is absent (already resolved against
    /// `dir`).
    pub default_i2c_replay: Option<PathBuf>,
    /// File used when `--uart-replay` is absent (already resolved against
    /// `dir`).
    pub default_uart_replay: Option<PathBuf>,
    /// Per-board wiring tables (`deploy` writes them to the config slot;
    /// docs/app-workflow.md §3.9). Checked against the board's constraints
    /// (range, reserved pins, bus pins, duplicates) at load time.
    pub board_roles: BTreeMap<String, BTreeMap<String, Option<u32>>>,
    /// Per-board display entries, written to the config slot with the roles
    /// (docs/device-layer.md §5.2). Checked against the board and its roles at
    /// load time.
    pub board_display: BTreeMap<String, DisplayConfig>,
    /// Per-board touch entries, written to the config slot next to the
    /// display entry (docs/device-layer.md §11.3). Checked against the board
    /// and its display entry at load time.
    pub board_touch: BTreeMap<String, TouchConfig>,
    /// Per-board bus pins in place of the firmware's defaults
    /// (`[board.<name>.spi.0]` / `[board.<name>.i2c.0]`), written to the
    /// config slot with the roles. Checked against the board at load time;
    /// the roles and the backends are checked against the pins in effect.
    pub board_buses: BTreeMap<String, Buses>,
    /// Per-board pins of the guest's UART (`[board.<name>.uart.1]`), written
    /// to the config slot with the roles for an app that imports `uart`
    /// (`wiring`). Checked against the board and the
    /// bus pins in effect at load time; the roles and the backends are
    /// checked against them. Without one, `uart.port.open(1, ...)` is
    /// `unsupported` on that board.
    pub board_uart: BTreeMap<String, UartPins>,
    /// Asset name -> file (already resolved against `dir`): what `run` serves
    /// to the guest and `assets write` puts in the board's assets slot
    /// (docs/app-workflow.md §3.10). Names are checked at load time; the
    /// files are checked by the commands that read them. The map's order
    /// (by name) is the order of the slot's directory.
    pub assets: BTreeMap<String, PathBuf>,
    /// `[runtime] jit`: the firmware compiles the app with the JIT tier
    /// before running it (docs/decisions.md A-14). `deploy` and `pack` set
    /// `slot::FLAG_JIT` in the app slot header; `run` and `check` follow it
    /// unless told otherwise.
    pub jit: bool,
    /// `[firmware]`: the release build this project runs on, if pinned.
    pub firmware: Option<FirmwarePin>,
}

/// `[firmware] version` and `variant`: a pin on one release build
/// (docs/firmware-manager.md §5, docs/TODO.md §8-2). It guards
/// reproducibility; compatibility is still judged per axis.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FirmwarePin {
    /// A release version; local builds (`+...`) cannot be pinned
    /// (docs/TODO.md §8-4).
    pub version: String,
    /// `variant = "notrace"` (the default, as for `fw install`,
    /// docs/decisions.md A-20) or `"trace"`. The JIT is not a key:
    /// `[runtime] jit` adds it.
    pub trace: bool,
}

impl Manifest {
    /// The build ID the pin names on `board`: the pinned variant, with
    /// `+jit` for a `[runtime] jit` project. `None` without a pin.
    #[must_use]
    pub fn pinned_build(&self, board: &Profile) -> Option<String> {
        let pin = self.firmware.as_ref()?;
        let v = crate::fw::Variant {
            trace: pin.trace,
            jit: self.jit,
        };
        Some(crate::fw::build_id(&pin.version, board, v))
    }

    /// The board's wiring table in the form written to the config slot.
    ///
    /// A firmware variant reads its board's table (`Profile::wiring`;
    /// `esp32s3-psram` reads `[board.esp32s3.roles]`). An empty table (no
    /// roles handed out) when the board has none.
    ///
    /// # Errors
    /// When the table violates the board's constraints (already checked by
    /// `load`, so in practice only after a profile change).
    pub fn role_map(&self, board: &'static Profile) -> Result<RoleMap> {
        match self.board_roles.get(board.wiring) {
            Some(table) => build_map(table, board, &self.limits(board)?),
            None => Ok(RoleMap::EMPTY),
        }
    }

    /// The bus pins `[board.<wiring>.spi.0]` / `[board.<wiring>.i2c.0]`
    /// move; `None` where the firmware's default stays.
    #[must_use]
    pub fn buses(&self, board: &'static Profile) -> Buses {
        self.board_buses
            .get(board.wiring)
            .copied()
            .unwrap_or(Buses::NONE)
    }

    /// The pins of the guest's UART, if `[board.<wiring>.uart.1]` exists.
    #[must_use]
    pub fn uart(&self, board: &'static Profile) -> Option<UartPins> {
        self.board_uart.get(board.wiring).copied()
    }

    /// The board's limits with this file's bus and UART pins in effect.
    ///
    /// # Errors
    /// When the bus or UART pins violate the board's constraints (already
    /// checked by `load`).
    pub fn limits(&self, board: &'static Profile) -> Result<Limits<'static>> {
        let uart = self.uart(board);
        uart_limits(
            board,
            &bus_limits(board, &self.buses(board))?,
            uart.as_ref(),
        )
    }

    /// The board's display entry, if `[board.<wiring>.display]` exists.
    #[must_use]
    pub fn display(&self, board: &'static Profile) -> Option<DisplayConfig> {
        self.board_display.get(board.wiring).copied()
    }

    /// The board's touch entry, if `[board.<wiring>.touch]` exists.
    #[must_use]
    pub fn touch(&self, board: &'static Profile) -> Option<TouchConfig> {
        self.board_touch.get(board.wiring).copied()
    }

    /// What `deploy` writes to the board's config slot: the roles, the
    /// display and touch entries, the bus pins and, for an app that imports
    /// `uart` (`uses_uart`), the UART pins. Without them the table keeps the
    /// lowest format version its entries need (`Wiring::version`): the UART
    /// line needs version 7, and a firmware that reads only up to 6 would
    /// refuse the whole table, the roles of an app that has no UART included.
    ///
    /// # Errors
    /// As `role_map`.
    pub fn wiring(&self, board: &'static Profile, uses_uart: bool) -> Result<Wiring> {
        Ok(Wiring {
            roles: self.role_map(board)?,
            display: self.display(board),
            touch: self.touch(board),
            buses: self.buses(board),
            uart1: self.uart(board).filter(|_| uses_uart),
        })
    }
}

/// Turns `[board.<name>.display]` into a `DisplayConfig` and checks it against
/// the board and its roles, as the firmware does at boot.
fn build_display(
    raw: &RawDisplay,
    board: &'static Profile,
    limits: &Limits<'_>,
    roles: &RoleMap,
) -> Result<DisplayConfig> {
    let at = format!("[board.{}.display]", board.wiring);
    let d = match raw.driver.as_str() {
        "ili9341" => {
            let pin = |v: Option<u32>, key: &str| {
                v.with_context(|| format!("{at}: driver = \"ili9341\" needs `{key}`"))
            };
            if raw.bl.is_some() {
                bail!("{at}: driver = \"ili9341\" takes no `bl`");
            }
            DisplayConfig::Ili9341 {
                spi: raw.spi.unwrap_or(0),
                cs: pin(raw.cs, "cs")?,
                dc: pin(raw.dc, "dc")?,
                rst: pin(raw.rst, "rst")?,
                rotation: raw.rotation.unwrap_or(90),
                scale: raw.scale.unwrap_or(1),
            }
        }
        "st7789" => {
            let pin = |v: Option<u32>, key: &str| {
                v.with_context(|| format!("{at}: driver = \"st7789\" needs `{key}`"))
            };
            DisplayConfig::St7789 {
                spi: raw.spi.unwrap_or(0),
                cs: pin(raw.cs, "cs")?,
                dc: pin(raw.dc, "dc")?,
                rst: raw.rst,
                bl: raw.bl,
                rotation: raw.rotation.unwrap_or(90),
                scale: raw.scale.unwrap_or(1),
            }
        }
        "tab5" => {
            // The Tab5 panel is the board's own; its pins are fixed.
            if raw.spi.is_some()
                || raw.cs.is_some()
                || raw.dc.is_some()
                || raw.rst.is_some()
                || raw.bl.is_some()
                || raw.rotation.is_some()
            {
                bail!("{at}: driver = \"tab5\" takes no keys but `scale`");
            }
            DisplayConfig::Tab5 {
                scale: raw.scale.unwrap_or(1),
            }
        }
        other => bail!(
            "{at}: unknown driver `{other}` (known: {})",
            DisplayConfig::DRIVERS.join(", ")
        ),
    };
    // Which firmware has which driver is the profile's list.
    if !board.interfaces.display_drivers.contains(&d.driver()) {
        bail!(
            "{at}: the {} firmware has no `{}` driver (it has: {})",
            board.name,
            d.driver(),
            if board.interfaces.display_drivers.is_empty() {
                "none".to_string()
            } else {
                board.interfaces.display_drivers.join(", ")
            }
        );
    }
    if !d.scale_fits() {
        let (w, h) = d.panel_size();
        bail!(
            "{at}: `scale = {}` must be 1 to {MAX_SCALE} and divide the panel's {w}x{h}",
            d.scale()
        );
    }
    d.check(limits, roles)
        .map_err(|e| anyhow::anyhow!("{at}: {}", e.reason()))?;
    Ok(d)
}

/// Turns `[board.<name>.touch]` into a `TouchConfig` and checks it against
/// the board, its display entry and its roles, as the firmware does at boot.
fn build_touch(
    raw: &RawTouch,
    board: &'static Profile,
    display: Option<&DisplayConfig>,
    limits: &Limits<'_>,
    roles: &RoleMap,
) -> Result<TouchConfig> {
    let at = format!("[board.{}.touch]", board.wiring);
    let t = match raw.driver.as_str() {
        "tab5" => {
            if raw.cs.is_some()
                || raw.irq.is_some()
                || raw.x_min.is_some()
                || raw.x_max.is_some()
                || raw.y_min.is_some()
                || raw.y_max.is_some()
            {
                bail!("{at}: driver = \"tab5\" takes no other keys");
            }
            TouchConfig::Tab5
        }
        "xpt2046" => {
            // No default calibration: modules differ, and a wrong one puts
            // every point somewhere else (docs/device-layer.md §11.3).
            let need = |v: Option<u32>, key: &str| {
                v.with_context(|| format!("{at}: driver = \"xpt2046\" needs `{key}`"))
            };
            TouchConfig::Xpt2046 {
                cs: need(raw.cs, "cs")?,
                irq: raw.irq,
                x_min: need(raw.x_min, "x-min")?,
                x_max: need(raw.x_max, "x-max")?,
                y_min: need(raw.y_min, "y-min")?,
                y_max: need(raw.y_max, "y-max")?,
            }
        }
        other => bail!(
            "{at}: unknown driver `{other}` (known: {})",
            TouchConfig::DRIVERS.join(", ")
        ),
    };
    if !board.interfaces.touch_drivers.contains(&t.driver()) {
        bail!(
            "{at}: the {} firmware has no `{}` driver (it has: {})",
            board.name,
            t.driver(),
            if board.interfaces.touch_drivers.is_empty() {
                "none".to_string()
            } else {
                board.interfaces.touch_drivers.join(", ")
            }
        );
    }
    // `check` answers `BadTouch` for the display and for the calibration
    // alike; these say which.
    match display {
        None => bail!("{at}: needs [board.{}.display]", board.wiring),
        Some(d) if d.driver() != t.display_driver() => bail!(
            "{at}: driver = \"{}\" needs the display driver \"{}\", not \"{}\"",
            t.driver(),
            t.display_driver(),
            d.driver()
        ),
        Some(_) => {}
    }
    if let TouchConfig::Xpt2046 {
        x_min,
        x_max,
        y_min,
        y_max,
        ..
    } = t
    {
        for (axis, lo, hi) in [("x", x_min, x_max), ("y", y_min, y_max)] {
            if lo == hi || lo.max(hi) > roles::XPT2046_RAW_MAX {
                bail!(
                    "{at}: {axis}-min and {axis}-max must differ and be at most {}",
                    roles::XPT2046_RAW_MAX
                );
            }
        }
    }
    t.check(display, limits, roles)
        .map_err(|e| anyhow::anyhow!("{at}: {}", e.reason()))?;
    Ok(t)
}

/// Turns one `[board.<name>.roles]` table into a `RoleMap`. `"none"` entries
/// are not handed out.
fn build_map(
    table: &BTreeMap<String, Option<u32>>,
    board: &'static Profile,
    limits: &Limits<'_>,
) -> Result<RoleMap> {
    let mut map = RoleMap::EMPTY;
    for (role, pin) in table {
        if let Some(pin) = *pin {
            map.insert(role.as_bytes(), pin, limits).map_err(|e| {
                anyhow::anyhow!(
                    "[board.{}.roles] {role} = {pin}: {}",
                    board.wiring,
                    e.reason()
                )
            })?;
        }
    }
    Ok(map)
}

/// Turns `[board.<name>.spi.*]` / `[board.<name>.i2c.*]` into the bus pins
/// they move and checks them with the firmware's own check
/// (`Limits::with_buses`), so the CLI and the firmware cannot disagree. Says
/// which pin fails and why (`bus_error`), which the firmware's `BadBus` does
/// not.
fn build_buses(
    spi: &BTreeMap<String, toml::Value>,
    i2c: &BTreeMap<String, toml::Value>,
    board: &'static Profile,
) -> Result<Buses> {
    let name = board.wiring;
    let mut buses = Buses::NONE;
    for (index, raw) in spi {
        if index != "0" {
            bail!("[board.{name}.spi.{index}]: only spi bus `0` can be moved");
        }
        let raw: RawSpi = raw.clone().try_into().with_context(|| {
            format!("[board.{name}.spi.0]: needs `sck`, `mosi` and `miso` and nothing else")
        })?;
        buses.spi0 = Some(SpiPins {
            sck: raw.sck,
            mosi: raw.mosi,
            miso: raw.miso,
        });
    }
    for (index, raw) in i2c {
        if index != "0" {
            bail!("[board.{name}.i2c.{index}]: only i2c bus `0` can be moved");
        }
        let raw: RawI2c = raw.clone().try_into().with_context(|| {
            format!("[board.{name}.i2c.0]: needs `sda` and `scl` and nothing else")
        })?;
        buses.i2c0 = Some(I2cPins {
            sda: raw.sda,
            scl: raw.scl,
        });
    }
    bus_limits(board, &buses)?;
    Ok(buses)
}

/// The board's limits with `buses` in effect.
///
/// # Errors
/// What `bus_error` says about a table the firmware would refuse.
fn bus_limits(board: &'static Profile, buses: &Buses) -> Result<Limits<'static>> {
    Limits::of(board)
        .with_buses(buses)
        .map_err(|e| bus_error(e, buses, board))
}

/// The message for a bus table the firmware would refuse. A pin of a bus the
/// table keeps can be the one that fails (a moved bus landing on it), so the
/// message then points at the moved bus, the one the table names.
fn bus_error(e: BusError, over: &Buses, board: &'static Profile) -> anyhow::Error {
    let name = board.wiring;
    let moved = |s: Signal| match s.bus() {
        Bus::Spi0 => over.spi0.is_some(),
        Bus::I2c0 => over.i2c0.is_some(),
    };
    let at = |s: Signal, pin: u32| {
        format!(
            "[board.{name}.{}.0] {} = {pin}",
            s.bus().interface(),
            s.key()
        )
    };
    let limits = Limits::of(board);
    match e {
        BusError::Fixed => {
            anyhow::anyhow!(
                "[board.{name}]: the `{}` firmware cannot move its bus pins",
                board.name
            )
        }
        BusError::NoBus(bus) => anyhow::anyhow!(
            "[board.{name}.{}.0]: the `{}` firmware has no {} bus `0`",
            bus.interface(),
            board.name,
            bus.interface()
        ),
        BusError::Pin { signal, pin, fault } => match fault {
            PinFault::OutOfRange => anyhow::anyhow!(
                "{}: out of range (the board has GPIO `0` to `{}`)",
                at(signal, pin),
                limits.gpio_count.min(256) - 1
            ),
            PinFault::Reserved => anyhow::anyhow!("{}: the pin is reserved", at(signal, pin)),
            PinFault::Fixed => anyhow::anyhow!(
                "{}: spi bus `1` uses it, and that pin does not move",
                at(signal, pin)
            ),
            PinFault::NotRoutable => {
                let can: Vec<String> = (0..limits.gpio_count)
                    .filter(|&n| limits.mux.routes(signal, n) && !limits.reserved.contains(&n))
                    .map(|n| format!("`{n}`"))
                    .collect();
                anyhow::anyhow!(
                    "{}: the `{}` cannot route `{}` there (it can: {})",
                    at(signal, pin),
                    board.name,
                    signal.key(),
                    can.join(", ")
                )
            }
            PinFault::Shared(other) if other.bus() == signal.bus() => anyhow::anyhow!(
                "{}: `{}` of the same bus uses it too",
                at(signal, pin),
                other.key()
            ),
            PinFault::Shared(other) => {
                // Name the pin from the table; the other may be a default.
                let (here, there) = if moved(signal) {
                    (signal, other)
                } else {
                    (other, signal)
                };
                let (kept, hint) = if moved(there) {
                    ("", "")
                } else {
                    ("the default ", " (move that bus as well)")
                };
                anyhow::anyhow!(
                    "{}: {kept}`{}` of {} bus `0` uses it too{hint}",
                    at(here, pin),
                    there.key(),
                    there.bus().interface()
                )
            }
        },
    }
}

/// Turns `[board.<name>.uart.*]` into the pins of the guest's UART. Only
/// index 1 exists: index 0 belongs to the firmware on every board
/// (docs/abi-spec.md §7).
fn build_uart(
    uart: &BTreeMap<String, toml::Value>,
    board: &'static Profile,
) -> Result<Option<UartPins>> {
    let name = board.wiring;
    let mut out = None;
    for (index, raw) in uart {
        if index != "1" {
            bail!("[board.{name}.uart.{index}]: only uart `1` is the guest's");
        }
        let raw: RawUart = raw.clone().try_into().with_context(|| {
            format!("[board.{name}.uart.1]: needs `tx` and `rx` and nothing else")
        })?;
        out = Some(UartPins {
            tx: raw.tx,
            rx: raw.rx,
        });
    }
    Ok(out)
}

/// The limits with the UART pins in effect, checked by the firmware's own
/// check (`Limits::with_uart`). Says which pin fails and why, which the
/// firmware's `BadUart` does not.
///
/// # Errors
/// What `uart_error` says about pins the firmware would refuse.
fn uart_limits(
    board: &'static Profile,
    limits: &Limits<'static>,
    uart: Option<&UartPins>,
) -> Result<Limits<'static>> {
    limits
        .with_uart(uart)
        .map_err(|e| uart_error(e, board, limits))
}

/// The message for UART pins the firmware would refuse.
fn uart_error(e: UartError, board: &'static Profile, limits: &Limits<'_>) -> anyhow::Error {
    let name = board.wiring;
    match e {
        UartError::Fixed => anyhow::anyhow!(
            "[board.{name}.uart.1]: the `{}` firmware gives the guest no uart pins",
            board.name
        ),
        UartError::Pin { signal, pin, fault } => {
            let at = format!("[board.{name}.uart.1] {} = {pin}", signal.key());
            match fault {
                UartFault::OutOfRange => anyhow::anyhow!(
                    "{at}: out of range (the board has GPIO `0` to `{}`)",
                    limits.gpio_count.min(256) - 1
                ),
                UartFault::Reserved => anyhow::anyhow!("{at}: the pin is reserved"),
                UartFault::NotRoutable => {
                    // Only pins that pass `with_uart` here: routable, not
                    // reserved and not a bus pin in effect.
                    let can: Vec<String> = (0..limits.gpio_count)
                        .filter(|&n| {
                            limits.mux.routes_uart(signal, n)
                                && !limits.reserved.contains(&n)
                                && !limits.is_bus_pin(n)
                        })
                        .map(|n| format!("`{n}`"))
                        .collect();
                    anyhow::anyhow!(
                        "{at}: the `{}` cannot route uart `1` `{}` there (it can: {})",
                        board.name,
                        signal.key(),
                        can.join(", ")
                    )
                }
                UartFault::BusPin => anyhow::anyhow!(
                    "{at}: a spi / i2c bus uses it (move the bus, or pick another pin)"
                ),
                UartFault::Shared => {
                    anyhow::anyhow!("{at}: `{}` uses it too", UartSignal::Tx.key())
                }
            }
        }
    }
}

/// Searches upward from `dir` for `wasmicon.toml`.
///
/// # Errors
/// When the file found cannot be read or is invalid. Not finding one is not
/// an error (the file is optional).
pub fn find(from: &Path) -> Result<Option<Manifest>> {
    let mut dir = Some(from);
    while let Some(d) = dir {
        let candidate = d.join(FILE_NAME);
        if candidate.is_file() {
            return Ok(Some(load(&candidate)?));
        }
        dir = d.parent();
    }
    Ok(None)
}

/// Loads one file.
///
/// # Errors
/// When the file cannot be read, is not valid TOML, has unknown keys, has a
/// newer `version`, has a malformed role name, or has a wiring table that
/// violates the board's constraints.
pub fn load(path: &Path) -> Result<Manifest> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("cannot read `{}`", path.display()))?;
    parse(&text, path)
}

/// Reads the text of a manifest as `load` reads the file at `path`: the
/// errors name `path`, and `[assets]` and the replay files resolve against
/// its directory. Wasmicon Studio, which has no file system, passes the
/// editor's text with `wasmicon.toml` as the path.
///
/// # Errors
/// As `load`, except that nothing is read.
pub fn parse(text: &str, path: &Path) -> Result<Manifest> {
    let raw: Raw = toml::from_str(text).with_context(|| {
        format!(
            "cannot read `{}` (unknown key or wrong type)",
            path.display()
        )
    })?;

    if raw.version > SUPPORTED_VERSION {
        bail!(
            "`{}` has version = {}, newer than this wasmicon reads (up to {})",
            path.display(),
            raw.version,
            SUPPORTED_VERSION
        );
    }

    let dir = path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();

    // Role names are not matched against a vocabulary (the firmware has
    // none); only the format is checked. A typo surfaces as "declaration
    // (pin-roles) and wiring table disagree", which check / deploy stop
    // without a device attached.
    let mut pin_roles = Vec::new();
    for name in &raw.requirements.pin_roles {
        valid_role(name)
            .with_context(|| format!("`{}`: invalid [requirements] pin-roles", path.display()))?;
        pin_roles.push(name.clone());
    }

    let mut board_roles = BTreeMap::new();
    let mut board_display = BTreeMap::new();
    let mut board_touch = BTreeMap::new();
    let mut board_buses = BTreeMap::new();
    let mut board_uart = BTreeMap::new();
    for (board, b) in raw.board {
        let Some(p) = profile::by_name(&board) else {
            bail!(
                "`{}`: [board.{board}] names an unknown board",
                path.display()
            );
        };
        // A variant has no table of its own. Accepting one would leave two
        // tables for one circuit board, and only one of them would be used.
        if p.wiring != p.name {
            bail!(
                "`{}`: [board.{board}] is a firmware variant of {}; write its wiring in \
                 [board.{}.roles]",
                path.display(),
                p.wiring,
                p.wiring
            );
        }
        let mut map = BTreeMap::new();
        for (role, value) in b.roles {
            valid_role(&role)
                .with_context(|| format!("`{}`: invalid [board.{board}.roles]", path.display()))?;
            let pin = role_number(&value, &role, board.as_str())?;
            map.insert(role, pin);
        }
        // The bus pins first: the roles and the backends are checked
        // against the pins in effect, as the firmware does at boot.
        let buses = build_buses(&b.spi, &b.i2c, p)
            .with_context(|| format!("`{}`: invalid bus entry", path.display()))?;
        let limits = bus_limits(p, &buses)?;
        if !buses.is_none() {
            board_buses.insert(board.clone(), buses);
        }
        // Then the UART pins, against the bus pins in effect.
        let uart = build_uart(&b.uart, p)
            .with_context(|| format!("`{}`: invalid uart entry", path.display()))?;
        let limits = uart_limits(p, &limits, uart.as_ref())
            .with_context(|| format!("`{}`: invalid uart entry", path.display()))?;
        if let Some(u) = uart {
            board_uart.insert(board.clone(), u);
        }
        // The board's constraints (range, reserved pins, bus pins,
        // duplicates) are checked here. The firmware repeats the check at
        // boot, but stopping before flashing is faster.
        let role_map = build_map(&map, p, &limits)
            .with_context(|| format!("`{}`: invalid wiring table", path.display()))?;
        if let Some(raw) = &b.display {
            let d = build_display(raw, p, &limits, &role_map)
                .with_context(|| format!("`{}`: invalid display entry", path.display()))?;
            board_display.insert(board.clone(), d);
        }
        if let Some(raw) = &b.touch {
            let t = build_touch(raw, p, board_display.get(&board), &limits, &role_map)
                .with_context(|| format!("`{}`: invalid touch entry", path.display()))?;
            board_touch.insert(board.clone(), t);
        }
        board_roles.insert(board, map);
    }

    // Names are checked here, files when a command reads them: `check`
    // reports a missing file, `run` and `assets pack` stop on it.
    if raw.assets.len() > assets::MAX_ENTRIES {
        bail!(
            "`{}`: [assets] has {} entries, more than the {} the slot holds",
            path.display(),
            raw.assets.len(),
            assets::MAX_ENTRIES
        );
    }
    let mut assets_table = BTreeMap::new();
    for (name, file) in raw.assets {
        if !assets::valid_name(name.as_bytes()) {
            bail!(
                "`{}`: `{name}` is not a valid asset name (1 to {} of a-z / 0-9 / - / _ / ., \
                 starting with a letter or a digit)",
                path.display(),
                assets::MAX_NAME
            );
        }
        assets_table.insert(name, dir.join(file));
    }

    Ok(Manifest {
        dir: dir.clone(),
        pin_roles,
        default_board: raw.defaults.board,
        default_i2c_replay: raw.defaults.i2c_replay.map(|p| dir.join(p)),
        default_uart_replay: raw.defaults.uart_replay.map(|p| dir.join(p)),
        board_roles,
        board_display,
        board_touch,
        board_buses,
        board_uart,
        assets: assets_table,
        jit: raw.runtime.jit,
        firmware: match raw.firmware {
            None => None,
            Some(f) => Some(firmware_pin(&f).with_context(|| format!("`{}`", path.display()))?),
        },
    })
}

/// Checks `[firmware]`.
fn firmware_pin(f: &RawFirmware) -> Result<FirmwarePin> {
    crate::fw::store::check_version(&f.version)?;
    if f.version.contains('+') {
        bail!(
            "[firmware] version = \"{}\" names a local build; a pin names a release \
             (docs/TODO.md §8-4)",
            f.version
        );
    }
    let trace = match f.variant.as_deref() {
        Some("trace") => true,
        None | Some("notrace") => false,
        Some(other) => bail!(
            "[firmware] variant = \"{other}\" is not trace or notrace \
             (the JIT comes from [runtime] jit)"
        ),
    };
    Ok(FirmwarePin {
        version: f.version.clone(),
        trace,
    })
}

/// Role name format (`wasmicon_port::roles::valid_name`).
fn valid_role(name: &str) -> Result<()> {
    if roles::valid_name(name.as_bytes()) {
        Ok(())
    } else {
        bail!(
            "`{name}` is not a valid role name (a lowercase letter first, then up to {} of \
             a-z / 0-9 / -)",
            roles::MAX_NAME
        )
    }
}

/// A GPIO number, or `"none"` (this board has no such role).
fn role_number(value: &toml::Value, role: &str, board: &str) -> Result<Option<u32>> {
    match value {
        toml::Value::Integer(n) => u32::try_from(*n).map(Some).map_err(|_| {
            anyhow::anyhow!("[board.{board}.roles] {role} = {n} is not a GPIO number")
        }),
        toml::Value::String(s) if s == "none" => Ok(None),
        other => {
            bail!("[board.{board}.roles] {role} must be a GPIO number or \"none\" (got {other})")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes a `wasmicon.toml` and loads it.
    ///
    /// One directory per test. Tests run in parallel in one process, so a
    /// shared directory would have them overwrite each other's files. The
    /// process ID is included too (a fixed name collides with another
    /// process when several worktrees run tests side by side).
    fn parse(name: &str, text: &str) -> Result<Manifest> {
        let dir = std::env::temp_dir()
            .join(format!("wasmicon-manifest-{}", std::process::id()))
            .join(name);
        std::fs::create_dir_all(&dir).expect("cannot create the directory");
        let p = dir.join(FILE_NAME);
        std::fs::write(&p, text).expect("cannot write");
        load(&p)
    }

    #[test]
    fn reads_the_declared_roles() {
        let m = parse(
            "roles",
            r#"
version = 1
[requirements]
pin-roles = ["lcd-cs", "lcd-dc"]
"#,
        )
        .expect("loads");
        assert_eq!(m.pin_roles, ["lcd-cs", "lcd-dc"]);
        assert!(m.default_board.is_none());
    }

    #[test]
    fn a_malformed_role_name_is_rejected_offline() {
        // There is no vocabulary, but the format is checked (so a name cannot
        // collide with `=` or a newline in the body, or `role:` in traces).
        let e = parse(
            "bad-role",
            r#"
version = 1
[requirements]
pin-roles = ["LCD_CS"]
"#,
        )
        .expect_err("rejected");
        assert!(format!("{e:#}").contains("LCD_CS"), "{e:#}");
    }

    #[test]
    fn any_well_formed_role_name_is_accepted() {
        // The firmware has no vocabulary, so a name like `status-led` works.
        let m = parse(
            "free-role",
            r#"
version = 1
[requirements]
pin-roles = ["status-led"]
[board.esp32s3.roles]
status-led = 2
"#,
        )
        .expect("loads");
        let map = m.role_map(&profile::ESP32S3).expect("builds");
        assert_eq!(map.get(b"status-led"), Some(2));
    }

    #[test]
    fn the_wiring_is_checked_against_the_board_offline() {
        // The trace UART (GP0), the ESP32-S3's USB D- / D+ (GPIO19/20), an
        // I2C pin (GP4), the same number assigned twice, a board that does
        // not exist. All stop before flashing.
        for (name, text, needle) in [
            ("reserved", "[board.rp2350.roles]\nx = 0\n", "reserved"),
            ("usb-dm", "[board.esp32s3.roles]\nx = 19\n", "reserved"),
            ("usb-dp", "[board.esp32s3.roles]\nx = 20\n", "reserved"),
            (
                "lcd2-usb",
                "[board.esp32s3-lcd2.roles]\nx = 20\n",
                "reserved",
            ),
            ("bus", "[board.rp2350.roles]\nx = 4\n", "spi / i2c"),
            ("dup", "[board.rp2350.roles]\na = 15\nb = 15\n", "share"),
            ("range", "[board.rp2350.roles]\nx = 30\n", "out of range"),
            ("board", "[board.nope.roles]\nx = 2\n", "unknown board"),
        ] {
            let e = parse(name, &format!("version = 1\n{text}")).expect_err(name);
            assert!(format!("{e:#}").contains(needle), "{name}: {e:#}");
        }
    }

    #[test]
    fn the_s3_usb_pins_are_refused_before_deploy() {
        // GPIO19 / 20 carry the S3's USB console and RTT. A config slot an
        // older CLI wrote with either pin is refused whole at boot, so
        // `deploy` and `check` must stop such a table first.
        for (name, text, needle) in [
            (
                "role-19",
                "[board.esp32s3.roles]\nx = 19\n",
                "x = 19: role gpio is reserved",
            ),
            (
                "role-20",
                "[board.esp32s3.roles]\nx = 20\n",
                "x = 20: role gpio is reserved",
            ),
            (
                "spi-20",
                "[board.esp32s3.spi.0]\nsck = 20\nmosi = 2\nmiso = 3\n",
                "sck = 20: the pin is reserved",
            ),
            (
                "uart-20",
                "[board.esp32s3.uart.1]\ntx = 17\nrx = 20\n",
                "rx = 20: the pin is reserved",
            ),
            (
                "display-19",
                "[board.esp32s3.display]\ndriver = \"ili9341\"\ncs = 19\ndc = 14\nrst = 15\n",
                "[board.esp32s3.display]: role gpio is reserved",
            ),
            (
                "touch-20",
                "[board.esp32s3.display]\ndriver = \"ili9341\"\ncs = 10\ndc = 14\nrst = 15\n\
                 [board.esp32s3.touch]\ndriver = \"xpt2046\"\ncs = 20\n\
                 x-min = 200\nx-max = 3900\ny-min = 200\ny-max = 3900",
                "[board.esp32s3.touch]: role gpio is reserved",
            ),
        ] {
            let e = parse(name, &format!("version = 1\n{text}")).expect_err(name);
            assert!(format!("{e:#}").contains(needle), "{name}: {e:#}");
        }
    }

    #[test]
    fn unknown_keys_are_rejected() {
        // Ignoring them silently hides "I set it but it has no effect".
        let e = parse(
            "unknown-key",
            r#"
version = 1
[requirements]
pin_roles = ["led"]
"#,
        )
        .expect_err("keys are kebab-case only");
        assert!(format!("{e:#}").contains("cannot read"), "{e:#}");
    }

    #[test]
    fn a_firmware_pin_names_one_release_build() {
        let m = parse(
            "pin",
            "version = 1\n[firmware]\nversion = \"0.3.1\"\n[runtime]\njit = true\n",
        )
        .expect("loads");
        assert_eq!(
            m.pinned_build(&profile::RP2350).as_deref(),
            Some("0.3.1/rp2350/notrace+jit")
        );
        let m = parse(
            "pin-notrace",
            "version = 1\n[firmware]\nversion = \"0.3.1\"\nvariant = \"trace\"\n",
        )
        .expect("loads");
        assert_eq!(
            m.pinned_build(&profile::ESP32S3_PSRAM).as_deref(),
            Some("0.3.1/esp32s3-psram/trace")
        );
        assert_eq!(
            parse("no-pin", "version = 1\n").expect("loads").firmware,
            None
        );
        for (name, body, want) in [
            ("local", "version = \"0.3.1+local.5c1e0a\"", "local build"),
            ("dev", "version = \"0.3.1+dev\"", "local build"),
            (
                "jit",
                "version = \"0.3.1\"\nvariant = \"trace+jit\"",
                "[runtime] jit",
            ),
            ("path", "version = \"../x\"", "not a firmware version"),
        ] {
            let e =
                parse(name, &format!("version = 1\n[firmware]\n{body}\n")).expect_err("refused");
            assert!(format!("{e:#}").contains(want), "{name}: {e:#}");
        }
    }

    #[test]
    fn runtime_jit_is_read() {
        let m = parse("jit", "version = 1\n[runtime]\njit = true\n").expect("loads");
        assert!(m.jit);
        let m = parse("no-jit", "version = 1\n").expect("loads");
        assert!(!m.jit);
        assert!(parse("jit-typo", "version = 1\n[runtime]\njt = true\n").is_err());
    }

    #[test]
    fn a_newer_version_is_rejected() {
        let e = parse("version", "version = 2\n").expect_err("unreadable version");
        assert!(format!("{e:#}").contains("newer"), "{e:#}");
    }

    #[test]
    fn paths_are_relative_to_the_manifest() {
        let m = parse(
            "paths",
            r#"
version = 1
[defaults]
board = "rp2350"
i2c-replay = "fixtures/sht4x.txt"
"#,
        )
        .expect("loads");
        assert_eq!(m.default_board.as_deref(), Some("rp2350"));
        let p = m.default_i2c_replay.expect("present");
        assert!(p.is_absolute() || p.starts_with(&m.dir), "{p:?}");
        assert!(p.ends_with("fixtures/sht4x.txt"));
    }

    #[test]
    fn a_role_can_be_declared_absent() {
        let m = parse(
            "absent",
            r#"
version = 1
[board.rp2350.roles]
lcd-cs = 22
lcd-rst = "none"
"#,
        )
        .expect("loads");
        let b = &m.board_roles["rp2350"];
        assert_eq!(b["lcd-cs"], Some(22));
        assert_eq!(b["lcd-rst"], None);
    }

    #[test]
    fn a_role_number_must_be_a_number_or_none() {
        let e = parse(
            "number",
            r#"
version = 1
[board.rp2350.roles]
lcd-cs = "GP22"
"#,
        )
        .expect_err("rejected");
        assert!(format!("{e:#}").contains("none"), "{e:#}");
    }

    #[test]
    fn reads_the_assets_table() {
        let m = parse(
            "assets",
            r#"
version = 1
[assets]
"doom1.wad" = "wad/doom1.wad"
"font.psf" = "assets/terminus-12.psf"
"#,
        )
        .expect("loads");
        let names: Vec<&String> = m.assets.keys().collect();
        assert_eq!(names, ["doom1.wad", "font.psf"], "in slot order");
        for (name, path) in &m.assets {
            assert!(
                path.starts_with(&m.dir),
                "{name}: {path:?} is not under the manifest"
            );
        }
        assert!(m.assets["doom1.wad"].ends_with("wad/doom1.wad"));
    }

    #[test]
    fn an_invalid_asset_name_is_rejected_offline() {
        // The firmware would refuse the directory; stop before writing it.
        for (name, text, needle) in [
            ("upper", "\"Doom1.WAD\" = \"a\"", "Doom1.WAD"),
            ("slash", "\"wad/doom1.wad\" = \"a\"", "wad/doom1.wad"),
            ("leading-dot", "\".hidden\" = \"a\"", ".hidden"),
        ] {
            let e = parse(name, &format!("version = 1\n[assets]\n{text}\n")).expect_err(name);
            assert!(format!("{e:#}").contains(needle), "{name}: {e:#}");
        }
    }

    #[test]
    fn at_most_eight_assets() {
        let mut text = String::from("version = 1\n[assets]\n");
        for i in 0..9 {
            text.push_str(&format!("a{i} = \"a{i}\"\n"));
        }
        let e = parse("nine-assets", &text).expect_err("nine do not fit");
        assert!(format!("{e:#}").contains("more than the 8"), "{e:#}");
    }

    #[test]
    fn a_firmware_variant_uses_its_boards_wiring() {
        // `esp32s3-psram` runs on the same circuit board as `esp32s3`, so one
        // table serves both (docs/app-workflow.md §4.7).
        let m = parse(
            "variant-wiring",
            "version = 1\n[board.esp32s3.roles]\nled = 2\nbuzzer = \"none\"\n",
        )
        .expect("loads");
        let plain = m.role_map(&profile::ESP32S3).expect("valid");
        let psram = m.role_map(&profile::ESP32S3_PSRAM).expect("valid");
        assert_eq!(
            crate::pack::describe_roles(&plain).as_deref(),
            Some("led=2")
        );
        assert_eq!(
            crate::pack::describe_roles(&psram),
            crate::pack::describe_roles(&plain)
        );
    }

    #[test]
    fn a_table_for_a_firmware_variant_is_rejected() {
        // It would never be read; say where the wiring goes instead. A
        // display entry counts as a table of its own too.
        for (table, board) in [
            ("esp32s3-psram.roles", "esp32s3"),
            ("esp32p4-psram.roles", "esp32p4"),
            ("esp32p4-psram.display", "esp32p4"),
        ] {
            let e = parse(
                "variant-table",
                &format!("version = 1\n[board.{table}]\ndriver = \"tab5\"\n"),
            )
            .expect_err("a variant has no table of its own");
            let msg = format!("{e:#}");
            assert!(msg.contains(&format!("[board.{board}.roles]")), "{msg}");
        }
    }

    #[test]
    fn reads_a_display_entry_with_defaults() {
        let m = parse(
            "display-ok",
            r#"
version = 1
[board.esp32s3.display]
driver = "ili9341"
cs = 10
dc = 14
rst = 15
[board.esp32p4.display]
driver = "tab5"
"#,
        )
        .expect("loads");
        assert_eq!(
            m.display(&profile::ESP32S3),
            Some(DisplayConfig::Ili9341 {
                spi: 0,
                cs: 10,
                dc: 14,
                rst: 15,
                rotation: 90,
                scale: 1
            })
        );
        // The PSRAM firmware reads its board's entry.
        assert_eq!(
            m.display(&profile::ESP32S3_PSRAM),
            m.display(&profile::ESP32S3)
        );
        assert_eq!(m.display(&profile::ESP32P4), Some(DisplayConfig::TAB5));
        assert_eq!(
            m.display(&profile::ESP32P4_PSRAM),
            Some(DisplayConfig::TAB5)
        );
        assert_eq!(m.display(&profile::RP2350), None);
        let w = m.wiring(&profile::ESP32P4, false).expect("wiring");
        assert_eq!(w.version(), 2);
    }

    #[test]
    fn an_st7789_entry_needs_no_reset_and_may_name_a_backlight() {
        // The Waveshare ESP32-S3-Touch-LCD-2's panel.
        let m = parse(
            "st7789",
            "version = 1\n[board.esp32s3-lcd2.display]\n\
             driver = \"st7789\"\ncs = 45\ndc = 42\nbl = 1\n",
        )
        .expect("loads");
        assert_eq!(
            m.display(&profile::ESP32S3_LCD2),
            Some(DisplayConfig::St7789 {
                spi: 0,
                cs: 45,
                dc: 42,
                rst: None,
                bl: Some(1),
                rotation: 90,
                scale: 1
            })
        );
    }

    #[test]
    fn rejects_a_bad_display_entry() {
        for (tag, body, want) in [
            (
                "no-cs",
                "driver = \"ili9341\"\ndc = 14\nrst = 15",
                "needs `cs`",
            ),
            ("driver", "driver = \"st7735\"", "unknown driver"),
            ("st7789-no-dc", "driver = \"st7789\"\ncs = 10", "needs `dc`"),
            (
                "ili9341-bl",
                "driver = \"ili9341\"\ncs = 10\ndc = 14\nrst = 15\nbl = 16",
                "takes no `bl`",
            ),
            (
                "unknown-key",
                "driver = \"ili9341\"\ncs = 10\ndc = 14\nrst = 15\nmosi = 11",
                "unknown key",
            ),
            (
                "bus-pin",
                "driver = \"ili9341\"\ncs = 11\ndc = 14\nrst = 15",
                "spi / i2c",
            ),
            (
                "rotation",
                "driver = \"ili9341\"\ncs = 10\ndc = 14\nrst = 15\nrotation = 45",
                "malformed",
            ),
        ] {
            let text = format!("version = 1\n[board.esp32s3.display]\n{body}\n");
            let e = parse(&format!("display-{tag}"), &text).expect_err(tag);
            let msg = format!("{e:#}");
            assert!(msg.contains(want), "{tag}: {msg}");
        }
        let e = parse(
            "display-tab5-keys",
            "version = 1\n[board.esp32p4.display]\ndriver = \"tab5\"\ncs = 1\n",
        )
        .expect_err("tab5 with a pin");
        assert!(format!("{e:#}").contains("takes no keys but `scale`"));
        // A scale that does not divide the panel, or out of range.
        for (board, body) in [
            ("esp32p4", "driver = \"tab5\"\nscale = 3"),
            ("esp32p4", "driver = \"tab5\"\nscale = 0"),
            (
                "esp32s3",
                "driver = \"ili9341\"\ncs = 10\ndc = 14\nrst = 15\nscale = 8",
            ),
        ] {
            let text = format!("version = 1\n[board.{board}.display]\n{body}\n");
            let e = parse("display-scale", &text).expect_err(body);
            assert!(format!("{e:#}").contains("must be 1 to 4"), "{body}: {e:#}");
        }
        let m = parse(
            "display-scale-ok",
            "version = 1\n[board.esp32p4.display]\ndriver = \"tab5\"\nscale = 2\n",
        )
        .expect("tab5 at 2x");
        assert_eq!(
            m.display(&profile::ESP32P4),
            Some(DisplayConfig::Tab5 { scale: 2 })
        );
        // The Tab5 panel exists only on the ESP32-P4.
        let e = parse(
            "display-tab5-s3",
            "version = 1\n[board.esp32s3.display]\ndriver = \"tab5\"\n",
        )
        .expect_err("tab5 on esp32s3");
        assert!(format!("{e:#}").contains("esp32s3 firmware has no `tab5` driver"));
        // Nor any driver where the firmware has no display.
        let e = parse(
            "display-rp2040",
            "version = 1\n[board.rp2040.display]\ndriver = \"ili9341\"\ncs = 10\ndc = 14\nrst = 15\n",
        )
        .expect_err("ili9341 on rp2040");
        assert!(format!("{e:#}").contains("rp2040 firmware has no `ili9341` driver"));
        // A role on a display pin.
        let e = parse(
            "display-role",
            "version = 1\n[board.esp32s3.roles]\nled = 14\n\
             [board.esp32s3.display]\ndriver = \"ili9341\"\ncs = 10\ndc = 14\nrst = 15\n",
        )
        .expect_err("shared pin");
        assert!(format!("{e:#}").contains("two roles share one gpio"));
    }

    #[test]
    fn reads_a_touch_entry_and_makes_version_3() {
        let m = parse(
            "touch-ok",
            "version = 1\n[board.esp32p4.display]\ndriver = \"tab5\"\n\
             [board.esp32p4.touch]\ndriver = \"tab5\"\n",
        )
        .expect("loads");
        assert_eq!(m.touch(&profile::ESP32P4), Some(TouchConfig::Tab5));
        // The PSRAM firmware reads its board's entry.
        assert_eq!(m.touch(&profile::ESP32P4_PSRAM), Some(TouchConfig::Tab5));
        assert_eq!(m.touch(&profile::ESP32S3), None);
        let w = m.wiring(&profile::ESP32P4, false).expect("wiring");
        assert_eq!(w.version(), 3);
    }

    #[test]
    fn rejects_a_bad_touch_entry() {
        for (tag, text, want) in [
            (
                "no-display",
                "[board.esp32p4.touch]\ndriver = \"tab5\"",
                "needs [board.esp32p4.display]",
            ),
            (
                "other-display",
                "[board.esp32p4.display]\ndriver = \"ili9341\"\ncs = 20\ndc = 21\nrst = 23\n\
                 [board.esp32p4.touch]\ndriver = \"tab5\"",
                "needs the display driver \"tab5\", not \"ili9341\"",
            ),
            (
                "driver",
                "[board.esp32p4.display]\ndriver = \"tab5\"\n\
                 [board.esp32p4.touch]\ndriver = \"gt911\"",
                "unknown driver `gt911`",
            ),
            (
                "unknown-key",
                "[board.esp32p4.display]\ndriver = \"tab5\"\n\
                 [board.esp32p4.touch]\ndriver = \"tab5\"\nz = 1",
                "unknown field",
            ),
            (
                "tab5-keys",
                "[board.esp32p4.display]\ndriver = \"tab5\"\n\
                 [board.esp32p4.touch]\ndriver = \"tab5\"\ncs = 1",
                "takes no other keys",
            ),
            (
                "xpt2046-no-calibration",
                "[board.esp32s3.display]\ndriver = \"ili9341\"\ncs = 10\ndc = 14\nrst = 15\n\
                 [board.esp32s3.touch]\ndriver = \"xpt2046\"\ncs = 16\nirq = 17",
                "needs `x-min`",
            ),
            (
                "xpt2046-pin",
                "[board.esp32s3.display]\ndriver = \"ili9341\"\ncs = 10\ndc = 14\nrst = 15\n\
                 [board.esp32s3.touch]\ndriver = \"xpt2046\"\ncs = 14\n\
                 x-min = 200\nx-max = 3900\ny-min = 200\ny-max = 3900",
                "two roles share one gpio",
            ),
            (
                "xpt2046-usb-pin",
                "[board.esp32s3.display]\ndriver = \"ili9341\"\ncs = 10\ndc = 14\nrst = 15\n\
                 [board.esp32s3.touch]\ndriver = \"xpt2046\"\ncs = 16\nirq = 20\n\
                 x-min = 200\nx-max = 3900\ny-min = 200\ny-max = 3900",
                "[board.esp32s3.touch]: role gpio is reserved",
            ),
            (
                "xpt2046-same-ends",
                "[board.esp32s3.display]\ndriver = \"ili9341\"\ncs = 10\ndc = 14\nrst = 15\n\
                 [board.esp32s3.touch]\ndriver = \"xpt2046\"\ncs = 16\n\
                 x-min = 200\nx-max = 200\ny-min = 200\ny-max = 3900",
                "x-min and x-max must differ and be at most 4095",
            ),
            (
                "xpt2046-past-12-bit",
                "[board.esp32s3.display]\ndriver = \"ili9341\"\ncs = 10\ndc = 14\nrst = 15\n\
                 [board.esp32s3.touch]\ndriver = \"xpt2046\"\ncs = 16\n\
                 x-min = 200\nx-max = 3900\ny-min = 200\ny-max = 5000",
                "y-min and y-max must differ and be at most 4095",
            ),
            (
                "xpt2046-rp2350",
                "[board.rp2350.display]\ndriver = \"ili9341\"\ncs = 17\ndc = 20\nrst = 21\n\
                 [board.rp2350.touch]\ndriver = \"xpt2046\"\ncs = 22\n\
                 x-min = 200\nx-max = 3900\ny-min = 200\ny-max = 3900",
                "rp2350 firmware has no `xpt2046` driver",
            ),
            (
                "no-driver-in-firmware",
                "[board.esp32s3.display]\ndriver = \"ili9341\"\ncs = 10\ndc = 14\nrst = 15\n\
                 [board.esp32s3.touch]\ndriver = \"tab5\"",
                "esp32s3 firmware has no `tab5` driver (it has: xpt2046)",
            ),
            (
                "variant",
                "[board.esp32p4-psram.touch]\ndriver = \"tab5\"",
                "[board.esp32p4.roles]",
            ),
            (
                "role-on-int",
                "[board.esp32p4.roles]\nled = 23\n[board.esp32p4.display]\ndriver = \"tab5\"\n\
                 [board.esp32p4.touch]\ndriver = \"tab5\"",
                "two roles share one gpio",
            ),
        ] {
            let e =
                parse(&format!("touch-{tag}"), &format!("version = 1\n{text}\n")).expect_err(tag);
            let msg = format!("{e:#}");
            assert!(msg.contains(want), "{tag}: {msg}");
        }
    }

    #[test]
    fn moved_bus_pins_go_into_the_wiring() {
        let m = parse(
            "bus-ok",
            "version = 1\n\
             [board.esp32s3.spi.0]\nsck = 1\nmosi = 2\nmiso = 3\n\
             [board.esp32s3.i2c.0]\nsda = 4\nscl = 5\n\
             [board.esp32s3.roles]\nlcd-cs = 12\n\
             [board.rp2350.i2c.0]\nsda = 8\nscl = 9\n",
        )
        .unwrap_or_else(|e| panic!("{e:#}"));
        let w = m
            .wiring(&profile::ESP32S3, false)
            .unwrap_or_else(|e| panic!("{e:#}"));
        assert_eq!(
            w.buses.spi0,
            Some(SpiPins {
                sck: 1,
                mosi: 2,
                miso: 3
            })
        );
        assert_eq!(w.buses.i2c0, Some(I2cPins { sda: 4, scl: 5 }));
        // GPIO12 is free once SPI moved off it.
        assert_eq!(w.roles.get(b"lcd-cs"), Some(12));
        assert_eq!(w.version(), 6);
        // A firmware variant reads its board's entry.
        assert_eq!(m.buses(&profile::ESP32S3_PSRAM), m.buses(&profile::ESP32S3));
        // A board without the tables keeps its defaults: no bus line, no
        // version 6.
        let rp = m
            .wiring(&profile::RP2350, false)
            .unwrap_or_else(|e| panic!("{e:#}"));
        assert_eq!(rp.buses.spi0, None);
        assert!(
            m.wiring(&profile::ESP32C5, false)
                .is_ok_and(|w| w.version() == 1)
        );
        assert_eq!(
            crate::pack::describe_buses(&w).as_deref(),
            Some("spi0=sck=1 mosi=2 miso=3 i2c0=sda=4 scl=5")
        );
        assert_eq!(
            crate::pack::describe_buses(&rp).as_deref(),
            Some("i2c0=sda=8 scl=9")
        );
    }

    #[test]
    fn rejects_a_bad_bus_entry() {
        for (tag, text, want) in [
            (
                "range",
                "[board.esp32s3.spi.0]\nsck = 49\nmosi = 2\nmiso = 3\n",
                "[board.esp32s3.spi.0] sck = 49: out of range (the board has GPIO `0` to `48`)",
            ),
            (
                "reserved",
                "[board.esp32s3.spi.0]\nsck = 36\nmosi = 2\nmiso = 3\n",
                "sck = 36: the pin is reserved",
            ),
            // GPIO19/20, the USB-Serial-JTAG pads, on every signal.
            (
                "usb-sck",
                "[board.esp32s3.spi.0]\nsck = 19\nmosi = 2\nmiso = 3\n",
                "[board.esp32s3.spi.0] sck = 19: the pin is reserved",
            ),
            (
                "usb-mosi",
                "[board.esp32s3.spi.0]\nsck = 1\nmosi = 20\nmiso = 3\n",
                "[board.esp32s3.spi.0] mosi = 20: the pin is reserved",
            ),
            (
                "usb-miso",
                "[board.esp32s3-lcd2.spi.0]\nsck = 1\nmosi = 2\nmiso = 19\n",
                "[board.esp32s3-lcd2.spi.0] miso = 19: the pin is reserved",
            ),
            (
                "usb-sda",
                "[board.esp32s3.i2c.0]\nsda = 20\nscl = 5\n",
                "[board.esp32s3.i2c.0] sda = 20: the pin is reserved",
            ),
            (
                "usb-scl",
                "[board.esp32s3.i2c.0]\nsda = 4\nscl = 19\n",
                "[board.esp32s3.i2c.0] scl = 19: the pin is reserved",
            ),
            (
                "usb-display",
                "[board.esp32s3.display]\ndriver = \"ili9341\"\ncs = 10\ndc = 19\nrst = 15\n",
                "[board.esp32s3.display]: role gpio is reserved",
            ),
            (
                "funcsel",
                "[board.rp2350.spi.0]\nsck = 10\nmosi = 19\nmiso = 16\n",
                "the `rp2350` cannot route `sck` there (it can: `2`, `6`, `18`, `22`)",
            ),
            (
                "twice",
                "[board.esp32s3.spi.0]\nsck = 1\nmosi = 1\nmiso = 3\n",
                "mosi = 1: `sck` of the same bus uses it too",
            ),
            (
                "led",
                "[board.esp32c5.spi.0]\nsck = 27\nmosi = 2\nmiso = 3\n",
                "spi bus `1` uses it",
            ),
            (
                // The kept default is the pin that fails; the message names
                // the table's pin.
                "other-bus",
                "[board.rp2350.spi.0]\nsck = 18\nmosi = 19\nmiso = 4\n",
                "[board.rp2350.spi.0] miso = 4: the default `sda` of i2c bus `0` uses it too \
                 (move that bus as well)",
            ),
            (
                "both-moved",
                "[board.esp32s3.spi.0]\nsck = 1\nmosi = 2\nmiso = 3\n\
                 [board.esp32s3.i2c.0]\nsda = 1\nscl = 5\n",
                "[board.esp32s3.i2c.0] sda = 1: `sck` of spi bus `0` uses it too",
            ),
            (
                // Refused for the index, not for a key the LED bus lacks.
                "index",
                "[board.esp32s3.spi.1]\nmosi = 48\n",
                "only spi bus `0` can be moved",
            ),
            (
                "i2c-index",
                "[board.esp32s3.i2c.1]\nsda = 1\nscl = 2\n",
                "only i2c bus `0` can be moved",
            ),
            (
                "no-miso",
                "[board.esp32s3.spi.0]\nsck = 1\nmosi = 2\n",
                "needs `sck`, `mosi` and `miso` and nothing else",
            ),
            (
                "extra-key",
                "[board.esp32s3.i2c.0]\nsda = 1\nscl = 2\nspeed = 3\n",
                "needs `sda` and `scl` and nothing else",
            ),
            (
                "fixed",
                "[board.rp2040.i2c.0]\nsda = 8\nscl = 9\n",
                "the `rp2040` firmware cannot move its bus pins",
            ),
            (
                "variant",
                "[board.esp32s3-psram.spi.0]\nsck = 1\nmosi = 2\nmiso = 3\n",
                "firmware variant",
            ),
            (
                "role-on-bus",
                "[board.esp32s3.spi.0]\nsck = 1\nmosi = 2\nmiso = 3\n\
                 [board.esp32s3.roles]\nlcd-cs = 1\n",
                "spi / i2c",
            ),
            (
                "display-on-bus",
                "[board.esp32s3.i2c.0]\nsda = 10\nscl = 5\n\
                 [board.esp32s3.display]\ndriver = \"ili9341\"\ncs = 10\ndc = 14\nrst = 15\n",
                "spi / i2c",
            ),
        ] {
            let e = parse(&format!("bus-{tag}"), &format!("version = 1\n{text}")).expect_err(tag);
            let msg = format!("{e:#}");
            assert!(msg.contains(want), "{tag}: {msg}");
            // Both buses moved: there is no other bus left to move.
            if tag == "both-moved" {
                assert!(!msg.contains("move that bus"), "{msg}");
            }
        }
    }

    #[test]
    fn uart_pins_go_into_the_wiring_as_version_7() {
        let m = parse(
            "uart-ok",
            "version = 1\n\
             [defaults]\nuart-replay = \"fixtures/uart.txt\"\n\
             [board.esp32s3.uart.1]\ntx = 17\nrx = 18\n\
             [board.esp32s3.roles]\nled = 2\n\
             [board.rp2350.uart.1]\ntx = 8\nrx = 9\n",
        )
        .unwrap_or_else(|e| panic!("{e:#}"));
        assert!(
            m.default_uart_replay
                .as_deref()
                .is_some_and(|p| p.ends_with("fixtures/uart.txt"))
        );
        let w = m
            .wiring(&profile::ESP32S3, true)
            .unwrap_or_else(|e| panic!("{e:#}"));
        assert_eq!(w.uart1, Some(UartPins { tx: 17, rx: 18 }));
        assert_eq!(w.version(), 7);
        assert_eq!(
            w.uart1.map(crate::pack::describe_uart).as_deref(),
            Some("uart1=tx=17 rx=18")
        );
        // An app that does not import `uart` gets the table without the
        // UART line, at the version its other entries need, so a firmware
        // that reads only up to version 6 still takes its roles.
        let blink = m
            .wiring(&profile::ESP32S3, false)
            .unwrap_or_else(|e| panic!("{e:#}"));
        assert_eq!(blink.uart1, None);
        assert_eq!(blink.version(), 1);
        let mut body = [0u8; wasmicon_port::roles::MAX_BODY];
        let n = wasmicon_port::roles::encode_body(&blink, &mut body);
        assert_eq!(&body[..n], b"led=2\n");
        // A firmware variant reads its board's entry.
        assert_eq!(m.uart(&profile::ESP32S3_PSRAM), m.uart(&profile::ESP32S3));
        // A board without the table gives the guest no UART, and the table
        // stays at the version it was.
        let c5 = m
            .wiring(&profile::ESP32C5, true)
            .unwrap_or_else(|e| panic!("{e:#}"));
        assert_eq!(c5.uart1, None);
        assert_eq!(c5.version(), 1);
    }

    #[test]
    fn rejects_a_bad_uart_entry() {
        for (tag, text, want) in [
            (
                "index-0",
                "[board.esp32s3.uart.0]\ntx = 17\nrx = 18\n",
                "only uart `1` is the guest's",
            ),
            (
                "no-rx",
                "[board.esp32s3.uart.1]\ntx = 17\n",
                "needs `tx` and `rx` and nothing else",
            ),
            (
                "extra-key",
                "[board.esp32s3.uart.1]\ntx = 17\nrx = 18\nbaud = 9600\n",
                "needs `tx` and `rx` and nothing else",
            ),
            (
                "host",
                "[board.host.uart.1]\ntx = 1\nrx = 2\n",
                "the `host` firmware gives the guest no uart pins",
            ),
            (
                "rp2040",
                "[board.rp2040.uart.1]\ntx = 8\nrx = 9\n",
                "the `rp2040` firmware gives the guest no uart pins",
            ),
            (
                "range",
                "[board.esp32s3.uart.1]\ntx = 49\nrx = 18\n",
                "[board.esp32s3.uart.1] tx = 49: out of range (the board has GPIO `0` to `48`)",
            ),
            (
                "usb-pads",
                "[board.esp32s3.uart.1]\ntx = 19\nrx = 18\n",
                "tx = 19: the pin is reserved",
            ),
            (
                // GP4 is I2C0's SDA by default: a pin a bus holds is not
                // suggested, since it would fail next.
                "funcsel",
                "[board.rp2350.uart.1]\ntx = 6\nrx = 9\n",
                "the `rp2350` cannot route uart `1` `tx` there (it can: `8`, `20`)",
            ),
            (
                // With I2C0 moved off GP4, GP4 is suggested again.
                "funcsel-moved-bus",
                "[board.rp2350.i2c.0]\nsda = 12\nscl = 13\n\
                 [board.rp2350.uart.1]\ntx = 6\nrx = 9\n",
                "the `rp2350` cannot route uart `1` `tx` there (it can: `4`, `8`, `20`)",
            ),
            (
                "default-bus",
                "[board.esp32s3.uart.1]\ntx = 8\nrx = 18\n",
                "tx = 8: a spi / i2c bus uses it",
            ),
            (
                "moved-bus",
                "[board.esp32s3.i2c.0]\nsda = 17\nscl = 21\n\
                 [board.esp32s3.uart.1]\ntx = 17\nrx = 18\n",
                "tx = 17: a spi / i2c bus uses it",
            ),
            (
                "led-bus",
                "[board.esp32c5.uart.1]\ntx = 27\nrx = 0\n",
                "tx = 27: a spi / i2c bus uses it",
            ),
            (
                "twice",
                "[board.esp32s3.uart.1]\ntx = 17\nrx = 17\n",
                "rx = 17: `tx` uses it too",
            ),
            (
                "role-on-uart",
                "[board.esp32s3.uart.1]\ntx = 17\nrx = 18\n\
                 [board.esp32s3.roles]\nled = 18\n",
                "role gpio is used by the uart",
            ),
            (
                "display-on-uart",
                "[board.esp32c5.uart.1]\ntx = 1\nrx = 0\n\
                 [board.esp32c5.display]\ndriver = \"ili9341\"\ncs = 10\ndc = 0\nrst = 1\n",
                "role gpio is used by the uart",
            ),
        ] {
            let e = parse(&format!("uart-{tag}"), &format!("version = 1\n{text}")).expect_err(tag);
            let msg = format!("{e:#}");
            assert!(msg.contains(want), "{tag}: {msg}");
        }
    }
}
