//! Wasmicon port for the RP2350 (Raspberry Pi Pico 2 / Pico 2 W).
//!
//! The guest `.wasm` is read from the app slot in flash and handed to the
//! runtime as a slice of XIP memory; it is not copied to RAM
//! (docs/design-notes.md §4). The firmware embeds no app
//! (docs/app-workflow.md §3.3). If the slot is empty, print the reason and
//! park (`wasmicon_port::idle`; pins are not driven).
//! Every line goes to UART0 (GP0=TX, GP1=RX) at 921600 8N1 (`serial::UART_BAUD`): the trace, the
//! guest `log` and the firmware's own lines. The `log` and firmware lines also
//! go to the USB console, so the board's own USB cable shows them without an
//! adapter; the trace does not (`usb`, docs/decisions.md A-11).
//!
//! Only the Cortex-M33 side is used (the RISC-V Hazard3 cores are out of
//! scope). The build uses the hard-float ABI, so f32 runs on the FPU. The
//! `cortex-m-rt` reset handler enables the FPU, and FPSCR keeps its defaults
//! (round to nearest, flush-to-zero off), so the results are IEEE-conformant.
//! f64 stays soft-float; the DCP is not used (see Cargo.toml).
//!
//! SPI0 and I2C0 are implemented by driving the registers directly. The
//! guest's UART (`wasmicon:hal/uart` index 1) is UART1 on the pins of the
//! config slot's `@uart1=` line, only FUNCSEL UART1 pins (TX GP4/8/20, RX
//! GP5/9/21); received bytes go to a DMA ring (`uart`,
//! docs/guest-uart-proposal.md §5.3).
//!
//! Hardware results: docs/verification-report.md §6, §11.

#![no_std]
#![no_main]
#![warn(clippy::undocumented_unsafe_blocks)]

mod board;
mod uart;
mod usb;

// On panic the firmware only halts. It cannot print the reason: the serial
// port belongs to the board and the panic handler cannot reach it. Runtime
// failures are caught by `main` and printed to the UART, so a panic here is
// always a bug in the port itself.
use panic_halt as _;
use rp235x_hal as hal;
use rp235x_hal::Clock;
use rp235x_hal::fugit::RateExtU32;
use wasmicon_core::{Arena, Config, Exec, decode, instantiate, invoke, validate};
use wasmicon_port::assets::{self, Directory};
use wasmicon_port::fmt::Buf;
use wasmicon_port::identity::{self, Identity};
use wasmicon_port::roles::{self, BusPins, Limits, Wiring};
use wasmicon_port::{Hal, idle, slot, tier};

use board::Pico2Board;
use wasmicon_port::serial::{LineKind, LineStart, Serial, UART_BAUD, write_parts};

/// Block that tells the boot ROM "this is an executable image".
/// Must lie in the first 4 KB of flash (`.start_block`).
/// The RP2350 needs no counterpart of the RP2040's second-stage bootloader.
#[unsafe(link_section = ".start_block")]
#[used]
pub static IMAGE_DEF: hal::block::ImageDef = hal::block::ImageDef::secure_exe();

/// Crystal oscillator of the Pico 2.
const XTAL_HZ: u32 = 12_000_000;

/// Start of XIP: flash is memory-mapped from here.
const XIP_BASE: usize = 0x1000_0000;

/// Config slot (wiring table, docs/app-workflow.md §3.9), right after the app slot.
const ROLE_SLOT: wasmicon_port::profile::Slot = match wasmicon_port::profile::RP2350.role_slot {
    Some(s) => s,
    None => panic!("the RP2350 profile has no config slot"),
};

/// Assets slot (docs/app-workflow.md §3.10), right after the config slot, to
/// the end of flash.
const ASSETS_SLOT: wasmicon_port::profile::Slot = match wasmicon_port::profile::RP2350.assets {
    Some(s) => s,
    None => panic!("the RP2350 profile has no assets slot"),
};

/// Limits on the GPIOs the wiring table may assign.
const LIMITS: Limits<'static> = Limits::of(&wasmicon_port::profile::RP2350);

/// The build name and ID as picotool binary info (`picotool info` reads
/// them from a file or from a board in BOOTSEL), where `wasmicon fw current`
/// reads them without running the firmware (docs/firmware-manager.md §6).
#[unsafe(link_section = ".bi_entries")]
#[used]
pub static PICOTOOL_ENTRIES: [hal::binary_info::EntryAddr; 2] = [
    hal::binary_info::env!(
        hal::binary_info::consts::TAG_RASPBERRY_PI,
        hal::binary_info::consts::ID_RP_PROGRAM_NAME,
        "WASMICON_ID"
    ),
    hal::binary_info::env!(
        hal::binary_info::consts::TAG_RASPBERRY_PI,
        hal::binary_info::consts::ID_RP_PROGRAM_VERSION_STRING,
        "WASMICON_BUILD"
    ),
];

// The build ID names the profile this firmware runs (docs/firmware-manager.md §4).
const _: () = assert!(identity::is_id_of(
    env!("WASMICON_ID"),
    wasmicon_port::profile::RP2350.name
));

/// App slot (`profile::RP2350` in `ports/common`).
const SLOT: wasmicon_port::profile::Slot = match wasmicon_port::profile::RP2350.slot {
    Some(s) => s,
    None => panic!("the RP2350 profile has no app slot"),
};

// SAFETY: the symbol is defined by the linker (`.end_block` in `memory.x`)
// and marks the end of the firmware image. Only its address is used, to
// check at boot that the slots do not overlap the firmware.
unsafe extern "C" {
    static __flash_binary_end: u8;
}

/// Runtime arena; whatever is left becomes linear memory (`Arena::alloc_rest`).
/// The RP2350 has 520 KB of SRAM (512 KB + 2 x 4 KB), so the size fits four
/// pages of linear memory (256 KB).
static mut ARENA: [u8; wasmicon_port::profile::RP2350.arena] =
    [0; wasmicon_port::profile::RP2350.arena];

/// Scratch space used only during validation. Sized for the `MCU_CONFIG` limits.
static mut SCRATCH: [u8; wasmicon_port::profile::RP2350.scratch] =
    [0; wasmicon_port::profile::RP2350.scratch];

/// Limits for the microcontroller. The source of truth is
/// `profile::RP2350.config` in `ports/common`; the CLI reads the same table
/// (docs/app-workflow.md §4.3). With the host defaults the scratch space would
/// be too small.
const MCU_CONFIG: Config = wasmicon_port::profile::RP2350.config;

/// Type of UART0, aliased because it is long.
type Uart0 = hal::uart::UartPeripheral<
    hal::uart::Enabled,
    hal::pac::UART0,
    (
        hal::gpio::Pin<hal::gpio::bank0::Gpio0, hal::gpio::FunctionUart, hal::gpio::PullDown>,
        hal::gpio::Pin<hal::gpio::bank0::Gpio1, hal::gpio::FunctionUart, hal::gpio::PullDown>,
    ),
>;

/// Output to UART0 and the USB console.
struct Out(Uart0, LineStart);

impl Serial for Out {
    /// UART0 carries every kind of line and waits until it is sent. The USB
    /// console takes what it carries (all but the trace) and never waits
    /// (`usb::write_line`).
    fn write_line(&mut self, kind: LineKind, parts: &[&[u8]]) {
        let lead = self.1.firmware();
        self.0.write_full_blocking(lead);
        write_parts(parts, |b| self.0.write_full_blocking(b));
        usb::write_line(kind, parts);
    }

    /// The USB console always; UART0 too unless it carries the trace, which
    /// guest bytes could forge (docs/console-proposal.md §3.3).
    fn write_console(&mut self, data: &[u8]) {
        if !cfg!(feature = "trace") {
            self.0.write_full_blocking(data);
            self.1.guest(data);
        }
        usb::write_console(data);
    }
}

#[hal::entry]
fn main() -> ! {
    let mut pac = hal::pac::Peripherals::take().unwrap();
    let mut watchdog = hal::Watchdog::new(pac.WATCHDOG);
    let clocks = hal::clocks::init_clocks_and_plls(
        XTAL_HZ,
        pac.XOSC,
        pac.CLOCKS,
        pac.PLL_SYS,
        pac.PLL_USB,
        &mut pac.RESETS,
        &mut watchdog,
    )
    .ok()
    .unwrap();

    let sio = hal::Sio::new(pac.SIO);
    let pins = hal::gpio::Pins::new(
        pac.IO_BANK0,
        pac.PADS_BANK0,
        sio.gpio_bank0,
        &mut pac.RESETS,
    );

    let uart_pins = (
        pins.gpio0.into_function::<hal::gpio::FunctionUart>(),
        pins.gpio1.into_function::<hal::gpio::FunctionUart>(),
    );
    let uart = hal::uart::UartPeripheral::new(pac.UART0, uart_pins, &mut pac.RESETS)
        .enable(
            hal::uart::UartConfig::new(
                UART_BAUD.Hz(),
                hal::uart::DataBits::Eight,
                None,
                hal::uart::StopBits::One,
            ),
            clocks.peripheral_clock.freq(),
        )
        .ok()
        .unwrap();

    // TIMER0 comes out of boot held in reset, so release it here; rp235x-hal
    // only does that inside Timer::new_timer0. Reading TIMELR while it is
    // still in reset bus-faults or reads 0 forever, and sleep never finishes.
    let _timer = hal::Timer::new_timer0(pac.TIMER0, &mut pac.RESETS, &clocks);

    // Before the banner, so the console queues the boot lines until a host
    // opens the port.
    usb::init(pac.USB, pac.USB_DPRAM, clocks.usb_clock, &mut pac.RESETS);

    let mut serial = Out(uart, LineStart::new());
    serial.write_line(LineKind::Firmware, &[b"wasmicon rp2350"]);
    // Identify this firmware in one line (docs/app-workflow.md §3.8): version,
    // git, ABI and configuration, so a captured trace records which build
    // produced it.
    {
        let mut line = [0u8; identity::LINE_LEN];
        let mut out = Buf::new(&mut line);
        identity::describe(
            &Identity {
                profile: &wasmicon_port::profile::RP2350,
                fw: env!("WASMICON_BUILD"),
                git: env!("WASMICON_GIT"),
                trace: cfg!(feature = "trace"),
                jit: cfg!(feature = "jit"),
            },
            &mut out,
        );
        serial.write_line(LineKind::Firmware, &[out.as_bytes()]);
    }

    // SAFETY: from here on Pico2Board has exclusive use of SIO / IO_BANK0 /
    // PADS_BANK0 / TIMER0 / SPI0 / I2C0 / UART1, of the SPI0 / I2C0 / UART1 /
    // DMA bits of RESETS, and of DMA channel `uart::DMA_CH`. Nothing else
    // here uses the DMA or enables its interrupts (USB has its own DPRAM).
    // The Pins taken above are only the UART's GP0/GP1, which are reserved and
    // overlap neither a role-assignable GPIO nor a bus pin: the defaults
    // (GP16/18/19 and GP4/GP5) or any pin the config slot may move a bus to
    // (`roles::Limits::with_buses` refuses reserved pins).
    //
    // Two clocks are passed: SPI (PL022) runs from clk_peri, I2C (DW_apb_i2c)
    // from clk_sys. Both are 150 MHz by default, so mixing them up would go
    // unnoticed until clk_peri is changed and the I2C SCL comes out wrong;
    // hence the two arguments.
    let board = unsafe {
        Pico2Board::new(
            serial,
            clocks.peripheral_clock.freq().to_Hz(),
            clocks.system_clock.freq().to_Hz(),
        )
    };
    let mut hal = Hal::new(board, cfg!(feature = "trace"));
    // Roles come only from the table in the config slot. The firmware has no
    // default table: an empty or corrupt slot hands out no roles at all
    // (docs/app-workflow.md §3.9).
    let (wiring, buses) = pick_roles(hal.board_mut().serial());
    // SAFETY: nothing is open yet, and the pins are the defaults or ones
    // `roles::Limits::check_buses` accepted, never reserved, so nothing but
    // the board holds them (the contract of Pico2Board::new above).
    unsafe { hal.board_mut().set_bus_pins(buses) };
    // The display entry selects the display backend (docs/device-layer.md §5.2).
    // The UART pins passed the same check as the roles (`roles::Limits::settle`);
    // without them the guest's `uart.port.open(1, ...)` is `unsupported`.
    let mut hal = hal
        .with_roles(wiring.roles)
        .with_display(wiring.display)
        .with_uart(wiring.uart1);
    // Assets come only from the assets slot (docs/app-workflow.md §3.10). The
    // slot is memory-mapped, so the board keeps the slice and the guest's
    // reads copy out of it in place.
    let (region, dir) = pick_assets(hal.board_mut().serial());
    hal.board_mut().set_assets(region);
    let mut hal = hal.with_assets(dir);

    // SAFETY: single core, and no interrupt touches ARENA, so this is the only
    // place that creates a reference to it, and it runs once.
    let arena_buf = unsafe { &mut *core::ptr::addr_of_mut!(ARENA) };
    // SAFETY: single core, and no interrupt touches SCRATCH, so this is the
    // only place that creates a reference to it, and it runs once.
    let scratch_buf = unsafe { &mut *core::ptr::addr_of_mut!(SCRATCH) };

    // The firmware embeds no app (docs/app-workflow.md §3.3). If the slot is
    // empty or corrupt, pick_guest has already printed the reason.
    let Some((guest, jit)) = pick_guest(hal.board_mut().serial()) else {
        idle::park(hal.board_mut());
    };
    let outcome = run(&mut hal, guest, jit, arena_buf, scratch_buf);

    // Print the reason first. release_all below may wait without bound (the
    // `BSY` wait in `spi_close`, say; docs/TODO.md §2.1), so cleaning up first
    // would leave a hung peripheral with no reason printed, which breaks "log
    // and halt" (docs/decisions.md A-04). docs/abi-spec.md §6.6 lists drop
    // before log, but swapping the order only adds the reason to what can be
    // observed (recorded in docs/TODO.md §2).
    if let Err(e) = outcome {
        let s = hal.board_mut().serial();
        s.write_line(
            LineKind::Firmware,
            &[
                b"wasmicon: ",
                e.reason().as_bytes(),
                b" [",
                e.kind().name().as_bytes(),
                b"]",
            ],
        );
    }

    // docs/abi-spec.md §5.2, §6.6: once `run` returns (trap included), drop
    // every handle still open. Guest destructors never run, so this is the
    // only cleanup. No trace line is written (see `Hal::release_all`).
    hal.release_all();
    loop {
        cortex_m::asm::wfi();
    }
}

/// Reads the wiring table from the config slot and prints the table, or the
/// reason it cannot be read, to the serial port.
fn pick_roles(serial: &mut impl Serial) -> (Wiring, BusPins) {
    // `__flash_binary_end` is a linker symbol; only its address is used, never
    // its contents.
    let fw_end = (&raw const __flash_binary_end) as usize;
    // SAFETY: XIP is mapped read-only for the rest of the program, and the
    // app slot (64 KiB from 1 MiB) lies inside the flash. Overlap with the
    // firmware is rejected by xip_region using fw_end.
    let app_crc = unsafe { slot::header_crc_xip(XIP_BASE, SLOT, fw_end) };
    // SAFETY: XIP is mapped read-only, and the config slot (4 KiB right after
    // the app slot) lies inside the flash. Overlap with the firmware is
    // rejected by xip_region using fw_end.
    let result = unsafe { roles::read_xip(XIP_BASE, ROLE_SLOT, fw_end, &LIMITS, app_crc) };
    let mut line = [0u8; roles::DESCRIBE_LEN];
    let mut out = Buf::new(&mut line);
    // The bus pins come from the same check as the roles: a table whose
    // buses the board refuses is refused whole, and the line says so.
    let (result, wiring, buses) = LIMITS.settle(result);
    roles::describe(&result, &mut out);
    serial.write_line(LineKind::Firmware, &[out.as_bytes()]);
    (wiring, buses)
}

/// Reads the assets directory from the assets slot and prints it, or the
/// reason it cannot be read, to the serial port (docs/app-workflow.md §3.10).
///
/// Returns the slot as an XIP slice (the bodies are read from it in place)
/// and the directory. With an empty or corrupt slot there are no assets: the
/// guest's `open` answers `not-found`.
fn pick_assets(serial: &mut impl Serial) -> (Option<&'static [u8]>, Directory) {
    // `__flash_binary_end` is a linker symbol; only its address is used, never
    // its contents.
    let fw_end = (&raw const __flash_binary_end) as usize;
    // SAFETY: XIP is mapped read-only, and the assets slot (from the end of
    // the config slot to the end of the 4 MB flash) lies inside the flash.
    // Overlap with the firmware is rejected by xip_region using fw_end.
    let result = unsafe { assets::read_xip(XIP_BASE, ASSETS_SLOT, fw_end) };
    let mut line = [0u8; 384];
    let mut out = Buf::new(&mut line);
    let directory = match &result {
        Ok((_, dir)) => Ok(*dir),
        Err(e) => Err(*e),
    };
    assets::describe(&directory, &mut out);
    serial.write_line(LineKind::Firmware, &[out.as_bytes()]);
    match result {
        Ok((region, dir)) => (Some(region), dir),
        Err(_) => (None, Directory::EMPTY),
    }
}

/// Picks the app to run from the slot.
///
/// Returns `None` when there is nothing to run; the firmware embeds no app
/// (docs/app-workflow.md §3.3). The reason the slot cannot be read goes to
/// the serial port (docs/app-workflow.md §3.1); an empty slot is not a
/// failure, so that is printed as well.
///
/// The slot is memory-mapped in flash, so the slice is handed to `decode`
/// as is, without a copy to RAM (docs/design-notes.md §4).
/// The flag is whether the app asks for the JIT tier (`slot::FLAG_JIT`).
fn pick_guest(serial: &mut impl Serial) -> Option<(&'static [u8], bool)> {
    // `__flash_binary_end` is a linker symbol; only its address is used, never
    // its contents.
    let fw_end = (&raw const __flash_binary_end) as usize;

    let mut line = [0u8; 96];
    let mut out = Buf::new(&mut line);
    // SAFETY: XIP is mapped read-only, and offset + len (1 MiB + 64 KiB) lies
    // inside the 4 MB flash. Overlap with the firmware is rejected by read_xip
    // using fw_end.
    match unsafe { slot::read_xip(XIP_BASE, SLOT, fw_end) } {
        Ok((header, wasm)) => {
            out.str("wasmicon: slot ");
            out.u32(wasm.len() as u32);
            out.str(" B crc32=");
            out.hex(wasmicon_port::crc32(wasm), 8);
            if header.jit() {
                out.str(" jit");
            }
            serial.write_line(LineKind::Firmware, &[out.as_bytes()]);
            Some((wasm, header.jit()))
        }
        Err(e) => {
            out.str("wasmicon: ");
            out.str(e.reason());
            out.str(", idle");
            serial.write_line(LineKind::Firmware, &[out.as_bytes()]);
            None
        }
    }
}

/// From decoding to the `run` call.
fn run(
    hal: &mut Hal<Pico2Board<Out>>,
    guest: &[u8],
    jit: bool,
    arena_buf: &'static mut [u8],
    scratch_buf: &'static mut [u8],
) -> Result<(), wasmicon_core::Error> {
    let mut arena = Arena::new(arena_buf);
    let mut scratch = Arena::new(scratch_buf);

    let m = decode::decode(guest, &mut arena)?;
    let v = validate::validate(&m, &MCU_CONFIG, &mut arena, &mut scratch)?;
    // Exec is allocated before linear memory, which takes the rest of the arena.
    let mut exec = Exec::new(&MCU_CONFIG, &mut arena)?;
    let compiled = tier::compile(
        jit,
        &m,
        &v,
        &mut arena,
        &mut scratch,
        hal.board_mut().serial(),
    )?;
    let mut inst = instantiate(m, v, &MCU_CONFIG, &mut arena, hal)?;
    inst.jit = compiled;

    if let Some(start) = inst.module.start {
        invoke(&mut inst, &mut exec, hal, start, &[], &mut [])?;
    }
    let entry = inst
        .export_func("run")
        .ok_or(wasmicon_core::Error::Unlinkable("missing export `run`"))?;
    invoke(&mut inst, &mut exec, hal, entry, &[], &mut [])
}
