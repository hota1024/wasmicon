# Wasmicon

A WebAssembly runtime for microcontrollers. Evaluation boards: ESP32-S3 and RP2350 (Pico 2 W).
ESP32-C5 is a port in progress (boots and blinks on hardware; status in docs/TODO.md §1.3.1).
ESP32-P4 is a port in progress (boots, blinks and drives its own display on the M5Stack Tab5; status in docs/TODO.md §1.3.2).
RP2040 has a port but is build-only; it was dropped from evaluation on 2026-10-07.

- **Runtime**: a from-scratch Core Wasm interpreter. `no_std`, zero dependency crates, no `alloc`.
  An app that needs speed can opt into a JIT tier with `[runtime] jit = true` in `wasmicon.toml`:
  the module is compiled once at load time. The firmware carries the tier only when built with
  the `jit` feature (docs/decisions.md A-14)
- **HAL**: GPIO / I2C / SPI / UART / time / console / board / assets, defined in WIT. **The Component Model is not used.**
  WIT serves only as the IDL; the rules in `docs/abi-spec.md` lower it to Core Wasm imports
- **Bindings**: Rust, AssemblyScript and C, generated from the WIT
- **Goal**: write an app that reads an I2C temperature / humidity sensor (SHT4x) and draws on an
  SPI display (ILI9341), in Rust and in AssemblyScript; run the **same Wasm binary** on ESP32-S3
  and Pico 2 W; verify that the host-call traces match

## Status

The software side of all six phases is complete. The checks CI runs are in
`.github/workflows/ci.yml`.

**The runtime ran on a Raspberry Pi Pico 2 W** (2026-09-26). `apps/lcd-demo-rs` ran on the board, its
host-call trace was identical to the host port's (14,352 lines), and a picture appeared on the
ILI9341 ([`docs/verification-report.md`](docs/verification-report.md) §6).

**It also ran on an ESP32-S3** (2026-09-26). `ports/esp32s3` got an SPI2 implementation, and
**the same `lcd_demo_rs.wasm` that was flashed to the Pico 2** (`fc470947...`) produced a trace
identical to the host port's and a picture on the ILI9341
([`docs/verification-report.md`](docs/verification-report.md) §7).
**That completes Phase 6, "the same binary produces the same trace on two boards".**
**sensor-display also ran on both boards** (2026-10-05 / 07). It read the SHT40 over I2C, all
four combinations (Rust and AS versions on both boards) showed the display, and each board's
trace was identical to a host run fed the responses that board had read
(docs/verification-report.md §11, §12). **The owner declared the original goal achieved on
this basis** (2026-10-07). Remaining work: [`docs/TODO.md`](docs/TODO.md).

| Verification | Status |
|---|---|
| **Replace the app without reflashing the firmware** (app slot) | **Achieved on RP2350 and ESP32-S3 hardware (2026-10-04)**. On both boards the trace of the app run from the slot was identical to the host's (line count: docs/verification-report.md §6). RP2040 is not evaluated |
| **Traces via the slot match on two boards that read flash differently** | **Achieved (2026-10-04)**. The Pico 2 W passes the XIP slice straight to decode; the ESP32-S3 reads the header through `esp-storage` and copies the body into the arena. The same `.wasm` gives identical traces on both (line count: docs/verification-report.md §6) |
| Wasm spec conformance (spec testsuite core: 74 files / 22507 commands) | Achieved |
| Interpreter correctness (differential test against wasmtime, 4 guests) | Achieved |
| The Rust and AS versions emit the same host-call sequence (success and failure paths) | Achieved |
| GPIO / SPI / ILI9341 drawing works on RP2350 hardware | Achieved (2026-09-26) |
| GPIO / SPI / ILI9341 drawing works on ESP32-S3 hardware | Achieved (2026-09-26) |
| The same binary produces the same trace on two boards | Achieved (2026-09-26, RP2350 and ESP32-S3) |
| I2C (SHT40) reads on both boards | Achieved (2026-10-05) |
| All four combinations (Rust/AS x 2 boards) show the display | **Achieved** (2026-10-07, ESP32-S3 and Pico 2 W) |
| With values read on hardware, the drawn values (including f32) match the host | **Achieved** (2026-10-07, all four combinations) |

Details: [`docs/verification-report.md`](docs/verification-report.md).

Core code size is **49.5 KiB** for thumbv6m-none-eabi (RP2040) and **46.0 KiB** for
thumbv8m.main-none-eabihf (RP2350) (`sh tools/measure-size.sh [target]`).

## Layout

```
wit/                  HAL definition. Source of truth; never edit the generated files by hand
wit-device/           Device layer above the HAL (wasmicon:device; docs/device-layer.md)
tools/wasmicon-gen/   Generator that emits the four generated files from wit/ and wit-device/
tools/wasmicon-cli/   CLI for app authors (binary name wasmicon). check / run / deploy / assets / trace diff / doctor
runtime/              wasmicon-core: the no_std / zero-dependency / no-alloc interpreter
ports/common/         HAL shared by the ports; only board-specific operations go in the Board trait
ports/host/           PC port: mock HAL + trace. CI runs here
ports/rp2040/         Raspberry Pi Pico WH (separate workspace; build-only, not evaluated)
ports/rp2350/         Raspberry Pi Pico 2 / Pico 2 W (separate workspace, Cortex-M33)
ports/esp32s3/        Freenove ESP32-S3-WROOM board (separate workspace, esp toolchain)
ports/esp32c5/        ESP32-C5 (Waveshare ESP32-C5-WIFI6-KIT; separate workspace, RISC-V; hardware bring-up in progress)
ports/esp32p4/        ESP32-P4 (no particular board; pins free on the M5Stack Tab5; separate workspace, RISC-V;
                      for silicon before v3.0; boots and blinks on hardware, SPI / I2C unchecked)
bindings/rust/        Rust bindings for guests
bindings/assemblyscript/  AssemblyScript bindings for guests
bindings/c/           C bindings for guests (header + build.sh; built with clang's wasm32 target)
apps/                 Guests (separate workspace). Rust and AS versions of blink and sensor-display
                      blink-c is the C version of blink (checks bindings/c)
                      lcd-demo-rs is a demo that uses only the ILI9341 (no sensor needed)
                      life-rs keeps drawing Conway's Life on the ILI9341 (with an FPS readout)
                      display-demo-rs draws a demo screen through wasmicon:device/display (host mock or an ILI9341)
                      env-monitor-rs shows an SHT40 and a VEML7700 on one I2C bus through the display
                      pentafall-rs and orbit-defense-rs are games on an Adafruit Mini I2C Gamepad
                      (a pentomino puzzle in a wrapping well, a shooter guarding a base), made for the Tab5
                      touch-demo-rs draws where wasmicon:device/touch is touched (host mock, Tab5, XPT2046)
                      bench-rs measures interpreter and host-call speed (same .wasm on host and hardware)
                      rgb-led-rs drives the on-board RGB LED (esp32c5 GPIO27, esp32s3 GPIO48)
                      assets-rs reads two assets from the assets slot and checks every byte
                      assets-as and assets-c are its AssemblyScript and C versions (same trace)
                      uart-loopback-rs writes to wasmicon:hal/uart index 1 and reads it back (TX-RX jumper;
                      the host mock loops it back)
                      uart-hello-rs sends hello, world once on wasmicon:hal/uart index 1 (to a USB-serial
                      adapter's RX on the board's TX pin, 115200 baud)
                      hello-rs writes hello, world to the board's own USB console (wasmicon:hal/console):
                      deploy it and read it with wasmicon monitor --console; no adapter, no wiring
                      hello-as and hello-c are its AssemblyScript and C versions (same trace)
                      crates-rs uses crates from crates.io (libm, heapless, a heap through embedded-alloc)
                      and writes one line per crate to the console
                      console-echo-rs reads lines from the board's own USB console (wasmicon:hal/console)
                      and writes each back; talk to it with wasmicon monitor --console
verify/               Verification tools: differential test against wasmtime, trace diff
studio/               Wasmicon Studio: a browser development environment (own npm project; studio/README.md)
tools/studio-data/    Writes Studio's board data and scaffold from the profiles and `new` (--check in CI)
docs/                 Spec, design, verification report, remaining work
```

`ports/rp2040` / `ports/rp2350` / `ports/esp32s3` / `ports/esp32c5` / `ports/esp32p4` / `apps` /
`verify/differential`
are **separate workspaces** because their targets, toolchains and profiles all differ.

## Build and verify

The commands can be pasted in order from the top. **Fetch the testsuite before `cargo test`.**
Without it the spec tests print "not fetched", skip entirely, and still end with
`test result: ok`.

```bash
# Testsuite for the spec tests (pinned SHA). Run before cargo test.
sh tools/fetch-testsuite.sh

# Host side (runtime, generator, host port)
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test

# Generated files match wit/
cargo run -p wasmicon-gen -- --check
sh tools/check-sigs.sh          # cross-check against the reference tools/wit2sig.py

# Guests (wasm32-unknown-unknown and AssemblyScript)
npm ci
(cd apps && cargo build --release)
(cd apps/sensor-display-as && npx asc assembly/index.ts --config asconfig.json --target release)
# C guest. Needs a clang with the wasm32 target and wasm-ld (wasi-sdk, or clang + lld).
# The host tests in cargo test call this too
sh bindings/c/build.sh apps/blink-c/build/blink_c.wasm apps/blink-c/src/main.c
# Guest unit tests. apps/ pins wasm32, so name the host triple explicitly.
# The generated bindings emit two clashing_extern_declarations warnings; that is
# a known issue visible only on the host target (docs/TODO.md §2.2)
(cd apps && cargo test --target "$(rustc -vV | sed -n 's/^host: //p')")

# Firmware for the boards. It contains no app (no need to build apps/ first).
# Apps are flashed separately; see "Flash an app to the slot" below.
# The default build sends no trace, which makes it faster (docs/decisions.md A-20).
# To capture and compare traces (deploy --monitor, trace diff), add --features trace
(cd ports/rp2040 && cargo build --release)
(cd ports/rp2350 && cargo build --release)
(cd ports/rp2350 && cargo build --release --features trace)   # the trace on UART0
sh ports/esp32s3/build.sh build --release   # sources ~/export-esp.sh, then calls cargo
sh ports/esp32s3/build.sh build --release --features trace
# The ESP32 trace builds send the trace over RTT through the chip's USB-Serial-JTAG
# (docs/decisions.md A-16). For the old UART0 trace, read through a USB-serial
# adapter, use the feature trace-uart instead: --features trace-uart
# The same board with its PSRAM as the arena (--board esp32s3-psram, 112 pages;
# needs a module with 8 MiB of PSRAM, docs/app-workflow.md §4.7)
sh ports/esp32s3/build.sh build --release --features psram
# The Waveshare ESP32-S3-Touch-LCD-2 (--board esp32s3-lcd2): the psram build with
# the board's ST7789 pins (docs/app-workflow.md §4.7; DOOM ran on it, docs/verification-report.md §41)
sh ports/esp32s3/build.sh build --release --features lcd2
(cd ports/esp32c5 && cargo build --release)  # RISC-V; upstream Rust is enough
(cd ports/esp32p4 && cargo build --release)  # RISC-V as well
# The ESP32-P4 with its PSRAM as the arena (--board esp32p4-psram, 240 pages;
# needs 16 MB of PSRAM, and 32 MB for the Tab5 panel too; docs/app-workflow.md §4.7)
(cd ports/esp32p4 && cargo build --release --features psram)
# Without the display backends an app does not use (docs/firmware-manager.md §8):
# --no-default-features drops them all, --features adds back the ones to keep
(cd ports/rp2350 && cargo build --release --no-default-features)
(cd ports/esp32p4 && cargo build --release --no-default-features --features backend-tab5)

# Differential test against wasmtime (interpreter correctness)
(cd verify/differential && cargo test)

# Cross-check hardware traces (two boards, each running a firmware built with
# --features trace or the release's trace variant)
sh verify/diff-traces.sh pico.log esp32s3.log
```

### Toolchain

Six `rust-toolchain.toml` files (root, `apps`, `ports/rp2040`, `ports/rp2350`,
`ports/esp32c5`, `ports/esp32p4`) pin the same stable version, 1.99.0 (pinned 2026-10-08), so that they do
not drift from each other or from CI; bump them together. `ports/esp32s3` uses the espup
fork (`channel = "esp"`) because upstream Rust has no Xtensa target (docs/decisions.md P-10).

### Flash an app to the slot

**The firmware contains no app** (the built-in app was removed on 2026-10-07). Once the firmware
is flashed, apps are flashed to the slot and replaced there
([`docs/app-workflow.md`](docs/app-workflow.md)). With an empty slot the firmware prints
`wasmicon: slot empty, idle` and parks (it drives no pins).

**The wiring (role name -> GPIO) is not in the firmware either** (2026-10-07). Write it under
`[board.<name>.roles]` in the app's `wasmicon.toml`; `deploy` writes it to the device's config
slot together with the app. The boot banner shows `wasmicon: roles lcd-cs=17 ...`
([`docs/app-workflow.md`](docs/app-workflow.md) §3.9). Every app under `apps/` has one.
The pins of `spi.bus` 0 and `i2c.bus` 0 have defaults in the firmware, and
`[board.<name>.spi.0]` / `[board.<name>.i2c.0]` move them the same way
([`docs/abi-spec.md`](docs/abi-spec.md) §8). The guest's UART (`uart.port` index 1) has no
default pins: `[board.<name>.uart.1]` (`tx`, `rx`) gives them, and without it `open` is
`unsupported`. On the host `wasmicon run` loops the UART's writes back, or replays a board's
reads with `--uart-replay` (from `wasmicon trace replay --uart`).

```bash
# Build the CLI. To put it on PATH: cargo install --path tools/wasmicon-cli
cargo build --release -p wasmicon-cli
w=./target/release/wasmicon
app=apps/target/wasm32-unknown-unknown/release/lcd_demo_rs.wasm

$w doctor                            # are the tools installed, and which boards can be flashed

# Build the app and check that it runs on that board
(cd apps && cargo build --release -p lcd-demo-rs)
$w check "$app" --board rp2350

# Flash and capture the trace in one go (nothing is flashed if the check fails).
# The board must run a firmware with the trace: the release's trace variant
# (wasmicon fw install <version> --board rp2350 --variant trace, then wasmicon fw
# flash) or a port built with --features trace. The default one has none
# (docs/decisions.md A-20); on it --monitor stops at its `trace=off` line and
# names that fix, while deploy without --monitor runs the app as usual
$w deploy "$app" --board rp2350 --monitor -o pico.log

# Cross-check against a host run
$w run "$app" --trace > host.log
$w trace diff host.log pico.log
```

- **The Pico 2 W needs no button once it runs wasmicon firmware**: `deploy` calls
  `picotool load -F`, which reboots the firmware into BOOTSEL through its picotool reset
  interface, then `picotool reboot` to start the app. For the first flash, or a board running other firmware, hold BOOTSEL while
  plugging in USB. The Pico's trace is on UART0 only, so it needs a USB-serial adapter;
  with the board's USB and the adapter both plugged in, `--monitor` picks the adapter.
  `wasmicon monitor --console` reads the board's USB console instead (the app's
  `console` output and the firmware's lines, no trace), with no adapter at all, and follows
  the board across resets; at a terminal, what you type goes to the app (`console.read`)
- **The ESP32 boards (ESP32-S3, -C5, -P4) need no button and no adapter.** Their trace goes
  over RTT through the chip's own USB-Serial-JTAG: the Freenove board's `USB-OTG` port, the
  C5 kit's `USB` port, the Tab5's USB-C. `deploy --monitor` flashes through that port, resets
  the board with `espflash` and captures the trace with `probe-rs` (install it; `wasmicon
  doctor` lists it). probe-rs needs the firmware's ELF: by default the CLI reads the build
  ID on the board (`wasmicon fw current`) and takes that build as installed by
  `wasmicon fw install` or `wasmicon fw build` (docs/firmware-manager.md §6, §8); for a
  firmware you built by hand in a port's workspace, pass `--elf <file>` (the build ID is still read and checked). `wasmicon monitor --board esp32s3` resets the board and captures the
  same way. Both need a build with the trace: a `notrace` build ID (the default variant) or
  an ELF without the RTT control block is refused before anything is flashed or reset. The
  app's `console` output goes to the USB console and to UART0 (docs/decisions.md A-18, A-21),
  with or without the trace (not to UART0 in a `trace-uart` build); the firmware's own lines (identity, slot, JIT, trap) go to RTT as well in a trace
  build
- **The ESP32 trace on UART0** needs a firmware built with `trace-uart`. Then
  `deploy --monitor --uart` and `monitor` (without `--board`, or with `--uart`) read UART0
  through the USB-serial bridge or adapter (the Freenove board's `USB-UART` port), as before
- **A capture that misses lines** (the probe attached late) holds a `! dropped <n>` line
  (docs/abi-spec.md §9). The CLI reports it as incomplete, and `trace diff` and
  `trace replay` refuse it
- To start a new app: `wasmicon new <dir> --lang rust --hal bindings`

**Read-only assets** (a WAD, fonts, images) go in a third slot that `deploy` never touches
([`docs/app-workflow.md`](docs/app-workflow.md) §3.10). Name them under `[assets]` in
`wasmicon.toml`; `run` serves the files on the host, and the board gets them once:

```bash
(cd apps/assets-rs && "$OLDPWD/$w" assets write --board esp32s3)   # from the app's directory
$w deploy apps/target/wasm32-unknown-unknown/release/assets_rs.wasm --board esp32s3 --monitor
```

### Other

```bash
wasm-tools component wit wit/                              # WIT syntax check
wasm-tools json-from-wast <file>.wast -o out/<file>.json   # convert a spec test (formerly wast2json)
wasm-tools validate --features=mvp,sign-extension,saturating-float-to-int,bulk-memory,multi-value,mutable-global app.wasm
rustup target add thumbv6m-none-eabi                       # RP2040
rustup target add thumbv8m.main-none-eabihf                # RP2350
rustup target add riscv32imac-unknown-none-elf             # ESP32-C5
rustup target add riscv32imafc-unknown-none-elf            # ESP32-P4
espup install                                              # ESP32-S3 (Xtensa fork)
sh tools/measure-size.sh                                   # core code size
```

## Documents

| File | Contents |
|---|---|
| [`docs/TODO.md`](docs/TODO.md) | **Remaining work. The one place that says what is left** |
| [`docs/abi-spec.md`](docs/abi-spec.md) | WIT -> Core Wasm lowering rules. **Normative** |
| [`docs/decisions.md`](docs/decisions.md) | Frozen decisions (D-NN), adopted defaults (A-NN) and pitfalls (P-NN), with stable IDs that code cites |
| [`docs/style-guide.md`](docs/style-guide.md) | Language, comment, file-header, citation, error-string and commit conventions |
| [`docs/app-workflow.md`](docs/app-workflow.md) | Design of the app workflow: firmware that loads apps over USB / HTTP, and the `wasmicon` CLI |
| [`docs/firmware-manager.md`](docs/firmware-manager.md) | The `wasmicon fw` firmware manager (install, flash, pin, local builds with chosen backends and the JIT). Adopted; `fw install` / `build` / `list` / `flash` / `current` and the pin are implemented, `fw build --backends auto` is not, and no release is published yet |
| [`docs/guest-uart-proposal.md`](docs/guest-uart-proposal.md) | A `uart` resource for the guest (`wasmicon:hal/uart`): WIT draft, traces and replay, pins, the receive path per chip. Approved (docs/decisions.md A-19); implemented on the ESP32-S3 / C5 / P4 and the RP2350, not yet verified on hardware |
| [`docs/sensor-proposal.md`](docs/sensor-proposal.md) | Sensors that Wasmicon supports, read through `wasmicon:device/sensor`; unsupported ones stay in the guest. Draft, waiting for the owner (docs/TODO.md §9) |
| [`tools/wasmicon-cli`](tools/wasmicon-cli) | The `wasmicon` CLI: `new` / `check` / `slots` / `run` / `pack` / `deploy` / `monitor` / `trace diff` / `boards` / `doctor`. Also the source of truth for the guest build flags (`src/flags.rs`) |
| [`docs/verification-report.md`](docs/verification-report.md) | What has been verified, how far, and what has not |
| [`docs/design-notes.md`](docs/design-notes.md) | Background, direction and the reasons behind the technical choices |
| [`docs/handoff.md`](docs/handoff.md) | Historical record: the decisions, phases and pitfalls as written at the time. No longer cited from code; the live entries are in `docs/decisions.md` |
| [`apps/README.md`](apps/README.md) | Shared spec that keeps the Rust and AS versions drawing the same thing |
| [`apps/lcd-demo-rs/README.md`](apps/lcd-demo-rs/README.md) | Pico 2 (W) + ILI9341 demo: wiring, flashing, pitfalls |

Development continues on `main`. The `v2` branch was merged into `main` and deleted. The old
implementation (wasm decoder / llvm experiments, the 2024 prototype) is still reachable: it is
the second parent of merge commit `8c26071` in `main`'s history (`git log 8c26071^2`).

## Contributing

- Read [`AGENTS.md`](AGENTS.md) (rules, what needs the owner's approval, how to verify) and
  [`docs/style-guide.md`](docs/style-guide.md) (language, comments, citations, commit messages).
- The repository was translated from Japanese to English in one series of commits. To keep
  `git blame` useful, run once: `git config blame.ignoreRevsFile .git-blame-ignore-revs`.
