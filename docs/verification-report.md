# Wasmicon verification report

Created: 2026-09-10 / Subject: **the commit that contains this report** (the point where the Phase 6 tools were added)

The report cannot contain its own commit hash; use `git log --oneline -- docs/verification-report.md`
to find the commit that first added this file.

The deliverable of docs/handoff.md §5 Phase 6. It separates **what has been verified, and how far**, from
**what has not been verified yet**.

---

## 0. Conclusion

| Item | Status |
|---|---|
| Runtime Wasm spec compliance (spec testsuite) | **Achieved** |
| Interpreter correctness (differential against wasmtime) | **Achieved** |
| Rust and AS versions produce the same host call sequence | **Achieved** (on host, success and failure paths) |
| GPIO / SPI / ILI9341 drawing works on RP2350 hardware | **Achieved** (2026-09-26, `lcd-demo-rs`. §6) |
| Host call trace matches on ESP32-S3 hardware | **Achieved** (2026-09-26, 14,352 lines identical. §7) |
| ILI9341 shows an image on ESP32-S3 hardware | **Achieved** (2026-09-26. §7) |
| The same binary produces the same trace on 2 boards | **Achieved** (2026-09-26, RP2350 and ESP32-S3. §6 / §7) |
| I2C (SHT40) reads on RP2350 / ESP32-S3 hardware | **Achieved** (2026-10-05, sensor-display-rs. §11) |
| With the values the board read, drawing the values (including f32) matches host | **Achieved** (2026-10-07, ESP32-S3 / Pico 2 W x Rust / AS, all 4. §12) |
| Display works in all 4 combinations (Rust/AS x 2 boards) | **Achieved** (2026-10-07, ESP32-S3 and Pico 2 W. §12) |

**The original goal is reached (owner decision, 2026-10-07).** sensor-display runs on both boards; the traces
match across the two boards up to the sensor read, and after the read each board matches host in full (§11 / §12).

**The evaluation board changed on 2026-10-07** (owner decision). The second board went from Pico WH (RP2040) to
**Pico 2 W (RP2350)**; RP2040 is no longer evaluated. The RP2040 statements below stay as the record of the time.

**Phase 6's "the same binary produces the same trace on two boards" is met.**
**The four-way display (Phase 5) was also met on 2026-10-07.** I2C read the SHT40 on two boards on
2026-10-05 (§11), and all four combinations of Rust / AS x 2 boards matched in full the trace of the host fed with
the response the board read (§12). What remains is the Phase 4 blink, and how to treat the sensor-display
trace, which cannot be compared directly across the two boards -> docs/TODO.md §1.3.

On 2026-09-26 SPI2 was implemented in `ports/esp32s3`, and the **same `lcd_demo_rs.wasm`** as on RP2350
(SHA-256 `fc470947...`) ran on hardware. **The host call trace was identical, 14,352 lines**, the same count
and content as the RP2350 measurement. **An image appeared on the screen too.** So **Phase 6's "the same
binary produces the same host call sequence on two boards" is reached on hardware** (§6 / §7).

Along the way the ESP32-S3 port had one real bug (the value of `GPIO_FUNCn_OUT_SEL`). It was **the kind of
failure that an identical trace cannot detect**, so §7 keeps the whole story.

---

## 1. Runtime spec compliance

**22507 commands pass** in the 74 core files of the WebAssembly spec testsuite (pinned SHA `34f1f40`).

- Subject: `FILES` in `runtime/tests/spec.rs`
- Excluded: 11 categories (SIMD / GC / EH / tail-call / multi-memory / memory64 / linking and others) listed
  with reasons in `EXCLUDED` in the same file
- 548 skipped: mostly `(module quote ...)` text-format modules. There is no WAT parser, so they cannot be
  handled. The binary-format equivalents are executed

The hand-written floats (`sqrt` / `floor` / `nearest` and others that `no_std` lacks) were separately confirmed
to match std bit for bit on 400,000 random inputs (`runtime/tests/float.rs`).
**That is a match on the host (AArch64)**; a match on RP2040, which falls back to soft-float, or on Xtensa,
which has an f32-only FPU, is not confirmed.

## 2. Interpreter correctness (differential against wasmtime)

For all four guests in `apps/`, **the same `.wasm` was run on our interpreter and on wasmtime 45, and the traces
are identical** (`verify/differential/tests/agree.rs`).

The key is that **the HAL is shared**. `wasmicon-port`'s `Hal` implements `wasmicon_core::Resolver`, but its
`call` does not depend on the engine (it only touches the argument slots and a slice of guest memory). The same
`Hal` is driven from wasmtime too, so a difference in the traces would be a **difference between engines**, that
is, a bug in our interpreter.

This verification works independently of hardware and covers the fixed-point arithmetic, the single f32
operation, and the order of more than 1200 host calls.

## 3. Rust and AS versions match

Both guests run in `ports/host` and **the full traces are identical**.

| Guest | Lines | Path |
|---|---|---|
| blink | 22 | success |
| sensor-display | 4183 | success (1215 before the screen redesign of 2026-10-05) |
| sensor-display | short | SPI returns `unsupported` (mimics the state of the hardware ports) |
| sensor-display | short | sensor does not respond |

By docs/abi-spec.md §9, `time` does not appear in the trace, so **full identity is exactly the definition in
docs/handoff.md §2-10 (now docs/decisions.md D-10): "every host call and result except `time` matches"**.
The `spi.write` trace is the CRC-32 of the data, so a match means "the pixels being sent are identical".

The failure paths are checked too because the SPI of `ports/rp2040` and the I2C of all three ports still return
`unsupported` (SPI is implemented on both rp2350 and esp32s3). Aligning only the success path would make the
comparison meaningless the moment it is taken to hardware.

## 4. Not yet verified

### 4.1 Running on hardware

**RP2350 (§6) and ESP32-S3 (§7) are verified on hardware. RP2040 builds but has never been flashed.**

- RP2040 GPIO is written through registers directly (SIO / IO_BANK0 / PADS_BANK0); it type-checks but nothing
  has been observed. "blink does not light" should be expected as the first thing to happen on hardware
- The I2C / SPI of `ports/rp2040` return `unsupported` (not evaluated. 2026-10-07). The I2C of
  `ports/rp2350` / `ports/esp32s3` **read the SHT40 on hardware on 2026-10-05** (§11). sensor-display-rs was
  confirmed up to the display on both boards. **The AS version has not run on hardware yet** [Stale as of 2026-10-19: the AS version ran on both boards on 2026-10-07; see §12.]
- SPI2 and GPIO of `ports/esp32s3` worked on hardware (§7). But **a host call match only says that "the guest
  passed the right bytes to the HAL".** Whether the register writes reach the pads does not show in the trace.
  The bug in §7 hit exactly that
- Of the wiring in docs/abi-spec.md §8, the RP2350 SPI / LCD side (`lcd-cs` / `lcd-dc` / `lcd-rst`,
  SCK=GP18 / MOSI=GP19) was confirmed on hardware (§6). I2C was confirmed on RP2350
  (SDA=GP4 / SCL=GP5) and ESP32-S3 (SDA=GPIO8 / SCL=GPIO9) (§11).
  **`led` and RP2040 are still unconfirmed by the owner**

### 4.2 Floating-point match between boards

The temperature bar computation, the only place sensor-display uses f32, **has been confirmed to match on one
platform only, the host**. [Stale as of 2026-10-19: it matched on both boards with the responses each board read; see §12.] RP2040 uses `compiler_builtins` soft-float, and ESP32-S3 and RP2350 have an f32-only
hardware FPU (denormal handling depends on configuration), so this is the real measurement target of Phase 6.

RP2350 is built with the hard-float ABI (`thumbv8m.main-none-eabihf`). The DCP that speeds up f64 is not used
(enabling `dcp-fast-f64` of `rp235x-hal` replaces `__aeabi_dadd` / `__aeabi_dmul`, and the results have not
been checked for a match).

### 4.3 Recorded I2C responses

**Replaced on 2026-10-07 with responses recorded from the SHT40 on hardware (T=25.63°C / RH=74.49%)** (§12).
Until then it was synthetic data giving T=23.44°C / RH=51.08%.
(The bytes were still from the SHT31 days. The response format and CRC-8 are the same for SHT3x / SHT4x and
**only the humidity conversion formula differs**, so the displayed value changed from 45.66% to 51.08%.)

### 4.4 CI

[Stale as of 2026-10-19: CI has six jobs on ubuntu-24.04 and the toolchain is pinned to 1.99.0; see `.github/workflows/ci.yml`.]

**First run on 2026-09-10, all four jobs green** (`v2` branch, ubuntu-latest).

The first attempt failed in the `root` job's clippy. CI's stable was 1.98.0 while the local one was 1.97.1, and
`map_or_identity`, new in 1.98, fired. Fixed; green on the second run.

- `root`: fmt / clippy / spec tests (fetches the testsuite at the pinned SHA and runs it) /
  zero diff of generated files / check-sigs / diff-traces self-test
- `guest`: fmt / clippy / wasm32 build of the apps workspace
- `rp2040`: thumbv6m build
- `differential`: the four differential tests against wasmtime

On 2026-09-22 the `rp2350` job (thumbv8m.main-none-eabihf build) was added. fmt / clippy / build all pass
locally, but **it has not yet been seen running in CI**.

**The match with wasmtime was also confirmed on x86_64 Linux** (local is AArch64 macOS). This is supporting
evidence that the interpreter's match does not depend on the host architecture, but the match across the
RP2040 / Xtensa soft-float is still unverified (§4.2).

`rust-toolchain.toml` floats on `channel = "stable"`. A new clippy lint or a change in rustfmt output can make
CI fail suddenly (which is exactly what happened here). **Whether to pin it is open.**

---

## 5. Procedure for verifying on hardware

1. Implement I2C / SPI in `ports/rp2040` / `ports/rp2350` / `ports/esp32s3`
   (**SPI is done on both rp2350 and esp32s3. I2C and rp2040 remain**) [Stale as of 2026-10-19: I2C is done on both boards; see §11.]
2. Check the wiring in docs/abi-spec.md §8 and align the role-name table with the hardware
3. Flash
   - RP2040: `picotool load` the ELF, or make a UF2 with `elf2uf2-rs` and use BOOTSEL
   - RP2350: `picotool load -u -v -x -t elf` with the ELF (RP2350 needs picotool 2.0 or later.
     `elf2uf2-rs` is for RP2040 and does not work)
   - ESP32-S3: `sh ports/esp32s3/build.sh run --release` (espflash)
4. Capture serial (115200 8N1 in all cases) to a file
   - RP2040 / RP2350: UART0 (GP0=TX, GP1=RX)
   - ESP32-S3: UART0 (GPIO43/44; the Freenove board's `USB-UART` port is wired straight through the USB-serial
     bridge. The output of `espflash flash --monitor` can be captured as-is).
     **The bridge chip varies between units** (the official schematic has a CP2102N, but the board on hand has
     a CH343 and shows up as `/dev/cu.usbmodem*` on macOS. See the conditions table in §7).
     Do not hard-code the device name; check with `ls /dev/cu.usb*`
5. Cross-check: `sh verify/diff-traces.sh pico.log esp32s3.log`
   - the banner and the guest's `[wasm]` lines are dropped automatically
   - `time` does not appear in the trace, and GPIO numbers looked up by role are already normalized to
     `role:led`, so no further processing is needed
6. Record the SHT4x responses from hardware and replace `verify/sht4x-replay.txt`

### 5.1 Measuring the two-board match with the LCD alone (the path that does not wait for I2C)

`lcd-demo-rs` uses only SPI and GPIO. SPI is implemented on both rp2350 and esp32s3, so **Phase 6's "same
binary, same trace" can be measured on the LCD side first, without waiting for I2C**. Build the guest once and
flash the same one to both boards.

**The built-in apps were removed on 2026-10-07, so `--features guest-lcd-demo` below no longer exists** (kept
as the record of the time). Now the same `.wasm` is `deploy`ed to the slot (`apps/lcd-demo-rs/README.md`).
**The bytes are identical, so the host call sequence is identical**; §9 / §10 confirm the same 14,352-line
match through the slot.

```bash
(cd apps && cargo build --release)
shasum -a 256 apps/target/wasm32-unknown-unknown/release/lcd_demo_rs.wasm
# expected (when this record was taken; Rust 1.97.1):
# fc470947ac08b230ccdc59e04e09aa11105a5c8754efd00533858470f11d2453
# since the toolchain was pinned to 1.99.0 on 2026-10-08 it is 84d6de0f... (same 4,088 B).
# only the code generation changed; the host trace is identical to the 1.97.1 version, 14,352 lines

(cd ports/rp2350 && cargo build --release --features guest-lcd-demo)
picotool load -u -v -x -t elf \
  ports/rp2350/target/thumbv8m.main-none-eabihf/release/wasmicon-rp2350
# -> capture pico.log

sh ports/esp32s3/build.sh run --release --features guest-lcd-demo | tee esp32s3.log
# if the monitor adds colors or prefixes and diff-traces.sh cannot get even 1 line, see
# apps/lcd-demo-rs/README.md (capturing a trace to a file)

sh verify/diff-traces.sh pico.log esp32s3.log
```

`lcd-demo-rs` does not use f32, so **a match here moves the floating point of §4.2 forward by nothing**. It
only says that the SPI bytes (the CRC-32 of `spi.write`) and the GPIO order are the same on the two boards.

---

> **Historical record.** Kept as written at the time and translated from Japanese; section numbers are stable. Current rules: `docs/decisions.md`. Current status: `README.md`, `docs/TODO.md`.

## 6. RP2350 hardware measurement (2026-09-26)

The record of the first run of `ports/rp2350` on hardware. **Not the Phase 6 completion criterion itself**
(that one is defined on two boards; docs/handoff.md §5). Of Phase 5's "the display works", only the display side,
isolated without waiting for the SHT31.
(At the time of this measurement decision 9 was SHT31/SHT30. The sensor was changed to SHT4x on 2026-09-29,
**after this record**. The body of the record is kept as it was.)

### Conditions

| | |
|---|---|
| Board | Raspberry Pi Pico 2 W |
| Guest | `apps/lcd-demo-rs` (Rust). SPI and GPIO only; no I2C |
| Wiring | the defaults of docs/abi-spec.md §8 (CS=GP17 / DC=GP20 / RST=GP21 / SCK=GP18 / MOSI=GP19, MISO not connected) |
| SPI | 16 MHz requested -> 15 MHz actual (`clk_peri` 150 MHz; the round-down rule is `spi_divisors`) |
| Serial | UART0 (GP0/GP1) 115200 8N1, through a CP2102N |
| Flashing | `picotool` 2.3.1, `picotool load -u -v -t elf` -> `picotool reboot -f` |
| Build | `cargo build --release --features guest-lcd-demo` (`trace` enabled) |

### Reproduction

The `host.log` to compare against is made with the host port (`pico.log` is the UART captured as-is; the
banner and log lines may be mixed in).

```bash
(cd apps && cargo build --release)
cargo run -q -p wasmicon-host -- --trace \
  apps/target/wasm32-unknown-unknown/release/lcd_demo_rs.wasm > host.log
sh verify/diff-traces.sh pico.log host.log
```

The host side alone is checked by CI on every run (`lcd_demo_rs_runs_on_host` in
`cargo test -p wasmicon-host --test apps`). The hardware log exists only locally.

### Results

- **The host call trace is identical to the host port.** `sh verify/diff-traces.sh pico.log host.log`
  -> `match: 14352 lines`. **All 3,272 `spi.write` CRC-32 values are the same**, so the bytes
  that reached the ILI9341 match the host model's prediction bit for bit
- Not a single failure status (`pin.open` x 3, `spi.bus.open`, and every following
  `pin.write` / `spi.write` are `< 0`)
- Handles were released in the order `spi` -> `rst` -> `dc` -> `cs` (apps/README.md §4)
- **An image appeared on the screen.** The left end of the color bars is red (the BGR bit of MADCTL is
  right), and the text is readable (the `draw_text` path and the DC wiring are right)

This settled on hardware the 2 RP2350-specific concerns:

- **`ISO` in PADS_BANK0** (reset value 1). Had it not been cleared, `pin.write` would have returned success
  while the GPIO stayed unresponsive
- **Releasing SPI0 from RESETS**. Had it been forgotten, the register writes from `spi.bus.open` on would
  have gone nowhere

### What this measurement does not say

- **Floating-point agreement (§4.2) has not advanced at all.** `lcd-demo-rs` does not use f32.
  That is about sensor-display's temperature bar, which needs I2C
- **How the gray ramp looks is unconfirmed.** Of the RGB565 bit positions, only "the left end is red", that
  is, R and B are not swapped, has been seen
- **The match between the two boards (Phase 6) is not reached.** The comparison partner was the host's mock
  HAL, not a second board
- **The `led` role (external LED) is unverified.** `lcd-demo-rs` does not touch the LED
- **Nothing is said about ESP32-S3** (measured separately in §7)

---

## 7. ESP32-S3 hardware measurement (2026-09-26)

The record of the first run of `ports/esp32s3` on hardware. **A matching trace and an image on the screen are
two different things**, so they are written separately. Both were reached in the end, but **the trace was
identical on the first try while the screen stayed pure white**, and from there 3 causes (1 of them a real bug)
were eliminated. That story is kept too: the same shape of failure will happen in other ports.

### Conditions

| | |
|---|---|
| Board | a board carrying an ESP32-S3-WROOM-1 (2 ports, `USB-UART` / `USB-OTG`). chip rev v0.2, flash 8 MB, PSRAM not used (8 MiB octal PSRAM fitted; §21) |
| Guest | `apps/lcd-demo-rs`. **The identical file flashed to the RP2350** (SHA-256 `fc470947ac08b230ccdc59e04e09aa11105a5c8754efd00533858470f11d2453`) |
| Wiring | the defaults of docs/abi-spec.md §8 (CS=GPIO10 / DC=GPIO14 / RST=GPIO15 / SCK=GPIO12 / MOSI=GPIO11, MISO not connected) |
| SPI | 16 MHz requested. APB is 80 MHz, so 80/5 gives exactly 16 MHz |
| Serial | UART0 (GPIO43/44) 115200 8N1 |
| Flashing | `espflash` 4.5. Works from either the `USB-OTG` side (USB-Serial-JTAG) or the CH343 on the `USB-UART` side |
| Build | `sh ports/esp32s3/build.sh build --release --features guest-lcd-demo` (`trace` enabled) |

### Reached: the trace is identical to host

```
sh verify/diff-traces.sh esp32s3.log host.log
-> match: 14352 lines
```

**The same 14,352 lines as the RP2350 measurement (§6)**, all the same including the 3,272 `spi.write` CRC-32
values. Not a single failure status, and it reached `[wasm] lcd-demo done`.

With this, **"the same binary produces the same host call sequence on two boards" is confirmed on hardware**
(each board is identical to the same host reference, so the two boards match each other).

`spi.bus.open(0, 16000000, 0)` and all three `pin.open` calls succeed too.
So **the GPIO / SPI2 register operations return success**.

### Reached: an image on the screen

Everything `lcd-demo-rs` draws appeared. **The left end of the color bars is red** (the BGR bit of MADCTL is
right), **the text is readable** (the `draw_text` path and the DC wiring are right).
With a 10 kΩ pull-up on `RESET`, **the image stays after drawing finishes**
(cause 3). Observed at the same granularity as the RP2350 in §6.

But 3 things had to be eliminated to get there (next sections).
**The initial state was "the trace is identical but the screen is pure white"**.
The first drawing fills the whole screen black, so if even a little SPI reaches the panel it goes black first.
An all-white screen means the backlight is on but not a single byte of valid data has arrived.

**A matching trace does not guarantee this.** A match only says "the guest passed the right bytes to the
HAL"; whether the register writes **reach the pads** does not show in the trace (it can take the form of
returning success while nothing happens. This is what docs/TODO.md §1.4 listed as the first ESP32-S3
concern).

Tried:

- **Lowered the SPI clock from 16 MHz to 1 MHz**. The trace still matched at 14,352 lines; the screen stayed
  pure white. **Signal quality is not the cause**
- **Added an isolation path that drives the port layer directly** (`ports/esp32s3/src/probe.rs`,
  `--features hw-probe`). Calls `Board` without the guest or the interpreter. Result:

  ```
  probe: configure cs: ok / dc: ok / rst: ok
  probe: spi_open(0, 1MHz, mode0): ok
  probe: init sequence: ok
  probe: 0xD3 (want 00 00 93 41) -> 00 00 00 00 00
  ```

  The ID read was all zeros, but **MISO is not connected, so it is no evidence either way**.

### Cause 1 (software): the value of `GPIO_FUNCn_OUT_SEL` differs on the S3

The USB-serial adapter's `RXD` was moved from `GPIO43` to `GPIO14`, and the received bytes were counted while
`probe` toggled GPIO14 at 1 Hz (to a UART receiver a 500 ms low looks like a BREAK, so if it toggles, one `00`
arrives per low period).

| | Bytes received in 20 s |
|---|---|
| `out_sel = 128` (before the fix) | **1** |
| `out_sel = 256` (after the fix) | **28** |

The same adapter got 442,982 bytes from `GPIO43`, so the adapter is alive.
So before the fix **the pin was not moving at the pad**.

`SIG_GPIO_OUT` in `ports/esp32s3/src/board.rs` (the number of the "GPIO output" signal written to
`GPIO_FUNCn_OUT_SEL`) was changed **from 128 to 256**. **This number differs per chip**
(`OutputSignal::GPIO` in `esp-metadata-generated`): ESP32 / S2 / S3 use 256; the RISC-V chips such as C3 / C6
have a signal map 128 entries shorter, so 128. Writing 128 on the S3 connects the `I2S0O_SD1` output to the
pad, so reading back `GPIO_OUT` / `GPIO_ENABLE` looks right while the pin does not move.

**What makes this failure nasty:** `pin.open` / `pin.write` all return success, and the host call trace is
identical to host. `gpio_write` reads `GPIO_ENABLE` to check that the pin is an output, and that passes too.
**Looking only at the trace, it reads as "working".** docs/TODO.md §1.4 had listed "out_sel" as the first
ESP32-S3 concern, and that was right.

SPI2 was not affected because the `esp-hal` driver carries its own signal numbers. What was broken were the 3
lines `lcd-cs` / `lcd-dc` / `lcd-rst`, and if CS never goes low not 1 byte enters the panel. Pure white is
that shape.

### Cause 2 (wiring): bad contact

After fixing `out_sel` the screen was still pure white. SCK (GPIO12) was putting out 15,770 bytes' worth of
clock, and CS / DC / RST were measured toggling, so the software side had done all it could. **After
reseating the breadboard wires, the image appeared.** One wire of the readback adapter was also found to have
come loose along the way, so the other wires were likely marginal too.

Lesson: **"the registers are right" and "the signal reaches the other side" are different things**, and the
latter is invisible in the trace. On a breadboard, leave room to suspect the wiring first.

### Cause 3 (consequence of the spec): `RESET` floats after drawing and the image disappears

After the image started appearing, one symptom remained: **when the demo finishes drawing, the screen goes
back to white**. This is not a bug but a consequence of docs/abi-spec.md §5.2, and **not port-specific
either**.

The last 4 entries of the trace are the answer:

```
[wasm] lcd-demo done
> spi@0.1.0/[resource-drop]bus(1)     <- SCK / MOSI / MISO return to input
> gpio@0.1.0/[resource-drop]pin(3)    <- lcd-rst returns to input, no pull = RESET floats
> gpio@0.1.0/[resource-drop]pin(2)    <- lcd-dc
> gpio@0.1.0/[resource-drop]pin(1)    <- lcd-cs
```

`pin.drop` returns the pin to input with no pull, as §5.2 says. The ILI9341 module on hand has no pull-up on
`RESET`, so the line floats, the panel resets, and the screen goes back to white.

**How it was confirmed (2 steps, both measured):**

1. Flashing an isolation build that stops `gpio_release` from returning the pin to input, **the image
   stayed**. That it is not a chip reboot was confirmed separately (observed for 150 s untouched: 1 boot, a
   14,352-line trace, no output after `lcd-demo done`)
2. **With a 10 kΩ pull-up from `RESET` to `3V3`, the image stayed in the shipping configuration (without the
   isolation feature).** That is the measured fix.
   `gpio_release` returns the pin to input as §5.2 says, so only the pull-up holds `RESET` high

**The only fix is in the external circuit, and it was confirmed to work on hardware.** Add a pull-up of about
10 kΩ from 3V3 to `RESET` (keep the existing `GPIO15` -> `RESET`. When the ESP32 drives `RESET` low, only
330 µA flows through the pull-up, and the reset pulse of the init sequence comes out fine). Ending without
releasing the handles on the guest side does not avoid it either: §5.2 also says "when `run` returns, the
host drops every remaining handle", so the release always happens. Reasons:

- Zero code change. The `.wasm` stays `fc470947...` and the recorded trace stays valid
- **Not letting a reset input float is proper circuit design.** Since §5.2 says "return to input, no pull",
  **the idle level of the line is for the external circuit to decide**, not something the host guarantees
- Most ILI9341 modules have a pull-up on `RESET`. The unit on hand just did not

#### It did not happen on the Pico 2 W (measured 2026-09-26)

**Whether this symptom appears differs per board.** Moving the same module to the Pico 2 W and running
without the pull-up, **the image stayed after drawing finished**. This originally said "`gpio_release` means
the same on both ports, so it should happen on the Pico 2 W too", but **in measurement it did not**, so this
is a correction.

| Board | Without pull-up | With pull-up |
|---|---|---|
| ESP32-S3 | **goes back to white** | stays |
| Raspberry Pi Pico 2 W | **stays** | (not tried) |

Two things must be kept apart:

- **The mechanism is the same on both ports.** By §5.2 the pin returns to high impedance, so **software does
  not decide the idle level of the line**. This is not port-specific
- **The electrical outcome differs per board.** Whether a floating line crosses the panel's threshold is
  decided by the pad's leakage and capacitance and the module's input spec. On the ESP32-S3 it crossed; on the
  Pico 2 W it did not. **Not a difference in port code**

So **the `RESET` pull-up is needed not as a "bug workaround" but to "not depend on a floating line"**. That it
works on the Pico 2 W is not a guarantee, only the observation that it happened not to cross (it can change
with temperature, unit and wire length).

docs/TODO.md §2 lists "whether to state the external pull-up on `lcd-rst` in the docs/abi-spec.md §8 table"
as an item for the owner.

### Tools used for isolation

`ports/esp32s3/src/probe.rs` (`--features hw-probe`). Drives `Board` directly without the guest or the
interpreter and does the following:

- reads the ILI9341 ID (`0xD3` / `0x04`)
- **fills the whole screen with 1 color** (see by eye whether SPI is alive from the port layer alone)
- **toggles DC at 1 Hz** (probe from outside whether it reaches the pad)

In the situation "the trace matches but no image appears", this was the only place that could show "whether
the registers reach the pads". The `rp2040` bring-up will need the same thing.

Note that **reading MOSI back in software alone does not work.** Pointing MISO at the same pin as MOSI should
read it back, but on the ESP32-S3 GPIO11 is FSPID itself and `with_mosi` selects the direct IO_MUX function,
so pointing `with_miso` at the same pin rewrites `mcu_sel` to the GPIO function and **disconnects the direct
output** (trying it returns `ff ff ff ff`). Left as a comment in `probe.rs`.

---

## 8. Direct cross-check of the two boards (2026-09-26)

§6 and §7 compared each board against the host reference. **This is the board-to-board cross-check that step
5 of §5 describes.**

```bash
(cd apps && cargo build --release)      # build fc470947... exactly once
(cd ports/rp2350 && cargo build --release --features guest-lcd-demo)
sh ports/esp32s3/build.sh build --release --features guest-lcd-demo
# confirm by byte comparison that the same .wasm is in both ELFs, then flash

sh verify/diff-traces.sh pico.log esp32s3.log
-> match: 14352 lines
```

| | |
|---|---|
| Guest | `apps/lcd-demo-rs`. SHA-256 `fc470947ac08b230ccdc59e04e09aa11105a5c8754efd00533858470f11d2453` |
| Board 1 | Raspberry Pi Pico 2 W (RP2350 A2 / QFN60). UART0 (GP0) 115200 8N1 |
| Board 2 | a board carrying an ESP32-S3-WROOM-1 (chip rev v0.2, flash 8 MB). UART0 (GPIO43) 115200 8N1 |
| Result | **14,352 lines identical** (including the 3,272 `spi.write` CRC-32 values) |

All 3 cross-checks match (Pico <-> host, ESP32-S3 <-> host, Pico <-> ESP32-S3). **docs/handoff.md §5 Phase 6
(2), "run the same binary on two boards; the trace except `time` and the SPI pixel CRCs are identical", is
reached.**

That the same `.wasm` is in both ELFs was confirmed before flashing by searching for the guest's bytes inside
the ELFs (`include_bytes!` embeds them as-is).

### A bug in `verify/diff-traces.sh` was hit here

The first cross-check came out as a mismatch, "`pico.log` has 1 line, `esp32s3.log` has 14352 lines". **It
was the script, not the trace contents.**

The board's serial emits a NUL from line noise at the moment of reset or power-on. `pico.log` contained
**1 NUL in 441,254 bytes**, and that alone made `grep` treat the file as binary and return the 1 line
`Binary file matches`. There are really 14,352 lines.

Fixed by dropping NUL in `normalize()` and adding `grep -a`. **This script decides the completion criterion,
so this kind of breakage leads straight to a misdiagnosis** (this time it was a false negative, but it was
about to be read as "the two boards do not match" and the hardware was about to be suspected).

**What this match does not say:**

- **Floating-point agreement (§4.2) has not moved.** `lcd-demo-rs` does not use f32
- **That the displays are the same does not follow from this match.** What matches is the host call
  sequence; whether it reaches the pads is separate (the `out_sel` bug of §7 is exactly that example). The
  displays were checked by eye on both boards (§6 / §7)
- **The behavior after drawing finished differed between the two boards.** Without a pull-up the ESP32-S3 went
  back to white and the Pico 2 W kept the image (§7 "Cause 3"). The traces are identical, so this is one more
  example that **a host call match does not guarantee that the display is kept**

In the course of this cross-check, 1 bug in `verify/diff-traces.sh` was hit and fixed (above). **A breakage
that first appeared with hardware logs**; it does not appear in host-to-host comparisons or the self-test
(no NUL gets mixed in).

---

## 9. App slot measurement (2026-10-04, Pico 2 W)

**Confirmed on hardware that the app can be swapped without reflashing the firmware.**
The first stage of docs/app-workflow.md §3.1 / §3.4.

The firmware is `ports/rp2350` (default features = trace enabled, built-in app = `blink_rs`). `lcd_demo_rs`
was put in the slot. **The built-in app and the slot app are different**, so the head of the trace shows which
one ran (no LCD wiring needed).

| Observed | Expected | Board output |
|---|---|---|
| Slot empty | falls back to built-in | `wasmicon: slot empty, running built-in` -> blink trace |
| App in slot | that one runs | `wasmicon: slot 4088 B crc32=0f19d973` -> lcd-demo trace (657 `spi` entries) |
| CRC corrupted by 1 bit | falls back to built-in | `wasmicon: slot crc mismatch, running built-in` -> blink trace |

The CRC matched the value `wasmicon pack` reported (`0f19d973`).

### The trace of the app run from the slot is identical to host

**14,352 lines.** The same count as recorded in §6 with the `include_bytes!` build, not 1 line different.
Measured proof that **distributing through the slot does not change the guest's behavior**. The cross-check
was done with both `wasmicon trace diff` and `verify/diff-traces.sh`, and **both gave the same verdict on the
hardware log** (the part of the `tests/trace.rs` cross-check that had only seen synthetic data).

```
$ wasmicon run --trace lcd_demo_rs.wasm > host.log     # 14,354 lines
$ wasmicon trace diff host.log pico.log
match: 14352 lines
```

The captured log had 1 NUL at its head (line noise at the moment of reset). Normalization drops it, so it
does not affect the verdict -- the same breakage hit in §8.

### By-product: handle cleanup does not pollute the trace

With the slot empty, the trace **ends with the guest's own `[resource-drop]pin(1)`**. `Hal::release_all`
(docs/abi-spec.md §5.2) runs after that, but **not a single line is added.** Hardware confirmation that the
recorded 14,352 lines (§6 / §7) do not change.

### 2 things hit in the `picotool` arguments

Neither shows up on host. The command `wasmicon pack` printed did not work.

- **The extension must be `.bin`.** `picotool load` decides the file type by extension, so `.slot` stops
  with `does not have a recognized file type (extension)`
- **`-o` is an absolute address.** Passing the flash offset (`0x100000`) is rejected with
  `invalid memory range 0x00100000-0x00101008`.
  Correct is `0x10100000`, with the XIP base added

### Capture procedure (needed when building `monitor`)

**On macOS, `stty -f` alone does not keep the baud rate.** It opens, configures and closes, so the next open
goes back to 9600. Once, a log of nothing but noise was actually captured (all 11,799 bytes garbled).

**The right order is "keep it open with `cat` and apply `stty`"**:

```
cat /dev/cu.usbserial-21420 > pico.log &
stty -f /dev/cu.usbserial-21420 115200 raw -echo   # apply while it is open
# reset the board here (unplug and replug USB)
```

**Applying `stty` while data is flowing mixes lines** (bytes drop, as in `<")`). Apply it before the reset. A
log captured in this order matched at 14,352 lines (above). Even in a garbled log the leading `slot ...` line
was readable, so the verdict could be made, but it cannot be used for the trace cross-check.

### Confirming that the command `pack` prints works

After the 2 bugs were fixed, **the command printed by `wasmicon pack --board rp2350` was run without changing
a character and it worked** (`picotool load -o 0x10100000 <file>.bin`). The trace match above was taken in
that state.

### `wasmicon deploy` worked in 1 command (same day)

`deploy`, which folds check / image preparation / write / reset into one, was run on hardware. **The slot
content was swapped from lcd-demo (4,088 B) to blink (775 B)**, so the swap shows at the head of the trace.
[The blink sizes and CRCs here predate the 2026-10 translation of the blink log strings; the lcd-demo-rs hash `fc470947...` is unaffected because that app has no Japanese literals.]

```
$ wasmicon deploy blink_rs.wasm --board rp2350
blink_rs.bin -> rp2350 slot (0x10100000)  791 B (wasm 775 B, crc32 d6c9dce3)
The device was rebooted into application mode.
-> running. To see the trace: ...

(serial from the board)
wasmicon rp2350
wasmicon: slot 775 B crc32=d6c9dce3
[wasm] blink start
```

The CRC matched the value `deploy` reported, and **the trace was identical to host (20 lines)**.

`deploy` **does not flash what will not run** (it passes `check --board` before flashing).
`tools/wasmicon-cli/tests/deploy.rs` locks in that sending sensor-display to rp2040 stops **without even
writing the image**.

### `deploy --monitor` worked in 1 command (same day)

Flash, run and capture folded into one. **The 3 commands done by hand until now, and the baud rate trap,
became 1 line.**

```
$ wasmicon deploy lcd_demo_rs.wasm --board rp2350 --monitor -o pico.log
opened /dev/cu.usbserial-21420 (before reset)
(stops after 3 s of silence)
silence: 441291 B / trace 14352 lines

$ wasmicon trace diff host.log pico.log
match: 14352 lines
```

**Exactly 14,352 lines were captured and matched host in full.** Nothing dropped, nothing mixed (when
captured by hand, applying `stty` while data was flowing mixed lines). This is because `monitor` **opens the
port and applies the baud rate before the reset**.

When to stop is decided by **silence**. When the app leaves `run` the firmware goes idle and prints nothing,
so "done after N seconds of silence" is the natural boundary (default 3 s). Waiting for Ctrl-C cannot be
automated.

**0 trace lines is a failure.** So that "nothing was captured" is not silently a success (the shape of the
wrong-baud-rate log captured in §9).

### Not yet seen

- **The check for the firmware's tail overlapping the slot** (`__flash_binary_end`) has not fired. Measured,
  the firmware ends at `0x10011100` and the slot is at `0x10100000`, so nearly 1 MB is free. A path that
  cannot be exercised without creating an overlap
- **RP2040 is unverified** (no Pico WH at hand). The code goes through the same `slot::read_xip` as RP2350

---

## 10. The ESP32-S3 slot (2026-10-04, measured)

Measured with `espflash board-info`:

```
Chip type:         esp32s3 (revision v0.2)
Crystal frequency: 40 MHz
Flash size:        8MB
Features:          WiFi, BLE, Embedded Flash
```

**Flash is 8 MB** (docs/TODO.md §5-2 resolved). **PSRAM does not appear in Features** -- it looks like it is
not fitted (N8, not N8R8). **[Wrong: the board has 8 MiB of octal PSRAM; §21.]** **One option of §5-3 disappears** (the arena cannot be moved to PSRAM, so for HTTP
the only choice is to lower `max_memory_pages` from 4 to 2). The evidence is espflash's output, so
**confirming against the module marking would make it certain**.

### `partitions.csv` was not needed (measured)

With `espflash flash`'s default partition table, `factory` occupies **almost the whole 8 MB** (the output says
`App/part. size: 145,904/8,323,072 bytes`). The design said "so the slot cannot be placed at a fixed offset",
but **measured, it can**:

1. Wrote a 256 B marker at the 7 MB point (`0x700000`) with `espflash write-bin`
2. Flashed the firmware with `espflash flash`
3. Read it back with `espflash read-flash 0x700000 256` -> **the marker was still there, intact**

`espflash flash` **erases only the app's sectors**. Being inside `factory` is harmless in itself, so the slot
went to a fixed offset (64 KiB from `0x100000`, aligned with the Pico family) without adding a
`partitions.csv`.

### The serial port is shared with flashing (where it got stuck)

**On the ESP32-S3, flashing / reset and the trace share the same port** (CH343 -> GPIO43/44). Unlike the
Pico, which uses a separate USB-serial converter. Therefore:

- while `monitor` holds the port open, `espflash` cannot use it (`Resource busy`)
- if `espflash` resets first, **the app's output is over before the port is opened**
- **`espflash reset` does not exit; it stays** (holding DTR/RTS). Calling it left the board stopped at
  `boot:0x0 (DOWNLOAD)`.
  **`write-bin` already does `--after hard-reset` by default, so it must not be called separately**

**The answer was "hand the whole port to espflash".** `monitor` only applies `stty`, so it cannot reset by
itself (it does not touch DTR/RTS). `espflash monitor` does `--before default-reset --after hard-reset` by
default, that is, it **opens first and then boots the chip**, so the ordering problem disappears within 1
process:

```sh
espflash monitor --port <dev> -c esp32s3 --non-interactive
```

- **`-c esp32s3` is required.** Without it, depending on `--before`, it fails with `chip_not_provided`
- **`--before no-reset-no-sync` cannot be used.** The app is running (= not in the bootloader), so it ends
  in `Timeout while running ReadReg command`. The default `default-reset` (enter the bootloader with DTR/RTS,
  then hard-reset) works
- it runs with `--non-interactive` (no interactive screen)

`deploy --monitor --board esp32s3` delegates to this tool (`monitor::capture_cmd`). The flashing side uses
`--after no-reset` so that **it does not run**, and the reset is left to `espflash monitor`. If the delegation
fails, it reports **that the board is in the bootloader** (`espflash reset` does not help).

The summary line shows **the slot offset**. The absolute address passed to `picotool` (`0x10100000`) is that
tool's argument, not a property of the slot -- on the ESP32-S3 it is a meaningless number.

### **2 readers fighting over the same port** (why captures came up short)

The first capture was cut off at 13,634 lines. The cause: **the next capture was opened while the previous
one was still alive**. macOS `cu.*` is not exclusive, so both can read, and **the bytes are split between the
2 processes** (the short side plus the later-opened side added up to about 14,352 lines, which was
consistent). If a capture is short, first suspect a leftover with
`pgrep -f 'wasmicon|espflash|cat /dev/cu'`.

### Matched all the way to running from the slot (the main point)

Captured in 1 try with `espflash monitor`:

```
wasmicon: slot 4088 B crc32=0f19d973
```

Matches the CRC `pack` reported. And then:

| Cross-check | Result |
| --- | --- |
| host (`wasmicon run`) vs ESP32-S3 (slot) | **14,352 lines match** |
| Pico 2 W (slot, §9) vs ESP32-S3 (slot) | **14,352 lines match** |

The latter is the key: **two boards that read flash differently** -- the RP2350 passes the XIP slice straight to
`decode`, while the ESP32-S3 reads the header through `esp-storage`, allocates exactly that length from the
arena and copies the body -- produced **the identical host call sequence** from the same `.wasm`. The slot
path does not break the determinism criterion of docs/handoff.md §5 Phase 6.

On top of that, `deploy --monitor` worked in 1 command:

```
$ wasmicon deploy apps/.../lcd_demo_rs.wasm --board esp32s3 \
    --port /dev/cu.usbmodem5C630009931 --monitor -o esp12.log
lcd_demo_rs.bin -> esp32s3 slot (+0x100000)  4104 B (wasm 4088 B, crc32 0f19d973)
-> handing reset and capture to espflash monitor:
silence: 442835 B / trace 14352 lines
```

This also matched host at 14,352 lines. **Unlike the Pico, no button is needed** (DTR/RTS enters the
bootloader, so there is no physical action like BOOTSEL).

### The failure branches were also triggered on hardware (the same 3 points as §9)

Writing directly to the slot (`espflash write-bin --after no-reset` -> `espflash
monitor`), all three entry points were exercised. **This procedure needs no button**, so the BOOTSEL replugging
that the Pico needed disappears:

| Slot content | Serial output |
| --- | --- |
| a valid image | `wasmicon: slot 4088 B crc32=0f19d973` -> lcd-demo runs |
| 1 byte of the body flipped | `wasmicon: slot crc mismatch, running built-in` |
| filled with `0xff` | `wasmicon: slot empty, running built-in` |

The CRC plays its role of separating "a transfer accident" from "an app bug" (the module comment of
`ports/common/src/slot.rs`) on hardware. It does not fail in the shape of passing a corrupted body to `decode`
and reporting an unrelated reason such as "unsupported instruction".

**The ESP32-S3's built-in app is blink** (flashed without `guest-lcd-demo`). `blink start` following the
fallback line is the proof that it fell back to the built-in app.

### What the review (`/code-review #8`, round 3) changed was re-checked on hardware (same day)

The firmware's startup path (`pick_guest`) was rewritten, so it was reflashed and the same 3 points were run
again. **The results do not change**:

| Slot content | Output |
| --- | --- |
| a valid image | `slot 4088 B crc32=0f19d973` -> **14,352 lines match host** |
| 1 byte of the body flipped | `slot crc mismatch, running built-in` -> blink |

What changed is that **the CRC is now checked before allocating from the arena**. `Arena` is a bump allocator
with no way to give memory back, so if it allocated first and then found the image corrupted, it would **run
the built-in app with the arena already reduced**, diverging from the `wasmicon check` estimate. Now it
streams the flash 512 bytes at a time and checks only the CRC first (`crc32_update` was added.
`esp-storage`'s `read` creates a 4 KiB sector buffer on the stack on every call, but the calls are sequential
so the peak is one buffer).

**That `deploy --no-run` had no effect was also reproduced on hardware.** `espflash write-bin` does `--after
hard-reset` by default, so even with `--no-run` **the app was running right after flashing** (capturing in
that state got 11,375 lines) while it printed "written; runs on reset". After the fix it prints
`Staying in bootloader` and **the capture is 0 lines** (it stays stopped).

### Not yet seen

- `Truncated` (the header length points outside the slot) has not been triggered on hardware. There is a
  unit test. With `espflash write-bin`, making an image that lies only about its length takes effort, so it
  was deferred
- **`Overlap` is not checked on the ESP32-S3** (it is an XIP-based check and only exists on the `read_xip`
  side). The ESP32-S3 reads through `esp-storage`, so a firmware / slot overlap has to be prevented on the
  `espflash` side.
  An open item in docs/TODO.md §5

---

## 11. I2C (SHT40) measurement (2026-10-05, ESP32-S3 and Pico 2 W)

The I2C of `ports/esp32s3` / `ports/rp2350` (implemented 2026-10-04) ran on hardware for the first time.
**Both worked on the first try.**

### Conditions

| Item | Value |
|---|---|
| Sensor | SHT40 (address 0x44). The only SDA / SCL pull-ups are the module's own |
| ESP32-S3 wiring | SDA=GPIO8 / SCL=GPIO9 (the defaults of docs/abi-spec.md §8) |
| Pico 2 W wiring | SDA=GP4 / SCL=GP5 (same) |
| Guest | `sensor_display_rs.wasm` (the card-style screen, 6,039 B, SHA-256 `860e00b9...`. `4654221`) |
| Flashing | slot (`wasmicon deploy`). The firmware was reflashed from the same day's main |

At first, only the ESP32-S3 was checked with the guest from before the screen change (4,549 B), to confirm
that I2C works and that the trace up to the read matches host. The numbers below are from the guest after
the screen change, run on two boards.

### Results

On both boards the following appeared, with no `nack` and no `timeout`; the CRC-8 check passed and the
temperature and humidity appeared on the screen:

```
> wasmicon:hal/i2c@0.1.0/[static]bus.open(0, 0)
< 0 [1]
> wasmicon:hal/i2c@0.1.0/[method]bus.write(1, 68, 0xfd)
< 0
> wasmicon:hal/i2c@0.1.0/[method]bus.read(1, 68, 6)
< 0 [len=6]
```

| Comparison | Lines | First difference |
|---|---|---|
| Pico 2 W and ESP32-S3 | 4,182 / 4,182 | line 3,757 |
| host (`verify/sht4x-replay.txt`) and Pico 2 W | 4,182 / 4,182 | line 3,757 |

Line 3,757 is **the first `spi.write` that draws a number after the sensor read**. The two boards read at
different times, and host uses synthetic data, so the values differ and everything from there on diverges, as
expected. **The 3,756 lines up to the sensor read (including all of the frame drawing) are identical across
all three.**

### What this measurement does not say

- **Cross-board agreement of the part that draws the values (the floating point of §4.2).** The trace shows
  **only the length of `i2c.read`, not the bytes read**, so what a board read is unknown, and the same
  response cannot be fed to both boards
- **Replacing `verify/sht4x-replay.txt` (§4.3).** For the same reason, the board's response cannot be
  recorded from the trace
- **The AS version.** Only the Rust version ran on hardware
- **RP2040.** Not evaluated (2026-10-07)

### The ESP32-S3 used separate ports for flashing and the trace

§10 used the single `USB-UART` side (CH343) for both flashing and the trace; this time **flashing went
through the `USB-OTG` side (USB-Serial-JTAG, `/dev/cu.usbmodem*`) and the trace through a CP2102N connected
to UART0 (GPIO43/44)**. In this setup `deploy --monitor` (which delegates to `espflash monitor` and reads the
same port as flashing) cannot be used, so **`wasmicon monitor --port <CP2102N> --idle 0` was opened first,
then `deploy --port <usbmodem>`**. `espflash` resets through USB-Serial-JTAG, so no button is needed.

### The Pico 2 W needs BOOTSEL only once

Flashing the firmware with `picotool load -u -v -t elf` (**without `-x`**) leaves it in BOOTSEL, so `deploy`
can flash the slot right after, and only then does it boot.

---

## 12. Matching the drawn values with the board's own response (2026-10-07, Pico 2 W and ESP32-S3)

In §11 the trace showed only the length of `i2c.read`, so agreement of the part that draws the values could
not be measured. By owner judgment, **the result of read-type calls now includes the bytes received**
(docs/abi-spec.md §9. `< 0 [len=6 data=0x6754c0a4d840]`). Import names, signatures and error codes are
unchanged. The `lcd-demo-rs` trace (14,352 lines), which does not use I2C, stays valid as-is.

### Procedure

```bash
wasmicon monitor --port <CP2102N> --idle 0 -o pico.log    # open first
wasmicon deploy sensor_display_rs.wasm --board rp2350      # after plugging in with BOOTSEL
wasmicon trace replay pico.log -o pico.replay              # extract data=
wasmicon run sensor_display_rs.wasm --trace --i2c-replay pico.replay > host.log
wasmicon trace diff host.log pico.log
```

### Results

| Guest | Response the board read | Board vs host fed with it |
|---|---|---|
| `sensor_display_rs.wasm` (`860e00b9...`) | `67 54 c0 a4 d8 40` (25.63 °C / 74.49 %) | **identical in full, 4,182 lines** |
| `sensor_display_as.wasm` (6,969 B, `53013cbf...`) | `68 38 9f a0 c3 6a` (26.24 °C / 71.94 %) | **identical in full, 4,182 lines** (against both the AS and the Rust version on host) |

ESP32-S3 (same day, reflashed with the new firmware):

| Guest | Response the board read | Board vs host fed with it |
|---|---|---|
| `sensor_display_rs.wasm` | `68 6c 25 ab 15 d2` (26.38 °C / 77.53 %) | **identical in full, 4,182 lines** (against both the Rust and the AS version on host) |
| `sensor_display_as.wasm` | `68 93 89 a4 38 81` (26.48 °C / 74.18 %) | **identical in full, 4,182 lines** (against both the Rust and the AS version on host) |

**Up to the drawing of the numbers and the gauge fill that includes the f32 temperature bar computation, the
RP2350 and the ESP32-S3 each produced the same pixels as host.** All 4 combinations (Rust / AS x 2 boards).
This was also the first time the AS version ran on hardware.

The Rust version's response went into `verify/sht4x-replay.txt` (replacing the synthetic data; §4.3).

### What this measurement does not say

- **A direct comparison of the two boards on the same input.** There is no way to inject a response into the
  hardware, so each board reads a different value. What can be said is "each board = host (for the input that
  board read)", and the two boards' inputs were different values all four times
- **Denormals and out-of-range clamping.** Only 1 point around 25 to 26 °C. The edge values are checked for
  Rust / AS agreement in the host test (`sensor_display_agrees_across_temperatures`), but not on the hardware
  FPU

### Things hit while capturing

- **`monitor --idle` starts counting without waiting for the first output.** If 5 s pass between opening and
  replugging the Pico, it ends with 0 B. In a procedure where a person handles the board, use `--idle 0`
- **Running 2 captures fights over the bytes of the same port** (same as §10). A capture with
  `--idle 0 --timeout 600` was left running while the next was opened, and both logs came up short. Solved by
  stopping when the app's last line (`[resource-drop]pin(1)`) arrives
- **The CP2102N's port name changes with how USB is plugged in** (`usbserial-21420` ->
  `usbserial-1420`). Do not hard-code it; look with `ls /dev/cu.usb*`

### Where the ESP32-S3 got stuck (same day)

**The reset issued over USB stopped working, and after flashing the board would not run.** Symptoms and
causes:

- **After flashing through USB-OTG (USB-Serial-JTAG), the board stopped waiting for download.** The ROM
  output was `rst:0x15 (USB_UART_CHIP_RESET),boot:0x21 (DOWNLOAD(USB/UART0))` /
  `waiting for download`. The LCD stayed dark. In §10 it flashed and ran through the same port, so what
  changed has not been pinned down
- **Using the `USB-UART` side (CH343) with the CP2102N still connected to UART0 puts 2 transmitters on
  GPIO44.** The Freenove board's CH343 TX is wired straight to GPIO44 on the board, so it fights the CP2102N's TX,
  the Mac -> chip direction (flashing sync) breaks, and the result is `Failed to connect to the device`. The
  chip -> Mac direction (GPIO43) just has 2 receivers, so the trace is still readable and it is easy to miss.
  **If the CH343 is used, disconnect the CP2102N**
- **The CH343's auto-reset only drove EN; GPIO0 did not work.** Sending the flashing reset sequence booted
  the app instead (a 32 KB trace arrived within 3 s) and it could not enter download mode. Manual
  `BOOT` + `RST` did not get there either (whether the buttons work is unconfirmed)

**The procedure that finally worked**: plug in both USB cables, **flash through the USB-OTG side**
(`espflash write-bin --port <usbmodem...> 0x100000 <app>.bin`), **capture the trace through the USB-UART
side (CH343)**, and boot with the **`RST` (EN) button**. `RST` booted normally with
`rst:0x1 (POWERON),boot:0x8 (SPI_FAST_FLASH_BOOT)`.
Sometimes it boots automatically after flashing, so **only use captures that are complete from the banner
(`wasmicon: slot ...`) to the last line** (a 2,306-line log captured midway was almost taken by mistake).

---

## 13. Firmware without the built-in app (2026-10-07, ESP32-S3)

The `include_bytes!` and the `guest-lcd-demo` feature were removed from all three ports
(docs/app-workflow.md §3.3). 2 points were checked on the ESP32-S3 hardware.

| Slot | Output | Result |
|---|---|---|
| `sensor_display_as.wasm` (6,969 B, crc32 `54778528`) | `wasmicon: slot 6969 B crc32=54778528` -> the app's trace | **identical in full, 4,182 lines**, against host fed with the response the board read (same as before the removal) |
| first 4 KiB filled with `0xff` | `wasmicon: slot empty, idle` | 0 trace lines. The guest does not run |

With the slot empty, `idle::heartbeat` in `ports/common` blinks the pin of the `led` role at 1 Hz. **No
external LED is connected to `led`, so the blinking itself has not been seen** (docs/TODO.md §1.1).
RP2350 / RP2040 call the same `idle::heartbeat` but have not been run on hardware (RP2350: build and clippy;
RP2040: not evaluated).

---

## 14. Firmware with the wiring table moved out (2026-10-07, ESP32-S3)

The fixed vocabulary of role names and the firmware's default table were abolished, and the wiring table was
placed in the config slot (docs/app-workflow.md §3.9). `wasmicon deploy --board esp32s3` was run from the
`apps/sensor-display-rs` directory, and the wiring table from `wasmicon.toml` was written together with the
app as 1 image (displayed as `wiring: lcd-cs=10 lcd-dc=14 lcd-rst=15`).

```
wasmicon esp32s3
wasmicon: roles lcd-cs=10 lcd-dc=14 lcd-rst=15
wasmicon: slot 6039 B crc32=909e18cd
```

All 3 `pin-by-role` lookups were answered from the wiring table, and the trace was normalized to
`role:lcd-cs` and so on. **Identical in full, 4,182 lines**, against host fed with the response the board read
(`67 af a8 a4 42 a2`). **Moving the wiring out of the firmware does not change the trace** (the normalization
of docs/abi-spec.md §9 prints role names). The CLI round trip (reading the app and the wiring table back from
the `deploy` image) is in `tools/wasmicon-cli/tests/pack.rs`; the format and its checks are in
`ports/common/tests/roles.rs`.

### Isolating the ESP32-S3's "reset over USB does not work" (same day)

**While the `USB-OTG` side (USB-Serial-JTAG) is connected to the Mac, booting with the `RST` button also
enters download mode** (`rst:0x1 (POWERON),boot:0x20 (DOWNLOAD(USB/UART0))`). With only the `USB-UART` side
plugged in, the same `RST` boots normally with `boot:0x8 (SPI_FAST_FLASH_BOOT)`. Most of the symptom described
in §12 as "reset over USB does not work" is this; running with the USB-OTG side plugged in is believed to have
been the cause (the mechanism is unconfirmed).

Also, flashing through the `USB-UART` side (CH343) **started working once the CP2102N was disconnected** (the
GPIO44 contention of §12). The only remaining symptom is that the reset of `deploy --monitor`
(`espflash monitor`) does not run the app; the `RST` button substitutes for now.

---

## 15. ESP32-S3 firmware at 240 MHz (2026-10-09)

`Config::default().with_cpu_clock(CpuClock::max())` is passed to `esp_hal::init`, raising the CPU from the
default 80 MHz to 240 MHz (a preset that keeps the PLL at 480 MHz and only changes the divider). Only the
firmware was reflashed, and it ran with the `sensor_display_rs.wasm` and the wiring table that remained in
the slot.

- Boot, reading the wiring table and reading the SHT40 all normal. The UART trace is not garbled either
  (SPI / I2C / UART are derived from APB, so they do not follow the CPU clock)
- **Identical in full, 4,182 lines**, against host fed with the response the board read (`69 0c 6a a9 20 3b`)

**Speed is not measured here.** A build that emits the trace takes about 10 s to push about 120 KB through
the 115200 baud UART, so the run time is capped there. That it is 3x faster was confirmed on 2026-10-05 with
a measurement with the trace off (docs/TODO.md §4).

---

## 16. The firmware now identifies itself (2026-10-09, ESP32-S3)

At boot, the line after the banner now reports the version, git, ABI and configuration in 1 line
(docs/app-workflow.md §3.8). **From here on, records keep the firmware's provenance in this line.**

```
wasmicon esp32s3
wasmicon id esp32s3 fw=0.1.0 git=ba2ce81-dirty abi=wasmicon:hal@0.1.0 trace=on pages=4 if=gpio,i2c,spi,time,log,board slot=v1/65536 roles=v1/4096
wasmicon: roles lcd-cs=10 lcd-dc=14 lcd-rst=15
wasmicon: slot 6039 B crc32=909e18cd
```

The sensor-display trace is **identical in full, 4,182 lines**, against host fed with the board's response.
A `trace diff` against a log with only `git=` edited keeps the verdict as a match but prints a warning.

### The ESP32-S3 serial was cut off at 128 bytes (fixed the same day)

In the first firmware flashed, the identity line was cut off at `slot=v1/65`. `esp-hal`'s `Uart::write`
**writes only as much as fits in the transmit FIFO (128 bytes) and returns the number of bytes written**, but
the port's `SerialPort::write` discarded the return value. The earlier lines happened to fit in 128 bytes so
it never showed, but trace lines are up to 160 bytes, so long hex dumps (a 32-byte `list<u8>` or `data=`)
must have been cut off the same way. Fixed to loop until everything is written. The Pico family uses
`write_full_blocking`, so it is not affected.

---

## 17. Recent changes checked on the Pico 2 W (2026-10-09)

§13 (removal of the built-in app), §14 (wiring table) and §16 (identity) had only been seen on the ESP32-S3.
The firmware at `14713cb` was flashed to the Pico 2 W and the same points were checked. On the Pico, the
single `deploy --monitor` command goes all the way from flash -> boot -> capture (no `RST` as on the
ESP32-S3).

| Checked | Output | Result |
|---|---|---|
| Identity | `wasmicon id rp2350 fw=0.1.0 git=14713cb abi=wasmicon:hal@0.1.0 trace=on pages=4 ...` | printed to the end |
| Reading the wiring table (deploy from `apps/sensor-display-rs`) | `wasmicon: roles lcd-cs=17 lcd-dc=20 lcd-rst=21` | all 3 `pin-by-role` succeed and normalize to `role:lcd-cs` and so on |
| Trace match | the path where the sensor does not respond | **identical in full, 3,734 lines**, against host (no response) |
| deploy without a wiring table (from a place with no toml) | `wasmicon: roles none` -> `[wasm] role not found` | `pin-by-role` is `unsupported` (7). The pins are not driven |
| Erasing the app and the wiring table | `wasmicon: roles empty, no roles` / `wasmicon: slot empty, idle` | 0 trace lines, parked |

### Identical in full down to the sensor values (2026-10-11)

After fixing the bad contact, deployed again from `apps/sensor-display-rs` with the wiring table.
**Identical in full, 4,182 lines**, against host fed with the board's response (`6b 70 36 98 25 88`).
With this, the changes of §13 / §14 / §16 are confirmed down to the sensor values on both the ESP32-S3 and
the Pico 2 W.

### The SHT40 did not respond (cause: contact between the jumper and the SHT40)

On the Pico 2 W between 2026-10-09 and 11, every write to the SHT40 came back `nack`
(`bus.write(1, 68, 0xfd)` -> `< 5`). The order of isolation:

1. **Even the firmware that read it on 10/07 (`7b15465`, Rust 1.97.1) gave `nack`** -> not the firmware
2. **The same SHT40 could be read on the ESP32-S3** -> the sensor and the address (0x44) are fine
3. **A throwaway diagnostic app** read GP4 / GP5 as inputs with pull-down / no pull / pull-up, and wrote to
   every I2C address. A line with an external pull-up should stay high even with the internal pull-down
   applied, but **it was low** (`ack: none`)
4. **With blink, confirmed that the jumpers used for SDA / SCL and the Pico's pins 6 and 7 pass a signal.**
   The SHT40's lamp was on too -> what remains is between the jumpers and the SHT40's SDA / SCL pins
5. Reconnecting the SHT40 with the 2 verified wires gave `pulldown=high` / `ack: 0x44`

**A caution on reading the diagnostic**: "low with pull-down" means "the line is not connected" only when an
external pull-up **is present**. If the module has no pull-up, a connected line reads the same (on this day,
that assumption was dropped once and the reading was misinterpreted).

## 18. The C bindings on the ESP32-S3 and the Pico 2 W (2026-10-20)

`apps/blink-c` is the C version of blink (`bindings/c`). Until now it had run only on the host
(`ports/host/tests/apps.rs`). The same `.wasm` was flashed to both evaluation boards and the traces were
compared with `wasmicon trace diff`.

- Guest: `blink_c.wasm`, 788 B, SHA-256 `fdbfd9fb...`, slot crc32 `6b2467d7`. Built with
  `sh bindings/c/build.sh` and wasi-sdk 33 (clang 22.1.0)
- Firmware: both boards reflashed from `e8443c6` (`trace=on`)
- Wiring: `deploy` from `apps/blink-c` wrote `led=2` (ESP32-S3) and `led=15` (Pico 2 W)

| Board | Capture | Result |
|---|---|---|
| Freenove ESP32-S3-WROOM board | `deploy --monitor` through the `USB-UART` port (CH343). Flash, reset and capture in one command; no `RST` press was needed this time | **identical in full, 20 lines**, against host and against blink-rs on host |
| Pico 2 W | `deploy --monitor` from BOOTSEL, trace on UART0 through a CP2102N | **identical in full, 20 lines**, against host and against the ESP32-S3 |

Every host call succeeded (`pin-by-role` -> `role:led`, `pin.open`, 3 x `write` / `toggle`,
`[resource-drop]pin`).

### What this measurement does not say

- blink uses only `board`, `gpio`, `log` and `time`. I2C and SPI from C have run only on the host mock
- blink switches the LED at 1 ms, too fast to see. The LED itself was checked on the Pico 2 W with a
  throwaway variant (500 ms, 10 blinks; 747 B, crc32 `09419121`): it blinked, and its 48-line trace was
  identical in full to the host
- The CI build uses clang 18 from apt, so its `.wasm` bytes differ from the ones flashed here

### Things hit while capturing

- **`deploy` from the repository root flashed an empty wiring table** without a warning. `wasmicon.toml` is
  searched from the current directory, not from the `.wasm`. The board printed `wasmicon: roles none` and
  `pin-by-role("led")` returned `unsupported` (7). Running from `apps/blink-c` fixed it. Tracked in
  `docs/TODO.md §5`
- **The Pico 2 W UART gave 0 bytes** for three captures, then a single NUL at power-on. The firmware was not
  the cause (its code differs from the last verified build only in comments and strings, and the LED
  blinked). The cause was the wiring between GP0 and the CP2102N's RX; after it was redone, the trace came
  through
- `wasmicon monitor --idle 5` opened before `deploy` closed during the flash wait and missed the run. On the
  Pico, `deploy --monitor` from BOOTSEL avoids this


## 19. The on-board RGB LED on the ESP32-C5 and the ESP32-S3 (2026-10-20)

`apps/rgb-led-rs` drives the on-board WS2812B through `spi.bus` index 1, which the esp32c5 and esp32s3
ports map to SPI2 with only MOSI routed to the LED's data pin (GPIO27 on the C5, GPIO48 on the S3;
docs/abi-spec.md §8). Each WS2812 bit is sent as 3 SPI bits at about 2.4 MHz. The app shows red, green,
blue and white for 0.5 s each, five rainbow turns, then turns the LED off.

| Board | Firmware | Guest | Result |
|---|---|---|---|
| ESP32-C5 (Waveshare ESP32-C5-WIFI6-KIT, rev v1.0) | built from `cfb7f75`, `trace=on` | 1236 B, slot crc32 `dd0d207a` | LED lit as intended (owner, by eye); **identical in full to host, 978 lines** |
| ESP32-S3 (Freenove ESP32-S3-WROOM, rev v0.2) | built from `57f68fe` plus the GPIO48 bus, `trace=on` | 1247 B, slot crc32 `52991a6d` | LED lit as intended (owner, by eye); **identical in full to host, 978 lines** |

The two guests differ only in one log string (the error text for a missing bus), which is not on the
path that ran. Both runs were flashed with `espflash flash --after no-reset` and `wasmicon deploy
--no-run`, then started with the board's reset button while a raw serial reader captured UART0.

### What this measurement does not say

- The SPI waveform was not measured with a scope. Only the visible colors and the host-call trace were
  checked; the trace cannot show whether the LED latched the right color
- The S3 run used the Freenove ESP32-S3-WROOM board, which carries the WS2812 on GPIO48. Earlier
  sections called the same board "DevKitC-1" (see §21)

## 20. lcd-demo-rs on the ESP32-C5 (2026-10-20)

`apps/lcd-demo-rs` (4088 B, slot crc32 `ed20d87f`) with the wiring table `lcd-cs=10 lcd-dc=0 lcd-rst=1`
on the Waveshare ESP32-C5-WIFI6-KIT, ILI9341 wired as in docs/abi-spec.md §8. Firmware built from
`165262b` plus the pad fix below, `trace=on`.

**Result: the picture appears and the trace is identical in full to the host over 14,352 lines**, the
same count as the Pico 2 W and the ESP32-S3 (§6, §7), including the CRC-32 of every `spi.write`.

### What was hit on the way

The first run already matched the host over 14,352 lines while the screen stayed blank, so the trace
could not show the faults. Three were found:

- **Firmware: the LP pads were never switched to the digital side.** On the C5, GPIO0..=6 are LP pads.
  `ports/esp32c5` wrote IO_MUX / GPIO registers directly and skipped what esp-hal's `init_gpio` does
  first: clear the LP mux bit in `LP_AON` and release the pad hold. `lcd-dc` (GPIO0) and `lcd-rst`
  (GPIO1) therefore never moved. `gpio_configure` now runs `Flex::new` first
- **Wiring: the ILI9341 VCC was not on 3V3.** The backlight stayed dark; the module side measured about
  1.5 V while the board's 3V3 pin read 3.3 V. With VCC tied to 3V3 the backlight came on
- **Wiring: SCK / MOSI sat on the UART pins.** With `--features hw-probe` (ported from the ESP32-S3 in
  this change) the ILI9341 ID read `00 00 00 00`, the red fill did not show, and a flood of garbage
  appeared on the trace UART during the fill. The probe's new pad loopback read every pin (CS, DC,
  RST, SCK, MOSI, MISO) back as driven, which ruled the firmware out. After the wires were moved off
  P2-2 / P2-3 (UART TXD / RXD) to GPIO24 / GPIO23, the screen turned red and the demo drew

### What this measurement does not say

- life-rs has not run on the C5 yet (it ran later: §53)
- The ILI9341 ID was not re-read after the wiring fix (the probe run that turned the screen red was not
  captured)

## 21. The ESP32-S3 board has 8 MiB of octal PSRAM (2026-10-22)

The ESP32-S3 board used throughout this report is a **Freenove ESP32-S3-WROOM board**. This report
called it "DevKitC-1" until 2026-10-22; its USB-UART bridge is a CH343, while the official
DevKitC-1 schematic has a CP2102N (§5). The module marking is not legible. The back of the board says
`*:PSRAM PIN` and marks GPIO35, GPIO36 and GPIO37, the pins an octal-PSRAM WROOM-1 gives to the PSRAM.

### `espflash board-info` does not show PSRAM

The same chip (MAC `3c:0f:02:f5:04:6c`, read both through `board-info` on the CH343 port and as the USB
serial number of the native USB-Serial-JTAG port) reports:

```
Chip type:         esp32s3 (revision v0.2)
Flash size:        8MB
Features:          WiFi, BLE, Embedded Flash
```

§7 read the missing PSRAM entry as "not fitted (N8, not N8R8)". **That reading was wrong**: the
measurement below finds working PSRAM on this chip. The `Features` line is not evidence either way.

### Measurement

A throwaway firmware outside the repository (esp-hal 1.2.1, `unstable`, `CpuClock::max()`, release
build) called `esp_hal::psram::Psram::new` with `PsramMode::OctalSpi` and default size detection, then
reported over USB-Serial-JTAG:

| | Result |
|---|---|
| Detected size | 8,388,608 B (8 MiB) |
| Write a per-word pattern over all 2,097,152 words, read it back | 0 mismatches |
| Sequential read, 1 MiB of `u32` | SRAM 10,934 us / PSRAM 31,951 us (about 2.9x) |
| 262,144 pseudo-random `u32` reads | SRAM, 64 KiB range: 29,226 us / PSRAM, whole 8 MiB: 248,564 us (about 8.5x) |

Together with 8 MB of flash this is an N8R8-class module.

### What this measurement does not say

- Quad mode was not tried; octal initialised on the first attempt
- The random-read row compares a cache-resident SRAM range with an 8 MiB PSRAM range, so it is the
  cache-miss case, not a typical guest. Interpreter speed with linear memory in PSRAM was not measured
- The PSRAM frequency was esp-hal's default (40 MHz); 80 MHz was not tried
- `esp-storage` reading straight into a PSRAM buffer was not tried

### The reserved PSRAM pins on hardware

`b3adf03` reserves GPIO33..=37 on the esp32s3 profile. Checked the same day on this board:

| Wiring table | Path | Result |
|---|---|---|
| `led = 33`, `35`, `37` in `[board.esp32s3.roles]` | `wasmicon check --board esp32s3` | rejected: `role gpio is reserved` |
| `led = 38` | `wasmicon check --board esp32s3` | pass |
| `led=35`, written to the config slot (0x110000) with `espflash write-bin`, bypassing the CLI | firmware built from `b3adf03`, boot log on UART0 | `wasmicon: role gpio is reserved, no roles` |
| `led=38`, written the same way | firmware built from `01d2fdf` plus the same change | `wasmicon: roles led=38` |

The config slot was left holding an empty table afterwards (`wasmicon: roles none`); the app slot holds
`apps/rgb-led-rs` (1247 B, crc32 `52991a6d`).

## 22. What esp-radio costs in RAM on the ESP32-S3 (2026-10-22)

Question (docs/TODO.md §5-3): can one firmware carry Wi-Fi and give its RAM to the arena when the app
does not use the network, deciding at boot from the app's imports?

A throwaway firmware outside the repository (esp-hal 1.2.2, esp-radio 1.0.0-beta.1 with `wifi`,
esp-rtos 0.4.0, esp-alloc 0.11.0, release build, `build-std` with `alloc`) was built three ways:
`none` without esp-radio; `link` with esp-radio linked but initialised only behind a run-time flag
that is false; `init`, the same binary shape with the flag true. `link` and `init` have identical
section sizes, which is the shape the one-firmware design would have.

### Static RAM: about 54 KiB, paid whether or not Wi-Fi starts

| Section | `none` | `link` / `init` | Difference |
|---|---|---|---|
| `.rwtext` | 4,976 | 8,804 | +3,828 |
| `.rwtext.wifi` (radio code the linker script keeps in IRAM) | 0 | 31,980 | +31,980 |
| `.data` + `.data.wifi` | 1,332 | 9,808 | +8,476 |
| `.bss` | 88 | 11,328 | +11,240 |
| Left for the stack | 334,340 | 278,816 | -55,524 |

IRAM and DRAM share the same SRAM on the ESP32-S3 (`.rwdata_dummy` mirrors the IRAM use), so all
55,524 B come out of what the arena and the native stack can have. Neither esp-hal 1.2.2 nor esp-radio
1.0.0-beta.1 has an option that moves `.rwtext.wifi` to flash.

### Heap: 49 KiB peak to start Wi-Fi and scan

`init` on the Freenove board, with a 64 KiB heap in the reclaimed region (`#[ram(reclaimed)]`,
`dram2_seg`, about 72 KiB, unused by `ports/esp32s3` today):

| Step | Heap in use |
|---|---|
| `esp_rtos::start` | 0 |
| `WifiController::new` | 46,844 B |
| `set_config` (station, default) | 46,844 B |
| `scan_async` (5 access points found, 169 ms) | 47,220 B |
| Peak over the run | 49,048 B |

esp-rtos and the radio were both started from inside the run-time branch; nothing before it had to
change. `scan_async` was driven by a busy-polling `block_on` from the main task while esp-rtos
preempted it.

### Applied to `ports/esp32s3` (without PSRAM)

| | Today | With esp-radio linked |
|---|---|---|
| Static use other than `ARENA` | 17,144 B | 72,668 B (64,476 B with the 8 KiB `SCRATCH` moved to `dram2_seg`) |
| Native stack | 17,416 B | 17,416 B |
| Room for `ARENA` | 307,200 B | at most 259,868 B |
| Linear memory | 4 pages | 3 pages (4 pages need 256 KiB plus about 32 KiB of runtime structures) |

So a boot-time split saves only the heap, and the heap fits in `dram2_seg`, which is free anyway. The
cost that matters is static: every app on such a firmware loses a page, Wi-Fi or not.

### Connecting and fetching over HTTP (2026-10-23)

The same probe, extended with embassy-net 0.9.1 (`dhcpv4`, `dns`, `tcp`, 3 sockets) run by esp-rtos's
embassy executor, joined a WPA2 access point, took a DHCP lease, resolved `example.com` and fetched
`/` over plain HTTP (one TCP socket with a 4 KiB receive and a 1 KiB send buffer). The heap was
100 KiB (64 KiB in `dram2_seg` plus 36 KiB in `.bss`) so it could not run out. The credentials were
passed as build-time environment variables; the binaries were deleted afterwards, and a read-back of
flash 0x9000..0x100000 found neither the SSID nor the password.

| Step | Time | Heap in use |
|---|---|---|
| Scan (9 access points) | 181 ms | 47,596 B |
| `connect_async` | 1,828 ms | 47,548 B |
| embassy-net stack created | | 47,776 B |
| DHCP lease | 563 ms | 47,724 B |
| DNS A query | | 47,724 B |
| TCP connect to port 80 | 1,009 ms | 47,996 B |
| `GET /` (890 B, `HTTP/1.1 200`) | 24 ms | 47,800 B |
| Peak over the run | | 51,208 B |

The network stack adds 11,104 B of static RAM on top of esp-radio (`.rwtext` +1,352, `.data` +1,096,
`.bss` +8,656 not counting the 36 KiB heap; the socket buffers and `StackResources<3>` are 7,888 B of
it). Linking esp-radio plus a TCP/IP stack therefore costs about 66,628 B of internal SRAM, which leaves
`ARENA` at most 248,764 B on `ports/esp32s3` without PSRAM: still 3 pages.

`embassy-time` timers need wakers from an embassy executor; a hand-written busy `block_on` panics in
the first DHCP timer. A port that offers networking would run an executor (esp-rtos provides one)
next to the interpreter.

### What this measurement does not say

- TLS (HTTPS) was not tried, so its heap and static RAM are unknown
- Whether 51 KiB peak fits a 64 KiB heap alone was not run (the heap had a second 36 KiB region)
- The guest-facing side (a WIT network interface, how a blocking interpreter drives the executor) is
  not designed
- The interpreter's speed with esp-rtos ticking was not measured
- Whether parts of the radio heap may live in PSRAM was not tried

## 23. The interpreter with its arena in PSRAM (2026-10-22)

Question (docs/TODO.md §5-10): how much slower is a guest when the arena, or only linear memory, lives
in the board's PSRAM (§21)?

An uncommitted experiment on top of `c23954a` added two features to `ports/esp32s3`, both mapping the
octal PSRAM with esp-hal's `Psram` (40 MHz default):

| Build | Bytecode, decode tables, `Exec` | Instance and linear memory | Page limit |
|---|---|---|---|
| `sram` (the port as is) | SRAM `ARENA` | SRAM `ARENA` | 4 |
| `psram-mem` | SRAM `ARENA` | a 6 MiB PSRAM slice passed to `instantiate` | 80 |
| `psram-all` | the 6 MiB PSRAM slice | the same slice | 80 |

`psram-mem` needs no runtime change: `instantiate` already takes its own `Arena`. All three were built
with `trace` off and run on the Freenove board at 240 MHz.

### `apps/bench-rs`: no difference

Two rounds each. Every item agreed across the three builds within 0.01% (integer loop 6.950 s, fib
0.812 s, sieve 2.206 s, life 0.863 s, `time.now-us` 10.76 ms, `gpio.write` 9.7 ms, `spi.write` 1 B
14.7 ms / 98 B 74.0 ms per 1000 calls), and the integer loop matches the 2026-10-11 ESP32-S3 record in
docs/TODO.md §4 (6.983 s). Its working
set is a few KB, so everything stays in the data cache.

### A guest that walks a large linear memory

A throwaway guest (2,294 B, not committed) grows linear memory and, for each region size, does 262,144
sequential writes, 262,144 sequential reads and 262,144 xorshift-random reads, all 32-bit
(microseconds):

| Region | Build | Write | Sequential read | Random read |
|---|---|---|---|---|
| 128 KiB | `sram` | 2,797,303 | 2,978,620 | 3,419,880 |
| 128 KiB | `psram-mem` | 2,816,704 | 2,998,159 | 3,536,642 |
| 512 KiB | `psram-mem` | 2,816,699 | 2,998,154 | 3,623,048 |
| 4 MiB | `psram-mem` | 2,816,699 | 2,998,153 | 3,647,867 |
| 4 MiB | `psram-all` | 2,817,121 | 2,998,352 | 3,649,593 |

`sram` cannot grow past 4 pages, so 128 KiB is its largest row. Against it, a 4 MiB region in PSRAM
costs +0.7% for writes, +0.7% for sequential reads and **+6.7% for random reads** (about 0.87 us more
per load, roughly 210 cycles per cache miss). The raw 8.5x of §21 is diluted by the interpreter's
roughly 10 us per loop iteration. Moving the interpreter's own state to PSRAM as well (`psram-all`)
adds under 0.1%.

### What this measurement does not say

- Both guests are a few KB of bytecode. A module larger than the data cache (DOOM) fetching its
  bytecode from PSRAM under `psram-all` was not measured; under `psram-mem` such a module would not fit
  the SRAM arena anyway
- PSRAM at 80 MHz was not tried
- Host calls that move guest buffers (`spi.write` of large blocks, assets reads) from PSRAM were not
  measured beyond the 98-byte `spi.write` above

## 24. `esp-storage` reads into PSRAM (2026-10-22)

Question (docs/TODO.md §5-10): can `FlashStorage::read` write straight into a PSRAM buffer? The port
reads the app into the arena and the guest's asset reads land in linear memory, so with the arena in
PSRAM (§23) both destinations would be PSRAM.

`esp-storage` 0.10.0 reads through `esp_rom_spiflash_read` into a 4 KiB buffer on the stack (internal
SRAM, inside a critical section) and then copies to the caller's slice with ordinary code, so the
caller's buffer is never touched while the ROM routine drives the SPI bus. Checked on the Freenove
board with a throwaway firmware outside the repository (esp-hal 1.2.1, octal PSRAM, 240 MHz):

| Check | Result |
|---|---|
| Flash 0x0..0x400000 read in 64 KiB pieces into SRAM vs. in one call into PSRAM | same CRC-32 (`89f1577a`) |
| Unaligned offset / length into PSRAM (1+3, 4095+2, 0x10003+5000, 0x100001+65535) against the same reads into SRAM | 4 of 4 equal |
| Eight more 4 MiB reads into PSRAM | 8 of 8 same CRC |
| A 4 MiB guard pattern elsewhere in PSRAM, checked after all of the above | 0 of 1,048,576 words changed |
| One 4 MiB read into PSRAM | 772,953 us (about 5.4 MB/s) |

### What this measurement does not say

- Writes and erases were not tried (the port does not write flash today)
- Reads were made with nothing else using PSRAM concurrently; the port is single-threaded, so that is
  the case that matters, but an interrupt handler touching PSRAM during a read was not tried
- The SRAM row's time includes the CRC, so it is not a read speed and is not compared

## 25. The `esp32s3-psram` firmware on hardware (2026-10-23)

Question (docs/TODO.md §5-10): does the `esp32s3-psram` profile (option (c), docs/app-workflow.md §4.7)
run on the Freenove board, with the arena in PSRAM, the wiring read from `[board.esp32s3.roles]` and
`deploy --monitor` handing over to `espflash monitor -c esp32s3`?

Firmware built from `b04c675`, `trace=on`, flashed with `espflash flash --after no-reset`. Apps were
flashed with `wasmicon deploy` built from the same commit.

| Check | Result |
|---|---|
| Boot with `--features psram` | banner `wasmicon esp32s3-psram`, identity `... pages=112 ... slot=v1/65536 roles=v1/4096 assets=v1/7270400`; PSRAM mapped, no halt |
| `apps/rgb-led-rs` (1247 B, crc32 `52991a6d`), `deploy --board esp32s3-psram --monitor` | the hand-off to `espflash monitor` worked; **identical in full to host, 978 lines** |
| `apps/blink-rs` (759 B), `deploy --board esp32s3-psram` from the app's directory | `deploy` printed `wiring: led=2` and the board printed `roles led=2`, the table from `[board.esp32s3.roles]` |
| The throwaway guest of §23 (2,294 B), `esp32s3-psram` | grew to 4 MiB (65 pages) and finished; times equal to §23's `psram-all` row within 0.001% |
| The same guest on the plain `esp32s3` firmware | identity `pages=4`; stopped with `cannot grow to size=524288` after the 128 KiB row, as expected |

The membench numbers (microseconds, 4 MiB region): write 2,817,120, sequential read 2,998,353, random
read 3,649,594.

The board was left with the plain `esp32s3` firmware built from `b04c675` and `apps/rgb-led-rs` in the
slot (re-deployed with `--board esp32s3`, again identical to host over 978 lines).

### What this measurement does not say

- The halt path (a module without PSRAM, or one with less than 8 MiB) was not exercised; the board on
  hand has 8 MiB
- The 112-page limit itself was not reached: the guest stopped at 65 pages by design
- No app larger than a few KB of bytecode ran from the PSRAM arena (the open question in §23 stays)
- Run from the repository root, `deploy` found no `wasmicon.toml` and wrote an empty wiring table
  without stopping. That is the known gap in docs/TODO.md ("stop `deploy` when no manifest is found"),
  not something this profile adds

### A second board: ESP32-S3-WROOM with 2 MiB of quad PSRAM

A board marked only "ESP32-S3-WROOM" (rev v0.2, 8 MB flash, MAC `d8:3b:da:78:32:94`), firmware and
CLI built from `9f059b2`:

| Check | Result |
|---|---|
| `esp32s3-psram` firmware | identity `pages=112`, then `wasmicon: psram missing or smaller than the arena, halt`: the halt path works |
| The throwaway probe of §21 with `PsramMode::OctalSpi` | `size=0`: octal init failed, nothing mapped |
| The same probe with `PsramMode::QuadSpi` | **2 MiB mapped**; a pattern over all 524,288 words read back with 0 errors; 1 MiB sequential read 6.5x and random reads 19x slower than SRAM |
| Plain `esp32s3` firmware, `apps/rgb-led-rs` | **identical in full to host, 978 lines** |

So the module is an N8R2 (quad PSRAM). The `esp32s3-psram` firmware cannot use it: it asks for octal
mode and 8 MiB.

Getting there:

- Over the board's USB-serial bridge (WCH, the same kind as on the Freenove board), short commands
  worked but every command carrying a data block failed with `Other (0x1)` (`MemData` for the stub,
  `FlashData` without it). Flashing went through the native USB port (USB-Serial-JTAG) instead, and the
  bridge was used only to read UART0
- Opening the bridge with DTR/RTS asserted, or resetting through the native USB port while the bridge
  was open, booted the chip into download mode (`boot:0x0`). A reader that opens the bridge with
  DTR/RTS deasserted (pyserial) caused a power-on reset and a normal boot, which was enough to capture
  each run
- The firmware that came on the board was overwritten without a backup

## 26. The 1 MiB app slot and the raised `esp32s3-psram` limits on hardware (2026-10-26)

Question (docs/TODO.md §5-10): with the app slot at 1 MiB on both ESP32-S3 profiles, the config slot
at `0x200000` and assets at `0x201000`, and the `esp32s3-psram` limits raised (control depth 256, call
depth 128, operand stack 4096 slots, scratch 16 KiB), do both firmwares still run apps as on the host,
does the deeper limit hold on the board, and what does the larger slot cost `deploy`?

Freenove board (MAC `3c:0f:02:f5:04:6c`), both firmwares and the CLI built from `36a4ddd`, `trace=on`,
flashed with `espflash flash`. Apps were flashed with `wasmicon deploy` from their own directory.

| Check | Result |
|---|---|
| Boot, `esp32s3-psram` | identity `... pages=112 ... slot=v1/1048576 roles=v1/4096 assets=v1/6287360` |
| Assets written under the old layout (at `0x111000`) | `wasmicon: assets empty, no assets`, as expected |
| `apps/rgb-led-rs` (1247 B, crc32 `52991a6d`), `esp32s3-psram` | **identical in full to host, 978 lines** |
| `wasmicon assets write --board esp32s3-psram` in `apps/assets-rs` | 16,384 B to `+0x201000` in 1.6 s; the board printed `assets hello.txt=27 pattern.bin=4100` |
| `apps/assets-rs` (2422 B), `esp32s3-psram` | **identical in full to host, 30 lines**; the blob reads land in linear memory in PSRAM, so they went through the 256-byte stack window |
| A throwaway guest: 200 nested `block`s in one function, then a recursion 120 calls deep with 29 locals per frame (about 3,500 operand slots), `esp32s3-psram` | `wasmicon check --board esp32s3` fails it (`control stack overflow`), `--board esp32s3-psram` passes; on the board it **logged `deep ok`** (the recursion's sum checked by the guest) |
| The same guest with the recursion 200 calls deep | `wasmicon: call stack exhausted [exhausted]`, a trap and not a crash |
| Boot, plain `esp32s3` | identity `... pages=4 ... slot=v1/1048576 roles=v1/4096 assets=v1/6287360` |
| `apps/assets-rs` and `apps/rgb-led-rs`, plain `esp32s3` | identical in full to host, 30 and 978 lines; the assets written above were found |

What the larger slot costs `deploy` (`espflash write-bin` to `0x100000`, the 1263-byte packed app padded
with `0xff`, wall time including the connection, two runs each):

| Image | Time |
|---|---|
| Padded to 64 KiB (the old slot) | 1.48 s, 1.49 s |
| Padded to 1 MiB (the new slot) | 3.09 s, 3.07 s |
| `wasmicon deploy --no-run --board esp32s3-psram` (1 MiB + 4 KiB, through the CLI) | 7.90 s |

So the 1 MiB slot adds about 1.6 s to every deploy. The rest of the 7.9 s is the CLI's own espflash run
(connect, stub, check), not the slot size.

The board was left with the plain `esp32s3` firmware built from `36a4ddd`, `apps/rgb-led-rs` in the app
slot and the `apps/assets-rs` assets in the assets slot.

### What this measurement does not say

- `read_nor` straight into PSRAM was not tried; the `psram` build still always uses the window
- No app larger than a few KB of bytecode ran, so the 1 MiB slot was not filled and the copy of a large
  app into the PSRAM arena was not timed
- The 16 KiB scratch was exercised only by the 200-block guest, not by a module with many large functions
- The N8R2 board of §25 was not re-flashed with the new layout

## 27. `display-demo-rs` through the ILI9341 display backend on the ESP32-S3 (2026-10-27)

Question: does the `wasmicon:device/display` ILI9341 backend (docs/device-layer.md §5.3) drive a panel
on hardware, and does the guest's trace stay equal to the host mock's, with the backend's own SPI and
GPIO traffic out of it (docs/device-layer.md §7)?

ESP32-S3 (chip revision v0.2, 8 MB flash, MAC `28:84:85:a4:24:9c`) with an ILI9341 wired as for
`apps/lcd-demo-rs` (CS=GPIO10 / DC=GPIO14 / RST=GPIO15, SCK=GPIO12 / MOSI=GPIO11). Firmware and CLI built
from `31516b9`, `trace=on`, flashed with `espflash flash --after no-reset`. The app was flashed with
`wasmicon deploy --board esp32s3 --monitor` from `apps/display-demo-rs`, which wrote config slot version 2
with the display entry of its `wasmicon.toml`.

| Check | Result |
|---|---|
| Identity line | `... abi=wasmicon:hal@0.1.0 device=wasmicon:device@0.1.0 trace=on pages=4 if=gpio,i2c,spi,time,log,board,assets,display slot=v1/1048576 roles=v2/4096 assets=v1/6287360` |
| Config slot banner | `wasmicon: roles none display=ili9341 spi=0 cs=10 dc=14 rst=15 rotation=90` |
| `apps/display-demo-rs` (3496 B, crc32 `4b1fdcec`) | ran to `display-demo done`; **identical in full to `wasmicon run --trace` on the 320x240 host mock, 1,164 lines** (`wasmicon trace diff` and `verify/diff-traces.sh`). No line of the panel's init sequence or pixel traffic is in the trace |
| The panel | the demo screen appeared (observed by the owner) |

The board was left with this firmware, `apps/display-demo-rs` in the app slot, and the assets slot as it
was (`doom1.wad`).

### What this measurement does not say

- Only that the picture appeared was reported. The color order of the bars, the gray ramp, the moving
  square and whether the picture stays after the run (the floating `RESET` of docs/TODO.md §2, which the
  backend should avoid by never releasing the line) were not reported one by one
- Only rotation 90 ran; 0, 180 and 270 have never driven a panel
- The Pico 2 W, the ESP32-C5 and the ESP32-P4 were not run with the backend
- The time the demo takes was not measured

## 28. Bring-up of the M5Stack Tab5's own display (ESP32-P4, 2026-10-27)

Question: can `ports/esp32p4` drive the Tab5's MIPI-DSI panel with esp-hal 1.2 on v1.0 silicon, without
interrupts, so that a `tab5` display backend (docs/device-layer.md §10, stage 4) can be written, and what
does it take?

M5Stack Tab5: ESP32-P4 rev v1.0, 16 MB flash, 32 MB PSRAM at 0x48000000, MAC `30:ed:a0:e2:9d:0a`. The
panel answers as an ILI9881C (GT911 touch at I2C 0x14, product ID `911`). Firmware `ports/esp32p4`
with the `tab5-probe` feature (it runs the probe after the identity line and runs no app), built from the
uncommitted tree on `4f13ca8`; its sources are the commit that adds this section. UART0 captured at
115200 with `wasmicon monitor`. The probe draws a fixed portrait test picture (eight color bars, a
16-step gray ramp, an 8-pixel white frame and a 1-pixel white center line) and logs once a second.
The owner watched the panel and, for comparison, ran M5GFX 0.2.32 sketches drawing the same picture.

| Step | Result |
|---|---|
| IO expanders (PI4IOE5V6408 at 0x43 / 0x44, internal I2C GPIO31/32) | written with M5GFX's values; output / direction read back `0x76`/`0x6f` and `0x89`/`0xb9`, unchanged every second for 142 s |
| PSRAM (hex mode) | 200 MHz fails (esp-hal clocks it from a 500 MHz MPLL, which 200 does not divide; the size reads 0). 125 and 250 MHz pass an 8 MiB pattern test. Initializing PSRAM after DSI turns the D-PHY LDO off (esp-hal rewrites every external LDO), so PSRAM comes first |
| D-PHY PLL | esp-hal computes M/N for a 40 MHz reference, but the PLL reference on this revision is PLL_F20M, so every lane rate came out half (a doubled, sheared picture and `int_st1` = `0x80`, payload write error). Rewriting M=52, N=1 (1040 Mbps), hsfreqrange 0x2A and escape divider 7 fixes it; read back `0x44`=`0x54`, `0x18`=`0x13` |
| Init commands | 197 commands, byte-identical to M5GFX's four lists (compared mechanically), 120 ms after sleep-out; sent with bounded waits, no read (a bus turnaround hung the host) |
| Video | DPI 80 MHz from PLL_F240M, M5GFX's porches, burst mode; VDMA channel 0 in reload mode (one block is one frame), no interrupt. The panel shows the picture; host `int_st0` and `int_st1` stayed 0 for every logged second |

Faults found on the way, each tested on the panel:

| Symptom | Cause | Test |
|---|---|---|
| Momentary full-screen cyan | The bridge fills an underrun with `dpi_rsv_dpi_data`, reset value `0x3fff` (cyan in RGB565) | set to 0: the flashes turned black |
| The flash came once a second | With IOC_BlkTfr set, the VDMA held each frame until the block-done status was cleared, and the CPU missed it while it logged and read the expanders | without IOC: no flash; the bridge FIFO's minimum rose from 0 to `0x2ff` words per second, over 64 s |
| The screen stuck cyan after about 2 min | The probe returned after its 120 s loop and dropped its drivers | a loop that never returns: the picture stayed for 361 s and longer |
| A dark haze over a faint old picture for a moment at power-on | The backlight came on before the PSRAM test, the DSI bring-up and the panel init, so the unfed panel was lit | the backlight held low until 50 ms after video starts: the haze is gone |
| A small pop from the speaker at power-on | M5GFX's expander table sets output bit 1 of 0x43, the speaker amplifier (M5Unified switches it on only after configuring the ES8388 codec) | the bit kept low: no pop |
| A shimmer on the last ~40 rows of the bright grays (a phone video, frame by frame) | **Not fully found.** Not PSRAM (same at 125 MHz), not a D-PHY set up twice (same after one bring-up in shutdown). The D-PHY LDO: esp-hal writes `ext_ldo_p0_0p2a_ana` = `0x93000000` (dref 9, mul 6, uncalibrated); ESP-IDF leaves `0xe5800000` (dref 14, mul 3, detector on, from eFuse) | writing `0xe5800000`: the owner saw the shimmer much reduced. Also setting `lp_vact_en` and `bta_en` as ESP-IDF does: no visible change |

M5GFX drew the same picture with no flicker at all. A register dump of both firmwares (DSI host, bridge,
DW-GDMA, HP_SYS_CLKRST, PMU external LDOs, PSRAM MSPI0, D-PHY test registers 0x00 ... 0x7f), taken
3 s after the picture, differed beyond counters and pointers only in: the DMA mode (linked list there,
reload here), the two host bits named above, clock gates of other peripherals, the PSRAM MSPI timing and
two other LDOs (`ext_ldo_p0_0p1a` bypassed to the rail there; `ext_ldo_p1_0p1a` dref / mul).

### What this measurement does not say

- No app ran: there is no `tab5` backend yet, and no trace was compared
- The D-PHY LDO value is the one this unit's ESP-IDF run left, written as a constant; it is not
  computed from eFuse, and another unit may need another value
- The last runs had PSRAM at 125 MHz; 250 MHz was not repeated after the IOC and LDO changes
- The residual shimmer has no cause; the remaining register differences were not tried one by one
- The frame rate rests on the block-done count taken while IOC was set (64 or 65 a second, as the timing
  gives 64.3). The bridge's raw underrun and vsync flags stayed 0 throughout and count nothing here
- The touch panel, the backlight level (GPIO22 is driven high; M5GFX uses PWM) and the expanders'
  other outputs were not examined. The speaker amplifier stays off, so nothing was played

## 29. `display-demo-rs` through the `tab5` display backend on the M5Stack Tab5 (2026-10-28)

Question: does the `tab5` backend (`ports/esp32p4/src/tab5.rs`, docs/device-layer.md §5.3) drive the
Tab5's own panel for an app, with the guest's trace equal to the host mock's at the panel's size?

The Tab5 of §28 (ESP32-P4 rev v1.0, MAC `30:ed:a0:e2:9d:0a`, ILI9881C panel). Firmware `ports/esp32p4`
with `trace=on`, built from the uncommitted tree on `c31f9e5` (its sources are the commit that adds this
section) and flashed with `espflash flash --after no-reset`. `apps/display-demo-rs` (3496 B, crc32
`4b1fdcec`) went to the slot with `wasmicon deploy --board esp32p4 --no-run`, which wrote config slot
version 2 with `@display=tab5` from its `wasmicon.toml`. The owner power-cycled the board four times;
UART0 was captured at 115200. The reference is
`wasmicon run --trace --display-size 720x1280` on the host.

| Check | Result |
|---|---|
| Boot lines | `wasmicon: roles none display=tab5`, then `wasmicon: display tab5 up, d-phy ldo dref=14 mul=3` |
| D-PHY supply from eFuse | dref 14 / mul 3, the setting ESP-IDF left on this unit (§28); esp-hal's own is dref 9 / mul 6 |
| `wasmicon check --board esp32p4` | `display tab5 ok`, pass |
| Trace | **identical to the host mock at 720x1280, 4,494 lines, on each of the four boots** (`verify/diff-traces.sh`, one boot at a time) |
| The panel (observed by the owner) | the demo screen appeared; the color bars in order (red, orange, yellow, green, cyan, blue, magenta, white); the picture stays after the moving square stops |
| Time to the picture, trace on | slow: about 213 KB of trace go out before the first `present` (2,048 `write-rect` calls for the gray ramp), about 18 s at 115200 baud. The bars drawn before the ramp appeared part by part as the cache wrote them back |
| Time to the picture, trace off (`--no-default-features`, same app) | much faster, "still a little slow" (the owner); not measured |

The board was left with the trace-off firmware and `apps/display-demo-rs` in the app slot.

**Repeated after the review of PR #12 (same day).** The panel now comes up at the guest's first `open`
(`Board::display_open`) instead of at boot, and the bring-up has bounded waits and holds the backlight
low from its first step. Firmware `trace=on`, built from the uncommitted tree on `1103aeb` (its sources
are the commit that records this), the slots as above, one power cycle:

| Check | Result |
|---|---|
| Boot lines | `... roles none display=tab5`, the slot line, then at the open `wasmicon: display tab5 bring-up` and `wasmicon: display tab5 up, d-phy ldo dref=14 mul=3` |
| Trace | identical to the host mock at 720x1280, 4,494 lines |
| The panel (the owner) | the demo screen as before; no haze and no speaker pop at power-on |

The board was left with this trace-on firmware.

**Repeated after the second review of PR #12 (same day).** PSRAM now comes up at boot when the config
slot names the panel (its init rewrites every external LDO, which should not happen under a running
guest); the panel still comes up at the first `open`. The internal I2C has a per-byte timeout, and the
cache write-back is one call per level, L1 then L2. Firmware `trace=on`, built from the uncommitted tree on
`95d25f6` (its sources are the commit that records this), the slots as above. The capture holds one
boot:

| Check | Result |
|---|---|
| Boot lines | `... roles none display=tab5`, the slot line, no failure at boot, then at the open `wasmicon: display tab5 bring-up` and `wasmicon: display tab5 up, d-phy ldo dref=14 mul=3` |
| Trace | identical to the host mock at 720x1280, 4,494 lines |
| The panel (the owner, after power cycles) | the same picture as before; no haze and no speaker pop at power-on |

The board was left with this trace-on firmware.

### What this measurement does not say

- How long the trace-off run takes, and where that time goes (interpreter, the panel
  bring-up, cache write-back) was not measured
- The faint shimmer on bright grays of §28 was not looked at again
- PSRAM ran at 125 MHz; 250 MHz was not tried with the backend
- Only this unit's eFuse was read; the calculation has not met another calibration
- No rotation exists; a Tab5 with an ST7121 / ST7123 panel was not available (the backend refuses one
  by its touch controller and leaves the board without a display)
- `present` does not wait for vertical blank; tearing was not looked for
- A DCS command with more than 63 parameter bytes (the streamed long-packet path) was not sent: no init
  list has one. A PSRAM failure at boot (printed then, `io` at the `open`) was not produced

## 30. DOOM on the `esp32s3-psram` firmware, as reported by the DOOM port (2026-10-27)

**Not measured in this repository.** The figures below were reported by the agent porting DOOM
to Wasmicon (a separate clone, its own scripts and its own UART0 reader) and are recorded so
that the open items in docs/TODO.md §5-10 can cite them. Nothing here was rerun here.

Setup as reported: a second Freenove ESP32-S3 board (MAC `28:84:85:a4:24:9c`, not the board of
§26), firmware `ports/esp32s3 --features psram` and the CLI both built from `31516b9`. That
commit is on the `feat/device-layer` branch, seven commits past `main` at the time
(`e4919e9`); one of them changes the config slot format, so the identity says `roles=v2`
where §26 says `v1`.

| Check | Reported result |
|---|---|
| Boot | `wasmicon esp32s3-psram`, identity `pages=112 slot=v1/1048576 roles=v2/4096 assets=v1/6287360`; no PSRAM halt; `assets doom1.wad=4196020`; `slot 414951 B crc32=7fdb30a6` |
| Trace, 541 frames (`FRAMES=500 PREVIEW=100`) | 2,004 lines on both sides; the 1,968 lines other than 18 timing messages (startup / frame / done) match, including the data of 819 `blob.read` calls and 5 preview images. `trace diff` stops at the first timing line, so the comparison without them was a script of the DOOM port |
| First `open` of the 4,196,020 B asset (its CRC check) | 1.65 s (from the trace line before `blob.open` to the `blob.open` line) |
| App copy at boot: the slot CRC stream, the copy into the PSRAM arena and its verify, 414,951 B | 0.32 s |
| Speed | 541 frames in 378 s: title 0.26 s per frame, demo 0.99 s per frame; 22.0 s to the first frame. The host runs the same in 5.2 s (0.18 s for the title) |
| Linear memory | the guest's heap is 4,485,976 B on both sides, inside the 112-page limit |
| `wasmicon deploy --no-run` of the 414,951 B app | 23 s (§26: 7.9 s for a 1,247 B app; the image is real bytecode, not `0xff` padding that compresses) |
| `wasmicon assets write` of the 4.2 MB image | 202 s at 115200 baud |

Also reported:

- `deploy --monitor` ends after 3 s of silence, before DOOM's first frame (the CRC check
  alone takes 1.65 s and level loading longer), so the run was captured with `--no-run` and
  the DOOM port's own reader
- With a CP2102N left on UART0, both espflash's DTR/RTS reset and the `RST` button booted into
  download mode (`boot:0x0`). When another espflash opened the CH343 port, about 35
  `rst:0x1 (POWERON)` resets appeared within 1.2 s, then a normal boot (`boot:0x8`). The
  mechanism was not found; the symptom is the one of §12 and §14

### What this report does not say

- Nothing here was reproduced in this repository, and the firmware was not built from `main`
- Real play was not measured: DOOM's input path is not implemented yet, so the deepest call
  chain is still the demo's (47, docs/TODO.md §5-10)
- No app close to the 1 MiB slot was copied; DOOM's 415 KB is the largest so far

## 31. `--flash-baud` on the ESP32-S3 (2026-10-28)

Question (docs/TODO.md §5): which flashing speeds does the Freenove board's CH343 hold, and what do
they save on a multi-megabyte `assets write`, which took 202 s at espflash's default 115200
(docs/verification-report.md §30)?

The second Freenove board (MAC `28:84:85:a4:24:9c`, the DOOM port's board), the CLI built from
`1b3106a`, espflash 4.5.0 through the CH343 port, `ESPFLASH_BAUD` unset. The image was a 4,202,496-byte
assets slot image (one 4,196,020-byte asset) of random bytes, which espflash cannot compress, so these
are the slowest case; DOOM's WAD at 115200 took 202 s against 381 s here. The firmware was left as it
was; only the assets slot was written. The whole 8 MiB flash was read first and written back at the end
(below).

| Write to `0x201000` | Time |
|---|---|
| `wasmicon assets write --board esp32s3-psram --flash-baud 921600` (through the CLI, ends with a reset) | 64.3 s |
| `espflash write-bin --after no-reset`, default 115200 | 381.5 s |
| the same with `--baud 1500000` | 57.3 s |
| the same with `--baud 2000000` | 49.3 s |
| the same with `--baud 3000000` | 44.4 s; read back at 3000000, equal byte for byte |

Above 1.5 Mbaud the gain flattens: erasing and writing the flash, not the line, sets the time. No speed
up to 3 Mbaud failed. Each speed got its own random image: writing an image equal to what the flash
already holds took about 8 s at any speed, because espflash skips a region whose checksum matches. A
timing taken with the same image twice measures that skip, not the write.

Writing back the board's own contents: 7 MiB (`0x100000` to the end) took 58.2 s at 3 Mbaud, and the
whole 8 MiB read back at 3 Mbaud was equal to the copy taken before. Reading 8 MiB at 921600 took 115.5 s.

### Where the board got stuck

- After the CLI's write ended with a reset, espflash could not connect through the CH343 at any speed,
  115200 included (`Failed to connect to the device`). The writes above at 1.5 / 2 / 3 Mbaud first
  failed this way, and passed once the board was put into download mode by hand (`BOOT` held while
  `RST` was pressed). So `--after no-reset` was used for the timings, and the speed was never the cause
- After a reset, nothing came out of UART0 (read through the CP2102N, which carried espflash's own
  exchange with the ROM), neither the ROM's lines nor the firmware's identity line. The same as the DOOM
  port's report of `boot:0x0` with the CP2102N attached (docs/TODO.md §1.3)

### `deploy --idle` and `--timeout` on the first board

The capture was then run on the board of §26 (MAC `3c:0f:02:f5:04:6c`, plain `esp32s3` firmware from
`36a4ddd`, CH343 only), which boots after a reset. The guest was a throwaway module: log `quiet start`,
sleep 6 s, log `after 6 s`, sleep 6 s, log `quiet done`. Each run was one
`wasmicon deploy quiet.wasm --board esp32s3 --flash-baud 921600 --monitor ...`:

| Options | Result |
|---|---|
| none (`--idle 3`) | `went silent: 1907 B / 2 trace lines` after 7.4 s: only the first call, the cut the DOOM port reported |
| `--idle 8` | `went silent: 2043 B / 6 trace lines` after 24.4 s: all three calls |
| `--idle 0 --timeout 25` | `hit the time limit: 2043 B / 6 trace lines` after 32.1 s: all three calls |

`wasmicon trace diff` called the `--idle 8` and `--idle 0` captures a match (6 lines) and stopped the
default one at line 3, where it ends. On this board `deploy --monitor` flashed, reset and captured in one
command; the app ran without pressing `RST`. The board was left with the throwaway guest in the app slot.

### What this measurement does not say

- The time `deploy --flash-baud` saves was not measured: the 1 MiB app slot image was the same on each
  run, so espflash skipped the write (above)
- Speeds above 3 Mbaud, and the CP2102N as a flashing port, were not tried
- A compressible image (such as DOOM's WAD) was not timed at the higher speeds

## 32. DOOM on `main` through the CH343 alone, as reported by the DOOM port (2026-10-28)

**Mostly not measured in this repository.** The DOOM port reported the run below from its own clone
(logs in that clone, `logs/2026-10-28-esp32s3-psram-ch343/`). Only the `espflash monitor` options were
checked here.

Setup as reported: the board of §30 and §31 (MAC `28:84:85:a4:24:9c`) with only its CH343 in use. The
CP2102N stayed wired to UART0 (confirmed by the owner) with its USB connected to the Mac; its port was
not opened.
Firmware `ports/esp32s3 --features psram` and the CLI both built from `main` at `6a54de7`, flashed with
`espflash flash --baud 921600` (4 s for 211 KB). App slot: DOOM; assets slot: the WAD.

| Item | Result |
|---|---|
| Reset and boot | `espflash board-info` connected at once; every reset booted normally (`boot:0x8` / `0x28`), no `boot:0x0` |
| `wasmicon deploy build/doom.wasm --flash-baud 921600 --monitor --idle 0 --timeout 600` | flashed, reset and captured in one command |
| The first attempt, onto the plain `esp32s3` firmware left by §27 | `arena too small for the slot app, idle`. The firmware read the roles and slot written by the `6a54de7` CLI first, so the config slot format is the same on both sides |
| Start-up, frames | 21,969 ms to start (as on 2026-10-27); 541 frames in 378.47 s against 378.48 s; per-35-frame averages within 20 us; heap 4,485,976 B. No difference from `31516b9` |
| The 1 MiB app slot image, changed | 9 s at `--flash-baud 921600` (23 s at 115200 on 2026-10-27); 3 s when unchanged |
| Longest silence in the timed log of 2026-10-27 | 40 s (35 demo frames), so `--idle 60` covers DOOM (confirmed below); `--idle 0 --timeout 600` waits the full 600 s after the run ends |

### The capture was rewritten by `espflash monitor`

In 25 of 819 `blob.read` results the data dump began with something like `0x40004800`.
`espflash monitor`, which `deploy --monitor` uses on a shared port, took it for a code address and
added a symbol line in color, so the capture held lines the board never printed:

```
< 0 [len=5192 data=0x400048001f0043000801000055010000..len=5192 crc32=2c65bea7]
ESC[38;5;11m0x40004800 - __call_r_lld_scan_sync_accept
    at ??:??
ESC[39m> wasmicon:hal/assets@0.1.0/[method]blob.read(1, 3820860, 10088)
```

`trace diff` counted 1,979 trace lines and stopped at line 65. With the two added lines and the color
codes removed by hand, the capture matched the host and the log of 2026-10-27 in 1,970 lines.
`espflash monitor` (4.5.0) has `--no-addresses` ("Disable address resolution"), and `deploy --monitor`
now passes it.

The DOOM port then took the capture again with the CLI built from `68cb1d3` (the firmware stayed at
`6a54de7`; that commit changed only the CLI):
`deploy build/doom.wasm --flash-baud 921600 --monitor --idle 60 --timeout 600`.

| Item | Result |
|---|---|
| The capture as taken | no ESC byte, no added line, 2,004 trace lines |
| `trace diff --ignore "startup: " --ignore "frame " --ignore "done: "` | `match: 1970 lines` (34 lines ignored on each side) against the host trace, the board log of 2026-10-27 and the hand-cleaned capture above, with no hand editing |
| `--idle 60` | `went silent: 155714 B / 2004 trace lines` 60 s after the last line, exit 0; 465 s from start to end (3 s flashing, 22 s start-up, 378 s of frames, 60 s of silence), against 600 s with `--idle 0 --timeout 600` |
| Unchanged slot image | written in 3 s; normal boot (`boot:0x8`) |
| Repeatability | start-up 21,968,970 us as in the previous run; `done` at 378,471,633 us against 378,471,632 us; every other timing within 1 us |

### The CP2102N does not reproduce the stuck boots

The DOOM port then tried three things with the adapter still wired, each verifying an unchanged image
(nothing written):

- Its own reader opened the CP2102N port, releasing DTR / RTS and pulsing RTS: the chip was not reset,
  and the running app went on (twice). Its timed log of 2026-10-27 agrees: the reset was issued at
  0.000 s and the ROM's lines came 4.1 s later, from espflash on the CH343
- With that port held open, `deploy --monitor` through the CH343 entered the bootloader, verified the
  image and booted (`boot:0x8`). The adapter's reader got the boot and identity lines and 1,258 trace
  lines equal to the CH343 capture, and the three `boot:0x0` lines printed while espflash was connected
  reached the adapter too, so the ROM's output reaches it in download mode as well. Start-up took
  21,968,970 us, the fourth time on the `6a54de7` firmware
- The steps of 2026-10-27 by hand: `deploy --no-run` through the CH343 (an unchanged image, so the chip
  waited in the bootloader after `--after no-reset`), then the adapter's port opened (DTR / RTS
  released), then `RST` pressed by the owner. The chip booted (`rst:0x1 (POWERON),boot:0x8`), printed
  the identity line (`git=6a54de7`), the assets and the slot, and ran the app; start-up 21,968,970 us,
  the fifth time on that firmware

So neither the wires, nor an open adapter port, nor `RST` after `--no-run` reproduces the `boot:0x0`
after `RST` of 2026-10-27 or the silent UART0 of §31. The one known difference from 2026-10-27 is that
an image was actually written then.

The DOOM port suggests that silence means the ROM did not run at all, and that an unpowered CH343 and its
reset circuit held EN or GPIO0 while the CH343's USB was unplugged. That does not fit §31 as recorded:
the CH343's USB was connected throughout, and espflash talked through it right before the silent resets.
It stays a candidate for 2026-10-27 only, a weak one since the steps of that day did not reproduce.

### What this report does not say

- What stopped the board on 2026-10-27 and in §31; neither was reproduced (docs/TODO.md §1.3)
- Real play: DOOM's input path is still missing

## 33. `read_nor` straight into PSRAM (2026-10-28)

Question (docs/TODO.md §5-10): can the port's direct path, `FlashStorage::read_nor` handing a PSRAM
destination to the ROM flash routine, be used in the `psram` build? §24 checked only the copy out of an
SRAM buffer. The checks are §24's, with the direct path in place of `FlashStorage::read`, compared with
the 256-byte window the `psram` build uses today (`read_flash` in `ports/esp32s3/src/board.rs`).

The board of §30 to §32 (MAC `28:84:85:a4:24:9c`, octal PSRAM, 240 MHz), a throwaway firmware: the
`psram` build of `b78dd6e` (esp-hal 1.2.1, esp-storage 0.10.0) with a probe that runs right after PSRAM
is mapped and before anything else. The 8 MiB arena was split in two: reads land in the lower 4 MiB, and
the upper 4 MiB holds a guard pattern (one value per word) written first and checked last. Run twice from
reset; both runs printed the same lines.

| Check | Result |
|---|---|
| Flash `0x0..0x400000` through the window into PSRAM | CRC-32 `b30eab8a` |
| The same with `read_nor` straight into PSRAM, nine times | 9 of 9 the same CRC |
| Word-aligned requests at destinations off the cache line (destination +4, +12, +36, +68, +100), 4 B to 64 KiB, flash offsets `0x0`, `0xffc`, `0x10004`, `0x100000`, `0x201000`, `0x7ff000`, against the same range through the window | 6 of 6 equal; the 4 bytes before and 256 after each destination unchanged |
| The guard pattern, after all of the above | 0 of 1,048,576 words changed |
| 4 MiB through the window (read and copy) | 817,802 us (5.1 MB/s) |
| 4 MiB with `read_nor` straight into PSRAM | 689,640 us (6.1 MB/s), 16% less time |

So on this board the ROM routine stores into PSRAM correctly while it drives the flash: no wrong byte,
nothing outside the destination touched. Before and after the run the firmware region (`0x0..0x100000`)
was read and written back; the read-back equalled the copy and DOOM booted from it.

### What this measurement does not say

- Only bulk reads were timed. The guest's reads are a few KB (DOOM: 819 `blob.read` calls), where the
  window's cost per 256-byte call may weigh differently; no app was run with the direct path
- Nothing else touched PSRAM during a read, and there was no interrupt handler using PSRAM, as in §24
- One board, one PSRAM die and one esp-storage version; ESP-IDF still never lets a flash read land in
  PSRAM, so a different chip revision or library version could differ

## 34. DOOM through `wasmicon:device/display` on the ESP32-S3, as reported by the DOOM port (2026-10-29)

**The panel and the timings were not measured in this repository.** The DOOM port reported two runs
from its own clone (logs in that clone, `logs/2026-10-28-esp32s3-psram-panel/` and
`logs/2026-10-29-esp32s3-psram-panel-split/`: capture, `deploy` output, the host trace of the same module
and the host mock's last frame). The trace comparisons below were re-run here on those logs with the
`wasmicon` CLI built from `69b53da`.

Setup as reported: the board of §30 to §33 (MAC `28:84:85:a4:24:9c`) with the ILI9341 of §27, firmware
`ports/esp32s3 --features psram` from `6a54de7`, CLI from `68cb1d3`. The DOOM module's `wasmicon.toml`
has `[board.esp32s3.display]` (`ili9341`, CS 10, DC 14, RST 15), which `deploy` wrote into the config
slot. The module opens screen 0, reads 320x240, clears it with one `fill-rect`, then each frame converts
DOOM's 320x200 8-bit indexed frame to RGB565 in the guest through a 256-entry table and sends it with
one `write-rect` at (0,20) and one `present`.

| Item | Result |
|---|---|
| Identity line | `... git=6a54de7 ... device=wasmicon:device@0.1.0 trace=on pages=112 if=gpio,i2c,spi,time,log,board,assets,display ...` |
| Config slot banner | `wasmicon: roles none display=ili9341 spi=0 cs=10 dc=14 rst=15 rotation=90` |
| Two runs, 541 frames each (`PREVIEW=100`) | both captures (4,182 trace lines, taken with `--no-addresses`) read without editing |
| `wasmicon trace diff` against the host trace, `--ignore "startup: " "frame " "done: " "panel: on"` | **match: 4,144 lines** for each run (checked here); 38 lines ignored in each file |
| The 541 `write-rect` CRC-32s | the same, line by line, in both host traces and both captures (checked here) |
| `usage:` of the host run | `max_call_depth 29, operand_stack_slots 178`, as without the display (host only; the firmware does not print it) |
| Panel time per frame (the module's own averages over each 35 frames) | 0.487 s: 0.375 s converting in the guest, 0.112 s in `write-rect` and `present` |
| Demo frame time | 0.99 s without the panel, 1.42 s with it |

The guest's conversion loop is 64,000 table lookups: 4.9 ms on the host and 0.375 s on the board, about
5.9 us per pixel. Reading four pixels at a time saved 3.7%. The 0.112 s of `write-rect` and `present`
sends 128,000 bytes at the backend's 16 MHz SPI clock, whose floor is 64 ms.

This is the first timing of the `ili9341` backend; §27 did not time the demo.

### What this measurement does not say

- The picture on the panel was reported, not seen here. The traces show what the guest sent, not what
  the panel showed
- One board, rotation 90, one SPI clock (16 MHz); the Pico 2 W and the ESP32-P4 did not run the module
- The conversion cost is DOOM's loop in the interpreter. It says nothing about a frame that is already
  RGB565, nor about how the time would split if the backend took indexed pixels (docs/TODO.md §6-9)

## 35. Asset reads straight into PSRAM, A/B with DOOM, as reported by the DOOM port (2026-10-29)

**The timings were not measured in this repository.** The DOOM port ran the A/B of docs/TODO.md §5-10
and reported it from its own clone (logs in that clone, `logs/2026-10-29-esp32s3-psram-read-ab/`:
`A/`, `B/` and `startup/`). The read counts, the start-up times and the trace comparisons below were
checked here on those logs, with the `wasmicon` CLI built from `ea1ba94` and the host trace of
`logs/2026-10-27-esp32s3-psram/`.

Setup as reported: the board of §30 to §34 (MAC `28:84:85:a4:24:9c`), firmware `ports/esp32s3` from
`ea1ba94` flashed with `espflash flash --baud 921600 --after no-reset`, CLI from `69b53da`. The module
logs only (`PANEL=0 FRAMES=500 PREVIEW=100`, crc32 `7fdb30a6`), run once per firmware with
`deploy --monitor --idle 60`. A is `--features psram,read-stats` (every asset read through the 256-byte
window); B is `--features psram-direct-read,read-stats` (aligned reads straight into the destination).
`ea1ba94` predates the boot line naming the path, so neither capture has it.

| Item | A (window) | B (direct) |
|---|---|---|
| `wasmicon: asset reads ...` after the run | `direct=0 window=9015 bytes=6125358 us=990703` | `direct=9006 window=9 bytes=6125358 us=883863` |
| `startup:` | 21,950,095 us | 21,846,181 us (-103.9 ms, -0.47%) |
| 541 frames | 378.474 s | 378.472 s; every 35-frame average within 15 us of A |
| `trace diff` against the host, `--ignore "startup: " "frame " "done: "` | match: 1,970 lines (34 ignored per file) | the same |

The 9,015 reads are 8,196 of the body check at the WAD's first `open` (4,196,020 B in 512-byte chunks)
and 819 of the guest. In B the guest's buffers were all word-aligned: the 9 reads left on the window are
the 9 whose offset or length is not, which the module counts itself.

The port split the 104 ms with timestamped captures of A, B and the plain `psram` firmware (60 s each):

| Part | A -> B |
|---|---|
| The body check at the first `open` (its chunk is on the stack, in SRAM) | 1.634 -> 1.591 s (-43 ms) |
| The guest's 795 reads during start-up (these land in PSRAM) | -61 ms |
| The guest's 24 reads during the demo | -2.5 ms over 378 s |

Also reported:

- The body check spends at most 0.99 s reading flash (A's `us` covers the check and the guest's reads
  together), so 0.64 s or more of its 1.63 s is not the read. The bitwise `crc32_update` is the likely
  rest; not measured on its own
- The `>` line of the first `blob.open` arrives after the 1.6 s silence, and its `<` within 6 ms: the
  check runs before the call line is written
- Back on the plain `psram` firmware of `ea1ba94`: `startup:` 21,968,941 us, 29 us from `6a54de7`. A,
  with `read-stats`, started 19 ms faster than plain; the reason is not known

### What this measurement does not say

- One board, one run per firmware. A difference of 19 ms appeared between A and plain, which share the
  read path, so differences of that size are within what this setup cannot explain
- The direct path stored the guest's 1,929,338 B into PSRAM (6,125,358 B less the 4,196,020 B of the
  check) with no wrong byte the trace could see (each read's data is traced as a CRC-32), but nothing
  else was using PSRAM during the reads, as in §33
- The CRC split of the body check is inferred from the totals, not timed

## 36. DOOM start-up with the table-driven CRC and SRAM-only direct reads, as reported by the DOOM port (2026-10-29)

**The timings were not measured in this repository.** The DOOM port re-ran the module of §35 on the plain
`psram` firmware of `652bd6b` (table-driven `crc32_update`; direct reads only into internal SRAM;
docs/TODO.md §5-10) and reported it from its own clone (logs in that clone,
`logs/2026-10-29-esp32s3-psram-read-ab/plain-652bd6b/`). The identity line, the `startup:` line and the
trace comparison were checked here on those logs, with the `wasmicon` CLI built from `652bd6b` and the host
trace of `logs/2026-10-27-esp32s3-psram/`.

The board of §30 to §35 (MAC `28:84:85:a4:24:9c`), the same module (crc32 `7fdb30a6`). The capture was
taken by hand, not with `deploy` (see below); its timestamps count from the start of the capture, which
does not change the differences.

| Item | `ea1ba94` (plain `psram`, §35) | `652bd6b` |
|---|---|---|
| `startup:` | 21,968,941 us | **20,922,964 us (-1,046 ms, -4.8%)** |
| Silence before the first `blob.open` (the WAD body check, 4,196,020 B) | 1.655 s | **0.826 s (-0.829 s)** |
| The 795 guest reads before `startup:` (into PSRAM, still through the window) | 19.502 s | 19.285 s (-0.217 s) |
| The slot check before the module starts (414,951 B) | 0.317 s | 0.215 s |
| 541 demo frames | 378.472 s | 378.452 s |
| `trace diff` against the host, `--ignore "startup: " "frame " "done: "` | 1,970 lines | **match: 1,970 lines** (checked here; 34 ignored per file) |

0.829 s + 0.217 s equals the change of `startup:`. Of the body check's 0.83 s, at most 43 ms is the
direct read into SRAM (§35); the rest is the CRC. The guest's reads did not change path, so the port puts
their 0.217 s on the CRC-32 of the data each `<` trace line carries.

### The stuck boot reproduced

The run above came after a stretch in which the board would not boot after flashing, the symptom of
docs/TODO.md §1.3 that §32 could not reproduce. From the port's diagnostic logs (`diag/` and
`failed-1810/` next to the capture; times UTC), all through the CH343 with the CP2102N still on UART0:

| When | What | Result |
|---|---|---|
| 10-28 18:10, 10-29 03:40 | `espflash flash --after no-reset` of `652bd6b` | flashed (`Staying in bootloader`); captures that then issued a reset got 0 bytes in 20 to 30 s |
| 10-29 03:44 | the same with `ea1ba94` | flashed; 0 bytes in 30 s after a reset |
| 03:46 | `espflash` hard reset, then watchdog reset, each followed by listening | 0 bytes in 6 s and in 10 s |
| 03:46:57 | `espflash board-info` | connected at once; the CP2102N's port received SLIP `SYNC` replies in the stub's form, so the chip had stayed in the flasher stub since 03:44 through both resets |
| 03:54 | `espflash board-info` through the CP2102N | `Failed to connect` |
| 03:59, 04:07 | `espflash flash` through the CH343 (default, then `--before no-reset`) | `Failed to connect` |
| 04:09 to 04:13 | a retry loop waiting for the board to be replugged with `BOOT` held | connected once that was done (04:13:40), flashed. The 38 failed tries only show that the app could not be put into the bootloader through DTR / RTS |
| 04:13, 04:14 | port open, no reset issued, `RST` by hand | twice `rst:0x1 (POWERON),boot:0x0 (DOWNLOAD(USB/UART0))` |
| 04:16 | port open with DTR and RTS asserted, no pulse, `RST` by hand | `boot:0x8`, the run of the table |

`boot:0x0` after a power-on reset means GPIO0 was low when `EN` rose.

The port answered the follow-up questions from the same day's logs:

- Line states set by the host: the captures at 03:40 and 03:44 opened the CH343 (the driver asserts
  DTR and RTS), released both, then asserted RTS for 100 ms. The `RST` presses at 04:13 and 04:14 had
  both released; the one at 04:16 had both asserted. Read back with `TIOCMGET` on both ports
  (`diag/lines-readback.log`), every state was as set, so the difference lies past the host side
- The CP2102N stayed plugged in throughout. Its port was open only for the port's own listeners and
  one failed `board-info`; nobody had it open when the board first stopped
- During the two resets at 03:46 the CP2102N's port received 1,464 bytes, all `SYNC` replies of the
  stub at the moment espflash connected, and nothing after the resets. No ROM banner reached the TX
  line, so the chip was not reset

On the usual two-transistor auto-reset circuit, both lines released pull neither `EN` nor GPIO0, and
both asserted the same; `EN` goes low only with RTS asserted and DTR released, GPIO0 only with DTR
asserted and RTS released. So GPIO0 low with both released means either the CH343's DTR output stays
asserted whatever the host sets, or something else pulls the GPIO0 node low. A stuck DTR explains all
of it: no reset from the host (an `EN` pulse needs DTR released), download mode with both released,
a normal boot with both asserted, and download mode at power-on. It does not say why the same board
booted normally through the CH343 on 2026-10-28 (§32). One check tells the two apart: `RST` with DTR
released and RTS asserted keeps `EN` low on a working circuit, while a stuck DTR lets the board boot
(`boot:0x8`).

### What this measurement does not say

- One run of the new firmware; the split of the 1.046 s is the port's, from timestamps, not timed in
  the firmware
- The slot-check and per-read figures come from the timestamped capture only
- The stuck boot's cause is still open. The host's line states are known; the pins of the CH343 and
  the GPIO0 node were not measured

## 37. The `esp32p4-psram` firmware on the M5Stack Tab5 (2026-10-29)

The Tab5 of §28 (MAC `30:ed:a0:e2:9d:0a`, ESP32-P4 v1.0, 32 MB PSRAM). Firmware `7bc4ca0`, built with
`--features psram` (docs/TODO.md §1.3.2 item (7)), flashed with `espflash flash` through the Tab5's USB-C;
each app written with `wasmicon deploy --board esp32p4-psram --no-run` through the same port and started
by a power cycle with the button. UART0 captured with a CP2102N on M5-Bus pins 1 / 14 at 115200 and
compared with `wasmicon trace diff` against `wasmicon run --trace` of the same `.wasm` on the host.

The identity line:
`wasmicon id esp32p4-psram fw=0.1.0 git=7bc4ca0 ... pages=240 ... slot=v1/1048576 roles=v2/4096 assets=v1/14675968`
(the 1 MiB app slot and the assets slot from `0x201000` to the end of the 16 MB flash).

| App | What it does | Result |
|---|---|---|
| A throwaway guest (410 B, written in WAT, not kept in the repository) | `memory.grow` from 1 to 240 pages (15 MiB); reads every 64th byte of the new pages and the last word, expecting zero; writes a word every 256 bytes from page 1 to the end and reads all of them back | `grow ok`, `zero ok`, `rw ok 240 pages`; **match: 6 lines** |
| `display-demo-rs` (3,496 B), `@display=tab5` | the demo of §29 on the panel, whose frame buffer now sits in PSRAM right after the 16 MiB arena | `display tab5 up, d-phy ldo dref=14 mul=3`; **match: 4,494 lines** with the host mock at 720x1280; the owner saw the bars in order |

- Both boots went through the watchdog reset of the second-stage bootloader on the first power-on run
  (docs/TODO.md §1.3.2), then booted the firmware; nothing new.
- Repeated with `cd7f68a` (the review fixes: the profile name on the first line, `Psram` forgotten
  instead of dropped, `crate::PROFILE` in `board.rs`): the first line reads `wasmicon esp32p4-psram`,
  `display-demo-rs` matches the host mock over 4,494 lines, and the owner saw the bars in order. That
  capture also held noise and the tail of an earlier run; the comparison starts at this boot's first line.
- Not measured: how long the guest's passes over PSRAM took, the time to zero pages in PSRAM, and PSRAM
  speed against L2MEM. No asset was read (the assets slot was empty under the new layout), so the
  `read_flash` gate into PSRAM did not run.

## 38. `touch-demo-rs` through the `tab5` touch backend on the M5Stack Tab5 (2026-11-01)

Question: does the `tab5` touch backend (docs/device-layer.md §11.4) report the GT911's points to a
guest, and does the board's trace replay on the host (docs/device-layer.md §11.5)?

The Tab5 of §28 (MAC `30:ed:a0:e2:9d:0a`, ILI9881C panel). Firmware `ports/esp32p4 --features psram`,
`trace=on`, flashed with `espflash flash --after no-reset` through the Tab5's USB-C;
`apps/touch-demo-rs` (1,918 B, crc32 `a327fe30`) written with
`wasmicon deploy --board esp32p4-psram --no-run`, config slot version 3 with `@display=tab5` and
`@touch=tab5`. Started by power cycles; UART0 captured with the CP2102N on the M5-Bus at 115200.

| Run | Firmware | Result |
|---|---|---|
| 1 | `4dc9997`, no INT pulse | boot `roles none display=tab5 touch=tab5`, `gt911 at 0x14`; every one of 5,763 reads empty while the owner touched the panel |
| 2 | `4dc9997` plus a throwaway register dump | before any pulse: product ID `911`, firmware `0x1060`, and the configuration (0x8047...) and resolution all zero; the status byte never set |
| 3 | the dump plus M5GFX's INT pulse at `open` | configuration version `0x50`, resolution 720 x 1280, five points; status bytes `0x80`...`0x85` while touched |
| 4 | the pulse, built from the uncommitted tree on `4dc9997` (its sources are the commit that adds this section), no dump | three boots; the last one ran to `touch-demo done` (the owner tapped DONE): 1,004 reads, 927 empty, 22 with one point, 55 with two; x 25...692, y 26...1251 |

The owner, on run 4: the dots appeared under the finger; with two or more fingers each point had its
own color; touching the gray rectangle (CLEAR) cleared the dots.

Run 4's last boot against the host: `wasmicon trace replay --touch` wrote the 1,004 reads,
`wasmicon run --trace --display-size 720x1280 --touch-script` replayed them, and `wasmicon trace diff`
reported **match: 2,446 lines**.

### What this measurement does not say

- How often the GT911 reports (its refresh rate), and the latency from touch to dot
- A failed read (`io`) did not occur, so the behaviour on a GT911 that stops answering was not seen

## 39. `touch-demo-rs` through the `xpt2046` touch backend on the ESP32-S3 (2026-11-01)

Question: does the `xpt2046` backend (docs/device-layer.md §11.4) read the XPT2046 of the ILI9341
module over the panel's own SPI bus, with the bus clock switched per read, and does the board's trace
replay on the host?

Freenove ESP32-S3-WROOM; the ILI9341 module of §29's wiring on SPI2 (SCK 12, MOSI 11, MISO 13, CS 10,
DC 14, RST 15, rotation 90). The XPT2046: T_CLK / T_DIN / T_DO on 12 / 11 / 13, T_CS 16, T_IRQ 17.
Firmware `ports/esp32s3` with `trace=on`, built from the uncommitted tree on `c26d119` (its sources
are the commit that adds this section, except where a row says otherwise), flashed with
`espflash flash --after no-reset`; `apps/touch-demo-rs` written and captured with
`wasmicon deploy --board esp32s3 --monitor`.

| Step | Result |
|---|---|
| First firmware, PENIRQ only | every read empty while the owner touched: PENIRQ stayed high. A throwaway build that sampled every 25th read anyway saw the touches, and PENIRQ worked from then on: it needs one conversion with PD = 00 after power-on. `init` now sends one |
| Raw readings (throwaway log) | idle: Z1 about 0-5, Z2 about 4080; pressed: Z1 400-1200, Z2 2500-3850 |
| Calibration | the owner touched five crosses drawn at (30, 30), (290, 30), (290, 210), (30, 210), (160, 120) with an identity calibration; a linear fit gives `x-min = 220`, `x-max = 3830`, `y-min = 3900`, `y-max = 340`, within a few pixels at the centre cross. An earlier fit from corner taps assumed the taps closer to the edges than they were, and the owner saw the dots drift outwards away from the centre |
| Panel SDO on MISO | in one run after a power-on every conversion read 0, which the pressure formula of the time took for the hardest press: every touch landed in the bottom-right corner. In other runs touches went unseen for minutes; a run with logging after each sample did not show it. The owner then disconnected SDO; no failure since. `pressure` now treats `Z1 = 0` or `Z2 <= Z1` as no touch, and a read with PENIRQ high samples anyway every 16th time |
| Final run | the owner: the dots land under the finger, at the edges too, and CLEAR and DONE work; the picture survived every clock switch. 6,702 reads, 202 with a point. `trace replay --touch` then `run --trace --touch-script` on the host: **match: 14,236 lines** |

### What this measurement does not say

- Why touches went unseen while SDO was connected: SDO was disconnected before the cause was found
- Rotations other than 90; the Pico 2 W
- The time a read takes with the clock switch, and its effect on the frame rate of a drawing app

## 40. DOOM with `indexed8` and `scale` on the ESP32-S3 and the Tab5, as reported by the DOOM port (2026-11-03)

Question: do `indexed8` (docs/TODO.md §6-9) and the `scale` key (docs/TODO.md §6-10) trace on the
boards as on the host, and what do they cost per frame?

**The panels and the timings were not measured in this repository.** The DOOM port built the CLI, the
C bindings, `ports/esp32s3` and `ports/esp32p4` (`--features psram`, trace on; `--no-default-features
--features psram`, trace off) from `c2ca487` (PR #18) in its own clone; its record is "The scale key
on c2ca487 (2026-11-03)" in that clone's `docs/board-runs.md`. The modules are byte for byte those
built against `2877cca` (the bindings changed only in comments): `PANEL=2` (indexed8) 419,671 B,
crc32 `f5878e99`. The only change on the DOOM side is `scale = 2` in `[board.esp32p4.display]`; the
guest sees 360x640, finds no room for its own 2x and draws at 1x
(`panel: 360x640, frame at 20,220, indexed8`).

| Run | Result |
|---|---|
| Host, 320x240 | 2,141 trace calls as at `2877cca`; `trace diff` against that trace: match, 4,244 lines. The `--display-out` PNGs at 320x240 and 720x1280 are byte-identical to the `2877cca` ones and to the `rgb565` build's |
| Host, `--display-size 720x1280 --display-scale 2` | PNG byte-identical to the guest-doubled one (indexed8 and rgb565 builds); trace = the 320x240 module's with `< 360` / `< 640`. Panel 0.98 ms per frame against 4.27 with the guest doubling; demo frame 9.3 against 12.4 ms |
| ESP32-S3 (MAC `28:84:85:a4:24:9c`), `2877cca`, trace on | `trace diff` against the host: match, 4,244 lines; the 566 `write-rect` CRC-32s (492 view, 49 full frame, 25 status bar) and 14 `set-palette` equal |
| ESP32-S3, `2877cca`, trace off | 699 ms per demo frame against 941 with RGB565 |
| ESP32-S3, `c2ca487`, trace off | identity `... git=c2ca487 ... trace=off pages=112 ... roles=v4/4096 ...`. Demo frame 702 ms = DOOM 599 + panel 103 (49 guest, 54 `write-rect` + `present`); title 358 ms; start-up 9.01 s; 541 frames 302.0 s. Against `2877cca` the guest and DOOM times are equal and the write path is +2.5 ms a frame (52.6 against 50.0): the shared expander at scale 1 on the `ili9341` backend. Colours right |
| Tab5 (MAC `30:ed:a0:e2:9d:0a`), `scale = 2`, trace on | `deploy` printed `display: tab5 scale=2`; identity `... git=c2ca487 ... trace=on pages=240 ... roles=v4/4096 ...`, boot `wasmicon: roles none display=tab5 scale=2`. `trace diff` against the 2x host run: match, 4,244 lines (38 ignored per side); start-up 24.18 s, 541 frames 448.9 s |
| Tab5, `scale = 2`, trace off | demo frame 1,023 ms = DOOM 917 + panel 104 (74 guest, 29 `write-rect` + `present`); title 516 ms; start-up 13.68 s; 541 frames 436.7 s. Earlier Tab5 runs: 1,403 ms with the guest doubling (indexed8), 1,444 (RGB565), 1,000 unscaled at 1x. The picture is the 640x400 of the earlier runs, colours right (by eye) |

The Tab5 write path at scale 2 (the default `Board::display_write_expanded`, docs/TODO.md §6-10):
29.4 ms per frame over the run (28.7 over the demo windows), against 10.0 ms at 1x on the same
backend, 22.9 ms for the guest-doubled RGB565 copy and 37.8 ms for the guest-doubled indexed8 frame.
DOOM's frames are 492 views of 288x144, 49 full frames of 320x200 and 25 status bars of 320x32 (guest
pixels, one `write-rect` each), so the default path hands about 288 to 400 pieces a frame to the
backend. Trace on costs 23 ms a frame at scale 2 (19 of it on the write path) and 10.5 s of start-up.

Every power-up of the Tab5 printed `POWERON`, then `HP_SYS_HP_WDT_RESET` before the second-stage
bootloader (6 of 6 captures): the known first-boot fault of docs/TODO.md §1.3.2. On the ESP32-S3 the
reset lines misbehaved again (docs/TODO.md §1.3).

### What this measurement does not say

- The pictures were reported, not seen here; the traces show what the guest sent
- Touch at scale 2 on a board: the module imports no touch interface
- Scale 4, scale on the ILI9341, and rotations other than the defaults
- A full-screen `write-rect` at 2x on the Tab5 (3,840 pieces for 360x640): DOOM never sends one

## 41. DOOM on the Waveshare ESP32-S3-Touch-LCD-2, as reported by the DOOM port (2026-11-16)

Question: does the `esp32s3-lcd2` firmware (docs/TODO.md §1.3.3) boot, show the right picture and
trace as on the host, and what does the `st7789` path cost against the Freenove board's `ili9341`?

**The panel and the timings were not measured in this repository.** The DOOM port built the CLI and
`ports/esp32s3` (`--features lcd2`, trace on; `--no-default-features --features lcd2`, trace off) from
a copy of the uncommitted lcd2 work on `5d46363` (identity `git=5d46363-dirty`); the code is that of
the commit that adds `lcd2`. The module is unchanged: `PANEL=2` (indexed8), crc32 `f5878e99`
(`FRAMES=500 PREVIEW=100`). Manifest: `st7789`, `cs` 45, `dc` 42, `bl` 1, no `rst`, rotation 90. Board:
MAC `80:b5:4e:d9:31:c8`, ESP32-S3 rev v0.2, flash 16 MB (`espflash board-info`). Flashing, `assets
write` (49.9 s for the WAD) and `deploy --no-run` went through the native USB; the trace came from
UART0 on the header (GPIO43/44) through a CP2102N.

| Run | Result |
|---|---|
| Host, `check --board esp32s3-lcd2` | passes: display `st7789 spi=0 cs=45 dc=42 bl=1 rotation=90`, 10 of 112 pages, assets 4,202,496 B fit 6,287,360 B. `esp32s3-psram` and `esp32p4-psram` still pass with the same CLI |
| Host, `run --trace` | matches the indexed8 host trace of §40: 4,244 lines |
| Boot | `rst:0x1 (POWERON),boot:0xc`; identity `esp32s3-lcd2 ... trace=on pages=112 ... roles=v5/4096 assets=v1/6287360`; `display=st7789 spi=0 cs=45 dc=42 bl=1 rotation=90`; slot 419,671 B crc32=`f5878e99` |
| Trace on | `trace diff` against the host trace (ignoring `startup: `, `frame `, `done: `, `panel: on`): match, 4,244 lines, `write-rect` CRCs included. Start-up 19.35 s, 541 frames in 313.47 s |
| Panel | colours and orientation right (by eye), so INVON and MADCTL 0x60 for rotation 90 hold. The backlight came on |

Trace off, against the Freenove board on `c2ca487` (§40):

| 541 frames, indexed8, trace off | Freenove ILI9341, `c2ca487` | Touch-LCD-2 ST7789 |
|---|---|---|
| Start-up | 9.01 s | 8.88 s |
| Title, frames 36-140 | 358.2 ms/frame | 358.2 ms |
| Demo, frames 211-525 | 701.8 ms (561-779) | 701.8 ms (561-779) |
| 541 frames | 301.99 s | 301.97 s |
| Panel per frame (guest + write) | 102.6 (48.8 + 53.8) ms | 102.6 (48.7 + 53.9) ms |

Every 35-frame window is within 0.05 ms of the Freenove board. The 130 ms shorter start-up is the
ILI9341's reset pulse (10 ms low, 120 ms wait), which the `st7789` path without `rst` skips. About
1.4 fps in the demo, 2.8 fps on the title.

`espflash reset` over the native USB (USB-Serial-JTAG) left the chip in download mode twice
(`rst:0x15 (USB_UART_CHIP_RESET),boot:0x0 (DOWNLOAD(USB/UART0))`, `waiting for download`); the RST
button then booted it normally both times. Flashing over the native USB needed no buttons. So a run
needs one RST press after `deploy --no-run`, and `deploy --monitor` does not apply: the trace is on
UART0, not on the USB port.

### What this measurement does not say

- The picture was reported, not seen here; the trace shows what the guest sent
- The board revision (V1 or V2) and whether R16 is fitted
- Touch (CST816D), the panel at 40 MHz, the trace over USB-Serial-JTAG
- Why `espflash reset` lands in download mode over USB-Serial-JTAG

## 42. The USB console on the Pico 2 W (2026-11-12)

Question: with the composite USB device of docs/decisions.md A-11 and A-12, does the board's own USB
cable carry the guest `log` and a trap reason, without the firmware ever waiting for a host, and does
UART0 stay as it was?

Firmware: `ports/rp2350` at the commit that adds `src/usb.rs`, trace on. Host: macOS, picotool
2.3.1, a CP2102N on UART0 for the comparison. The test guest logs `usb console test line` 400 times
(`log` level info) and then executes `unreachable` (verify/usb-console/flood.wat; written for this
run and added to the repository afterwards).

| Check | Result |
|---|---|
| Enumeration | `wasmicon rp2350`, 0x2E8A:0x0009, serial number `85BBCDCC10DAD009`, the same as the board in BOOTSEL. macOS made `cu.usbmodem11401` (console) and `cu.usbmodem11403` (control). With the default 128-byte control buffer of `usb-device` the device enumerated but macOS made no interfaces; `control-buffer-256` fixed it |
| Console opened after the run | The boot lines in full (banner, identity, roles, assets, slot), 253 test lines, `wasmicon: usb console dropped 147 lines`, `wasmicon: unreachable [trap]`. 253 + 147 = 400 |
| Console open during the run (reset by `picotool reboot -f`) | All 400 test lines, no drop, then the trap reason |
| Before the DTR gate | The banner and the first 128 bytes of the identity line were lost: the console took them before the host opened the port. The queue is now sent only while DTR is up |
| No host reading | UART0 shows the whole run: 800 trace lines and the trap reason |
| picotool | `load -f` (flash a running firmware and reboot it), `reboot -f -u` (`picotool info` then sees BOOTSEL) and `reboot -f` all work without the button |
| UART0 against the capture before the change (blink-rs) | Byte-identical apart from `git=`, CR LF included; `trace diff` against the host run: match, 20 lines |


Repeated on 2026-11-23 after the rebase onto the `esp32s3-lcd2` work, with the rp2350 firmware of `20a81c9`
(the banner shows the later commit that adds the test guest; no firmware code changed) and the guest built from `verify/usb-console/flood.wat` (macOS named the ports `cu.usbmodem1101` and
`cu.usbmodem1103` on another USB port). Console opened after the run: the boot lines in full, 254
test lines, `wasmicon: usb console dropped 146 lines`, the trap reason (254 + 146 = 400; the
identity line is a different length from the first run). Console open across `picotool reboot -f`:
all 400 lines and the trap reason, no drop. UART0: 800 trace lines and the trap reason. blink-rs:
`trace diff` against the host run matches 20 lines, CR LF line ends. `picotool reboot -f -u` and
`load -f -x` worked without the button. The UART0 capture was not compared byte for byte this time:
the capture before the change was not kept.

Repeated again on 2026-11-23 after the review fixes: the queue became the only send buffer (each
line carries a 2-byte length, so fewer lines fit), and the picotool replies no longer wait in the
firmware. Console opened after the run: the boot lines, 237 test lines, `wasmicon: usb console
dropped 163 lines`, the trap reason (237 + 163 = 400). Console open across `picotool reboot -f`:
all 400 lines and the trap reason. A port closed mid-run and opened 0.5 s later, six times with the
first session 0.25 to 0.75 s long: each session held whole lines only, the second began with a
whole `[wasm]` line, and the two added up to 400 with nothing dropped. `picotool load -f -x`,
`reboot -f -u` and `reboot -f` work. blink-rs: UART0 byte-identical apart from `git=` to the capture
taken the same day before the fixes, and `trace diff` against the host matches 20 lines. A bus
reset in the middle of a line was not produced on hardware; a host-side simulation of the queue
(not in the repository then; since 2026-12-01 `ports/common/tests/line_queue.rs`) with random packet completions, bus resets and closes between packets
gave every line once, whole, or counted as dropped.

### What this measurement does not say

- The host asleep, and the board running from VSYS with the USB cable pulled, were not tried
- Only macOS was the host; Linux and Windows were not tried
- `ports/rp2040` has no USB console yet

## 43. Port selection and `picotool load -f` in the CLI (2026-11-23)

Question: with the Pico 2 W's own USB ports and the CP2102N plugged in together, does `deploy
--monitor` pick the adapter without `--port`, and does `deploy` flash a running firmware without
the button while starting the app only once?

CLI: `tools/wasmicon-cli` at the commit that adds the `serialport` listing. Firmware: `ports/rp2350`
of docs/verification-report.md §42 (review fixes). Host: macOS, picotool 2.3.1. Guest:
verify/usb-console/flood.wat (800 trace lines, then a trap).

| Check | Result |
|---|---|
| The port list on macOS | `cu.usbmodem1101` = `wasmicon rp2350` interface 1, `cu.usbmodem1103` = interface 3, `cu.usbserial-1140` = CP2102N (10c4:ea60). The ttys hang off the CDC data interfaces |
| `deploy --monitor`, no `--port`, board running the firmware | Opened `cu.usbserial-1140` before flashing; `picotool load -f -x` flashed and started the app; one banner, 800 trace lines, the trap reason |
| The same, board in BOOTSEL | The same result: `-f -x` also starts a board that was in BOOTSEL already, once |
| `deploy --no-run` | `picotool load -F`; `picotool info` then saw the board in BOOTSEL, so the app did not run |
| `monitor`, no `--port` | Opened `cu.usbserial-1140` |
| Board running PicoRuby (no reset interface) | Without `--port`: refused, listing the board's three `R2P2` ports (16c0:400f) and the CP2102N with their names. With `--port`: picotool found no device and the hint says to hold BOOTSEL for other firmware |
| CP2102N unplugged, board running the firmware | Refused before flashing: only the board's console and control ports, and the trace is on UART0 only |

### What this measurement does not say

- Linux: the rule that the tty hangs off the communication interface there (0 and 2) is from the
  `serialport` source and a unit test, not a run
- `assets write` through `picotool load -f -x` was not run on the board; it shares the call with
  `deploy`
- picotool versions other than 2.3.1; `-F` and `-f` are in its `load` help

## 44. `monitor --console` on the Pico 2 W (2026-11-23)

Question: does `wasmicon monitor --console` read the board's USB console in full, without an
adapter's help, and follow the board across a reset?

CLI: `tools/wasmicon-cli` at the commit that adds `src/console.rs`. Firmware and guest as in §43.
Host: macOS. The CP2102N stayed plugged in; `--console` never looks at it.

| Check | Result |
|---|---|
| Console opened after the run, three times | Each: the banner, 237 test lines, `wasmicon: usb console dropped 163 lines`, the trap reason (237 + 163 = 400), as a direct read of the port gives (§42) |
| The first try, opening through `serialport`'s own open | 214 test lines and no boot lines: the open raises DTR, and on macOS it then flushes, so what the firmware sent in between was lost on the host. Opening as `monitor` does and handing the descriptor to `serialport` fixed it |
| Started first, then `picotool reboot -f`, three times | `console gone ... waiting`, then the same console reopened; the banner, all 400 test lines and the trap reason, no drop |
| Started while the board was in BOOTSEL, then `deploy` | `waiting for the board's USB console`, then opened once the app started; the banner, 400 lines, the trap reason |

### What this measurement does not say

- The DTR kick (drop and raise while nothing has arrived) never fired in these runs; the 300 ms
  settle was enough each time
- Linux; two boards at once (the choice by serial number is a unit test)
- A board that prints nothing: the capture ends on silence with "no line at all"

## 45. UART0 at 921600 baud on the Pico 2 W, the ESP32-S3, the ESP32-C5 and the Tab5 (2026-11-23)

Question: does the trace stay the same at 921600 baud, and how much shorter does a `trace` build
run?

Firmware: `ports/rp2350` with `serial::UART_BAUD` = 921600, trace on. Host: macOS, the CP2102N on
UART0, read by `wasmicon deploy --monitor` (which now reads at 921600 by default). For the timing,
a perl reader timed the first and the last byte while `picotool reboot -f` restarted the app; the
115200 figure is from a build of the same tree with the constant set back to 115200.

| Check | Result |
|---|---|
| blink-rs | The capture is byte-identical to the 115200 one of §42 apart from `git=` and a NUL at the reset (115200 captures had it too); `trace diff` against the host run matches 20 lines |
| verify/usb-console/flood.wat, 36,750 B | First to last byte: 0.51 s at 921600, 3.30 s at 115200 |
| ESP32-S3 (Freenove, CH343), blink-rs through `deploy --monitor` | `espflash monitor --monitor-baud 921600`: `trace diff` against the host matches 20 lines; identity, roles and slot lines read. The boot ROM's 115200 output turns to noise with no line end in it, so the banner `wasmicon esp32s3` ends that noise line instead of starting its own; the identity line after it is whole |
| ESP32-C5 (WIFI6-KIT, CH343), blink-rs | `espflash monitor` at either speed read 0 bytes: the board stays in download mode after espflash's reset, as docs/TODO.md §1.3.1 already records. With `wasmicon monitor` at 921600 and the RESET button: `trace diff` matches 20 lines; banner, identity, roles, slot and log lines read |
| Tab5, `apps/display-demo-rs` (3496 B, crc32 `4b1fdcec`, as in §29) | Firmware flashed with `espflash flash --after no-reset`, the app with `deploy --board esp32p4 --no-run`, then the owner power-cycled the board; the CP2102N on M5-Bus pin 14 read at 921600. Two boots were captured; each matches the host mock at 720x1280 over 4,494 lines, the count of §29. The picture appeared (the owner) |
| Tab5, time to the first picture | First byte to the first `present` line: **4.42 s**, with 214,386 B of output before it. §29 put the same output at about 18 s at 115200 (an estimate from its size, not timed) |

### What this measurement does not say

- The RP2040 at 921600: not run; its firmware is built and clippy-clean only
- The Tab5 time counts from the first byte on UART0, so it leaves out the boot before it, and §29
  has no timed figure to set against it
- Any speed above 921600

## 46. What the USB console costs the RP2350 firmware in flash and RAM (2026-11-24)

Question: how much flash and static RAM does the USB console with the picotool reset interface
(docs/decisions.md A-11, A-12) add to `ports/rp2350`?

Build only, no board. `ports/rp2350`, `cargo build --release` with the default features (`trace`),
the toolchain of `ports/rp2350/rust-toolchain.toml`, at three commits: `a93cce0^` (before the
console), `a93cce0` (the commit that adds it) and `b44af6d` (main on 2026-11-24, after the review
fixes of the console and the UART0 speed change). The sums follow the rules of the wasmicon-bench
`wasmicon-size` experiment (its `tools/wb.py`, `size_rows`), so the rows compare with that table:
flash is every allocated section that is not NOBITS, RAM every allocated section whose address is in
`0x2000_0000..0x2008_2000`, and the guest area is the `ARENA` symbol. Bytes. The same sums over
the bench's own `39cd421` build give its table's 113,648 B of flash and 335,876 B of RAM.

| Commit | Flash | text | rodata | data (in flash and RAM) | RAM (static) | of it the arena | RAM without the arena |
|---|---:|---:|---:|---:|---:|---:|---:|
| `a93cce0^` | 149,004 | 132,692 | 16,312 | 0 | 335,876 | 327,680 | 8,196 |
| `a93cce0` | 174,992 | 147,068 | 18,204 | 9,720 | 345,820 | 327,680 | 18,140 |
| `b44af6d` | 165,708 | 147,012 | 17,440 | 1,256 | 345,568 | 327,680 | 17,888 |

- The console added 25,988 B of flash and 9,944 B of static RAM at `a93cce0`. Most of the RAM is the
  8 KiB line queue (docs/TODO.md §5, the USB CDC item)
- At `b44af6d` the flash is 9,284 B smaller than at `a93cce0`: initialized data fell by 8,464 B and
  `.bss` grew by 8,212 B, so about 8 KiB that had initial values in flash now start zeroed. The RAM
  is about the same
- The arena is unchanged, so `wasmicon check` estimates the same headroom

### What this measurement does not say

- `b44af6d` also holds changes that are not the console (the UART0 speed and the CLI work of §43 to
  §45), so its row is not the console alone; the console alone is the first two rows
- The RP2040 has no console yet (docs/TODO.md §5)
- Stack use at run time, which the sums do not include

## 47. `deploy` writing only the sectors it needs, on the Pico 2 W (2026-11-24)

Question: does `deploy` still run the new app when it writes only the sectors of the app and the
config slot, also over a longer app, and how much faster is the write? Does it run five times in a
row without the button?

CLI: `tools/wasmicon-cli` at `27be79a` ("after"), against a build of `b44af6d` ("before", which wrote
the whole 64 KiB slot plus the config slot as one 65,583 B `.bin` with `picotool load -f -x`).
Firmware: `ports/rp2350` from the same tree, trace on, with the USB console. Host: macOS, picotool
2.3.1, the CP2102N on UART0. Apps: `apps/lcd-demo-rs` (4,088 B wasm, crc32 `6d1ca055`) and
`apps/blink-rs` (759 B, crc32 `e32c3c5c`), deployed from `apps/lcd-demo-rs` (its `wasmicon.toml`
gives the wiring). No display was attached.

| Check | Result |
|---|---|
| lcd-demo-rs, then blink-rs, then `picotool save -r 0x10100000 0x10111000` | The slot header says 759 B, crc32 `e32c3c5c`, and the bytes are blink-rs. Bytes 4,096 to 4,104 still hold the end of lcd-demo-rs's image (its second sector was not rewritten), the rest of blink-rs's sector is `0xff`, and the config slot holds `lcd-cs=17 lcd-dc=20 lcd-rst=21`. blink-rs ran (`wasmicon: slot 759 B crc32=e32c3c5c`, then its trace) |
| Five `deploy --monitor` in a row, blink-rs and lcd-demo-rs in turn, no button | Each capture: one identity line, one slot line whose CRC is the one `deploy` printed, then the app's trace. The lcd-demo-rs capture matches the host run over 14,352 lines (`trace diff`) |
| `deploy --no-run` | `picotool load -F` only; `picotool info` then found the board in BOOTSEL |
| Bytes written, lcd-demo-rs | 65,583 B before; 12,288 B after (app 8,192 B with 4,104 B used, config 4,096 B), in a 24,576 B UF2 file |

Time of `wasmicon deploy` (check, image and flasher, from the command's start to its exit), lcd-demo-rs,
five runs each, median (min to max). "From BOOTSEL": `picotool reboot -f -u` first and `picotool
info` confirming BOOTSEL, not timed. "From the running app": the board running the previous deploy.

| Start | Before | After |
|---|---:|---:|
| From BOOTSEL | 0.452 s (0.434 to 0.462) | 0.263 s (0.227 to 0.294) |
| From the running app (no button) | 1.629 s (1.612 to 1.642) | 1.472 s (1.461 to 1.485) |

- `check` and the image take 0.02 s of these; the rest is picotool
- From BOOTSEL, `picotool load` of the UF2 took 0.21 to 0.24 s and `picotool reboot` 0.05 s
- From the running app, about 1.2 s is picotool's own wait after it reboots a board into BOOTSEL
  (`sleep_ms(1200)` in picotool 2.3.1). It is close to the floor on this host: after `picotool
  reboot -f -u` (0.04 s), the board took 1.0 to 1.1 s to answer `picotool info` again, and the whole
  sequence with polling came to 1.30 to 1.37 s against 1.47 s. `load -f` alone (picotool reboots the
  board back itself) took 1.44 s, the same as `load -F` + `reboot`. Neither is worth the extra calls
- So the button costs a person a replug but saves no time: the button-less path is about 1.2 s
  slower than flashing a board already in BOOTSEL

A first timing script left too little time between runs: `picotool reboot -f -u` came before the
board's USB was back, failed silently, and its "from BOOTSEL" rows were runs from the running app.
The rows above were taken with BOOTSEL confirmed before each run.

### What this measurement does not say

- The ESP32 boards: §48 has the ESP32-S3
- Copying the UF2 to the BOOTSEL drive instead of picotool
- The lcd-demo-rs picture: no display was attached, so only the trace was compared
- wasmicon-bench's `update-cost` was not rerun; its `tools/update.py` reads the old first line of
  `deploy`

## 48. `deploy` writing only the sectors it needs, on the ESP32-S3 (2026-11-24)

Question: on the ESP32-S3, whose app slot is 1 MiB, do the two `espflash write-bin` calls of
`deploy` work (the second connecting with `--before no-reset`), does a short app over a longer one
run, and how much faster is a deploy?

Board: the Freenove ESP32-S3 (CH343, `cu.usbmodem5C630010671`), firmware `ports/esp32s3` plain
build from `72f6a71` (`espflash flash --after no-reset`). CLI: `72f6a71` ("after") against the
`b44af6d` build of §47 ("before": one `write-bin` of 1 MiB + 4 KiB). Host: macOS, espflash 4.5.0,
its default 115200 baud (no `--flash-baud`), `--port` given (without it espflash asks which port
and fails with `not a terminal`, before and after the change). Deployed from `apps/lcd-demo-rs`.

| Check | Result |
|---|---|
| lcd-demo-rs, then blink-rs with `--monitor` | Both `write-bin` calls succeeded, the second with `--before no-reset`. blink-rs ran: `wasmicon: slot 759 B crc32=e32c3c5c`, its trace, after the roles and assets lines |
| `espflash read-flash` of `0x100000` (12 KiB) and `0x200000` (4 KiB) after it | Header 759 B, crc32 `e32c3c5c`, the bytes are blink-rs; bytes 4,096 to 4,104 still hold the end of lcd-demo-rs's image, the rest is `0xff`; the config slot holds `lcd-cs=10 lcd-dc=14 lcd-rst=15` |
| The assets slot | Untouched: the boot banner still lists `doom1.wad` |
| Bytes written, lcd-demo-rs | 1,052,672 B before; 12,288 B after (app 8,192 B, config 4,096 B) |

Time of `wasmicon deploy`, lcd-demo-rs. A real update changes the app, so each run alternated
between two builds whose `BAND` constant differs (0x001E and 0x001D, the change of the
wasmicon-bench `update-cost` experiment). Runs 1 to 5 after one warm-up run, median (min to max).

| Case | Before | After |
|---|---:|---:|
| The app changed since the last deploy | 7.636 s (7.607 to 8.079) | 2.654 s (2.623 to 2.663) |
| The same app again (first timing, not alternated) | 3.073 s (3.069 to 3.085) | 2.402 s (2.366 to 2.868) |
| The app changed, `ESPFLASH_SKIP_UPDATE_CHECK=true` | not run | 2.364 s (2.104 to 2.446) |

- The two calls alone, timed with `espflash write-bin -S` directly: the first 0.99 to 1.27 s, the
  second 1.02 to 1.11 s with `--before no-reset` against 1.18 to 1.19 s with the default reset
  (three runs each). Skipping the reset saves about 0.17 s; two calls cost about 1 s more than one,
  far less than the 1 MiB erase they avoid
- Writing the same 1 MiB again took 3.1 s instead of 7.6 s; espflash printed nothing different, so
  why is not known from this run. A benchmark that deploys the same image repeatedly would measure
  the faster case
- Each espflash call checks for a newer espflash over the network (`A new version of espflash is
  available`). Turning it off saved about 0.3 s over the two calls in this run; `deploy` does not
  pass `--skip-update-check` today

### What this measurement does not say

- The ESP32-C5: §49. The ESP32-P4: §50
- `--flash-baud` above 115200 with the new layout
- The psram and lcd2 firmware builds: same slot offsets as the plain build in their profiles, not
  flashed here
- The display: none attached

## 49. `deploy` on the ESP32-C5: two calls fail, one call is kept (2026-11-24)

Question: does `deploy` of §48 (two `espflash write-bin` calls) work on the ESP32-C5, whose app
slot is 64 KiB, and is it faster there?

Board: the Waveshare ESP32-C5-WIFI6-KIT (CH343 "UART" port, `cu.usbmodem5B901647841`), firmware
`ports/esp32c5` from `3f53c89` (`espflash flash --after no-reset`). CLI: `3f53c89` and the change
this section led to, against the `b44af6d` build of §47 (one `write-bin` of 68 KiB). Host: macOS,
espflash 4.5.0 at 115200 baud, `--port` given. Deployed from `apps/lcd-demo-rs`.

| Check | Result |
|---|---|
| `3f53c89`: lcd-demo-rs | The first call (app, `--after no-reset`) succeeded; the second (`--before no-reset`) failed with `Failed to connect to the device` after 1.3 s, and from then on every connection failed, with or without a reset, until the owner pressed RESET |
| Second call with espflash's default reset (three runs, by hand) | Succeeded each time: the first call 0.78 to 0.89 s, the second 0.88 to 0.93 s |
| Two calls with the default reset: lcd-demo-rs, then blink-rs, then `espflash read-flash` | Header 759 B, crc32 `e32c3c5c`, the bytes are blink-rs; bytes 4,096 to 4,104 still hold the end of lcd-demo-rs's image; the config slot holds `lcd-cs=10 lcd-dc=0 lcd-rst=1` |
| Time, changed app (`BAND` alternated as in §48), runs 1 to 5 | Before: 1.756 s (1.734 to 2.205). Two calls: 2.485 s (2.459 to 3.375). Slower: the second connection costs more than erasing the 52 KiB it avoids |
| One call over a gap of at most 64 KiB (`deploy::MERGE_GAP`): blink-rs | `writes 69632 B to flash in one espflash write-bin call`; read back, the slot holds blink-rs and `0xff` after it, the config slot follows |
| One call, time, runs 1 to 5 | 1.776 s (1.766 to 2.244), the same as before the change |
| The app runs | After the owner pressed RESET (the board stays in download mode after espflash's reset, docs/TODO.md §1.3.1), `wasmicon monitor` at 921600 read the identity line, `wasmicon: slot 759 B crc32=e32c3c5c`, and blink-rs's trace |

So `deploy` now connects every call with espflash's default reset (the ESP32-S3 loses the 0.17 s
of §48) and writes both regions in one call when the gap between them is at most 64 KiB. On the
ESP32-S3 and the ESP32-P4 the gap is 1 MiB, so they keep two calls.

Rerun on the ESP32-S3 of §48 (same board and firmware) with the CLI of `f790a4b`: lcd-demo-rs, then
blink-rs with `--monitor`, both through two calls with the default reset; blink-rs ran
(`wasmicon: slot 759 B crc32=e32c3c5c`, its trace), the assets slot still listed `doom1.wad`. A
changed lcd-demo-rs, runs 1 to 5: **2.813 s** (2.783 to 3.162), against 2.654 s with
`--before no-reset` (§48) and 7.636 s before the change.

### What this measurement does not say

- The assets slot after these runs: the banner said `assets magic mismatch`, as docs/TODO.md §1.3.1
  records for an empty slot; reading it back failed because espflash could not connect to the
  running firmware (the known symptom in docs/TODO.md §1.3.1). The one-call file ends at `0x111000`,
  where the assets slot starts (a host test checks its length)
- Why `--before no-reset` fails on the C5 and not on the S3
- The ESP32-P4: §50

## 50. `deploy` writing only the sectors it needs, on the ESP32-P4 (Tab5) (2026-11-24)

Question: on the Tab5 (1 MiB app slot, two `espflash write-bin` calls), does `deploy` run a short
app over a longer one, and how much faster is it?

Board: the M5Stack Tab5, firmware `ports/esp32p4` plain build from `401ee60` (`espflash flash
--after no-reset` through the Tab5's USB-C, `cu.usbmodem11401`, USB-Serial-JTAG); the CP2102N on
M5-Bus pin 14 (`cu.usbserial-110`) for UART0. CLI: `401ee60` against the `b44af6d` build of §47.
Host: macOS, espflash 4.5.0. Deployed from `apps/lcd-demo-rs`.

| Check | Result |
|---|---|
| lcd-demo-rs, then blink-rs (`--no-run`), then `espflash read-flash` | Two calls each. Header 759 B, crc32 `e32c3c5c`, the bytes are blink-rs; bytes 4,096 to 4,104 still hold the end of lcd-demo-rs's image, the rest is `0xff`; the config slot holds `lcd-cs=48 lcd-dc=47 lcd-rst=45` |
| blink-rs with the reset (no `--no-run`), UART0 read by `wasmicon monitor` at 921600 | The identity line, `wasmicon: assets doom1.wad=4196020` (the assets slot untouched), `wasmicon: slot 759 B crc32=e32c3c5c`, blink-rs's trace. No power cycle was needed: espflash's reset after the second call started the firmware |
| Bytes written, lcd-demo-rs | 1,052,672 B before; 12,288 B after |

Time of `wasmicon deploy --no-run` (the same flags before and after, so the comparison is the
write), a changed lcd-demo-rs (`BAND` alternated as in §48), runs 1 to 5 after one warm-up:

| Before | After |
|---:|---:|
| 5.206 s (5.195 to 5.221) | 1.223 s (1.213 to 1.252) |

### What this measurement does not say

- The psram build (`esp32p4-psram`): the same slot offsets in its profile, not flashed here
- The time with the reset after the write (only `--no-run` was timed)
- The Tab5's panel: blink-rs and lcd-demo-rs draw nothing on it

## 51. `deploy` after the review of PR #25, on every evaluated board (2026-11-24)

Question: does the CLI of `fdd9532` (the review fixes: one port for both espflash calls, the
write list rebuilt, the region checks) still put each app in place and start it?

CLI: `fdd9532`. Each board kept the firmware it had; nothing about the firmware changed in
`fdd9532`. Host: macOS, picotool 2.3.1, espflash 4.5.0. Deployed from `apps/lcd-demo-rs`.

| Board and firmware | Check | Result |
|---|---|---|
| Tab5, `ports/esp32p4` of `401ee60` | `deploy` without `--port`, the Tab5's USB-C and the CP2102N attached | Refused before writing, listing both ports |
| | blink-rs with `--port` (two calls) | Ran: `wasmicon: slot 759 B crc32=e32c3c5c` on UART0 |
| Pico 2 W, `ports/rp2350` of `27be79a` | lcd-demo-rs from BOOTSEL, blink-rs from the running app (no button) | Both started: `slot 4088 B crc32=6d1ca055` and `slot 759 B crc32=e32c3c5c`, read on the USB console (`monitor --console`); the CP2102N was not wired to the Pico this time and read nothing |
| A second Freenove ESP32-S3 (`cu.usbmodem5C630009931`), `esp32s3-psram` of `c2ca487`, trace off, UART0 at 115200 | lcd-demo-rs, then blink-rs, `--board esp32s3` (two calls each) | blink-rs ran: `slot 759 B crc32=e32c3c5c`, read at 115200 (the firmware predates §45); `doom1.wad` still listed. This also runs `deploy` against a psram firmware, which §48 did not |
| ESP32-C5, `ports/esp32c5` of `3f53c89` | lcd-demo-rs (one call), then `espflash read-flash` | The slot holds lcd-demo-rs (crc32 `6d1ca055`), `0xff` to the config slot, and `lcd-cs=10 lcd-dc=0 lcd-rst=1`. Not started here: it needs RESET and a replug on this board (docs/TODO.md §1.3.1); §49 started the same one-call path |

### What this measurement does not say

- Timings: not rerun; the bytes written are those of §47 to §50 (host tests check the files)
- The C5's boot after this CLI's write

## 52. The config slot bound to its app, on every evaluated board (2026-11-24)

Question: with the config slot bound to the app it was deployed with (`roles::bind`), does a
normal deploy still hand out the table, and does an app written over another app's table get no
roles?

Firmware and CLI: `1915be9` on every board (the commit was rebased onto `main` later without a
code change):
`ports/esp32p4` (Tab5), `ports/rp2350` (Pico 2 W), `ports/esp32s3 --features psram` (the second
Freenove board of §51, which had run `c2ca487`; its firmware was replaced with the owner's consent)
and `ports/esp32c5`. Host: macOS, picotool 2.3.1, espflash 4.5.0. Deployed from `apps/lcd-demo-rs`.

"Mismatch": a full `deploy` of blink-rs (its table bound to blink-rs's crc32 `e32c3c5c`), then only
lcd-demo-rs's app image written over it by hand (`wasmicon pack` + `picotool load -t bin -o
0x10100000 -f` on the Pico, `espflash write-bin 0x100000` on the ESP32 boards), then a reset.
This is the state a failed second espflash call leaves.

| Board | Normal `deploy` of lcd-demo-rs | Mismatch |
|---|---|---|
| Tab5 | `wasmicon: roles lcd-cs=48 lcd-dc=47 lcd-rst=45` (UART0) | `wasmicon: roles belong to another app, no roles`, then `[wasm] role not found` for `lcd-cs`, `lcd-dc` and `lcd-rst` |
| Pico 2 W | `roles lcd-cs=17 lcd-dc=20 lcd-rst=21` (USB console) | `roles belong to another app, no roles`, `role not found` |
| ESP32-S3, psram build | `roles lcd-cs=10 lcd-dc=14 lcd-rst=15`; `assets doom1.wad=4196020` | `roles belong to another app, no roles`, `role not found` |
| ESP32-C5 | `roles lcd-cs=10 lcd-dc=0 lcd-rst=1`, `lcd-demo done` (RESET by the owner) | `roles belong to another app, no roles`, `role not found` (RESET by the owner) |

Each board was left with a normal deploy of lcd-demo-rs.

### What this measurement does not say

- A firmware without the binding reading a bound table: covered by a host test only (`parse`
  stops at the header's length)
- A table written by a CLI without the binding on a firmware with it: a host test only
- The RP2040, and the plain ESP32-S3 build (the psram build ran)

## 53. life-rs on the ESP32-C5 (2026-11-25)

Question: does `apps/life-rs` run and draw on the ESP32-C5, the last open part of docs/TODO.md §1.3.1 (3)?

Board: the Waveshare ESP32-C5-WIFI6-KIT of §49 (CH343 "UART" port, `cu.usbmodem5B901647841`), ILI9341 wired
as in docs/abi-spec.md §8. Before the run the board held a native ESP-IDF image (`lcd-demo-esp-idf`, app
version `54fa1d5`) from another workstream; it was replaced with the owner's consent. Firmware `ports/esp32c5`
built from `4f4ef88`, `trace=on`, flashed with `espflash flash --after no-reset`. App: `life_rs.wasm` 5236 B,
slot crc32 `a413a32c`, deployed with `wasmicon deploy --board esp32c5 --no-run` (wiring table
`lcd-cs=10 lcd-dc=0 lcd-rst=1`). Host: macOS, espflash 4.5.0.

The board was started without the RESET button: with the port open at 921600, DTR held low (IO0 high) and
RTS raised for 0.2 s and dropped (EN pulsed low), then UART0 was read for 40 s.

| Check | Result |
|---|---|
| Boot lines | `wasmicon id esp32c5 fw=0.1.0 git=4f4ef88 ... trace=on`, `wasmicon: roles lcd-cs=10 lcd-dc=0 lcd-rst=1`, `wasmicon: slot 5236 B crc32=a413a32c` |
| Guest log | `[wasm] life start`, then `[wasm] life new round` twice in 40 s (a round is 200 generations) |
| Host calls in 40 s | 54,620 (`pin.write` 31,076, `bus.write` 23,535, `pin-by-role` 3, `pin.open` 3, `log` 2, `bus.open` 1); every one returned success, no trap |
| Screen | The owner saw the game of life running on the panel |

So docs/TODO.md §1.3.1 (3) is done: lcd-demo-rs (§20) and life-rs both draw on the C5.

### What this measurement does not say

- The trace was not compared with the host. `wasmicon run` prints the trace only when the app returns, and
  life-rs never returns; the FPS text also depends on real time (`apps/life-rs/src/lib.rs`)
- The FPS on the screen was not recorded, and no `trace=off` build was run
- Whether the RTS pulse boots the board every time: it worked on the one run above

## 54. The trace over RTT on the ESP32-S3, with no UART0 (2026-12-01)

Question: can the trace leave UART0 for a debug path, so that UART can become a resource the guest
uses? The owner's direction of 2026-12-01 (docs/TODO.md §5-11): UART for apps, the trace and
debugging over JTAG / SWD, the guest `log` on the USB console. This run checks the first part on the
ESP32-S3: does a trace sent over RTT through the chip's USB-Serial-JTAG match the host, line for line?

Board: the Waveshare ESP32-S3-Touch-LCD-2 of §41 (MAC `80:b5:4e:d9:31:c8`), connected only by its
USB-C (`cu.usbmodem11401`, the native USB). No adapter on UART0. Before the run the board held the
USB console test guest of another workstream (`verify/usb-console/flood.wat`); it was replaced with
the owner's consent. Firmware: `ports/esp32s3 --features lcd2,trace-rtt` at the commit that adds
`trace-rtt`, built from `b141cf3` with the change uncommitted. `trace-rtt` sends `LineKind::Trace` to a
4 KiB RTT up channel in `BlockIfFull` mode (`rtt-target` 0.6.2) and keeps the log and the firmware
lines on UART0. Host: macOS, espflash 4.5.0, probe-rs 0.32.0 (Homebrew `probe-rs-tools`); `probe-rs
list` shows the board as `ESP JTAG -- 303a:1001`. Capture: `probe-rs attach --chip esp32s3
--no-timestamps --no-location <elf>` with stdout redirected to a file, stopped with SIGINT, diffed
with no editing.

| Run | Result |
|---|---|
| `display-demo-rs` (3496 B), `[board.esp32s3-lcd2.display]` st7789 cs 45 dc 42 bl 1 | `trace diff` against `wasmicon run --trace`: **match, 1,164 lines** |
| `bench-rs` (4781 B, `led = 2`), probe attached 1 s after the reset | **match, 12,028 lines** (`--ignore "bench name="`, 32 lines of timings left out); no NUL byte, `\r\n` line ends |
| The same, probe attached 30 s after the reset | match, 12,028 lines. The buffer filled (write offset `0xfff`, read 0) and the firmware waited until the probe read; nothing was lost |
| Probe attached across `espflash reset` | probe-rs printed `RTT read pointer changed, re-attaching` and captured the new run from `bench start` |
| `--target-output-file <path>` | writes the same lines as stdout, without probe-rs's own messages; diffs as a match |

The cost of the probe reading, from `bench-rs` (compute items, no host call inside the timed part):

| `loop`, 1,000,000 iterations | us |
|---|---|
| Round 0, no probe attached | 7,045,896 |
| Round 1, probe polling (three runs) | 7,097,190 / 7,098,886 / 7,097,375 |
| Round 0, `probe-rs read` run by hand every 3 s | 8,310,635 |
| Round 0, probe attaching at the start of the round | 7,311,530 |

`fib`, `sieve` and `life` are slower by the same 0.7-0.9 % while the probe polls. So on Xtensa the
probe's reads stop the core for a while; a steady poll costs under 1 %, a fresh connection much more.

Speed: `gpio-write` sends 56 B of trace per call (`> ...pin.write(1, 0)` and `< 0`). Round 1 took
491-574 ms for 1,000 calls, about 98-114 KB/s of trace. UART0 at 921600 baud carries at most
92,160 B/s, so the same items would take at least 608 ms of UART time. **This comparison is
computed**: no UART0 capture was made on this board.

Starting the firmware: `probe-rs reset --chip esp32s3` left the chip where it was twice, both times
after espflash had left it in the download mode (`deploy --no-run`); RAM still held the previous run's
RTT buffer, which `probe-rs attach` read back as if it were new. `espflash reset` started the firmware
3 times out of 3 (it failed twice out of 2 in §41).

### What this measurement does not say

- How long one probe read stops the core. A guest receiving on UART while the trace runs needs it
- Whether a probe-free build can trace at all: with `trace-rtt` the firmware stops once 4 KiB of trace
  waits, so the feature is off by default
- `probe-rs reset` from running firmware, and why `espflash reset` worked here and not in §41
- The ESP32-P4 and the ESP32-C5 (RISC-V) and the RP2350 (no SWD probe on hand); probe-rs 0.32 lists
  all three chips
- GPIO19 / GPIO20 (the USB D- / D+) are not reserved on the ESP32-S3, so a guest can open them and cut
  the probe off

## 55. The trace over RTT on the ESP32-P4 (Tab5) (2026-12-01)

Question: does §54 hold on the ESP32-P4, a RISC-V core whose debug access differs from the
ESP32-S3's Xtensa?

Board: the M5Stack Tab5 (ESP32-P4 rev v1.0), connected only by its USB-C (`cu.usbmodem11401`,
USB-Serial-JTAG; `probe-rs list` shows `ESP JTAG -- 303a:1001:30:ED:A0:E2:9D:0A`). The firmware it
held before was replaced with the owner's consent. Firmware: `ports/esp32p4 --features trace-rtt`
at the commit that adds `trace-rtt` to this port, the same change as the ESP32-S3's (4 KiB
`BlockIfFull` up channel, `rtt-target` 0.6.2), built from `4e9eaa3` with the change uncommitted.
Host and capture as in §54 (espflash 4.5.0, probe-rs 0.32.0, `--chip esp32p4`, plain redirect,
SIGINT, no editing). The firmware was started with `espflash reset` (4 times out of 4).

| Run | Result |
|---|---|
| `display-demo-rs` on the Tab5's own panel (`driver = "tab5"`), against `wasmicon run --trace --display-size 720x1280` | **match, 4,494 lines**, no NUL byte |
| `bench-rs` (`led = 16`), probe attached 60 s after the reset | **match, 12,028 lines** (`--ignore "bench name="`). The firmware waited for the probe as on the S3 |

The cost of the probe reading, from the same `bench-rs` run (round 0 before the probe was attached,
round 1 with it polling):

| Item | Round 0, no probe (us) | Round 1, probe polling (us) | Slower by |
|---|---|---|---|
| `loop` | 12,185,106 | 12,489,076 | 2.5 % |
| `fib` | 1,386,119 | 1,437,522 | 3.7 % |
| `sieve` | 3,559,520 | 3,719,884 | 4.5 % |
| `life` | 1,483,764 | 1,549,793 | 4.5 % |

Speed: `gpio-write` took 1.00-1.03 s for 1,000 calls (56 KB of trace) in every run, about 55 KB/s,
**below** the 92,160 B/s of UART0 at 921600 baud. The probe is the limit, not the firmware:

- `--speed 40000` gave the same time (probe-rs fell back to 24,000 kHz)
- A 16 KiB channel instead of 4 KiB gave the same time (1.016-1.030 s), so it is not the poll interval
- `probe-rs read` of 64 KiB of RAM took 1.02 s more than 1 KiB did, about 63 KB/s: the JTAG read rate
  itself

So on the ESP32-P4 a trace over RTT runs at about 0.6 times the speed of UART0, while on the ESP32-S3
it ran faster than UART0 (§54).

### What this measurement does not say

- A `trace=off` baseline on the Tab5: its UART0 is reachable only on the M5-Bus, and no adapter was
  attached, so how much of the 1.0 s is the firmware's own work is inferred, not measured
- `probe-rs reset` on the P4
- Whether another probe (an external JTAG adapter on the P4's JTAG pins) reads faster
- The ESP32-C5 and the RP2350

## 56. An RTT trace that waits only while a debugger is attached, on the ESP32-P4 (2026-12-01)

Question: §54 and §55 left `trace-rtt` off by default because the firmware stops once 4 KiB of trace
waits with no probe. Can the firmware wait for room only while a debugger is attached, and drop
otherwise, without losing a line while a probe reads?

Change: each port sends a trace line to RTT in one write and sets the channel mode before it:
`BlockIfFull` while a debugger is attached, `NoBlockSkip` otherwise. `NoBlockSkip` commits a write
only if all of it fits, so a dropped line is dropped whole. The ESP32-S3 asks
`esp_hal::debugger::debugger_connected()` (the OCD enable bit, through `rer`). On the ESP32-P4 that
function always returns false: esp-hal 1.2.2 does not list `ASSIST_DEBUG` for the P4, so the call
compiled to a constant and a counter behind it vanished from the ELF. The P4 port reads bit 1
(`CORE_0_DEBUG_MODULE_ACTIVE`) of `ASSIST_DEBUG` + 0x74 (0x3FF0_6074) itself, the bit ESP-IDF's
`esp_cpu_dbgr_is_attached` reads on RISC-V; `probe-rs read` showed it as `0x2` while connected.

Board, host and app as in §55 (`bench-rs`, 12,060 trace lines on the host). For the first three runs
the firmware counted, in two statics read back with `probe-rs read`, the trace lines it handled and
those it sent with a debugger seen; the counters are not committed.

| Run | Seen attached / handled | Result |
|---|---|---|
| No probe; counters read 70 s after `espflash reset` | 0 / 12,060 | ran to the end, no wait |
| Probe attached 1 s after the reset | 12,056 / 12,060 | `trace diff`: **match, 12,028 lines** (`--ignore "bench name="`). The 4 lines before the probe came fit in the buffer |
| Probe attached for 25 s, then stopped with SIGINT | 6,028 / 12,060 | ran to the end after the probe left: the bit clears on detach |
| The committed build (no counters), probe attached 1 s after the reset | - | match, 12,028 lines |

The per-line copy and check cost time: `gpio-write` took 1.11-1.21 s for 1,000 calls against
1.00-1.03 s in §55.

### What this measurement does not say

- The ESP32-S3 build: it compiles (clippy) but was not run; the board was not connected
- A probe attached late now gets only what still sits in the buffer; earlier lines are gone, and
  nothing in the trace says so. `trace diff` reports the first missing line as a mismatch
- A firmware that traps or parks while a probe is attached still waits for room, as before

## 57. The `! dropped` mark and the CLI's RTT capture, on the ESP32-P4 (Tab5) (2026-12-01)

Question: does a capture that starts late carry the `! dropped <n>` mark (docs/abi-spec.md §9), do
`trace diff` and `verify/diff-traces.sh` report it, and does `wasmicon deploy --monitor --rtt` capture a
whole trace by itself (docs/decisions.md A-16)?

Board, host and app as in §56 (`bench-rs`, 12,060 trace lines on the host). Firmware: `ports/esp32p4
--features trace-rtt` at the commit that adds the mark (`fc6327a`). CLI: the commit that adds `--rtt`
(`ee63ad9`), then the fix below.

| Run | Result |
|---|---|
| `deploy --board esp32p4 --monitor --rtt <elf> --idle 30` | flashed with the app halted, `espflash reset`, `probe-rs attach`: 12,060 trace lines, `trace diff`: **match, 12,028 lines**, no mark |
| The same with `--idle 5` | stopped after 4 lines: `loop` runs 12 s with no host call. Not an RTT matter; a UART capture stops the same way |
| `espflash reset`, then `probe-rs attach` 25 s later (SIGINT before) | `! dropped 5890` at line 143; 142 + 5,890 + 6,028 = 12,060. `trace diff`: `incomplete: ... is missing 5890 trace lines before trace line 143`, exit 1 |
| The same right after a `deploy --monitor --rtt` whose probe-rs the CLI had killed | no mark and every line came, but round 0 `gpio-write` took 7.78 s: the firmware waited with no probe attached |

The last row is a fault of the CLI. `capture_cmd` ended the tool with a kill, which skips probe-rs's
clean-up and leaves the debug module active (`CORE_0_DEBUG_MODULE_ACTIVE` stays 1), even across
`espflash reset`. So the firmware kept seeing a debugger and waited for a reader that was gone. Fixed in
the same branch: the CLI now sends SIGINT first and kills only after 5 s. After the fix, a `deploy
--monitor --rtt` (probe-rs printed `Received Ctrl+C, exiting`) followed by a late attach gave
`! dropped 5890` again and round 0 `gpio-write` took 1.19 s: no wait.

### What this measurement does not say

- The ESP32-S3: the mark and `--rtt` are untested there
- A probe-rs killed from outside the CLI (a closed terminal, `kill -9`) still leaves the debug module
  active; a power cycle or a clean `probe-rs attach` and Ctrl-C clears it. Not measured which
- `diff-traces.sh` on a capture with a mark (its self-test covers it; the run above used the CLI)

## 58. The RTT trace on the ESP32-C5 (2026-12-01)

Question: does the RTT trace of §56 and §57 hold on the ESP32-C5, the third condition of
docs/decisions.md A-16?

Board: the Waveshare ESP32-C5-WIFI6-KIT of §49 and §53 (ESP32-C5 rev v1.0), connected only by its
native "USB" port (`cu.usbmodem11401`; `probe-rs list` shows `ESP JTAG -- 303a:1001:38:44:BE:AA:0B:9C`).
The CH343 "UART" port was not connected. The firmware it held was replaced with the owner's consent.
Firmware: `ports/esp32c5 --features trace-rtt` at the commit that adds `trace-rtt` to this port, the
same code as the S3 and P4 ports. On the C5, `esp_hal::debugger::debugger_connected()` reads the
debug-module bit: esp-hal's build script sets `soc_has_assist_debug` for the C5 and not for the P4
(the `output` of its build script in each port's target directory). App: `bench-rs` (`led = 2`).
Host and CLI as in §57.

| Run | Result |
|---|---|
| `deploy --board esp32c5 --monitor --rtt <elf> --idle 30` | 12,060 trace lines, `trace diff`: **match, 12,028 lines**, no mark |
| `espflash reset`, then `probe-rs attach` 25 s later | `! dropped 5890` at line 143; `trace diff` reports the capture as incomplete |

The cost of the probe reading (the late run: round 0 before the probe came, round 1 with it):

| Item | Round 0, no probe (us) | Round 1, probe polling (us) | Slower by |
|---|---|---|---|
| `loop` | 10,200,099 | 10,222,879 | 0.2 % |
| `fib` | 1,173,272 | 1,170,289 | -0.3 % |
| `sieve` | 3,021,996 | 3,031,497 | 0.3 % |
| `life` | 1,243,905 | 1,247,398 | 0.3 % |

Within noise: in the first run, with the probe there from the start, round 0 `loop` took 10,241,385 us
and round 1 10,145,941 us.

Speed: `gpio-write` took 0.73-0.79 s for 1,000 calls (56 KB), about 71-77 KB/s: 0.8 times UART0 at
921600 baud, between the S3 (§54, faster than UART0) and the P4 (§55, 0.6 times).

### What this measurement does not say

- How long a single probe read stops the core
- A UART0 capture on this board for the same run, so the speed comparison is computed

## 59. The RTT trace on the Freenove ESP32-S3, and where its buffer lives (2026-12-01)

Question: the last condition of docs/decisions.md A-16: does the debugger-aware RTT trace (§56, §57)
hold on the ESP32-S3, whose debugger check reads the Xtensa OCD enable bit instead of the RISC-V
debug-module bit?

Board: a Freenove ESP32-S3-WROOM (MAC `3c:0f:02:f5:04:6c`, rev v0.2), connected only by its `USB-OTG`
port (`probe-rs list`: `ESP JTAG -- 303a:1001:3C:0F:02:F5:04:6C`). Firmware: `ports/esp32s3 --features
trace-rtt`, the plain `esp32s3` profile (arena in DRAM). App: `bench-rs` (`led = 2`). Host and CLI as in
§57.

**First try: the firmware never started.** `deploy --monitor --rtt` captured 0 bytes. The strapping
register read `0x8` (SPI flash boot) and the forced-download bit was 0, so the chip was not in the
download mode; the RTT control block held stack-like bytes. The plain profile gives the arena all of
DRAM and the native stack what is left: 17,472 B without `trace-rtt`, 13,116 B with it, since the 4 KiB
channel went to `.bss` right below the stack. The runtime needs about 17 KB, so the stack ran over the
control block at boot. The LCD-2 run of §54 used the `psram` build, whose arena is in PSRAM, so it did
not show.

Fix: the channel, its control block (`section_cb`) and the 512-byte line buffer, formerly a local on the
stack, go to esp-hal's `.dram2_uninit`: `dram2_seg` (0x3FCD_B700..0x3FCE_D710), the RAM the ROM
bootloader used, free at run time and unused by this port (§22). The stack is then 17,260 B. RTC FAST
memory was tried first: the firmware started and filled the channel, but probe-rs 0.32 does not list
0x600F_E000 as RAM for the ESP32-S3 (`probe-rs chip info esp32s3`) and never read it.

| Run (after the fix) | Result |
|---|---|
| `deploy --board esp32s3 --monitor --rtt <elf> --idle 30` | 12,060 trace lines, `trace diff`: **match, 12,028 lines**, no mark. `gpio-write` 0.46-0.48 s for 1,000 calls, about 117-121 KB/s |
| `espflash reset`, then `probe-rs attach` 20 s later | `! dropped 5894` at line 143; `trace diff` reports the capture as incomplete. Round 0 ran with no probe at the speed of §54 (`loop` 7,045,919 us against 7,045,896): no wait |

`espflash reset` over the `USB-OTG` port started the firmware every time here (4 times), unlike the
download-mode stops of docs/TODO.md §1.3 on another Freenove board.

### What this measurement does not say

- A larger app on the plain profile: the stack is 212 B smaller than without `trace-rtt`. bench-rs
  ran; lcd-demo-rs, life-rs and the DOOM port were not run with `trace-rtt`
- No link-time check stops a build whose stack falls below what the runtime needs, as the ESP32-P4
  port has (`ESP_HAL_CONFIG_ENSURE_MAIN_STACK_MINIMUM`)

## 60. What `trace-rtt` costs in flash and RAM (2026-12-01)

Question: how much larger is a `trace-rtt` firmware than the UART0 one, in the flash image and in RAM?

Builds of `ports/esp32s3` (plain profile), `ports/esp32p4` and `ports/esp32c5` at the commit of §59,
release, sizes from `espflash save-image` (the image espflash writes) and the ELF (`size -A`, `nm`):

| Port | Image, UART0 trace | Image, `trace-rtt` | Larger by |
|---|---|---|---|
| ESP32-S3 | 232,144 B | 234,800 B | 2,656 B (1.1 %) |
| ESP32-P4 | 200,736 B | 203,168 B | 2,432 B (1.2 %) |
| ESP32-C5 | 163,264 B | 166,144 B | 2,880 B (1.8 %) |

A build with no trace (`--no-default-features`) is within 112 B of the UART0 one: the trace is formatted
behind a run-time flag, so its code stays. All three images are far below the 16 MB of flash the app
slot starts after.

RAM: the channel (4 KiB), its control block and the 512 B line buffer, about 4.6 KB, plus about 200 B
of other statics. Where they go decides what they cost, since on the S3 and the C5 the native stack is
what the arena and the statics leave of main RAM:

| Port | RTT buffers in | Native stack, UART0 → `trace-rtt` |
|---|---|---|
| ESP32-S3 | `dram2_seg` (§59) | 17,472 B → 17,260 B |
| ESP32-P4 | `.bss` | 67,624 B → 63,284 B |
| ESP32-C5 | `.bss` | 20,100 B → **15,764 B** |

The C5 had the problem §59 found on the S3: below the ~17 KB the runtime needs. bench-rs ran in §58,
but nothing larger was tried. Fixed as on the S3: the C5 port puts the three in `.dram2_uninit`, next to
`SCRATCH` (8 KiB of its 64 KiB); the stack is 19,908 B. The P4 keeps them in `.bss`: its stack stays far
above the 32 KiB floor its port sets.

A floor now guards the S3 and the C5 as well: `ESP_HAL_CONFIG_ENSURE_MAIN_STACK_MINIMUM = "17000"` in
each port's `.cargo/config.toml` makes the link fail below 17,000 B. Every feature set of both ports
links (S3: default, `trace-rtt`, `lcd2`, `lcd2,trace-rtt`, `psram`, `psram,trace-rtt`, `hw-probe`,
`trace-rtt,hw-probe`, `read-stats`, `psram-direct-read`, no default features; C5: default, `trace-rtt`,
`hw-probe`, `trace-rtt,hw-probe`, no default features). Raised to 18,000 (S3) and 20,000 (C5) through the
environment, the link failed with `Main stack is smaller than ... bytes.`

### What this measurement does not say

- The runtime's real stack peak. 17,000 B is a floor below the 17,472 B the S3 has run large apps with,
  not a measured need; the guard catches a loss of kilobytes, not of a few hundred bytes
- The C5 with the buffers in `dram2` on hardware: the board was not connected

## 61. The native stack's peak on the ESP32-S3 (2026-12-01)

Question: how much of its native stack does the ESP32-S3 firmware really use? The floor of §60
(17,000 B) rested on what large apps had run with, not on a measured need.

Tool: `stack-stats` (ESP32-S3, ESP32-C5 and ESP32-P4 ports) fills the stack from the word above esp-hal's
guard (`__stack_chk_guard`, 60 B above the bottom; a store to it trips esp-hal's watchpoint) up to 512 B
below `main`'s frame with `0xA5A5A5A5` at the start of `main` (`ports/common/src/stack.rs`).
`verify/stack-peak.sh <chip> <elf>` reads the stack through the probe and reports the bytes from the
lowest changed word up to `_stack_start`. `main`'s own frame and the 512 B count as used, so the figure
errs high.

Board: the Freenove ESP32-S3 of §59, `USB-OTG` only. Firmware: `ports/esp32s3` (plain profile) with
`stack-stats`, and with `stack-stats,trace-rtt`. Each app was deployed with `--no-run`, started with
`espflash reset`, and read 40 s later (life-rs never returns; it was read while running). No probe was
attached during the runs, so `trace-rtt` dropped its lines.

| App | UART0 trace: used of 17,408 B painted | `trace-rtt`: used of 17,196 B painted |
|---|---|---|
| bench-rs | 12,064 B | 14,848 B |
| lcd-demo-rs | 12,064 B | 14,848 B |
| life-rs (running) | 12,064 B | 14,848 B |
| display-demo-rs | 12,064 B | 14,848 B |
| sensor-display-rs (no sensor) | 12,064 B | 14,848 B |
| touch-demo-rs (no touch panel) | 12,064 B | 14,848 B |

The figure does not depend on the app: bench-rs read 12,064 B 3 s after the reset too. The deepest
frame holds the guest module itself (`00 61 73 6d 01 00 00 00` at 0x3FCD7DCC in the `trace-rtt` build),
so the peak is the boot-time read of the app slot, where `esp-storage` puts its 4 KiB sector buffer on
the stack (docs/TODO.md §1.4); every host call of these apps stays above it. The stack between holds
unused painted runs, so the frames are sparse rather than deep.

So the native stack has 5,408 B to spare in the UART0 build (17,472 − 12,064) and 2,412 B in the
`trace-rtt` build (17,260 − 14,848). The floor of 17,000 B leaves at least 2,152 B over the larger peak.

### What this measurement does not say

- Why the `trace-rtt` build reaches 2,784 B deeper on the same path. The builds inline differently; the
  frames were not attributed to functions
- The ESP32-C5 and the ESP32-P4: their ports have `stack-stats`, but were not measured
- Apps this table does not list (the assets apps, the AssemblyScript and C apps, the DOOM port), and
  error paths such as a trap
- The `psram` and `lcd2` profiles, whose stacks are far larger

## 62. The native stack's peak without esp-storage's sector buffer (2026-12-01)

Question: §61 found the deepest frame of the ESP32-S3 firmware in the boot-time read of the app slot.
How far does the peak fall when no flash read puts a 4 KiB buffer on the stack?

Two changes, in all three ESP ports (S3, C5, P4):

1. The reads in `main.rs` (app slot, config slot, assets directory) went through `FlashStorage::read`,
   which puts a 4 KiB sector buffer on the stack on every call. They now go through the port's
   `read_flash`, which the guest's asset reads already used: a word-aligned request straight into the
   destination, anything else through a 256-byte window. The CRC pass over the slot reads into a
   word-aligned 512-byte chunk.
2. `read_flash` called `FlashStorage::read_nor`, documented to take its 4 KiB fallback only for an
   unaligned destination. The disassembly shows it reserves the buffer in its frame either way
   (`entry a1, 4144`). `read_flash` now reads whole words with `esp_storage::ll::spiflash_read` (the
   ROM routine `read_nor` calls for an aligned request), in 4 KiB calls as `read_nor` does, with its own
   bounds and alignment checks.

Board, tools and method as in §61 (Freenove ESP32-S3, plain profile, `stack-stats`, read 40 s after
`espflash reset`), plus `assets-rs` (its assets written with `wasmicon assets write`), whose asset reads
run inside host calls.

| App | UART0 trace: §61 → after 1 → after 1 and 2 | `trace-rtt`: §61 → after 1 → after 1 and 2 |
|---|---|---|
| bench-rs, lcd-demo-rs, life-rs | 12,064 → 8,880 → **5,632 B** | 14,848 → 11,936 → **9,040 B** |
| assets-rs | (not run) → 11,056 → **6,560 B** | (not run) → 14,112 → **9,968 B** |

With change 1 alone, `read_nor`'s frame still made `assets-rs` the deepest. After both, the stack has
10,724 B to spare in the UART0 build (17,284 − 6,560) and 7,292 B in the `trace-rtt` build (17,260 −
9,968), against 5,408 B and 2,412 B in §61. `assets-rs` captured over RTT with `deploy --monitor --rtt`
matches the host (30 lines, with its asset reads).

`main`'s own frame is 3,840 B in the UART0 build and 7,248 B in the `trace-rtt` build, and that
3,408 B is most of the gap between the two builds on every path. Not the RTT write path: marking it
`#[inline(never)]` left `main`'s frame unchanged, and both builds have the same set of functions. Why
`main` grows is not known.

### What this measurement does not say

- The C5 and P4 ports: the same two changes compile there (fmt, clippy with every feature set), but
  were not run on hardware after them
- The `psram` and `lcd2` builds, where a read into PSRAM goes through the window (§33): unchanged
  in kind, but not run
- What grows `main`'s frame by 3,408 B with `trace-rtt`

## 63. The new flash reads on the ESP32-C5 and the ESP32-S3 `psram` build (2026-12-01)

Question: §62 changed every flash read of the ESP ports but ran only the plain ESP32-S3 build. Do the
C5 and the S3 `psram` build (whose reads into PSRAM go through the window) still boot, read their
assets and trace as the host does, and where does the C5's stack peak?

Boards: the Freenove ESP32-S3 of §59 and the ESP32-C5 of §58, both on USB at once (native ports only).
Firmware at the commit of §62 (`5931eb6`). Captures with `deploy --monitor --rtt --port <board>`, which
picks the probe behind that port (`ba6e999`); `verify/stack-peak.sh` with `PROBE_RS_PROBE` set. The
UART0 builds were started with `espflash reset` and read 40 s later.

| Board, build | App | Trace (RTT) | Stack used of painted |
|---|---|---|---|
| S3 `psram,trace-rtt,stack-stats` (`esp32s3-psram`) | assets-rs | match, 30 lines | 9,984 of 312,716 B |
| | bench-rs | match, 12,028 lines | 9,056 B |
| C5 `stack-stats` (UART0 trace) | bench-rs, lcd-demo-rs | (not captured) | 5,456 of 19,848 B |
| | assets-rs | (not captured) | 6,356 B |
| C5 `trace-rtt,stack-stats` | bench-rs | match, 12,028 lines | 8,792 of 19,844 B |
| | lcd-demo-rs | **match, 14,352 lines** | 8,792 B |
| | assets-rs | match, 30 lines | 9,668 B |

No capture carried a `! dropped` mark. The C5's peaks follow the S3's of §62 within a few hundred
bytes; its stack is 19,908 B, so 10,240 B are left in the worst case (`trace-rtt`, assets-rs).

### What this measurement does not say

- The ESP32-P4: not connected
- The S3 `lcd2` build (the LCD-2 board was not connected); it shares the `psram` build's read path

## 64. The new flash reads on the ESP32-P4 (Tab5) (2026-12-01)

Question: the last board of §62's change: does the P4 port still boot, read its assets and trace as the
host does, and where does its stack peak?

Board: the Tab5 of §55, on USB with the S3 and the C5 of §63 (`--port` and `PROBE_RS_PROBE` name it).
Firmware: `ports/esp32p4` with `stack-stats`, and with `stack-stats,trace-rtt`, at `a517d8e`. Method as
in §63 (UART0 builds read 45 s after `espflash reset`).

| App | UART0 trace: used of 67,372 B painted | `trace-rtt`: trace over RTT | `trace-rtt`: used of 63,220 B painted |
|---|---|---|---|
| bench-rs | 5,920 B | match, 12,028 lines | 9,752 B |
| lcd-demo-rs | 5,920 B | **match, 14,352 lines** | 9,752 B |
| assets-rs | 6,804 B | match, 30 lines | 10,116 B |
| display-demo-rs (the Tab5's panel) | 6,588 B | match, 4,494 lines | 9,900 B |

No capture carried a `! dropped` mark. The peaks sit within 500 B of the S3's and the C5's (§62, §63);
the P4's stack (63,284 B with `trace-rtt`) is far larger than any of them.

So the reads of §62 hold on all three ESP ports: every board booted every app from its slot, the
assets apps read their assets, and the RTT traces match the host.

### What this measurement does not say

- The `psram` build of the P4 port

## 65. The new flash reads on the ESP32-P4 `psram` build (2026-12-01)

Question: the one P4 build §64 left out: does `ports/esp32p4 --features psram` (the `esp32p4-psram`
profile, arena in PSRAM) boot, read its assets and trace as the host does with the reads of §62?

Board: the Tab5 of §64. Firmware: `ports/esp32p4 --features psram,trace-rtt,stack-stats` at `74593ac`.
Assets written with `wasmicon assets write --board esp32p4-psram`. Method as in §64.

| App | Trace over RTT | Stack used of 362,228 B painted |
|---|---|---|
| bench-rs | match, 12,028 lines | 9,656 B |
| lcd-demo-rs | match, 14,352 lines | 9,656 B |
| assets-rs | match, 30 lines | 10,020 B |
| display-demo-rs | match, 4,494 lines | 9,804 B |

No capture carried a `! dropped` mark.

## 66. How long a probe's RTT reads stop the core (2026-12-01)

Question: a guest that receives on UART while the trace runs over RTT loses bytes if the core stops for
longer than the UART's receive FIFO lasts. How long, and how often, does a probe polling RTT stop each
chip's core?

Guest: a throwaway app (1,792 B, not committed) that calls `time.now-us` in a tight loop and logs, once a
second, the loop count, the longest gap between two reads and how many gaps passed 50, 200 and 1,000 us.
`time` is not traced, so only the one `log` a second goes to RTT. Firmware: each port with `trace-rtt`
at `74593ac`. The board was started with `espflash reset`; `probe-rs attach` came 10 s later and read
for 34 s (window 10 holds the attach).

| Board | No probe: longest gap | Attach (window 10): longest gap | Probe polling: gaps over 200 us a second, longest | Reads a second, no probe → polling |
|---|---|---|---|---|
| ESP32-S3 (Xtensa) | 21 us | 209,678 us | 11-12, 1.05-1.90 ms | 48,633 → 48,175-48,367 (-0.6 %) |
| ESP32-C5 (RISC-V) | 30 us | 29,710 us | **0**, 30 us | 33,671-33,928, unchanged |
| ESP32-P4 (RISC-V) | 38 us | 14,660 us | 12-13, 6.0-9.0 ms (every one over 1 ms) | 26,712-26,757 → 25,188-25,372 (-5 %) |

So probe-rs stops the core about a dozen times a second on the S3 (up to 1.9 ms each) and on the P4 (6
to 9 ms each), and not at all on the C5, where its reads go around the core; attaching stops every chip
once, for 15 to 210 ms. This matches the compute cost of §54, §55 and §58.

For a guest UART on the S3 or the P4 this means: at 115,200 baud a 128-byte receive FIFO fills in about
11 ms, so the P4's 9 ms stops come close; at 921,600 baud it fills in 1.4 ms, so both chips' stops
overrun it unless the UART is read by DMA or an interrupt that the stop does not hold up. The attach
stop overruns any FIFO.

### What this measurement does not say

- Whether interrupts run during these stops (a halted core runs none), so whether an interrupt-driven
  UART loses bytes too; only the guest's view of time was measured
- Whether a lower probe-rs poll rate or another probe changes the stops

## 67. The fixes of the review of PR #32, on the three ESP boards (2026-12-01)

Question: do the fixes of the `/code-review` of PR #32 (commits `1cacc2d` ... `2296c23`) hold on hardware:
the RTT wait that stops for a reader that has gone, the firmware lines over RTT, the 16 KiB channel, the
aligned-head flash reads, and the CLI's checks before flashing?

Boards: the Freenove ESP32-S3, the ESP32-C5 and the Tab5 of §63 and §64, all on USB at once. Firmware:
each port with `trace-rtt,stack-stats` at those commits; the CLI built from them.

| Check | S3 | C5 | P4 |
|---|---|---|---|
| `deploy --monitor --rtt`, bench-rs | match, 12,028 lines | match | match |
| lcd-demo-rs | match, 14,352 lines | match | match |
| assets-rs (assets written first) | match, 30 lines | match | match |
| The capture holds the `wasmicon id` line (firmware lines over RTT) | yes | yes | yes |
| Stack used, worst of the three apps | 9,984 of 17,196 B | 9,668 of 19,844 B | 10,116 of 50,420 B |
| A `[runtime] jit = true` app on a firmware without the JIT, over RTT | exit 1, "the app asks for the JIT, but the firmware ... has none" | same | same |
| bench-rs capture cut by `--timeout` while lines streamed, a probe attached 60 s later | no line of round 1 or `bench done` came: the firmware had run to the end | same | same |

The P4's stack is 50,420 B painted (about 51 KB) with the 16 KiB channel in `.bss`, against 63 KB before.
`verify/stack-peak.sh` on a C5 firmware built without `stack-stats` now fails with "no painted word"
(exit 1) instead of reporting the whole stack as used.

A misreading on the way: the first check of the cut capture used lcd-demo-rs and read, 40 s later, lines
that ended in `< 0` and `! dropped 1` alternating, and took them for a firmware still running. They were
the buffer's last lines from before the app finished: once the channel was nearly full, a long trace
line no longer fit and was dropped while the next short `< 0` and its mark still did. bench-rs settles
it, since a firmware that had stopped would have gone on with round 1 when the probe came back.

### What this measurement does not say

- A CH343 port given to `--rtt`: none was attached; the refusal is covered by tests only
- A debugger attached but not reading (gdb): the one-second limit and the stalled output are covered by
  the tests in `ports/common/tests/serial.rs` only
- The S3 `lcd2` build (board not attached)

## 68. The RTT trace as the ESP boards' default (2026-12-02)

Question: with the default switched (docs/decisions.md A-16: `trace` sends the trace over RTT on the
ESP ports, `trace-uart` keeps UART0; `deploy --monitor` and `monitor --board` capture over RTT), does
the whole path work from a firmware-manager build to a capture, with no ELF named by hand?

Boards: the ESP32-C5, the Freenove ESP32-S3 and the Tab5 of §67, on USB at once. Firmware and CLI from
the commits that switch the default (`69b476c`, `70e843c`).

| Run | Result |
|---|---|
| C5: `fw release-build 0.1.0 --board esp32c5`, `fw manifest`, `fw install 0.1.0 --board esp32c5` (a temporary `WASMICON_HOME`, `WASMICON_FW_SOURCE` at the local files), `fw flash 0.1.0/esp32c5/trace` | four files built; `fw current` reads `0.1.0/esp32c5/trace` |
| C5: `deploy bench_rs.wasm --board esp32c5 --monitor` (no `--elf`, no `--rtt`) | the board's build read, its installed ELF found, captured over RTT: **match, 12,028 lines**, the `wasmicon id` line in the capture |
| C5: `monitor --board esp32c5` (no `--elf`) | match, 12,028 lines |
| S3 and P4: default features (`cargo build --release`, so `trace` = RTT), `deploy lcd_demo_rs.wasm --monitor --elf <elf>` | **match, 14,352 lines** on both |
| S3: `deploy --monitor` with no `--elf`, the board running a build not installed here | stopped before flashing: "the RTT trace needs the firmware's ELF ... pass --elf <file>, or flash an installed build with `wasmicon fw flash`; ... `0.1.0/esp32s3/trace` is not installed; run `wasmicon fw install 0.1.0 --board esp32s3`" |

On the C5 build, the RTT control block (`_SEGGER_RTT`) is in the default build and absent with
`trace-uart` and with no default features.

### What this measurement does not say

- `--uart` and a `trace-uart` firmware on hardware: no USB-serial adapter or CH343 port was attached,
  so UART0 could not be read
- A release from GitHub (`fw install` over HTTPS): the files came from a local directory

## 69. The line queue moved to `ports/common`, on the Pico 2 W (2026-12-01)

Question: does `ports/rp2350`'s USB console behave as before once its queue lives in
`ports/common/src/line_queue.rs`?

Firmware: `ports/rp2350` at the commit that moves the queue, trace on. Host: macOS, the CP2102N on
UART0. Guest: verify/usb-console/flood.wat.

| Check | Result |
|---|---|
| `monitor --console` after the run, twice | The banner, 237 test lines, `wasmicon: usb console dropped 163 lines`, the trap reason: the counts of §42 |
| UART0, seven captures (one `deploy --monitor`, three `monitor` with `picotool reboot -f`, three more `deploy --monitor`) | Six: 36,750 B and 800 trace lines. The first lost 99 bytes in the middle (36,651 B, 797 trace lines): one line ends at `[wasm] usb console test` and runs into a trace line |
| `ports/common/tests/line_queue.rs` | 200 simulated rounds and three cases pass on the host |

### What this measurement does not say

- Where the 99 bytes went. The firmware's UART0 writes wait for room, so it is the CP2102N or the
  host; the CP2102N was on a different USB port from §45 (`cu.usbserial-110`). It did not happen
  again in six captures, and none of §45's captures lost bytes

## 70. The ESP ports' USB console beside the RTT trace (2026-12-02)

Question: the ESP ports now write the guest `log` and the firmware's lines to the chip's
USB-Serial-JTAG CDC port (`fifo_console`, never waiting for a host) while the trace goes to RTT through
the same USB device's JTAG side. Do both work on one cable, on every ESP board?

Boards: the ESP32-C5, the Freenove ESP32-S3 (`USB-OTG` port) and the Tab5, each on its own USB only.
Firmware: each port with default features (the RTT trace) at the commit that adds the console.
App: `bench-rs`, which logs 20 lines. For each board: `deploy --monitor --elf <elf>` (RTT), then
`wasmicon monitor --console --port <the same port>` left open while the board was reset over JTAG
(`probe-rs reset`), read for 70 s.

| Board | Trace over RTT | USB console |
|---|---|---|
| ESP32-C5 | match, 12,028 lines | 54 lines: `wasmicon esp32c5`, the identity line, the slot and roles lines, the 20 `[wasm]` lines |
| ESP32-S3 | match, 12,028 lines | 58 lines, the identity line and the 20 `[wasm]` lines |
| ESP32-P4 (Tab5) | match, 12,028 lines | 55 lines, the identity line and the 20 `[wasm]` lines |

So the Tab5's USB-C carries the log (docs/TODO.md §1.3.2 item (6)), and every ESP board can be
developed over its own USB port alone: flashing and resets (espflash), the log and the firmware's lines
(the console), and the trace (RTT). `probe-rs reset` from running firmware restarted it on all three.

### What this measurement does not say

- A console that no host reads while the app logs heavily: the queue (1 KiB) drops whole lines and
  counts them, as on the RP2350 (§42), but that was not run on the ESP boards
- A trap reason over the console

## 71. The ESP USB console after the review of PR #35 (2026-12-02)

Question: the review of PR #35 changed how the ESP ports feed the USB-Serial-JTAG console: one packet
in the FIFO at a time (the next once `SERIAL_IN_EMPTY` is set again), a zero-length packet after a full
one, OUT data dropped, the console polled on every trace line and while the firmware halts, the queue
moved to dram2 (S3, C5) or `.bss` (P4). Does it still carry everything, the trap reason included, and
does an app with no host reading run to the end?

Boards: the ESP32-C5, the Freenove ESP32-S3 and the Tab5, each on its own USB only. Firmware: each port
with default features at `4e9b033`. Guests: `bench-rs` (20 log lines); two throwaway guests, not
committed: `trap` (three log lines, the third 70 B so that it crosses a 64-byte packet, then
`unreachable`) and `flood` (400 numbered log lines of 63 B with no sleep, then `flood done`).

| Run | C5 | S3 | P4 |
|---|---|---|---|
| `deploy --monitor --elf` (RTT), bench-rs | match, 12,028 lines | match | match |
| Console open, board reset over JTAG, bench-rs | every log line through `[wasm] bench done` | same | same |
| `trap` started with `espflash reset`, the console opened 8 s later | the identity line, the slot line, the three log lines and `wasmicon: unreachable [trap]` | same | same |
| `flood` started with `espflash reset`, the console opened 8 s later | lines 000-005, then `dropped 395 lines`: 6 + 395 = 401, `flood done` among the dropped | same | same |

So a trap reason that no host was reading waits in the queue and reaches the console once it opens:
the halt loop keeps polling. With no host, the 1 KiB queue keeps the first lines, drops the rest whole
and counts them, and the app runs to the end.

A first try started the guests with `probe-rs reset` right after `deploy --no-run`: from the download
mode that leaves the chip in it (the ROM printed `waiting for download`), as in §54. `espflash reset`
starts the firmware.

### What this measurement does not say

- OUT data: nothing typed into the console
- A reset with the console's cable in landing in the download mode on other boards (docs/TODO.md §1.3)

## 72. A UART receive path while probe-rs halts the core: FIFO and UHCI DMA (2026-12-02)

Question (docs/guest-uart-proposal.md §5.6, and stage 0 of its §7): while probe-rs halts the core to read
RTT (§66), does a UART receive path keep every byte (a) with the RX FIFO only, read by the CPU, and (b)
with UHCI0 writing into a `DmaRxStreamBuf` ring that the CPU drains? Also: does UHCI close a descriptor
when the line goes idle, does UHCI work on the Tab5's ESP32-P4 v1.0, can the DMA use `dram2` on the S3
and C5, and what baud rates come out.

Boards: the ESP32-C5, the Freenove ESP32-S3 and the Tab5, each on its own USB-Serial-JTAG only.
Firmware: each port with `--features uart-spike` at `d0a3751`, a throwaway spike on the branch
`spike/uart-stage0` (`ports/esp-uart-spike/spike.rs`, not for merging), one build per baud rate. After
the boot lines it runs the experiment instead of the guest:

- **Sender.** UART1 loops back on itself: the UART's CONF0 `loopback` bit, no pins, on the C5 and P4;
  on the S3 that bit delivered nothing (the TX FIFO emptied, the RX FIFO stayed at 0, also with RX tied
  high), so there TX and RX share GPIO21 through the GPIO matrix. UHCI0 sends a 3,840-byte `DmaLoopBuf`
  (one self-linked descriptor) of a byte counter forever, so the line stays busy whatever the core does.
- **Receiver.** It alternates every 15 s between the CPU reading the 128-byte RX FIFO (esp-hal
  `read_buffered`) and UHCI0 writing into a 4 KiB `DmaRxStreamBuf` of 32 descriptors of 128 bytes
  (`chunk_limit` 128, idle and length EOF on) that the CPU drains with `peek` / `consume`. When the
  ring shows nothing for 30 ms the spike cancels and restarts the transfer (a "stall").
- **Report.** One firmware line a second: bytes received, breaks in the counter, RX FIFO overflows,
  stalls, and, as in §66, how many poll-loop intervals passed 200 us and the longest.
- **Memory.** The descriptors and both buffers are one block in `.dram2_uninit` on the S3 (0x3FCDB900)
  and the C5 (0x4084E7C0), and a plain static on the P4 (0x4FF41C40). On the P4 the spike writes the
  cache back over the block before the TX DMA starts: esp-hal 1.2.2's `DmaLoopBuf` writes back neither
  its descriptor nor its data, and without that the DMA sent stale memory (garbage, then nothing).
- **Run.** Started with `espflash reset`, the USB console read for the whole run (`wasmicon monitor
  --console`). After 60 s (two phases of each mode, no probe) `probe-rs attach` (0.32.0) was started at
  the third second of a FIFO phase (run "attach in FIFO") or of a DMA phase (run "attach in DMA"), read
  RTT for 60 windows, and was stopped with SIGINT. The three boards ran at once. Bytes lost are the line
  rate times the window lengths minus the bytes received; the line rate is the median of the FIFO
  windows without a probe (DMA windows count whole descriptors, so a window is off by up to 128 bytes).
  The first window of each phase (the switch) is left out.

The line rate itself: 11,532 B/s at 115200 (+0.10 %) and 92,285-92,309 B/s at 921600 (+0.14 to +0.16 %)
on every chip, the same with and without a probe in every DMA run, so the DMA sender never paused.

Bytes lost per state, both runs of each baud rate together (windows: 72 FIFO and 58 DMA without a
probe, 55 and 55 with probe-rs polling, one attach window of each mode):

| Chip | Baud | Mode | No probe | Probe polling (stops per window, longest) | Attach (core stop) |
|---|---|---|---|---|---|
| S3 | 115200 | FIFO | 0 | 0 (11-12, 1.5-7.9 ms) | 2,990 B (209 ms) |
| S3 | 115200 | DMA | 0 | 0 (11-12, 1.3-2.4 ms) | **0** (210 ms) |
| S3 | 921600 | FIFO | 0 | **10,670 B**, an overflow in all 55 windows (11-12, 1.5-2.7 ms) | 24,858 B (209 ms) |
| S3 | 921600 | DMA | 0 | **0** (11-12, 1.5-2.8 ms) | 21,653 B, 2 stalls (210 ms; 19.4 KB > 4 KiB ring) |
| C5 | 115200 | FIFO | 0 | 0 (no stops) | 751 B (39 ms) |
| C5 | 115200 | DMA | 0 | 0 (no stops) | **0** (30 ms) |
| C5 | 921600 | FIFO | 0 | 0 (no stops) | 4,641 B (25 ms) |
| C5 | 921600 | DMA | 0 | 0 (no stops) | **0** (31 ms) |
| P4 | 115200 | FIFO | 0 | 0 (11-12, 5.6-10.0 ms) | 1,172 B (89 ms) |
| P4 | 115200 | DMA | 0 | 0 (11-12, 6.2-10.0 ms) | **0** (107 ms) |
| P4 | 921600 | FIFO | 0 | **261,466 B** (5.2 %), overflows in all 55 windows (11-12, 6.3-13.6 ms) | 12,518 B (80 ms) |
| P4 | 921600 | DMA | 0 | **9,167 B: 3 stalls**, nothing else (11-12, 4.7-10.4 ms) | 8,980 B, 1 stall (113 ms; 10.4 KB > 4 KiB ring) |

So **the GDMA keeps writing while the core is halted**, on all three chips: the S3's 210 ms attach stop
at 115200 (2.4 KB) and the P4's 107 ms one lost nothing in DMA mode and lost 2,990 B and 1,172 B in FIFO
mode, and at 921600 the S3's polling stops (up to 2.8 ms, past the FIFO's 1.39 ms) cost the FIFO an
overflow every second and the DMA ring nothing. Losses in DMA mode came only where a stop outlasted the
4 KiB ring (S3 and P4 attach at 921600, as docs/guest-uart-proposal.md §5.5 predicts) and from the P4
stalls below. probe-rs's detach stopped the S3 for 209-215 ms and the C5 for 20-35 ms as well.

Answers to docs/guest-uart-proposal.md §5.6:

- **Idle EOF: yes.** Five bytes written by the CPU on an idle line into a running UHCI receive were
  visible (`available_bytes` 5, `peek_until_eof` EOF set) 2.67 ms after the write at 115200, 31.8 ms at
  9600, 0.35 ms at 921600 and 0.33 ms at 1,000,000, on all three chips. At 1200 the 50 ms the spike
  waited was shorter than the five bytes take (42 ms) plus the idle time, so 1200 was not checked.
- **UHCI on the P4 v1.0: works**, with two catches. The `DmaLoopBuf` cache write-back above. And **the
  receive ring stalled 3 times in 55 windows at 921600 while probe-rs polled** (and 3 more times in
  earlier runs of the same setup), never without a probe, never at 115200 and never on the S3 or C5:
  no descriptor came back for 30 ms although the sender ran, and the restart cost about 3 KB each. The
  cause was not found. One explanation that fits: `DmaRxStreamBufView::consume` invalidates the
  descriptor array, edits a descriptor and writes the whole array back; 12-byte descriptors share
  64-byte cache lines, so a halt between the invalidate and the write-back lets the DMA finish a
  neighbour descriptor whose status the write-back then overwrites with the stale one. Unverified.
- **`dram2` and DMA on the S3 and C5: yes**, the whole run (`DmaAlignedMut::new` accepted the
  addresses and the DMA read and wrote there).
- **Baud rates** (FIFO windows, no probe, 14 s each): 1200 gives 120.00 B/s, 9600 gives 960.86 B/s
  (+0.09 %), 115200 +0.10 %, 921600 +0.14 to +0.16 %, 1,000,000 gives 100,095-100,099 B/s (+0.10 %),
  on all three chips, all far inside 2 %. esp-hal refused none of them. As the TX and RX share one
  divider in a loopback, this is the rate the UART sends at, not proof that it reads another device's
  rate.

Further findings:

- **The S3's RX FIFO, read by the CPU, sometimes returns a stale byte**: one byte 128 places old
  (expected n, received n - 128, then n + 1 correct), so the byte count stays right and no overflow is
  flagged. It came right after the loop had paused (the report line, or a probe stop): about once a
  second without a probe, 12 times a second in one 115200 phase with probe-rs polling. Never on the C5
  or P4, never through UHCI. Cause not found (esp-hal 1.2.1 reads the count, then the FIFO register
  byte by byte).
- The FIFO path also loses to the firmware's own output: a 110-byte report line on UART0 at 921600
  (flushed, about 1.2 ms) overflowed the 1.39 ms FIFO every second until the line was shortened.
- In an earlier run, a `cargo build` on the Mac during the probe-polling windows made probe-rs's stops
  much longer: up to 304 ms on the P4 and 57 ms on the S3 (those runs are not in the table). Stop
  lengths depend on the host's load.

### What this measurement does not say

- A sender outside the chip. Both ends were UART1 on the same chip, so a baud mismatch, line noise or
  another device's timing were not tested. That needs a USB-serial adapter streaming into the RX pin
  (docs/guest-uart-proposal.md §7, "External sender"): for example a CP2102N's TX to GPIO18 of the S3, to
  a free pin of the C5, or to a pin on the Tab5's M5-Bus, plus GND. On the Freenove S3 the CH343
  (`USB-UART` port) reaches UART0 RX on GPIO44 only, which is the firmware's UART.
- The receive path inside the port, with the guest's `read` and the trace: the spike only counted
  bytes in a tight loop.
- The cause of the P4 stalls and of the S3 stale FIFO byte; whether a P4 descriptor array with one
  descriptor per cache line stops the stalls.
- Bursts shorter than 128 bytes with gaps longer than the idle time while the CPU is halted (each would
  close its own descriptor, so 32 such bursts fill the ring); only the continuous stream and one
  5-byte burst were run.
- 1200 baud idle EOF, and any rate below 1200 or above 1,000,000.
- RP2350 / RP2040 (the proposal's ring DMA): not part of this run.

## 73. The guest UART loopback on the ESP32-S3, C5 and P4 (2026-12-02)

Question: with stage 3 of docs/guest-uart-proposal.md §7 in place (docs/decisions.md A-19), does
`apps/uart-loopback-rs` on each ESP board give the same trace as the host's loopback mock, at every
baud rate of the "Loopback trace" plan, while probe-rs polls RTT for the whole run?

Setup:

- Boards: the Freenove ESP32-S3 (jumper GPIO17 to GPIO18), the ESP32-C5 (GPIO1 to GPIO0) and the
  Tab5's ESP32-P4 (M5-Bus pins 16 / 15, GPIO6 to GPIO7), each on its own USB-Serial-JTAG only.
- Firmware: each port's default build (`trace` = RTT, docs/decisions.md A-16) at `aa11b54` (the P4,
  S3 and C5 were rebuilt there after the review fixes), flashed with `espflash flash`, started with
  `espflash reset`.
- App: `apps/uart-loopback-rs` at `624a87e` (3,286 B): at 115200 the empty read after `open`
  (`timeout`), a short read that keeps its bytes, an 8 KiB overrun (`io` once, then empty); then for
  9600, 115200, 921600 and 1000000 baud: 1-, 7- and 32-byte messages written, flushed and read back,
  1,024 bytes written in one call and read back as 32 reads of 32 bytes without a flush in between,
  and a final `read(1, 0)` that must be `timeout`.
- Run: `wasmicon deploy <app.wasm> --board <b> --monitor --elf <firmware ELF>` (probe-rs polls RTT from
  the reset to the end), then `wasmicon trace diff` against `wasmicon run --trace` of the same wasm.

Results:

| Board | Runs | `trace diff` against the host | `! dropped` |
|---|---|---|---|
| ESP32-S3 | 2 | match: 418 lines, both | none |
| ESP32-C5 | 2 | match: 418 lines, both | none |
| ESP32-P4 | 4 | match: 418 lines, every run | none |

An earlier app at `aa11b54` (115200 only, 74 lines) also matched on the three boards, before and after
the review fixes. Every board logged `<baud> baud: match` for the four rates, so the 1,024-byte write
at 9600 (about 1.07 s blocked in `write`) never overran the ring, and the P4 stall watchdog
(`uart_rx::StallWatch`) never gave a false `io`, including the idle reads and 9600 baud.

What this does not say:

- (a) of the "Probe stops" plan, a `trace-uart` build with no probe: no UART0 bridge was connected.
- (c), probe-rs attaching in the middle of the 1,024-byte transfer: not run. Stage 0 (§72) measured
  attach stops of 107-210 ms, which the ring covers at 115200 and not at 921600.
- The external sender: no USB-serial adapter on UART1 RX. So no continuous stream during a probe stop,
  and the P4 ring stall of §72 (seen at 921600 with a continuous stream under polling) was not
  provoked; the watchdog's recovery is untested on hardware.
- The RP2350 (no debug probe here); its port builds only.

## 74. The guest UART loopback on the RP2350 (2026-12-04)

Question: does `apps/uart-loopback-rs` on the Pico 2 W give the same trace as the host's loopback
mock, as on the ESP boards (§73)?

Setup:

- Board: the Pico 2 W, with a jumper from GP8 (UART1 TX, header pin 11) to GP9 (UART1 RX, pin 12).
  A Raspberry Pi Debug Probe's UART reads UART0 (its TX to GP1, its RX to GP0, GND), where the
  RP2350 port writes the trace. Its SWD side was not used: probe-rs 0.32 refuses the probe's
  firmware (older than 2.2.0), so no core was halted during these runs.
- Firmware: `ports/rp2350` default build (trace on UART0) at `7c11eca` (the stage-4 code is
  unchanged since `aa11b54`), written with `picotool load -u -v -x -t elf`.
- App: `apps/uart-loopback-rs` at `624a87e`, the same wasm as §73.
- Run: `wasmicon deploy <app.wasm> --board rp2350 --port <Debug Probe UART> --monitor`, then
  `wasmicon trace diff` against `wasmicon run --trace`.

Results:

| Board | Runs | `trace diff` against the host | `! dropped` |
|---|---|---|---|
| RP2350 (Pico 2 W) | 3 | match: 418 lines, every run | none |

Every run logged `<baud> baud: match` at 9600, 115200, 921600 and 1000000. The 8 KiB overrun gave
`io` once, the 1,024-byte transfers read back whole, and the read after the overrun was empty. So the
DMA channel, paced by UART1's RX DREQ, writes every byte into the ring, the lap count of
`Rx::observe` reports the overrun, and the restart leaves the ring empty.

The first run gave `timeout` for every read and no overrun: a throwaway GPIO app driving GP8 and
reading GP9 (and the reverse) read low throughout, while each pin with only its pull-up read high,
so the jumper was not on GP8-GP9. After it was moved, the GPIO app read the driven levels and the
three runs above followed.

What this does not say:

- Probe stops: no core halt while receiving (needs the Debug Probe firmware update), so whether the
  RP2350's DMA keeps writing while the core is halted is not measured.
- The external sender, as in §73.

## 75. The RP2350 guest UART receives while the core is halted (2026-12-04)

Question: does the RP2350 port's receive DMA (docs/guest-uart-proposal.md §5.3) keep writing the ring
while a debug probe holds the core halted, and does the ring's 4 KiB bound hold: every byte kept up
to 4,096 unread bytes, `io` once beyond (docs/decisions.md A-19)?

Setup:

- Board: the Pico 2 W with no GP8-GP9 jumper. A Raspberry Pi Debug Probe, updated to debugprobe
  v2.3.1 (probe-rs 0.32 refuses firmware older than 2.2.0), on the SWD header; its UART TX on GP9
  (UART1 RX), its UART RX on GP0 (the trace on UART0), GND. Its UART runs at 921600, so it reads the
  trace and is the external sender at the same rate.
- Firmware: `ports/rp2350` default build (trace on UART0) at `9489b5b`, written with picotool.
- App: a throwaway measurement guest, not in the tree. It opens UART1 at 921600, then six rounds: log
  `ready <k>`, `time.sleep-ms(12000)`, then 32-byte reads with a 200 ms timeout until one times out,
  counting the bytes, the bytes equal to `i % 251`, and each `io`; it logs one line per round.
- Driver on the Mac: on each `ready <k>`, `probe-rs debug --chip RP235x` (under a pty), `break` to halt
  the core, wait until the REPL reports `Core halted`, write the round's bytes (`i % 251`) to the
  Debug Probe's UART and drain it, `c` to resume 300 ms after the write began, `quit`. The longest
  round's line time is 67 ms, so every byte arrived while the core was halted.

Results:

| Round | Bytes sent during the halt | Guest read | Pattern | `io` |
|---|---|---|---|---|
| 0 | 1,024 | 1,024 | all good | 0 |
| 1 | 2,048 | 2,048 | all good | 0 |
| 2 | 3,072 | 3,072 | all good | 0 |
| 3 | 4,096 | 4,096 | all good | 0 |
| 4 | 4,608 | 0 | - | 1 |
| 5 | 6,144 | 0 | - | 1 |

The DMA channel kept writing the ring through every 300 ms halt: up to exactly the ring's 4,096 bytes
every byte was kept in order. Past it, `Rx::observe`'s lap count reported `io` once, the ring
restarted empty, and the next read timed out, which matches the host mock's 4096-byte bound. An
earlier run of the same rounds without waiting for the halt confirmation gave the same counts.

An attempt in between lost the capture's first lines: a `wasmicon deploy --monitor` left over from an
earlier attempt still had the same serial port open and took part of the bytes. The table is from a
run with no other process on the port.

What this does not say:

- A continuous stream through halts and guest reads (the guest slept through each transfer here), and
  rates other than 921600, where the Debug Probe's UART must also carry the trace.
- How long the probe's own attach halts the RP2350; here the halt length was chosen.


## 76. The ESP guest UART after the third review of PR #37 (2026-12-05)

Question: with the ring of 130 descriptors of 32 bytes and the UHCI idle threshold of about 2 ms
(`uart_rx::rx_idle_bits`, docs/abi-spec.md §7), does `apps/uart-loopback-rs` still match the host,
and does a short reply become readable within the bound of docs/abi-spec.md §7 at 1200 and 9600 baud?

Setup:

- Boards: the Freenove ESP32-S3 (jumper GPIO17 to GPIO18), the ESP32-C5 (GPIO1 to GPIO0) and the
  Tab5's ESP32-P4 (GPIO6 to GPIO7), each on its own USB-Serial-JTAG.
- Firmware: each port built with `--features trace` on feat/notrace-default, whose UART code is
  that of `1533b9f` (there `trace` is the default build): the S3 and P4 at `63be7d8`, the C5 at
  `6af5c30`. Flashed with `espflash flash`, started with `espflash reset`.
- Loopback: `apps/uart-loopback-rs` (3,286 B) with `wasmicon deploy --monitor --elf`, then
  `wasmicon trace diff` against `wasmicon run --trace` of the same wasm.
- Visibility: a throwaway guest, not in the tree. At 1200, 9600 and 115200 baud, five times each for
  1 and 8 bytes: write distinct bytes, `flush`, then `read(len, 1000)`, timing the read with
  `time.now-us`; each read is checked against what was written, and a `read(1, 0)` after it must
  time out (no extra byte). Run under probe-rs RTT polling, and on the P4 once with no probe.

Loopback results:

| Board | Runs | `trace diff` against the host | `! dropped` |
|---|---|---|---|
| ESP32-S3 | 2 | match: 418 lines, both | none |
| ESP32-C5 | 2 | match: 418 lines, both | none |
| ESP32-P4 | 3 | match: 418 lines, every run | none |

So the 2 ms threshold never closed a descriptor between back-to-back bytes often enough to run the
1,024-byte transfer out of descriptors, at any of the four rates.

Visibility results (time from the end of `flush` to the read's return, typical value):

| Baud | Bound of docs/abi-spec.md §7 (24 bits) | ESP32-S3 | ESP32-C5 | ESP32-P4 |
|---|---|---|---|---|
| 1200 | 20 ms | 19.5-20.0 ms | 19.7-19.9 ms (see below) | 19.7 ms (see below) |
| 9600 | 2.5 ms | 2.4-2.5 ms | 2.5-2.7 ms | 2.5 ms |
| 115200 | 2 ms (the 2 ms floor) | 2.0-2.1 ms | 2.1-2.2 ms | 2.0 ms |

The C5's reads end up to 0.2 ms past the bound, the time between the byte becoming visible and the
read returning: the `Hal` loop sleeps up to 100 us between tries, and `time.now-us` is read after the
call returns.

Every read returned the bytes written, in order, and no read found an extra byte. Two departures:

- On the S3, one read of 60 at 1200 baud in the first run took 213 ms, close to the old 256-bit
  threshold at 1200 baud. It was the probe's attach stop instead. The guest was changed to log
  `time.now-us` on each line and to end with 200 more 1-byte reads at 1200 baud. Under
  `deploy --monitor`, two runs of four had one read of 215 and 222 ms, both at 308 ms after the app
  started, where probe-rs attaches after the reset (§72 measured attach stops of 107-210 ms). The
  other slow reads under polling were at most 26 ms. On the notrace build with no probe, three runs
  (690 reads at 1200 baud) never took longer than 19.7 ms.
- On the P4 and the C5 at 1200 baud, after the first 1-byte read of a run, the next four 1-byte
  reads returned within 0.2 ms of the `flush`, with the right byte, in every run; never on the S3.
  On the P4 the same happened with no probe attached. The
  8-byte reads after them took the usual 19.7 ms. A read sooner than the bound breaks nothing; why
  the P4 hands the byte over early is not known.

Reads slower than the bound under polling (up to 7.6 ms at 9600 and 115200, 28 ms at 1200 on the
P4) came with a `flush` that also took longer than its line time, so the core was stopped; with no
probe the P4's reads were steady.

Attach mid-transfer, (c) of the "Probe stops" plan of docs/guest-uart-proposal.md §7: the trace
build ran `apps/uart-loopback-rs` from `espflash reset` with no probe, the USB console read the
log, and `probe-rs attach` started 0.6, 1.0, 1.4, 1.8 and 2.2 s after the reset, one run each. By
the line times, these spread the attach stop over the edge cases and the 9600 baud part, whose
1,024-byte transfer takes from about 1.1 to 2.2 s. On the S3, C5 and P4 every run logged all nine
verdicts as they should be (`match` at the four rates). A loopback is a weak form of this test:
the core sends the bytes too, so an attach stop also stops the sender once its 128-byte TX FIFO
is empty.

What this does not say:

- The continuous external stream, and the P4 stall hypothesis of docs/TODO.md §4.

## 77. A continuous external stream into the ESP32-P4's guest UART (2026-12-05)

Question (the external sender of docs/guest-uart-proposal.md §7): with another device sending without
a pause, does the guest read every byte, and are the losses it cannot avoid reported as `io`, with
and without probe-rs polling RTT? And how often does the P4's stall watchdog fire?

Setup:

- Board: the Tab5's ESP32-P4, the GPIO6-GPIO7 jumper removed. A CP2102N (3.3 V logic) on the Mac:
  its TX on M5-Bus pin 15 (GPIO7, UART1 RX), GND on M5-Bus GND.
- Sender: a Python script (pyserial) writing `i % 251` at 921600 baud without a pause: 7.39 MB in
  80 s, about 92.4 KB/s, the line rate.
- Guest: a throwaway app, not in the tree. It opens UART1 at 921600, reads 32 bytes at a time with
  a 100 ms timeout for 60 s, checks the counter, and logs one line every 5 s.
- Firmware: the P4 port at `8f96d0a` (feat/notrace-default), and throwaway builds of it on the branch
  `spike/uart-stream` (not for merging). These log the cause of each `io` and the time spent in and
  between `uart_take`. Their trace builds also leave the call lines of `uart` and `time` out of the
  trace, but not the lines that report what each call returned (result 5).
- Run: the sender started, then `espflash reset` with the USB console read (no probe), or
  `wasmicon monitor --board esp32p4 --elf` (probe-rs polls RTT for the whole run).

Results:

1. **A guest that checks every byte reads about 35 KB/s**, so the ring overflows about every 73 ms.
   Each loss came back as one `io` (cause: the RX FIFO overflow), with no gap in the bytes
   delivered.
   - The time is the guest's, not the receive path's. `uart_take` took 15 us a call, and 720 us
     passed between two calls.
   - A loop of 200,000 additions took 1.85 s on the P4 (1.12 s on the S3, 1.54 s on the C5), the
     interpreter's known speed: §54 measured 7.0 s for 1,000,000 iterations of `bench-rs`'s
     `loop` on the S3.
   - One host call cost 16.5 us on the P4 (`time.now-us`), and a `read` that does not wait 30.3 us.
   - `--jit` changed nothing: these builds have no `jit` feature.
   - 128-byte descriptors gave the same rate.
2. **A guest that checks only the first and last byte of each read reads at the line rate, 91.7
   KB/s, and found duplicated bytes no `io` reported.** The cause is a bug in esp-hal 1.2.2.
   - **What happened:** once per lap of the ring (21.8 times a second), four reads returned the
     same 32 bytes, then the counter jumped 96. Seen with 128-byte descriptors.
   - **Cause:** `DmaRxStreamBufView::peek` in esp-hal 1.2.2 ignores the read offset inside the
     ring's last descriptor. A `pop` that ends in the middle of that descriptor gives its first
     bytes again at the next `pop`. esp-hal's main branch computes that slice with the offset
     (`offset_in_buffer`); 1.2.2 does not.
   - **Counts:** 2,636 breaks in 60 s with 32-byte descriptors, 6,550 with 128-byte ones.
   - **Why §73 and §76 missed it:** the loopback app's reads never stopped in the middle of the
     last descriptor.
3. **The fix:** `ports/esp-common/uart1.rs` now consumes the ring a whole descriptor at a time, into
   a 63-byte stage that `take` hands bytes out from, so the read offset stays 0 and that path of
   `peek` is never taken.
   - **Results:** the P4's default build of `feat/guest-uart` with the fix read the stream for 60 s
     with no break. The one `io` came at 1 ms, from the stream that was already running when the
     port opened.
   - **New part of the loopback app:** 140 two-byte messages, each read back one byte at a time,
     so that one is read from the middle of the last descriptor.
     - Without the fix it fails on the S3 and the C5 (`wrap: wrong byte`).
     - With the fix both match the host: 1,544 lines, two runs each, no `! dropped`.
     - The RP2350, which has its own ring and never had this bug, matches too: 1,544 lines in
       three runs. This was its default build at `2104cc2`, with the GP8-GP9 jumper back and the
       trace on UART0 through the Debug Probe.
     - The P4, with its jumper back, matches as well: 1,544 lines in three runs, no `! dropped`.
       This was its default build of this branch with the fix (`1b78ce5`).
4. **The P4's stall watchdog fired without a probe**, unlike in §72, where it fired only while the
   probe polled. Counts by run with 32-byte descriptors:
   - 6 and 11 times in two 60 s runs of the throwaway notrace build, before the fix
   - 6 times after the fix
   - 0 times in the default build with the fix
   - With 128-byte descriptors: 0 and 1 times.

   Each stall came back as one `io`, and its bytes were lost. More stalls with 32-byte descriptors,
   which close four times as often, fit the false-sharing hypothesis of docs/TODO.md §4.

   Follow-up, with throwaway builds of esp-hal 1.2.2's `DmaRxStreamBufView::consume`:
   - **The race happens.** One build checked, before each write-back, every descriptor `consume`
     had not edited: did its cached copy differ from memory (read through the uncached alias,
     address + 0x4000_0000)? A difference is a descriptor the DMA closed after the invalidate,
     which the write-back would undo. The check also widens that window. Three 60 s runs gave 90,
     91 and 88 stalls, and the check found the difference about 60 times in each run.
   - **Writing only the edited fields, uncached, ends the stalls.** Another build wrote the
     descriptor it returns, and its predecessor's `next`, through the uncached alias, and
     invalidated instead of writing back. It gave 0 stalls in eight 60 s runs.
   - **But that build is not a fix as written.** In four of the eight runs, the guest read wrong
     bytes early, with no `io` (in its first 0.4 s, and in one run within its first 10 s): from some point inside a read, older bytes of the
     stream (the same values in different runs, so likely left in RAM from an earlier run). After
     that the runs were clean for the rest of the minute. Why is not known.
   - **The default builds hardly see it.** The P4's default build of this branch (trace on, no
     probe) and the notrace build of `feat/notrace-default` (`ee9b713`) read five 60 s runs each
     with no break and no `io` past the start. One notrace run had two `io` at 0 and 1 ms, from
     the stream that was already running when the port opened. The throwaway builds stalled more
     because their instrumentation lengthens `consume`.
   - **Moving to esp-hal's main branch would not fix it.** As of 2026-12-05, its `consume` still
     invalidates the whole array, edits it and writes the whole array back. Its fix for receive
     buffers that share a cache line (esp-hal #6728) is about the data buffers of one-shot
     transfers, not about these descriptors.
5. **With probe-rs polling RTT, the guest read only 9-10 KB/s**, with about 16 `io` a second, all of
   them RX FIFO overflows. The same held with 32- and 128-byte descriptors. No byte was lost
   without an `io`.

   **Cause: the trace, not the DMA.** The throwaway trace builds left the call lines of `uart` out
   of the trace, but every `read` still wrote the line of its result, with its 32 bytes in hex
   (`< 0 [len=32 data=0x...]`, about 90 bytes). While a debugger is attached, a trace line waits
   for room in the RTT buffer (docs/abi-spec.md §9), so the guest ran at the rate probe-rs drained
   RTT. A 72 s capture held 1.4 MB, about 17,000 of those lines.
   - At each `io`, the ring held 3,989 bytes on average (of 4,160), and a `take` after a pause of
     more than 2 ms found it almost full 1,006 and 747 times in the two 60 s runs, about once per
     `io`. The guest paused more than 5 ms
     3,586 times in 60 s, and 1 to 2.7 ms passed between two `take`s on average. So the ring was
     full, not empty: the guest stopped draining it.
   - The earlier reading of 18 us between `take`s came from calls that found no data.
   - A trace build that writes no trace line at all, under the same polling: 2 and 3 `io` in two
     60 s runs, and 52 us between `take`s.
   - At 115200 baud the same build still lost bytes (21 and 27 `io` a minute). A slow stream does
     not avoid it: what matters is how much trace each read writes.
   - So it is the cost of a lossless trace, not a fault of the receive path. With trace off by
     default (`feat/notrace-default`), a normal build does not pay it.

The RP2350, the same guest on the Pico 2 W:
- **Setup:** the GP8-GP9 jumper removed, and the Raspberry Pi Debug Probe's UART TX on GP9 sent the
  same counter at 921600 baud. The probe sends 86.5 KB/s (7.35 MB in 85 s).
- **Firmware:** the default (notrace) build of `ports/rp2350` at `7a55132`, which has the same UART
  code as this branch. The log was read on the USB console.
- **Without stops:** 5.19 MB in 60 s, all the probe sent, with no break. Two `io` at 0 and 1 ms
  came from the stream that was already running when the port opened.
- **With stops:** in a second run, `probe-rs debug` halted the core eight times: five `break`s with
  `c` sent 30 ms later, then three with `c` 300 ms later.
  - Every 300 ms halt (about 26 KB arriving, over the 4 KiB ring) gave one `io`.
  - Two of the five short halts gave one `io` each. The REPL's own latency makes those halts longer
    than 30 ms; how much longer was not measured.
  - Attaching and detaching probe-rs gave one `io` each.
  - No break in the counter: every loss was reported.

What this does not say:

- The S3 and the C5 with an external sender, and under polling.
- Why the uncached-write build of `consume` read stale bytes early in some runs, and so how best to
  remove the descriptor race on the P4 (descriptors on their own cache lines, or uncached ones).
  Answered in §80: the stale bytes came from the sender's first seconds, and the old firmware
  shows them too.

## 78. The notrace firmware default on hardware (2026-12-05)

Question: with the firmware built without the trace by default (docs/decisions.md A-20), does an app
run and log on the USB console, and does `wasmicon deploy --monitor` stop before it writes anything
when the firmware sends no trace?

Setup:

- Boards: the Freenove ESP32-S3, the ESP32-C5 and the Tab5's ESP32-P4, each on its own
  USB-Serial-JTAG, with the UART jumpers of §76; the Pico 2 W below.
- Firmware: each port's default build, the S3 and P4 at `63be7d8` and the C5 at `6af5c30` (the
  identity line's `git=`; the port code is the same in both), flashed with `espflash flash`. No ELF
  has `_SEGGER_RTT`.
- App: `apps/uart-loopback-rs`, written with `wasmicon deploy` (no `--monitor`), read with
  `wasmicon monitor --console`.

Results:

| Check | ESP32-S3 | ESP32-C5 | ESP32-P4 |
|---|---|---|---|
| Identity line on the USB console | `trace=off` | `trace=off` | `trace=off` |
| `uart-loopback-rs`, log on the USB console | all eleven lines, `match` at the four rates | the same | the same |
| `deploy --monitor --elf <notrace ELF>` | refused in 0.02 s, before espflash runs: no RTT control block, with the `fw install --variant trace` and `--features trace` fixes | the same | not run (same code path) |
| `deploy --monitor` with no `--elf` | the build ID read names `0.1.0/esp32s3/notrace`; refused with the same fixes; nothing written | the same, `esp32c5` | the same, `esp32p4` |

The build ID read stops the chip in its bootloader (`espflash read-flash --after no-reset`). Before
this test, a refusal then only printed "press RST to run it", and the S3 stayed in its bootloader.
`board_elf` in `tools/wasmicon-cli/src/monitor.rs` now runs `espflash reset` when no ELF comes of the
read; after that change the three boards ran their app again right after the refusal (seen on the USB
console: the identity line and the app's log).

The Pico 2 W:
- **Firmware:** the default build of `ports/rp2350` at `7a55132`, written with picotool. The
  identity line says `trace=off` on its USB console and on UART0.
- **Wiring:** UART0 was read through the Raspberry Pi Debug Probe (its RX on GP0).
- **Result:** `wasmicon deploy --board rp2350 --monitor` wrote `apps/uart-loopback-rs`, restarted
  the board, and stopped at the identity line (227 B, `stopped at the identity line`), naming the
  same fixes and `wasmicon monitor --console`. It exited with status 1.
- **A wrong turn on the way:** the first attempt read only noise. The probe's RX was on GP8
  (UART1 TX, the guest's 115200 output) instead of GP0.

`--elf` after the review of PR #38 (2026-12-06):
- **Change:** the build ID is now read with `--elf` too (`board_elf` in
  `tools/wasmicon-cli/src/monitor.rs`).
- **Board:** the Tab5's ESP32-P4, on its USB-Serial-JTAG.
- **Firmware:** the default and `--features trace` builds of `ports/esp32p4` at `74bdb88`.
- **Trace ELF:** the `--features trace` ELF, passed as `--elf`.
- **App:** `apps/blink-rs`.

| Firmware on the board | Command | Result |
|---|---|---|
| default (`notrace`) | `monitor --board esp32p4 --elf <trace ELF>` | the read names `0.1.0/esp32p4/notrace`; refused with the `--features trace` and `fw install --variant trace` fixes after `espflash reset`, in 2.5 s, before probe-rs starts; exit status 1 |
| default (`notrace`) | `deploy --monitor --elf <trace ELF>` | the same refusal after the write plan is printed; no `espflash write-bin` runs; exit status 1 |
| `trace` | `deploy --monitor --elf <trace ELF>` | the read names `0.1.0/esp32p4/trace`; both slots written; the RTT capture shows `trace=on` and the app's host calls |
| `trace` | `monitor --board esp32p4 --elf <trace ELF>` | the same capture, with no write |

What this does not say:

- A speed comparison of the trace and notrace builds.

## 79. Resetting the Waveshare ESP32-S3-Touch-LCD-2 over its native USB (2026-11-30)

Question: does a reset from `espflash` over the board's only USB (USB-Serial-JTAG) leave the chip
in download mode, as docs/TODO.md §1.3.3 item (4) recorded on 2026-11-16?

Board: the Touch-LCD-2 of §41, running the DOOM port's app at the start. espflash 4.5.0, macOS. The
owner watched the panel after each step; that is the record of which mode the chip was in.

| Step | Panel |
|---|---|
| `espflash reset --before usb-reset --after hard-reset` | DOOM started again from the beginning |
| `espflash reset --before default-reset --after hard-reset` | DOOM started again from the beginning |
| The port opened and closed with no espflash (perl `open`, 3 s) | DOOM kept running |
| `espflash board-info --before no-reset` (no answer from a running app; stopped) | DOOM kept running |
| `wasmicon deploy` of `apps/display-demo-rs` with an `[board.esp32s3-lcd2.display]` entry (`st7789`, cs 45, dc 42, bl 1, rotation 90) | display-demo-rs started without a button |

**Result: not reproduced.** Every reset started the app.

What went wrong on the way: an `espflash` stopped by a signal stayed inside the USB driver (process
state `U`, later `E`) and kept the port. Every `espflash` after it hung on `Connecting...` until the
cable was replugged; one such hang looked like the board refusing the default reset sequence.

### What this measurement does not say

- Why four `espflash reset` runs earlier the same day were followed by a bootloader that answered
  `board-info --before no-reset` (read as download mode). Those runs were not checked against the
  panel
- The ROM's own boot line after a reset; it was not read this time, so the `rst:0x15 ... boot:0x0`
  of 2026-11-16 is neither confirmed nor explained
- The board was left with display-demo-rs in the app slot; the DOOM app is gone from it, its WAD in
  the assets slot is kept

## 80. The port's own receive ring on the ESP32-P4 (2026-12-06)

Question: with `ports/esp-common/uart1.rs` on its own ring (`RxRing`) instead of esp-hal 1.2.2's
`DmaRxStreamBuf`, does the P4 read a continuous stream with no stall and no wrong byte? And where
did the stale bytes of §77's uncached-write build come from?

The change:
- The ring is the port's own `DmaRxBuffer`.
- The CPU reaches its descriptors and data only through the P4's uncached alias (address +
  0x4000_0000; `Chip::UNCACHED`, 0 on the S3 and C5), with volatile accesses.
- It writes only the words it changes: an empty descriptor's flags and `next`, then the `next` of
  the descriptor before it.
- The only write-back is the one at boot, after the ring is zeroed. No cache line of the ring is
  dirty after that, so no write-back can undo a descriptor the DMA closed (§77 result 4).

Setup:

- **Board:** the Tab5's ESP32-P4, its USB-Serial-JTAG on the Mac, no probe attached.
- **Wiring:** a CP2102N's TX on M5-Bus pin 15 (GPIO7, the guest UART's RX); the GPIO6-GPIO7 jumper
  off.
- **Firmware:** the default (`notrace`) build of `ports/esp32p4` with this change. A throwaway build
  also waited 20 us before handing each descriptor back and 20 us after, to widen the window.
- **App:** the throwaway guest of §77. It reads 32 bytes at a time at 921600 baud and checks the
  `i % 251` sequence; a `break` is a read whose bytes do not follow on, or that skips inside.
- **Sender:** pyserial at 921600 on the Mac, writing the sequence without a pause.

Results:

1. **The stale bytes came from the sender's first seconds.** In §77 the board started 8 s after
   the sender, as it did in the first runs here:

   | Firmware | Runs | Runs with breaks |
   |---|---|---|
   | this change, default | 10 × 60 s | 2 |
   | this change, widened | 5 × 60 s | 3 |
   | `DmaRxStreamBuf` (the default build of `feat/notrace-default`) | 6 × 20 s | 1 (313 breaks) |

   - **Same pattern on every firmware:** the breaks started within the first 25 ms, came every 10
     to 15 ms, and stopped within about 10 s.
   - **Not in the ring:** a throwaway build checked, in the firmware, that each descriptor's first
     byte follows the previous descriptor's last. In a run where the guest counted 97 breaks, the
     firmware found none, and the guest counted no byte lost between its reads: the jumps lay
     inside the stream as it arrived.
   - **Gone when the sender has warmed up:** with the board started 20 s after the sender, no run
     of any build had a break (8 × 20 s default, 6 × 20 s widened, and the runs of result 2).

   So §77's "the uncached-write build read wrong bytes early" was this, not that build.

2. **No stall and no break with the stream warmed up** (20 s before the board starts):

   | Firmware | Runs | Breaks | `io` after the first 2 ms |
   |---|---|---|---|
   | this change, default | 10 × 60 s | 0 | 0 |
   | this change, widened | 5 × 60 s | 0 | 0 |

   - **The `io` in the first 2 ms:** each run had 0 to 2, from the stream that was already running
     when the guest opened the port, as in §77. The stall watchdog never fired after that.
   - **For comparison:** §77's build that widened esp-hal's window stalled 88 to 91 times a minute.
     Its widening was not the same as this one: that build read every descriptor uncached before
     each write-back, while this one only waits.
   - **Short runs:** six runs read 18 to 21% fewer bytes. In each, the guest saw no byte for its
     first 10 to 13 s and then the full rate, and the sender wrote 7.6 to 7.7 MB in its 92 s
     against 8.3 to 8.5 MB in the other runs. The sender paused; there was no `io` and no break.

The loopback on this ring (same day, once the S3 and C5 were back on USB and the P4's jumper was
back): each port built with `--features trace` at `08a6a60`, flashed with `espflash flash` and
started with `espflash reset`, jumpers as in §76 (S3 GPIO17 to GPIO18, C5 GPIO1 to GPIO0, P4 GPIO6
to GPIO7, with the CP2102N's TX taken off M5-Bus pin 15). `apps/uart-loopback-rs` (with the
ring-wrap part of §77) ran with `wasmicon deploy --monitor --elf`, under probe-rs RTT polling, and
`wasmicon trace diff` compared each capture with `wasmicon run --trace` of the same wasm:

| Board | Runs | `trace diff` against the host | `! dropped` |
|---|---|---|---|
| ESP32-S3 | 2 | match: 1,544 lines, both | none |
| ESP32-C5 | 2 | match: 1,544 lines, both | none |
| ESP32-P4 | 3 | match: 1,544 lines, every run | none |

The S3 and C5 with an external sender (same day): the CP2102N's TX on the guest UART's RX (S3
GPIO18, C5 GPIO0) and GND, loopback jumpers off, the same `i % 251` stream at 921600 and the same
guest as above, the board started 20 s after the sender. The S3 ran the default build at
`8d028cb`. The C5 ran a throwaway build of it that also counts, in `RingView::pop`, the breaks in
the ring's own bytes: inside one descriptor, and between one descriptor and the next. The probe
reads the counters after each run (the read stops the core, which can add one break between
descriptors at the very end).

| Board | Runs of 60 s | Runs without a break | Runs with breaks |
|---|---|---|---|
| ESP32-S3 | 10 | 8 | 2: 383 breaks (589 bytes lost) and 25 breaks (none lost) |
| ESP32-C5 | 10 | 9 | 1: 181 breaks, none lost |

- **Where the breaks were:** in every such run, only in the first 0.5 s after the guest opened the
  port (one S3 run: the first 10 s), then none to the end of the run, at the full rate.
- **The C5's run with breaks:** the ring counted 181 breaks inside descriptors, the guest's count,
  and none between descriptors. The C5 has no data cache in front of this RAM, so the bytes the
  guest read are the bytes the DMA wrote: the stream was already broken when it reached the UART.
- **The S3:** 12 more runs of 20 s with the counting build had no break, in the guest or in the
  ring, so the S3's two runs are not checked the same way. They look like the C5's run.
- **When it happened:** every run with breaks came right after a run in which the guest saw no
  byte for its first 10 to 16 s (the sender's pause above); one such run on the C5 was clean. So
  the sender's start, or what is left of the run before, is the likely source, as in the P4 runs.
- **Short runs:** four runs on each board read 4.0 to 4.6 MB instead of 5.5 MB, the sender's
  pause; there was no break and no `io` in them.

After the review of PR #39 (same day): the ring grew from 130 to 160 descriptors, since a burst
that ends partway through a descriptor leaves it partly filled, and 32 such bursts of 4096 bytes in
all need up to 159 (`uart_rx::RING_DESCS`; 130 met the 4096 bytes and the 32 bursts only one at a
time). The stall watch counts descriptors instead of bytes; the CPU reads the ring's bytes a word
at a time and orders its accesses with `fence iorw, iorw` on RISC-V; `Uart1::new` refuses a ring
outside the P4's uncached alias. Checked on the C5 (default build, the CP2102N's TX on GPIO0):

| Run | Result |
|---|---|
| A throwaway build that counts closed descriptors by length; 100 rounds of bursts of 32, 64 and 5 bytes, 50 ms apart | 399 descriptors: 300 full, 99 partly filled, **none empty**. UHCI closes no empty descriptor after one that filled up, so the ring needs no room for those |
| 31 bursts of 129 bytes (5 descriptors each, 155 in all, 3,999 bytes), 60 ms apart, while the guest does not read; then it reads them all and checks every byte | the ring of 130: `io`, nothing kept, both of 2 runs. The ring of 160: **all 3,999 bytes, in order**, all of 3 runs |
| The stream of above, 5 runs of 60 s | 4 runs with no break; 1 with 395 breaks (181 bytes lost) in its first 0.5 s and none after 10 s, right after a run in which the sender paused for 16 s, as in the runs above. This build does not count the ring's own bytes, so that run is not checked in the ring |

The loopback with 160 descriptors (same day, after the merge of PR #39): each port built with
`--features trace` at `8cb0364`, jumpers as in §76 (S3 GPIO17 to GPIO18, P4 GPIO6 to GPIO7), the
same capture and comparison as the loopback above:

| Board | Runs | `trace diff` against the host | `! dropped` |
|---|---|---|---|
| ESP32-S3 | 2 | match: 1,544 lines, both | none |
| ESP32-P4 | 3 | match: 1,544 lines, every run | none |

The held bursts on the S3 and the P4 (same day): the 31 bursts of 129 bytes of the table above,
the CP2102N's TX on the guest UART's RX (S3 GPIO18, P4 M5-Bus pin 15) with the jumpers off, default
builds:

| Board | 130 descriptors (PR #39 before its review) | 160 descriptors (`8cb0364`) |
|---|---|---|
| ESP32-S3 | `io`, nothing kept, both of 2 runs | all 3,999 bytes, in order, all of 3 runs |
| ESP32-P4 | `io`, nothing kept, both of 2 runs | all 3,999 bytes, in order, all of 3 runs |

What this does not say:

- Why the CP2102N's stream jumps in its first seconds, and why after a run in which it paused.
- The stream on the S3 and the P4 with 160 descriptors (the C5 ran it).

## 81. `wasmicon:hal/console` on the ESP32-S3, C5, P4 and the RP2350 (2026-12-06)

Question: stages 0 and 5 of docs/console-proposal.md §9 on the boards on the Mac. Does a full
console input buffer hold the PC back without losing bytes? Does opening the port like a plain
terminal reset an ESP chip? Does `apps/console-echo-rs` answer what is typed, and does its trace
match a host run fed the board's reads?

Setup:

- **Boards:**
  - the Freenove ESP32-S3 on its native USB
  - the Tab5's ESP32-P4 on its USB-C
  - the ESP32-C5 kit on its `USB` port
  - a Pico 2 W on its USB, its UART0 TX (GP0) on the Raspberry Pi Debug Probe's UART
  - nothing else on their pins
- **Firmware:** the ports of `feat/console` built with `trace`.
  - ESP32-S3 / P4: 60714e7; ESP32-C5 / RP2350: 34a5081, the same port code.
  - The ESP chips trace over RTT, flashed with `espflash flash`, with the ELF passed to probe-rs
    with `--elf`.
  - The RP2350 traces on UART0, flashed with `picotool load -u -v -x -t elf`.
- **PC side:** pyserial 3.5 on macOS.

Results:

1. **A full input buffer holds the PC back, and nothing is lost.**
   - **Guest:** a throwaway guest waits for a start byte and says `ready`. It then sleeps 5 s
     without reading, reads in 32-byte reads (1-byte reads for the tail) until 3 s of silence,
     and echoes every read.
   - **PC side:** the PC sends a sequence of 4 KiB and of 16 KiB right after `ready`.

   | Board | Bytes | Echoed equal | PC's send finished after `ready` |
   |---|---|---|---|
   | ESP32-S3 | 4,096 | yes | 4.85 s |
   | ESP32-S3 | 16,384 | yes | 5.01 s |
   | ESP32-P4 | 4,096 | yes | 4.86 s |
   | ESP32-P4 | 16,384 | yes | 5.04 s |
   | ESP32-C5 | 4,096 | yes | 4.85 s |
   | ESP32-C5 | 16,384 | yes | 5.02 s |
   | RP2350 | 4,096 | yes | 5.14 s |
   | RP2350 | 16,384 | yes | 6.25 s |

   - **The PC waits:** its writes finish only when the guest starts reading, so the
     USB-Serial-JTAG refuses packets while the 256-byte buffer and the 64-byte FIFO are full.
   - **The echo holds the sequence whole**, after the one or two start bytes the PC sent while it
     waited for `ready`.
   - **The RP2350 does not hang:** the firmware ran on through the 5 s with a packet left on the
     console's OUT endpoint, its per-buffer interrupt off. With the interrupt on, an unread
     packet would keep `USBCTRL_IRQ` pending and stop the core. It drains more slowly than the
     ESP chips, since the endpoint is polled.

2. **Opening the port resets the chip only when DTR is low.** Each port was opened while
   `console-echo-rs` waited for input. A reset shows as the ROM banner (`rst:0x15
   (USB_UART_CHIP_RESET)` on the S3, `rst:0x17 (CHIP_USB_UART_RESET)` on the P4).

   | Open with | S3 | P4 | C5 |
   |---|---|---|---|
   | DTR and RTS high (pyserial's default; `cat`; `wasmicon monitor --console`) | no reset | no reset | no reset |
   | DTR low, RTS low or high (set by pyserial before `open`) | reset | reset | reset (`rst:0x15 (USB_UART_HPSYS)`) |

   The RP2350's console does not reset the chip on DTR; it sends only while DTR is high
   (docs/decisions.md A-12).

   A terminal that keeps both lines high, as `cat` and the CLI do, talks to the app without
   resetting it.

3. **`console-echo-rs` answers on all four boards.**
   - **Run:** `wasmicon monitor --board <board> --elf <elf> --idle 0 --timeout 25` captured the
     ESP traces, and `wasmicon monitor --port <Debug Probe UART> --idle 0` the RP2350's. Meanwhile a script typed `hello\r`, `wasmicon console\r\n`, 70 × `x` + `\r` and `quit\r`.
   - **The console showed:**
     - `echo: hello`, then `echo: wasmicon console`: CR LF ended one line, not two
     - the 70-byte line, cut at 64 bytes into two echoes
     - `[info] console-echo done`
   - **Traces:** each board traced 230 lines, with 100 console reads, the first of them a
     `timeout`. `wasmicon trace replay --console` turned them into a replay;
     `wasmicon run --console-replay` with it gave `match: 230 lines` against the board on all
     four.

4. **Typing into `wasmicon monitor --console` reaches the app**, after a fix.
   - **Bug:** the first try, through `script` for a terminal, typed a line and then read
     `console gone` again and again. `monitor::open` opened the port read-only, so every write
     failed.
   - **Fix:** it now opens it for writing too when it sends input (`monitor::open_for`).
   - **After the fix:** `typed at a terminal` came back as `echo: typed at a terminal`, and
     `quit` ended the app, on the RP2350 and the C5.

5. **The probe seemed to take the console's queued output; it only delays opening the port.**
   - **Seen:** in result 3 the console showed nothing from before the script opened it. The boot
     lines, `[info] console-echo start` and the first prompt were missing. After a plain
     `espflash reset`, `cat` read them a few seconds later; after a `probe-rs attach`, a 2 s `cat`
     read nothing.
   - **Rechecked on 2026-12-07** (firmware `60714e7`, trace build, `console-echo-rs`): nothing is
     lost. On the ESP32-S3, opening the port blocks for about 2.2 s after `probe-rs attach`
     exits, whether it was stopped with SIGINT or SIGTERM: `open(2)` with `O_NONBLOCK` returned
     only after 2.25 s. The device node stays the whole time. The 2 s `cat` was killed before its
     `open` returned. A reader that waited got everything, from the boot lines to the prompt, and
     the app ran on (`[info] console-echo done (idle)` came on time).
   - **Only the S3:** on the ESP32-C5 (4 runs, firmware `d04fee3`) and the ESP32-P4 (2 runs,
     `60714e7`), a `cat` 1 s after the probe exited read all of it (438 and 440 B).
   - Why macOS holds the S3's port for that long after probe-rs lets go is not known. `wasmicon
     monitor --console` waits for the port, so it only starts 2 s later.
   - **The talk script missed them on the RP2350 too, for another reason:** pyserial empties the
     input when it opens a port (the macOS flush of `tools/wasmicon-cli/src/console.rs` item 3).
     `wasmicon monitor --console` read the RP2350's boot lines and first prompt in full.

6. **After the review fixes, input is dropped again once the app is over.**
   - **Firmware:** the C5 and the RP2350 were rebuilt with the fixes of the code review of #43:
     `release_all` drops input, the port drops bytes left from before the app, and a short
     `console.write` that escapes past the limit is folded instead of panicking.
   - **Test:** `console-echo-rs` was ended with `quit`, then the PC sent 32 KiB with a 5 s write
     timeout. On both boards it went out in 0.05 s or less. Before the fix the board would have
     kept holding input: 256 bytes in the buffer and a packet in the peripheral, then the PC
     blocked.
   - **Still holds the PC back while the app runs:** result 1's 16 KiB run passed again on both
     (5.02 s on the C5, 6.24 s on the RP2350).
   - **Echo and trace:** on the RP2350, typing through `monitor --console` and the trace against
     a host replay (`match: 230 lines`) passed again.

What this does not say:

- Why the S3's port cannot be opened for about 2 s after probe-rs exits (result 5).
- A guest that computes for long without a host call while the PC types (the ESP ports move
  input only when polled). The FIFO should hold the PC back the same way, but it was not tried.

## 82. Hand-build names and display backends left out, on the ESP32-S3 (2026-12-07)

Question: does a firmware built by hand name itself `+dev` on the board, and do `deploy` and
`deploy --monitor` act on that name as docs/TODO.md §8-13 and §8-14 decided? Does a build with
no display backend (docs/firmware-manager.md §8) say so at boot and refuse a display app?

Setup:

- **Board:** the Freenove ESP32-S3 on its native USB, nothing on its pins (no panel).
- **Firmware:** `ports/esp32s3` of `feat/build-name-dev` at `422642b`, built with
  `ports/esp32s3/build.sh build --release` and flashed with `espflash flash`: the default
  features, then `--no-default-features --features jit`, then `--features trace`.
- **CLI:** `wasmicon` of the same commit.

Results:

1. **The name.** `fw current` read `0.1.0+dev/esp32s3/notrace (not installed on this
   machine)`, and the boot line said `fw=0.1.0+dev git=422642b`.
2. **A pin refuses it.** With `[firmware] version = "0.1.0"`, `deploy` of `hello-rs` stopped
   before writing: `esp32s3 runs 0.1.0+dev/esp32s3/notrace, but wasmicon.toml pins
   0.1.0/esp32s3/notrace`.
3. **A JIT app is told how to get the JIT.** With `[runtime] jit = true`, `deploy` stopped and
   named `sh ports/esp32s3/build.sh build --release --features jit`, or a release's
   `notrace+jit` build of 0.1.0. Before the fixes of #51's review it named a release
   `0.1.0+dev`, which does not exist.
4. **No display backend.** On the `--no-default-features --features jit` build, `deploy` of
   `display-demo-rs` with its `[board.esp32s3.display]` table and `[runtime] jit` printed
   `drivers: no manifest of 0.1.0+dev/esp32s3/notrace+jit on this machine, so whether it has
   ili9341 is not checked` and wrote the app. At boot:
   - the identity line had no `device=`, and `if=` ended at `uart`, without `display` and
     `touch`
   - `roles none display=ili9341 spi=0 cs=10 dc=14 rst=15 rotation=90 (not in this firmware)`
   - the app was refused: `wasmicon: unknown import [unlinkable]`
5. **The RTT capture of a hand build.** On the `trace` build, `deploy --monitor` stopped before
   writing: `a build by hand, which no installed build matches: pass its ELF with --elf`,
   naming the S3's `build.sh` command and its ELF. With `--elf` it wrote the app and captured
   over RTT: the boot lines and `wasmicon:hal/console@0.1.0/write("hello, world\r\n")`.

What this does not say:

- That `deploy` stops on a build without a driver the app opens. No manifest lists fewer
  drivers until `fw build` writes one; result 4 is the case without a manifest.
- Whether `open` answers `unsupported` on a build with another display driver than the app's.
  A build with none does not link the app (result 4).
- That the default build still draws on a panel: no panel was attached.
- The other boards.

## 83. `wasmicon fw build` on the ESP32-S3 (2026-12-07)

Question: does `fw build` make local builds that `fw flash`, `fw current`, `deploy` and the RTT
capture treat as builds with an ID, and does `deploy` now stop on a build without a driver the
app opens (docs/TODO.md §8-14)?

Setup:

- **Board:** the Freenove ESP32-S3 on its native USB, nothing on its pins (no panel).
- **Source and CLI:** `feat/fw-build` at `e612bc0`, built with
  `wasmicon fw build --board esp32s3 --source .` and the options below, into the store in
  `~/.wasmicon/firmware/`.

Results:

1. **Builds.** `--backends st7789 --variant notrace+jit` ran `sh ports/esp32s3/build.sh build
   --release --no-default-features --features jit,backend-st7789` and stored
   `0.1.0+local.7dcaa4b9/esp32s3/notrace+jit`. `--backends st7789` alone gave
   `0.1.0+local.7dcaa4b9/esp32s3/notrace`, the same name. Without `--backends`, `trace` and
   `notrace` gave `0.1.0+local.960cb7c3/...`. `fw list` showed the four as `local`.
2. **Flash and read.** `fw flash 0.1.0+local.7dcaa4b9/esp32s3/notrace+jit` wrote it, and
   `fw current` read the same ID back.
3. **The first stop on a real build.** From a project with `[runtime] jit = true` and the
   `ili9341` table of `apps/display-demo-rs`, `deploy` of `display-demo-rs` stopped before
   writing: ``the app opens the `ili9341` display driver, but `esp32s3` runs
   `0.1.0+local.7dcaa4b9/esp32s3/notrace+jit`, which was built without it``, naming
   `wasmicon fw build --board esp32s3 --variant notrace+jit --source <dir>` and the release's
   build.
4. **A plain project is not checked.** On the `notrace` ST7789-only build, `deploy` from
   `apps/display-demo-rs` (no pin, no JIT) did not read the board and wrote the app. At boot
   `if=` had `display` and not `touch`, the entry read `display=ili9341 ... (not in this
   firmware)`, and the app printed `[info] display-demo start`, then `[error] no display`:
   `open` answered `unsupported`, as docs/firmware-manager.md §8 says for a build with
   another display driver.
5. **The RTT capture finds a local build.** On `0.1.0+local.960cb7c3/esp32s3/trace`,
   `deploy --monitor` of `hello-rs` without `--elf` read RTT with the stored ELF and captured
   the boot lines and `wasmicon:hal/console@0.1.0/write("hello, world\r\n")`.

The board was left on `0.1.0+local.960cb7c3/esp32s3/notrace`, every driver, with `hello-rs`.

What this does not say:

- `fw build <version>` without `--source`: the tag fetch was tested only on a local
  repository (`tools/wasmicon-cli/tests/fw.rs`); no release tag exists.
- A dirty tree on hardware, `--backends none`, the other boards, a panel.

## 84. Firmware size without losing speed, on the Pico 2 WH (2026-12-09)

Question: can the RP2350 firmware shrink while `opt-level = 3` stays (docs/TODO.md §4), and
does `bench-rs` stay as fast?

Setup:

- **Board:** a Pico 2 WH on its USB, with a Raspberry Pi Debug Probe on UART0. No roles, so
  `bench-rs` skipped `gpio-write`.
- **Firmware:** the default release build (`notrace`) of `main` at `103330d`, and of three
  changes on top of it, each flashed with `picotool load -F -x`. The size is `.text` +
  `.rodata` + `.data` and the boot blocks, from `llvm-size`.

Results:

1. **Where the image goes** (`main`, 196,724 B): `wasmicon_core` 57 KB, `wasmicon_port` 44 KB,
   the board crate 45 KB; the largest functions are `main` with the boot code inlined
   (35 KB), `Resolver::call` (15 KB), `interp::numeric` and `interp::run` (23 KB). The whole
   firmware at `opt-level` 2 / `s` / `z` is 208,356 / 137,944 / 125,744 B. A package override
   to `s` cannot keep the interpreter at 3: on the board crate the fat LTO pass runs at `s`
   and `interp::run` shrinks too; on `usb-device` and `usbd-serial` the image grew 304 B.
2. **Static data in flash.** `usb::QUEUE` (8,216 B) and `usb::STATE` (1,508 B) were in `.data`,
   so the image carried their initial bytes: `LineStart::new()` is `true`, and `None` of
   `Option<State>` is a nonzero niche value. Two changes put them in `.bss`:
   - A: `LineStart` holds "a line is open" instead, so it starts as zero (-8,216 B).
   - B: `STATE` holds a `#[repr(u8)]` enum whose empty variant is tag 0 (-1,612 B).
3. **`bench-rs`, two runs of two rounds per build**, per call in µs (compute items in s):

   | Build | loop / fib / sieve / life | `now-us` | `spi-write-1` | `spi-write-98` |
   |---|---|---|---|---|
   | `main` | 9.061 / 1.053 / 2.831 / 1.098 | 13.97 | 20.08 | 99.77 |
   | A | not read | 13.92 | 23.50 | 103.37 |
   | B | not read | 13.91 | 20.09 | 99.82 |
   | A + B | 9.062 / 1.053 / 2.831 / 1.097 | 16.52 | 27.07 | 103.38 |

   Every round agreed within 0.5%. The interpreter's functions had the same size in every
   build; what moved was where things lie: `Resolver::call` starts at `0x1000f07c` / `f08c`
   / `f018` / `f004`, and with A the arena starts 8 KiB lower (`0x20001000`). The slowdowns
   do not add up (`now-us` is slower only with both), so they come from the layout, not from
   the code A and B change. Which part of the layout (the XIP cache, the arena's address)
   was not found.
4. **Behavior.** With A + B in a `trace` build, `console-echo-rs` typed at over the USB
   console (`hello`, `abc` with its line end a second later, `quit`) gave the same USB console
   output as `main`, and the same trace over the Debug Probe (`wasmicon trace diff`: 48 lines
   match). With B alone, every `bench-rs` line came through the USB console.

B alone was kept. The board was left on B's `notrace` build with `bench-rs`.

What this does not say:

- Why the layout moves host calls by up to 35%: any change to the firmware can do the same,
  so a `bench-rs` difference in host calls between two builds is not by itself the cost of
  the change between them.
- A's speed with another layout, `gpio-write`, the trace build's speed, the other boards.
