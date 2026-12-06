# Sensor proposal (`wasmicon:device/sensor`)

**Status: draft. Nothing here is approved or implemented.** The open questions are in
§8 and docs/TODO.md §9. The proposal changes a frozen decision (docs/decisions.md D-13),
so it waits for the owner (`AGENTS.md`, "Ask the owner before").

Created: 2026-12-07
Related: docs/decisions.md D-01, D-09, D-10, D-13, docs/device-layer.md §1, §2, §5, §7, §11,
docs/abi-spec.md §2, §4.4, §9, apps/README.md §1, docs/firmware-manager.md §8,
docs/TODO.md §8-9

---

## 1. Problem and owner direction

Wasmicon is to support many device drivers, sensors included. Today a sensor is driven by
the guest over `wasmicon:hal/i2c` (or `spi`, `gpio`): the SHT4x of the evaluation apps is
read and converted in the app (apps/README.md §1, docs/device-layer.md §1). Every app that
reads a sensor carries its own driver, in each of Rust, AssemblyScript and C, and runs it
in the interpreter.

The owner's direction of 2026-12-07:

- **A sensor that Wasmicon supports is read through a device API.** The host drives the
  chip and the guest reads values.
- **A sensor that Wasmicon does not support stays in the guest**, driven over the HAL as
  today. Nothing about that path changes.

An app moves from the second path to the first when its chip gains a backend. The HAL
stays as it is, so an app written against the HAL keeps working.

## 2. What this changes in docs/decisions.md D-13

D-13 admits an interface to `wasmicon:device` only for **devices that no HAL interface
reaches** (the Tab5's DSI panel; touch controllers on a bus a display backend holds,
docs/device-layer.md §11.1). An I2C sensor is reachable through `wasmicon:hal/i2c`, so
D-13 as written keeps it out.

Proposed wording (docs/TODO.md §9-1):

> Devices that no HAL interface reaches, and **sensors that Wasmicon supports**, get the
> device layer, the package `wasmicon:device`. The host owns the device and the guest uses
> it. A sensor that Wasmicon does not support is driven by the guest over the HAL. An
> interface enters only with at least two backends, counting the host mock, of which one
> runs on an evaluation board.

The two-backend rule loses its force for a generic sensor interface: once `sensor` has
the mock and `sht4x`, any further chip enters without a check. The gate moves to the
quantities (§3): a backend may only report a quantity the WIT defines, and a new quantity
is a WIT change, which already needs the owner (docs/TODO.md §9-2).

## 3. WIT draft

One generic interface. A sensor reports one or more **quantities**; the guest asks for a
set of them and gets one value per quantity from one measurement:

```wit
/// A sensor that the host drives (docs/sensor-proposal.md).
/// The host owns the chip: its bus, its commands and the conversion to units.
/// A sensor that Wasmicon does not support is driven by the guest over `wasmicon:hal`.
interface sensor {
    use wasmicon:hal/types@0.1.0.{error-code};

    /// What a sensor measures. Each value is an `s32` in the unit given here.
    flags quantities {
        /// Temperature in hundredths of a degree Celsius.
        temperature,
        /// Relative humidity in hundredths of a percent, 0 to 10000.
        humidity,
    }

    /// A sensor.
    /// `index` is the board's sensor number. The chip behind it comes from the board
    /// configuration in the device's config slot.
    resource device {
        /// Opens sensor `index`.
        /// Returns `unsupported` if the board has no sensor there, and `busy` if it is
        /// already open.
        open: static func(index: u32) -> result<device, error-code>;

        /// The quantities this sensor reports. Empty for an invalid handle.
        provides: func() -> quantities;

        /// Takes one measurement and returns the quantities in `which`.
        /// Each value is 4 bytes, an `s32` high byte first, in the order of the flags,
        /// lowest bit first. Blocks until the chip has converted.
        /// Returns `invalid-argument` if `which` is empty, `unsupported` if it names a
        /// quantity this sensor does not report, and `io` if the chip's data fails its
        /// check (a CRC, for example).
        read: func(which: quantities) -> result<list<u8>, error-code>;
    }
}
```

Why this shape:

- **Inside the subset of docs/abi-spec.md §2.** There is no `record` or `tuple`
  (docs/decisions.md D-01). `flags` and a `list<u8>` result are allowed, and `touch.panel.read`
  already returns its points as bytes through the caller buffer of docs/abi-spec.md §4.4.
- **One host call per measurement.** The SHT4x gives temperature and humidity in one
  transaction. One call per quantity would either measure twice or need a rule for which
  call measures. A host call is expensive and a guest polls in a loop.
- **Integers in hundredths.** No floating point crosses the ABI, and the SHT4x values are
  the ones apps compute today. The `sht4x` backend uses the formulas of apps/README.md §1,
  so an app that moves from its own driver to `sensor` shows the same numbers.
- **`provides` instead of a fixed set per index.** A guest can check what it got without
  knowing the chip.

Alternatives (docs/TODO.md §9-2):

- **One interface per kind** (`environment` for temperature / humidity / pressure,
  `motion` for acceleration / rotation). Each kind passes the two-backend rule on its own,
  so D-13 keeps more of its meaning. It costs a WIT interface, a generator run and a
  binding set per kind.
- **One interface per chip** (`sht4x`). A wrapper around one chip, which docs/device-layer.md
  §2 rules out.

Units of later quantities (pressure in pascals, acceleration in mm/s^2, ...) are chosen
when a backend needs them; each is a WIT change.

## 4. Configuration

As for `display` and `touch` (docs/device-layer.md §5.2, §11.3), the chip and its address
are board configuration in `wasmicon.toml`. The table key is the `index` that `open` takes:

```toml
[board.esp32s3.sensor.0]
driver = "sht4x"
i2c = 0          # bus index (docs/abi-spec.md §8)
address = 0x44   # optional: the driver's default address
```

- `deploy` writes an `@sensor0=` line to the config slot, in the next format version
  (version 7 added `@uart1=`, `ports/common/src/roles.rs`), and only when the app has a
  sensor entry for that board, so an older firmware keeps running every app without one
  (the rule of docs/device-layer.md §5.2).
- The slot body is at most 384 bytes. One sensor line is about 30 bytes; how many sensors
  fit next to a display, a touch panel, bus lines and roles is to be measured.
- `check` and `deploy` refuse an app that imports `sensor` on a board without a sensor
  entry, or whose entry names a driver the firmware lacks (docs/device-layer.md §6). The
  firmware refuses the same at boot and leaves the board without that sensor.
- The bus pins come from `[board.<name>.i2c.0]` as today (docs/abi-spec.md §8).

## 5. Sharing the I2C bus with the guest

Sensors usually share one I2C bus, and an app may drive a supported sensor through
`sensor` and an unsupported one over `wasmicon:hal/i2c` on the same bus. The display
backend's model, where the backend holds its bus for the whole run and the guest gets
`busy` (docs/device-layer.md §11.1), does not fit.

Proposed (docs/TODO.md §9-4):

- **One bus, two users.** The interpreter is single-threaded and every host call runs to
  completion, so the backend and the guest never use the bus at the same time. No lock is
  needed; what is needed is shared ownership.
- **Who opens and closes.** `ports/common` counts the users of each bus index. The first
  user opens it through `Board::i2c_open`, the last one closes it through
  `Board::i2c_close`. Today `Board::i2c_close` disables the peripheral and releases the
  pins (`ports/rp2350/src/board.rs`), so a guest `drop` must not reach it while a sensor
  is open.
- **Speed.** The guest's `open` picks a speed. A backend that needs a lower speed switches
  for its transaction and switches back, as the `xpt2046` backend does with its SPI clock
  (docs/device-layer.md §11.4). The guest's speed is what the guest sees.
- **The guest's own `open`.** It still returns `busy` when the guest already has the
  bus open, as today. It no longer returns `busy` because a sensor uses the bus.
- **The guest writing to the sensor's address.** Not prevented: the host cannot tell a
  driver from a mistake. A guest that sends commands to a chip the host drives can break
  the backend's reads, which then return `io`. Whether to refuse guest traffic to a
  configured sensor address is docs/TODO.md §9-4.

Not determined from the code: whether `Board::i2c_open` on the ESP ports can be called
again on an open bus to change its speed, as on the RP2350, which writes the timing on
every open. Stage 1 of §9 answers it.

## 6. Traces and determinism

The trace format of docs/abi-spec.md §9 does not change; this follows `touch`
(docs/device-layer.md §11.5):

- `sensor.device.read` is a read call. Its result carries `len=<n> data=<bytes>`, so a trace
  holds every value the guest read.
- **The backend's I2C traffic is not traced**, as for a display backend's SPI traffic
  (docs/abi-spec.md §9). An app traced on a board with the SHT4x and on the host mock
  with the same values replayed is identical.
- `wasmicon trace replay --sensor <log>` extracts the reads, and `wasmicon run
  --sensor-script` replays them on the host mock: one line per `read`, the values in
  decimal, or `io`.
- docs/decisions.md D-10 does not change: two runs match only when both get the same
  readings, and the replay gives the host those readings.
- An app that reads the SHT4x over the HAL traces I2C calls; the same app on `sensor`
  traces `sensor` calls. The two are different apps and do not compare.

The list of read calls in docs/abi-spec.md §9 gains `sensor.device.read`. `touch` was
added the same way without being a format change; docs/TODO.md §9-6 asks the owner to
confirm that.

## 7. Backends and the firmware size

| Backend | Boards | What the host does |
|---|---|---|
| `mock` | host | Replays a script (§6). Without one, reports fixed values: 25.00 C, 50.00 % |
| `sht4x` | every port with I2C (not the RP2040) | apps/README.md §1: command `0xFD`, waits 15 ms, reads 6 bytes, checks both CRC-8, converts with the formulas there |

With many drivers, a firmware with every backend no longer fits below the app slot
(960 KiB on the ESP chips, docs/firmware-manager.md §10). Sensor backends become Cargo
features like the display backends (docs/TODO.md §8-9), and `fw build` picks them. Until
`fw build` exists (stage 5 of docs/TODO.md §8), which sensor backends a release carries
is docs/TODO.md §9-7.

## 8. Questions for the owner

Each is an item of docs/TODO.md §9, with the recommended option first.

1. **§9-1 Change D-13** to admit supported sensors (§2). Recommended: yes, with the
   wording of §2.
2. **§9-2 Shape of the interface.** (a) one `sensor` with `quantities` flags (§3);
   (b) one interface per kind; (c) one per chip. Recommended: (a).
3. **§9-3 Values.** `s32` in hundredths for temperature and humidity, the apps/README.md §1
   formulas for the SHT4x. Recommended: as written.
4. **§9-4 Bus sharing** (§5): shared ownership with a count per bus, and guest traffic to
   a configured sensor address allowed. Recommended: as written.
5. **§9-5 Package version.** Add `sensor` to `wasmicon:device@0.1.0`, as `touch` was
   (docs/TODO.md §7-3). Recommended: yes, while the project has no users.
6. **§9-6 Trace.** `sensor.device.read` joins the read calls of docs/abi-spec.md §9; not a
   format change. Recommended: confirm.
7. **§9-7 Sensor backends in a release.** Every backend until the size forces the choice,
   then the backend features of docs/TODO.md §8-9. Recommended: as written.

## 9. Stages

1. **WIT, generator and bindings.** The recorded app hashes do not move (an app that
   imports no `sensor` links no new import). Answer §5's question on the ESP ports.
2. **Host.** The `mock` backend and its script, the trace rule, `trace replay --sensor`,
   `check` / `deploy` refusal, the bus count in `ports/common`, a demo app
   (`sensor-demo-rs`: reads both quantities and logs them) and host trace tests.
3. **`sht4x` on the ESP32-S3 and the Pico 2 W**, with `[board.<name>.sensor.0]` and the
   `@sensor0=` line. Pass = the demo's values match `sensor-display-rs` on the same
   board, the board's trace equals the host run with the reads replayed, and an app
   that also reads a second chip over `wasmicon:hal/i2c` on the same bus works (verified
   on hardware).
4. **A second chip** of another vendor, to check that the interface is not shaped around
   the SHT4x. Not required by D-13.

## 10. Changes to existing documents

Made together with the code that implements them, as docs/device-layer.md §8 does:

| Document | Change |
|---|---|
| docs/decisions.md D-13 | The wording of §2 |
| docs/decisions.md D-09 | The SHT4x stays the sensor of the HAL evaluation apps; through `sensor` it is one backend |
| docs/device-layer.md §1 | "Device knowledge (ILI9341 commands, SHT4x conversion) lives in the guest" names the exception for supported sensors |
| docs/device-layer.md §2 | The rule as changed, and the gate on quantities |
| docs/abi-spec.md §7 | A table for `wasmicon:device/sensor@0.1.0` |
| docs/abi-spec.md §9 | `sensor.device.read` in the list of read calls |
| docs/app-workflow.md §3.9, §4.7 | `[board.<name>.sensor.N]`, its checks and the config slot line |
| apps/README.md §1 | The formulas are also the `sht4x` backend's |
