# pentafall-rs

A falling-block puzzle with pentominoes, played on an Adafruit Mini I2C
STEMMA QT Gamepad (product 5743) and shown through
`wasmicon:device/display`. It was made for the M5Stack Tab5's 720x1280
panel; the layout comes from the screen size, so a 320x240 ILI9341 gets a
landscape version.

## Rules

- Pieces are the 18 one-sided pentominoes: the 12 free ones and the mirror
  images of the six that are not symmetric. A shape and its mirror image
  share a color.
- The well is 12 columns wide, 20 rows deep, and **wraps around**: a piece
  pushed off one side comes back in on the other, and a row is cleared when
  it is full all the way round. The dashed strips on both sides mark the
  seam.
- Clearing 1 to 5 rows at once gives 100, 300, 600, 1000 or 1500 points
  times the level; a soft drop gives 1 point per row and a hard drop 2. The
  level goes up every 10 rows, and the pieces fall faster with it.
- The game ends when a piece locks above the top or a new one has no room.

## Controls

| Input | Action |
|---|---|
| Stick left / right | Move; held, it repeats, faster at a full push |
| Stick down | Soft drop |
| A | Turn clockwise |
| B | Turn counter-clockwise |
| X | Hard drop |
| Y | Hold (once per piece) |
| Select | Preview of 3 or 1 next pieces |
| Start | Start, pause, start again after a game over |

## Wiring

The pad goes on `i2c.bus` 0 at 0x50 (both address jumpers intact). It has
STEMMA QT connectors and its own 10 kΩ pull-ups. The Tab5's PORT.A is
Grove: use a Grove to STEMMA QT cable, as for apps/env-monitor-rs. Adafruit
says to power the pad at the logic level of the board (3.3 V). M5Stack
Grove ports usually carry 5 V on VCC (not checked on the Tab5's PORT.A),
which the guide does not cover; check before plugging in.

| Board | SDA | SCL | Display |
|---|---|---|---|
| M5Stack Tab5 (`esp32p4`) | PORT.A, GPIO53 | PORT.A, GPIO54 | its own panel |
| ESP32-S3 (`esp32s3`) | GPIO8 | GPIO9 | ILI9341, apps/lcd-demo-rs/README.md |
| Pico 2 W (`rp2350`) | GP4 | GP5 | ILI9341, apps/lcd-demo-rs/README.md |

`[board.esp32p4.i2c.0]` in `wasmicon.toml` swaps the Tab5's SDA and SCL as
apps/env-monitor-rs does.

Without the pad the screen shows `NO GAMEPAD`; after 3 seconds without a
reading the app shows `PAD LOST` and ends.

## Run

On the host, `run` replays `verify/pentafall-replay.txt`: a short scripted
game that uses every control, after which the pad is gone, so the picture
`--display-out` writes ends with `PAD LOST` over the well. The replay is
generated from `verify/pentafall-input.txt`:

```sh
python3 verify/gamepad-replay.py verify/pentafall-input.txt verify/pentafall-replay.txt
```

```sh
cd apps && cargo build --release -p pentafall-rs && cd pentafall-rs
wasmicon run ../target/wasm32-unknown-unknown/release/pentafall_rs.wasm \
    --display-size 720x1280 --display-out pentafall.png
wasmicon deploy --board esp32p4 ../target/wasm32-unknown-unknown/release/pentafall_rs.wasm
```

Booted on the Tab5 with the pad answering; play is not checked yet
(docs/TODO.md §1.3.2). A Tab5 firmware that predates the `fw` command shows
nothing, as with apps/env-monitor-rs.
