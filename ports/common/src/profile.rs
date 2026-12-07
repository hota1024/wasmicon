//! Board profiles: runtime limits, implemented interfaces, GPIO constraints
//! and slot locations in one place (docs/app-workflow.md §4.3).
//!
//! The values were moved here unchanged from the ports' `main.rs` /
//! `board.rs`. `config` is the validation limit, so changing it changes which
//! apps pass; `tests/profiles.rs` locks in the original numbers.
//!
//! Why they are collected here:
//!
//! - So the CLI can read them. `wasmicon check --board rp2040` cannot warn
//!   "passes on the host but fails on the board" without the board's limits
//!   and implementation status. `ports/host` runs with `Config::DEFAULT`
//!   (`max_memory_pages` = 65536), looser than every board.
//! - So the wiring table (role map) can be checked before it is written.
//!   Boards have no default role table (`roles` module,
//!   docs/app-workflow.md §3.9). The CLI checks `[board.<name>.roles]` in
//!   `wasmicon.toml` against `gpio_count` / `reserved` / `buses` here before
//!   writing the config slot, and the firmware repeats the same check
//!   (`roles::Limits`) at boot.
//!
//! Each port keeps its own `NUM_GPIO` / reserved pins and checks at compile
//! time that they match the values here (`board.rs`).

use wasmicon_core::Config;

use crate::roles::{Buses, I2cPins, PinMux, SpiPins};

/// The HAL and device interfaces this port implements (docs/abi-spec.md §7).
///
/// Unimplemented HAL interfaces return `unsupported`. Without this, the static
/// check for `ports/rp2040` would pass, since SPI / I2C return `unsupported`
/// only at run time. An unimplemented device interface does not link at all
/// (docs/device-layer.md §6).
#[derive(Clone, Copy)]
pub struct Interfaces {
    pub gpio: bool,
    pub i2c: bool,
    pub spi: bool,
    pub time: bool,
    pub console: bool,
    pub board: bool,
    pub assets: bool,
    /// `wasmicon:device/display`.
    pub display: bool,
    /// The display drivers a config slot entry may name on this firmware, as
    /// `roles::DisplayConfig::driver` spells them (docs/device-layer.md §5.3).
    /// Empty exactly when `display` is false; the host's built-in mock is not
    /// listed, since it needs no entry.
    pub display_drivers: &'static [&'static str],
    /// `wasmicon:device/touch` (docs/device-layer.md §11).
    pub touch: bool,
    /// The touch drivers a config slot entry may name on this firmware, as
    /// `roles::TouchConfig::driver` spells them. Empty when `touch` is false;
    /// the host's mock is not listed, since it needs no entry.
    pub touch_drivers: &'static [&'static str],
    /// `wasmicon:hal/uart`: the guest's UART at index 1, its pins from the
    /// config slot (docs/abi-spec.md §8). Every firmware links the imports;
    /// without this `open` is `unsupported`.
    pub uart: bool,
}

impl Interfaces {
    /// Every HAL interface but the UART, and no device interface. The UART
    /// is on where a port implements its receive path (docs/TODO.md §4).
    pub const ALL: Interfaces = Interfaces {
        gpio: true,
        i2c: true,
        spi: true,
        time: true,
        console: true,
        board: true,
        assets: true,
        display: false,
        display_drivers: &[],
        touch: false,
        touch_drivers: &[],
        uart: false,
    };

    /// Every HAL interface and the display: the ILI9341 / ST7789 backend in
    /// `ports/common` runs on any port with SPI (docs/device-layer.md §5.3).
    pub const WITH_DISPLAY: Interfaces = Interfaces {
        display: true,
        display_drivers: &["ili9341", "st7789"],
        ..Interfaces::ALL
    };

    /// Whether this firmware serves `wasmicon:device/display`: the profile
    /// has it and the build carries one of its drivers (`backends`). The
    /// profile lists every driver a release carries, which is what the CLI
    /// judges by; a build without them refuses the imports at instantiate
    /// (docs/device-layer.md §6).
    #[must_use]
    pub const fn display_built(&self) -> bool {
        self.display && crate::backends::any_in(self.display_drivers, crate::backends::DISPLAY)
    }

    /// Whether this firmware serves `wasmicon:device/touch`, as
    /// `display_built` does for the display.
    #[must_use]
    pub const fn touch_built(&self) -> bool {
        self.touch && crate::backends::any_in(self.touch_drivers, crate::backends::TOUCH)
    }
}

/// Profile of one board. `Copy` so the CLI can judge an app against a
/// build's manifest, which overrides the limits (docs/firmware-manager.md §7).
#[derive(Clone, Copy)]
pub struct Profile {
    /// Name used with `--board` and printed in the firmware identity line.
    pub name: &'static str,
    /// Board whose wiring table (`[board.<wiring>.roles]` in `wasmicon.toml`)
    /// this profile reads. Equal to `name`, except for a firmware variant of
    /// the same circuit board: `esp32s3-psram` runs on the board `esp32s3`
    /// describes (and `esp32p4-psram` on `esp32p4`'s), so the pins are the
    /// same and a second table would only let the two copies drift apart. `tests/profiles.rs` checks that a
    /// variant agrees with its board on every pin constraint and every slot.
    pub wiring: &'static str,
    /// Runtime limits.
    pub config: Config,
    /// Implemented interfaces.
    pub interfaces: Interfaces,
    /// Mock role name -> GPIO number table. Only the host has one.
    ///
    /// Empty on boards: `deploy` writes the wiring table to the config slot
    /// (`role_slot`) and the firmware reads it at boot
    /// (docs/app-workflow.md §3.9). The host mock has no flash, so its table
    /// lives here for `wasmicon run` and the tests.
    pub roles: &'static [(&'static str, u32)],
    /// Number of GPIOs, for range-checking the wiring table.
    pub gpio_count: u32,
    /// GPIOs the guest may not open (trace UART, flash, radio chip and so on).
    pub reserved: &'static [u32],
    /// Default pins of `spi.bus` index 0 and `i2c.bus` index 0
    /// (docs/abi-spec.md §8). A config slot may move them (`pin_mux`).
    /// Putting a bus pin in the wiring table breaks the bus silently
    /// (docs/app-workflow.md §3.9; they are not in the run-time `reserved`).
    pub buses: Buses,
    /// Bus pins that do not move: the MOSI of `spi.bus` index 1 (the RGB LED
    /// on the boards that have one).
    pub fixed_bus_pins: &'static [u32],
    /// Which pins the buses may be moved to.
    pub pin_mux: PinMux,
    /// Size of the arena handed to the runtime. The port's `static ARENA` uses it.
    ///
    /// Linear memory takes the rest of the arena (`Arena::alloc_rest`), so
    /// satisfying `max_memory_pages` is not enough: if `min_pages * 64 KiB`
    /// does not fit in what is left after decode / validate / Exec /
    /// instantiate, the board fails in `instantiate`. `Config` cannot express
    /// this headroom, so the profile carries it.
    pub arena: usize,
    /// Working memory used only during validation. The port's `static SCRATCH` uses it.
    pub scratch: usize,
    /// Location of the app slot (docs/app-workflow.md §3.3, §3.4). `None` means
    /// the board has no flash (the host mock).
    pub slot: Option<Slot>,
    /// Location of the config slot (wiring table): 4 KiB right after the app slot.
    ///
    /// `deploy` writes this one with every app (`pack::regions` in the CLI).
    /// `None` means no flash (the host).
    pub role_slot: Option<Slot>,
    /// Location of the assets slot (read-only data the developer ships next
    /// to the app; `assets` module, docs/app-workflow.md §3.10): right after
    /// the config slot, to the end of flash.
    ///
    /// Only `wasmicon assets write` writes it, never `deploy`, so the data
    /// survives an app update. Bodies are read by range and never copied to
    /// RAM as a whole, whatever `read` says. `None` means no flash (the host
    /// mock reads files instead).
    pub assets: Option<Slot>,
}

/// Location and size of the app slot, plus how to read and flash it.
///
/// The read and flash methods live here too. Branching on the board name
/// string would let a new port fall into the default branch without a compile
/// error (adding esp32h2 would try to flash with `picotool`, for example).
/// The one place that declares a board must state them.
#[derive(Clone, Copy)]
pub struct Slot {
    /// Offset from the start of flash.
    pub offset: u32,
    /// Reserved size (a multiple of the erase unit), header included.
    pub len: u32,
    /// How the slot is read. Decides whether it consumes arena.
    pub read: SlotRead,
    /// External tool used to write the slot.
    pub flasher: Flasher,
}

/// How the slot is read.
///
/// `wasmicon check` looks at this: on a `Copy` board the app's size comes out
/// of the arena, so the same `.wasm` has less `instantiate` headroom.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SlotRead {
    /// Memory-mapped (XIP) flash. Not copied to RAM, so the arena is not
    /// reduced. RP2040 / RP2350.
    Xip,
    /// Copied to RAM before decoding. The app's size comes out of the arena.
    /// ESP32-S3 (through `esp-storage`; arbitrary XIP offsets are not relied on).
    Copy,
}

/// External tool used to write the slot (one hop; docs/app-workflow.md §3.5).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Flasher {
    /// `picotool load -t bin -o <absolute address>`. Needs BOOTSEL held down.
    Picotool,
    /// `espflash write-bin <offset>`. Resets through DTR/RTS, so no button is
    /// needed, but writing and tracing share one port.
    Espflash {
        /// Chip name for `espflash monitor -c`. Not the board name: a
        /// firmware variant (`esp32s3-psram`, `esp32p4-psram`) runs on the
        /// same chip.
        chip: &'static str,
    },
}

/// Limits shared by the microcontrollers. Only `max_memory_pages` differs.
///
/// With the host defaults (`Config::DEFAULT`) the scratch area would be too small.
const MCU: Config = Config {
    max_value_stack: 512,
    max_control_depth: 64,
    max_locals: 256,
    max_memory_pages: 4,
    max_table_elems: 256,
    max_call_depth: 32,
    operand_stack_slots: 1024,
};

/// Role assignment of the host mock. The numbers need not match the boards
/// (traces are normalized to `role:`, so they still match).
const HOST_ROLES: &[(&str, u32)] = &[("led", 2), ("lcd-cs", 10), ("lcd-dc", 11), ("lcd-rst", 12)];

/// Reserved pins of the Pico / Pico 2 family (RP2040 / RP2350A).
/// GP0/GP1 are the trace UART0; GP23/24/25/29 are the CYW43439 or power circuitry.
const PICO_RESERVED: &[u32] = &[0, 1, 23, 24, 25, 29];

/// Default bus pins of the Pico / Pico 2 family. I2C0 = GP4/GP5, SPI0 =
/// GP18 (SCK) / 19 (MOSI) / 16 (MISO).
const PICO_BUSES: Buses = Buses {
    spi0: Some(SpiPins {
        sck: 18,
        mosi: 19,
        miso: 16,
    }),
    i2c0: Some(I2cPins { sda: 4, scl: 5 }),
};

/// Reserved pins of the ESP32-S3. 19/20 are the USB-Serial-JTAG pads (USB
/// D- / D+, which carry the USB console and RTT), 22..=25 do not exist,
/// 26..=32 are SPI flash / PSRAM, 33..=37 are the octal PSRAM's extra lines,
/// 43/44 are the trace UART0.
const ESP32S3_RESERVED: &[u32] = &[
    19, 20, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 43, 44,
];

/// Default bus pins of the ESP32-S3. I2C0 = GPIO8/9, SPI2 = GPIO12 (SCK) /
/// 11 (MOSI) / 13 (MISO).
const ESP32S3_BUSES: Buses = Buses {
    spi0: Some(SpiPins {
        sck: 12,
        mosi: 11,
        miso: 13,
    }),
    i2c0: Some(I2cPins { sda: 8, scl: 9 }),
};

/// `spi.bus` index 1 of the Freenove ESP32-S3-WROOM board: GPIO48, its RGB
/// LED (SPI2 drives only MOSI there).
const ESP32S3_FIXED_BUS_PINS: &[u32] = &[48];

/// Reserved pins of the Waveshare ESP32-S3-Touch-LCD-2: the ESP32-S3's, plus
/// GPIO0 (the BOOT strap, and the panel's reset where R16 is fitted) and
/// GPIO41 (the TF card's chip select, which the firmware holds high so the
/// card stays off the panel's bus).
const ESP32S3_LCD2_RESERVED: &[u32] = &[
    0, 19, 20, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 41, 43, 44,
];

/// Default bus pins of the Waveshare ESP32-S3-Touch-LCD-2. I2C0 = GPIO8/9
/// as on the Freenove board, SPI2 = GPIO39 (SCK) / 38 (MOSI) / 40 (MISO),
/// the panel's and the TF card's bus. There is no `spi.bus` index 1: GPIO48
/// is the touch controller's SDA here.
const ESP32S3_LCD2_BUSES: Buses = Buses {
    spi0: Some(SpiPins {
        sck: 39,
        mosi: 38,
        miso: 40,
    }),
    i2c0: Some(I2cPins { sda: 8, scl: 9 }),
};

/// Reserved pins of the ESP32-C5. 11/12 are the trace UART0 (wired to the
/// CH343), 13/14 are native USB (wired to the Type-C port), 15..=22 are SPI
/// flash / PSRAM.
const ESP32C5_RESERVED: &[u32] = &[11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22];

/// Default bus pins of the ESP32-C5. I2C0 = GPIO8/9, SPI2 = GPIO24 (SCK) /
/// 23 (MOSI) / 5 (MISO).
const ESP32C5_BUSES: Buses = Buses {
    spi0: Some(SpiPins {
        sck: 24,
        mosi: 23,
        miso: 5,
    }),
    i2c0: Some(I2cPins { sda: 8, scl: 9 }),
};

/// `spi.bus` index 1 of the ESP32-C5 board: GPIO27, its RGB LED (only SPI2
/// MOSI is driven).
const ESP32C5_FIXED_BUS_PINS: &[u32] = &[27];

/// Reserved pins of the ESP32-P4. 24/25 are the USB-Serial-JTAG pads, 37/38
/// the trace UART0. Flash and the in-package PSRAM have pins of their own
/// (outside GPIO 0..=54), so they take no number here. Only the chip's own
/// uses are listed; what a board wires to the other pins is the wiring's
/// business (docs/abi-spec.md §8).
const ESP32P4_RESERVED: &[u32] = &[24, 25, 37, 38];

/// Default bus pins of the ESP32-P4. I2C0 = GPIO54 (SDA) / 53 (SCL), SPI2 =
/// GPIO5 (SCK) / 18 (MOSI) / 19 (MISO). There is no `spi.bus` index 1.
const ESP32P4_BUSES: Buses = Buses {
    spi0: Some(SpiPins {
        sck: 5,
        mosi: 18,
        miso: 19,
    }),
    i2c0: Some(I2cPins { sda: 54, scl: 53 }),
};

/// The config slot placed right after the app slot.
const fn role_slot_after(app: Slot) -> Slot {
    Slot {
        offset: app.offset + app.len,
        len: crate::roles::SLOT_LEN,
        read: app.read,
        flasher: app.flasher,
    }
}

/// The assets slot placed right after the config slot, to the end of flash
/// (docs/app-workflow.md §3.10). Underflow here is a compile error, so a
/// board whose flash ends before the config slot cannot be declared.
const fn assets_after(role: Slot, flash: u32) -> Slot {
    let offset = role.offset + role.len;
    Slot {
        offset,
        len: flash - offset,
        read: role.read,
        flasher: role.flasher,
    }
}

/// Flash sizes of the evaluation boards. The assets slot runs to the end.
const RP2040_FLASH: u32 = 2 << 20;
const RP2350_FLASH: u32 = 4 << 20;
const ESP32S3_FLASH: u32 = 8 << 20;
const ESP32C5_FLASH: u32 = 16 << 20;
const ESP32P4_FLASH: u32 = 16 << 20;

/// App slot of the Pico family (same location on RP2040 and RP2350).
const PICO_SLOT: Slot = Slot {
    offset: 1 << 20,
    len: 64 * 1024,
    read: SlotRead::Xip,
    flasher: Flasher::Picotool,
};

/// Raspberry Pi Pico WH.
pub const RP2040: Profile = Profile {
    name: "rp2040",
    wiring: "rp2040",
    // 264 KB of SRAM. Linear memory is limited to 2 pages (128 KiB).
    config: Config {
        max_memory_pages: 2,
        ..MCU
    },
    // I2C / SPI are not implemented and return `unsupported` (docs/TODO.md §1.2).
    interfaces: Interfaces {
        i2c: false,
        spi: false,
        ..Interfaces::ALL
    },
    roles: &[],
    gpio_count: 30,
    reserved: PICO_RESERVED,
    // Kept off the wiring table as on the RP2350, but not movable: the port
    // implements neither bus.
    buses: PICO_BUSES,
    fixed_bus_pins: &[],
    pin_mux: PinMux::Fixed,
    // 160 KB of the 264 KB SRAM: 2 pages (128 KiB) plus the runtime's structures.
    arena: 160 * 1024,
    scratch: 8 * 1024,
    // 2 MB of flash (Pico / Pico W(H)). Same location and read method (XIP)
    // as the RP2350.
    slot: Some(PICO_SLOT),
    role_slot: Some(role_slot_after(PICO_SLOT)),
    assets: Some(assets_after(role_slot_after(PICO_SLOT), RP2040_FLASH)),
};

/// Raspberry Pi Pico 2 / Pico 2 W.
pub const RP2350: Profile = Profile {
    name: "rp2350",
    wiring: "rp2350",
    config: MCU,
    // The guest's UART: UART1 with a DMA receive ring (ports/rp2350).
    interfaces: Interfaces {
        uart: true,
        ..Interfaces::WITH_DISPLAY
    },
    roles: &[],
    gpio_count: 30,
    reserved: PICO_RESERVED,
    buses: PICO_BUSES,
    fixed_bus_pins: &[],
    pin_mux: PinMux::Rp2,
    // 320 KB of the 520 KB SRAM. 4 pages (256 KiB) fit.
    arena: 320 * 1024,
    scratch: 8 * 1024,
    // 4 MB of flash (Pico 2 W; docs/TODO.md §1.1). The firmware takes a few
    // hundred KB from the start, so everything from 1 MiB on is free. Boot
    // checks that the slot does not overlap the firmware's end (an overlap
    // would corrupt the firmware itself).
    slot: Some(PICO_SLOT),
    role_slot: Some(role_slot_after(PICO_SLOT)),
    assets: Some(assets_after(role_slot_after(PICO_SLOT), RP2350_FLASH)),
};

/// Freenove ESP32-S3-WROOM board.
pub const ESP32S3: Profile = Profile {
    name: "esp32s3",
    wiring: "esp32s3",
    config: MCU,
    // The ILI9341, and the XPT2046 that shares its bus (`ports/common`; only
    // this board has run it).
    // The guest's UART: UART1 through UHCI DMA (`ports/esp-common/uart1.rs`).
    interfaces: Interfaces {
        touch: true,
        touch_drivers: &["xpt2046"],
        uart: true,
        ..Interfaces::WITH_DISPLAY
    },
    roles: &[],
    gpio_count: 49,
    reserved: ESP32S3_RESERVED,
    buses: ESP32S3_BUSES,
    fixed_bus_pins: ESP32S3_FIXED_BUS_PINS,
    pin_mux: PinMux::Matrix,
    // 300 KB of the 512 KB DRAM. More would eat into the native stack
    // (docs/TODO.md §1.4).
    arena: 300 * 1024,
    scratch: 8 * 1024,
    // 8 MB of flash (measured with `espflash board-info`; docs/TODO.md §5-2).
    // Starts at 1 MiB like the Pico family.
    //
    // No `partitions.csv` is needed: the default table lets `factory` extend
    // to the end of flash, but `espflash flash` erases only the app's sectors
    // (docs/verification-report.md §10).
    slot: Some(ESP32S3_SLOT),
    role_slot: Some(role_slot_after(ESP32S3_SLOT)),
    assets: Some(assets_after(role_slot_after(ESP32S3_SLOT), ESP32S3_FLASH)),
};

/// App slot of the ESP32-S3, shared by `esp32s3` and `esp32s3-psram`.
///
/// 1 MiB, not the 64 KiB of the other boards: the PSRAM firmware runs
/// compiled C of several hundred KB (a 415 KB `.wasm` was the first). The
/// plain firmware copies an app into its 300 KiB arena, so it cannot use
/// the extra room, but one layout for both firmwares means a wrong `--board`
/// never writes the image over the config or assets slot (`deploy` does not
/// ask the device which firmware it runs yet; docs/TODO.md §5). The cost is
/// the assets slot, which shrinks by the same 960 KiB on both.
const ESP32S3_SLOT: Slot = Slot {
    offset: 1 << 20,
    len: 1 << 20,
    read: SlotRead::Copy,
    flasher: Flasher::Espflash { chip: "esp32s3" },
};

/// The same Freenove board with its 8 MiB of octal PSRAM in use
/// (`ports/esp32s3` built with the `psram` feature).
///
/// A separate profile, not detected at run time: `check --board` needs a
/// static page limit, and a module without PSRAM has nothing to map. The
/// whole arena lives in PSRAM; the interpreter's state there costs under
/// 0.1% (docs/verification-report.md §23).
pub const ESP32S3_PSRAM: Profile = Profile {
    name: "esp32s3-psram",
    wiring: "esp32s3",
    // 112 pages (7 MiB) leave 1 MiB of the arena for the copied app, the
    // decoded module and `Exec`. Provisional until the owner settles the
    // limit (docs/TODO.md §5-10).
    //
    // The control and call limits are the MCU's 64 / 32 raised for compiled C
    // of the size this profile exists for: a large `switch` lowers to
    // `br_table` inside one nested block per case, and recursion is common.
    // With the arena in PSRAM they cost little: the call frames and the
    // operand stack take about 34 KiB of the arena, the control stack only
    // scratch.
    config: Config {
        max_memory_pages: 112,
        max_control_depth: 256,
        max_call_depth: 128,
        operand_stack_slots: 4096,
        ..MCU
    },
    // All of the mapped PSRAM (docs/verification-report.md §21).
    arena: 8 << 20,
    // The validator's control stack grows with `max_control_depth`. The
    // scratch area stays in SRAM, which this firmware has to spare: its
    // arena is not there.
    scratch: 16 * 1024,
    // The rest is the board's: pins and the slots. An app slot of another
    // size would need `deploy` to check the firmware on the device first
    // (docs/TODO.md §5).
    ..ESP32S3
};

/// Waveshare ESP32-S3-Touch-LCD-2 (ESP32-S3R8, an ST7789 panel on SPI2;
/// `ports/esp32s3` built with the `lcd2` feature).
///
/// A board of its own, not a variant of `esp32s3`: the SPI2 pins differ, so
/// it reads its own wiring table. The firmware is the `psram` build (the
/// chip has the same 8 MiB of octal PSRAM in the package), so the limits are
/// `esp32s3-psram`'s. The slots are the Freenove board's too: the board has
/// 16 MB of flash by its schematic, not measured, so the assets slot ends at
/// 8 MiB as there.
pub const ESP32S3_LCD2: Profile = Profile {
    name: "esp32s3-lcd2",
    wiring: "esp32s3-lcd2",
    // The touch controller (CST816D) has no backend yet. The guest's UART
    // is the ESP32-S3's.
    interfaces: Interfaces {
        uart: true,
        ..Interfaces::WITH_DISPLAY
    },
    reserved: ESP32S3_LCD2_RESERVED,
    buses: ESP32S3_LCD2_BUSES,
    fixed_bus_pins: &[],
    ..ESP32S3_PSRAM
};

/// ESP32-C5 (Waveshare ESP32-C5-WIFI6-KIT with the ESP32-C5-WROOM-1 module).
pub const ESP32C5: Profile = Profile {
    name: "esp32c5",
    wiring: "esp32c5",
    config: MCU,
    // The guest's UART: UART1 through UHCI DMA (`ports/esp-common/uart1.rs`).
    interfaces: Interfaces {
        uart: true,
        ..Interfaces::WITH_DISPLAY
    },
    roles: &[],
    gpio_count: 29,
    reserved: ESP32C5_RESERVED,
    buses: ESP32C5_BUSES,
    fixed_bus_pins: ESP32C5_FIXED_BUS_PINS,
    pin_mux: PinMux::Matrix,
    // The esp-hal linker script leaves only 314 KiB (0x4E5A0) of usable RAM
    // (the 384 KB HP SRAM minus cache and bootloader). The S3's 300 KiB would
    // leave no room for the native stack, so this is 4 pages (256 KiB) plus
    // the 32 KiB minimum headroom. The scratch area goes in the 64 KiB the
    // port reclaims from the bootloader (`ram(reclaimed)`), which leaves about
    // 20 KiB of stack (the S3 gets by with about 17 KB; docs/TODO.md §1.4).
    arena: 288 * 1024,
    scratch: 8 * 1024,
    // 16 MB of flash (N16R4). Starts at 1 MiB like the other ports.
    slot: Some(ESP32C5_SLOT),
    role_slot: Some(role_slot_after(ESP32C5_SLOT)),
    assets: Some(assets_after(role_slot_after(ESP32C5_SLOT), ESP32C5_FLASH)),
};

/// App slot of the ESP32-C5. Copied to RAM like on the S3.
const ESP32C5_SLOT: Slot = Slot {
    offset: 1 << 20,
    len: 64 * 1024,
    read: SlotRead::Copy,
    flasher: Flasher::Espflash { chip: "esp32c5" },
};

/// ESP32-P4. Not tied to one board; the pins are free on the M5Stack Tab5,
/// the board it is checked on (docs/abi-spec.md §8).
pub const ESP32P4: Profile = Profile {
    name: "esp32p4",
    wiring: "esp32p4",
    config: MCU,
    // The ILI9341 on SPI, and the Tab5's own panel and its touch controller
    // (`ports/esp32p4/src/tab5.rs`).
    interfaces: Interfaces {
        display_drivers: &["ili9341", "st7789", "tab5"],
        touch: true,
        // Not `xpt2046` yet: it has run only on the ESP32-S3.
        touch_drivers: &["tab5"],
        // The guest's UART: UART1 through UHCI DMA, with the stall watchdog
        // (`ports/esp-common/uart1.rs`).
        uart: true,
        ..Interfaces::WITH_DISPLAY
    },
    roles: &[],
    gpio_count: 55,
    reserved: ESP32P4_RESERVED,
    buses: ESP32P4_BUSES,
    fixed_bus_pins: &[],
    pin_mux: PinMux::Matrix,
    // Same as the ESP32-S3. The RAM that is really there on a v1.0 chip is
    // 0x4FF40000..0x4FFA0000 (384 KiB; `pre-v3.x` in the port), and the
    // native stack takes what the statics leave.
    arena: 300 * 1024,
    scratch: 8 * 1024,
    // 16 MB of flash (the Tab5, and most P4 modules). Starts at 1 MiB like
    // the other ports; 1 MiB long like the ESP32-S3's (`ESP32P4_SLOT`).
    slot: Some(ESP32P4_SLOT),
    role_slot: Some(role_slot_after(ESP32P4_SLOT)),
    assets: Some(assets_after(role_slot_after(ESP32P4_SLOT), ESP32P4_FLASH)),
};

/// App slot of the ESP32-P4, shared by `esp32p4` and `esp32p4-psram`. Copied
/// to RAM like on the S3 and C5.
///
/// 1 MiB for the same reason as `ESP32S3_SLOT`: the PSRAM firmware runs
/// compiled C of several hundred KB, and one layout for both firmwares means
/// a wrong `--board` never writes the image over the config or assets slot.
/// The plain firmware cannot use the extra room (its arena is 300 KiB).
const ESP32P4_SLOT: Slot = Slot {
    offset: 1 << 20,
    len: 1 << 20,
    read: SlotRead::Copy,
    flasher: Flasher::Espflash { chip: "esp32p4" },
};

/// The ESP32-P4 with its in-package PSRAM in use (`ports/esp32p4` built
/// with the `psram` feature). The M5Stack Tab5 has 32 MB of it
/// (docs/verification-report.md §28, §37).
///
/// A separate profile for the reasons of `ESP32S3_PSRAM`. The whole arena
/// lives in PSRAM. On the Tab5 the panel's frame buffer (1,843,200 B) sits
/// in PSRAM right after the arena, so the panel needs a chip with 32 MB; one
/// with 16 MB runs apps but fails the panel's `open`, and one with less
/// halts at boot.
pub const ESP32P4_PSRAM: Profile = Profile {
    name: "esp32p4-psram",
    wiring: "esp32p4",
    // 240 pages (15 MiB) leave 1 MiB of the arena for the copied app, the
    // decoded module and `Exec`, as on `esp32s3-psram`. The control and call
    // limits are that profile's, raised for compiled C.
    config: Config {
        max_memory_pages: 240,
        max_control_depth: 256,
        max_call_depth: 128,
        operand_stack_slots: 4096,
        ..MCU
    },
    arena: 16 << 20,
    // The validator's control stack grows with `max_control_depth`. The
    // scratch area stays in SRAM, which the 300 KiB arena no longer takes.
    scratch: 16 * 1024,
    // Pins, slots and the display drivers are the chip's.
    ..ESP32P4
};

/// The PC mock. Looser than every board, so passing here does not mean passing on a board.
pub const HOST: Profile = Profile {
    name: "host",
    wiring: "host",
    config: Config::DEFAULT,
    // The mock display (docs/device-layer.md §5.3), and the ILI9341 backend
    // over the mock SPI (`wasmicon_host::Options::display`). The mock touch
    // panel replays a script (docs/device-layer.md §11.4).
    // The mock UART is a loopback or replays a board's reads (`ports/host`).
    interfaces: Interfaces {
        touch: true,
        uart: true,
        ..Interfaces::WITH_DISPLAY
    },
    roles: HOST_ROLES,
    gpio_count: 48,
    reserved: &[],
    // The mock's buses have no pins, so a table cannot move them.
    buses: Buses::NONE,
    fixed_bus_pins: &[],
    pin_mux: PinMux::Fixed,
    // A PC, so take plenty.
    arena: 16 << 20,
    scratch: 4 << 20,
    // The mock has no flash.
    slot: None,
    role_slot: None,
    assets: None,
};

/// Lookup table by name. Used by the CLI and `info` (docs/app-workflow.md §3.8).
pub const PROFILES: &[&Profile] = &[
    &RP2040,
    &RP2350,
    &ESP32S3,
    &ESP32S3_PSRAM,
    &ESP32S3_LCD2,
    &ESP32C5,
    &ESP32P4,
    &ESP32P4_PSRAM,
    &HOST,
];

// Every profile's default bus pins pass its own board's check, at compile
// time: a port opens them on an empty config slot and steals them unchecked
// otherwise (`roles::BusPins`).
const _: () = {
    let mut i = 0;
    while i < PROFILES.len() {
        let p = PROFILES[i];
        assert!(
            crate::roles::Limits::of(p).check_buses(&p.buses).is_ok(),
            "a profile's default bus pins fail its own check"
        );
        i += 1;
    }
};

/// Resolves `--board <name>`.
#[must_use]
pub fn by_name(name: &str) -> Option<&'static Profile> {
    let mut i = 0;
    while i < PROFILES.len() {
        if PROFILES[i].name == name {
            return Some(PROFILES[i]);
        }
        i += 1;
    }
    None
}

/// Checks that every role's GPIO number can be opened on the board.
///
/// Moving `ROLES` out of `board.rs` separated the numbers from `NUM_GPIO` /
/// `RESERVED`. An out-of-range or reserved assignment would still succeed in
/// `pin-by-role`, and only the guest's `pin.open` on the board would return
/// `invalid-argument`. Each port calls this at compile time to close that gap.
///
/// The reserved pins are a slice because a `const fn` cannot call a function
/// pointer (`ports/esp32s3` decides by range, so it writes the same check in
/// a const block in its `board.rs`).
///
/// # Panics
/// When a number is `gpio_count` or more, or appears in `reserved`.
pub const fn assert_roles_openable(roles: &[(&str, u32)], gpio_count: u32, reserved: &[u32]) {
    let mut i = 0;
    while i < roles.len() {
        let n = roles[i].1;
        assert!(
            n < gpio_count,
            "role gpio number exceeds the board's gpio count"
        );
        let mut j = 0;
        while j < reserved.len() {
            assert!(
                n != reserved[j],
                "role gpio number is a reserved pin (the guest cannot open it)"
            );
            j += 1;
        }
        i += 1;
    }
}

/// Whether two pin lists are identical (for `const` contexts).
///
/// A port keeps its own reserved pins, while the wiring table check (CLI and
/// firmware) uses the profile's `reserved`. A mismatch would make `pin.open`
/// fail on the board for a table the CLI accepted, so each port's `board.rs`
/// cross-checks them with this at compile time.
#[must_use]
pub const fn same_pins(a: &[u32], b: &[u32]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}
