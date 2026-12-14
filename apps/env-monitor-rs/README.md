# env-monitor-rs

An environment monitor: an SHT40 (temperature, humidity) and a VEML7700
(ambient light) on one I2C bus, shown through `wasmicon:device/display`. The
same `.wasm` runs on the M5Stack Tab5's own panel and on an ILI9341 on the
ESP32-S3 or the Pico 2 W; the layout comes from the screen size.

Every second it reads both sensors, logs one line
(`T=25.63C RH=74.49% LUX=201.60`, `--` for a sensor that did not answer) and
redraws the values. A missing sensor shows `--` and is tried again every
round. After three rounds in a row with no sensor answering it shows
`SENSORS LOST` and ends.

## Wiring

Both sensors go on the same SDA / SCL: SHT40 at 0x44, VEML7700 at 0x10.

The app was written for the Adafruit SHT40 (4885) and VEML7700 (4162)
breakouts. Both have a 3.3 V regulator and level shifters, so they take 5 V
on VCC, and two STEMMA QT (Qwiic) connectors each, so they chain: board ->
SHT40 -> VEML7700. The Tab5's PORT.A is Grove, a different connector: it
needs a Grove to STEMMA QT / Qwiic cable (the wires go by function: GND,
VCC, SDA, SCL).

- **Supply voltage.** The SHT40 and the VEML7700 are 3.3 V parts. M5Stack
  Grove ports usually carry 5 V on VCC with 3.3 V signals (not checked on the
  Tab5's PORT.A). A module with its own regulator can take the Grove VCC; a
  bare breakout must be powered from 3.3 V instead.
- **Pull-ups.** SDA and SCL need pull-ups to 3.3 V. Many sensor modules carry
  them; check yours, and if it has none, add 10 kΩ (docs/TODO.md §1.4).

| Board | SDA | SCL | Display |
|---|---|---|---|
| M5Stack Tab5 (`esp32p4`) | PORT.A (Grove), GPIO53 | PORT.A, GPIO54 | its own panel |
| ESP32-S3 (`esp32s3`) | GPIO8 | GPIO9 | ILI9341, apps/lcd-demo-rs/README.md |
| Pico 2 W (`rp2350`) | GP4 | GP5 | ILI9341, apps/lcd-demo-rs/README.md |

On the Tab5, SDA is GPIO53 and SCL GPIO54, the opposite of the firmware's
default for `i2c.bus` 0; `[board.esp32p4.i2c.0]` in `wasmicon.toml` swaps
them, and `deploy` writes that to the config slot. A Tab5 firmware built
before the `fw` command showed nothing with this app and logged nothing over
USB; one built from v0.1.0-2-g9381269 ran it (`wasmicon fw build` / `fw flash`).

## Run

On the host, `run` replays `verify/env-monitor-replay.txt`: three rounds of
values, then three rounds with no sensor. The picture `--display-out` writes
is the last one, so it shows `--` and `SENSORS LOST`; that is the expected end
of the replay, not a failure.

```sh
cd apps && cargo build --release -p env-monitor-rs && cd env-monitor-rs
wasmicon run ../target/wasm32-unknown-unknown/release/env_monitor_rs.wasm \
    --display-size 720x1280 --display-out env.png     # host, replaying verify/env-monitor-replay.txt
wasmicon deploy --board esp32p4 ../target/wasm32-unknown-unknown/release/env_monitor_rs.wasm
```
