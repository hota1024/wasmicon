# Console proposal (`wasmicon:hal/console`, replacing `wasmicon:hal/log`)

**Status: implemented 2026-12-06 on every recommendation of §8 (docs/decisions.md A-21); the
owner's answers to §8 are open (docs/TODO.md §5-12). Stages 0 and 5 of §9 passed on the
ESP32-S3, C5, P4 and the Pico 2 W (docs/verification-report.md §81).**

Created: 2026-12-06
It removes an interface from the HAL and adds one, and it changes the trace format, so it
needs the owner (`AGENTS.md`, "Ask the owner before"). The questions are in §8.
Related: docs/decisions.md A-11, A-12, A-16, A-18, A-19, A-20, D-05, D-10, docs/abi-spec.md
§4.2, §7, §9, §10, docs/app-workflow.md §3.5, §3.6, docs/guest-uart-proposal.md

---

## 1. Problem and owner idea

Today a guest has one way to reach the developer's PC: `wasmicon:hal/log`, which sends a line
out and takes nothing in. The line reaches the board's own USB port (docs/decisions.md A-18),
so "hello, world" over one USB cable already works, but an app cannot read a command, run a
small shell or take a setting from the PC.

The owner is considering (2026-12-06): remove `log` from the HAL, give the guest a byte stream
to the PC over the board's USB CDC port, and rebuild `log` as a library in the bindings on top
of that stream. The project has no users yet, so the ABI may change.

The owner first suggested reaching the USB CDC port through `wasmicon:hal/uart`. §7.1 explains
why this proposal gives the stream its own interface instead; the owner chose the name
`console` on 2026-12-06.

Four facts shape the design:

- **The console never waits for a PC** (docs/decisions.md A-18). A board that runs on its own,
  with no PC reading, must not stall in a `write`. The ports already drop a line that does not
  fit, whole, and count it (`ports/common/src/line_queue.rs`).
- **The trace must not depend on the PC** (docs/decisions.md D-10). If the result of a `write`
  depended on whether a PC was reading, the same app on two boards would trace differently.
- **The firmware shares the console.** The identity line, the slot lines, the JIT line and the
  trap reason go to the same port (A-18). The trap reason matters most, and it is written
  exactly when the guest can no longer write anything.
- **Reads are external input.** Like `uart.port.read`, every byte read must be in the trace, and
  the host must be able to replay a board's reads (docs/abi-spec.md §9).

## 2. WIT draft

New file `wit/console.wit`; `wit/log.wit` is deleted; `world app` imports `console` instead of
`log`. Inside the subset of docs/abi-spec.md §2: two plain functions, no resource.

```wit
package wasmicon:hal@0.1.0;

/// The board's console: a byte stream between the app and the developer's PC.
/// On a board it is the board's own USB serial port (USB CDC), the one that
/// `wasmicon monitor --console` reads; on the host it is the terminal.
/// The firmware writes its own lines (the identity, the trap reason) to the same
/// stream, always at the start of a line.
interface console {
    use types.{error-code};

    /// Sends `data` to the PC. Never waits for the PC: when no PC is reading, or
    /// the host's buffer is full, the whole of `data` is dropped and counted, and
    /// the count is shown to the PC later. The call behaves the same either way,
    /// so an app cannot tell whether anything was read. Bytes go out unchanged;
    /// end a line with "\r\n" for a plain terminal. Empty `data` does nothing.
    /// A write of up to 512 bytes fits on every board; a longer one may be dropped
    /// whole.
    write: func(data: list<u8>);

    /// Reads exactly `len` bytes (1 to 32) sent by the PC, waiting at most
    /// `timeout-ms` milliseconds for them; 0 takes them only if they are already
    /// buffered. When fewer than `len` bytes arrive in time, it returns `timeout`
    /// and consumes nothing. Bytes sent before the app started are discarded.
    /// In the Wasmicon ABI the returned `list<u8>` is written into a buffer the
    /// caller provides.
    read: func(len: u32, timeout-ms: u32) -> result<list<u8>, error-code>;
}
```

### 2.1 Why `write` returns nothing

`write` has no `result` (docs/abi-spec.md §4.3). An error a PC can cause (no PC, a full
buffer, a cable pulled mid-write) must not reach the guest, or the trace would differ between a
board with a PC attached and one without (§1). The only error left would be empty `data`, which
is harmless, so it is a no-op instead. A port without a console (the RP2040) drops every write;
the guest cannot tell.

### 2.2 Why `read` copies `uart.port.read`

The same reasons as docs/guest-uart-proposal.md §2.1 and §2.2: an exact-length read with a
timeout puts every byte in the trace and gives the same result on every board for the same
input; 32 bytes keeps each trace line short. An app that reads a line reads one byte at a
time. Two differences from the UART:

- **No `io`.** USB has flow control: while the port leaves a received packet unread, the
  device refuses further packets (it NAKs them) and the PC waits, so no byte should be lost.
  Whether each port's USB stack behaves so is stage 0 (§9).
- **No `open`.** There is exactly one console and it is always there, so nothing needs to be
  opened, and a `log` library and the app can share it without passing a handle around.

## 3. Lowering, traces and replay

### 3.1 Import table (docs/abi-spec.md §7 style)

### `wasmicon:hal/console@0.1.0`

| Import name | Core Wasm type | Notes |
|---|---|---|
| `write` | `(param i32 i32)` | `(data-ptr, data-len)` |
| `read` | `(param i32 i32 i32 i32 i32) (result i32)` | `(len, timeout-ms, buf, cap, len-out) -> ec` |

`read` errors, in this order on every port: `len` of 0, above 32 or above `cap` is
`invalid-argument` (docs/abi-spec.md §4.4); fewer than `len` bytes by `timeout-ms` is `timeout`.

The `wasmicon:hal/log@0.1.0` table is deleted. An app built against the old bindings fails at
instantiate with a link error naming `log` (docs/abi-spec.md §3.1).

### 3.2 Trace lines (docs/abi-spec.md §9)

```
> wasmicon:hal/console@0.1.0/write("[info] sensor-display start\r\n")
<
> wasmicon:hal/console@0.1.0/read(1, 1000)
< 0 [len=1 data=0x68]
```

- **`write` traces its bytes as escaped text**, the way `log` did (`HostFn::LogLog` in
  `ports/common/src/lib.rs`). The general `list<u8>` rule (hex; beyond 32 bytes the first 16
  and a CRC-32) would make every log message over 32 bytes unreadable in the trace. This is a
  change to docs/abi-spec.md §9 and needs the owner (§8 Q3).
- **A long write is folded, not cut.** A trace argument has 160 bytes on every port (`LINE`
  in `ports/common/src/lib.rs`), and `log` lost whatever ran past it. So text whose escaped
  form is longer than 120 characters is traced as its first 32 bytes, escaped, then
  `"..len=<n> crc32=<hex>` (found while implementing, 2026-12-06): a `[info]` line of about
  110 characters still shows whole, and a longer one still compares across boards.
- **`read` follows the general rule**: the bytes go in the result as
  `len=<n> data=<hex>`, as for `uart.port.read`.
- `write` has no result, so its result line is a bare `<`, as for `log` today
  (docs/app-workflow.md §4.6 shows one).

### 3.3 Where the console output goes

| Where | Today (`log`) | Proposed (`console.write`) |
|---|---|---|
| Board USB console | `[wasm] <message>\r\n` per call | The bytes, unchanged |
| Board UART0, no trace on it | `[wasm] <message>\r\n` (A-18) | The bytes, unchanged (§8 Q4) |
| Board UART0 carrying the trace | `[wasm] <message>\r\n` beside the trace | Nothing. The trace carries the bytes (§3.2) |
| Board RTT (trace build) | Firmware lines only | Unchanged |
| Host `wasmicon run` | `[wasm] <message>` on stdout | The bytes on stdout; with `--trace`, on stderr |

UART0 and the host's stdout with `--trace` carry the trace. `trace diff` keeps every line that
starts with `>` or `<` (`tools/wasmicon-cli/src/trace.rs`); today the `[wasm] ` prefix keeps
guest text from looking like a trace line. Raw bytes have no such prefix, so a guest that
writes `> x` at the start of a line would forge a trace line. So the console output stays off
every stream that carries a trace (§8 Q4).

UART0 carries the trace only in a trace build: the RP2350 and RP2040 `trace` builds and the ESP
`trace-uart` builds (docs/decisions.md A-16). The default build has no trace (A-20), and there
UART0 keeps a copy of the console output, as it keeps the `log` lines today. Without that copy
the RP2040, which has no USB console, would show no guest output at all, and a default build
read through the Freenove board's `USB-UART` port or a Pico's adapter would show only firmware
lines.

### 3.4 Replay on the host

`wasmicon run` reads the console from stdin, and `wasmicon run --console-replay <file>` from a
board's reads, extracted by `wasmicon trace replay --console` in the `--uart-replay` format
(one line per read: the bytes, or `timeout`). With stdin at end of file, or not open, a read
returns `timeout` at once, without waiting out `timeout-ms` (as the host's UART mock does), so
CI runs stay deterministic and quick. A host read while the
terminal types is real input and makes the trace depend on what was typed, as it should.

## 4. The firmware's lines on a byte stream

The ports' console queue (`LineQueue`, docs/decisions.md A-12) holds whole lines, each with a
`u16` length, and keeps its last 256 bytes for firmware lines. It becomes a queue of chunks:

- **One `write` is one chunk.** A chunk that does not fit is dropped whole and counted, as a
  line is today. A `write` longer than the queue minus the firmware reserve is always dropped:
  the ESP ports' queue is 1 KiB (`USB_QUEUE_LEN`), so about 760 bytes fit an empty one, and the
  RP2350's is 8 KiB (`QUEUE_LEN`), about 7.9 KiB. The WIT promises at least 512 bytes. A guest
  that wants longer output writes it in parts.
- **The dropped count becomes a count of writes**:
  `wasmicon: usb console dropped <n> writes`.
- **A firmware line always starts a line.** The queue remembers whether the last guest byte
  queued was `\n`. If not, the firmware writes `\r\n` before its line. A guest that ends its
  lines does not see the extra line break; a guest that does not (a progress bar, a prompt)
  sees its partial line ended by the firmware, which is the one way the trap reason can be
  read at all.
- **A session that ends in the middle of a chunk** sends the chunk again from its start in
  the next session, as `LineQueue::restart` does for a line today.

## 5. Receive path per port

| Port | Today | Proposed |
|---|---|---|
| RP2350 | The console's OUT endpoint is read and dropped in `USBCTRL_IRQ` (`Console::endpoint_out`, `ports/rp2350/src/usb.rs`) | Read into a 256-byte ring. When the ring has no room for a packet, leave the endpoint unread, so the device NAKs and the PC waits. Found while implementing: rp235x-hal 0.4.0 clears an OUT endpoint's BUFF_STATUS bit only when the packet is read, so an unread packet keeps `USBCTRL_IRQ` pending for good. So an app that reads gets the endpoint's per-buffer interrupt turned off (`EP_CONTROL.INTERRUPT_PER_BUFF`, again after every bus reset) and the endpoint is read by polling: in the interrupt, after every line, and on every read. An app that does not read keeps the old path |
| ESP32-S3 / C5 / P4 | `TxFifo::discard_input` drops what the PC sent, at most one packet per poll (`ports/common/src/fifo_console.rs`) | Move bytes from the 64-byte receive FIFO into a 256-byte ring when the port polls (every line, every `sleep`, every `read`). When the ring is full, leave the FIFO alone, so the hardware NAKs (stage 0, §9). The P4 cannot use an interrupt (docs/TODO.md §1.3.2), so polling is the only path there anyway |
| RP2040 | No USB console | `write` drops, `read` waits and returns `timeout` |
| Host | stdout | stdin, or `--console-replay` (§3.4) |

Input is kept only for an app that imports `console.read`. For any other app the ports keep
discarding it, so a PC terminal that types into a board never stalls (the reason the ports drop
input today). At instantiate the ring is emptied, so bytes typed for an earlier app do not reach
the next one.

### 5.1 The ESP control channel

docs/app-workflow.md §3.5 plans the CLI's control channel (§3.6, `WMCN` frames) on the ESP's
USB-Serial-JTAG, which has one fixed CDC interface (docs/decisions.md A-11). A-11 also says that
frames never share a port with lines. If the guest reads that interface, a control frame and
guest input arrive on the same bytes.

The channel does not exist on the ESP ports yet: `deploy` goes through `espflash` and the ROM
bootloader, and `fw current` reads flash the same way. The RP2350 is not affected: its control
channel is a separate CDC interface. Two ways forward (§8 Q5):

- **(a) The guest owns the ESP console's input.** A later ESP control channel must use another
  path (Wi-Fi, or the firmware recognizing the `WMCN` magic while no app reads; the frame has a
  magic and a CRC-32, docs/app-workflow.md §3.6).
- **(b) The firmware filters `WMCN` frames out of the input stream now**, before they reach the
  ring. Costs a small parser in every ESP port for a channel that does not exist yet.

## 6. The `log` library

`log` moves to each language's bindings, hand-written, not generated:

- Rust: `wasmicon_hal::log::{error, warn, info, debug}` keep their names and signatures, so an
  app's source does not change. AssemblyScript: `log.info(...)` in `bindings/assemblyscript`.
  C: `wasmicon_log_info(...)` in `bindings/c/wasmicon_hal.h`.
- A message goes out as `[<level>] <message>\r\n`, with `<level>` one of `error`, `warn`,
  `info`, `debug`.
- **One write when it fits a 256-byte buffer, three otherwise.** The Rust and C guests have no
  heap (`bindings/rust/src/hal.rs` passes the `&str` straight to the host today), so joining
  the prefix, the message and `\r\n` takes a fixed buffer on the stack. A message whose line
  fits 256 bytes is copied into it and written once, so the line is dropped or sent whole
  (§4). A longer one is written as three: the prefix, the message, `\r\n`. The AS binding has
  a heap but follows the same rule, because the Rust and AS versions of an app must trace the
  same (`ports/host/tests/apps.rs`, `sensor_display_rs_and_as_agree`). No message is cut.
- The host and the CLI no longer know a message's level. Filtering or coloring by level would
  have to parse the text; nothing does that today.

## 7. Alternatives considered

### 7.1 USB CDC as an index of `wasmicon:hal/uart` (the owner's first idea)

Rejected because the UART's contract does not fit a USB port:

- `open` takes `baud`, `parity` and `stop-bits`, which a USB CDC port does not have, and
  `flush` waits until bytes "have left the TX pin".
- `uart.port.write` waits until the bytes are in the transmit FIFO; the console must never wait
  (§1). The same call would wait on one index and drop on another.
- Index 1's pins come from `[board.<name>.uart.1]`, and `check --board` refuses an app that
  imports `uart` without it (docs/decisions.md A-19). A USB port has no pins, and its index would
  have to be the same on every board and the host.
- `port` is a resource opened once, so a `log` library and the app would compete for it.

The two can still look alike to an app: a guest library can offer one `Read` / `Write` style
type over both, so a shell written once runs on the UART or on the USB console (§8 Q8).

### 7.2 Keep `log`, add `console` for input only

Smaller change, but output then has two paths with different rules, and a guest that echoes
input mixes them. Not recommended.

### 7.3 `write` as `string`

The trace would print it as text with no special rule, but the Rust binding takes `&str`, so
binary output (a protocol, raw bytes) needs a conversion. Not recommended; §3.2's trace rule is
the smaller cost.

## 8. Questions for the owner

Each has a recommendation; the design above assumes it.

1. **Remove `log` and add `console` in `wasmicon:hal@0.1.0` without a version bump?**
   Recommended: yes. No app outside the repository exists; an old app fails at instantiate
   with a link error naming `log`. A bump to 0.2.0 would rename every import of every app for no
   user's benefit (docs/decisions.md D-05 only requires that the version match exactly).
2. **`write` without a `result`, dropping silently (§2.1)?** Recommended: yes, for D-10.
3. **Trace `console.write` data as escaped text in full (§3.2)?** Recommended: yes. Otherwise
   log messages over 32 bytes disappear from the trace.
4. **Where the console output goes besides the USB console (§3.3)?** Recommended: a copy on
   UART0 only when UART0 carries no trace (every default build), none beside a trace, and
   stderr for `wasmicon run --trace`. Raw bytes beside a trace could forge trace lines. The
   other choices: never on UART0 (the RP2040 and an adapter on a default build see no guest
   output), or always on UART0 with a `[console] ` prefix at each line start (safe beside a
   trace, but the port must track line starts and the copy differs from the USB bytes).
5. **ESP control channel (§5.1): (a) or (b)?** Recommended: (a), decide the ESP control
   channel's path when it is built.
6. **Keep input only for apps that import `read`, discard otherwise (§5)?** Recommended: yes.
7. **The `log` library's line format `[<level>] <message>\r\n`, written once up to 256 bytes
   and in three parts beyond (§6)?** Recommended: yes. The firmware's lines already end with
   `\r\n` (`ports/common/src/serial.rs`, `LINE_END`). The alternative, cutting long messages
   to fit the buffer, loses text silently.
8. **A common stream type over `uart.port` and `console` in the bindings (§7.1)?**
   Recommended: later, in a separate change, once an app needs it.

## 9. Stages and hardware verification

0. **Hardware questions the code cannot answer**, on each ESP chip and the Pico 2 W:
   does the PC wait (no bytes lost) when the firmware leaves the receive FIFO or endpoint
   unread for 10 s while the PC sends 4 KiB? Does the P4 keep up with a PC typing while the
   guest computes and polls only on host calls? Does opening the ESP port from a plain terminal
   (`screen`, `minicom`) reset the chip through DTR/RTS, as `tools/wasmicon-cli/src/console.rs`
   warns for the CLI's own reads?
1. **WIT and host**: `wit/console.wit`, generator, the four generated files, docs/abi-spec.md
   §7 and §9, host stdin/stdout, `--console-replay`, `trace replay --console`. The `log`
   library in the three bindings, `wasmicon new`'s templates, every app in `apps/`,
   `verify/usb-console/flood.wat`, `ports/host/tests/logesc.wat` and `blink.wat`, the CLI
   tests that hold log lines (`tools/wasmicon-cli/tests/monitor.rs`, `deploy.rs`, `trace.rs`,
   `fw.rs`), `tools/wasmicon-gen/tests/abi_spec.rs`, `verify/diff-traces.sh` and the `[wasm]`
   reasoning in the header of `tools/wasmicon-cli/src/trace.rs`, and the trace examples in
   docs/app-workflow.md §4.6 (`log(2, "sensor-display start")`).
2. **Ports, output**: `LineQueue` as a chunk queue (§4) with its tests, `Board::log` replaced
   by `Board::console_write`, `LineKind::Log` removed, the UART0 copy as §8 Q4 settles it.
   The identity line's `if=` list grows by 4 bytes (`log` to `console`), which uses all 4
   bytes `ports/common/src/identity.rs` says the longest line has to spare; `LINE_LEN` grows,
   or the test bound in `ports/common/tests/identity.rs` is checked again.
3. **Ports, input**: the RP2350 ring, the ESP rings (§5).
4. **CLI**: `wasmicon monitor --console` forwards stdin to the board, so it can be used
   interactively, and does not stop after 3 s of silence while stdin is a terminal.
5. **Hardware**: a hello world and an echo app (`apps/console-echo-rs`) on the Pico 2 W,
   ESP32-S3, C5 and P4; the echo app's trace on each board matches a host run fed the board's
   reads (`--console-replay`). A trap after an unterminated line shows the trap reason on a
   line of its own. docs/decisions.md A-18 is rewritten and a new A-entry records the owner's
   answers.
