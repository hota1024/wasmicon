//! Wasmicon port for the ESP32-P4.
//!
//! Same flow as `ports/esp32s3`: the guest `.wasm` is read from the app slot
//! in flash with `esp-storage`, copied into the arena and handed to the
//! runtime. The firmware embeds no app (docs/app-workflow.md §3.3). If the
//! slot is empty, print the reason and park (`wasmicon_port::idle`; pins are
//! not driven).
//! Traces go to UART0 (GPIO37=TX, GPIO38=RX, the chip's default pads) at
//! 921600 8N1 (`serial::UART_BAUD`). On the M5Stack Tab5 UART0 reaches only the M5-Bus (pins 14 /
//! 13), so a 3.3 V USB serial adapter takes the trace.
//! The guest's UART (`uart.port` index 1) is UART1 on the two pins of the
//! config slot, received through UHCI0 and GDMA channel 0 (`uart1`).
//!
//! With the `psram` feature it is the firmware of the `esp32p4-psram`
//! profile: the arena lives in PSRAM, brought up at boot.
//!
//! For silicon before v3.0 only (the Tab5 has v1.0): `pre-v3.x`, `src/mem.rs`
//! and `vendor/esp-sync` make up for esp-hal assuming v3.x, and the build
//! halts on a v3.x chip.
//!
//! Port in progress; status in docs/TODO.md §1.3.2.

#![no_std]
#![no_main]
#![warn(clippy::undocumented_unsafe_blocks)]

mod board;
mod mem;
// PSRAM comes up for the arena (`psram`) or for the Tab5 panel's frame buffer.
#[cfg(any(feature = "psram", feature = "backend-tab5"))]
mod psram;
#[cfg(feature = "backend-tab5")]
mod tab5;
#[cfg(not(feature = "backend-tab5"))]
#[path = "tab5_off.rs"]
mod tab5;
#[cfg(feature = "backend-tab5")]
mod tab5_dpi;
#[cfg(feature = "backend-tab5")]
mod tab5_ili9881c;
#[path = "../../esp-common/uart1.rs"]
mod uart1;

use esp_hal::clock::CpuClock;
use esp_hal::peripherals::USB_DEVICE;
use esp_hal::uart::{Config as UartConfig, Uart};
use esp_storage::FlashStorage;
use wasmicon_core::{decode, instantiate, invoke, validate, Arena, Config, Exec};
use wasmicon_port::assets::{self, Directory};
use wasmicon_port::fmt::Buf;
use wasmicon_port::identity::{self, Identity};
use wasmicon_port::profile::{Profile, Slot};
use wasmicon_port::roles::{self, BusPins, Limits, Wiring};
#[cfg(feature = "backend-tab5")]
use wasmicon_port::roles::{DisplayConfig, TouchConfig};
use wasmicon_port::{idle, slot, tier, Hal};

use board::EspBoard;
use wasmicon_port::fifo_console::{FifoConsole, TxFifo};
use wasmicon_port::line_queue::LineQueue;
use wasmicon_port::serial::{write_parts, LineKind, LineStart, Serial, UART_BAUD};

// Places the app descriptor that the ESP-IDF second-stage bootloader reads
// near the start of flash. It holds the version and build time; the runtime
// does not use it. espflash 4.5 and later refuse an ELF without one (the
// counterpart of `IMAGE_DEF` on the RP2350).
// The build name and ID go in the app descriptor, where `wasmicon fw current`
// reads them in the flasher session (docs/firmware-manager.md §6). The rest
// are the macro's defaults.
esp_bootloader_esp_idf::esp_app_desc!(
    env!("WASMICON_BUILD"),
    env!("WASMICON_ID"),
    esp_bootloader_esp_idf::BUILD_TIME,
    esp_bootloader_esp_idf::BUILD_DATE,
    esp_bootloader_esp_idf::ESP_IDF_COMPATIBLE_VERSION,
    esp_bootloader_esp_idf::MMU_PAGE_SIZE,
    0,
    u16::MAX,
    esp_bootloader_esp_idf::SECURE_VERSION
);

// The build ID that `wasmicon fw current` reads from flash names the profile
// this firmware runs (docs/firmware-manager.md §4).
const _: () = assert!(identity::is_id_of(env!("WASMICON_ID"), PROFILE.name));

/// The profile this firmware is built for. With the `psram` feature the arena
/// lives in PSRAM and the limits are those of `esp32p4-psram`; pins and slots
/// are the chip's either way.
#[cfg(not(feature = "psram"))]
const PROFILE: &Profile = &wasmicon_port::profile::ESP32P4;
#[cfg(feature = "psram")]
const PROFILE: &Profile = &wasmicon_port::profile::ESP32P4_PSRAM;

/// Config slot (wiring table, docs/app-workflow.md §3.9), right after the app slot.
const ROLE_SLOT: Slot = match PROFILE.role_slot {
    Some(s) => s,
    None => panic!("the ESP32-P4 profile has no config slot"),
};

/// Assets slot (docs/app-workflow.md §3.10), right after the config slot, to
/// the end of flash.
const ASSETS_SLOT: Slot = match PROFILE.assets {
    Some(s) => s,
    None => panic!("the ESP32-P4 profile has no assets slot"),
};

/// Limits on the GPIOs the wiring table may assign.
const LIMITS: Limits<'static> = Limits::of(PROFILE);

/// App slot (`PROFILE` in `ports/common`).
const SLOT: Slot = match PROFILE.slot {
    Some(s) => s,
    None => panic!("the ESP32-P4 profile has no app slot"),
};

/// Runtime arena; whatever is left becomes linear memory (`Arena::alloc_rest`).
/// Sized like the ESP32-S3: four pages of linear memory (256 KB) plus the
/// runtime's structures. PSRAM holds only the Tab5 panel's frame buffer
/// (`tab5`). The `psram` build has no static arena; it takes one from PSRAM
/// at boot.
#[cfg(not(feature = "psram"))]
static mut ARENA: [u8; PROFILE.arena] = [0; PROFILE.arena];

/// Scratch space used only during validation. Sized for the `MCU_CONFIG` limits.
///
/// Not in the RAM reclaimed from the bootloader (`ram(reclaimed)`) as on the
/// C5: on the P4 that region lies above 0x4FFA0000, which is L2 cache, not
/// RAM, on silicon before v3.0 (`pre-v3.x`).
static mut SCRATCH: [u8; PROFILE.scratch] = [0; PROFILE.scratch];

/// Limits for the microcontroller. The source of truth is
/// `PROFILE.config` in `ports/common`; the CLI reads the same table
/// (docs/app-workflow.md §4.3). With the host defaults the scratch space would
/// be too small.
const MCU_CONFIG: Config = PROFILE.config;

/// Output to UART0 and the USB console, and the trace to an RTT up channel
/// unless `trace-uart`.
struct SerialPort<'a> {
    uart: Uart<'a, esp_hal::Blocking>,
    usb: FifoConsole<'static, UsbSerialJtag, USB_QUEUE_LEN>,
    /// Whether UART0 is at the start of a line after the guest's bytes.
    uart_line: LineStart,
    #[cfg(trace_rtt)]
    rtt: rtt_target::UpChannel,
    #[cfg(trace_rtt)]
    drops: wasmicon_port::serial::Drops,
}

/// The USB console's queue. 1 KiB, not the RP2350's 8 KiB: RAM next to the
/// arena is short here (docs/TODO.md §1.4). It holds the boot lines.
const USB_QUEUE_LEN: usize = 1024;

/// The queue itself, a static in `.bss` rather than on `main`'s stack, where
/// `SerialPort` would carry it through every move. Not in `ram(reclaimed)`,
/// for the reason given at `SCRATCH`.
static mut USB_QUEUE: LineQueue<USB_QUEUE_LEN> = LineQueue::new();

/// The transmit FIFO of the chip's USB-Serial-JTAG, through its registers:
/// esp-hal's driver waits for the host in `write` and `flush_tx`, and the
/// console must never wait (`wasmicon_port::fifo_console`).
struct UsbSerialJtag {
    dev: USB_DEVICE<'static>,
    /// A packet of ours went out with `send` and the host has not been seen
    /// taking it yet.
    in_flight: bool,
    /// Bytes were put since the last `send`.
    filled: bool,
}

impl TxFifo for UsbSerialJtag {
    /// Right after WR_DONE, `SERIAL_IN_EP_DATA_FREE` may still show the
    /// state before it (esp-hal's `wait_tx_ready`), so while a packet of ours
    /// is in flight the IN endpoint must also have gone empty
    /// (`SERIAL_IN_EMPTY`, cleared in `send`). Before the first packet
    /// `DATA_FREE` alone decides: the boot ROM may have left the empty flag
    /// clear, and the console would then never start.
    fn ready(&mut self) -> bool {
        let r = self.dev.register_block();
        if self.in_flight {
            if r.int_raw().read().serial_in_empty().bit_is_clear() {
                return false;
            }
            self.in_flight = false;
        }
        r.ep1_conf().read().serial_in_ep_data_free().bit_is_set()
    }

    fn put(&mut self, byte: u8) {
        // SAFETY: RDWR_BYTE is 8 bits wide and takes any byte; writing it
        // pushes the byte into the FIFO, which `ready` said is free, and
        // `fifo_console` puts at most one 64-byte packet before `send`.
        self.dev
            .register_block()
            .ep1()
            .write(|w| unsafe { w.rdwr_byte().bits(byte) });
        self.filled = true;
    }

    /// WR_DONE, with nothing put a zero-length packet. The empty flag is
    /// cleared after it, not before: the endpoint holds the packet by then,
    /// so the flag rises again only once the host has taken it, whether the
    /// hardware sets it on the change or for as long as the endpoint is
    /// empty. The host cannot take a packet in the few cycles between the
    /// two writes, since even a zero-length one takes microseconds on the
    /// bus. A zero-length packet leaves the flag alone: the endpoint never
    /// held a byte, and if the flag rises only on the change to empty it
    /// would never rise again and the console would stop for good, so
    /// `DATA_FREE` alone gates the packet after it.
    fn send(&mut self) {
        let r = self.dev.register_block();
        r.ep1_conf().modify(|_, w| w.wr_done().set_bit());
        if core::mem::take(&mut self.filled) {
            r.int_clr()
                .write(|w| w.serial_in_empty().clear_bit_by_one());
            self.in_flight = true;
        }
    }

    /// Reads what the host sent, up to `out.len()` bytes. What is left
    /// stays in the receive FIFO, and the host waits while it is full.
    fn read_input(&mut self, out: &mut [u8]) -> usize {
        let r = self.dev.register_block();
        let mut n = 0;
        while n < out.len() {
            if r.ep1_conf()
                .read()
                .serial_out_ep_data_avail()
                .bit_is_clear()
            {
                break;
            }
            out[n] = r.ep1().read().rdwr_byte().bits();
            n += 1;
        }
        n
    }
}

/// Size of the RTT up channel. A line is at most `RTT_LINE_MAX` bytes and a
/// trace line at most 322, so this holds at least 50 lines and usually
/// hundreds: the boot lines and the trace of the second or so between the
/// reset and the probe attaching (`wasmicon monitor --board`) fit, and only a
/// capture that starts later carries `! dropped`.
///
/// It lives in `.bss`: the P4's native stack keeps about 51 KB with it, far
/// above its peak of about 10 KB (docs/verification-report.md §64).
#[cfg(trace_rtt)]
const RTT_TRACE_LEN: usize = 16 * 1024;

impl SerialPort<'_> {
    /// Writes everything. `Uart::write` only queues what fits in the 128-byte
    /// TX FIFO and returns the count, so discarding the count silently drops
    /// the tail of any line longer than 128 bytes (the identity line did that
    /// once; trace lines are up to 160 bytes).
    fn write_all(&mut self, bytes: &[u8]) {
        let mut rest = bytes;
        while !rest.is_empty() {
            match self.uart.write(rest) {
                Ok(n) if n > 0 => rest = &rest[n..],
                // An error or 0 bytes: give up. There is nowhere to report a
                // serial failure.
                _ => break,
            }
        }
    }
}

impl Serial for SerialPort<'_> {
    /// UART0 carries every kind of line but the trace, which goes to RTT only
    /// (to UART0 with `trace-uart`), and waits until it is sent. The USB
    /// console takes the log and the firmware's lines and never waits. The
    /// firmware's own lines (identity, slot, JIT and trap lines) go to RTT
    /// too, so an RTT capture holds what `deploy --monitor` reads in the boot
    /// log.
    fn write_line(&mut self, kind: LineKind, parts: &[&[u8]]) {
        #[cfg(trace_rtt)]
        if kind == LineKind::Trace {
            self.rtt_line(parts);
            // The busiest path moves the console on too; cheap when nothing
            // is queued.
            self.usb.poll();
            return;
        }
        let lead = self.uart_line.firmware();
        self.write_all(lead);
        write_parts(parts, |b| self.write_all(b));
        let _ = self.uart.flush();
        self.usb.write_line(kind, parts);
        #[cfg(trace_rtt)]
        if kind == LineKind::Firmware {
            self.rtt_line(parts);
        }
    }

    /// The USB console always; UART0 too unless it carries the trace
    /// (`trace-uart`), which guest bytes could forge
    /// (docs/console-proposal.md §3.3).
    fn write_console(&mut self, data: &[u8]) {
        if !cfg!(feature = "trace-uart") {
            self.write_all(data);
            let _ = self.uart.flush();
            self.uart_line.guest(data);
        }
        self.usb.write_guest(data);
    }

    fn keep_input(&mut self) {
        self.usb.keep_input();
    }

    fn release_input(&mut self) {
        self.usb.release_input();
    }

    fn take_input(&mut self, out: &mut [u8]) -> bool {
        self.usb.take_input(out)
    }

    fn poll(&mut self) {
        self.usb.poll();
    }
}

#[cfg(trace_rtt)]
impl SerialPort<'_> {
    /// Sends one line to RTT in a single write, through `Drops`: it waits
    /// for room only while a debugger is attached, and drops the line,
    /// marked, otherwise (docs/abi-spec.md §9).
    fn rtt_line(&mut self, parts: &[&[u8]]) {
        // SAFETY: only this function touches RTT_LINE, and it never runs
        // twice at once: the firmware has one task, no interrupt handler
        // writes a line, and the reference ends with this call.
        let line = unsafe { &mut *core::ptr::addr_of_mut!(RTT_LINE) };
        let mut out = RttOut(&mut self.rtt);
        self.drops.send_parts(parts, line, &mut out);
    }
}

/// The RTT channel as `serial::Lossy`. The channel stays in `NoBlockSkip`:
/// a write goes in whole or not at all, and `Drops` decides whether to try
/// again.
#[cfg(trace_rtt)]
struct RttOut<'a>(&'a mut rtt_target::UpChannel);

#[cfg(trace_rtt)]
impl wasmicon_port::serial::Lossy for RttOut<'_> {
    fn try_write(&mut self, bytes: &[u8]) -> bool {
        // `write` returns less than `bytes` when `NoBlockSkip` skipped it,
        // and then it has committed nothing.
        self.0.write(bytes) == bytes.len()
    }

    fn reader_attached(&mut self) -> bool {
        debugger_attached()
    }

    fn now_us(&mut self) -> u64 {
        esp_hal::time::Instant::now()
            .duration_since_epoch()
            .as_micros()
    }
}

/// Whether a debugger has the chip's debug module active: bit 1
/// (`CORE_0_DEBUG_MODULE_ACTIVE`) of `ASSIST_DEBUG_CORE_0_DEBUG_MODE_REG`,
/// the bit ESP-IDF's `esp_cpu_dbgr_is_attached` reads on RISC-V.
/// `esp_hal::debugger::debugger_connected` returns false on the ESP32-P4:
/// esp-hal 1.2 does not list `ASSIST_DEBUG` for this chip.
#[cfg(trace_rtt)]
fn debugger_attached() -> bool {
    /// `ASSIST_DEBUG` (0x3FF0_6000) + 0x74, from the `esp32p4` PAC.
    const CORE_0_DEBUG_MODE: *const u32 = 0x3FF0_6074 as *const u32;
    // SAFETY: a read-only status register of the ASSIST_DEBUG block, always
    // clocked; reading it has no side effect and nothing else writes it.
    // The address is 4-byte aligned and the register is 32 bits wide.
    let v = unsafe { core::ptr::read_volatile(CORE_0_DEBUG_MODE) };
    v & (1 << 1) != 0
}

/// Longest line sent over RTT, line end included. `Hal` formats a trace
/// line into twice its 160-byte `LINE` (`ports/common/src/lib.rs`), so 322
/// bytes with the line end; a longer line is cut.
#[cfg(trace_rtt)]
const RTT_LINE_MAX: usize = 512;

/// One line, put together before its single RTT write. A static rather than
/// a local: lines are written from deep in a host call, where 512 bytes more
/// would raise the stack peak. The P4's stack has room to spare, but a static keeps the peak the same as on the other ports.
#[cfg(trace_rtt)]
static mut RTT_LINE: [u8; RTT_LINE_MAX] = [0; RTT_LINE_MAX];

/// The word-aligned chunk `pick_guest` streams the app through for its CRC.
#[repr(align(4))]
struct Chunk([u8; 512]);

/// Fills the unused native stack with `stack::PAINT` for
/// `verify/stack-peak.sh` (`stack-stats`).
#[cfg(feature = "stack-stats")]
fn paint_stack() {
    unsafe extern "C" {
        static __stack_chk_guard: u32;
    }
    // SAFETY: `__stack_chk_guard` is esp-hal's guard word of the stack `main`
    // runs on, and this runs first thing in `main`, before anything has used
    // the stack below it.
    unsafe { wasmicon_port::stack::paint_unused(core::ptr::addr_of!(__stack_chk_guard)) };
}

/// The guest UART's receive ring (`uart1::Ring`, 6.9 KiB), in internal RAM
/// like the other statics: this chip has no `dram2` (docs/decisions.md A-17
/// is about the S3 and C5). The internal RAM is cached, so the ring is
/// 64-byte aligned and `uart1::Uart1::new` writes it back once.
static mut UART_RING: core::mem::MaybeUninit<uart1::Ring> = core::mem::MaybeUninit::uninit();

#[esp_hal::main]
fn main() -> ! {
    #[cfg(feature = "stack-stats")]
    paint_stack();
    // Not `CpuClock::max()`: that is 400 MHz, the v3.x maximum. ESP-IDF caps
    // silicon before v3.0 at 360 MHz unless the chips passed extra
    // qualification (`ESP_FORCE_400MHZ_ON_REV_LESS_V3` in
    // components/esp_system/port/soc/esp32p4/Kconfig.cpu, v5.5.3), and esp-hal
    // has no 360 MHz preset, so this takes the next one down. `time` is not
    // traced, so the clock does not affect the match with recorded traces.
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::_200MHz));

    let uart = Uart::new(p.UART0, UartConfig::default().with_baudrate(UART_BAUD))
        .unwrap()
        .with_tx(p.GPIO37)
        .with_rx(p.GPIO38);
    // SAFETY: this is the only place that touches USB_QUEUE, and it runs
    // once, so the reference is the only one; the console keeps it, and the
    // firmware has one task and writes no line from an interrupt handler.
    let usb_queue = unsafe { &mut *core::ptr::addr_of_mut!(USB_QUEUE) };
    let mut serial = SerialPort {
        uart,
        usb: FifoConsole::new(
            UsbSerialJtag {
                dev: p.USB_DEVICE,
                in_flight: false,
                filled: false,
            },
            usb_queue,
        ),
        uart_line: LineStart::new(),
        #[cfg(trace_rtt)]
        rtt: rtt_target::rtt_init! {
            up: {
                0: {
                    size: RTT_TRACE_LEN,
                    mode: rtt_target::ChannelMode::NoBlockSkip,
                    name: "trace"
                }
            }
        }
        .up
        .0,
        #[cfg(trace_rtt)]
        drops: wasmicon_port::serial::Drops::new(),
    };
    serial.write_line(LineKind::Firmware, &[b"wasmicon ", PROFILE.name.as_bytes()]);

    // This build links the pre-ECO5 ROM tables (`pre-v3.x`), so on v3.x
    // silicon ROM calls would land on the wrong functions and return wrong
    // values without crashing. The image header already keeps a v3.x chip
    // from booting it; this catches a bootloader that ignores the maximum.
    // Log and halt (docs/decisions.md A-04).
    let rev = esp_hal::efuse::chip_revision();
    if rev.major >= 3 {
        let mut line = [0u8; 96];
        let mut out = Buf::new(&mut line);
        out.str("wasmicon: this build is for ESP32-P4 before v3.0, the chip is v");
        out.u32(u32::from(rev.major));
        out.str(".");
        out.u32(u32::from(rev.minor));
        out.str(", halt");
        serial.write_line(LineKind::Firmware, &[out.as_bytes()]);
        idle::halt(&mut serial);
    }
    // Identify this firmware in one line (docs/app-workflow.md §3.8): version,
    // git, ABI and configuration, so a captured trace records which build
    // produced it.
    {
        let mut line = [0u8; identity::LINE_LEN];
        let mut out = Buf::new(&mut line);
        identity::describe(
            &Identity {
                profile: PROFILE,
                fw: env!("WASMICON_BUILD"),
                git: env!("WASMICON_GIT"),
                trace: cfg!(feature = "trace"),
                jit: cfg!(feature = "jit"),
            },
            &mut out,
        );
        serial.write_line(LineKind::Firmware, &[out.as_bytes()]);
    }

    // Mapped right after the identity line, so a chip with less PSRAM says
    // why it stops instead of failing later in a way that looks like a bad
    // app. The arena is the start of PSRAM; the Tab5 panel's frame buffer, if
    // the config slot names it, comes after.
    #[cfg(feature = "psram")]
    let (arena_buf, fb_mem) = match psram::up(p.PSRAM) {
        Some(mem) if mem.len() >= PROFILE.arena => mem.split_at_mut(PROFILE.arena),
        _ => {
            serial.write_line(
                LineKind::Firmware,
                &[b"wasmicon: psram missing or smaller than the arena, halt"],
            );
            idle::halt(&mut serial)
        }
    };
    #[cfg(not(feature = "psram"))]
    let fb_mem = p.PSRAM;

    // The Tab5 panel's parts, handed to the board only if the config slot
    // names the panel. A build without the backend leaves them, and the
    // frame buffer's PSRAM, untouched.
    #[cfg(not(feature = "backend-tab5"))]
    let _ = fb_mem;
    #[cfg(feature = "backend-tab5")]
    let tab5_parts = tab5::Parts {
        i2c: p.I2C1,
        sda: p.GPIO31,
        scl: p.GPIO32,
        backlight: p.GPIO22,
        int: p.GPIO23,
        dsi: p.MIPI_DSI,
        vdma: p.VDMA_CH0,
        psram: fb_mem,
    };

    // The app slot, the config slot and the assets are all read through it.
    // The board owns it: the guest's asset reads happen while the app runs.
    let storage = FlashStorage::new(p.FLASH);

    // SAFETY: from here on EspBoard has exclusive use of GPIO / IO_MUX / SPI2
    // / I2C0 and of the pins assigned to SPI2 and I2C0, except GPIO22/31/32
    // (and GPIO23 with the touch entry) when the Tab5 panel's parts are
    // handed to it below (its `# Safety`).
    // The UART holds GPIO37/38, which are reserved and overlap neither a
    // role-assignable GPIO nor a bus pin: the defaults (GPIO5/18/19 and
    // GPIO54/53) or any pin the config slot may move a bus to
    // (`roles::Limits::with_buses` refuses reserved pins).
    // UART1, UHCI0 and GDMA channel 0 are the guest UART's (`uart1`); nothing
    // else here uses them. UART_RING is touched only here, once, so the
    // reference is the only one.
    let board = unsafe {
        EspBoard::new(
            serial,
            storage,
            ASSETS_SLOT.offset,
            &mut *core::ptr::addr_of_mut!(UART_RING),
        )
    };

    let mut hal = Hal::new(board, cfg!(feature = "trace"));
    // Roles come only from the table in the config slot. The firmware has no
    // default table: an empty or corrupt slot hands out no roles at all
    // (docs/app-workflow.md §3.9).
    let (storage, serial) = hal.board_mut().parts();
    let (wiring, buses) = pick_roles(storage, serial);
    // SAFETY: nothing is open yet, and the pins are the defaults or ones
    // `roles::Limits::check_buses` accepted, never reserved and never the Tab5
    // panel's when the table configures it, so nothing but the board holds
    // them (the contract of EspBoard::new above).
    unsafe { hal.board_mut().set_bus_pins(buses) };
    // The display entry selects the display backend (docs/device-layer.md §5.2).
    let mut hal = hal
        .with_roles(wiring.roles)
        .with_display(wiring.display)
        .with_touch(wiring.touch)
        // The UART pins passed the same check as the roles
        // (`roles::Limits::settle`); without them the guest's
        // `uart.port.open(1, ...)` is `unsupported`.
        .with_uart(wiring.uart1);
    // PSRAM comes up here in the plain build (at boot in the `psram` one),
    // before the app runs; the panel at the guest's first `open`. The touch
    // entry can only name the Tab5's panel next to its display
    // (`TouchConfig::check`).
    #[cfg(feature = "backend-tab5")]
    if matches!(wiring.display, Some(DisplayConfig::Tab5 { .. })) {
        let touch = wiring.touch == Some(TouchConfig::Tab5);
        hal.board_mut().configure_tab5(tab5_parts, touch);
    }
    // Assets come only from the assets slot (docs/app-workflow.md §3.10). The
    // bodies stay in flash; the guest's reads go through `esp-storage` by range.
    let (storage, serial) = hal.board_mut().parts();
    let dir = pick_assets(storage, serial);
    let mut hal = hal.with_assets(dir);

    // SAFETY: only one task ever touches ARENA, so this is the only place
    // that creates a reference to it, and it runs once.
    #[cfg(not(feature = "psram"))]
    let arena_buf = unsafe { &mut *core::ptr::addr_of_mut!(ARENA) };
    // SAFETY: only one task ever touches SCRATCH, so this is the only place
    // that creates a reference to it, and it runs once.
    let scratch_buf = unsafe { &mut *core::ptr::addr_of_mut!(SCRATCH) };

    let outcome = run(&mut hal, arena_buf, scratch_buf);

    // The firmware embeds no app (docs/app-workflow.md §3.3). If the slot is
    // empty or corrupt, pick_guest has already printed the reason.
    if let Ok(false) = outcome {
        idle::halt(hal.board_mut().serial());
    }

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
    // Keep polling: the trap reason may still be queued for the USB console.
    idle::halt(hal.board_mut().serial())
}

/// Picks the app to run from the slot.
///
/// Returns `None` when there is nothing to run; the firmware embeds no app
/// (docs/app-workflow.md §3.3). As on the ESP32-S3, an arbitrary flash
/// offset cannot be assumed to be mapped into XIP, so unlike the Pico ports
/// (`slot::read_xip`) the app is copied to RAM. Only the length in the header
/// is copied: the slot is 1 MiB (sized for the PSRAM firmware) but an app
/// is usually a few KB, and the copy comes from the arena, whose rest becomes
/// linear memory. No static region grows.
/// The flag is whether the app asks for the JIT tier (`slot::FLAG_JIT`).
fn pick_guest<'a>(
    storage: &mut FlashStorage<'_>,
    arena: &mut Arena<'a>,
    serial: &mut SerialPort<'static>,
) -> Option<(&'a [u8], bool)> {
    let mut line = [0u8; 96];
    let mut out = Buf::new(&mut line);

    let mut head = [0u8; slot::HEADER_LEN];
    if board::read_flash(storage, SLOT.offset, &mut head).is_err() {
        serial.write_line(LineKind::Firmware, &[b"wasmicon: slot read failed, idle"]);
        return None;
    }
    let header = match slot::parse_header(&head) {
        Ok(h) => h,
        Err(e) => {
            out.str("wasmicon: ");
            out.str(e.reason());
            out.str(", idle");
            serial.write_line(LineKind::Firmware, &[out.as_bytes()]);
            return None;
        }
    };
    if header.len > (SLOT.len as usize - slot::HEADER_LEN) {
        serial.write_line(LineKind::Firmware, &[b"wasmicon: slot truncated, idle"]);
        return None;
    }

    // Check the CRC before taking arena space. `Arena` is a bump allocator
    // with no way to give memory back (`runtime/src/arena.rs` has no reset).
    // Today a corrupt slot only leads to park, so nothing is lost, but once
    // the supervisor loop (docs/TODO.md §5) runs the next app from the same
    // arena, a corrupt slot would shrink the arena for good, and the headroom
    // `wasmicon check` estimates would no longer match the board. So the app
    // is streamed from flash once just to compute the CRC.
    //
    // Every read here goes through `board::read_flash`, not
    // `FlashStorage::read`: that put a 4 KiB sector buffer on the stack on
    // every call, the deepest frame of the whole firmware
    // (docs/verification-report.md §61). The chunk is word-aligned so it is
    // read straight into; the header and other ragged reads go through a
    // 256-byte window.
    let mut chunk = Chunk([0u8; 512]);
    let mut crc = wasmicon_port::CRC32_INIT;
    let mut left = header.len;
    let mut at = SLOT.offset + slot::HEADER_LEN as u32;
    while left > 0 {
        let n = if left < chunk.0.len() {
            left
        } else {
            chunk.0.len()
        };
        if board::read_flash(storage, at, &mut chunk.0[..n]).is_err() {
            serial.write_line(LineKind::Firmware, &[b"wasmicon: slot read failed, idle"]);
            return None;
        }
        crc = wasmicon_port::crc32_update(crc, &chunk.0[..n]);
        at += n as u32;
        left -= n;
    }
    if wasmicon_port::crc32_end(crc) != header.crc {
        serial.write_line(LineKind::Firmware, &[b"wasmicon: slot crc mismatch, idle"]);
        return None;
    }

    // The CRC matched, so take arena space only now. The only failure left
    // is "arena too small".
    let Ok(buf) = arena.alloc_bytes(header.len) else {
        serial.write_line(
            LineKind::Firmware,
            &[b"wasmicon: arena too small for the slot app, idle"],
        );
        return None;
    };
    if board::read_flash(storage, SLOT.offset + slot::HEADER_LEN as u32, buf).is_err() {
        serial.write_line(LineKind::Firmware, &[b"wasmicon: slot read failed, idle"]);
        return None;
    }
    // Check the copy again. The CRC above covered the streamed bytes; `buf`
    // is what decode gets. A corrupt second read is caught here (the arena
    // space is already taken, but the app does not run).
    if let Err(e) = slot::verify(buf, &header) {
        out.str("wasmicon: ");
        out.str(e.reason());
        out.str(", idle");
        serial.write_line(LineKind::Firmware, &[out.as_bytes()]);
        return None;
    }

    out.str("wasmicon: slot ");
    out.u32(header.len as u32);
    out.str(" B crc32=");
    out.hex(header.crc, 8);
    if header.jit() {
        out.str(" jit");
    }
    serial.write_line(LineKind::Firmware, &[out.as_bytes()]);
    Some((buf, header.jit()))
}

/// Reads the wiring table from the config slot and prints the table, or the
/// reason it cannot be read, to the serial port.
///
/// The body is at most `roles::MAX_BODY` bytes, so it is read onto the
/// stack.
fn pick_roles(
    storage: &mut FlashStorage<'_>,
    serial: &mut SerialPort<'static>,
) -> (Wiring, BusPins) {
    let result = read_roles(storage);
    let mut line = [0u8; roles::DESCRIBE_LEN];
    let mut out = Buf::new(&mut line);
    // The bus pins come from the same check as the roles: a table whose
    // buses the board refuses is refused whole, and the line says so.
    let (result, wiring, buses) = LIMITS.settle(result);
    roles::describe(&result, &mut out);
    serial.write_line(LineKind::Firmware, &[out.as_bytes()]);
    (wiring, buses)
}

fn read_roles(storage: &mut FlashStorage<'_>) -> Result<Wiring, roles::RolesError> {
    let mut head = [0u8; roles::HEADER_LEN];
    if board::read_flash(storage, ROLE_SLOT.offset, &mut head).is_err() {
        // Unreadable counts as empty: fail toward handing out no roles.
        return Err(roles::RolesError::Empty);
    }
    let header = roles::parse_header(&head)?;
    // The body, then the binding that may follow it (`roles::binding`).
    let mut buf = [0u8; roles::MAX_BODY + roles::BIND_LEN];
    let buf = &mut buf[..header.len + roles::BIND_LEN];
    if board::read_flash(storage, ROLE_SLOT.offset + roles::HEADER_LEN as u32, buf).is_err() {
        return Err(roles::RolesError::Empty);
    }
    let (body, after) = buf.split_at(header.len);
    let result = roles::parse_checked(body, &header, &LIMITS);
    roles::bind(result, roles::binding(after), app_crc(storage))
}

/// The CRC in the app slot's header, read before the config slot is held to
/// it (`roles::bind`). `None` when the header cannot be read; the app does
/// not run then.
fn app_crc(storage: &mut FlashStorage<'_>) -> Option<u32> {
    let mut head = [0u8; slot::HEADER_LEN];
    board::read_flash(storage, SLOT.offset, &mut head).ok()?;
    slot::parse_header(&head).ok().map(|h| h.crc)
}

/// Reads the assets directory from the assets slot and prints it, or the
/// reason it cannot be read, to the serial port (docs/app-workflow.md §3.10).
///
/// Only the directory (`assets::DIR_LEN` bytes) is read here; the bodies
/// stay in flash and the guest's reads go through `esp-storage` by range.
/// With an empty or corrupt slot there are no assets: the guest's `open`
/// answers `not-found`.
fn pick_assets(storage: &mut FlashStorage<'_>, serial: &mut SerialPort<'static>) -> Directory {
    let result = read_assets(storage);
    let mut line = [0u8; 384];
    let mut out = Buf::new(&mut line);
    assets::describe(&result, &mut out);
    serial.write_line(LineKind::Firmware, &[out.as_bytes()]);
    result.unwrap_or(Directory::EMPTY)
}

fn read_assets(storage: &mut FlashStorage<'_>) -> Result<Directory, assets::AssetsError> {
    let mut dir = [0u8; assets::DIR_LEN];
    if board::read_flash(storage, ASSETS_SLOT.offset, &mut dir).is_err() {
        // Unreadable counts as empty: fail toward having no assets.
        return Err(assets::AssetsError::Empty);
    }
    assets::parse(&dir, ASSETS_SLOT.len)
}

/// From reading the slot to the `run` call.
///
/// `Ok(false)` when there is no app to run, `Ok(true)` once the app has run
/// and returned.
fn run(
    hal: &mut Hal<EspBoard<SerialPort<'static>>>,
    arena_buf: &'static mut [u8],
    scratch_buf: &'static mut [u8],
) -> Result<bool, wasmicon_core::Error> {
    let mut arena = Arena::new(arena_buf);
    let mut scratch = Arena::new(scratch_buf);

    let guest = {
        let (storage, serial) = hal.board_mut().parts();
        pick_guest(storage, &mut arena, serial)
    };
    let Some((guest, jit)) = guest else {
        return Ok(false);
    };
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
        hal.board_mut().parts().1,
    )?;
    let mut inst = instantiate(m, v, &MCU_CONFIG, &mut arena, hal)?;
    inst.jit = compiled;

    if let Some(start) = inst.module.start {
        invoke(&mut inst, &mut exec, hal, start, &[], &mut [])?;
    }
    let entry = inst
        .export_func("run")
        .ok_or(wasmicon_core::Error::Unlinkable("missing export `run`"))?;
    invoke(&mut inst, &mut exec, hal, entry, &[], &mut [])?;
    Ok(true)
}

/// Halts without printing. docs/decisions.md A-04 asks for "log and halt, no
/// restart", but the serial port belongs to the board and the panic handler
/// cannot reach it. Printing the reason would need the serial handle in a
/// place the handler can reach (a global behind a critical section). Runtime
/// failures are caught by `main` and printed to the UART, so a panic here is
/// always a bug in the port itself.
#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
