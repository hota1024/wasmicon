# Guest UART proposal (`wasmicon:hal/uart`)

**Status: approved by the owner on 2026-12-02, every recommendation of §6 as written (docs/decisions.md A-19).**

Created: 2026-12-02
Status: stages 1 and 2 of §7 are implemented (docs/TODO.md §4); stage 3 (the ESP32-S3, C5
and P4 receive paths) and stage 4 (the RP2350 receive path) are implemented and build, not yet
verified on hardware. It adds an interface to the HAL, so it changed the ABI
(`AGENTS.md`, "Ask the owner before"); the questions the owner settled are in §6.
Related: docs/decisions.md A-13, A-16, A-17, D-10, docs/abi-spec.md §2, §3, §4, §5, §7, §8, §9,
docs/verification-report.md §66, docs/TODO.md §4

---

## 1. Problem and owner direction

The owner's direction of 2026-12-01 (docs/decisions.md A-16) is that **UART becomes a resource
the guest uses**, and the trace and debugging move to RTT. An app that talks to a GPS receiver,
a modem or another MCU needs a UART today and has none (docs/TODO.md §4 has the item, deferred
"until an app needs it").

Three facts shape the design:

- **The UARTs that are free.** On the ESP boards UART0 keeps the ROM boot output and still
  carries the firmware lines (and, until `trace-rtt` is the default, the trace). On the RP2350 /
  RP2040 UART0 carries the trace on GP0/GP1 (docs/decisions.md A-16). So the guest gets UART1 on
  every board.
- **The probe stops the core.** While probe-rs polls RTT it stops the core about 12 times a
  second: up to 1.9 ms on the ESP32-S3, 6-9 ms on the ESP32-P4, never on the ESP32-C5.
  Attaching stops every chip once for 15-210 ms (docs/verification-report.md §66). A 128-byte
  receive FIFO fills in about 11 ms at 115200 baud and 1.4 ms at 921600. Whether interrupts or
  DMA run during a stop was not measured.
- **Reads are external input.** The trace must stay identical across boards and the host
  (docs/decisions.md D-10). Received bytes are traced like `i2c.read` and replayed on the host
  like `--i2c-replay` (docs/abi-spec.md §9).

## 2. WIT draft

New file `wit/uart.wit`, `import uart;` added to `world app`. It stays inside the subset of
docs/abi-spec.md §2 (enums, `u32`, `list<u8>`, a resource with a static `open`).

```wit
package wasmicon:hal@0.1.0;

/// UART (asynchronous serial port).
/// Eight data bits, LSB first, no flow control. The host receives in the background
/// into a buffer of its own, so bytes that arrive between calls are kept.
interface uart {
    use types.{error-code};

    /// Parity bit.
    enum parity {
        /// No parity bit.
        none,
        /// Even parity.
        even,
        /// Odd parity.
        odd,
    }

    /// Number of stop bits.
    enum stop-bits {
        /// One stop bit.
        one,
        /// Two stop bits.
        two,
    }

    /// A UART.
    /// `index` is the platform-specific UART number. UART0 belongs to the host and gives
    /// `busy`; index 1 is the guest's on every board. The TX/RX pin assignment comes from
    /// the host-side board configuration (docs/abi-spec.md §8).
    resource port {
        /// Initializes and opens the UART. `baud` is 1200 to 1000000; outside that range
        /// it is `invalid-argument`. Bytes received before `open` are discarded.
        open: static func(index: u32, baud: u32, parity: parity, stop-bits: stop-bits) -> result<port, error-code>;

        /// Sends `data`. Returns once every byte is in the transmit FIFO, not when it has
        /// left the pin (see `flush`). Empty `data` is `invalid-argument`.
        write: func(data: list<u8>) -> result<_, error-code>;

        /// Waits until every byte written so far has left the TX pin, stop bits included.
        /// Use it before releasing the line, for example to switch an RS-485 driver.
        flush: func() -> result<_, error-code>;

        /// Reads exactly `len` bytes (1 to 32), waiting at most `timeout-ms` milliseconds
        /// for them; 0 takes them only if they are already buffered.
        /// When fewer than `len` bytes arrive in time, it returns `timeout` and consumes
        /// nothing, so the bytes stay for the next read.
        /// `io` means received bytes were lost (an overrun, a parity or framing error);
        /// everything buffered up to then is discarded and the error is reported once.
        /// In the Wasmicon ABI the returned `list<u8>` is written into a buffer the
        /// caller provides.
        read: func(len: u32, timeout-ms: u32) -> result<list<u8>, error-code>;
    }
}
```

Dropping a port waits for pending TX bytes (as `flush`), stops the receiver and returns both
pins to input with no pull, as a dropped bus does (docs/abi-spec.md §5.2).

### 2.1 Why an exact-length read with a timeout

The alternative is a non-blocking `read(max)` that returns whatever is buffered, possibly 0.
It is rejected for v0.1 because **its result depends on when bytes arrive**, so the trace does
too:

- A loopback guest that writes `hello` and polls until it has 5 bytes makes 1 call on one board
  and 3 calls (`len=2`, `len=0`, `len=3`) on another. The number of host calls differs, and no
  replay of the results makes two boards' traces equal (docs/decisions.md D-10).
- With the exact-length read the same guest makes one call, `read(5, 100)`, with one result,
  `len=5 data=0x68656c6c6f`, on every board and on the host. The only timing-dependent outcome
  is success against `timeout`, and with a timeout that covers the line time it is success
  everywhere.
- `timeout-ms = 0` keeps a polling style for a guest that must not block: it still gets all or
  nothing, never a split it would have to reassemble.
- Consuming nothing on `timeout` means a message is never split differently on two boards.

Blocking inside a host call is already allowed: `time.sleep-ms` does it (docs/decisions.md A-03).
The firmware has one task, so during the wait the port only polls its receive buffer and the
clock; nothing of the guest runs. On the RP2350 the USB interrupt keeps the console alive
(docs/decisions.md A-11). `time.now-us` after the read includes the wait. The interpreter and the
JIT tier (docs/decisions.md A-14) are not involved: the wait is inside the port.

The cost is a guest that does not know a message's length (NMEA lines from a GPS): it reads 1
byte at a time with a timeout, or reads a fixed header first. §6 item 2 asks whether to add a
"read what has arrived" call later.

### 2.2 Why at most 32 bytes per read

docs/abi-spec.md §9 writes a `list<u8>` of more than 32 bytes as 16 bytes plus a CRC-32. A read
folded like that cannot be replayed from the trace. `touch.panel.read` has the same limit and
caps itself at 32 bytes for this reason (docs/device-layer.md §11.5). The cap costs host calls:
at 921600 baud a guest that keeps up makes about 2,900 reads a second. What that costs the
interpreter was not measured. In a `trace` build the trace is the tighter bound anyway (§5.5). §6 item 3 offers the
other choice, a trace format change that writes UART reads in full.

## 3. Lowering, traces and replay

### 3.1 Import table (docs/abi-spec.md §7 style)

`wasmicon:hal/uart@0.1.0`. The lowering follows docs/abi-spec.md §4.1 (enums as `i32`), §4.2
(`list<u8>` as pointer and length) and §4.4 (status `i32`, trailing out-pointer, caller buffer):

| Import name | Core Wasm type | Notes |
|---|---|---|
| `[static]port.open` | `(param i32 i32 i32 i32 i32) (result i32)` | `(index, baud, parity, stop-bits, out-handle) -> ec` |
| `[method]port.write` | `(param i32 i32 i32) (result i32)` | `(self, data-ptr, data-len) -> ec` |
| `[method]port.flush` | `(param i32) (result i32)` | `(self) -> ec` |
| `[method]port.read` | `(param i32 i32 i32 i32 i32 i32) (result i32)` | `(self, len, timeout-ms, buf, cap, len-out) -> ec`. `len` of 0 or above 32, or above `cap`, is `invalid-argument`; on success `len-out = len` |
| `[resource-drop]port` | `(param i32)` | `(self)` |

- Error codes are the existing ones (docs/decisions.md D-03); no case is added.
  `invalid-argument`: baud out of range, an undefined enum value, empty `write`, a bad `len`.
  `busy`: index 0, or the index already open. `unsupported`: an index the board does not give
  the guest, a board without the interface, or an index with no pins in the config slot (§4).
  `timeout`: fewer than `len` bytes in time. `io`: received bytes were lost.
- Handles (docs/abi-spec.md §5): one namespace for `uart.port`, 0 invalid, dropping an invalid
  handle ignored. The §5.3 guarantee becomes "`uart.port` 1": one UART per board (§5 says why).
- The interface joins `wasmicon:hal@0.1.0` without a version bump, as `assets` did
  (docs/decisions.md A-10). A firmware built before it refuses an app that imports it at
  instantiate (link error, docs/abi-spec.md §3.1); a newer firmware without a guest UART (the
  RP2040 at first) links it and returns `unsupported` from `open`, as it does for SPI today.
- `wasmicon-gen` gains nothing new: every type here is already lowered for `i2c` / `spi`. The
  draft of §2, added to a copy of `wit/`, parses with `wasm-tools component wit`, and
  `tools/wit2sig.py` gives the signatures of the table above (`iiiii:i`, `iii:i`, `i:i`,
  `iiiiii:i`, `i:`).

### 3.2 Trace lines (docs/abi-spec.md §9)

Enums are written as their discriminant, handles as numbers, `write` data by the general
`list<u8>` rule, and a successful `read` as `len=<n> data=...` like the other read calls. A loopback
session:

```
> wasmicon:hal/uart@0.1.0/[static]port.open(1, 115200, 0, 0)
< 0 [1]
> wasmicon:hal/uart@0.1.0/[method]port.write(1, 0x68656c6c6f)
< 0
> wasmicon:hal/uart@0.1.0/[method]port.flush(1)
< 0
> wasmicon:hal/uart@0.1.0/[method]port.read(1, 5, 100)
< 0 [len=5 data=0x68656c6c6f]
> wasmicon:hal/uart@0.1.0/[method]port.read(1, 1, 0)
< 4
> wasmicon:hal/uart@0.1.0/[resource-drop]port(1)
<
```

- `timeout-ms` is an argument and is traced; it is a constant of the guest, not a time reading.
  `time` calls stay out of the trace.
- `read` joins the read calls of §9 whose results carry `len=<n> data=...`. With the 32-byte cap
  the bytes are never folded into a CRC.
- A port never writes the pins: TX/RX numbers come from the config slot and differ per board, so
  the trace names only the `index` (as for buses, docs/abi-spec.md §8).

### 3.3 Replay on the host

- `wasmicon trace replay --uart <log>` extracts every `port.read` result of a hardware trace,
  in order, one line per read: the bytes in hex for a success, `timeout` or `io` for those
  errors. Like the I2C replay it refuses a capture with `! dropped` (docs/abi-spec.md §9).
- `wasmicon run --uart-replay <file>` (and `[defaults] uart-replay` in `wasmicon.toml`, as
  `i2c-replay`) makes the host mock answer each `read` with the next line. A line whose length
  is not the requested `len` is consumed and gives `io` once, as the WIT reports a loss, with a
  warning on stderr naming the read and both lengths. When the file runs out every read is
  `timeout`, with one warning on stderr naming the read where it ran out. Writes are discarded.
- **Without a replay file the host mock is a loopback**: what the guest writes to index 1 comes
  back on its RX, into a 4096-byte buffer that overruns like a board's (§6 item 7). A loopback app then traces the same on the host as on a board with a TX-RX
  jumper, with no recorded input, and CI can run it.
- Timing: the replay records outcomes, not arrival times. A board read that timed out replays
  as `timeout` on the host, whatever the host's clock says. The host never waits for
  `timeout-ms`; it returns at once, since nothing can arrive later.

What stays timing-dependent is real: if a board times out where another succeeds, the traces
differ, and that is correct, as a different sensor reading is (docs/abi-spec.md §9).

## 4. Pins

### 4.1 Index per board

| Board | Index 0 | Index 1 (the guest's) | Other indexes |
|---|---|---|---|
| ESP32-S3 | `busy` (UART0: ROM output, firmware lines) | UART1 | UART2 exists; `unsupported` in v0.1 |
| ESP32-C5 | `busy` (UART0) | UART1 | the LP UART is not exposed |
| ESP32-P4 | `busy` (UART0) | UART1 | UART2-4 exist; `unsupported` in v0.1 |
| RP2350 | `busy` (UART0: the trace on GP0/GP1) | UART1 | - |
| RP2040 | `busy` | `unsupported` until the port implements it (it is not evaluated) | - |
| Host mock | `busy` | loopback or replay (§3.3) | `unsupported` |

Index 1 only, because each ESP chip has a single UHCI (§5.2), so only one UART can receive by
DMA. A second UART would receive by FIFO only and lose bytes at every probe stop.

### 4.2 Choosing TX / RX

Proposed: **no default pins; they come only from the config slot**, in the shape of
docs/decisions.md A-13:

```toml
[board.esp32s3.uart.1]
tx = 17
rx = 18
```

- `deploy` writes `@uart1=tx=17 rx=18` in config slot format version 7, for an app that imports
  `uart` (any other app's table keeps the version its other entries need). Without the table,
  `open(1, ...)` is `unsupported`, and `check --board` refuses an app that imports `uart`
  without one, before flashing (as for a missing display entry, docs/device-layer.md §6).
- Why no default, unlike SPI / I2C: the ESP32-C5 has no free pin left (GPIO0/1/4 are the
  `lcd-dc` / `lcd-rst` / `led` roles of the evaluation wiring, the rest are buses, strapping
  pins, flash or USB; docs/abi-spec.md §8). A default would also take two pins away from every
  existing app's roles, which today may use them. With no default, an app that does not use the
  UART loses nothing.
- Checks, in the same `roles::Limits::settle` as the bus pins: in range, not reserved, distinct
  from each other, from the bus pins in effect, from the fixed MOSI of `spi.bus` index 1, and
  from every role. A role may not take a UART pin.
- Where UART1 may go: the ESP32-S3 / C5 / P4 route it to any GPIO through the GPIO matrix. The
  RP2350's FUNCSEL reaches UART1 TX only at GP4/8/20 and RX at GP5/9/21 (also GP24/25, which are
  reserved on the Pico 2 W), with the RP2350-only UART-aux function adding TX at GP6/10/22/26
  and RX at GP7/11/27 (rp235x-hal 0.4.0 `src/uart/pins.rs`). Whether to accept the aux pins is
  §6 item 5. The RP2040 has only the first set (rp2040-hal 0.12.0 `src/uart/pins.rs`).
- Suggested wiring for the loopback app (§7): ESP32-S3 GPIO17/18 (not used by the evaluation
  wiring of docs/abi-spec.md §8 and not reserved; whether the Freenove board wires them to
  anything was not checked), ESP32-C5 GPIO1/0 (free when the app has no LCD),
  Pico 2 W GP8/GP9. The ESP32-P4 pins must come from what the Tab5 brings out unused; this
  proposal did not settle which; stage 3 took GPIO6 / GPIO7 (M5-Bus pins 16 / 15, `PC_TX` /
  `PC_RX`; docs/abi-spec.md §8).

### 4.3 Reserved pins

- **ESP32-S3: GPIO19 / GPIO20 must become reserved** before the guest gets a UART: they are the
  USB-Serial-JTAG pads that carry RTT (docs/TODO.md §5-11 lists it as a precondition). The C5
  (GPIO13/14) and the P4 (GPIO24/25) already reserve theirs.
- UART0's pins stay reserved on every board (S3 GPIO43/44, C5 GPIO11/12, P4 GPIO37/38, Pico
  GP0/GP1).

### 4.4 Host mock

The host has no pins, so it refuses a `[board.host.uart.1]` table as it refuses bus lines
(docs/decisions.md A-13). Index 1 always opens; its behavior is §3.3.

## 5. Receive path per chip

### 5.1 What the receive path has to survive

| Event | Length | Who |
|---|---|---|
| Probe polling RTT | 12-13 times a second, up to 1.9 ms (S3), 6-9 ms (P4), none (C5) | docs/verification-report.md §66 |
| Probe attach | once, 210 ms (S3), 30 ms (C5), 15 ms (P4) | docs/verification-report.md §66 |
| The guest not calling `read` | as long as the guest computes, or blocks in `write`, `sleep-ms` or a display call | the app |
| The RTT trace waiting for room | up to 1 s per line while a debugger is attached and not reading (docs/decisions.md A-16) | `trace` builds |

The last two are not core stops, but the guest is not reading, so they need a buffer filled in
the background just as much.

### 5.2 What each chip can do (from the crates)

| Chip | RX FIFO | DMA for UART RX | Interrupt-fed ring |
|---|---|---|---|
| ESP32-S3 | 128 B (`uart.ram_size`) | UHCI0 on any AHB GDMA channel CH0-CH4; one UHCI, so one UART at a time | possible (`listen(UartInterrupt::RxFifoFull / RxTimeout)`); the port has no interrupt handler today |
| ESP32-C5 | 128 B | UHCI0 on AHB GDMA CH0-CH2; one UHCI | possible, as on the S3 |
| ESP32-P4 | 128 B | UHCI0 on AHB GDMA CH0-CH2 (also listed as PDMA-compatible); one UHCI | **no**: the Tab5's v1.0 silicon faults on any interrupt (docs/TODO.md §1.3.2) |
| RP2350 | 32 B (PL011; from the datasheet, the crate only shows watermarks of 4-28) | any channel, `DREQ` from UART1; `RING_SIZE` wraps the write address on a power-of-two boundary up to 32 KiB; `TRANS_COUNT` has `MODE` with an `ENDLESS` value | possible; the port already runs the USB interrupt |
| RP2040 | 32 B (same) | same, with a plain 32-bit `TRANS_COUNT` (no `MODE`) | possible |

Sources:

- ESP chips: esp-metadata-generated 0.5.3 `src/_generated_esp32{s3,c5,p4}.rs` (`uart.ram_size`
  = 128, the DMA channel / UHCI0 pairs, `with_uhci_dma_engine` = AHB GDMA) and
  `src/_build_script_utils.rs` (`uhci_driver_supported` and only `soc_has_uhci0` for all three;
  UART0-2 on the S3, UART0-1 on the C5, UART0-4 on the P4). The driver is esp-hal 1.2.2 (and
  1.2.1, whose `uhci.rs` and `DmaRxStreamBuf` are identical) `src/uart/uhci.rs` (`Uhci::new(uart, UHCI0, channel)`, `UhciRx::read`,
  `RxConfig::chunk_limit` at most 4095, idle and length EOF in what the crate calls `TxConfig`,
  "TODO add support for PDMA and multiple UHCI"); the stream buffer is
  `src/dma/buffers/mod.rs` (`DmaRxStreamBuf`); interrupts are `src/uart/mod.rs`
  (`set_interrupt_handler`, `listen`, `UartInterrupt`).
- RP chips: rp235x-hal 0.4.0 `src/uart/utils.rs` (`FifoWatermark`), `src/uart/reader.rs`
  (`ReadTarget`, `EndlessReadTarget` for the UART reader), `src/dma/mod.rs` (the crate's ring
  buffers need two channels; it does not wrap `RING_SIZE` for one); rp235x-pac 0.2.0
  `src/inner/dma/ch/ch_trans_count.rs` (`MODE`, `ENDLESS = 15`) and `ch_ctrl_trig.rs`
  (`RING_SIZE`, 2 to 32768 bytes; the count is 28 bits, `COUNT` bits 0:27); rp2040-pac 0.6.0 `src/dma/ch/ch_trans_count.rs` (no `MODE`).
  Neither PAC has a debug-pause bit for DMA; only the timers have `DBGPAUSE`.

### 5.3 Proposed path: a DMA ring polled by the port, on every chip

One path for every board, with no interrupt handler:

- **ESP32-S3 / C5 / P4**: UART1 through UHCI0 into a `DmaRxStreamBuf` of 4 KiB in 32 descriptors
  of 128 bytes, with idle EOF and `chunk_limit` = 128. The port polls the descriptors at every
  `uart` call and while a `read` waits; `pop` returns consumed descriptors to the DMA. No
  interrupt is needed, which is the only option on the P4 and matches the S3 / C5 ports, which
  have none either.
  The port as built uses 160 descriptors of 32 bytes (`uart_rx::RING_DESCS`: 4096 bytes or 32
  bursts, each with one partly filled descriptor), and sets UART1's `RX_IDLE_THRHD` (the
  idle time that ends a UHCI frame, 256 bit times at reset) to about 2 ms, at least 24 bit times
  (`uart_rx::rx_idle_bits`). A byte is readable only once its descriptor closes, so with 128-byte
  descriptors and the reset threshold a 1-byte reply at 1200 baud became readable 213 ms after
  its stop bit and a stream byte up to 127 frames late; now 20 ms and 31 frames
  (docs/abi-spec.md §7).
- **RP2350**: one DMA channel from UART1's data register into a 4 KiB ring aligned to 4 KiB
  (`RING_SIZE` = 12 on the write address), `TRANS_COUNT` in mode 0 with the 28-bit count, re-armed
  by the port before it runs out (about 48 minutes at 921600 baud). The bytes written so far are
  `start count - TRANS_COUNT`, a monotonic position the port compares with its read position to
  detect an overrun: a ring DMA overwrites unread bytes without telling anyone. The RP2040 does
  the same with its 32-bit count (about 13 hours at 921600).
  The port as built (stage 4) uses mode 1 (`TRIGGER_SELF`) instead, which reloads the count
  every 2^27 bytes without stopping, so there is no re-arm and no gap. The port adds the drop of
  the count modulo 2^27 to a 64-bit total at every look; the channel's raw INTR bit, set at the
  end of every pass, and the time since the last look tell when 2^27 or more bytes could have
  arrived in between, and only then is the count ambiguous (`io`). Mode 15 (`ENDLESS`) would
  not do: its count does not decrement, so nothing would count laps of the ring.
- **Errors**: the ESP ports poll the UART's raw FIFO-overflow, parity and framing status and the
  DMA's descriptor-empty status; the RP ports poll the raw interrupt status `UARTRIS` (overrun,
  break, parity and framing bits, sticky until cleared through `UARTICR`), with no interrupt
  enabled. `UARTRSR` would not do: its framing and parity bits describe only the character at
  the top of the FIFO (rp235x-pac 0.2.0 `src/inner/uart0/uartrsr.rs`), and the DMA reads only the
  8 data bits of `UARTDR`. Any of them sets the latch that the next
  `read` reports as `io` (§2).

Rejected:

- **FIFO only**: lasts 11 ms (ESP, 115200) down to 0.35 ms (RP, 921600). Every probe stop at
  921600 and every attach overruns it, and so does any guest that computes for a few
  milliseconds.
- **An interrupt-fed ring**: survives the guest not reading, but not a halted core, which runs
  no interrupt; impossible on the P4; and it brings the first interrupt handler into the S3 and
  C5 ports. The DMA ring covers the same cases with less code, and the halt case if the DMA
  keeps running (§5.6).

### 5.4 Buffer sizes and where they live

| Port | DMA ring | Descriptors | Where |
|---|---|---|---|
| ESP32-S3 | 4 KiB | 32 x 12 B | `dram2` (docs/decisions.md A-17); esp-hal's S3 `dram2_seg` is 0x3FCDB700-0x3FCED710, internal SRAM inside the GDMA's reach by address |
| ESP32-C5 | 4 KiB | 32 x 12 B | `dram2` (docs/decisions.md A-17) |
| ESP32-P4 | 4 KiB | 32 x 12 B | internal L2 memory, a static; esp-hal writes back and invalidates the descriptors on this chip (`soc_internal_memory_cached`) |
| RP2350 / RP2040 | 4 KiB, aligned to 4 KiB | none | a static in SRAM |

About 4.4 KiB per firmware. On the S3 `dram2_seg` is about 72 KiB (docs/TODO.md §5-3) and
already holds the RTT buffers (docs/verification-report.md §59). The ESP ports as built use
160 descriptors of 32 bytes (5120 B of data and 1920 B of descriptors, 6.9 KiB; §5.3).

### 5.5 What is lost, and when

Times a buffer lasts at 8N1 (10 bits a byte): 128 B is 11.1 ms at 115200 and 1.39 ms at
921600; 32 B is 2.8 ms and 0.35 ms; a 4 KiB ring is 356 ms and 44 ms. "Kept" assumes the DMA
keeps running while the core is stopped, which stage 0 measured on all three ESP chips (§5.7):
it does.

| Event | FIFO only, 115200 | FIFO only, 921600 | 4 KiB DMA ring, 115200 | 4 KiB DMA ring, 921600 |
|---|---|---|---|---|
| S3 probe polling (1.9 ms) | kept | **lost** | kept | kept |
| P4 probe polling (6-9 ms) | kept (2 ms margin) | **lost** | kept | kept |
| C5 probe polling | no stop | no stop | no stop | no stop |
| S3 attach (210 ms) | **lost** | **lost** | kept (2.4 KB) | **lost** (19.4 KB) |
| C5 attach (30 ms) | **lost** | **lost** | kept | kept (2.8 KB) |
| P4 attach (15 ms) | **lost** | **lost** | kept | kept |
| Guest not reading for T | lost past 11 ms / 1.4 ms (RP: 2.8 / 0.35 ms) | as left | kept while T < 356 ms | kept while T < 44 ms |
| RTT trace waiting (up to 1 s) | **lost** | **lost** | **lost** past 356 ms | **lost** past 44 ms |
| Continuous receive in a `trace` build | bounded by the trace rate (below) | as left | as left | as left |

**In a `trace` build the trace, not the ring, bounds continuous receive.** A 32-byte read traces
as about 140 bytes (the `>` line and `< 0 [len=32 data=0x...]`), about 4.4 times the bytes
received. At 115200 baud (11.5 KB/s received) that is about 50 KB/s of trace, level with the
P4's RTT rate of about 55 KB/s (docs/decisions.md A-16) and about half of UART0 at 921600. At
921600 baud it is about 400 KB/s, above every trace path. A trace that waits for room stalls the
guest, the ring fills, and the next read is `io`. So a guest that receives continuously above
roughly 115200 baud runs in a `notrace` build; in a `trace` build it holds only for bursts that
fit the ring.

Two further limits of the ESP path:

- A descriptor closes at 128 bytes or when the line goes idle, so 32 short bursts that the guest
  has not read fill the ring even if they are a few bytes each.
- A `DmaRxStreamBuf` with every descriptor full stops the DMA, and the UART FIFO then overflows;
  the port sees the overflow status and reports `io`.

Every loss is reported: the next `read` returns `io` once. It is never silent.

### 5.6 What could not be determined from the crates (stage 0 answers in §5.7)

- **Whether the GDMA (ESP) or the DMA (RP) keeps writing while a debug probe has the core
  halted.** No crate says. The RP PACs give DMA no debug-pause bit while the timers have one,
  which suggests it keeps running, but that is an inference. Whether interrupts run is moot:
  a halted core runs none.
- Whether UHCI closes a descriptor when the UART line goes idle in this configuration, so a
  short message becomes visible, or only at `chunk_limit` (`DmaRxStreamBufView::available_bytes`
  counts only descriptors the DMA has handed back).
- Whether UHCI works on the P4 v1.0 silicon of the Tab5 (the port has other v1.0 workarounds,
  docs/TODO.md §1.3.2), and whether its AHB GDMA reaches the static's address.
- Whether `dram2` on the S3 and C5 is DMA-capable in practice (the S3 address range suggests so).
- Whether every port reaches 1200 to 1000000 baud within 2 %. esp-hal accepts up to 5 Mbaud and
  can refuse a rate outside a tolerance (`BaudrateTolerance`), but the low end on the C5 and P4,
  which have no UART clock divider in the metadata (`uart.has_sclk_divider = false`), was not
  checked.

Stage 0 of §7 measures these on hardware before anything is committed.

### 5.7 Stage 0 results (2026-12-02)

A throwaway spike on branch `spike/uart-stage0` (docs/verification-report.md §72)
looped UART1 back to itself with the TX driven by UHCI DMA from a self-linked buffer, so the
sender never stopped while the core was halted, and received alternately through the FIFO (read
by the CPU) and through a 4 KiB `DmaRxStreamBuf` (128 B x 32). Probe-rs polled RTT for 60 s and
attached once. Bytes lost (line rate times time minus bytes received):

| Chip | Baud | No probe | Polling, FIFO | Polling, DMA | Attach, FIFO | Attach, DMA |
|---|---|---|---|---|---|---|
| S3 | 115200 | 0 | 0 (stops 1.5-7.9 ms) | 0 | 2,990 B (209 ms) | **0** (210 ms) |
| S3 | 921600 | 0 | **10,670 B** | **0** | 24,858 B | 21,653 B (19 KB > 4 KiB) |
| C5 | both | 0 | 0 (no stop) | 0 | 751 / 4,641 B (25-39 ms) | **0** / **0** |
| P4 | 115200 | 0 | 0 (5.6-10 ms) | 0 | 1,172 B (89 ms) | **0** (107 ms) |
| P4 | 921600 | 0 | **261,466 B (5.2 %)** (6.3-13.6 ms) | 9,167 B in 3 stalls | 12,518 B | 8,980 B (10 KB > 4 KiB) |

What this settles:

- **The GDMA keeps writing while the core is halted, on the S3, C5 and P4.** The DMA ring loses
  nothing through probe polling, and nothing through an attach whose stop fits the ring; the FIFO
  alone loses on every attach and, at 921600, every second of polling on the S3 and the P4. The
  §5.3 choice holds.
- UHCI closes a descriptor on line idle on all three (5 bytes visible after 0.33 ms at 1000000,
  2.67 ms at 115200, 31.8 ms at 9600; not checked at 1200), with its EOF flag.
- UHCI works on the P4 v1.0, with two conditions: esp-hal 1.2.2's `DmaLoopBuf` writes neither its
  descriptor nor its data back from the cache, so the P4 needs an explicit write-back; and the RX
  ring **stalled three times in 55 s at 921600 while the probe polled** (a descriptor not handed
  back for 30 ms, about 3 KB lost each time), never with no probe, at 115200, or on the S3 and C5.
  The cause is not known; one guess is that `consume` invalidates and writes back the whole
  descriptor array, 12-byte descriptors share 64-byte cache lines, and a halt in between
  overwrites a descriptor the DMA had just completed. The port must watch for it (a descriptor not
  returned within a bound restarts the ring and the next `read` is `io`) until it is understood.
- DMA into `dram2` works on the S3 (0x3FCDB900) and the C5 (0x4084E7C0).
- 1200, 9600, 115200, 921600 and 1000000 baud all came within 0.16 % on the three chips (a
  loopback shares one divider, so this does not prove reading another device at those rates).
- New limits: the P4's stops reached 13.6 ms (longer than §5.1's 6-9 ms); a probe-rs detach stops
  the S3 for about 210 ms and the C5 for 20-35 ms too; a busy host stretched the stops to 304 ms
  on the P4 and 57 ms on the S3. On the S3 the FIFO path also returned a stale byte (one from 128
  bytes earlier, no overflow flag) up to 12 times a second after the loop paused; the DMA path
  never did. The S3's CONF0 loopback bit received nothing, so its loopback test needs a pin shared
  by TX and RX (or a jumper).

Not yet run: an external sender (a USB-serial adapter's TX on the UART1 RX pin), the port's real
receive path with guest reads and the trace, the RP2350.

## 6. Questions for the owner

1. **Read semantics.** An exact-length `read(len, timeout-ms)` that consumes nothing on
   `timeout` (§2.1), or a non-blocking `read(max)`. *Recommended: exact-length.* It is the only
   one of the two whose traces match across boards with no replay.
2. **A "read what has arrived" call.** Add `read-some(max, timeout-ms)` (returns 1 to `max`
   bytes once the first arrives) for messages of unknown length? *Recommended: not in v0.1;* add
   it when an app needs it, accepting that its traces compare only through replay.
3. **Read size and the trace.** Cap a read at 32 bytes so the trace carries every byte (§2.2),
   or let a read be larger and change docs/abi-spec.md §9 to write UART reads in full? *Recommended:
   the 32-byte cap.* No trace-format change and the same rule as `touch`. About 2,900 calls a
   second at 921600 baud matter only in a `notrace` build (a `trace` build cannot carry that
   rate either way, §5.5), and their cost is unmeasured; stage 3 measures it.
4. **One guest UART per board, index 1.** Index 0 `busy`, everything else `unsupported`, even
   where the chip has more (S3 UART2, P4 UART2-4)? *Recommended: yes.* One UHCI per chip means a
   second UART would receive by FIFO only.
5. **Pins only from the config slot.** No default TX / RX, `[board.<name>.uart.1]` required,
   format version 7, `check --board` refuses an app that imports `uart` without it (§4.2)?
   And on the RP2350, accept the UART-aux pins? *Recommended: yes to the table with no default;
   no aux pins in v0.1* (the RP2040 has none, and one rule for both Pico boards is simpler).
6. **Receive path.** A DMA ring polled by the port, no interrupt, on every chip (§5.3)?
   *Recommended: yes;* stage 0 (§5.7) showed the GDMA keeps writing through probe halts on the
   S3, C5 and P4, and UHCI closes a descriptor on line idle, so no "detach the probe" caveat is
   needed. Add a watchdog for the P4's unexplained ring stall at 921600 under probe polling (a
   descriptor not returned within a bound restarts the ring; the next `read` is `io`) and the
   P4's cache write-back for DMA buffers, until the stall is understood.
7. **Buffer size.** 4 KiB per board, in `dram2` on the S3 / C5? *Recommended: yes.* It covers
   every probe stop and the C5 / P4 attach at 921600 and every attach at 115200; only the S3
   attach at 921600 (19.4 KB) overruns it. The size is guest-visible (it decides when `io`
   comes), so the WIT doc states a guaranteed minimum: 4096 bytes, or 32 bursts separated by an
   idle line, whichever fills first (the ESP limit; the RP ring is byte-exact). The host mock
   models 4096 bytes and returns `io` past them, so a loopback test that overruns fails on the
   host too.
8. **Loss reporting.** The existing `io`, once, with the buffer discarded, or a new error case
   such as `overrun`? *Recommended: `io`.* A new case changes `error-code`, every binding, and
   tells the guest nothing it can act on differently.
9. **Baud range.** 1200 to 1000000 on every board, `invalid-argument` outside, so the same call
   fails the same way everywhere? *Recommended: yes;* stage 0 (§5.7) reached 1200 to 1000000
   within 0.16 % on the S3, C5 and P4 in loopback; an external sender still has to confirm it.
10. **Package and version.** Add `uart` to `wasmicon:hal@0.1.0` without a bump, as `assets` was
    (docs/decisions.md A-10)? *Recommended: yes.* It is a HAL peripheral, not a device
    (docs/decisions.md D-13), and an older firmware refuses the import at instantiate.
11. **Host mock.** Loopback by default, `--uart-replay` to replay a board's reads (§3.3)?
    *Recommended: yes.*
12. **RP2040.** Leave it at `unsupported` until it is evaluated? *Recommended: yes.*

## 7. Stages and hardware verification

| Stage | Lands in | Content |
|---|---|---|
| 0 | a throwaway branch, results in docs/verification-report.md | The spike of §5.6, with no ABI: on the S3, C5 and P4, UART1 through UHCI into a `DmaRxStreamBuf`, polled; on the RP2350, the ring DMA. Answers: idle EOF, DMA during a probe halt, UHCI on the P4 v1.0, `dram2` and DMA, the baud range |
| 1 | PR 1 | `wit/uart.wit`, the four generated files, docs/abi-spec.md §5.3 / §7 / §8 / §9, a decisions entry, `tools/check-sigs.sh`. `Board` gains `uart_*` methods whose defaults return `unsupported`, so every board port builds unchanged. The host mock (loopback, `--uart-replay`), `trace replay --uart`, and a loopback app `apps/uart-loopback-rs` with a host trace test in CI |
| 2 | PR 2 | `[board.<name>.uart.1]`, the `@uart1=` line and config slot format version 7, the checks in `roles::Limits::settle` and the CLI, `check --board` refusing an app without the table, and GPIO19/20 reserved on the S3 |
| 3 | PR 3 | The ESP32-S3, C5 and P4 ports, with the receive path of stage 0 |
| 4 | PR 4 | The RP2350 port. The RP2040 stays `unsupported` |

Verification on each board, with a jumper from the UART1 TX pin to its RX pin:

- **Loopback trace.** `apps/uart-loopback-rs` writes and reads back, per baud rate, messages of
  1, 7 and 32 bytes, then 1,024 bytes written in one call and read back as 32 reads of 32 (the
  write blocks the guest for 89 ms at 115200, so the ring must hold what arrives meanwhile), then
  a `read(1, 0)` that must be `timeout`. Baud rates 9600, 115200, 921600 and 1000000. Pass: the
  trace equals the host's loopback trace (`wasmicon trace diff`), on every board.
- **Probe stops.** The same app (a) in a build that traces to UART0, with no probe, (b) in a
  `trace-rtt` build with probe-rs polling RTT for the whole run, (c) in a `trace-rtt` build with
  probe-rs attaching in the middle of the 1,024-byte transfer. Pass for (a) and (b): identical traces. For (c) the expected result follows the table
  of §5.5 and stage 0; an `io` is acceptable where the table says lost, a wrong byte never is.
- **External sender.** With the jumper removed, a CP2102N on the Mac streams a known pattern with
  a running CRC into RX at 115200 and 921600 for 60 s, while probe-rs polls; the guest checks the
  CRC per block, counts each `io`, and logs one verdict a second. This is the only test of a
  continuous stream during core stops (a loopback guest cannot send while it is halted). The
  trace's own back-pressure (§5.5) must not mix with the probe stops, yet a build without the
  trace has no RTT for probe-rs to poll (`trace-rtt` implies `trace` in the port's `Cargo.toml`).
  So the run uses a `trace-rtt` build with a measurement-only firmware option, made in stage 0,
  that leaves `uart.port.read` out of the trace.
- **Host replay.** The external sender at 9600 baud in a `trace` build, a rate every trace path
  carries; `wasmicon trace replay --uart` on that trace, then `wasmicon run --uart-replay` on the
  host: the traces match.
