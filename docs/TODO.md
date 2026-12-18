# Remaining work

**The original goal has been reached** (owner decision, 2026-10-07: sensor-display runs on
ESP32-S3 and Pico 2 W and the traces match. `README.md`). What remains here are
improvements outside that goal, open questions, and post-MVP work. All remaining work is
collected here. Scattered lists go stale and start lying, so **remaining work is written in
this file only**. Frozen decisions and adopted defaults live in `docs/decisions.md`, the
history in `docs/handoff.md` (a historical record), and the verification status in
`docs/verification-report.md`.

---

## 1. Work that needs hardware

**A Raspberry Pi Pico 2 W and a Freenove ESP32-S3-WROOM board are on hand** (both verified on
hardware with `lcd-demo-rs` on 2026-09-26. docs/verification-report.md §6, §7).
**The temperature / humidity sensor on hand is an SHT40** (2026-09-29. docs/decisions.md D-09
was changed from SHT31/SHT30 to SHT4x and the guest driver was fixed).
**RP2040 (Pico WH) was dropped from the evaluation** (owner decision, 2026-10-07. `README.md`).
The two boards of the Phase 4/5/6 completion criteria are **ESP32-S3 and Pico 2 W (RP2350)**.
The `ports/rp2040` code and its CI build stay, but there is no hardware verification and no
I2C / SPI implementation for it.
I2C and sensor-display were verified on both boards on 2026-10-05 / 07
(docs/verification-report.md §11, §12).

### 1.1 Questions for the owner

- [x] **Wiring on hardware** (closed 2026-10-07. Everything except `led` is verified on both boards; `led` is the item below). Whether the table in docs/abi-spec.md §8 (I2C/SPI pins, role name -> GPIO number) matches the hardware
      - RP2350 LCD side (`lcd-cs` / `lcd-dc` / `lcd-rst`, SCK=GP18 / MOSI=GP19) verified on
        2026-09-26, I2C (SDA=GP4 / SCL=GP5) on 2026-10-05
        (docs/verification-report.md §11). **Only `led` remains** (RP2040 is not evaluated)
      - ESP32-S3 LCD side (CS=GPIO10 / DC=GPIO14 / RST=GPIO15, SCK=GPIO12 /
        MOSI=GPIO11) verified on 2026-09-26. The wiring table is in
        `apps/lcd-demo-rs/README.md`. I2C (SDA=GPIO8 / SCL=GPIO9) was also
        verified on 2026-10-05. **Only `led` remains**
      - **I2C needs external 10 kΩ pull-ups on SDA / SCL.** Both ports enable the
        internal pull-ups (esp-hal's `connect_pin` always applies `Pull::Up`, so
        rp2350 was matched to that), but they are weak: 50..80 kΩ on RP2350 and about
        45 kΩ on ESP32-S3, barely enough for `standard` (100 kHz) over short wires.
        Sensor modules usually carry their own, so **if the module has them, none need
        to be added**
- [x] **How the serial port is connected** (closed 2026-10-07. UART0 verified on both boards). RP2350 is assumed to use UART0 (GP0/GP1), ESP32-S3 UART0 (GPIO43/44)
      - RP2350: UART0 + a USB serial adapter (CP2102N), verified on 2026-09-26
      - ESP32-S3: UART0 (GPIO43/44), also verified on 2026-09-26. **The bridge on the
        `USB-UART` side of the board on hand is a CH343 (VID 0x1A86 / PID 0x55D3), which
        macOS shows as `/dev/cu.usbmodem*`** (not a CP2102N, so looking for `usbserial`
        finds nothing). Flashing also works through the `USB-OTG` side (USB-Serial-JTAG)
      - **When using the `USB-UART` side of the ESP32-S3, do not connect an external USB
        serial adapter to UART0.** The CH343 TX is wired straight to GPIO44 on the board,
        so the two drivers fight and flashing stops working (hit on 2026-10-07.
        docs/verification-report.md §12)
- [x] **Module part numbers** (closed 2026-10-07. The ILI9341 is the 3.3 V SPI version and displays on both boards. The SHT40 reads at address 0x44). The ILI9341 is assumed to be the 3.3 V logic SPI version
      - The sensor is **fixed as SHT40** (2026-09-29). But **the I2C address depends on
        the suffix** (-AD1B is 0x44). The driver keeps `0x44`, so **confirm against the
        marking of the part on hand or a bus scan**. If it differs, fix **three places**:
        `ADDRESS` in `apps/sensor-display-rs/src/sht4x.rs` and
        `apps/sensor-display-as/assembly/sht4x.ts`, and `SHT4X_ADDR` in
        `ports/host/tests/apps.rs` (the value the host test expects in the trace;
        without it the test fails with the misleading message that the measurement
        command differs)
- [x] **Role names** (owner decision 2026-10-07: the defaults are final). `led` / `lcd-cs` / `lcd-dc` / `lcd-rst`. Changing them means three places (the comment in `wit/board.wit`, the table in docs/abi-spec.md §8, `profile` in `ports/common`). **Changing only a number is one place, `profile`**; adding to the vocabulary (names) also means `ROLE_NAMES` (`assert_role_names` rejects a mismatch at compile time) [Superseded: names are free-form and wiring lives in wasmicon.toml, §5-9]
- [x] **An external LED serves as `led`** (closed 2026-10-07. **`led` is no longer a firmware role**. Role names have no fixed vocabulary; the wiring goes in the app's `wasmicon.toml` (§5-9). The blink apps' `apps/blink-*/wasmicon.toml` assign `led` to GP15 / GPIO2. Actually lighting an external LED stays in the Phase 4 blink item). No board has an onboard LED on a plain GPIO (Pico W/WH and Pico 2 W drive it through the CYW43439, the Freenove board has a WS2812). Only the Pico 2 (no radio) has GP25 as a plain LED, but it is kept external to match the Pico 2 W
- [x] **RP2350 board variant** -> fixed as **Pico 2 W** (RP2350A, GP0..GP29). `NUM_GPIO` stays 30
- [x] **Treat RP2350 as Arm only?** (owner decision 2026-10-07: Arm (Cortex-M33) only. The RISC-V Hazard3 cores are out of scope). `ports/rp2350` targets Cortex-M33 (`thumbv8m.main-none-eabihf`) only. Whether RISC-V (Hazard3) produces the same trace is not part of the v0.1 verification

### 1.2 Implementation

- ~~I2C / SPI for `ports/rp2040`~~ -> **not evaluated** (2026-10-07). They keep returning
      `unsupported`. Note for the record in case it comes back: the rp2350 implementation
      can be carried over as is (RP2040 and RP2350 have the same DW_apb_i2c for I2C and the
      same PL022 for SPI; the only differences are the missing `ISO` bit in PADS and the
      spelling of FUNCSEL)
- [x] **SPI for `ports/rp2350`**. SPI0 (PL022) is driven through registers directly.
      **Verified on hardware on 2026-09-26** (docs/verification-report.md §6).
      When adding it to rp2040, match the frequency rounding (largest value not above
      the request) and "do not return until `BSY` clears after sending"
      (on esp32s3 the `esp-hal` driver already satisfies both)
- [x] **I2C for `ports/rp2350`**. I2C0 (DW_apb_i2c) is driven through registers directly
      (2026-10-04). Initialization and transfer follow `i2c/controller.rs` in
      `rp235x-hal`, but return error codes instead of `assert!` (the panic handler
      cannot report a reason -> §1.4). Waits are bounded by TIMER0 wall time, and
      **on timeout the transfer is aborted through `IC_ENABLE.ABORT` before**
      `timeout` is returned (otherwise the bus stays held).
      **The SCL counters are derived from `clk_sys`** (the PL022 SPI runs on `clk_peri`,
      but DW_apb_i2c runs on `clk_sys`. Both default to 150 MHz, so mixing them up still
      works by accident). ~~Not yet verified on hardware~~ -> verified on hardware on 2026-10-05 (docs/verification-report.md §11)
- [x] **SPI for `ports/esp32s3`**. SPI2 (FSPI) uses the `esp-hal` `spi::master`
      driver (unlike GPIO, not direct register access). The points matched to rp2350
      are in the module comment of `ports/esp32s3/src/board.rs`.
      **Verified on hardware on 2026-09-26** (14,352 trace lines identical + a picture
      on the ILI9341. docs/verification-report.md §7)
- [x] **I2C for `ports/esp32s3`**. I2C0 uses the `esp-hal` `i2c::master` driver
      (2026-10-04; like SPI, not direct register access). Error mapping matches rp2350
      (NACK -> `nack`, arbitration loss -> `io`, `esp-hal`'s `Error::Timeout` ->
      `timeout`). ~~Not yet verified on hardware~~ -> verified on hardware on 2026-10-05 (docs/verification-report.md §11)

### 1.3 Verification (Phase 4 / 5 / 6 completion criteria)

- [x] **`lcd-demo-rs` displays on the Pico 2 W** (reached 2026-09-26. Details in
      docs/verification-report.md §6). The trace is identical to the host port over
      14,352 lines and a picture appeared on the screen. **The I2C side remains**
- [ ] **`blink-rs` / `blink-as` run on both boards (ESP32-S3 and Pico 2 W) and the serial trace matches the host version (Phase 4)**.
  GPIO itself works on both boards through `lcd-demo-rs` / `sensor-display`, but blink has
  not been flashed yet. It needs the external LED for the `led` role (§1.1). **This is the only
  Phase 4 item left**. The owner declared the original goal reached on 2026-10-07, so **it does
  not count toward the goal** (optional extra verification)
- [x] **`lcd-demo-rs` displays on the ESP32-S3** (reached 2026-09-26.
      docs/verification-report.md §7). The trace is identical to the host over 14,352
      lines and a picture appeared on the screen. **The I2C side remains**
- [x] **All four combinations (Rust/AS x ESP32-S3/Pico 2 W) display (Phase 5)**. Reached 2026-10-07
  (docs/verification-report.md §12. See the AS item below)
- [x] Run the same `.wasm` on both boards; the trace except `time` and the SPI pixel CRCs are identical (Phase 6)
      -> **Reached on 2026-09-26 with RP2350 and ESP32-S3** (both identical to the host
      reference over 14,352 lines, including 3,272 `spi.write` CRC-32 values.
      docs/verification-report.md §6, §7). **Matching displays are a separate item** (above)
  - **sensor-display matches on both boards for every line up to the sensor read**. After
    the read the values differ per board, so each board was compared against the host fed
    with that board's responses, in all four combinations (docs/verification-report.md §11, §12). **There is no way to
    inject the same response into both boards**
  - [x] **Phase 6 is therefore considered complete** (owner decision 2026-10-07: the original
    goal is reached). To strictly check "the whole sensor-display trace is identical on
    both boards", add an I2C replay mode to the ports and feed both boards the same response
  - Procedure: docs/verification-report.md §5
  - Comparison: `sh verify/diff-traces.sh a.log b.log`
- [ ] **Floating-point match between boards**. sensor-display is the only app using f32, in the temperature bar computation. ESP32-S3 and RP2350 have an f32-only hardware FPU (denormal handling depends on configuration). This is the real measurement target of Phase 6 (RP2040 soft-float is no longer evaluated)
  - RP2350 is built with the hard-float ABI (`thumbv8m.main-none-eabihf`). `cortex-m-rt` enables the FPU, FPSCR stays at its default (round to nearest, flush-to-zero off), so it should be IEEE compliant. Confirm on hardware
  - **One data point on RP2350 on 2026-10-07** (docs/verification-report.md §12).
    Feeding the response read by the Pico 2 W to the host gave a trace identical to the
    board, including the temperature bar (Rust and AS versions). **The ESP32-S3 gave the
    same result the same day** (all four combinations). **There is still no way to feed
    the same input to both boards**, so the claim is limited to "each board == host"
  - The RP2350 DCP (the f64 coprocessor) is not used. Enabling `dcp-fast-f64` in `rp235x-hal` would replace `__aeabi_dadd` / `__aeabi_dmul`. Faster, but whether the results match is unverified, so it stays out until Phase 6 passes
- [x] **Read the SHT40 on hardware** (reached 2026-10-05. docs/verification-report.md §11).
  sensor-display-rs ran on ESP32-S3 and Pico 2 W; both read on the first try and displayed.
  **The 3,756 lines up to the sensor read are identical across host and both boards**.
  Address 0x44 was correct
- [x] **Run the AS version (`sensor-display-as`) on hardware** (2026-10-07, reached on both
  Pico 2 W and ESP32-S3. The responses read on hardware were fed to the host Rust and AS
  versions and the traces are identical. docs/verification-report.md §12)
- [ ] **Find out why USB reset stopped working on the ESP32-S3** (2026-10-07).
  **Narrowed down** (docs/verification-report.md §14): with the `USB-OTG` side connected
  to the Mac, even `RST` enters download mode (`boot:0x20`). With only the `USB-UART` side
  connected, `RST` boots normally, and with the CP2102N removed, flashing through the CH343
  works too. **What remains is only that the app does not run after `deploy --monitor`
  (the reset done by `espflash monitor`)**. The original record follows:
  flashing from USB-OTG stops in download mode (`boot:0x21`); the CH343 auto-reset drives
  EN but not GPIO0. In docs/verification-report.md §10 (2026-10-04) `deploy --monitor` worked as one command, so
  something changed. The workaround is to boot with the `RST` button
  (docs/verification-report.md §12 "Where the ESP32-S3 got stuck"). Until fixed,
  `deploy` on the ESP32-S3 is two steps: flash, then press `RST`
  - The DOOM port reported the same on another Freenove board (2026-10-27,
    docs/verification-report.md §30): with a CP2102N on UART0 both the DTR/RTS reset and
    `RST` entered download mode (`boot:0x0`)
  - On that board on 2026-10-28 (docs/verification-report.md §31), after a reset espflash
    could not connect through the CH343 until `BOOT` + `RST` by hand, and UART0 stayed silent.
    The board of docs/verification-report.md §26 (CH343 only) flashed, reset and ran the app in
    one `deploy --monitor` the same day
  - Later that day, using only the CH343, the DOOM port got normal boots (`boot:0x8` / `0x28`)
    and a one-command `deploy --monitor` on the same board (docs/verification-report.md §32).
    The CP2102N's wires stayed on UART0 (confirmed by the owner), so the adapter alone is not
    the cause: with its port open, `deploy --monitor` through the CH343 still booted normally,
    and the ROM's lines reached the adapter, and `RST` after `deploy --no-run` booted too
    (docs/verification-report.md §32). Neither stop has been reproduced; the one known
    difference from 2026-10-27 is that an image was actually written. The cause is open
  - **Reproduced by the DOOM port on 2026-10-28 / 29** (docs/verification-report.md §36):
    after `espflash flash --after no-reset`, resets issued by espflash gave no output at all,
    flashing through the CH343 failed 38 times before connecting, and `RST` by hand with the
    port open booted into download mode (`boot:0x0`) twice. With DTR and RTS both asserted
    and no pulse, `RST` booted normally, and the chip ignored espflash's resets (it stayed
    in the flasher stub). The host set every line state as asked (read back with
    `TIOCMGET`), so the fault lies past the host: either the CH343's DTR output stays
    asserted, or something else pulls GPIO0 low. Next: `RST` with DTR released and RTS
    asserted (a stuck DTR boots, a working circuit holds `EN` low), and the voltage on
    GPIO0 and on the CH343's DTR pin with the port closed
  - **Again on 2026-11-03** (docs/verification-report.md §40): two silent `deploy --monitor`
    captures, and `espflash flash` could not connect to the running app; flashed with
    `--before no-reset` while the USB was replugged with `BOOT` held, and started by `RST`
    with a reader holding DTR and RTS asserted. Details in the DOOM port's `docs/board-runs.md`
- [x] Replace `verify/sht4x-replay.txt` with **a response recorded on hardware** (2026-10-07.
  SHT40 on the Pico 2 W, T=25.63C / RH=74.49%). The owner decided to emit the bytes read
  (`data=`) in the trace (docs/abi-spec.md §9), and `wasmicon trace replay` extracted them
- [x] Record the results in docs/verification-report.md §11, §12

### 1.3.1 ESP32-C5 support (started 2026-10-12. Waveshare ESP32-C5-WIFI6-KIT)

`ports/esp32c5` is built like `ports/esp32s3` (GPIO through registers directly, SPI / I2C
through the `esp-hal` 1.2 drivers). Pins: docs/abi-spec.md §8. Each stage is verified on
hardware and committed separately.

- [x] **(1) The firmware boots and announces itself** (2026-10-12. The chip is ESP32-C5 rev v1.0, 16 MB flash.
  The ESP-IDF second-stage bootloader runs and the firmware prints `wasmicon id esp32c5 ...`. With the app
  slot and config slot empty it prints `magic mismatch` and parks)
- [x] **(2) `deploy` runs blink from the slot** (2026-10-12. The wiring table `led`=GPIO4 is read and
  the blink-rs trace is identical to the host over 20 lines)
- [x] **Light the on-board RGB LED (WS2812B, GPIO27) with `apps/rgb-led-rs`** (2026-10-20. Firmware and
  app built from cfb7f75. The LED lit red -> green -> blue -> white -> rainbow -> off as intended (owner
  checked by eye), and the trace is identical to the host over 978 lines. `spi.bus` index 1 on the C5
  is a bus that routes only the SPI2 MOSI to GPIO27, docs/abi-spec.md §8; no wiring needed)
- [x] **(3) SPI: lcd-demo-rs / life-rs draw on the ILI9341** (the lcd-demo trace matches the host).
  **lcd-demo-rs** (2026-10-20): the picture appears and the trace is identical to the host over
  14,352 lines (docs/verification-report.md §20). **life-rs** (2026-11-25, firmware 4f4ef88): runs
  and draws (owner checked by eye); 54,620 host calls in 40 s, all succeeded. Not compared with the
  host, since life-rs never returns (docs/verification-report.md §53)
- [ ] **(4) I2C: sensor-display-rs / -as read the SHT40 and the whole trace is identical to the host**
- Decided and known so far:
  - **Less RAM than the S3.** The main RAM usable with the esp-hal linker script is 314 KiB.
    The arena is 288 KiB (4 pages + the 32 KiB floor) and the scratch area (8 KiB) sits in
    the region reclaimed from the bootloader (`ram(reclaimed)`). The native stack is
    20,168 B (the S3 gets by with about 17 KB)
  - **No FPU** (RV32IMAC). f32 arithmetic is done in software. Whether the sensor-display
    temperature bar matches the host is checked in (4) (the floating-point item in §1.3)
  - Flashing uses the "UART" Type-C port (CH343, with the auto-download circuit). Booting
    with the native USB port connected may enter download mode as on the S3 (unconfirmed)
  - **Once the firmware has run and read the serial port, `espflash` fails with
    `Failed to connect`** (same symptom as the S3. See the S3 reset item in §1.3). Unplugging
    and replugging USB restores it. Dropping DTR/RTS, `-c esp32c5` and `--before usb-reset`
    did not help. After `espflash reset` the output stops in the middle of the ROM's first
    line; the RESET button boots normally. On 2026-11-25 a pulse on RTS (EN) with DTR held low
    (IO0 high) booted the firmware after `espflash flash --after no-reset` without the button
    (one run, docs/verification-report.md §53)

### 1.3.2 ESP32-P4 support (restarted 2026-10-26. Checked on the M5Stack Tab5)

`ports/esp32p4` is built like `ports/esp32c5`. It is not tied to one board: it reserves only
the chip's own pins, and the bus pins are ones the Tab5 brings out unused (docs/abi-spec.md
§8). It replaces an earlier attempt (branch `worktree-feat-esp32p4`, last commit 9698c38,
2026-09-22) that was dropped, redone from `main`, and deleted on 2026-10-27; the facts below
not marked with a 2026-10 date were measured there and live on only in these notes.

- [x] **(0) Builds, clippy and fmt pass** (2026-10-26; CI has a build job, `esp32p4`)
- [x] **(1) The firmware boots on the Tab5 and announces itself** (2026-10-27, firmware
  146937c, built as e177581 before the rebase merge. The chip is ESP32-P4 rev v1.0, 16 MB
  flash. It prints `wasmicon id esp32p4 ...`; with the slots empty it prints `magic mismatch`
  and parks)
- [x] **(2) `deploy` runs blink-rs from the slot** (2026-10-27. The wiring table `led`=GPIO16 is
  read and the blink-rs trace is identical to the host over 20 lines. No LED was wired, so the
  pin was not watched. Repeated the same day with the review fixes of 322d2b6 (200 MHz,
  `syscall_table_ptr` moved, revision check): boots, 20 lines identical. That firmware was built
  from the uncommitted tree, so it names itself `git=223a80a-dirty` (a pre-merge hash); its
  sources are 322d2b6)
- To resume (paused 2026-10-27 after (2)): flash the firmware with `espflash flash` through the
  Tab5's USB-C, then `wasmicon deploy --board esp32p4 --no-run <app.wasm>` from the app's
  directory, and power-cycle with the button (a reset from espflash lands in download mode).
  Capture UART0 with a CP2102N (GND to M5-Bus pin 1, RXD to pin 14) at 921600 and compare with
  `wasmicon run --trace` through `verify/diff-traces.sh`. (3) needs an ILI9341 on SCK=G5 /
  MOSI=G18 / MISO=G19 / CS=G48 / DC=G47 / RST=G45; (4) an SHT40 on PORT.A
- [ ] **(3) SPI: lcd-demo-rs draws on the ILI9341** and the trace matches the host
- [ ] **(4) I2C: sensor-display-rs / -as read the SHT40 on PORT.A** and the trace matches the host
- [ ] **`apps/env-monitor-rs` on hardware** (apps/env-monitor-rs/README.md): an SHT40 and a
  VEML7700 on one I2C bus, shown through the display. The first app to use I2C and the `tab5`
  display together (the backend's internal I2C is I2C1 on GPIO31/32, the guest's bus I2C0, so
  they do not share a peripheral).
  - [x] **Tab5** (2026-12-14, firmware 0.1.0+local.2ddc3e94 notrace, v0.1.0-2-g9381269): both
    sensors answered over one Grove / STEMMA QT chain (Adafruit 4885 SHT40, 4162 VEML7700)
    with PORT.A's pins swapped (the question below), and the log showed
    `T=21.07C RH=66.06% LUX=51.74`. No trace was taken. The lux value was not compared with
    another meter, so the 0.0672 lx per count the driver derives from the datasheet is
    unchecked
  - [ ] ESP32-S3 and Pico 2 W with an ILI9341
  - [ ] A board trace to replace the synthetic VEML7700 lines of
    `verify/env-monitor-replay.txt` (`wasmicon trace replay`)
- [ ] **`apps/pentafall-rs` and `apps/orbit-defense-rs` on hardware** (their READMEs): two games
  on an Adafruit Mini I2C Gamepad (seesaw at 0x50) on PORT.A, drawn on the Tab5's panel. The host
  runs them on replays written by `verify/gamepad-replay.py`.
  - [x] **Both boot on the Tab5** (2026-12-14, firmware 0.1.0+local.2ddc3e94 notrace,
    v0.1.0-2-g9381269; the firmware on the board before predated `fw` and showed nothing): the
    USB console showed `[info] <app> start`, `display tab5 up` and no `gamepad lost` within 10 s,
    so the pad answered. Nobody watched the screen here; play was not reported
  - [ ] The pad's readings are right: button bits and both ADC channels with the 250 / 500 us
    waits taken from Adafruit_seesaw, at 400 kHz
  - [ ] The stick directions (the code follows Adafruit's guide: X and Y read inverted) and
    the button positions
  - [ ] The frame time on the Tab5: the games aim at 30 frames a second and slow down, not
    skip, when a frame takes longer
  - [ ] A board trace to replace the scripted replays (`wasmicon trace replay`)
- [x] **(5) The Tab5's own display** (2026-10-28): `display-demo-rs` through the `tab5` backend,
  the trace identical to the host mock at 720x1280 (§6, stage 4; docs/verification-report.md
  §28, §29). It uses PSRAM (the frame buffer) and enables no interrupt
- [ ] **(6) The log over the Tab5's own USB-C** (§5-11). Done 2026-12-02
  (docs/verification-report.md §70): the ESP ports write the guest log and the firmware's lines
  to the chip's USB-Serial-JTAG CDC port through its registers (`fifo_console`, never waiting
  for a host) as well as UART0, and `monitor --console` read them on the Tab5's USB-C alone,
  with the trace matching over RTT on the same cable. Espflash flashes through the same USB-C.
  The trap reason, an app running to the end with no host reading, and the packet handling
  added after §70 held on all three boards (docs/verification-report.md §71). Left to check
  on hardware:
  - whether a reset with the cable in still lands in download mode (below; the ESP32-S3 shows
    the same with its `USB-OTG` side in, §1.3); `espflash reset` started the firmware every
    time in §54-§71, while `probe-rs reset` from the download mode does not
  - OUT data from a terminal that types (dropped by `poll`; not typed at)
- [x] **(7) PSRAM as the arena: the `esp32p4-psram` profile** (implemented 2026-10-29, owner
  decisions the same day: its own profile like `esp32s3-psram`, 16 MiB of arena and 240
  pages, a 1 MiB app slot on both P4 profiles). `ports/esp32p4 --features psram` brings
  PSRAM up at boot (hex, 125 MHz, as for the panel), puts the arena at its start and the
  Tab5 frame buffer right after it; it halts with `psram missing or smaller than the
  arena` when less is mapped. The limits are `esp32s3-psram`'s (control depth 256, call
  depth 128, 4096 operand slots, 16 KiB of scratch). Asset reads go straight only into
  internal RAM and through the window into PSRAM, the ESP32-S3 rule of §5-10, kept here
  without an A/B. Run on the Tab5 the same day (docs/verification-report.md §37): a guest
  that grows to 240 pages and checks zeroing and read-back, and `display-demo-rs` with the
  frame buffer after the arena, both trace-identical to the host; the owner saw the picture.
  Open:
  - An asset read into PSRAM on hardware. The DOOM port ran DOOM (a 4.2 MB WAD in the
    assets slot) on this firmware on 2026-11-02 and 2026-11-03 with the trace matching the
    host (docs/verification-report.md §40), which implies the `blob.read` lines and their
    data CRC-32s matched, but the report does not say so; open until the DOOM port confirms
    the count
  - PSRAM speed on the P4 against L2MEM (unmeasured; the S3 numbers of
    docs/verification-report.md §21 do not carry over), the time `instantiate` and
    `memory.grow` take to zero pages in PSRAM (the `memset` of `src/mem.rs`, a word at a
    time on the aligned linear memory), and whether 250 MHz holds for the arena
  - **The `psram` build rewrites the external LDOs at every boot**, display or not:
    esp-hal's PSRAM init programs all of them (`psram_phy_ldo_init`; the values differ from
    ESP-IDF's, docs/verification-report.md §28). The plain build does that only for
    `@display=tab5` (§6-6). A pin powered from one of those LDOs could then behave
    differently on the two firmwares. GPIO, I2C and SPI apps have not been run on the
    `psram` build
  - **The window rule for asset reads rests on an ESP32-S3 reason.** On the S3 the flash
    and PSRAM share one MSPI bus; on the P4 PSRAM has its own controller, so the reason does
    not carry over as is. Whether ESP-IDF stores into PSRAM from a flash read on the P4,
    and an A/B like §5-10's (`read-stats` / `psram-direct-read` exist only in
    `ports/esp32s3`), would settle it
- **Slot layout changed 2026-10-29.** The app slot of both P4 profiles grew from 64 KiB to
  1 MiB, so the config slot moved to `0x200000` and the assets slot to `0x201000`. A config
  or assets slot written under the old layout is not found any more; `deploy` the app again
  and rewrite the assets with `assets write`. Nothing detects a mix of the two layouts,
  since the app slot's start and format did not change:
  - New firmware, app slot not rewritten: the old app passes its CRC and runs with no
    wiring table and no display entry (`roles none`)
  - Old firmware, new CLI: since `deploy` writes only the sectors that hold the app
    (docs/app-workflow.md §3.9), **the old config slot at `0x110000` is no longer erased**:
    the old firmware runs the new app with whatever table an earlier deploy left there,
    which can drive another app's pins. `assets write` lands at `0x201000`, where the old
    firmware does not look. Flash the new firmware first (owner question in §5, the
    deploy-to-flash item)
  - The cost of the single layout (owner decision, as on the ESP32-S3): every `deploy` to
    either P4 firmware erased and wrote 1 MiB + 4 KiB instead of 68 KiB until `deploy`
    wrote only the needed sectors (docs/verification-report.md §50), and the plain
    firmware's assets slot is 960 KiB smaller although its 300 KiB arena cannot use the
    larger app slot
- **Silicon before v3.0.** The Tab5 has an ESP32-P4 v1.0 (ROM `esp32p4-eco2-20240710`);
  esp-hal 1.2.2, esp-rom-sys 0.1.5 and esp-sync 0.3.0 assume v3.x (ECO5). The workarounds below
  are each to be deleted once upstream lets the build pick the revision (no upstream report yet).
  The image is for pre-v3 silicon only: espflash writes a maximum revision of v1.99 into the
  header, so the bootloader refuses a v3.x chip, and `main` halts with the reason if one gets
  that far:
  - `ESP_HAL_CONFIG_MIN_CHIP_REVISION = "100"` in `.cargo/config.toml`. Without it the
    second-stage bootloader refuses the image (`chip revision check failed. Required >= v3.0`)
  - `vendor/esp-sync` drops the `mintthresh` (CSR 0x347) write, an illegal instruction on v1.0
    that made `esp_hal::init` reset forever (its README). `build.rs` fails the build if
    `Cargo.lock` takes esp-sync from crates.io (a `[patch]` that stops matching is only a warning)
  - **Constraint: no interrupts.** esp-hal 1.2.2 reads and writes the same CSR in its CLIC code
    (`interrupt/riscv/clic.rs`, `mintthresh`), which the interrupt handler and runlevel changes
    run. The firmware enables no interrupt today, so it is never reached; enabling one (an async
    driver, a GPIO interrupt, a timer) would fault on v1.0 the same way
  - **CPU clock 200 MHz**, not `CpuClock::max()` (400 MHz, the v3.x maximum). ESP-IDF caps
    pre-v3 silicon at 360 MHz unless the chips passed extra qualification, and esp-hal has no
    360 MHz preset
  - `pre-v3.x` reads the pre-ECO5 ROM function tables and points `memcpy` / `memmove` /
    `memset` / `memcmp` at `src/mem.rs`. With the ECO5 tables `__ashldi3` was off by 12 bytes
    and LEB128 decoding returned wrong values without crashing. Checked on the linked ELF
    (2026-10-26): all 533 ROM symbols that the pre-ECO5 tables define carry the pre-ECO5
    address. Eight names are defined only by the ECO5 tables or `rom/additional.ld`; the
    linker's `--trace-symbol` shows the firmware references just one, `syscall_table_ptr`,
    which `esp_hal::init` writes once. `pre-v3.x` moves it (and `_global_impure_ptr`) from the
    ECO5 0x4FFBFFE4, inside the non-RAM top on v1.0, to 0x4FF3FFE4, the address in ESP-IDF
    v5.5.3 `esp32p4.rom.libc.ld`. The same ESP-IDF tables give `memset` one address for both
    revisions, so the ROM `mem*` functions may be fine after all: the earlier attempt blamed
    them for a corruption that matches the stack problem below. `src/mem.rs` (byte-wise
    `memmove` / `memcmp`, slow) could go back to the ROM once that is checked on hardware
  - `pre-v3.x` lowers the stack top to 0x4FFA0000. L2 memory from there up is cache, not RAM, on
    the v1.0 chip, and a stack there lost its contents once `instantiate` evicted the cache
    (measured: a value at 0x4FF9E000 survives an eviction, one at 0x4FFA0000 does not).
    For the same reason nothing goes in `ram(reclaimed)` (it starts at 0x4FFADFC0)
- **RAM.** The link puts the statics at 0x4FF40000 (esp-hal's default 256 KB L2 cache) and
  `.bss` ends near 0x4FF8ECA0 with the 300 KiB arena, so the native stack gets about 70 KiB.
  `ESP_HAL_CONFIG_ENSURE_MAIN_STACK_MINIMUM = "32768"` makes the link fail below 32 KiB.
  The `psram` build has no static arena: `.bss` ends near 0x4FF46784 (2026-10-29), so the
  stack gets about 358 KiB.
  The usable top (0x4FFA0000) was measured on one Tab5; another revision may differ.
  The firmware image is 140,192 B (`espflash save-image`, 2026-10-26), far below the app
  slot at 1 MiB
- **Trace capture on the Tab5.** UART0 (GPIO37 = TX) reaches only M5-Bus pin 14 (GND on pin 1);
  a 3.3 V USB serial adapter takes it at 921600 8N1 (115200 before 2026-11-23). Pin 12 next to it is 3V3. The Tab5's own
  USB-C gave no output through USB-Serial-JTAG or USB-OTG in the earlier attempt, the port
  dropped before PR #10. The record does not say whether that firmware wrote to either; the
  firmware since 2026-12-02 writes the log and its own lines to USB-Serial-JTAG as well, and
  the trace to RTT over the same USB-C (item (6) above). On macOS, set the baud rate on the open descriptor: closing a `cu.*` device
  resets termios to 9600
- **Reset on the Tab5.** With the USB-C cable plugged into a PC, a reset from espflash always
  lands in download mode (`boot:0x204 DOWNLOAD`). The power button (double press off, single
  press on) boots normally
- **The first boot after power-on fails in the second-stage bootloader** (2026-10-27, seen on
  every power-on). The bootloader espflash 4.5 bundles (ESP-IDF v5.5.3) takes an instruction
  access fault at 0x4FF2A200, inside its own code loaded at 0x4FF29ED0, before printing
  anything (or prints nothing and is reset); the watchdog resets the chip
  (`rst:0x7 HP_SYS_HP_WDT_RESET`) and the second run boots the firmware. The firmware is not
  involved yet at that point. Not investigated: a bootloader built for pre-v3 silicon may
  avoid it
- **The Tab5's own MIPI-DSI screen** is reached through the device layer, not the HAL
  (§6, §6-6). Item (3) above still checks the external ILI9341 through the HAL
- **Owner questions:**
  - Which of GPIO53/54 is SDA on PORT.A. The Tab5 pin map gives only the colors (yellow = G53,
    white = G54); the port follows the usual M5Stack order (white = SDA), but a second-hand
    source says the opposite. **Settled on hardware 2026-12-14: SDA = GPIO53, SCL = GPIO54**,
    the opposite of the firmware's default. `apps/env-monitor-rs` read an SHT40 and a VEML7700
    on PORT.A only with `[board.esp32p4.i2c.0] sda = 53 / scl = 54`; with the default both
    answered `nack`. Left to the owner: whether to swap the default in
    `ports/common/src/profile.rs` (`ESP32P4`), which every Tab5 I2C app would then get
  - The Tab5 wires many pins to its own parts (GPIO8..=15 the ESP32-C6, 31/32 the internal I2C
    that also controls power, 39..=44 the SD card, 22 the backlight, among others). They are
    not reserved, so a wrong wiring table can fight them. Reserve them in a Tab5 profile, or
    leave the chip-level profile as it is?
  - The internal I2C carries a PI4IOE5V6408 at 0x44, the SHT31 default. The SHT40 (0x44) on
    PORT.A is on another bus, so it does not collide

### 1.3.3 Waveshare ESP32-S3-Touch-LCD-2 (started 2026-11-16, for the DOOM port)

`ports/esp32s3` with the `lcd2` feature, profile `esp32s3-lcd2` (docs/app-workflow.md §4.7):
the `psram` build with SPI2 on the board's panel pins and the `st7789` display driver
(docs/device-layer.md §5.3). Pins come from Waveshare's V2 schematic
(`ESP32-S3-Touch-LCD-2_V2.pdf`) and agree with a third-party LovyanGFX configuration for the
board; docs/abi-spec.md §8. Owner decisions (2026-11-16): a feature and a profile of its own,
not pins in the config slot; `st7789` as a driver name sharing `ili9341.rs`, config slot
format version 5; GPIO0 and GPIO41 reserved, GPIO41 held high at boot. DOOM ran on the
board on 2026-11-16 (docs/verification-report.md §41).

- [x] **(1) The firmware boots and prints on UART0** (GPIO43/44 on the header, through a
  CP2102N; flashing goes through the native USB)
- [x] **(2) The panel shows the right colors the right way round** (by eye): INVON and
  MADCTL 0x60 for rotation 90 hold
- [x] **(3) DOOM runs: `trace diff` against the host trace matches** (4,244 lines), and the
  frame times equal the Freenove board's within 0.05 ms per 35-frame window
- [ ] **(4) `espflash reset` over the native USB leaves the chip in download mode**
  (`rst:0x15 (USB_UART_CHIP_RESET),boot:0x0`), 2 of 2 tries; the RST button boots it. So a
  run needs one RST press after `deploy --no-run`. **Not reproduced on 2026-11-30**
  (docs/verification-report.md §79): with the owner watching the panel, `espflash reset`
  with `--before usb-reset` and with `--before default-reset` both restarted the app, and
  `deploy` (no `--no-run`) started display-demo-rs without a button. Opening and closing
  the port does nothing. What did go wrong that day: an `espflash` stopped by a signal
  can stay inside the USB driver (state `U` or `E`) holding the port, and every later
  `espflash` then hangs on connect until the cable is replugged. Never stop `espflash`
  with a signal on this board. Four earlier readings of "download mode" that day were
  not checked against the panel and are not explained; the 2026-11-16 ROM line is not
  explained either. Left open until a run with the ROM output read shows it again or
  not
- The flash is 16 MB (`espflash board-info`); the profile keeps the Freenove board's 8 MiB
  layout
- Not known yet:
  - Which revision the board is. A V1 board may be wired differently
  - Whether R16 (the panel's reset to GPIO0) is fitted. The driver does not use a reset
    GPIO in either case
  - Not done: touch (CST816D on I2C at GPIO48/47, interrupt GPIO46), the panel at 40 MHz
    (LovyanGFX writes at 40 MHz; the backend runs at 16 MHz), the trace over
    USB-Serial-JTAG

### 1.4 What to suspect first on hardware

**RP2350 and ESP32-S3 are verified on hardware** (both on 2026-09-26). `lcd-demo-rs` ran on the
Pico 2 W and the Freenove ESP32-S3-WROOM board, the host call trace is identical to the host port
(14,352 lines on both, including 3,272 `spi.write` CRC-32 values), and a picture appeared
(docs/verification-report.md §6, §7). Of the concerns below, **those about GPIO / SPI
register settings** are resolved on RP2350 / ESP32-S3 (the `ARENA` and native stack items
are not resolved; they are still valid warnings). But **the ESP32-S3 actually hit "the trace
is identical yet the pins do not move"** (`out_sel`, below), so **a matching trace alone is
no proof that GPIO works**. **RP2040 remains unobserved** (not evaluated, 2026-10-07). If it
comes back, expect "blink does not light" as the first outcome.

- RP2040: SIO / IO_BANK0 / PADS_BANK0 (FUNCSEL=5)
- RP2350: the same registers. In addition, **the reset value of `ISO` (the isolation latch) in PADS_BANK0 is 1**.
  If it is not cleared the pad stays isolated: the registers read correctly but the GPIO does nothing.
  `gpio_configure` does `iso().clear_bit()` on every write to PADS (`write()` starts from the reset
  value, so leaving it out re-isolates the pad)
- ESP32-S3: GPIO / IO_MUX (MCU_SEL=1, GPIO matrix **out_sel=256**).
  **This was hit on hardware on 2026-09-26.** `out_sel` was set to 128 (the value for the
  RISC-V parts such as C3 / C6; ESP32 / S2 / S3 use 256), so `GPIO_OUT` / `GPIO_ENABLE`
  read back correctly but no pin moved at all. The symptom: the host call trace was
  identical to the host over 14,352 lines while the ILI9341 stayed white.
  docs/verification-report.md §7
- ESP32-S3: SPI2 is left to the `esp-hal` driver, so the port holds no signal numbers of its own.
  A mix-up like the one above cannot happen there
- **I2C worked on the first try on both ESP32-S3 and RP2350 on 2026-10-05**
  (docs/verification-report.md §11). Kept for when it is ported to RP2040 or the wiring
  changes. The first expected failure is "`i2c.bus.open` succeeds but `write` returns
  `nack`". Check in this order:
  1. **External pull-ups** (§1.1). Without them SDA/SCL cannot return high and the
     address is never ACKed. The internal pull-ups alone are too weak
  2. **Address** (§1.1). SHT4x addresses vary by suffix. On `nack`, look here first.
     A different variant means fixing three places
  3. **SDA / SCL swapped**. `open` still succeeds when they are swapped
  4. RP2350 only: **`ISO` in PADS**. The same pitfall as GPIO / SPI; `i2c_open` clears it
     together with `pue`. If the registers read correctly but there is no waveform, look here
  5. ESP32-S3 only: the `esp-hal` driver owns the GPIO matrix signal numbers, so a mix-up
     like the `out_sel` one in docs/verification-report.md §7 cannot happen
  - **A `timeout` means the bus is held** (SCL stuck low). rp2350 gives up after 25 ms per
    byte of TIMER0 wall time. It never stops silently, so the last trace line shows the reason

- ESP32-S3: **the native stack is what is left of `ARENA`**. The `esp-hal` linker script
  puts `.stack` in the remainder of dram_seg, so with `ARENA` at 300 KB only 17.4 KiB is
  left (right after `.bss` at 315,496 B, up to the end of dram_seg at 0x3FCDB700). The
  interpreter keeps call frames in an array inside the arena and does not recurse natively,
  but growing `ARENA` shrinks this. An overflow enters the panic handler (which cannot
  report a reason) and stops silently, so suspect this when "the trace stops midway and
  nothing follows"
  - **`esp-storage` no longer takes 4 KiB of it** (2026-12-01): `read` put a 4096-byte
    sector buffer on the stack on every call, and `read_nor` keeps one in its frame even
    when unused. Every flash read now goes through the port's `read_flash` and
    `esp_storage::ll::spiflash_read` (docs/decisions.md A-17). The measured peak is
    6,560 B with the UART0 trace and 9,968 B with `trace-rtt` (docs/verification-report.md
    §62); `stack-stats` and `verify/stack-peak.sh` measure it again after a change
  - **The validation scratch moved to `dram2`** (2026-12-02, with the guest UART): the
    receive path's esp-hal code and statics took 316 B of main RAM and left 16,928 B, under
    the 17,000 B floor, so `SCRATCH` (8 KiB) went to `.dram2_uninit` as on the ESP32-C5
    (docs/decisions.md A-17). The default build's stack is 25,120 B (17,244 B before)

---

## 2. Decisions that need no hardware

- [x] **Pin the toolchain?** -> **Pinned to 1.99.0** (owner decision 2026-10-08; the same stable version CI was passing on). The four `rust-toolchain.toml` files (root / `apps` / `ports/rp2040` / `ports/rp2350`) are raised together. The CI runner is pinned to `ubuntu-24.04` and the actions were raised to the v5 releases that run on Node.js 24. **With 1.99.0 the bytes of `lcd_demo_rs.wasm` change** (`fc470947...` -> `84d6de0f...`, same size 4,088 B), but the host trace is identical to the 1.97.1 build over 14,352 lines (the recorded traces stay valid. docs/verification-report.md §5.1). The original record follows: `rust-toolchain.toml` had `channel = "stable"`, floating. A new clippy lint or a change in rustfmt output makes CI fail out of nowhere (the very first CI run did exactly that: 1.97.1 locally / 1.98.0 in CI). The "generated files diff zero" check in particular depends on rustfmt output, so it passes locally and fails in CI. Pinning means manual version bumps
- [ ] **State the external pull-up on `lcd-rst` in the docs/abi-spec.md §8 table?**
      `pin.drop` returns the pin to input with no pull, as docs/abi-spec.md §5.2 says, so **the LCD `RESET`
      floats once the demo finishes drawing**. If the module has no pull-up, the panel
      resets and the screen goes white (observed on ESP32-S3 hardware on 2026-09-26.
      docs/verification-report.md §7 "Cause 3")
      - **Not a bug; a consequence of docs/abi-spec.md §5.2.** The idle level of a line is for the external
        circuit to decide
      - **Whether it happens depends on the board** (measured 2026-09-26). With the same
        module the ESP32-S3 goes white and **the Pico 2 W keeps the picture**. The mechanism
        is the same in both ports (the pin returns to high impedance); whether the floating
        line crosses the panel's threshold depends on pad leakage and capacitance. **It is
        not a difference in port code**
      - In practice a 10 kΩ pull-up on `RESET` is enough. **Confirmed on ESP32-S3 hardware
        on 2026-09-26** (the picture stayed with the shipping configuration). **Zero code
        changes, and neither the `.wasm` hash nor the recorded traces move**, so this is the
        preferred option. That the Pico 2 W kept the picture without a pull-up is an
        observation, not a guarantee, so "add it on both boards" is the safe side
      - **Leaving handles unreleased in the guest does not avoid it either.** docs/abi-spec.md §5.2 also
        says "when `run` returns, the host drops all remaining handles", so the release
        always happens. Only an external pull-up or a change to docs/abi-spec.md §5.2 would help
      - Changing docs/abi-spec.md §5.2 (drop no longer returns the pin to input) is **an ABI change**, so it
        is recorded here instead of implemented (docs/decisions.md D-03)
      - Deciding "whether the picture survives after `run()` returns is not part of the
        spec" and only recording it would also be consistent. The current text guarantees
        it nowhere
- [ ] **Align the "drop -> log" order in docs/abi-spec.md §6.6 with the implementation?**
      (2026-10-04). The implementation **prints the reason first, then cleans up**. The
      cleanup can wait without bound (the `BSY` wait in `spi_close`, etc. §2.1), so doing it
      first means that when a peripheral hangs the firmware stops silently with no reason
      printed, breaking "log and halt" (docs/decisions.md A-04)
      - The only observable difference is whether the reason is printed; the handles are
        released in either order. The ABI (import names, signatures, error codes) is not
        touched
      - Whether to fix the docs/abi-spec.md §6.6 text or revert the implementation to the text is the owner's
        call
- [ ] **Make open questions 2-5 of docs/abi-spec.md §10 final?** All are implemented with their defaults and work
  - #2 behavior during `sleep-ms` -> left to each port's HAL (implemented)
  - #3 behavior after a trap -> log and halt, no restart (implemented)
  - #4 UTF-8 validation of `log` -> none (implemented)
  - #5 keep `spi.transfer` in v0.1 -> kept (implemented)
- [ ] **JIT tier: should a native ESP32-S3 tier be chosen per function?** (2026-11-16),
      recorded with the item in §4: whole-DOOM native code does not fit internal SRAM

### 2.1 Open questions from the SPI implementation (`/code-review xhigh` findings, 2026-09-26)

All of these came up when SPI was added to `ports/rp2350`. **1 and 2 concern the error
status of imports, so they are ABI changes** (docs/decisions.md D-03). They are recorded
here instead of implemented.

- [ ] **Align the failure conditions of `spi.bus.open` across all ports?** `ports/rp2350`
      returns `invalid-argument` for `frequency-hz == 0` and `unsupported` for `index == 1`,
      but the `ports/host` mock succeeds on both and `ports/common` does not check the
      frequency. **The same `.wasm` produces different traces on host and hardware**, which
      conflicts with "the same binary produces the same trace on both boards"
      (docs/decisions.md D-10). Neither `lcd-demo-rs` nor `sensor-display` hits it, but any
      app that does will mismatch
      - If aligned, the check belongs in `ports/common` (every port gets the same verdict)
      - `wit/spi.wit` says "frequency-hz is rounded to the nearest value the host supports"
        and does not define 0 as a failure. `docs/abi-spec.md` only makes zero-length
        transfers `invalid-argument`. **Which way to go is the owner's decision**
      - `ports/esp32s3` got the same verdicts as rp2350 (`index != 0` -> `unsupported`,
        `frequency-hz == 0` -> `invalid-argument`). **Only requests below the minimum are
        not aligned**: rp2350 clamps to the slowest divider and succeeds, esp32s3 returns
        `unsupported` because `esp-hal` rejects out-of-range values (below 78.125 kHz at
        APB 80 MHz). Neither demo hits it
      - **I2C has the same kind of discrepancy** (found when it was implemented on
        2026-10-04). Both ports return `unsupported` for `i2c.bus.open` with `index != 0`
        and `invalid-argument` for addresses outside 7 bits and zero-length transfers, but
        **the `ports/host` mock checks none of them**. SHT4x uses only index 0 / 0x44, so it
        is not hit; aligning it means putting the checks in `ports/common`, as for SPI
        - Zero length never actually arrives, because `ports/common` rejects it first. Both
          ports still reject it explicitly because `esp-hal`'s `transaction_impl` **drops an
          empty read from the transfer** (left alone it returns `Ok(0)` and mismatches rp2350)
        - Timeouts **use the same budget on both ports** (25 ms per byte). esp32s3 sets
          `SoftwareTimeout::PerByte` explicitly. `Config::default()` is
          `SoftwareTimeout::None`, which leaves only the FSM hardware timeout (about 0.2 s),
          an order of magnitude off
- [ ] **Bound the SPI wait loops?** In `ports/rp2350`, the `BSY` wait in `spi_drain`, the
      RESETS completion wait, and the `TNF` / `RNE` waits in `spi_write` / `spi_transfer`
      all spin without bound. If the clock stops or the peripheral hangs, the firmware stops
      silently with the last trace line on the UART. That is exactly the failure mode
      `ports/rp2350/src/main.rs` and §1.4 promise to make diagnosable
      - `types.error-code` already has `timeout`, so the type is sufficient. But **a state
        that never returned before would start returning**, which is an ABI change
- [ ] **Deduplicate the guest `ili9341.rs`?** `apps/sensor-display-rs` and
      `apps/lcd-demo-rs` each have a copy. **Since 2026-10-05 `draw_text` differs**
      (only `sensor-display` has a scale factor; `lcd-demo-rs` is frozen to protect the
      recorded traces). The bounds check, init sequence and `fill_rect` are still identical.
      The split is intentional, but **behavior did diverge once**: the u16 wrap-around bug in
      the bounds check was fixed only on the `lcd-demo-rs` side in `321fe3d`, and the two
      behaved differently for a while (both the Rust and AS `sensor-display` were fixed and
      realigned on 2026-09-28)
      - Extracting a shared crate means making the font table a parameter. The `apps/`
        workspace gets one more member
      - If they stay separate, write in `apps/README.md` that fixing one means checking the
        other (three places including the AS version)
### 2.2 Open questions from the guest bounds check (`/code-review` findings, 2026-09-28)

These came up when the u16 wrap-around in `apps/sensor-display-*` was fixed. **None touch the ABI.**

- [ ] **Run the guest unit tests in CI?** (2026-09-28). Unit tests for `in_bounds` were
      added to `apps/sensor-display-rs` and `apps/lcd-demo-rs`, and on 2026-09-29 the
      `sht4x` conversion (CRC / temperature / humidity clamps) too, but **neither runs in
      CI**. `apps/.cargo/config.toml` pins wasm32, so they only run with the host triple
      given explicitly:

      ```
      (cd apps && cargo test --target "$(rustc -vV | sed -n 's/^host: //p')")
      ```

      - **Only the humidity clamp reaches CI by another route** (2026-10-01). The host test
        `sensor_display_agrees_at_humidity_clamp_bounds` cross-checks the Rust and AS
        versions on a synthetic response that hits the bounds, so that one runs in CI. It is
        also **the only clamp check on the AS side**. But it is **only a partial
        mitigation; the item itself is unresolved** (`in_bounds` and most of the `sht4x`
        conversion are still outside CI)
      - Locally (macOS / aarch64) both debug and release pass, and reverting `in_bounds` to
        the wrapping version was confirmed to fail. **Whether undefined `extern "C"`
        symbols link on Linux is unconfirmed**, so add it to the `guest` job
        (`ubuntu-latest`) only after one trial run in CI. In the job, use the portable form
        above or `x86_64-unknown-linux-gnu` (hard-coding `aarch64-apple-darwin` fails in CI
        for lack of std)
      - **`clashing_extern_declarations` must be fixed first** (item below). The `guest` job
        stops on `-D warnings`
- [x] **Fix the `clashing_extern_declarations` warnings from the generated `bindings/rust`?**
      Done 2026-12-06: on a host target every import gets a symbol of its own
      (`wasmicon_<iface>_<fn>`, `tools/wasmicon-gen/src/emit.rs`), needed anyway once
      `console.write` / `read` would have been libc's `write` / `read`
      `i2c` and `spi` declare `[static]bus.open` / `[method]bus.write` with different
      signatures and tell them apart through `#[link(wasm_import_module = ...)]`. The lint
      looks at the attribute on wasm32 but **not on host targets**, so building the guest
      for the host shows two warnings (first seen on 2026-09-28 when the unit tests were
      added)
      - The fix belongs in `tools/wasmicon-gen`. Generated files are not edited by hand
        (`wit/AGENTS.md`)
      - Until fixed, the CI item above cannot pass `-D warnings`
- [ ] **The call sites of the bounds check are not locked in** (2026-09-28). The unit tests
      added only check `in_bounds` / `inBounds`, so **reverting a call site to the wrapping
      expression goes unnoticed** (reverting both `fill_rect` and `draw_text` makes
      `in_bounds` dead code and clippy fails, but reverting one passes. The AS side has not
      even that safety net)
      - Locking them in for real needs a test that hits `fill_rect` / `draw_text` with
        hostile coordinates. The guest exports only `run`, so calling them from the host
        means adding exports, and **the `lcd_demo_rs.wasm` hash changes, forcing a re-record
        of the traces**
      - **The AS side has no unit tests** (this repo has no AS test infrastructure). It is
        the side where `noAssert: true` removes the bounds checks, so the riskier side is
        the untested one

---

## 3. Known limits (not a problem today)

Written down for when a fix becomes necessary.

- **`spi.transfer` and `i2c.write-read` are limited to 128 bytes** (`SCRATCH` in `ports/common`). Source and destination are both in guest memory and may overlap, so the source is copied once. Beyond the limit: `unsupported`. Enough for the v0.1 uses (6 bytes for the SHT4x, the ILI9341 ID read)
- **`draw_text` takes up to 40 characters** (apps/README.md §2; the `lcd-demo-rs` copy takes 12). Beyond that it returns failure without drawing
- **`fill_rect` raises `dc` again on every row.** Within one CS-low transaction `dc` only needs to go high once after RAMWR, so every raise after the first is a wasted host call.
  In `lcd-demo-rs` about 2,659 of the 7,176 calls are these, and they nearly double the run
  time of a tracing build. **Fixing it changes the trace**, so the 14,352-line figure
  recorded in docs/verification-report.md §6 and `README.md` would have to be re-recorded
  (the send procedure in apps/README.md §2 itself does not change)
- **The text format of Wasm is not read**. The 538 `(module quote ...)` cases in the spec tests are skipped for this reason (the runner prints the breakdown of the 548 skips at run time)
- **No linking of multiple modules**. `linking.wast` / `imports.wast` and the like are out of scope
- **An ESP32-S3 config slot that names GPIO19/20 is refused whole by the current firmware.** The S3
  reserves its USB-Serial-JTAG pads since docs/abi-spec.md §8 lists them; the config slot format stays
  version 6. A table an older CLI wrote with a role, bus pin, display or touch pin on 19 or 20 fails
  `roles::parse_body` at boot, and `Limits::settle` falls back to `Wiring::EMPTY` (no roles, default bus
  pins). Such a board needs its app deployed again with the new CLI, which refuses those pins. No users
  have such a table today
- **A Rust guest that uses `core::fmt` fails a strict MVP validator.** The precompiled `core` of the
  sysroot is built with `reference-types`, so its `call_indirect`s carry a table index padded to five
  bytes (docs/abi-spec.md §6.1). The runtime reads it as LEB128 and runs the app; `wasm-tools validate`
  without `reference-types` rejects it. `apps/crates-rs` is the one sample that formats, and its test
  validates with `reference-types` added. Removing it from the binary needs `-Zbuild-std` (nightly)
- **`panic` reasons cannot reach the serial port on hardware**. The board owns the serial port and the panic handler cannot reach it. Runtime failures are caught and printed by `main`, so only bugs in the port itself end up here

---

## 4. Possible future work (post-MVP)

Items on the roadmap in docs/design-notes.md §6 that are outside v0.1.

- AoT compilation (`wasmicon_compiler`)
- **JIT tier, chosen per app** (docs/decisions.md A-14; owner request 2026-11-16: the runtime
  stays an interpreter and an app that needs speed opts in). Branch `feat/jit`
    - [x] **Portable backend** (`runtime/src/jit/`). The module is compiled once, after
      validation, into a register-style code in the arena: operands are frame slots fixed
      at compile time, `local.get` and constants are lazy, `local.set` retargets the
      instruction before it, branch targets and immediates are resolved, i32 operations
      with a constant and compare-and-branch have fused forms. The spec testsuite, every
      app's trace and picture, and the wasmtime differential run in both tiers and agree.
      bench-rs on the host (Apple silicon), interpreter -> JIT: loop 96.7 -> 34.1 ms,
      fib 11.1 -> 3.8 ms, sieve 32.8 -> 13.2 ms, life 12.3 -> 6.2 ms. The code is about
      1.6x the module (bench-rs: 4,781 B -> 7,716 B)
    - [x] **The flag**: `[runtime] jit` in `wasmicon.toml`; `run --jit` / `--no-jit`; `check`
      compiles in each board's arena and prints the code size; `deploy` and `pack` (also
      `pack --jit` / `--no-jit`) set bit 0 of the app slot header's flags
      (docs/app-workflow.md §3.4). Chosen by the owner on 2026-11-30 over a `@jit` line in
      a new config slot version, which an older firmware would refuse with every role in it
    - [x] **The `jit` feature** (owner, 2026-11-30): off by default in every port, so an
      interpreter-only firmware leaves the tier out. Release text with and without it:
      rp2350 168,792 -> 203,620 B, esp32s3 186,443 -> 217,943 B. Without it, an app that
      asks for the JIT prints `the app asks for the jit, this firmware has none;
      interpreting` and runs; the identity line has ` jit` right after `trace=` when the
      tier is in. CI runs clippy on every port it builds with and without the feature, on
      the core without it, and the tier's choice test without it (`cargo test -p
      wasmicon-port`); the ESP32-S3 is checked locally both ways
    - [ ] **Getting a JIT firmware from the CLI** (owner, 2026-11-30): waits for the
      firmware manager (adopted 2026-11-30; docs/firmware-manager.md, §8-11), which
      downloads release builds and builds local ones, with `jit` as one more build axis; `deploy` does not build or flash a
      firmware itself. Nothing reads the board's firmware before flashing yet, so (owner,
      2026-11-30) `deploy` and `pack` print the board's build command, and `deploy
      --monitor` fails, with the same command, when the boot log has `this firmware has
      none`. Once the firmware manager reads the firmware in the flasher session
      (docs/firmware-manager.md §6), `deploy` should stop before writing instead
    - [x] **ESP32-S3 numbers** (2026-11-18, trace off, no PSRAM, bench-rs twice each; the
      two rounds differ by under 0.1%). Measured on this branch while the flag still went
      in the config slot; the compiler and executor have not changed since. Interpreter ->
      JIT, round 1: loop 7.046 -> 1.654 s (4.3x), fib 0.826 -> 0.280 s (2.9x), sieve
      2.238 -> 0.590 s (3.8x), life 0.874 -> 0.340 s (2.6x), `time.now-us` 10.86 -> 5.58
      µs, `gpio.write` 9.82 -> 5.19 µs, `spi.write` 1 B 14.84 -> 10.23 µs / 98 B 74.22 ->
      65.02 µs per call. The interpreted numbers match the earlier O3 baseline below (loop
      6.983 s), so the JIT branch costs the interpreter nothing measurable. The log lines
      are the same in both runs except the times; the trace itself was not compared on
      the board (trace-off build). The slot header flag has not run on a board yet
    - [ ] **Pico 2 W numbers and the DOOM port's frame time** with `[runtime] jit = true`.
      Not run yet
    - [ ] **Further portable gains, measured first**: the memory path (`load_at` through
      `Option<Memory>` on every access), i64 fused forms, `select` and `br_table` with
      constant operands, and a direct `call` that still looks up the callee's type, its
      `FuncInfo` and its entry on every call although all three are known at compile
      time (from the review of PR #28)
    - [ ] **Left from the review of PR #28** (2026-11-30; the bugs it found are fixed:
      `local.set` of a local onto itself, bulk memory bounds on 32-bit boards, scratch
      that the validator and the compiler added up):
        - `jit::exec` repeats the interpreter's `call_indirect` type check, host call and
          `trunc_sat`. Bulk memory is shared now (`interp::memory_init` and the like);
          moving the rest into shared helpers keeps a fix from reaching one tier only
        - `deploy` compiles a JIT app once more after `check::judge`, which leaves
          `Verdict::jit` to `check`: one `instantiate_tier` filling the verdict would do
        - The JIT's `Frame::func` holds the callee, the interpreter's the caller. Nothing
          reads it in the JIT today; a backtrace built from the frames would be off by one
    - [ ] **Native backend for the ESP32-S3 (Xtensa LX7)**, to make DOOM fast. Constraints
      found before designing it:
        - Generated code has to run from internal SRAM: it is written through the data bus
          address and executed through the instruction bus alias of the same SRAM. Internal
          SRAM is a few hundred KB, shared with the firmware, so whole-DOOM native code
          will not fit; executing from PSRAM needs its pages mapped into the instruction
          bus through the MMU (ESP-IDF does this for `SPIRAM_FETCH_INSTRUCTIONS`), which
          esp-hal does not offer. Unverified
        - So the native tier is likely hot-function selective, which the app-level flag
          does not express. **Owner (§2): whether a per-function choice is wanted** (a list
          in `wasmicon.toml`, or a profile-guided pick) or the native tier should take
          whatever fits in a fixed IRAM budget
        - Native code is `unsafe` (a function pointer into generated code) and needs the
          instruction cache synchronized after writing. The trace equality of D-10 stays the
          acceptance test
- Dynamic loading over HTTP -> **entered the design in §5** (`docs/app-workflow.md`)
- Full adoption of the Component Model (resource types / async / component binary)
- Interpreter optimization. It is still a plain `match` loop. The goal of drawing ILI9341
  text on the RP2040 within one second has not been measured
    - **Speed was measured for the first time on 2026-10-05** (`spike/` in the separate
      repository `wasmicon-doom`, C guest, no trace; the full numbers are in its README).
      In an integer loop it is **about 90 cycles per Wasm instruction**, nearly the same on
      RP2350 (150 MHz) and ESP32-S3 (240 MHz) (about 4 ns per instruction on the host)
    - **One host call is expensive** (2026-10-11, the measurement mode of `apps/life-rs`,
      `--features bench`. Pico 2 W at 150 MHz, trace=off). Drawing the game of life takes
      14 host calls per cell and **950 µs per cell**, with 93% of the time in drawing.
      Raising SPI from 16 to 48 MHz saves only 4% (the transfer is about 60 µs per cell),
      so **the remaining ~890 µs is about 63 µs (about 9,500 cycles) per host call**. The
      breakdown is unmeasured (time in the binding's Wasm, the import path, or waiting in
      the port). Found along the way: `Hal::call` in `ports/common` **builds the trace
      strings and the `spi.write` CRC-32 on every call even with trace off** (a few percent
      expected)
    - **Benchmark app `apps/bench-rs`** (2026-10-11). The same `.wasm` runs on host and
      hardware and logs the time of an integer loop / fib / sieve / game-of-life computation /
      four kinds of host call. Baseline on the Pico 2 W (150 MHz, trace=off), per call:
      `time.now-us` 18.7 µs, `gpio.write` 21.3 µs, `spi.write` 1 B 55.0 µs / 98 B 175.8 µs,
      integer loop 12.7 µs per iteration (140x the host)
    - [x] **No formatting when trace is off** (2026-10-11). `Buf::off`, plus an `is_on` check
      before the CRC-32 and the hex dump. In the host profile 22% of the time was CRC-32.
      On hardware `spi.write` 1 B 55.0 -> 31.8 µs, 98 B 175.8 -> 106.8 µs, `gpio.write`
      21.3 -> 19.1 µs. The trace content when tracing is unchanged
    - **Instruction cache misses were not the bottleneck** (2026-10-11, experiment only, not
      merged). Placing the hot functions (the interp loop, arithmetic, LEB128, calls,
      `Hal::call`, RP2350 gpio / spi) in SRAM shrinks computation by only 6-8% and
      `spi.write` 1 B by 26%. Too little for the per-board linker directives and
      `unsafe(link_section)` it needs, so it was dropped. **About 100 cycles per instruction
      is the nature of the interpreter itself**
    - [x] **`opt-level = 3` for the whole firmware** (2026-10-11, `[profile.release]` of the
      three ports). On the Pico 2 W, z -> 3 is 16-35% faster on computation and 7-37% on
      host calls. The firmware grows from 71 to 116 KB (flash has plenty of room). **A
      per-package override that sets only the runtime to 3 had no effect** (the final
      optimization of fat LTO runs at the firmware's z. Combined with the LEB128 shortcut it
      even made the game of life 36% slower)
    - [ ] **Host calls move with the firmware's layout** (docs/verification-report.md §84).
      On the Pico 2 WH, two changes that only moved statics from `.data` to `.bss` made
      `now-us` 18% and `spi-write-1` 35% slower together, though the interpreter's code did
      not change and neither change alone slowed `now-us`. Find which part of the layout
      (the XIP cache, the arena's address) does it. Until then a host-call difference in
      `bench-rs` between two builds is not the cost of the change between them. Once it is
      understood, `LineStart` starting as zero takes the USB `QUEUE` out of the image
      (-8,216 B), the change left out for this reason
    - [x] **Shortcut for LEB128 values that fit in the first byte** (2026-10-11, `leb_*` in
      `runtime/src/interp.rs`. Two or more bytes go to the `#[cold]` `*_slow` path). In the
      host profile `leb_u32` was 12%. The same `bench-rs` run twice (under 0.3% variation
      between runs), O3 without -> with the shortcut: integer loop 16.33 -> 8.99 s, fib
      1.143 -> 1.084 s, sieve 2.851 -> 2.813 s, game of life 1.154 -> 1.181 s (+2%),
      `gpio.write` 18.75 -> 13.6 µs, `spi.write` 1 B 27.8 -> 18.2 µs / 98 B 100.2 -> 91.7 µs,
      `time.now-us` 13.6 -> 13.8 µs. The hardware trace (sensor-display, 4,182 lines up to
      the sensor value) is identical to the host
    - **Measured on the ESP32-S3 (240 MHz) as well** (2026-10-11, the same `bench-rs` twice).
      aadf8d6 (z, formatting skip already in) -> now (O3 + shortcut): integer loop 8.600 ->
      6.983 s, fib 1.068 -> 0.833 s, sieve 2.892 -> 2.223 s, game of life 1.173 -> 0.865 s,
      `time.now-us` 13.78 -> 10.75 µs, `gpio.write` 12.43 -> 9.85 µs, `spi.write` 1 B
      19.55 -> 15.33 µs / 98 B 81.52 -> 74.59 µs. Even at O3 the native stack (about 17 KB)
      did not overflow and the run completed
    - [x] **Look up `func_type` without scanning** (2026-10-12). The type of an imported
      function was found by scanning the import table from the start on every call, so
      `imported_func_types` (4 B per import) is now built at decode time. Defined functions
      were looked up twice, in `call` and `enter`; now once. On the ESP32-S3 every item
      shrank by 0.2-4.2% (fib -2.6%, `spi.write` 1 B -4.2%). On the Pico 2 W fib -4.9% and
      `spi.write` 1 B -6.1%, but `spi.write` 98 B +11.6% (below)
    - **Pico 2 W numbers move by about +/-10% with code placement** (2026-10-12). The change
      above moved `spi.write` 98 B from 91.7 to 102.3 µs, yet not one instruction of the
      port's `spi_write` machine code changed; the function merely shifted 88 B earlier
      (going back to the previous firmware reproduces 91.7 µs). It runs from XIP, so
      placement changes how the cache hits. **Do not read a difference under 10% on the Pico
      as the effect of a change** (judge it next to the ESP32-S3). To stabilize, put the hot
      loop in RAM (the RAM execution experiment above; not merged for now)
    - Next candidates (not started): what remains in the host profile is the `run` body at
      24%. Shortcuts for hot instructions are the candidate. The binary search in the branch
      side table is under 1% and not the bottleneck now
    - [x] **Run the ESP32-S3 CPU clock at 240 MHz?** -> **Set to 240 MHz** (owner decision 2026-10-09. `with_cpu_clock(CpuClock::max())` in `ports/esp32s3/src/main.rs`). Verified on hardware that the sensor-display trace is identical to the host (docs/verification-report.md §15). The original record follows:
      `ports/esp32s3` kept `esp_hal::Config::default()` and ran at **80 MHz**.
      A local build confirmed that `with_cpu_clock(CpuClock::max())` makes every
      measurement exactly 3x faster (not committed)
- **Console input for the guest** (raised 2026-10-29, deferred by the owner the same day).
  The RP2350 console of docs/decisions.md A-11 carries output only. Reading from it (a
  REPL, stdin) needs a guest-side `console` interface, an ABI change (`AGENTS.md`)
- **A `uart` resource in the HAL** (raised 2026-10-29; the owner's choice the same day is to
  add it once an app needs it). For external devices such as a GPS or a modem, the guest
  owns the bus like `gpio`, `i2c` and `spi`, with pins from the board configuration
  (docs/abi-spec.md §8). Opening the UART that carries the console returns `busy`. The
  `len-out` of docs/abi-spec.md §4.4 already covers a variable-length receive. An ABI
  change; the debug console stays `log`, owned by the host
  - Proposal written after docs/decisions.md A-16 (2026-12-02): docs/guest-uart-proposal.md.
    **Approved 2026-12-02 as recommended (docs/decisions.md A-19)**; stage 0 done
    (docs/verification-report.md §72). Implementation follows docs/guest-uart-proposal.md §7
  - [x] **Stages 1 and 2** (2026-12-02, branch `feat/guest-uart`): `wit/uart.wit` and the
    bindings, docs/abi-spec.md §5.3 / §7 / §8 / §9, the dispatch in `ports/common` with
    `Board::uart_*` methods whose defaults are `unsupported` (every board port builds
    unchanged and returns `unsupported`), the host mock (loopback, `run --uart-replay`),
    `trace replay --uart`, `[board.<name>.uart.1]` and the `@uart1=` line in config slot
    format version 7, `check --board` refusing an app without the table, GPIO19 / 20
    reserved on the ESP32-S3, and `apps/uart-loopback-rs` with its host trace test. Not
    verified on hardware
  - [x] **Stage 3: the ESP32-S3, C5 and P4 receive paths** (docs/guest-uart-proposal.md §5.3,
    §5.7). Implemented 2026-12-02 (`ports/esp-common/uart1.rs`:
    UART1 through UHCI0 and GDMA channel 0 into a ring of 160 descriptors of 32 bytes (130 until
    the review of PR #39, which found 130 too few for 32 bursts; 33 of
    128 until the review of PR #37, which also lowered the UHCI idle threshold to about 2 ms so
    that a short reply is readable within 20 ms at 1200 baud; docs/abi-spec.md §7), in
    `dram2` on the S3 and C5 and in `.bss` on the P4; loss on an RX FIFO overflow, a parity or
    framing error, the DMA out of descriptors, and on the P4 the stall watchdog of
    `uart_rx::StallWatch`), `Interfaces::uart` on in every ESP profile; the identity line
    still fits `identity::LINE_LEN` (276 B for `esp32p4-psram`). The loopback trace matches the
    host's on the S3, C5 and P4 at 9600 to 1000000 baud with probe-rs polling RTT
    (docs/verification-report.md §73). Left: the probe-stop run (a) with UART0, and the external sender of docs/guest-uart-proposal.md §7, which is also
    the only way to provoke the P4 ring stall the watchdog handles. After the 32-byte descriptors
    and the shorter idle threshold, the loopback app matches again and a short reply is readable
    within the bound at 1200, 9600 and 115200 baud on the S3, C5 and P4
    (docs/verification-report.md §76, where a 213 ms read on the S3 turned out to be the probe's
    attach stop); left there: why the C5 and P4 hand a single byte over at once at 1200 baud.
    An attach mid-transfer kept every verdict of the loopback app on the three boards (§76).
    The external stream (docs/verification-report.md §77) found that esp-hal 1.2.2's `peek`
    ignores the read offset in the ring's last descriptor. The port now consumes whole
    descriptors into a stage, and the loopback app reads across the ring's end. Left from §77:
    - Done: the descriptor race behind the P4's stall watchdog is fixed by the port's own
      ring, which reaches descriptors and data only through the uncached alias
      (docs/verification-report.md §80); the loopback matches the host there on the S3, C5
      and P4, and the S3 and C5 read the external stream. The stale bytes §77 put on the
      uncached build came from the sender's first seconds, not the firmware (§80). Of the
      breaks in the S3 and C5 streams, the C5's run was checked in the ring and came in with
      the stream; the S3's two runs, one of which lost 589 bytes without an `io`, look the
      same but were not checked there (§80). Check them with the counting build of §80 if an
      S3 run breaks again
    - the stage in `uart1.rs` stays with the port's own ring: a read of fewer bytes than a
      descriptor holds keeps the rest there.
    The 9-10 KB/s under probe polling was the trace waiting for RTT room, not the DMA (§77 result
    5). The stall is false sharing of descriptors (confirmed in §77, first seen in §72). esp-hal's
    `DmaRxStreamBufView::consume` invalidates the whole descriptor array, edits the descriptor it
    returns to the DMA and writes the whole array back. Descriptors are 12 bytes, so five share a
    64-byte cache line; a descriptor the DMA closes between that invalidate and write-back (a
    probe halt there stretches the window) gets its owner bit and length overwritten with the
    stale "DMA owns it" copy, so its bytes never become visible and the ring stalls. Fits that
    only the P4 (cached internal RAM) stalls and only under probe polling. Test: count stalls with
    a continuous stream at 921600 under polling, as in §72, then again with the write-back
    limited to the edited descriptor's line or with one descriptor per cache line. The 32-byte
    descriptors close four times as often as the 128-byte ones did, so if the hypothesis holds
    the stall rate may rise; the ring layout stays as it is until this is measured. Known limit
    of the P4 watchdog: a stalled descriptor that is the last of a burst stays hidden, without
    `io`, until more bytes arrive, if a descriptor before it became visible at the same poll.
    The paragraph above is the record from before the fix: the port's own ring of §80 no longer
    uses esp-hal's `consume`, and the P4's stream showed no stall with it. Done 2026-12-06
    (docs/verification-report.md §80). The ring of 160 descriptors that the review of PR #39
    asked for matches the host's loopback and keeps 31 held bursts on the S3, C5 and P4
    (§80); the stream ran on it on the C5 only. Still open,
    none of them blocking: the probe-stop run
    (a) with a `trace-uart` build and no probe (no UART0 adapter was connected, §72), and why
    the C5 and P4 hand a single byte over at once at 1200 baud (§76)
  - [x] **Stage 4: the RP2350 receive path**, the same way. The RP2040 stays `unsupported`
    - Implemented 2026-12-02 (`ports/rp2350/src/uart.rs`): UART1, DMA
      channel 11 into a 4 KiB ring in TRANS_COUNT mode `TRIGGER_SELF`, line errors from
      `UARTRIS`. The loopback trace with a GP8-GP9 jumper matches the host's at 9600 to
      1000000 baud, so UART1's RX DREQ paces the ring byte by byte
      (docs/verification-report.md §74), and the DMA keeps writing the ring while the core
      is halted, every byte kept up to 4,096 and `io` once beyond (§75). Left: a continuous
      external stream through halts and guest reads (docs/guest-uart-proposal.md §7): done in §77, no break
  - [x] **UART pins on the ESP32-P4 (M5Stack Tab5)** (2026-12-02): GPIO6 / GPIO7, M5-Bus pins
    16 / 15 (`PC_TX` / `PC_RX`), in `apps/uart-loopback-rs/wasmicon.toml` (docs/abi-spec.md §8)

---

## 5. App development workflow (loader and the `wasmicon` CLI)

**The design is owned by `docs/app-workflow.md`. Only remaining work and open questions live here.**
On 2026-10-04 the owner set the direction: **provide a firmware per board, and let that
firmware load apps over USB / HTTP.**

**Decided the same day: the firmware carries no app.** The built-in app baked in with
`include_bytes!` goes away; with an empty slot the firmware prints the reason and parks,
and the port layer blinks the LED directly as a sign of life
(docs/app-workflow.md §3.3). The other reason: **the current `include_bytes!` makes the
firmware build depend on the `apps/` build, so the firmware cannot be produced as a
standalone release deliverable.**

This does not push §1 aside. **Stage 0 shortens the SHT40 work in §1.3** (capture and
cross-check move into the CLI). **The Phase 4 / 5 / 6 completion criteria in §1.3 do not
change.**

### Open questions (owner decisions; the text cites them as §5-1 ... §5-13)

- [ ] **§5-1 Settle the behavior after a trap as "stay halted, but accept the next app"?**
      Today it is "log and halt, no restart" (docs/decisions.md A-04), and `main` enters
      `loop { wfi() }`. The loader adds a "wait for a new app" state **without automatically
      re-running the same app**. docs/abi-spec.md §6.6 leaves post-trap behavior to the port,
      so **this is not an ABI change**, but it changes how the A-04 record reads, so it needs
      a decision. Same subject as #3 of "make open questions 2-5 of docs/abi-spec.md §10 final" in §2
- [x] **§5-2 Board variant** (measured 2026-10-04). Output of `espflash board-info`:
      **`Flash size: 8MB`**, `Features: WiFi, BLE, Embedded Flash`,
      `esp32s3 (revision v0.2)`, 40 MHz crystal
      - **The board has 8 MiB of octal PSRAM** (measured 2026-10-22,
        docs/verification-report.md §21). PSRAM does not appear in espflash's Features, and
        the first reading of that ("not fitted, N8") was wrong. The board is a Freenove
        ESP32-S3-WROOM board (called DevKitC-1 until 2026-10-22); the module marking is not
        legible, but 8 MB flash + 8 MiB octal PSRAM is an N8R8-class module
      - The RP2350 side is settled as the Pico 2 W (4 MB flash) (§1.1)
- [ ] **§5-3 What to do about the ESP32-S3 RAM budget** (prerequisite for HTTP). DRAM is
      nearly exhausted (`.bss` 315 KB / `ARENA` 300 KB / native stack 17.4 KiB. §1.4).
      Measured (docs/verification-report.md §22): linking esp-radio costs **55,524 B of
      internal SRAM whether or not Wi-Fi is started** (31,980 B of it is radio code kept in
      IRAM), and starting Wi-Fi and scanning peaks at 49,048 B of heap, which fits in the
      unused reclaimed region (`dram2_seg`, about 72 KiB). Connecting, DHCP, DNS and a plain
      HTTP GET through embassy-net peak at 51,208 B of heap and add 11,104 B of static RAM
      (2026-10-23). Without PSRAM a firmware that links esp-radio and a TCP/IP stack can
      give linear memory 3 pages, not 4. TLS is not measured. Options:
      - ~~One firmware that decides at boot, from the app's imports, whether to start Wi-Fi
        and how much RAM the arena gets~~ -> **rejected by the measurement**: the boot-time
        decision saves only the heap, which fits in `dram2_seg` anyway; the static cost
        that takes the fourth page is paid by every app
      - **Separate firmware builds**: plain (4 pages, no radio) and Wi-Fi (3 pages). The
        app's imports say which one it needs (a network interface in `wit/` is itself an
        ABI addition for the owner), the identity line's `if=` says which one is on the
        device, and the CLI checks or picks. Costs a firmware variant per board
      - Lower `max_memory_pages` for every ESP32-S3 firmware. docs/abi-spec.md §6.2 says
        "the port decides the limit", so **it is not a spec violation**, but **"the same
        binary runs on every board" effectively breaks**. Dominated by separate builds
      - **Put linear memory in PSRAM.** Possible on the board on hand (8 MiB octal PSRAM,
        §5-2). PSRAM reads were about 2.9x slower than SRAM sequentially and about 8.5x on
        cache misses (docs/verification-report.md §21), so the interpreter's own state
        should stay in SRAM. Only for boards that have PSRAM: see the PSRAM board profile
        in §5-10
- [ ] **§5-4 Do Wi-Fi on the Pico 2 W / Pico WH?** They use the CYW43439, and the practical
      driver `cyw43` assumes embassy (async). From the current blocking setup this means
      **rewriting the port**. Recommendation: limit v1 HTTP to the ESP32-S3
- [ ] **§5-5 Direction of HTTP.** Device as server (`POST /app` + mDNS; easy dev loop) or
      pull from a URL (easy OTA, works across NAT). Both can come later, but decide which
      goes in first
- [ ] **§5-6 Technical points to confirm** (check before implementing; do not proceed on
      guesses)
      - **RP2350 flash writes.** `rom_data::flash_range_erase` / `flash_range_program`
        **cannot be called from code executing from XIP**. The write routine will have to
        live in RAM (`#[link_section = ".data"]`) with interrupts disabled
      - ~~**Can UF2 write to an arbitrary address?**~~ (answered 2026-11-24 for picotool)
        `picotool load -t uf2` writes a UF2 of family `absolute` (0xe48bff57) at its block
        addresses on the Pico 2 W, two separate regions in one call
        (docs/verification-report.md §47). Copying it to the BOOTSEL drive without picotool
        was not tried
      - **Do not assume an arbitrary offset is XIP-mapped on the ESP32-S3.** The design
        reads into RAM through `esp-storage`
- [x] **§5-7 Build the ESP32-S3 firmware as a release deliverable in CI?** -> **Yes**, in
      the firmware manager's release job (§8-1, decided 2026-11-30). Not run in CI
      today because of Xtensa (the comment in `.github/workflows/ci.yml`). If app authors
      are not to build firmware (docs/app-workflow.md §4.5), a job that installs espup is
      needed. The firmware manager (adopted 2026-11-30, §8) builds every release in CI
      from the tag (docs/firmware-manager.md §9), so this is now part of its stage (3)
- [x] **§5-8 How firmware versions are assigned.** -> **One version for every port**
      (§8-3, decided 2026-11-30). One version shared by the three ports
      (all `0.1.0`) or independent per port. **The ABI version (`wasmicon:hal@0.1.0`) comes
      from `wit/` and is a different thing from the firmware version.** Do not bump it on
      your own (docs/decisions.md D-05). Compatibility is judged per axis, not by one
      version (docs/app-workflow.md §3.8), so the firmware version is only a provenance
      record. Answered by the firmware manager (docs/firmware-manager.md §4)
- [x] **§5-9 Make the role map a device-side setting? When?** -> **Yes. The minimal stage-1
      version was implemented on 2026-10-07** (owner decision). Decided: **role names are
      not the firmware's vocabulary** (`ROLE_NAMES` removed; names are free-form) / **the
      firmware has no default table** (empty or corrupt means no roles are handed out) /
      **no pin is driven while parked on an empty slot**. Design: docs/app-workflow.md §3.9
      (docs/app-workflow.md §3.9, §4.7). The original record: role -> GPIO lives in the
      firmware's `profile::<board>.roles`, so **changing the wiring means reflashing the
      firmware**, which conflicts with "flash the firmware once"
      - **Determinism is not broken**. docs/abi-spec.md §9 normalizes numbers handed out by
        role to `role:`, so changing the table does not change the trace lines
      - But **the trace of an app that hard-codes pin numbers changes** (a line that was
        `role:` becomes a raw number). That only concerns apps docs/abi-spec.md §9 already excludes, but the
        symptom needs an explanation
      - The minimal version works at stage 1 (the config sector is written from outside
        with `espflash write-bin` / UF2, and the firmware just reads and applies it).
        Through the protocol is stage 2
- [ ] **§5-10 Assets slot follow-ups** (the slot and `wasmicon:hal/assets@0.1.0` were
      adopted on 2026-10-22, docs/decisions.md A-10; design: docs/app-workflow.md §3.10)
      - ~~Measure the first-`open` CRC check of a multi-megabyte body on the ESP32-S3~~
        -> **1.65 s for 4,196,020 B**, reported by the DOOM port on the `esp32s3-psram`
        firmware (2026-10-27, docs/verification-report.md §30; not measured here). Within
        the one-to-three-second estimate and paid once per run, against 22 s to DOOM's first
        frame, so the bitwise `crc32_update` stayed. A table-driven CRC (same output) is the
        fix if a faster start is ever needed, not skipping the check
        -> **`crc32_update` is table-driven** (owner go-ahead 2026-10-29): the A/B of
        docs/verification-report.md §35 put 0.64 s or more of DOOM's 1.63 s check outside the
        flash reads. One lookup per byte in a 256-entry table built at compile time (1 KiB of
        read-only data). Same output: a host test compares it with the bitwise loop over
        every byte value and random data, and the recorded traces and slot CRCs still pass.
        On hardware (DOOM port, 2026-10-29, docs/verification-report.md §36): DOOM's start-up
        21.97 -> 20.92 s, the body check 1.655 -> 0.826 s, traces unchanged
      - **No firmware-overlap check for the assets slot on the ESP ports.** The Pico ports
        refuse a slot the firmware's end reaches into (`slot::xip_region`); the ESP firmware
        has no linker symbol for its flash extent, so neither the app slot nor the assets
        slot is checked there today. espflash erases only the sectors it writes
        (docs/verification-report.md §10), so the risk is a firmware that grows past 1 MiB
      - **A PSRAM board profile** (ESP32-S3 N8R8 modules such as the Freenove board) with
        linear memory in PSRAM, so that an app the size of DOOM has room. Independent of the
        slot. Known (docs/verification-report.md §21): the board on hand has 8 MiB, esp-hal
        1.2 initialises it with `PsramMode::OctalSpi`, reads are 2.9x / 8.5x slower than SRAM
        (sequential / cache miss). Still to settle:
        - ~~Built as its own profile and firmware, not detected at run time~~ and
          ~~board name and wiring table~~ -> **option (c), implemented 2026-10-23** (owner
          decision): the profile `esp32s3-psram` (`ports/esp32s3` with `--features psram`,
          the whole arena in PSRAM) reads `[board.esp32s3.roles]` through
          `Profile::wiring`; `[board.esp32s3-psram]` is rejected
          (docs/app-workflow.md §4.7). The options that were weighed: (a) a separate
          board with its own table, the same wiring written twice; (b)
          `--board esp32s3 --variant psram`, a new CLI concept. Run on the Freenove board
          2026-10-23 (docs/verification-report.md §25): matches the host trace, takes its
          wiring from `[board.esp32s3.roles]` and grows linear memory past 4 pages
        - ~~Quad PSRAM modules~~ -> **not supported** (owner decision 2026-10-29). A second
          board on hand is an N8R2 (2 MiB of quad PSRAM, docs/verification-report.md §25):
          `esp32s3-psram` halts on it as designed, and the plain `esp32s3` firmware runs
          without using the PSRAM. No quad profile (quad mode, an arena under 2 MiB, about
          24 pages) is made. The GPIO33..=37 reservation in the `esp32s3` profile stays as
          decided on 2026-10-22, so these modules keep losing five pins they could use
        - **Page limit.** **112 pages (7 MiB) for now** (2026-10-23, provisional; the 1 MiB
          left in the 8 MiB arena holds the copied app, the decoded module and `Exec`).
          Better settled after measuring DOOM; Wi-Fi buffers in PSRAM would need the arena
          to shrink
        - ~~The other `Config` limits~~ -> **raised for `esp32s3-psram`** (2026-10-26, owner
          go-ahead): control depth 64 -> 256, call depth 32 -> 128, operand stack 1024 ->
          4096 slots, scratch 8 -> 16 KiB. Reported from a host run of DOOM (415 KB
          `.wasm`): control depth 74 fails validate under 64, and the title demos reach a
          call depth of 47, which `check` cannot see and the board traps on (`wasmicon run`
          reports it since 2026-10-26, docs/app-workflow.md §4.3). Both are
          common to compiled C (a large `switch` nests one block per case). The cost is
          about 34 KiB of the PSRAM arena. Value stack, locals and table size stay the
          MCU's. Not raised on the SRAM boards: there the operand stack alone would take
          32 KiB of a 300 KiB arena; control depth costs only scratch and could be raised
          on its own if a C app needs it. Run on the Freenove board 2026-10-26
          (docs/verification-report.md §26): apps match the host, a guest with 200 nested
          blocks and a 120-call recursion finishes, and 200 calls trap with
          `call stack exhausted`
        - ~~App slot size~~ -> **1 MiB on both ESP32-S3 profiles** (2026-10-26, owner
          decision): app `0x100000`, config `0x200000`, assets `0x201000` to the end of
          flash (6,287,360 B, 983,040 B less than before). One layout for both firmwares,
          so a wrong `--board` cannot write over the config or assets slot, and the
          `deploy` cross-check is not a precondition. The plain firmware copies an app
          into its 300 KiB arena and gains nothing; the assets it loses is the price of
          the single layout. The other boards keep 64 KiB; the ESP32-C5 was left as is.
          Follow-ups:
          - An assets slot written under the old layout is not found any more (the
            firmware prints `assets empty`); rewrite it with `assets write`
          - `deploy` writes the app and config slots as one image padded with `0xff`
            (`pack::with_roles`), so every deploy now erases and writes 1 MiB + 4 KiB
            instead of 68 KiB. Measured 2026-10-26 (docs/verification-report.md §26):
            about 1.6 s more per deploy (3.1 s against 1.5 s for the write alone). If
            that is too slow, write the two slots separately or stop padding past the app.
            Done: `deploy` writes only the sectors that hold the app and the config slot
            (`pack::regions`, docs/app-workflow.md §3.9), in two espflash calls; on the
            Freenove board a changed lcd-demo-rs deploys in 2.81 s instead of 7.64 s
            (docs/verification-report.md §48, docs/verification-report.md §49)
          - Run on the Freenove board 2026-10-26 (docs/verification-report.md §26): both
            firmwares report the new layout, apps match the host, and the assets
            rewritten with `assets write` are found
        - **Flash size.** 16 MB modules (N16R8) exist and the assets slot runs to the end
          of flash. Starting with the 8 MB board on hand is enough
        - ~~Linear memory only in PSRAM~~ -> **not needed so far** (measured 2026-10-22,
          docs/verification-report.md §23): with the whole arena in PSRAM, `bench-rs` is
          unchanged and random reads over 4 MiB of linear memory are 6.7% slower; keeping
          the interpreter's state in SRAM gains under 0.1%. If it is ever wanted, no
          runtime change is needed: `instantiate` already takes its own `Arena`. Still
          open: a module larger than the data cache fetching its bytecode from PSRAM
        - ~~Octal PSRAM also uses GPIO33..=37~~ -> **reserved in the `esp32s3` profile
          itself** (owner decision, 2026-10-22): the pads are wired to the PSRAM whether or
          not the firmware uses it. A PSRAM-less N8 module loses GPIO35..=37 to this
        - ~~`esp-storage` reading straight into a PSRAM slice~~ -> **works** (2026-10-22,
          docs/verification-report.md §24): it reads through a stack buffer in SRAM and then
          copies, so 4 MiB into PSRAM matched the SRAM read and left the rest of PSRAM intact
          (about 5.4 MB/s)
        - **`read_nor` straight into PSRAM is not used** (2026-10-26). Linear memory now
          starts 16-byte aligned (`arena::REST_ALIGN`; before, one byte per data segment
          left it at 4n + 2 and every guest read missed the port's direct path). On the
          ESP32-S3 the direct path hands the guest's buffer to the ROM flash routine, so
          in the `psram` build it would store into PSRAM while the flash is being driven
          over the shared MSPI bus, which ESP-IDF never does. The `psram` build therefore
          always reads through the 256-byte stack window. To lift that, run the §24
          checks with `read_nor` into PSRAM (CRC, unaligned edges, a guard pattern) and
          compare the speed with the window
          -> **checks pass** (2026-10-28, docs/verification-report.md §33): 9 of 9 4 MiB
          reads and 6 of 6 edge cases equal to the window, guard intact, 16% faster on
          4 MiB. **Owner decision 2026-10-29: A/B on a real app before deciding.** The
          `psram` build keeps the window until then. Next: run an app's small reads (DOOM:
          819 `blob.read` calls) with the window and with the direct path, and compare the
          time; the check passed on one board only, against ESP-IDF's practice. The two
          firmwares: `--features psram,read-stats` (A, the window) and
          `--features psram-direct-read,read-stats` (B). Each prints its path at boot
          (`wasmicon: asset reads direct into sram only` / `... direct when aligned`), and
          `read-stats` prints `wasmicon: asset reads direct=N window=N bytes=N us=N` after
          the run. The counts include the body check at an asset's first `open`, whose
          chunk is on the stack in SRAM, so B speeds that check up without storing into
          PSRAM; only the guest's own reads land in PSRAM
          -> **A/B run by the DOOM port** (2026-10-29, docs/verification-report.md §35): start-up
          -104 ms of 21.95 s. Of that, 61 ms are the guest's reads into PSRAM and 43 ms the body
          check into SRAM; the demo frames do not change (-2.5 ms over 378 s). Traces equal the
          host in both. The options were (a) keep the window for every read, (b) the direct
          path for every aligned read (-104 ms, against ESP-IDF's practice, one board), and
          (c) the direct path only into internal SRAM (-43 ms, never stores into PSRAM)
          -> **(c), owner decision 2026-10-29**, implemented: `read_flash` in
          `ports/esp32s3/src/board.rs` reads straight into a destination wholly inside
          internal SRAM (`0x3FC8_8000..0x3FD0_0000`) and through the window into PSRAM. The
          `psram-direct-read` feature stays for measurement. Run by the DOOM port together
          with the table-driven CRC above (docs/verification-report.md §36): start-up -1.046 s,
          traces equal the host
      - **A read-write store** (a small key-value `storage` interface on its own flash
        region) is the next interface. The assets slot stays read-only; the two are
        different in flash handling (no erase on the device today) and in RAM cost
      - **The 4 MB Pico 2 W cannot hold the shareware IWAD** (4,196,020 B against a
        3,076,096-byte slot); `check --board rp2350` says so. Not a defect, a fact to keep
        in the DOOM plans
- [ ] **§5-11 Make the guest `log` readable over the board's own USB port, with no external
      adapter?** (raised 2026-10-29). Today `log`, trap messages and the trace go to UART0
      only. On the ESP32-S3 and the ESP32-C5 UART0 is wired to the onboard CH343, so one
      cable carries flashing and the log, as in ordinary ESP-IDF / Arduino work. On the
      Pico 2 W it takes an external adapter (CP2102N on GP0/GP1), and on the Tab5 too
      (§1.3.2). -> **Yes: "the log can be read through the USB port the board is normally
      developed over" becomes a port requirement** (owner decision, 2026-10-29). **What is
      left is recording it in docs/decisions.md, after the Tab5 check**: no firmware has
      written to the Tab5's USB-Serial-JTAG, so whether its USB-C can carry the log is open
      (§1.3.2 item (6)). If it can, record the requirement for every port; if not, record it
      with the Tab5 named as an exception and why. **The Tab5 check is done (2026-12-02,
      docs/verification-report.md §70)**: the ESP ports' USB-Serial-JTAG carries the log and
      the firmware's lines on the S3, the C5 and the Tab5, beside the RTT trace on the same
      cable; the requirement is recorded as docs/decisions.md A-18. **Not an ABI change**: `wit/log.wit`
      leaves the destination to the host. The points that were decided with it:
      - ~~How USB output shares the port with the control channel~~ -> **(b), a composite
        device with two CDC ACM interfaces, console + control** (owner decision,
        2026-10-29; docs/decisions.md A-11). A plain serial terminal reads the console, as
        with pico-sdk or Arduino-Pico. The options were: (a) output frames in the
        docs/app-workflow.md §3.6 protocol, which only `wasmicon monitor` could read,
        (b) this, (c) plain lines between frames, with the CLI resyncing on the magic,
        which a log line could break. (b) needs more than one CDC interface, so it is for
        the RP2350 / RP2040; the ESP32-S3's USB-Serial-JTAG has one. There the control
        channel goes to the `USB-OTG` port and the log stays on the CH343 one, so the log
        and control are on two cables
      - ~~Whether the trace moves to USB~~ -> **Not for now: the trace stays on UART0**
        (owner decision, 2026-10-29). The speed of a `trace` build is fixed first by the
        UART0 baud rate (implementation list below). Revisit if the CP2102N stays a burden
        on the Pico 2 W, where `trace` is on by default in `ports/rp2350`. A lossless trace
        over USB (wait for room while a host reads, instead of dropping) would need answers
        to these first:
        - **Boot window.** The CDC device re-enumerates on every reset, and the host opens
          it about a second later. Output dropped while DTR is down loses the start of the
          trace; blink-rs's 20 lines would all be gone. A firmware queue that holds every
          line until DTR first rises covers a short app, but only as far as the RAM left
          next to the 256 KiB linear memory: a display app sends hundreds of KB of trace
          (about 213 KB before the first picture in docs/verification-report.md §29). When
          the queue fills before DTR, the firmware must still drop or wait, so pair the
          queue with a bounded wait for DTR before `run` when the slot has an app
        - **DTR that stays up.** `usbd-serial` lowers DTR only on a bus reset or a
          `SET_CONTROL_LINE_STATE`. A suspended host, a cable pulled while the board runs
          from VSYS, or a crashed host process leaves it up, and a waiting trace hangs the
          app. Treat suspend and disconnect as DTR down, or bound the wait
        - **Drop by line.** Solved by the line API: `Serial::write_line` takes a whole
          line and its `LineKind` (`ports/common/src/serial.rs`), so an output can drop a
          whole line and never glue the next trace line to a cut one, which
          `verify/diff-traces.sh` would discard. What remains is the USB side's policy
        - **Firmware messages.** The trap reason and the slot lines (`pick_roles`,
          `pick_assets`, `pick_guest`) go through `write_line` as `LineKind::Firmware`.
          The USB policy has to cover them too, or an app that traps before the host
          opens the port shows no reason over USB, which is the observation
          docs/decisions.md A-04 relies on
        - **A mark for dropped trace.** Dropped trace lines and each switch between
          dropping and waiting leave a line with a count. Otherwise a capture that started
          late reads as a firmware difference in `trace diff`
        - Waiting slows the run but changes no trace line **only for an app that does not
          put timings into host calls**: `bench-rs` logs `us=` and `life-rs` draws its frame
          rate, so their traces differ from run to run anyway (`trace diff --ignore`)
      - **UART0 keeps everything**: the log, trap messages and the trace, as today. It works
        before USB enumerates and when the USB stack is the thing that broke, the CP2102N
        captures keep working, and no third firmware variant appears (docs/app-workflow.md
        §3.8 allows two: `trace` on / off). The speed of a `trace` build is a separate
        item: the UART0 baud rate (implementation list below)
      - **Revisited (owner direction, 2026-12-01): UART becomes a resource the guest uses;
        the trace and debugging move to a debug path (RTT over JTAG / SWD); the guest `log`
        stays on the USB console.** Recorded as docs/decisions.md A-16. The ESP32-S3 and
        the ESP32-P4 and the ESP32-C5 hold (docs/verification-report.md §54, §55, §58,
        `--features trace-rtt` on all three ports); the RP2350 is open. On the P4 the probe reads at about 55 KB/s,
        0.6 times UART0 at 921600 baud, so a `trace` build gets slower there.
        `trace-rtt` waits for room only while a debugger is attached and drops otherwise
        (docs/verification-report.md §56, checked on the P4). **Decided (owner,
        2026-12-01; docs/decisions.md A-16)**: dropped lines get a `! dropped <n>` mark
        (docs/abi-spec.md §9), and `trace-rtt` becomes the ESP default once the mark, the
        CLI's RTT capture, the C5 and the S3 on hardware hold. Done: the mark and the CLI
        (§57), the C5 (§58), the S3 (§59). All four held, and the default switched on
        2026-12-02 (docs/verification-report.md §68). The stack it costs is measured on
        all three ports (§62-§64): the worst peak with the RTT trace is about 10 KB.
        A build of the source tree names itself `0.1.0+dev` (§8-13, 2026-12-07), so the
        CLI no longer reads RTT with an installed release's ELF for it; it asks for `--elf`.
        Open: a `trace-uart` build names `.../trace` too, so neither the build ID nor the
        `wasmicon id` line says which path a firmware's trace takes; marking it would
        change the build ID format (docs/decisions.md A-15), an owner question.
        Before UART goes to the guest:
        reserving the USB pins (GPIO19 / GPIO20 on the ESP32-S3; done 2026-12-02: a config
        slot an older CLI wrote with either pin is now refused whole at boot and must be
        redeployed without them, docs/app-workflow.md §3.9), and a receive path that
        survives the probe's stops: probe-rs stops the S3's core about 12 times a second
        for up to 1.9 ms and the P4's for 6-9 ms, the C5's not at all, and attaching stops
        every chip once for 15-210 ms (docs/verification-report.md §66). The receive paths
        exist (§4, stages 3 and 4); the probe-stop runs on hardware are still to do
- [x] **§5-12 Replace `wasmicon:hal/log` with `wasmicon:hal/console`?** (raised 2026-12-06).
      The owner is considering: remove `log` from the HAL, give the guest a byte stream in both
      directions over the board's USB CDC port, and rebuild `log` as a library in the
      bindings. The name `console` was chosen 2026-12-06. The proposal, with eight questions
      and a recommendation for each: docs/console-proposal.md §8. Implemented the same day on
      every recommendation (docs/decisions.md A-21), and checked on the ESP32-S3, C5, P4 and
      the Pico 2 W (stages 0 and 5 of docs/console-proposal.md §9; docs/verification-report.md
      §81). -> **Yes, every recommendation of docs/console-proposal.md §8** (owner decision,
      2026-12-07; docs/decisions.md A-21)
- [ ] **§5-13 One `wasmicon.toml` for two circuit boards with the same firmware?** (raised
      2026-12-14 by the owner; not started). `[board.<name>.*]` is keyed by the firmware
      profile's `wiring` (`ports/common/src/profile.rs`), not by the board on the desk. So
      `esp32p4` stands for both the M5Stack Tab5 and a plain ESP32-P4 dev board, and an app
      cannot carry both setups: `apps/env-monitor-rs` swaps PORT.A's pins in
      `[board.esp32p4.i2c.0]` for the Tab5 (§1.3.2), which a dev board would get too. The only
      precedent, `esp32s3-lcd2`, is a profile with a firmware feature of its own, but what
      differs between the Tab5 and a dev board (the display driver, the bus pins, the roles)
      already travels in the config slot, so the firmware need not differ. A profile mixes
      two things: what the firmware and chip fix (GPIO count, reserved pins, slots, limits)
      and what the setup on the desk chooses (the config slot's contents). Options:
      - **A (recommended).** Setups named by the app: `[board.tab5] profile = "esp32p4"`,
        picked with `deploy --board tab5`; a name equal to a profile needs no `profile`, so
        every existing manifest keeps working. CLI only: the firmware and the config slot
        format do not change. Revises docs/app-workflow.md §4.7 and the wording of
        docs/decisions.md A-13
      - B. A built-in profile per board (`esp32p4-tab5`), as `esp32s3-lcd2`. Grows the CLI's
        list with every board, and an app author cannot add one
      - C. One manifest per setup (`--manifest tab5.toml`). Small, but the copies drift
      Points to settle under A: the key (`[board.<name>]` with `profile =`, or a new
      `[setup.<name>]`); that `deploy` checks the board's identity line against the profile,
      not the setup name; whether `[defaults] board` and `check` with no `--board` take setup
      names; whether `esp32s3-lcd2` moves to a setup (its reserved pins and SPI pins differ
      in the firmware, so it may stay a profile). Then split `apps/env-monitor-rs` into a
      Tab5 setup and a plain `esp32p4` one

### Implementation (stages: docs/app-workflow.md §5)

- [x] **Implement the docs/abi-spec.md §5.2 handle cleanup in `ports/common`** (done
      2026-10-04. **The spec and the implementation disagreed regardless of the loader**).
      docs/abi-spec.md §5.2 says "when `run` returns, the host drops every remaining handle", but
      **neither host nor rp2040 / rp2350 / esp32s3 did it**. It went unnoticed because the
      `Drop` impls in the Rust bindings (`bindings/rust/src/hal.rs`) release handles on the
      guest side. With a loader, **the next app hits `busy`** (always when the previous
      app trapped)
      - `Hal::release_all()` was added and is called **in four places, host and the three
        ports**, once `run` has returned (also when it left by a trap)
      - **The cleanup emits no trace lines** (it talks to `board` directly, bypassing
        `Hal::call`, which writes the trace). The host's 10 trace comparison tests passing
        confirms that the recorded 14,352 lines (docs/verification-report.md §6, §7) are
        unchanged
      - The release order is fixed: gpio -> i2c -> spi (the same across ports)
      - Locked in by the 4 tests in `ports/common/tests/release_all.rs`. Emptying
        `release_all` was confirmed to fail 3 of them
- [x] **Collect the board profiles in `ports/common`** (done 2026-10-04). `Config` (the
      three `main.rs`), the role assignments (`ROLES` in each `board.rs`) and **the
      implemented interfaces** are now in `ports/common/src/profile.rs`. Each port reads
      from there, so the `cargo build` of the rp2040 / rp2350 CI jobs checks that the values
      agree. The values are locked in `ports/common/tests/profiles.rs` to the numbers from
      before the move
      - Without the implemented interfaces, `check` for `ports/rp2040` **passes statically**
        (SPI / I2C return `unsupported` only at run time. §1.2)
      - **`assert_role_names` checks at compile time that the roles are contained in
        `ROLE_NAMES`.** Outside it, `pin-by-role` succeeds but the trace is not normalized
        to `role:`; a raw GPIO number appears and **the two boards' traces mismatch**
        (docs/abi-spec.md §9). **This check did not exist before**
      - `Config::DEFAULT` was added to `runtime`, and `Default` returns it (the host profile
        uses it in a const context; two copies would diverge)
- [x] **Create `tools/wasmicon-cli` (binary name `wasmicon`)** (done 2026-10-04).
      Stage 0 is `new` / `check` / `run` / `monitor` / `trace diff` / `doctor`.
      Stage 1's `pack` / `deploy` landed the same day and were run on hardware.
      **`size` was left out** (reason below; `tools/measure-size.sh` stays)
      (`/code-review` findings applied)
      - **`check` looks at the actual arena size, not only `Config`.** Linear memory takes
        all that is left of the arena, so even within the page limit, "the remainder after
        decode / validate / `Exec` cannot hold it" happens
        (`ports/rp2040` has 160 KiB; with 2 pages only about 20 KiB is left).
        `Profile` carries `arena` / `scratch`, and **the ports' `static ARENA` uses them
        too**
      - The role-name cross-check **does not affect the exit code** (the scan is
        informational). Import / export defects do not depend on the board, so they are
        counted once as "common to all boards" rather than mixed into per-board counts
      - **No panic** on a broken `.wasm` (an import type index out of range). A diagnostic
        tool that crashes is useless
      - **`run` is checked down to its type** (anything but `func()` fails at run time with
        `wrong arity`, so checking only that the export exists lets it through). A missing
        memory definition also fails (docs/abi-spec.md §6.2)
      - The failing stage (decode / validate / instantiate) is reported separately. Calling
        an arena shortage "validate failed" steers people toward shrinking
        `max_memory_pages`
      - Without `--i2c-replay`, **`WASMICON_I2C_REPLAY` is read**. Ignoring it silently
        falls back to "no sensor" and mismatches the recorded traces
      - **The test helpers (`repo_root` / guest builds) are not shared.** They duplicate
        `ports/host/tests/apps.rs` verbatim, and the `Mutex` does not cross processes, so a
        runner that runs test binaries in parallel can still read a half-written `.wasm`.
        A shared helper is the right fix (`repo_root` is now spread over 7 files)
      - `run` only calls `wasmicon-host` as a library (`--trace` / `--i2c-replay`).
        `--i2c-replay` calls `load_i2c_replay` directly, so the environment variable
        `WASMICON_I2C_REPLAY` stays on the host binary side
      - `trace diff` has its normalization in Rust, and **`tests/trace.rs` cross-checks that
        it gives the same verdict as `verify/diff-traces.sh`** (the line count too, not
        only the verdict; the same shape as `tools/check-sigs.sh` against `wit2sig.py`).
        The script stays for CI's `--self-test`. **Removing the NUL stripping was confirmed
        to fail the cross-check**
      - **Lines are held as `Vec<u8>`.** Converting to `String` collapses every non-UTF-8
        byte to `U+FFFD`, which **calls two logs with different noise "a match"**. The
        script also got `LC_ALL=C` (with a UTF-8 locale, macOS `tr` stops on an invalid
        byte and local and CI results differ)
      - `run --trace` **prints the trace up to the trap even when the guest traps**
        (`run_wasm_capture` was added; that is exactly when it is needed)
      - **`monitor` was implemented on 2026-10-04 and run on hardware**
        (`deploy --monitor` captured 14,352 lines, identical to the host.
        docs/verification-report.md §9). The three capture traps (`stty` while the port is
        open / attaching before output starts / treating the data as bytes) are contained
        in the module. It stops on silence (default 3 seconds)
      - **No `size`.** The core's code size is a concern of repository maintenance, not of
        app authors, so `tools/measure-size.sh` stays. The app's own size is the first line
        of `check`
      - **No `build` either** (decided 2026-10-04). It would be a thin wrapper that picks
        `cargo build --release` / `npm run build` by language, and the build flags live in
        the files `new` writes (docs/app-workflow.md §4.4), so there is nothing to add. The
        inner loop in docs/app-workflow.md §4.6 is written with `cargo build`
      - The verdict (`facts` / `judge`) is separated from printing, so tests can call the
        verdict alone. `tools/wasmicon-cli/tests/check.rs` locks it in with the real `apps/`:
        **`blink-rs` passes on all 4 boards; `sensor-display-rs` fails only on rp2040**, for
        the missing I2C / SPI. A minimal hand-built `.wasm` that asks for 4 pages shows
        "passes on host and rp2350, fails on rp2040"
      - **The limits of the role-name cross-check were measured** (both recorded in
        docs/app-workflow.md §4.3): `led` inside a log string is picked up
        (`sensor crc failed`), and **AssemblyScript guests never match** (strings are
        UTF-16)
      **Zero firmware changes, no hardware needed**; it helps the §1.3 work
      - `check` runs decode / validate / instantiate **on the real runtime**. `ports/host`
        runs with `Config::default()` (`max_memory_pages` = 65536), so **host execution is
        more permissive than every board**. That is why `--board` exists
      - `monitor` enumerates `/dev/cu.usb*` and does not assume `usbserial` (§1.1).
        **Stage 0's `monitor` comes before the identity** (recording it at the top of the
        log belongs to "make the firmware state who it is" below; this alone is not enough)
      - **`run --i2c-replay` corresponds to the existing environment variable
        `WASMICON_I2C_REPLAY`.** Its target, `verify/sht4x-replay.txt`, is to be replaced
        with a hardware recording in §1.3
      - **There is no "check only" entry point today.** `wasmicon_host::run_wasm_opts` goes
        all the way to `run`. Either the CLI assembles `wasmicon-core` +
        `wasmicon_port::Hal` + `wasmicon_host::hal::HostBoard` directly (recommended) or
        `ports/host` gets a `check_wasm(wasm, &Config)`
      - The `wasmicon-host` crate stays and is used as a library
        (`verify/differential` depends on it)
- [x] **A single source of truth for the app build flags** (done 2026-10-04.
      docs/app-workflow.md §4.4). The truth is **the file contents themselves** in
      `tools/wasmicon-cli/src/flags.rs`, and `tools/wasmicon-cli/tests/flags.rs` checks
      the match with the real files in `apps/` **byte for byte** (the same shape as
      `wasmicon-gen --check`; the check rides on the `cargo test` already in CI, so no new
      job is needed)
      - **A one-character difference in a comment fails it.** Loosening it brings back "the
        values agree but nobody knows which is the truth", so this is deliberate
      - `[profile.release]` is not included. A mismatch there only makes the app **bigger**;
        it does not break silently. Limited to the two files docs/app-workflow.md §4.4 names
      - It also checks that **the Rust and AS versions agree on the initial memory in
        pages** and that it **fits the tightest board (rp2040's 2 pages)** (read from
        `profile::PROFILES`, so a new board is covered automatically)
- [x] **`wasmicon new`** (done 2026-10-04. docs/app-workflow.md §4.6, step 3). The scaffold
      is written out from `flags` only (holding the strings here would make a third copy)
      - **"Matches `apps/`" is not enough.** `tests/new.rs` really runs `cargo build` on the
        scaffold and checks that **`check` passes on all 4 boards** and that the
        `wasmicon.toml` it wrote can be read back (with `deny_unknown_fields`, an extra key
        makes it unreadable)
      - `Cargo.toml` gets a `[workspace]` (without it, cargo stops with "not in the
        workspace" inside an existing workspace). In that location the `rustflags` are
        **concatenated** and the same value applies twice, so `new` says so
      - **Dependencies are written as paths** (`wasmicon-hal` is unpublished). `--hal`, or
        else search upward for `bindings/`. If none is found, write a version requirement
        and **say so**. Relative or absolute, **whichever is shorter** (without a common
        ancestor the output really had eight `../` in a row)
- [x] **Slot format** (done 2026-10-04. docs/app-workflow.md §3.4). Lives in
      `ports/common/src/slot.rs` so that **the writer (CLI) and the reader (firmware) share
      one shape**. CRC-32 reuses the existing `crc32` (the same as the trace)
      - **Empty (erased `0xff` / unused `0x00`) is not a failure.** It is told apart from a
        wrong magic (the log means something different)
      - Locked in by the 9 tests in `ports/common/tests/slot.rs` (round trip, empty, wrong
        magic, wrong version, length overflow, CRC, trailing bytes ignored) and the 4 in
        `tools/wasmicon-cli/tests/pack.rs` (a round trip that **reads what the CLI wrote
        through the firmware's path**, and a CRC check against a known value)
      - `SlotError` has no `Debug` (to keep `core::fmt` out of the ports). Tests use
        `reason()` and `matches!`
      - The CLI side is `wasmicon pack`. At stage 1 it is **input for an external flasher**
        (`espflash write-bin <offset>` / `picotool load -o <offset>`)
- [ ] **The supervisor loop** (docs/app-workflow.md §3.1).
      **The three ports now read the slot** (2026-10-04. RP2350 and ESP32-S3 verified on
      hardware, RP2040 code only). What remains is the return to the parked state and the per-cycle
      rebuild (arena / `Hal` / **the role table**; carrying it over can change the trace.
      `release_all.rs` locks in the current state)
      - **RP2040 and RP2350 read it in place** (XIP is memory-mapped, so no copy to RAM). The
        read lives in one place, `slot::read_xip` in `ports/common` (to keep the `unsafe`
        that builds the raw slice in one spot). **It can be tried on the host too** (pass a
        static standing in for flash)
      - **RP2350 verified on the Pico 2 W on 2026-10-04** (three cases: empty -> built-in /
        the slot app runs / corrupted CRC -> built-in. On top of that, **the trace of the
        app run from the slot is identical to the host over 14,352 lines**.
        docs/verification-report.md §9). **RP2040 unverified** (no Pico WH on hand. The
        code goes through the same `slot::read_xip`)
      - Two `picotool` argument pitfalls were hit and fixed on hardware (the extension is
        `.bin`, `-o` is an absolute address). Neither shows up on the host
      - **The firmware checks at boot that the slot does not overlap the end of the firmware
        (`__flash_binary_end`).** If it does, it falls back to the built-in app without
        reading (never feed your own code to the runtime as wasm). RP2040 lacked this
        symbol, so it was added to `memory.x` (measured `0x1000de40`; the slot is at
        `0x10100000`, so nearly 1 MB is free)
      - **`ports/esp32s3` was implemented on 2026-10-04 and verified on hardware the same
        day** (reads the header through `esp-storage`, takes only the body's length from
        the arena and reads the body. The app is a few KB against a 64 KiB slot, so no
        static region grows). **The trace of the app run from the slot is identical to the
        host over 14,352 lines**. Moreover, **the Pico 2 W (XIP) and the ESP32-S3 (copied
        to RAM through `esp-storage`) are identical on the same `.wasm`** - determinism
        holds across two boards that read flash differently
        (docs/verification-report.md §10)
      - **`partitions.csv` was not needed** (measured: `espflash flash` erases only the
        app's sectors, so the marker at the 7 MB point survived). The location matches the
        Pico family: 64 KiB from `0x100000` (1 MiB since 2026-10-26, §5-10)
      - **On the ESP32-S3, flashing and the trace share one port.** `monitor` only applies
        `stty`, so it cannot reset the board itself, and the ordering deadlocks. Solved by
        **handing the whole port to `espflash monitor`** (`--before default-reset --after
        hard-reset` are its defaults, so it can open the port and then boot the board).
        `espflash reset` lingers, so it is not called
      - **The failure cases were also tried on hardware the same day** (the same three as
        docs/verification-report.md §9): correct image -> runs / one byte of the body
        flipped -> `slot crc mismatch, running built-in` / filled with `0xff` ->
        `slot empty, running built-in`. **No button presses**, so it is easier to iterate
        than the Pico
      - **Remaining**: `Truncated` (an image that lies only about the length) was not
        tried. The `Overlap` check exists only on the `read_xip` side, so **the ESP32-S3
        has none** (it reads through `esp-storage`). Whether it is right that preventing
        overlap falls to `espflash` is an open question
- [x] **Remove the built-in app** (done 2026-10-07. Verified on ESP32-S3 hardware that "the
      slot app runs" and "an empty slot gives `slot empty, idle`".
      docs/verification-report.md §13. The LED blink is unconfirmed for lack of an external
      LED).
      An empty slot prints `wasmicon: slot empty, idle`, enters `idle::heartbeat` in
      `ports/common`, and blinks the `led` role at 1 Hz [Later replaced by `idle::park`, which drives no pins; see §5-9]
      (stage 1. **Only once the three ports can read the slot** - removing it first would
      leave the firmware running nothing. **RP2350 and ESP32-S3 are verified on
      hardware**. RP2040 was dropped from evaluation (2026-10-07), so **the precondition is
      met**. RP2040 goes through the same `slot::read_xip`, so it can be removed there
      too). Drop the `include_bytes!` and the `guest-lcd-demo` feature from
      `ports/*/src/main.rs`; an empty slot prints the reason and parks; the port layer
      blinks the LED as a sign of life (`Board` directly, not through Wasm)
      - **Fix CI at the same time**: the port jobs no longer need the `apps` pre-build, and
        rp2350's `cargo clippy --release --features guest-lcd-demo` line goes away
      - **The recorded traces live on**. `deploy` `lcd_demo_rs.wasm` (`fc470947...`) to the
        slot and **the bytes are identical, so the host-call sequence is identical** (the
        XIP address or a copy to RAM does not show in the trace)
      - **What is lost**: the footing to confirm on hardware, right after flashing, that
        "the runtime gets from decode to run". The host tests and the first `deploy`
        replace it
- [x] **Stage 1 of `deploy`** (done 2026-10-04, all three ports). Folds the check, the
      image preparation, `picotool load -t bin -o <address>` and the reset into one
      command. **Run end to end as one command on the Pico 2 W**
      (docs/verification-report.md §9)
      - **Nothing that will not run is flashed** (`check --board` runs before flashing).
        `tests/deploy.rs` locks in that sending sensor-display to rp2040 stops **without
        even writing the image**
      - The trace capture procedure (`stty` while `cat` holds the port open) is printed at
        the end
      - **The ESP32-S3 also went through on 2026-10-04** (`espflash write-bin <offset>`;
        the command `pack` prints is per board too). `--monitor` delegates to
        `espflash monitor` (`monitor::capture_cmd`). **One command flashes and captures,
        14,352 lines identical to the host**. Unlike the Pico, **no button presses**
- [x] **Make the firmware state who it is** (2026-10-09, **the banner part**. `info` comes
      with the USB control channel (stage 2)). The line after the banner is
      `wasmicon id <board> fw=... git=...(-dirty) abi=... trace=on|off pages=... if=... slot=v1/... roles=v1/... assets=v1/...`
      (`identity` in `ports/common`. git is filled in by each port's `build.rs` from
      `ports/common/build/git.rs`. The ABI version is `generated::PACKAGE`, generated from
      `wit/`). `trace diff` warns when the two logs' identities differ (the verdict is
      unchanged). **`monitor` captures the raw serial output, so the identity lands at the
      top of the log by itself**. Verified on ESP32-S3 and Pico 2 W hardware
      (docs/verification-report.md §16, §17).
      The original record follows: (`info` and the banner. docs/app-workflow.md §3.8).
      Today the banner is the single line `wasmicon rp2350`, **with neither version nor
      git** (`ports/rp2350/src/main.rs:140`). `docs/verification-report.md` **records the
      guest's SHA-256 but nothing about the firmware**, so which build produced the 14,352
      lines can only be inferred from dates and git history
      - What it carries: board name / firmware version + `git describe` + dirty / ABI
        version / configuration (`trace` on or off, built-in app) / `Config` / slot
        capacity and format version / protocol version / role names
      - `git describe` is filled in by `build.rs`. **Do not drop dirty**
      - `monitor` records the identity at the top of the captured log; `trace diff`
        excludes the identity line from the comparison but **warns when it differs**
      - **A board flashed with `trace` off leaves `monitor` silent.** Reporting
        `trace: off` saves suspecting the wiring
- [ ] **Firmware distribution** (release manifest and `flash --fw` / `fw list`).
      Attach a manifest (file + sha256 + the 5 axes of docs/app-workflow.md §3.8) to the
      board x version deliverables. Pairs with §5-7. Superseded by the firmware manager
      (§8-1 adopted 2026-11-30; §8, docs/firmware-manager.md)
- [x] **Read `wasmicon.toml`** (done 2026-10-04. docs/app-workflow.md §4.7). It holds
      `[requirements] pin-roles` (the role names this app looks up), the default board,
      the replay path and the intended wiring.
      - **Searched upward from the current directory** (like cargo). `check` / `run` work
        without it
      - **With `pin-roles` the role cross-check becomes a guarantee** (the scan is not
        printed). Names are cross-checked against `ROLE_NAMES`, so **a typo stops without
        a device connected**
      - `[defaults] board` is the default for `--board`, `i2c-replay` the default for
        `--i2c-replay` (resolved **relative to the toml's location**)
      - **Unknown keys are errors** (`deny_unknown_fields`). A `version` newer than the CLI
        is an error. `"none"` means "this role does not exist"
      - **`[board.<name>.roles]` is only read and validated**, not used yet. Pushing it to
        the device is `config apply` (after the docs/app-workflow.md §3.9 / §5-9 decision)
      - **`wasmicon new` writes it as part of the scaffold** (2026-10-04). `tests/new.rs`
        checks that **it can read back what it wrote**
      **The ABI-conformant build flags are not allowed in it** (it would turn the
      triplication of docs/app-workflow.md §4.4 into quadruplication). Machine-specific
      values go in `wasmicon.local.toml` (gitignored)
      - With `[requirements] pin-roles`, the role-name cross-check of
        docs/app-workflow.md §4.3 **turns from informational into a guarantee**. The check
        only compares against `ROLE_NAMES` in `ports/common`, so **a typo stops without a
        device connected**
      - `deploy` cross-checks the toml against the device's effective map every time and
        **never applies it silently** (the driven pins change, which is physically
        dangerous)
- [x] **Put a `wasmicon.toml` in each of the 5 apps under `apps/` (dogfooding)**
      (2026-10-07. Became mandatory once the firmware lost its default table.
      `tests/apps.rs` checks that "each app has a toml and the declared roles agree with
      the rp2350 / esp32s3 wiring tables") (the spot where docs/app-workflow.md §4.7 says
      "dogfooding this repo's `apps/` means five of them"). **There is none today**, so the
      CLI's manifest path is exercised only by unit tests with synthetic files
      - **This matters most for AssemblyScript.** The role-name scan is a guess that picks
        up strings from the data segment, and **AS is UTF-16, so it never matches**
        (measured and recorded in docs/app-workflow.md §4.3). `blink-as` /
        `sensor-display-as` are cross-checked only once they declare
      - `missing_declared_roles` is part of `fails()`, so declaring **turns the
        informational scan into a hard check**. The `ROLES` of the three ports are identical
        (`led` / `lcd-cs` / `lcd-dc` / `lcd-rst`), so it passes on every board
      - `[defaults] board` lets `check` / `run` work from the app's directory with no
        flags. `sensor-display-*` point `[defaults] i2c-replay` at
        `verify/sht4x-replay.txt` (the file to be replaced with a hardware recording in
        §1.3)
      - **Existing tests do not break.** `manifest::find` searches upward, so
        `apps/<app>/wasmicon.toml` only applies when run from that directory (the existing
        tests run from the repository root with an explicit `--board`)
      - **Add a "zero is not silently success" check, by the same reasoning as
        `tests/flags.rs`**: check that every app under `apps/` has a `wasmicon.toml` (a new
        app without one fails it)
      - **The structure of `apps/` is not replaced** (considered and rejected, 2026-10-04).
        `apps/` is a monorepo that builds its 5 apps in one workspace on every CI run;
        `wasmicon new` produces one standalone app. Splitting them would split `target/`
        five ways and compile `wasmicon-hal` five times, and would mean rewriting the
        `include_bytes!` sites (5), the test helpers that use `-p` (4) and the 3 CI jobs.
        The only gain is that the `.cargo/config.toml` watch list grows from 1 to 5, and
        **that check is already covered by `tests/flags.rs` and `tests/new.rs`**
- [x] **The role-map config slot** (2026-10-07, minimal stage-1 version.
      docs/app-workflow.md §3.9). 4 KiB right after the app slot, holding `"WMCR"` + the
      table as text. `deploy` writes it with every app (`pack::regions`), and the
      firmware reads it at boot (`roles` in `ports/common`). **Remaining**: the `config`
      command over the protocol and reading it back through `info` (stage 2). The original
      plan follows: a config sector + a `config` command + device-side validation
      (rejecting reserved pins, bus pins and duplicates). ~~Boot with defaults if the CRC
      does not match~~ -> **there is no default table, so it boots handing out no roles**
      and prints the reason in the banner (2026-10-07). The CRC-32 of the effective map
      goes into the identity together with `info` (docs/app-workflow.md §3.8)
- [ ] **`deploy` flashes without a wiring table when it finds no `wasmicon.toml`**
      (found 2026-10-20, docs/verification-report.md §18). `wasmicon.toml` is searched upward
      from the current directory, not from the `.wasm`. Run from the repository root,
      `deploy apps/blink-c/build/blink_c.wasm` found no manifest, flashed an empty role
      table and printed no warning. The board then booted with `roles none` and
      `pin-by-role("led")` returned `unsupported`. The README example (deploy
      `lcd_demo_rs.wasm` from the root) takes the same path. Options:
      - also search upward from the `.wasm` location (finds `apps/blink-c/wasmicon.toml`;
        a Rust app's `.wasm` sits under `apps/target/`, so that one still needs the
        current directory)
      - stop `deploy` when no manifest is found, unless a flag such as `--no-roles` says
        an empty table is intended
- [ ] **`deploy` does not check that `--board` matches the firmware on the device**
      (noted 2026-10-23). `firmware_identity()` is only used by `trace diff`; `deploy`
      trusts `--board` / `[defaults] board`. Today a wrong name either fails at flashing
      (a different flasher) or writes an app the firmware can run. With a PSRAM profile
      (§5-10) it gets worse: an app over 4 pages deployed with `--board esp32s3-psram` to
      a PSRAM-less firmware passes `check` and fails at instantiate, and if the profiles'
      slot layouts differ, the image lands at the wrong offset and can overwrite the
      config or assets slot. The planned fix is the cross-check before `deploy` through
      `info` (docs/app-workflow.md §3.8, stage 2). Seen on 2026-10-28: DOOM deployed with
      `--board esp32s3-psram` onto a plain firmware stopped at boot with `arena too small
      for the slot app` (docs/verification-report.md §32). Until then `deploy` could reset the
      board and read the identity line, at the cost of a slower `deploy`; that would also
      let `deploy` choose the board when `--board` is omitted
- [x] **`deploy` and `assets write` flash at 115200 baud** (reported 2026-10-27,
      docs/verification-report.md §30). espflash is never given a speed, so a 415 KB app
      took 23 s and a 4.2 MB assets image 202 s. -> **`--flash-baud <n>`** (2026-10-27)
      goes to `espflash write-bin --baud`; a separate name from `monitor --baud`, which is
      the firmware's UART speed (921600 since 2026-11-23). Refused for picotool boards before
      anything is written. Hardware check: the open item below
- [x] **`deploy --monitor` stops after 3 s of silence** (reported 2026-10-27,
      docs/verification-report.md §30). An app that is quiet while it loads (DOOM: 1.65 s of
      asset CRC, then level loading) loses its trace. -> **`deploy --idle <secs>` and
      `--timeout <secs>`** (2026-10-27), the same options and defaults as `monitor` (0 =
      none), rather than a default that changes with the image size. They, and `-o`, are
      refused unless there is a capture (`--monitor` without `--no-run`); `-o` used to be
      accepted and ignored. Hardware check: the open item below
- [x] **`trace diff` cannot skip lines that differ by design** (reported 2026-10-27,
      docs/verification-report.md §30). An app that logs timings stops the comparison at the
      first one. -> **`trace diff --ignore <text>`** (2026-10-27, repeatable) drops from
      both sides every host call (the `>` line with its `<` result) in which a line
      contains the text, and prints how many lines it dropped from each. A different count
      is a mismatch (one side made calls the other did not), and a divergence is reported
      at its line in the trace before dropping. Without it the verdict stays the same as
      `verify/diff-traces.sh`, which has no such option
- [x] **`--flash-baud` on hardware** (2026-10-28, docs/verification-report.md §31). The
      CH343 held every speed tried up to 3 Mbaud; a 4.2 MB random assets image took 381 s
      at 115200, 64 s through `assets write --flash-baud 921600` and 44 s at 3 Mbaud.
      Above 1.5 Mbaud the flash, not the line, sets the time
- [x] **`deploy --monitor --idle` / `--timeout` on hardware** (2026-10-28,
      docs/verification-report.md §31). A guest silent for 6 s twice: the default
      `--idle 3` kept only its first call, `--idle 8` and `--idle 0 --timeout 25` all three
- [ ] **USB control channel** (stage 2). ESP32-S3: `usb::usb_serial_jtag` from `esp-hal`
      (no extra crate); RP2350 / RP2040: `rp235x-hal::usb` + `usbd-serial`, as the
      control interface of the composite device of docs/decisions.md A-11. **Control
      over USB, trace over UART0** (§5-11 keeps the trace there)
      - **Turn the `hw-probe` feature into a `probe` command** (docs/app-workflow.md §3.6).
        Triage without reflashing, one build configuration fewer, and the variants
        converge on two: `trace` on / off
- [ ] **USB CDC output on `ports/rp2350`** (§5-11). The goal: a Pico 2 W with one USB
      cable and no CP2102N shows the guest `log` and trap messages. The trace stays on
      UART0 (§5-11). Output goes to the console interface of the composite device
      (docs/decisions.md A-11). Build all three interfaces from the start (console,
      control, picotool reset), the control one answering nothing yet, so the descriptors
      and the VID / PID do not change when the control channel lands
      - **Firmware: done 2026-11-12** (`ports/rp2350/src/usb.rs`, docs/decisions.md
        A-12, docs/verification-report.md §42). What remains is the CLI below
      - **VID / PID** (owner decision, 2026-10-29): a temporary pair during development,
        then an assigned one before the firmware is distributed: a PID under Raspberry
        Pi's VID 0x2E8A, or one from pid.codes. The CLI selects the port by this pair, so
        the switch updates the CLI in the same change. **The temporary pair is
        0x2E8A:0x0009**, pico-sdk's stdio USB PID on the RP2350 (adopted default,
        docs/decisions.md A-12): without `--vid` / `--pid`, picotool only looks for the reset
        interface under 0x2E8A and a PID it knows. The pair is shared with every pico-sdk
        stdio firmware, so the CLI also checks the product string `wasmicon rp2350`. An
        assigned pair then needs `picotool ... --vid --pid`, or a picotool that knows it
      - ~~**Output only**~~ (done) The console reads nothing; what a host sends is
        discarded. Input (a REPL, stdin) needs a guest-side `console` interface, an ABI
        change, and is a separate item (§4)
      - ~~**Crates**~~ (done) `usb-device` 0.3 (`control-buffer-256`: the configuration
        descriptor is about 150 bytes against the default 128-byte control buffer, and
        macOS made no interfaces), `usbd-serial` 0.2, `critical-section` 1; recorded in
        docs/decisions.md A-12
      - ~~**Service USB from the USBCTRL interrupt**~~ (done) The interrupt shifts `time`
        values; for an app that puts no timings into host calls the trace stays the same
        (docs/app-workflow.md §3.6)
      - ~~**Never hang without a host.**~~ (done) An 8 KiB queue of whole lines, sent only
        while DTR is up (bytes the console takes before a host opens the port are lost, and
        a line could end in the middle). The boot lines wait in the queue and arrive when a
        host opens the port. A line that does not fit is dropped whole and counted, and the
        count goes out as `wasmicon: usb console dropped N lines` (`N writes` since the guest
        writes bytes, docs/decisions.md A-21) once there is room. The
        last 256 bytes are for firmware lines only, so a trap reason fits after a guest
        filled the queue with `log`. UART0 has every line.
        The queue is the only buffer (review of 2026-11-23): `usbd-serial`'s `SerialPort`
        kept up to 128 bytes of its own that a bus reset cleared uncounted and that a port
        closed mid-line carried into the next session. Packets now go from the queue to
        the endpoint, and a line leaves the queue only once the host has taken all of it;
        a bus reset or a port closed between packets sends the line again from its start.
        Left: a port closed while a packet sits on the endpoint gets that packet and the
        rest of its line when it opens again, since the endpoint cannot take a packet back.
        Only a line longer than one 64-byte packet can show it
      - ~~**One `Serial` trait, line by line.**~~ (done 2026-11-12) `Serial` lives in
        `ports/common/src/serial.rs` with one method, `write_line(kind, parts)`, and no
        method for bare bytes; `LineKind` is `Log` / `Trace` / `Firmware`. Every line of
        the five ports goes through it, the trap reason and the slot lines included.
        UART0 writes every kind (§5-11). The USB output decides by `kind`
      - ~~**BOOTSEL over the same cable**~~ (done in the firmware) The port has its own
        reset class (`usbd-picotool-reset` 0.3.0 depends on `rp2040-hal` and the RP2040
        ROM). `picotool load -f`, `reboot -f -u` and `reboot -f` work on the Pico 2 W. Two
        things picotool needs that are easy to miss: the USB serial number must be the one
        the boot ROM shows in BOOTSEL (the chip id, wafer id first), or picotool reboots the
        board and then cannot find it; and the reboot into the firmware must answer the
        request before resetting, or `picotool reboot -f` never returns. The reply goes out
        inside the 500 ms that `hal::reboot` hands the ROM before it resets, so no wait of
        the firmware's own is needed (review of 2026-11-23). `deploy` can now
        add `-f` and drop the BOOTSEL step (CLI below)
      - ~~**CLI: port selection and `picotool -f`**~~ (done 2026-11-23) The CLI lists the
        serial ports with their USB identity (`serialport` crate) and leaves the firmware's
        own ports out of the trace candidates (VID 0x2E8A and a product string starting
        with `wasmicon `), so the CP2102N and the Pico plugged in together need no
        `--port`. The console is the first CDC pair and the control channel the second;
        the tty hangs off the data interface on macOS (1 and 3) and off the communication
        interface on Linux (0 and 2). With only the board's ports, the error says the
        trace is on UART0. `deploy` and `assets write` call `picotool load -f -x` (`-F`
        for `--no-run`), which starts the app once whether the board was running or in
        BOOTSEL; the separate `picotool reboot` is gone, and `--monitor` opens the adapter
        before flashing. `deploy` later moved to one UF2 holding the app and config regions, which `-x`
        cannot start (no executable image in it), so it calls `picotool load -F` and then
        `picotool reboot`; `assets write` keeps `-f -x`
      - ~~**CLI: read the console**~~ (done 2026-11-23, `tools/wasmicon-cli/src/console.rs`)
        `monitor --console` (the name is the owner's choice) picks the console by identity,
        waits for it while the board is away, opens it 300 ms after it appears, and
        follows the same board (USB serial number) across resets until silence. It
        counts lines, not trace lines, and refuses `--baud`. It opens the port as
        `monitor` does and hands the descriptor to `serialport` for timed reads:
        `serialport`'s own open flushes on macOS after raising DTR, which threw away the
        boot lines the firmware had just sent. While nothing has arrived it drops and
        raises DTR again, up to five times. `deploy --monitor` with no adapter keeps
        failing with the reason (owner decision, 2026-11-23) rather than falling back
        to the console
      - ~~**Docs to update when it lands**~~ (done) The header of
        `ports/rp2350/src/main.rs` names the USB console next to UART0
      - **Verify on hardware** (docs/verification-report.md §42): done for the log lines
        and a trap reason over USB, the queue holding the boot lines until the port opens,
        the count of dropped lines, an app running to the end with no host reading, and the
        UART0 capture byte-identical to the one before the change. **Not done**: the host
        asleep, and the board running from VSYS with the USB cable pulled.
        `ports/rp2040` can follow with the same code but stays unverified (§1)
      - **RP2040** (looked at 2026-11-24, not built). The same stack fits: rp2040-hal 0.12
        has `usb::UsbBus` on `usb-device` 0.3, and `usbd-picotool-reset` 0.3.0 was written
        for it (it calls `rp2040_hal::rom_data::reset_to_usb_boot`, so the BOOTSEL request
        needs no code of ours). Static RAM is 172,036 B of 256 KiB today, and the console
        adds about 10 KB on the RP2350 (docs/verification-report.md §46), so the arena can
        stay. What differs from `src/usb.rs`:
        - **The serial number.** picotool finds the board again in BOOTSEL by the USB
          serial number. The RP2350 ROM reports the chip id (`sys_info_api::chip_info`);
          the RP2040 has no chip id, and its BOOTSEL serial number is taken from the flash
          chip's unique ID, as far as known (to be confirmed on a board with `picotool info`
          / `lsusb -v` before writing code). Reading that ID means leaving XIP for one
          flash command (0x4B) run from RAM: `rom_data::connect_internal_flash` /
          `flash_exit_xip` / `flash_enter_cmd_xip` exist in rp2040-hal 0.12, the command
          itself does not, so it is either our own code or the `rp2040-flash` crate (a new
          dependency of the port, recorded like docs/decisions.md A-12)
        - **The reboot into the firmware.** rp2040-hal 0.12 has no `reboot` module; a
          watchdog reset or `SCB::sys_reset` after the reply has gone out
        - **The PID.** pico-sdk's stdio USB PID on the RP2040 is 0x000A, which picotool
          knows; the CLI's port filter (VID 0x2E8A, product `wasmicon `) already matches
- [ ] **`deploy` writes two regions: what is left open** (from the review of PR #25,
      2026-11-24). `deploy` writes the app's sectors and the config slot, not the whole app
      slot (docs/app-workflow.md §3.9, docs/verification-report.md §47 to §50). Decided by the
      owner on 2026-11-24:
      - ~~**A failure between the two espflash calls**~~ (done; checked on the four evaluated
        boards, docs/verification-report.md §52) left the new app (CRC good) with the previous config slot, so a reset drove
        the previous app's pins. The config slot is now bound to its app: `deploy` writes
        `"WMCB"` and the app's CRC right after the body, and the firmware hands out no roles
        when the CRC in the app slot's header differs (`roles::bind`, docs/app-workflow.md
        §3.9). Outside the header's length, so no format version changes and older firmware
        keeps reading every table (§6-5). Not protected: a firmware without it, and a table
        written by a CLI without it (accepted for any app). Three calls (empty header, config,
        header) were turned down: about 1 s more on the ESP32-S3
      - **Old firmware on an ESP32-S3 / ESP32-P4: accepted, no code.** A firmware from before
        the 1 MiB layout reads its config slot at `0x110000`, which `deploy` no longer erases,
        so it runs a new app with an earlier deploy's table (§1.3.2). The project has no users
        yet; flash the new firmware first. Refusing such a board needs the stage 2 `info`
      - **The layout behind the two calls: deferred.** A config slot in front of the app slot
        would make every deploy one contiguous range in one call, saving about 1.2 s per
        deploy on the ESP32-S3 and the ESP32-P4. It moves a slot (new firmware on every board,
        the old-layout mix again) and still needs the binding above. Revisit with the
        several-boards item below, if its timings make the 1.2 s matter
      - **The RP2040 is unverified.** It gets the same UF2 (family `absolute`) through
        `picotool load -t uf2`. picotool 2.3.1's `load` does not check the family against
        the chip (`build_rmap_uf2` takes the first family it sees), so it should write, but
        no RP2040 has run it; its firmware has no reset interface, so it needs BOOTSEL either
        way. Run it once when an RP2040 board is at hand
- [ ] **Bus pins in `wasmicon.toml`** (owner request, 2026-11-26; docs/abi-spec.md §8,
      docs/decisions.md A-13). `[board.<name>.spi.0]` / `[board.<name>.i2c.0]` move
      `spi.bus` 0 and `i2c.bus` 0 off the firmware's default pins, through the config slot
      (format version 6), so rewiring a bus no longer needs a new firmware. Done: the format,
      one check shared by the CLI and the firmware (`roles::Limits::with_buses`, the
      RP2350's FUNCSEL sets; the CLI builds its per-pin messages from its `BusError`), the
      defaults checked at compile time, the CLI, the ports rp2350 / esp32s3 / esp32c5 /
      esp32p4, and `hw-probe` on the moved pins.
      Left:
      - **Hardware.** Nothing has run on a board since the change, the default pins
        included: the ports compile (esp32s3 in its default, `hw-probe`, `psram` and `lcd2`
        builds), and the call that hands the pins to the board before the display backend
        and `hw-probe` (`set_bus_pins` in each `main.rs`) is checked by the compiler only.
        First a deploy that writes the default pins explicitly, then one moved wire, on
        each evaluated board. Each board also needs the new firmware once: an older one
        refuses a version 6 table (no roles)
      - **Speed off the IO_MUX pins** (ESP32). The defaults of the ESP32-S3 are SPI2's IO_MUX
        pins; through the GPIO matrix the reachable SPI clock may be lower. Not measured; if
        it is, `check` could say so for a fast `frequency-hz`
      - **`check` does not print the bus pins.** `deploy` does (`buses:`); `check --board`
        only refuses a bad entry when it loads the toml
      - **`deploy` cannot see the firmware's format version.** It writes the slots without
        reading the firmware, so a table with bus lines written to an older firmware is
        refused only at boot (no roles). `deploy` prints a note under `buses:`; refusing
        before flashing would need the `wasmicon id` line first
- [ ] **`deploy` to several boards at once** (direction written 2026-11-24, from the
      wasmicon-bench `update-cost` request; nothing built). The claim of RQ1 is one build
      for N boards, and `deploy` takes one `--board`. Proposed:
      - **Both forms, one model.** `--board` may be repeated, and `wasmicon.toml` may list
        targets, each a board name and how to find that board:
        `[[deploy.targets]] board = "rp2350"  usb-serial = "85BBCDCC10DAD009"` /
        `board = "esp32s3"  port = "/dev/cu.usbmodem2101"`. A repeated `--board` builds the
        same list without identities, so it works only while each flasher sees one board
        (one Pico, one serial port per ESP32 board); with two of a kind it refuses and
        names the ports, as `monitor` does (docs/verification-report.md §43)
      - **Finding a board.** A Pico by its USB serial number (`picotool load --ser <n>`;
        the number survives the reboot into BOOTSEL, docs/verification-report.md §42),
        not by a tty path, which moves when the cable does. An ESP32 board by `--port`;
        its tty has no number of its own on a CH343 / CP2102N, so a path it is
      - **Failure.** `check` runs for every target first, and any failure stops all of them
        before anything is written (the rule of docs/app-workflow.md §4.3, per board).
        A flasher failure on one board does not stop the others; the summary is one line
        per board (`ok` / the reason) and the exit status is non-zero if any failed. A
        failed Pico is left in BOOTSEL and says so
      - **Parallel or not.** espflash calls on different ports are independent and can run
        at once. picotool: each call enumerates every board and `-f` / `-F` sleeps 1.2 s
        after the reboot (`sleep_ms(1200)` in picotool 2.3.1), so Picos in parallel would
        save most of the time, but two processes holding libusb handles to different
        devices is untested on macOS. Start sequential, measure, then add `--jobs`. Child
        output is captured per board and printed with the board's name in front
      - `--monitor` stays one board; with several targets it is refused
      - **Owner questions**: the toml key names; whether a target may name a firmware
        variant different from `[defaults] board` (it must, for a mixed lab); whether a
        flasher failure should stop the rest (`--fail-fast`)
- [ ] **`deploy` confirms that the new app started** (direction written 2026-11-24; nothing
      built). Today `deploy` returns once the flasher has reset the board. The firmware
      already prints `wasmicon: slot <len> B crc32=<crc>` when it reads a good slot, and the
      reason (`slot crc mismatch`, `slot empty`, ...) when not, and on the Pico that line
      reaches the USB console (docs/verification-report.md §42). Proposed:
      - After the reboot, `deploy` opens the console the way `monitor --console` does
        (same board by USB serial number) and waits for the slot line: the CRC it printed
        in the summary means `started`, any other slot line or a trap reason is a failure
        with that line as the reason, and nothing within a timeout (5 s) says so. No new
        protocol, no ABI change: the line is a banner line, which the trace comparison
        ignores already
      - The console queues the boot lines until a host opens the port
        (docs/verification-report.md §42), so a late open loses nothing
      - ESP32 boards have no console separate from the trace; there the line is read from
        the same port after espflash's reset, as `--monitor` does. The ESP32-C5 stays in
        download mode after espflash's reset (docs/TODO.md §1.3.1), so the check there
        fails until that is fixed; it must say so rather than time out silently
      - Once the stage 2 control channel exists, `info` answers the same question on
        request and this reading of the console goes
      - **Owner question**: on by default (it adds the console's enumeration, about 0.3 s,
        to every deploy) or behind `--confirm`
- [ ] **Raise the UART0 baud rate on every port** (§5-11). 115200 baud caps a `trace` build
      on every board, because UART0 writes block (`write_full_blocking` in
      `ports/rp2350/src/main.rs`). On the Tab5, `display-demo-rs` sent about 213 KB of
      trace before its first picture, about 18 s (docs/verification-report.md §29). The
      trace stays on UART0 on every board (§5-11), so this is the fix for its speed
      - **Start at 921600 baud** (owner decision, 2026-10-29). Go higher only after that
        holds on every board. The CH343 held up to 3 Mbaud when flashing
        (docs/verification-report.md §31); the firmware's own output at any new speed, and
        the CP2102N's, are not checked yet
      - ~~Firmware and CLI~~ (done 2026-11-23) `serial::UART_BAUD` (921600) in
        `ports/common` is the one value: the five ports set UART0 from it, `monitor` and
        `deploy --monitor` read at it, and `espflash monitor` gets it as
        `--monitor-baud`. **The boot ROM keeps printing at 115200, and its lines turning
        to noise at the new speed is accepted** (owner decision, 2026-10-29), stated next
        to the constant
      - **Verify on hardware**: done on the Pico 2 W with the CP2102N (blink-rs
        byte-identical, flood.wat's 36.7 KB in 0.51 s instead of 3.30 s), the ESP32-S3 and
        the ESP32-C5 (blink-rs matches the host), and the Tab5 (display-demo-rs matches the
        host over 4,494 lines; the first `present` 4.42 s after the first byte, where §29
        estimated about 18 s at 115200) (docs/verification-report.md §45). On the ESP32-S3
        the banner now ends the ROM's noise line. One capture of flood.wat on the Pico 2 W
        lost 99 bytes in the middle at 921600 (one of seven on 2026-12-01; the firmware's
        UART0 writes wait, so the loss is on the CP2102N or host side); not seen again.
        **Not done**: the RP2040
- [x] **Show the `log` level** (owner decision, 2026-10-29). Done 2026-12-06 another way:
      `log` became a library over `console.write` that writes `[<level>] <message>`
      (docs/decisions.md A-21), the same on every board and the host. What follows is the
      plan of the time. Every `Board::log` and the host
      port drop the `level` argument. Print it after the prefix, as in `[wasm] W: ...`, in all
      six ports. Filtering by level comes later, if at all
      - The `[wasm]` prefix stays: `wasmicon trace` and `verify/diff-traces.sh` drop the
        `[wasm]` lines, so the trace comparison does not change. The fixtures in
        `tools/wasmicon-cli/tests/trace.rs` and `verify/diff-traces.sh --self-test` carry
        `[wasm] blink start` as lines to drop; they keep passing, but update them so they
        show the new form
      - Not an ABI change: `wit/log.wit` leaves the output to the host
- [x] **A line end in a guest `log` message** (§5-11; found in the review of the
      `write_line` change, 2026-11-23). `Board::log` passes the guest's bytes as they are,
      so `log("a\r\n> ...")` prints a second line that starts with `>`: a false trace line
      for `verify/diff-traces.sh` and `wasmicon trace diff`, and one `write_line` that
      the USB console counts as one line. The trace already escapes the same message.
      `ports/common/src/serial.rs` states `Log` as the exception for now
      - **Owner question**: escape line ends (and other control bytes) in the `[wasm]`
        line as the trace does, which changes the firmware's output, or keep the bytes
      - Once settled, add the check: a test or `debug_assert` that no part holds a line
        end
      - Moot since 2026-12-06 (docs/decisions.md A-21): the console carries the guest's bytes
        as written, and they stay off every stream that carries a trace, so a `>` at the
        start of a guest line can no longer pass for a trace line
- [ ] **One place for the line formats** (found in the same review). `Board::log` (the
      `[wasm] ` prefix) and `Board::trace` are the same in the five `board.rs`, the trap
      reason line in the five `main.rs`, and the ESP ports' `impl Serial` (write, then one
      flush) in three. Move them to `ports/common/src/serial.rs` before the log level
      item above, which would otherwise edit six ports by hand
- [ ] **HTTP** (stage 3). The §5-3 / §5-4 / §5-5 decisions come first
- [ ] **Put the C bindings (`bindings/c`) on the CLI** (on 2026-10-19 only the generator
      output and `apps/blink-c` went in. `cargo test` checks on the host that its trace is
      identical to blink-rs's). Remaining:
      - `wasmicon new --lang c`, and the language detection in `deploy` / `pack` (today the
        `.wasm` location can only be derived from `Cargo.toml` / `asconfig.json`. C is
        built by hand with `sh bindings/c/build.sh` and the `.wasm` is passed in)
      - **The build-flag truth is in `bindings/c/build.sh`.** It has no copy, so it is not
        in `tools/wasmicon-cli/src/flags.rs` yet; adding `new --lang c` means moving it to
        flags.rs and cross-checking the scaffold byte for byte
        (docs/app-workflow.md §4.4)
      - **`blink-c` runs on both evaluation boards** (2026-10-20). The same `blink_c.wasm`
        gave a 20-line trace on the ESP32-S3 and the Pico 2 W that is identical in full to
        the host and to blink-rs (docs/verification-report.md §18). There is no C version
        of sensor-display, so I2C / SPI from C have run only on the host mock
      - CI builds it with the clang + lld (18.x) from apt on ubuntu-24.04. Locally it was
        checked with wasi-sdk 33 (clang 22). The output bytes change with the version, but
        the checks are only the trace and the feature set
- [ ] **Distributing the bindings** (crates.io / npm). **`new` landed on 2026-10-04**, but
      dependencies are written as paths (above). Where to publish and how to version are
      not decided yet. Once published, change `new`'s default from a path to a version

## 6. Device layer (`wasmicon:device`)

**The design is owned by `docs/device-layer.md`. Only remaining work and open questions live here.**
On 2026-10-27 the owner set the direction: devices that the HAL cannot reach (first, the
M5Stack Tab5's MIPI-DSI panel) get a layer above the HAL, the package `wasmicon:device`,
with `display` as its first interface. The host owns the panel and the guest only draws.
Also agreed that day: refuse an app early when the board lacks the device; several
backends per interface selected by board configuration; a small API (screen size,
`fill-rect`, `write-rect`, `present`); trace `display` calls like any host call; a rule
for what may enter the layer. **§6-1 ... §6-7 were all settled on 2026-10-27, each on the
recommended option**, §6-8 on 2026-10-28, §6-9 on 2026-11-03 (deferred on 2026-10-29), and
§6-10 on 2026-11-03. **§6-11 (a stride for `write-rect`, raised by the DOOM port on
2026-11-03) is open.** Implementation status is under Implementation below.

### Open questions (owner decisions; the text cites them as §6-1 ... §6-11)

- [x] **§6-1 Changes to frozen decisions and the ABI spec** (owner decision 2026-10-27).
      docs/decisions.md D-03, D-05 and D-09 change wording and D-13 records the layer
      (docs/device-layer.md §8). The HAL itself (`wasmicon:hal@0.1.0`) does not change
- [x] **§6-2 Derive the device requirement from the imports instead of a `wasmicon.toml` key**
      (owner decision 2026-10-27). `check` / `deploy` refuse early, as the owner chose, but
      the declaration is the `wasmicon:device` imports, the same way `check` already reports
      an unimplemented HAL interface. docs/app-workflow.md §4.7 forbids writing what can be
      derived. `wasmicon.toml` carries only `[board.<name>.display]` (docs/device-layer.md §6)
- [x] **§6-3 The `write-rect` byte order is RGB565 high byte first** (owner decision
      2026-10-27). It matches what the apps send the ILI9341 today; a little-endian frame
      buffer swaps in the host (docs/device-layer.md §4)
- [x] **§6-4 The device WIT lives in `wit-device/`** (owner decision 2026-10-27). `wit/`
      stays the HAL as it is; the generator and the signature check load both, with no
      `deps/` copy of the HAL (docs/device-layer.md §3)
- [x] **§6-5 Display configuration in `wasmicon.toml` and the config slot** (owner decision
      2026-10-27). `[board.<name>.display]` (driver, bus, pin numbers, rotation); the pins
      are numbers and get the role checks. The config slot gets version 2, written only
      when the app has a display entry for that board, so older firmware keeps reading the
      roles of every other app (docs/device-layer.md §5.2)
- [x] **§6-6 The `tab5` backend reserves its pins only while it is configured** (owner
      decision 2026-10-27): the internal I2C (GPIO31/32) and the backlight (GPIO22). One
      ESP32-P4 firmware and profile stay. The wider §1.3.2 question (reserve the Tab5's
      parts without a display) stays open
- [x] **§6-7 `present` semantics** (owner decision 2026-10-27). Required for portable
      output, a no-op on the `ili9341` backend, one buffer (no swap). Whether it waits for
      vertical blank is the backend's choice
- [x] **§6-8 The LovyanGFX notice for the Tab5 init commands** (owner decision 2026-10-28).
      `ports/esp32p4/src/tab5_ili9881c.rs` is extracted from M5GFX's `Panel_ILI9881C.hpp`, whose
      header names LovyanGFX's FreeBSD license. LovyanGFX's `license.txt` is copied unchanged
      into `ports/esp32p4/notices/lovyangfx/`, next to M5GFX's MIT notice in `../m5gfx/`
- [x] **§6-9 An indexed pixel format for `display`?** **Owner decision 2026-11-03: option (b),
      add `indexed8` and `set-palette`, inside `wasmicon:device@0.1.0`** (no version bump: the
      device package has no users outside this repository, and firmware and apps are built
      together). The DOOM port asked again on 2026-11-02 with trace-off board numbers: the
      guest's index-to-RGB565 loop is 32 % of a 941 ms ESP32-S3 frame, and since it runs in
      the same interpreter as DOOM's renderer, the interpreter work of §4 shortens both and
      leaves the share as it is, so waiting for §4 (the 2026-10-29 decision, option (c)) no
      longer buys a better answer. Semantics as decided: `set-palette` (exactly 512 bytes)
      switches the handle to `indexed8` for its life; `fill-rect` takes an index; the palette
      is applied at `write-rect`, not at `present`; no new error code
      (docs/device-layer.md §4, docs/abi-spec.md §7). One converter in `ports/common`: the
      `ili9341` backend expands under one address window, the others through the default
      `Board::display_write_rect_indexed` (since §6-10, `Board::display_write_expanded`).
      Host tests: `ports/host/tests/display_indexed.rs`
      (320 and 720 columns) and `ports/host/tests/ili9341.rs` (same trace and picture as the
      mock). **Run on both boards by the DOOM port on 2026-11-03**
      (docs/verification-report.md §40): the ESP32-S3 trace equals the host's (4,244 lines,
      566 `write-rect` CRC-32s) and a demo frame takes 699 ms against 941 with RGB565 (trace
      off); the Tab5 numbers are under §6-10. The record of the 2026-10-29 question follows.
    - **The DOOM port on the host, 2026-11-03** (its `PANEL=2`, built against this change;
      541 frames, two runs): the `--display-out` PNG is byte-identical to the `rgb565`
      build at 320x240 and 720x1280; the `PANEL=0` and `PANEL=1` modules did not move. The
      trace is the `rgb565` module's 2,126 lines plus 14 `set-palette` and 1 `format`.
      Panel time per frame 4.1 -> 0.65 ms, demo frame 12.1 -> 8.6 ms. **At 720x1280 the gain
      is small** (panel 4.6 -> 4.1 ms): the guest still doubles each pixel and row for the
      Tab5, and that loop costs what the conversion did. A host-side `scale` on `write-rect`
      (the proposal's §7) would remove it; §6-10 answers it with a configuration key
      Earlier: **Owner decision 2026-10-29: option (c),
      decide after the interpreter work of §4, with new numbers.** Nothing is added to the
      imports until then; apps convert in the guest. Proposed by the DOOM port (2026-10-29,
      docs/verification-report.md §34): add `indexed8` to `pixel-format` and a `set-palette`
      (256 RGB565 entries, sent when they change), so a backend converts while it sends and the
      guest's per-pixel loop goes away. **It adds to the `wasmicon:device` imports, so it needs
      the owner** (AGENTS.md; docs/device-layer.md §4 kept `format` for exactly this).
    - What it would save: DOOM spends 0.375 s of a 0.487 s panel frame converting 64,000 pixels
      in the guest (4.9 ms on the host); the bytes crossing `write-rect` halve (128 -> 64 KB).
      Not DOOM only: any app with indexed art (sprites, tiles, GIF-style assets, emulated
      8-bit screens) runs the same loop
    - What it would not save: the ILI9341 takes no palette, so the wire still carries
      128 KB of RGB565, at least 64 ms at 16 MHz of the 0.112 s `write-rect` + `present`
    - The general fix is a faster interpreter (§4: about 90 cycles per Wasm instruction).
      An indexed format does not block it, but it is a format-specific fix where a general one
      exists; with a much faster interpreter the case for it weakens
    - Open design points: today `format` reports what the backend takes, so the guest would
      need a way to choose `indexed8` (a `set-format`, or `set-palette` switching to it); what
      `fill-rect`'s `color` means then (an index or RGB565); per docs/device-layer.md §2 all
      three backends (host mock, `ili9341`, `tab5`) take it, ideally through one converter in
      `ports/common`; the trace carries the palette's and the indices' CRC-32, and a display
      trace must stay equal across backends (docs/device-layer.md §7)
    - Options: (a) leave it, apps convert in the guest; (b) add `indexed8` and `set-palette`
      as proposed; (c) wait for the interpreter work of §4 and decide with new numbers
    - Partial rectangles need no change (`write-rect` takes x, y, w, h), but help DOOM little:
      its view is redrawn every frame (320x168 of 320x200 at the default size) and the status
      bar changes nearly every frame at 1.4 s per frame, so at most about 0.08 s of the
      0.487 s (the DOOM port, 2026-10-29). Of `write-rect` + `present`'s 0.112 s, 64 ms is
      the SPI floor and 14 ms the four trace lines; about 34 ms (CRC-32, chunking, reading
      guest memory) is not split yet

- [x] **§6-10 Integer scaling for `display`: where does it live?** **Owner decision 2026-11-03 on
      the direction: (B), a per-board configuration key `scale` next to `rotation`, not an API.**
      The points under (B) below were settled the same day on the proposed answers.
      **Implemented 2026-11-03; run on both boards by the DOOM port the same day**
      (docs/verification-report.md §40: on the Tab5 at `scale = 2` the trace equals the 2x
      host run and a DOOM demo frame takes 1,023 ms against 1,403 with the guest's own
      doubling, trace off; on the ESP32-S3 at scale 1 the shared expander adds 2.5 ms to a
      702 ms frame). `DisplayConfig` carries
      `scale` for both drivers (`scale_fits`, `MAX_SCALE`); `Hal` reports guest sizes,
      scales rectangles and divides touch points; one expander (`Pixels`) serves the
      `ili9341` backend (one address window per draw) and the default
      `Board::display_write_expanded`; `wasmicon run --display-scale`. Host tests:
      `ports/host/tests/display_scale.rs` (2x and 4x trace as 1x and draw blocks),
      `ports/host/tests/ili9341.rs` (2x over the ILI9341 equals the 2x mock), the touch test
      at 2x, and the config slot round trip and refusals in `ports/common/tests/roles.rs`.
      **One point implemented differently (owner decision 2026-11-03):** no per-firmware
      profile flag for `check`. Every firmware with a display gets `scale` from
      `ports/common`, so the flag would always equal `display`, and the profiles in the CLI
      cannot describe an older firmware still on a board, which is the case to guard
      against. Instead `scale=` makes the config slot format version 4, written only when
      the scale is not 1, as versions 2 and 3 were for the display and touch entries
      (docs/app-workflow.md §3.9). A firmware that reads at most version 3 refuses the
      table as `UnsupportedVersion` (roles included; its boot line names the cause), and
      the identity line reports `roles=v4` for one that reads it, so the CLI can refuse
      before flashing once it reads the identity from the device (`info`, stage 2 of
      docs/app-workflow.md §3.8)
      The DOOM port's host run of §6-9 showed that on the Tab5 the guest's own 2x loop costs
      what the conversion did (panel 4.6 -> 4.1 ms at 720x1280), so the Tab5 gains little
      from `indexed8` alone.
    - Considered and rejected: a `scale` argument per call (the DOOM proposal's §7). It needs a
      second `write-rect` method (the signature cannot change) and leaves `width` / `height`,
      `fill-rect` and touch in physical pixels while the pixels of a scaled `write-rect`
      are logical, so the guest multiplies and divides everywhere
    - (A) A mode on the handle, `set-scale(n)`, like `set-palette`. Adds an import (ABI) and
      couples the touch panel to the display handle's mode. Kept for later, only if an app
      must choose its scale at run time or mix scaled and unscaled drawing; it does not
      conflict with (B)
    - (B) chosen: `[board.<name>.display]` gains `scale = <n>`, like `rotation`
      (docs/device-layer.md §4: orientation is configuration, not API). The host presents a
      logical display of `width / n` x `height / n`: `width` / `height` return it, every
      rectangle and every touch point is in logical pixels, and the backend repeats each
      pixel and row `n` times. No WIT change; the same `.wasm` runs at 1x on the ILI9341 and
      at 2x on the Tab5 (DOOM sees 360x640 there)
    - Settled for (B):
      - A size not divisible by `n` (320x240 at 3x): `check` / `deploy` refuse it
      - Range: integers 1 to 4; 1 is the default and is not
        written to the config slot
      - Compatibility: today's `@display=` parser rejects an unknown key, and a firmware that
        cannot read the display entry fails it (`RolesError::BadDisplay`). `deploy` writes
        `scale=` only when it is not 1, and `check` refuses `scale` for a firmware whose
        profile does not list it (implemented as config slot format version 4; see above)
      - Traces: `width` / `height` become logical, so traces compare between boards of the
        same logical size. The host mock needs a scale next to `--display-size`
      - One converter in `ports/common` for `rgb565` and `indexed8`: `ili9341` expands a
        row once and sends it `n` times under one address window; the default
        `Board::display_write_expanded` path and `fill-rect` scale the rectangle
      - Touch: the backends already map to the rotated display; the host divides by `n`
        after that, in one place for every backend
      - Cost on the wire: the ILI9341 still carries every physical pixel, so a 160x80 view at
        2x costs the SPI time of 320x160
    - [x] **Closed (owner decision 2026-11-03: keep the default; no Tab5 override).**
      From the review of PR #18: the Tab5 has no expander of its own. It takes
      the default `Board::display_write_expanded`, which hands every panel row to
      `display_write_rect` in pieces of up to 320 pixels: a full 360x640 frame at 2x is
      about 3,840 calls, each copying and byte-swapping into the frame buffer. Measured by
      the DOOM port on 2026-11-03 (docs/verification-report.md §40): `write-rect` +
      `present` take 29.4 ms of a 1,023 ms frame at 2x (10.0 at 1x on the same backend),
      for about 288 to 400 pieces a frame; DOOM never sends a full-screen rectangle. An
      override expanding straight into the frame buffer could save part of those 29 ms
      (about 3 % of the frame), so the default stays. Reopen if an app that redraws the
      whole 2x screen every frame shows a larger share

- [ ] **§6-11 A stride for `write-rect`?** Raised by the DOOM port on 2026-11-03, once
      `indexed8` had removed its conversion loop: what the panel still costs in the guest
      (49 ms of a 702 ms demo frame on the ESP32-S3, 74 ms of 1,023 ms on the Tab5 at
      `scale = 2`; docs/verification-report.md §40) is, by its account, its border and
      status-bar compares plus 144 row copies a frame, which gather the 288-wide view out of
      DOOM's 320-wide frame buffer so that `write-rect` gets the pixels packed. A `write-rect`
      that took a stride (bytes from one source row to the next) would read the view in
      place. **It adds an import to `wasmicon:device`** (the signature of `write-rect` cannot
      change, docs/abi-spec.md §3; §6-10 rejected a per-call scale argument in part for that
      reason), **so it needs the owner.** The DOOM port has not asked for it in so many words;
      it calls it the stride item of its proposal's §7
    - What is known: the split between the compares and the copies is not measured. The
      copies move 144 rows of 288 bytes a frame (41 KB); the compares are per-byte loops
      in the interpreter, which §4 would speed up
    - Options: (a) leave it: a guest with a sub-rectangle of a larger buffer copies rows, as
      every app does today; (b) a second import, `write-rect-strided` (the `write-rect`
      arguments plus a stride), traced like `write-rect`, the backends reading `w` pixels
      every `stride` bytes; (c) ask the DOOM port for the split and decide with it.
      Recommended: (c), then (a) unless the copies are a clear part of the 49 ms

### Implementation (stages: docs/device-layer.md §10)

- [x] (1) WIT, generator and bindings; the recorded HAL app hashes do not move (2026-10-27).
      `wit-device/display.wit`; the generator loads `wit/` then `wit-device/` and appends the
      device imports after the HAL ones; Rust / AS / C wrappers; `check-sigs.sh` covers both
      packages. Every port refuses device imports at instantiate for now, and `check` reports
      `display not implemented by this port (link error)`. The Rust, AS and C apps built before
      and after are byte-identical. A port with a display names the device package in its
      identity line (`device=wasmicon:device@0.1.0`, after `abi=`; today only the host)
- [x] (2) Host `mock` backend, trace rules, early refusal in `check` / `deploy`, a demo app
      (2026-10-27). `Board` gained `display_*` methods (default: no display); `Hal` keeps the
      screen handle, checks rectangles and lengths, and traces. The host mock is 320x240, keeps
      what was drawn apart from what is visible, and shows only what `present` copied (so a
      guest that forgets `present` fails on the host first). `profile::HOST` has `display`;
      boards do not, so `check` / `deploy` refuse a display app for them and the firmware
      refuses it at instantiate. `wasmicon run --display-out <png>` writes the picture.
      `apps/display-demo-rs` lays itself out from `width` / `height`; the host test runs it at
      320x240 and 720x1280. **Moved to (3):** `[board.<name>.display]` in `wasmicon.toml` and
      config slot v2 (§6-5); they matter only once a board has a backend
- [ ] (3) `ili9341` backend; the demo trace on ESP32-S3 and Pico 2 W equals the host mock.
      **Implemented 2026-10-27. Verified on the ESP32-S3 the same day** (docs/verification-report.md
      §27: the demo's 1,164-line trace equals the host mock and the picture appeared); **the
      Pico 2 W remains**. `ports/common/src/ili9341.rs`;
      config slot v2 with `@display=` (written only with a display entry) and
      `[board.<name>.display]` in `wasmicon.toml` (§6-5); `check` / `deploy` refuse a display
      app on a board without an entry, and rp2040 (no SPI) has no display. On the host the
      backend runs over the mock SPI: the demo's guest trace equals the mock run and the decoded
      SPI picture equals the mock's (`ports/host/tests/ili9341.rs`). Firmware for every board
      builds. **To verify on hardware** (ESP32-S3 and Pico 2 W, the lcd-demo-rs wiring): flash
      the firmware with trace on, build `display-demo-rs`, `wasmicon deploy --board <board>`
      from `apps/display-demo-rs`, capture the serial trace, and compare it with
      `wasmicon run --trace` through `sh verify/diff-traces.sh`. Pass = identical traces
      and the demo picture on the panel
- [x] (4) `tab5` backend on the ESP32-P4 (2026-10-28; docs/verification-report.md §29).
      `ports/esp32p4/src/tab5.rs`, when the config slot says `@display=tab5`: PSRAM at boot,
      the panel at the first `open`; the bring-up is docs/verification-report.md §28. The profile lists
      the drivers each firmware has (`Interfaces::display_drivers`), and `check` refuses
      an entry whose driver is not listed. `apps/display-demo-rs` names `tab5` for esp32p4;
      its trace equals the host mock at 720x1280 (`wasmicon run --display-size`), 4,494
      lines on each of four boots, and the owner saw the picture with the bars in order.
      **Open:** a faint shimmer on the last rows of bright grays that M5GFX does not show;
      PSRAM at 250 MHz (it runs at 125); no rotation; the eFuse calculation has run on one
      unit only; an ST7121 / ST7123 Tab5 gets no display

## 7. Touch input (`wasmicon:device/touch`)

**The design is a proposal in docs/device-layer.md §11.** The owner raised touch for the
Tab5 and the ILI9341 module on 2026-11-01. The ILI9341 module carries an XPT2046 (pins
T_IRQ, T_DO, T_DIN, T_CS, T_CLK). **§7-1 ... §7-4 were settled on 2026-11-01, each on the
recommended option.**

### Open questions (owner decisions; the text cites them as §7-1 ... §7-5)

- [x] **§7-1 Touch results in the trace comparison (docs/decisions.md D-10).** (owner decision 2026-11-01: the recommended option.) Touch is
      input that differs between runs, like `time`. Options: (a) the trace format stays,
      and the comparison ignores `touch` results on hardware as it ignores `time`; host
      runs use a scripted mock and stay exact; (b) trace touch results and compare them
      only on the host. **Recommended: (a).** It changes the wording of D-10.
      **Built as a replay instead of ignoring the results**, like I2C sensor readings
      (docs/device-layer.md §11.5; proposed to the owner on 2026-11-01): D-10 does not change
- [x] **§7-2 The WIT shape.** (owner decision 2026-11-01: the recommended option.) (a) one `read(max-points) -> result<list<u8>, error-code>`
      with 4 bytes per point (docs/device-layer.md §11.2); (b) `poll` plus `x(i)` / `y(i)`,
      `1 + 2n` host calls per frame; (c) a `record`, which changes the subset of
      docs/abi-spec.md §2. **Recommended: (a)**
- [x] **§7-3 The package version.** (owner decision 2026-11-01: the recommended option.) (a) add `touch` to `wasmicon:device@0.1.0`, since apps
      that import only `display` do not change; (b) move to `0.2.0`. **Recommended: (a)**
- [x] **§7-4 Coordinates and calibration.** (owner decision 2026-11-01: the recommended option.) Pixels of the display after its rotation, with
      the XPT2046 calibration in `[board.<name>.touch]` (docs/device-layer.md §11.3).
      **Recommended as written**
- [x] **§7-5 At most 8 points per read** (owner decision 2026-11-01). Whatever `max-points`
      asks for, a port returns at most 8 points, 32 bytes, so the trace writes every point in
      full and a hardware trace replays (docs/abi-spec.md §7, docs/device-layer.md §11.5). A
      compile-time assert in `ports/common` ties `MAX_TOUCH_POINTS` to `TRACE_BYTES_IN_FULL`

### Implementation

- [x] (1) WIT, generator and bindings; the recorded app hashes do not move (2026-11-01).
      `wit-device/touch.wit`, Rust `touch::Panel` and AssemblyScript `Panel` wrappers, the
      docs/abi-spec.md §7 table. Every port refuses the imports at instantiate and
      `Interfaces::touch` is false everywhere until a backend exists. D-10 changes with the
      trace rule in (2)
- [x] (2) Host `mock` with a script, trace rule, `check` / `deploy` refusal,
      `apps/touch-demo-rs`, host trace tests (2026-11-01). `wasmicon run --touch-script`,
      `wasmicon trace replay --touch`; `touch.panel.read` is traced as a read call. §7-1 (a) is
      built as a replay, as I2C sensor readings are (proposed to the owner on 2026-11-01, who
      said to go on with this stage): a board trace replayed on the host is equal, and
      docs/decisions.md D-10 does not change
      (docs/device-layer.md §11.5). **Moved to (3):** `[board.<name>.touch]` and the config
      slot `@touch=` line; they matter only once a board has a backend. **Done in (4)**,
      for `tab5` only
- [ ] (3) `xpt2046` backend on the ESP32-S3, then the Pico 2 W (shared SPI bus, clock
      switch per read), with its keys in `[board.<name>.touch]` and the `@touch=` line.
      **ESP32-S3 done and run** (2026-11-01, docs/verification-report.md §39): T_CS 16,
      T_IRQ 17, the panel's SDO unconnected, calibration measured with drawn crosses,
      the board's trace equal to the host's with the reads replayed. **Open:** the Pico
      2 W (the profile does not list `xpt2046` yet), and rotations other than 90
- [x] (4) `tab5` touch backend on the ESP32-P4, before (3) at the owner's request
      (2026-11-01). The GT911 of the ILI9881C panel on the internal I2C, woken by an INT
      pulse at `open`, then polled (docs/device-layer.md §11.4); `[board.esp32p4.touch]`,
      config slot version 3 with `@touch=tab5` (docs/app-workflow.md §3.9);
      `apps/touch-demo-rs` has the Tab5 entries. **Run on the Tab5** (2026-11-01,
      docs/verification-report.md §38): GT911 at 0x14, one- and two-point reads, the
      board's trace equal to the host's with the reads replayed
- [ ] (5) Run the review fixes on hardware (commit 9cb5623, 2026-11-02; none of it has
      run on a board yet):
      - Tab5: `apps/touch-demo-rs` as before, and once with a frame longer than 128 ms
        (a sleep per frame), which before the fix never saw a touch: a read after such
        a gap now waits up to 24 ms for a fresh GT911 report (docs/device-layer.md §11.4)
      - ESP32-S3: `apps/touch-demo-rs` as before (points, CLEAR, DONE), and the trace
        still equal to the host's. Following a finger with PENIRQ stuck high is covered
        only by `ports/common/tests/xpt2046.rs`
- [ ] (6) Find why touches went unseen for minutes on the ESP32-S3 while the panel's SDO
      was also on MISO (docs/verification-report.md §39). The idle sample every 16th
      read is a fallback, not a fix
- [ ] (7) Review findings left for later (`/code-review` of the touch branch, 2026-11-02):
      - `Hal::with_touch` builds the XPT2046 backend from the display entry, so it must
        follow `with_display`; take both in one call, or derive the backend at `open`
      - each XPT2046 read closes and reopens the SPI bus twice to switch its clock (on
        the ESP32-S3 that also reconfigures SCK, MOSI and MISO); a `Board` method that
        changes only the clock would avoid it
      - `touch_reads` in `tools/wasmicon-cli/src/trace.rs` copies `i2c_reads`;
        `describe_touch` / `describe_display` in `tools/wasmicon-cli/src/pack.rs` format
        the whole banner to cut one entry out, into a fixed 256-byte buffer
      - `TouchConfig::Tab5` reserves GPIO 23 as a literal, unrelated to `p.GPIO23` in
        `ports/esp32p4/src/main.rs`; a shared constant or a test should tie them
      - rp2040, rp2350 and esp32c5 parse an `@touch=` line and print it in the boot
        line, but do not call `with_touch`, so its pins are not reserved. Not reachable
        through the CLI, whose profiles refuse the entry

---

## 8. Firmware manager (`wasmicon fw`)

**The design is owned by `docs/firmware-manager.md`. Only remaining work and open questions live here.**
Proposed on 2026-10-29 from a discussion with the owner: a firmware manager in the CLI in
the style of `mise` / `nvm`, common firmware on GitHub Releases, firmware with chosen
backends built locally and managed the same way, and a build pin per project. **The owner
adopted it on 2026-11-30 and decided §8-1 ... §8-11 as recommended** (docs/decisions.md
A-15). Stages (1), (3) and (4) are mostly implemented, and of stage (5) the backend features; no release has
been published yet (see Implementation below). Brought up to date with main on 2026-11-30: the JIT tier made
`jit` a second variant feature (§8-11), and getting a JIT firmware from the CLI waits for
this manager (the owner, 2026-11-30; §4).

### Decisions (the owner, 2026-11-30; the text cites them as §8-1 ... §8-11)

- [x] **§8-1 Adopt a firmware manager?** docs/app-workflow.md §3.8 says "What is needed is
      not a firmware package manager". The proposal keeps its reasoning (compatibility is
      judged per axis; the version is never an input to it) and adds install, flash and
      pin on top (docs/firmware-manager.md §3). Adopting it changes docs/app-workflow.md
      §3.8, §4.2, §4.5, §4.6 and §5 (listed in docs/firmware-manager.md §11).
      -> **Adopted**
- [x] **§8-2 A pin names one release build exactly.** `[firmware] version` and `variant` in
      `wasmicon.toml`, optional, no ranges; it is compared as a build ID (board x version x
      variant x backends x source, docs/firmware-manager.md §4, §5), never used to judge
      compatibility. -> **Decided:** as proposed
- [x] **§8-3 One version for every port, enforced.** Answers §5-8. Each port's
      `Cargo.toml` carries its own version; the release job fails when any differs from
      the tag. The firmware reports a build name embedded at build time instead of the bare
      `CARGO_PKG_VERSION` (docs/firmware-manager.md §4). -> **Decided:** yes
- [x] **§8-4 May a project pin a local build?** A local build exists only on the machine
      that built it, so a teammate cannot get it from the pin. Options: (a) pins name
      releases only; (b) a local pin is allowed and `wasmicon.toml` also records the
      backend set and commit, so `fw build` can rebuild it elsewhere. -> **Decided:** (a) first
- [x] **§8-5 `deploy` when the board's build differs from the pin: stop or warn?**
      -> **Decided:** stop before writing anything and name `wasmicon fw flash`; never flash
      firmware as a side effect (docs/firmware-manager.md §2, §5)
- [x] **§8-6 How the CLI reads the board's build ID** (docs/firmware-manager.md §6). The
      identity line is printed once at boot on the trace UART, which on the Pico family is
      a separate adapter and silent in BOOTSEL; `info` is stage 2. Options: (a) read the
      image in the flasher session (`esp_app_desc` through `espflash read-flash`, picotool
      binary info); (b) wait for `info`; (c) reset and read the identity line. Also: what
      `deploy` does with a pin when the ID cannot be read. -> **Decided:** (a), and stop
- [x] **§8-7 Where installed firmware lives.** `~/.wasmicon/firmware/`, keyed by build ID
      (docs/firmware-manager.md §11), or the platform's data directory (XDG on Linux,
      `~/Library/Application Support` on macOS). -> **Decided:** `~/.wasmicon`, one place on
      every OS, as `mise` and `nvm` do
- [x] **§8-8 What an ESP release file holds.** It must carry the bootloader and the
      partition table for a new board, and must not pad to the end of flash, or it erases
      the slots (docs/firmware-manager.md §10). Options: the ELF, flashed with
      `espflash flash` (the case docs/verification-report.md §10 checked), or a merged image
      with `--skip-padding` (not checked). -> **Decided:** the ELF. **Extended** (owner,
      2026-12-12): each ESP build of a release also ships its flash set, the bootloader,
      the partition table and the app image cut from one `espflash save-image --merge
      --skip-padding` run, listed with their offsets in manifest.toml (format 2,
      `fw::espset`), so Wasmicon Studio can write them with esptool-js. The ELF stays what
      `fw install`, `fw flash` and `monitor` use. The sectors 0x9000..0x10000 are never
      written. Adopted defaults while §8-15 ... §8-17 are open
- [x] **§8-9 Backends as Cargo features** (`backend-ili9341`, `backend-tab5`, default on).
      `fw build` passes `--no-default-features` plus the variant and the chosen backends;
      `psram` stays a board profile and the diagnostic features stay out of `fw`
      (docs/firmware-manager.md §8). -> **Decided:** as proposed
- [x] **§8-10 Dirty source trees get no build ID.** `fw build --source` of a dirty tree can be
      flashed but is not stored or pinnable (docs/firmware-manager.md §8). -> **Decided:** as
      proposed
- [x] **§8-11 Which JIT variants does a release ship?** The JIT is the `jit` feature, off by
      default (docs/decisions.md A-14), and the owner asked that the CLI download or build a
      firmware with it when an app sets `[runtime] jit = true`. Options: (a) every board
      ships `trace`, `trace+jit`, `notrace` and `notrace+jit`, and `fw install` picks the
      `+jit` one for a JIT project; (b) every release firmware carries the JIT (about 34 KB
      of text each; the feature stays for local builds only), so releases split by trace
      alone. -> **Decided:** (a), as the owner described it

- [ ] **§8-12 Pico release files: ELF only, or UF2 too?** Every release file is an ELF
      (an adopted default, 2026-11-30): `picotool load` takes an ELF and keeps the binary
      info `fw current` reads, and the CI runner has no picotool to make a UF2. A UF2
      would let a Pico be flashed by dropping the file on its BOOTSEL drive, with no
      tool; it needs a converter in the release job (picotool, or the CLI's own UF2
      writer, `pack::uf2`)
- [x] **§8-13 Should a hand build name itself apart from the release?** A firmware built
      from the source tree without `WASMICON_BUILD` names itself by the package version,
      the release's own name, so a `[firmware]` pin on 0.1.0 accepts it. Naming it
      `0.1.0+dev` would close that, but the RTT capture relies on the shared name to find
      the installed release's ELF for a hand build (`monitor::board_elf`), which would
      then need `--elf`. -> **Decided** (owner, 2026-12-07): `<package version>+dev`; the
      RTT capture of a hand build asks for `--elf` and names the file the port's build
      leaves
- [ ] **§8-15 Flash size of an ESP flash set.** The set is made for the profile's flash
      (where its assets slot ends: 8 MB for the ESP32-S3 boards, 16 MB for the C5 and P4),
      an adopted default; `espflash flash` of the ELF writes the size it detects instead,
      so the bootloader header and the partition table differ on a larger chip. Studio
      refuses a chip with less flash than the set declares. Option: detect the size when
      flashing and patch the bootloader header (its hash too) and the partition table
- [ ] **§8-16 Flash of the ESP32-S3-Touch-LCD-2.** Its schematic says 16 MB, not measured;
      its profile and its flash set use the Freenove board's 8 MB
- [ ] **§8-17 ESP32-P4 v3.0 silicon.** The port is linked for silicon before v3.0
      (ports/esp32p4/pre-v3.x); the image accepts v1.0 to v1.99 and Studio refuses another
      revision before writing. Supporting v3 needs a second build
- [x] **§8-14 Which backends does `fw build` take?** -> **Decided** (owner, 2026-12-07):
      every backend of the board by default; `--backends <list>` by hand, and
      `--backends auto` from the project (the interfaces the app's Wasm imports and the
      drivers its `[board.<name>.*]` tables name), asked for, never the default, since it
      makes a firmware per app. `deploy` never builds; it stops before writing when the
      board's build lacks a driver the app opens. Pins stay releases only (§8-4).
      Order: the `+dev` name (§8-13), the `deploy` check, `fw build`, then `auto`
      (docs/firmware-manager.md §8)
### Implementation

- [x] (1) Checks that need no decision (2026-11-30): a firmware that reaches the app slot
      fails the link of rp2040 and rp2350 (`ASSERT` in `memory.x`) and is not flashed by
      the ESP ports' cargo runner, `tools/flash-esp.sh`, which measures the image espflash
      would write against 960 KiB (docs/firmware-manager.md §10);
      `ports/common/tests/fw_end.rs` ties both to the profiles. `deploy` and `assets
      write` take `--ser` for picotool (docs/firmware-manager.md §2). The test that holds
      the longest identity line under its buffer exists (`ports/common/tests/identity.rs`).
      Not run on a board: flashing through the new runner, and `--ser` with two Picos
- [ ] (2) Hardware: whether UF2 / `picotool load` of the firmware keeps the app, config and
      assets slots on the Pico family; the same for the ESP file of §8-8 if it is not the ELF
- [ ] (3) Release job (§5-7, §8-3, §8-8) and manifest; `fw list`, `fw install`, `fw flash`,
      `fw current` (§8-6)
    - [x] `fw release-build` / `fw manifest` and .github/workflows/release.yml (a tag
          `v<version>` publishes the release; by hand it keeps an artifact). Every
          release file is an ELF, the Pico ones too: an adopted default (picotool takes
          ELFs and keeps their binary info; the runner has no picotool for UF2).
          Built and gathered locally for rp2350 and esp32c5. **The workflow has not
          run**: no tag was pushed and it was not dispatched
    - [x] `fw install` (curl, SHA-256 checked), `fw list`, `fw flash`, `fw current`
          (`espflash read-flash` of the app descriptor, `picotool info -f`). Tested
          against a stand-in release and real release files; **not run on a board,
          and no download from GitHub yet** (no release exists)
    - [ ] `fw list --remote` (the releases on GitHub)
    - [x] The build name and ID embedded at build time (docs/firmware-manager.md §4):
          `picotool info` reads them from the rp2040 and rp2350 ELFs, and they sit in
          the app descriptor of the esp32s3 and esp32c5 images. Not run on a board
          (the rp2040 `.boot_info` section is new there)
    - [x] **The default variant is `notrace`** (the owner, 2026-12-04: Wasmicon puts
          speed first; docs/decisions.md A-20). No port has `trace` in `default`; `fw install`
          without `--variant` takes `notrace` (`notrace+jit` with `[runtime] jit`) and
          names `--variant trace`; `deploy --monitor` and `monitor --board` refuse a
          `notrace` build ID and an `--elf` without `_SEGGER_RTT` before flashing, and
          stop at a `trace=off` identity line, each naming `fw install --variant trace` /
          `fw flash` or `--features trace`. CI lints and builds the default and
          `--features trace` on every port job, and lints `trace,jit` (the P4 also
          `trace,psram`), which the flip had left unchecked. The default build's native stack: S3
          25,120 -> 25,144 B, C5 19,676 -> 19,680 B (the RTT buffers were in `dram2`),
          above the 17,000 B floor. Tested with the CLI's tests only; **not run on a
          board**
    - [ ] Hardware: on each board, `deploy --monitor` against a `notrace` firmware (the
          refusal before flashing on an ESP board, the stop at the identity line on a
          Pico), and `deploy` without `--monitor` plus `monitor --console` showing the
          guest `log` on a `notrace` build
    - [x] Hardware: `deploy --monitor --elf <trace ELF>` and `monitor --board <esp> --elf`
          on an ESP board that runs a `notrace` build: the build ID is now read with
          `--elf` too (`espflash read-flash --after no-reset`), so this is refused before
          flashing and the board is reset. Done on the ESP32-P4, with a trace build
          still captured (docs/verification-report.md §78)
    - [ ] `deploy --monitor` on a Pico, and on an ESP board with `--uart`, reads no build
          ID before writing: a `notrace` firmware is found only at its `trace=off`
          identity line, after the app is written and the board reset. `fw::current::read`
          could read it first (`picotool info -f`, `espflash read-flash`), but on the Pico
          that reboots the old firmware into its app around the UART0 port `deploy` opens
          before flashing; on an ESP board read through a USB-serial bridge it is a new
          `espflash read-flash` that has not been run there. Needs a board to settle the
          ordering; overlaps stage (4) below
- [ ] (4) `check` / `deploy` read the axes and `Config` from the manifest (docs/firmware-manager.md
      §7); the `[firmware]` pin (§8-2, §8-5); the warning on flashing an older build over a
      newer config slot; `deploy` stops before writing a `[runtime] jit` app to a build
      without the JIT, instead of the `--monitor` check (docs/firmware-manager.md §6)
    - [x] (2026-11-30) `[firmware] version` / `variant` in `wasmicon.toml` (releases only;
          the JIT from `[runtime] jit`). With the pinned build's manifest installed,
          `check` and `deploy` judge against its `Config`, arena and scratch, refuse its
          ABI if it differs, and `deploy` refuses a config slot or app slot format newer
          than it reads; without it they use the built-in profile and say so
    - [x] `deploy` reads the board's build only for a pinned or JIT project (others make
          exactly the calls of before) and stops before writing on a build other than the
          pin, an unreadable board with a pin, or a build without the JIT for a JIT app;
          an unreadable board without a pin keeps the note and the `--monitor` check.
          `fw install` without a version and `fw flash` without a build take the pin;
          the pinned variant defaults to `notrace`, as `fw install` does (A-20). With
          the RTT capture, the read keeps the ESP chip halted as the capture's own read
          does, and a stop restarts it. **Not run on a board**: the read before the
          write (an extra espflash connect, which resets or halts the chip; `picotool
          info -f`, which reboots a running rp2350 firmware into BOOTSEL and back) has
          not been tried
    - [ ] The warning when `fw flash` puts a build over a config slot newer than it reads:
          needs a read of the config slot header through the flasher, not written yet
- [ ] (5) Backends as Cargo features with `display_drivers` derived from them; `fw build`
      (§8-9, §8-10)
    - [x] The display backends as Cargo features, default on (docs/firmware-manager.md §8):
          `backend-ili9341` and `backend-st7789` on every port with a display,
          `backend-tab5` on the ESP32-P4; the firmware links `display` / `touch` only
          with one of its drivers built in and marks a config slot entry for a missing
          one on the boot line; `fw release-build` keeps every backend. Linted on every
          port with none, each alone and all; sizes measured. On the ESP32-S3 (2026-12-07)
          a build with no display driver drops `display` / `touch` from `if=`, marks the
          `ili9341` entry ` (not in this firmware)` and refuses display-demo-rs at
          instantiate (`unknown import`; docs/verification-report.md §82); the default build was not
          checked with a panel
    - [x] A build by hand names itself `<version>+dev` (§8-13), so a pin refuses it and
          the RTT capture asks for `--elf`. Checked: an rp2350 build embeds `0.1.0+dev`,
          and `0.1.0` with `WASMICON_BUILD=0.1.0`. On the ESP32-S3 (2026-12-07): the
          boot line and `fw current` say `0.1.0+dev`, a pin on 0.1.0 and a JIT app stop
          before writing with the fixes named, and `deploy --monitor` asks for `--elf`,
          then captures over RTT with it
          (docs/verification-report.md §82)
    - [x] `deploy` stops before writing when the board's build, by its manifest, lacks a
          driver the app opens (`deploy::driver_gate`, §8-14), and says so when it has no
          manifest of the build. Only where `deploy` reads the board already (a pin or
          `[runtime] jit`). Tested on made-up manifests: every manifest there is now is a
          release's, with every driver, so it has not stopped on a real firmware. On the
          ESP32-S3 the note for a build without a manifest was printed (2026-12-07)
    - [ ] A hand build is judged by `check` against the full driver list (no manifest
          says what it has); `deploy` says it did not check
    - [x] `fw build --backends <list>|none` (2026-12-07): a `+local.<hash>` build name, the
          ELF and a manifest that lists its drivers in the store; a dirty tree built as
          `+dev` and not stored; the tag fetched without `--source`. Tested end to end on
          a fake source tree with a stand-in cargo. On the ESP32-S3: `fw build`, `fw list`,
          `fw flash` and `fw current` of local builds, the first real stop of
          `driver_gate`, and the RTT capture finding a local build's ELF without `--elf`
          (docs/verification-report.md §83). **The tag fetch has never run against
          GitHub**: no release tag exists
    - [ ] `fw build --backends auto` (§8-14)
    - [ ] Whether `deploy` should read the board for an app that opens a driver even
          without a pin or the JIT: one more flasher session per deploy. On the ESP32-S3 a
          plain project wrote an ILI9341 app onto an ST7789-only local build unchecked,
          and the app found no display at run time (docs/verification-report.md §83). A
          question for the owner

## 9. Sensors (`wasmicon:device/sensor`)

**The design is a draft in docs/sensor-proposal.md.** The owner's direction of 2026-12-07:
a sensor that Wasmicon supports is read through a device API, and one it does not support
stays in the guest over the HAL. It changes docs/decisions.md D-13. Nothing is decided or
implemented.

### Open questions (owner decisions; the text cites them as §9-1 ... §9-7)

- [ ] **§9-1 Change D-13 to admit supported sensors.** D-13 admits only devices that no
      HAL interface reaches; an I2C sensor is reachable. **Recommended:** yes, with the
      wording of docs/sensor-proposal.md §2
- [ ] **§9-2 Shape of the interface.** (a) one `sensor` interface with `quantities` flags
      and one `read` per measurement; (b) one interface per kind (`environment`,
      `motion`); (c) one per chip. With (a) a new chip needs no WIT change and the gate is
      the list of quantities. **Recommended:** (a) (docs/sensor-proposal.md §3)
- [ ] **§9-3 Values.** `s32`, high byte first, in hundredths for temperature and humidity;
      the `sht4x` backend uses the formulas of apps/README.md §1. **Recommended:** as written
- [ ] **§9-4 Sharing the I2C bus with the guest.** `ports/common` counts the users of a bus
      and only the last one closes it; a backend switches speed for its own transaction;
      guest traffic to a configured sensor address is allowed. **Recommended:** as written
      (docs/sensor-proposal.md §5)
- [ ] **§9-5 Package version.** Add `sensor` to `wasmicon:device@0.1.0`, as touch was
      (§7-3). **Recommended:** yes, while the project has no users
- [ ] **§9-6 Trace.** `sensor.device.read` joins the read calls of docs/abi-spec.md §9 and
      gets a replay (`trace replay --sensor`, `run --sensor-script`), as touch did; the
      backend's I2C traffic is not traced. **Recommended:** confirm that this is not a
      format change
- [ ] **§9-7 Sensor backends in a release.** Every backend until the size forces a choice,
      then the backend features of §8-9 and `fw build`. **Recommended:** as written

### Implementation (not started; stages of docs/sensor-proposal.md §9)

- [ ] (1) WIT, generator and bindings; whether the ESP ports can reopen an open I2C bus at
      another speed
- [ ] (2) Host: `mock` with a script, the trace rule, the replay, `check` / `deploy`
      refusal, the bus count, `sensor-demo-rs`, host trace tests
- [ ] (3) `sht4x` on the ESP32-S3 and the Pico 2 W (hardware)
- [ ] (4) A second chip of another vendor

## 10. Wasmicon Studio (`studio/`)

A browser development environment: projects, a Monaco editor with Vim mode, a command
palette, the visual `wasmicon.toml` editor with a GPIO diagram, the AssemblyScript build,
and the USB console and UART terminals over Web Serial. Chromium-based browsers only
(Web Serial, WebUSB, File System Access). The build, the deploy check and the slot
images are real (the CLI's own code, built for wasm32 as tools/studio-pack); Deploy
(`wasmicon deploy`: the app and config slots) and the serial terminals are implemented
but not yet run on a board; the firmware releases are read from the deployment, but
none is published yet.

### Open questions (owner decisions; the text cites them as §10-1 ... §10-7)

- [ ] **§10-1 Bindings in a Studio project.** Studio writes the scaffold as `new` does
      when it finds no `bindings/` (`import ... from "@wasmicon/hal"`) and serves the
      bindings itself at `node_modules/@wasmicon/hal/`. This decides nothing about how
      the bindings are published (§5), but it makes `@wasmicon/hal` the name Studio
      projects depend on. **Recommended:** keep it, and publish under that name when §5
      is decided
- [ ] **§10-2 Rust builds.** Rust needs a build server (rustc does not run in the
      browser today). Run one, or keep Studio AssemblyScript-only. **Recommended:**
      AssemblyScript-only until there is a host for the server
- [ ] **§10-3 Japanese UI and the English-only rule.** A `ja` locale file is CJK text,
      which `tools/check-english.sh` rejects. Exempt `studio/src/i18n/ja/` in the check,
      or mark every line `i18n:allow-cjk`. **Recommended:** exempt the directory
- [ ] **§10-4 Board diagrams.** The pin diagram is a GPIO grid from the profiles. A
      drawing of each board's headers needs a verified source per board (datasheet,
      vendor pinout). **Recommended:** add them one board at a time with the source cited
- [ ] **§10-5 Hosting.** Where Studio is served from. The owner plans Cloudflare Workers
      static assets (2026-12-12): the firmware releases go next to Studio under
      `firmware/` (each file is far below the 25 MiB asset limit), and `_headers` can
      make the page cross-origin isolated later. Configured (`studio/wrangler.jsonc`,
      `.github/workflows/studio.yml`); needs the Cloudflare account, the secrets
      `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`, and a first deploy
- [ ] **§10-6 An RP2350 console that says what it is.** In the browser the RP2350's
      console and control ports look the same (§10 (2a)), and the control port sends
      nothing, so Studio knows the console only once output arrives. If the firmware
      sent a line (its identity line) each time a host opens the console (DTR up), Studio
      would know at once. This changes the console behaviour of docs/decisions.md A-11 /
      A-12 and needs a firmware release. **Recommended:** do it with the next firmware
      change to the RP2350's USB
- [ ] **§10-7 What "Run" means in Studio.** Studio's Run deploys to the board and opens
      its console (`wasmicon deploy`, then `wasmicon monitor --console`). In the CLI,
      `wasmicon run` runs the app on the host port with the mock HAL, which is what the
      Studio simulator ((6) below) would do. The same word then names two actions.
      **Recommended:** keep Run for the board, as IDEs use it, and call the simulator
      "Simulate"; or rename the CLI's `run` if the two should match

### Implementation

- [x] (1) `tools/studio-data`: board data and the AssemblyScript scaffold as JSON from the
      profiles and `new::create`, with `--check` in CI
- [x] (2) Workbench, projects in OPFS or a local folder, editor, palette, Vim mode,
      visual `wasmicon.toml` editor, in-browser AssemblyScript build (byte-identical to
      the `asc` CLI on the scaffold), serial terminals (implemented, not run on a board)
- [ ] (2a) Run the Console and UART terminals against boards: the USB console of the
      ESP32-S3 and the RP2350, and a USB-serial adapter on `uart` index 1. The RP2350
      shows two CDC interfaces (console and control channel, docs/decisions.md A-11).
      Web Serial gives no interface number, so Studio narrows the Console's chooser to
      the selected board's USB IDs, marks a port that sends output as the console,
      warns after 3 s of silence that it may be the control port, and reopens a port
      it saw sending (`features/terminal/console-port.ts`); tested against a fake Web
      Serial only. Telling them apart at once needs §10-6
- [x] (3) Deploy (`wasmicon deploy`): esptool-js over Web Serial for the ESP boards,
      PICOBOOT over WebUSB for the RP2350 (with the picotool reset interface of
      docs/decisions.md A-11, A-12), writing the app and config slots `deploy::decide`
      returns. Tested against fakes of the transports only
- [ ] (3a) Deploy from Studio on hardware: ESP32-S3 (the console port hand-off around the
      flash) and RP2350 (the reboot into BOOTSEL and the second device chooser on the
      first flash; WinUSB on Windows)
- [x] (3b) Run: Deploy, then the Console opens on a port already granted with the
      board's USB IDs (one seen sending first; the click that would allow the chooser is
      over by then), waiting up to 6 s for the board to come back after its reset.
      Otherwise the Console asks for Connect. Tested against fakes of the transports and
      Web Serial only
- [ ] (3c) Run on hardware: that the ESP32-S3's USB-Serial-JTAG and the RP2350's console
      come back as a granted port after the reset, within the wait, and that the first
      lines of the app show
- [x] (4) `check` and the slot images in the browser: `wasmicon-cli` builds without its
      `host` feature for wasm32, and tools/studio-pack exposes `deploy::decide`
- [ ] (4a) Use the wasm32 check for the visual editor's findings in place of the
      advisory TypeScript checks
- [x] (4b) The visual editor lists one card per board (pin picture or grid, wiring,
      buses, display and touch) and adds boards. The picture of a board's headers comes
      from `tools/studio-data/layouts/` for the Pico 2 W, the Freenove ESP32-S3, the
      ESP32-S3-Touch-LCD-2 (back view, as Waveshare draws it) and the ESP32-C5 kit, from
      the makers' pinouts and schematics; not compared with the boards themselves
- [ ] (4c) A layout for the M5Stack Tab5 (esp32p4): no source says which corner of the
      M5-Bus is pin 1, or which row of ExtPort1 faces the display; check on the board.
      RP2040 (Pico WH) has none either
- [x] (5a) RP2350 firmware from a file: an ELF or UF2 is read into the sectors
      `picotool load` writes (checked against `picotool info` and `picotool uf2
      convert` on the built port), refused unless its binary-info build ID names the
      board and it ends below the app slot, and written over PICOBOOT
- [ ] (5b) Flash a firmware file from Studio on hardware, and check on the board that
      the app, config and assets slots survive it (docs/firmware-manager.md §10)
- [x] (5c) ESP32 firmware from Studio: `fw release-build` writes each ESP build's flash
      set (§8-8) and Studio writes it with esptool-js after checking the files against
      manifest.toml (size, SHA-256), the build ID in the app image, the chip, the flash
      size and (P4) the silicon revision. The cut was checked against espflash's own app
      image, and Studio read a manifest the CLI wrote for a real ESP32-S3 build; tested
      against a fake esptool-js only. `fw build` (local builds) makes no flash set yet
- [ ] (5d) ESP32 firmware from Studio on hardware: the three files written, the board
      boots, and the app, config and assets slots and 0x9000..0x10000 survive
- [x] (5e) Firmware releases in Studio: the deployment serves `firmware/index.json` and
      each release's `manifest.toml` and files (laid out by `studio/scripts/firmware-site.mjs`,
      which checks every file against its manifest). Install downloads one build into
      the browser's Cache Storage, checks size and SHA-256, then the checks of (5a) or
      (5c); Flash writes it. Checked in headless Chrome against a local `fw release-build`
      of the rp2350, esp32c5 and esp32s3 (every build prepared with no problem; Flash
      reached the PICOBOOT connect step); not run on a board
- [ ] (5f) Publish: the first release tag, and the first run of the `studio` workflow,
      which downloads the releases (`gh release download`), runs `firmware-site.mjs` and
      deploys Studio with `wrangler deploy` (§10-5). Checked locally: the build under
      `wrangler dev` serves the headers, a missing file as 404, and a local release that
      Studio lists; the workflow itself has not run
- [ ] (5) The build ID read from the board (`fw current`), so "On the board" is not only
      what Studio flashed in this session
- [ ] (6) Simulator: the host port built for wasm32, running the app with the mock HAL
- [ ] (7) A Japanese locale (after §10-3)
