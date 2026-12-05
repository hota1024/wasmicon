# Decisions

The frozen decisions, adopted defaults and known pitfalls that code and tests
rely on. Each entry has a stable ID; cite it as `docs/decisions.md D-07`.
The entries were moved here from docs/handoff.md §2, §3 and §6, which is kept
as a historical record. Changing a `D` entry needs the owner's approval; write
up the reason instead of implementing.

## Frozen decisions (D)

| ID | Decision |
|---|---|
| D-01 | The WIT subset is exactly docs/abi-spec.md §2. No `record`, `variant`, `option` or `tuple`. |
| D-02 | Handles use the WIT `resource` syntax. Import names follow the Canonical ABI: `[static]r.f`, `[method]r.f`, `[resource-drop]r`. |
| D-03 | One error type for `wasmicon:hal` and `wasmicon:device`, `wasmicon:hal/types.error-code`. Every function returns a single `i32` status: 0 = success, n > 0 = discriminant + 1. |
| D-04 | The `T` of `result<T, _>` is returned through a trailing out-pointer. A `list<u8>` return value uses a caller buffer `(buf, cap, len-out)`. There is no `cabi_realloc`. |
| D-05 | The import module name is `wasmicon:hal/<iface>@0.1.0`, or `wasmicon:device/<iface>@<version>` for the device layer, whose version moves independently (owner decision, 2026-10-27). The version is required and must match exactly. |
| D-06 | The guest exports `run: func()` and `memory`. `_start` and `_initialize` are not used. |
| D-07 | Supported feature set: MVP + sign-ext + nontrapping-fptoint + bulk-memory (`memory.*` only) + multi-value + mutable-globals. SIMD, threads, exception handling, tail calls, GC and reference types are not supported. |
| D-08 | The guest drives SPI CS and DC through `gpio`. The SPI interface does not handle CS. |
| D-09 | The sensor is SHT4x (SHT40 / SHT41 / SHT45) and the display is ILI9341 (owner decision, 2026-09-29). This is the display of the HAL evaluation apps; through `wasmicon:device/display` the ILI9341 is one backend among several (2026-10-27). Commands and conversion formulas: apps/README.md §1 is normative. |
| D-10 | Determinism means: the trace of every host call and its result, except `time`, in the docs/abi-spec.md §9 format, is identical on both boards. |
| D-11 | The runtime is Rust `no_std` with zero dependency crates and no `alloc`. The arena is injected by the port (owner decision, 2026-09-10). |
| D-12 | The runtime is written from scratch. No code from wasm3, WAMR or wasmi is taken (studying their algorithms is fine). The core is written by Claude Code (owner decision, 2026-09-10). |
| D-13 | Devices that no HAL interface reaches get the device layer, the package `wasmicon:device` (docs/device-layer.md). The host owns the device and the guest uses it. An interface enters only with at least two backends, counting the host mock, of which one runs on an evaluation board (owner decision, 2026-10-27). |

## Adopted defaults (A)

Defaults chosen when a question was open at the start. All implementation runs
on them. Open questions that still wait for the owner live in docs/TODO.md §2.

| ID | Default | Status |
|---|---|---|
| A-01 | Runtime implementation language. | Decided: see D-11. |
| A-02 | Board-specific GPIO numbers are resolved through `board.pin-by-role` in `wasmicon:hal/board@0.1.0`. Originally a fixed vocabulary (`led`, `lcd-cs`, `lcd-dc`, `lcd-rst`) with a default table in the firmware. Role-derived numbers are normalized to `role:<name>` in traces (docs/abi-spec.md §9). | **Superseded 2026-10-07**: role names are free-form, the wiring lives in the app's `wasmicon.toml`, and `deploy` writes it to the device's config slot (docs/app-workflow.md §3.9). |
| A-03 | Behavior during `sleep-ms` is left to the port HAL: `std::thread::sleep` on host, the HAL crate's `Delay` on boards. | In force. |
| A-04 | After a trap: log the reason and halt (infinite loop or abort). No restart. | In force. |
| A-05 | `log` does not validate UTF-8. | In force. |
| A-06 | `spi.transfer` stays in v0.1. | In force. |
| A-07 | Who implements the core. | Decided: see D-12. |
| A-08 | The port layer is all Rust: host = `std`, rp2040 / rp2350 = `rp-hal` + `cortex-m-rt`, esp32s3 / esp32c5 / esp32p4 = `esp-hal` (`no_std`). ESP-IDF and the Pico SDK are not used. | Approved 2026-09-10. |
| A-09 | One Cargo workspace per target: root = `runtime` + `tools/*` + `ports/common` + `ports/host`; guest root = `apps` (includes `bindings/rust`); each `ports/<board>` and `verify/differential` are separate. `.cargo/config.toml` is looked up from the current directory, so build guests with `cd apps && cargo build --release`. | Approved 2026-09-10. |
| A-10 | Read-only assets (a WAD, fonts, images) are a third flash slot right after the config slot, running to the end of flash, written only by `wasmicon assets write` and read by the guest through `wasmicon:hal/assets@0.1.0` (`blob.open` / `len` / `read` by range, at most four open; docs/abi-spec.md §7, docs/app-workflow.md §3.10). Names are 1 to 32 bytes of `a-z` / `0-9` / `-` / `_` / `.`, the table is flat (no directories), the directory's CRC is checked at boot and a body's CRC once at its first `open`. `error-code` gained `not-found` for it. A read-write store (`storage`) is a separate, later interface. | Approved 2026-10-22. |
| A-11 | On the RP2350 and the RP2040, USB is a composite device with two CDC ACM interfaces: a console that carries plain output lines and the control channel of docs/app-workflow.md §3.6. A plain serial terminal reads the console; frames never share a port with lines (docs/app-workflow.md §3.5, docs/TODO.md §5-11). A third interface is the picotool vendor reset interface, so `picotool load -f` reboots a running firmware into BOOTSEL without the button. The ESP32-S3's USB-Serial-JTAG has one fixed CDC interface, so this does not apply there. The log on USB becomes a port requirement, recorded after the Tab5 check, and the trace stays on UART0 (docs/TODO.md §5-11). | Approved 2026-10-29. |
| A-12 | The USB console of the RP2350 (A-11) uses `usb-device` 0.3 with `control-buffer-256`, `usbd-serial` 0.2 and `critical-section` 1, and its own picotool reset class. The temporary VID / PID is 0x2E8A:0x0009, pico-sdk's stdio USB on the RP2350, so picotool finds the reset interface without `--vid` / `--pid`; the product string `wasmicon rp2350` tells it from pico-sdk firmware, and the serial number is the chip id as the boot ROM shows it in BOOTSEL. The console is sent only while DTR is up, from an 8 KiB queue of whole lines whose last 256 bytes are for firmware lines; the queue is the only send buffer, and a line leaves it once the host has taken all of it (docs/TODO.md §5-11). | Adopted 2026-11-12 while the assigned VID / PID is open (docs/TODO.md §5-11). |
| A-13 | The pins of `spi.bus` index 0 and `i2c.bus` index 0 can be moved by the app's `wasmicon.toml` (`[board.<name>.spi.0]` with `sck` / `mosi` / `miso`, `[board.<name>.i2c.0]` with `sda` / `scl`), written to the config slot as `@spi0=` / `@i2c0=` lines in format version 6 (docs/abi-spec.md §8). Approved by the owner: I2C moves as SPI does; without the table the firmware keeps its built-in pins, unlike roles, which have no default table, so every existing app keeps working; on the RP2350 only the FUNCSEL pins of SPI0 / I2C0 are accepted, and a pin of SPI1 / I2C1 is refused rather than switching peripheral. Also approved (2026-11-30): all three SPI pins are required, so no bus reads a chip-specific value from an unconnected MISO (a write-only device still gives it a free pin); only index 0 moves, so other bus indexes and the MOSI of `spi.bus` index 1 (the on-board RGB LED) do not. Adopted default: the RP2040 and the host mock refuse bus lines. | Approved 2026-11-26 and 2026-11-30. |
| A-14 | An app may opt into the JIT tier with `[runtime] jit = true` in `wasmicon.toml` (owner request, 2026-11-16: the runtime stays an interpreter, and an app that needs speed chooses the JIT). The whole module is compiled once at load time, after validation and before `instantiate`, into the arena (`runtime/src/jit/`); no function is mixed between tiers. The first backend is portable (a register-style code run by `jit::exec`, on every board); a native backend for the ESP32-S3 comes next (docs/TODO.md §4). The JIT tier must give the interpreter's traces, traps and `Peak` exactly (docs/decisions.md D-10): the spec testsuite, the app traces and the wasmtime differential run in both tiers. A module the JIT cannot compile is an error, not a silent fallback. The flag travels as bit 0 of the app slot header's flags (docs/app-workflow.md §3.4), which readers ignore when they do not know a bit, so an older firmware runs a JIT app interpreted. The tier is the `jit` cargo feature of `wasmicon-core`, off by default, forwarded by every port's own `jit` feature: a firmware without it leaves the compiler and executor out, says at boot that it has no JIT when an app asks for one, and interprets. The host port and the CLI always have it. | Proposed 2026-11-16. The owner chose the slot header flag and the feature on 2026-11-30; the native backend waits (docs/TODO.md §4). |
| A-15 | Firmware is installed, built and flashed by a firmware manager in the CLI, `wasmicon fw` (docs/firmware-manager.md): release builds from GitHub Releases, local builds with chosen backends, a `[firmware]` pin per project. Compatibility stays judged per axis and never by the version (docs/app-workflow.md §3.8); a pin names one release build exactly and only guards reproducibility, local builds cannot be pinned, and a dirty tree gets no build ID. One version for every port, enforced by the release job; the firmware reports a build name embedded at build time. `deploy` reads the board's build ID in the flasher session (`esp_app_desc`, picotool binary info) and stops before writing when it differs from the pin, cannot be read with a pin, or lacks the JIT a `[runtime] jit` app asks for; only `fw flash` writes firmware. Installed builds live in `~/.wasmicon/firmware/`. An ESP release file is the ELF, flashed with `espflash flash`. Backends become Cargo features, default on. Every board ships four variants, `trace` / `notrace`, each with and without `jit` (A-14). | Adopted by the owner 2026-11-30 (docs/TODO.md §8-1 ... §8-11); not implemented. |
| A-16 | Where the trace goes. The goal is: UART becomes a resource the guest uses; the trace and debugging go over a debug path, RTT through JTAG / SWD read with `probe-rs`; the guest `log` and the firmware lines go to the USB console. On the ESP boards the RTT trace is the default since 2026-12-02, after the four conditions held (the `! dropped <n>` mark of docs/abi-spec.md §9, the CLI reading RTT, the ESP32-C5 and the ESP32-S3 checked on hardware; docs/verification-report.md §57-§59, §67): their `trace` feature sends the trace over RTT and `trace-uart` keeps it on UART0, so the firmware manager's four variants keep their names; `deploy --monitor` and `monitor --board` capture over RTT, finding the ELF from the board's installed build or `--elf`, and `--uart` reads UART0 (docs/verification-report.md §68). The RP2350 / RP2040 keep the trace on UART0 until an SWD probe is on hand; then this is decided again. The RTT trace waits for room only while a debugger is attached, at most 1 s a line, and drops whole lines, marked, otherwise; the firmware's own lines go to RTT as well as UART0, so an RTT capture holds the boot log `deploy --monitor` checks. Accepted cost: on the ESP32-P4 the probe reads at about 55 KB/s, 0.6 times UART0 (docs/verification-report.md §54-§56). This overturns the 2026-10-29 "the trace stays on UART0" of docs/TODO.md §5-11. | Approved 2026-12-01. |
| A-17 | The native stack of the ESP32-S3 and the ESP32-C5 is what the arena and the statics leave of main RAM, so a firmware buffer goes first to the RAM reclaimed from the bootloader (`dram2`: esp-hal's `.dram2_uninit`, or `#[esp_hal::ram(reclaimed)]`), and a stack local of more than a few hundred bytes on a path that runs during the app needs a reason; flash is read through the port's `read_flash`, never `FlashStorage::read`, which puts a 4 KiB sector buffer on the stack. Each port's `.cargo/config.toml` sets a stack floor (`ESP_HAL_CONFIG_ENSURE_MAIN_STACK_MINIMUM`) that fails the link below it; `stack-stats` with `verify/stack-peak.sh` measures the peak the floor is sized from (docs/verification-report.md §59-§62). A buffer a debug probe must read (the RTT trace) must lie in what probe-rs lists as RAM for the chip. | Approved 2026-12-01. |
| A-18 | Every port's guest `log` and firmware lines (identity, slot, JIT, trap) are to be readable through the USB port the board is normally developed over, with no adapter, as well as UART0. The boards that have such a console: the RP2350 (its USB console, A-11) and the ESP chips (the USB-Serial-JTAG CDC port, `fifo_console`). Such a console never waits for a host: a line that does not fit is dropped whole and counted. `wit/log.wit` leaves the destination to the host, so this is not an ABI change. | Owner decision 2026-10-29 (docs/TODO.md §5-11); recorded 2026-12-02 after the Tab5 check (docs/verification-report.md §70). |
| A-19 | Guests get a UART: `wasmicon:hal/uart` in `wasmicon:hal@0.1.0` with no version bump, as docs/guest-uart-proposal.md §2 drafts it. A resource `port` with `open(index, baud, parity, stop-bits)`, `write`, `flush` and `read(len, timeout-ms)`, which reads exactly `len` bytes (1 to 32) or returns `timeout` consuming nothing, so the trace carries every byte and matches across boards (D-10); no read-what-arrived call in v0.1. Index 1 only on every board (index 0 `busy`, the rest `unsupported`; the RP2040 `unsupported` until evaluated). Pins only from `[board.<name>.uart.1]` (config slot format version 7, no default, `check --board` refuses an app that imports `uart` without it; no RP2350 UART-aux pins). Received bytes go to a 4 KiB DMA ring polled by the port, no interrupt (in dram2 on the S3 / C5), with a watchdog for the P4's ring stall; a loss is reported as `io` once. 1200 to 1000000 baud everywhere. The host mock is a loopback by default and replays a board's reads with `--uart-replay`. | Approved by the owner 2026-12-02, every recommendation of docs/guest-uart-proposal.md §6 (stage 0: docs/verification-report.md §72). |

## Pitfalls (P)

### Guest

| ID | Pitfall |
|---|---|
| P-01 | Recent rustc enables `reference-types` and `multivalue` on wasm32 by default. Read the `call_indirect` table index as LEB128 and reject anything but 0 (docs/abi-spec.md §6.1). |
| P-02 | AssemblyScript imports `env.abort` even with `--noAssert`. The host provides a shim that turns it into a trap. It is the one import outside `world app`. |

### Runtime

| ID | Pitfall |
|---|---|
| P-03 | `core` has no `floor`, `ceil`, `trunc`, `round` or `sqrt`. With zero dependencies they are implemented by hand. `f32.sqrt` is a mandatory instruction; `nearest` rounds half to even; `min` / `max` propagate NaN; `copysign` and `trunc_sat` follow the spec. `float_misc.wast` and `conversions.wast` are the hard cases. |
| P-04 | RP2040 has no FPU and no hardware divide: f32 / f64 go through `compiler_builtins` soft-float. IEEE-correct but slow. |
| P-05 | The ESP32-S3 FPU is f32-only; f64 is soft-float. The Xtensa FPU may not handle denormals in some configurations, so the denormal spec cases are run on hardware too. |
| P-06 | Bytecode is read directly from XIP flash. Cortex-M0+ HardFaults on unaligned word access. Read through `u32::from_le_bytes(bytes[i..i + 4].try_into()...)`; never use `ptr::read`, `align_to` or reference casts (HardFault and UB). Read LEB128 byte by byte. |
| P-07 | Range-check `list<u8>` arguments and out-pointers on every host call with `checked_add` and `slice::get`. No silent truncation through `as`. |
| P-08 | `panic = "abort"` still keeps panic messages and implicit bounds-check strings in the binary. The core returns `Result` and uses `get()` on hot paths. `panic_immediate_abort` needs build-std and is not relied on. |
| P-09 | `core::fmt` is the main size cost. The core uses no `write!`, `{:?}` or `Display`. Trace output is written byte-wise in the port layer. |

### Toolchain

| ID | Pitfall |
|---|---|
| P-10 | Xtensa is not supported by upstream Rust. ESP32-S3 needs the espup fork (`channel = "esp"`). RP2040, RP2350, ESP32-C5 and ESP32-P4 only need `rustup target add`. |

### Common

| ID | Pitfall |
|---|---|
| P-11 | Handle 0 is invalid (docs/abi-spec.md §5.1). Never use table index 0. |
| P-12 | Error code = discriminant + 1. Use only the generated constants, never literal numbers. |
| P-13 | Determinism: the order, arguments and results of every host call except `time` must match across boards. Ports must not have behavior that "happens to succeed", such as reading an uninitialized GPIO. |
