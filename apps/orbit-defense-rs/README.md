# orbit-defense-rs

A top-down shooter played on an Adafruit Mini I2C STEMMA QT Gamepad
(product 5743) and shown through `wasmicon:device/display`. It was made for
the M5Stack Tab5's 720x1280 panel; the field is drawn at a whole-number
scale chosen from the screen size, so it also runs on a 320x240 ILI9341.

## Rules

- A base sits in the middle of the field. Enemies come in from all four
  edges and fly straight at it; each one that reaches it costs it one of
  its 5 hit points.
- The ship has 3 lives. An enemy that hits it costs a life and is gone;
  the ship then blinks for 2 seconds and cannot be hit.
- Enemies: red grunts (10 points, one hit), small yellow runners (20 points,
  fast, one hit) and large purple tanks (50 points, three hits; the color
  lightens with each hit). Points are times the wave.
- Every 15 kills the wave goes up: enemies come more often and faster,
  runners from wave 2 and tanks from wave 3.
- The game ends when the base or the ship has nothing left.

## Controls

| Input | Action |
|---|---|
| Stick | Fly; the speed follows the push |
| A / B / X / Y | Fire right / down / up / left: toward the side of the pad the button sits on. Two buttons fire both ways |
| Select | Weapon: normal, rapid (twice the rate), spread (three shots, slower) |
| Start | Start, pause, start again after a game over |

## Wiring

As apps/pentafall-rs/README.md: the pad on `i2c.bus` 0 at 0x50, on PORT.A
of the Tab5 through a Grove to STEMMA QT cable, with the same note on the
supply voltage.

Without the pad the screen shows `NO GAMEPAD`; after 3 seconds without a
reading the app shows `PAD LOST` and ends.

## Run

On the host, `run` replays `verify/orbit-defense-replay.txt`, a short
scripted game generated from `verify/orbit-defense-input.txt` with
`verify/gamepad-replay.py`. The picture `--display-out` writes ends with
`PAD LOST` over the field.

```sh
cd apps && cargo build --release -p orbit-defense-rs && cd orbit-defense-rs
wasmicon run ../target/wasm32-unknown-unknown/release/orbit_defense_rs.wasm \
    --display-size 720x1280 --display-out orbit.png
wasmicon deploy --board esp32p4 ../target/wasm32-unknown-unknown/release/orbit_defense_rs.wasm
```

Booted on the Tab5 with the pad answering; play is not checked yet
(docs/TODO.md §1.3.2). A Tab5 firmware that predates the `fw` command shows
nothing, as with apps/env-monitor-rs.
