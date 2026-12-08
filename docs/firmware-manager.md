# Firmware manager design (`wasmicon fw`)

Created: 2026-10-29. Brought up to date with main on 2026-11-30 (the JIT tier, the boards
added since, `picotool load -F`).
Status: **adopted by the owner on 2026-11-30, with every question of docs/TODO.md §8-1 ...
§8-11 decided as recommended** (docs/decisions.md A-15). Partly implemented: the release
job, `fw install` / `list` / `flash` / `current`, the build ID embedded in the firmware and
the `[firmware]` pin, the display backend features and `fw build` (§8) exist;
`fw build --backends auto` and `fw list --remote` do not, no release has been published, and the board side has barely
run on hardware. The
remaining work and the stages live in docs/TODO.md §8 only. docs/app-workflow.md was
changed in the places listed in §11.
Related: docs/app-workflow.md §3.8, §4.3, §4.5, docs/device-layer.md §5.1,
docs/verification-report.md §10, docs/decisions.md A-14, docs/TODO.md §5-7, §5-8

---

## 1. Why

Today every user builds the firmware by hand in each port's workspace
(`cargo build --release`, or `ports/esp32s3/build.sh` with espup for the Xtensa
target). The CLI writes the app, config and assets slots, but it neither builds nor
flashes firmware. docs/app-workflow.md §4.5 already says that app authors should not
build firmware and that firmware is a release deliverable with a manifest, but no
part of that exists.

Two newer needs make it larger than a download:

- **Backends.** The device layer puts device drivers in the firmware
  (docs/device-layer.md §5.3). Every backend of a port is compiled in, whether an
  app uses it or not, because the backend is chosen at run time from the config
  slot. That costs only flash today (one or two display backends), but it grows with
  each device interface. Users who need a smaller firmware, or a backend that is
  still experimental, need their own build.
- **Versions.** A project that compares traces across boards (docs/decisions.md D-10)
  needs the same firmware on every board, and a way to go back to an older one.

The proposal: a firmware manager in the CLI, in the style of `mise` or `nvm`.
Common firmware is downloaded from GitHub Releases; a firmware with a chosen set of
backends is built locally and managed the same way.

## 2. What differs from a toolchain manager

`nvm use` changes which binary the shell runs. Here **the active firmware is the
one in the board's flash**, not anything on the host. So:

- The source of truth for "what runs" is the board, and reading it is a problem of
  its own (§6).
- Switching a version means flashing, which takes time and can break another
  project's setup on the same board. The CLI never flashes firmware as a side
  effect; only `fw flash` does.
- Several boards can be connected, and the flashers address them differently: an
  ESP chip by its serial port (`espflash --port`), a Pico in BOOTSEL by its USB
  serial number (`picotool --ser`). `deploy` and `assets write` take `--ser` and pass
  it to every picotool call (`load -F` reboots a running rp2350 firmware into BOOTSEL
  through its reset interface, docs/decisions.md A-11); without it picotool takes the
  one board it finds and refuses when it finds several. `fw flash` takes the same
  selectors.

## 3. Compatibility and identity are separate questions

docs/app-workflow.md §3.8 says compatibility is not one version number: the ABI, the
board profile, the role names, the protocol and the slot format are separate axes,
and the firmware version is provenance only. **This design keeps that.**

- **Can this app run on this firmware?** Judged per axis, by `check` and `deploy`,
  as today. The version is never an input to this question.
- **Is this the firmware the project asked for?** Asked only when the project pins a
  build (§5). It compares build IDs (§4), not versions, and it is a reproducibility
  guard the project opted into, not a compatibility verdict. A pin never makes an
  incompatible firmware pass the axes, and an unpinned project is never stopped by a
  version.

What changes is where `check` reads the axes from (§7), and the sentence of
docs/app-workflow.md §3.8 that says no firmware package manager is needed. The
reasoning behind that sentence stays; the manager adds installation and pinning on
top (docs/TODO.md §8-1).

## 4. Build ID

The version alone does not name a firmware. docs/app-workflow.md §3.8 already keys
the manifest and the cache by **board x version x variant**, where the variant was
`trace` on or off. The JIT tier is a second variant feature (`jit`, off by default,
docs/decisions.md A-14), so the variant is now the pair. Local builds add the backend
set and the source. A **build ID** names all of it:

| Part | Release | Local build |
|---|---|---|
| Board profile | `esp32s3`, `esp32s3-psram`, `esp32s3-lcd2`, ... | the same |
| Version | the release tag, `0.3.1` | the version of the source, `0.3.1` |
| Variant | `trace` or `notrace`, each with or without `jit` | the same |
| Backends | every backend of the port | the chosen set |
| Source | the tag | a commit; a dirty tree has no build ID (§8) |

- **What `trace` means per board family.** On the RP2350 / RP2040 the trace goes to
  UART0. On the ESP32-S3, -C5 and -P4 it goes over RTT through the chip's
  USB-Serial-JTAG, read with probe-rs (docs/decisions.md A-16); the RTT capture of
  `deploy --monitor` and `monitor --board` takes the firmware's ELF from the installed
  build the board names (§6). The ESP feature `trace-uart` keeps the trace on UART0 for a
  board read through a USB-serial adapter. It is not a variant: its build ID still says
  `trace`, so the ID does not tell the two apart.
- **The default variant is `notrace`** (the owner, 2026-12-04; docs/decisions.md A-20):
  Wasmicon puts speed first. A port built with its default features is that variant, and
  `fw install` takes it when no `--variant` is named (`notrace+jit` for a `[runtime] jit`
  project). `trace` is for the determinism check (docs/decisions.md D-10) and debugging:
  `deploy --monitor` and `monitor --board` refuse a `notrace` build before anything is
  flashed and name `fw install --variant trace`. A release still ships all four variants
  (§9), built the same way. The fix keeps the JIT the firmware or the app's
  `[runtime] jit` has (`trace+jit`); it names the board's release only when that release
  is installed, since a build by hand names itself `+dev`, never a release, and then the
  build of the port comes first; for a capture of an ESP32 board's
  UART0 it names `trace-uart`, which no release ships, or the RTT capture.
- **Written form.** `0.3.1/esp32s3/trace` or `0.3.1/esp32s3/trace+jit` for a release;
  `0.3.1+local.<hash>/esp32s3/trace` for a local build, where `<hash>` covers the
  commit and the backend set; `0.3.1+dev/esp32s3/trace` for a build by hand in a port's
  workspace (docs/TODO.md §8-13). Releases carry both JIT variants (docs/TODO.md §8-11).
- **The firmware reports its build name and ID** (implemented 2026-11-30). The build
  script (`ports/common/build/git.rs`) takes the build name (`0.3.1` or
  `0.3.1+local.<hash>`, at most 31 bytes) from `WASMICON_BUILD`, which the release job
  and `fw build` set, with `<CARGO_PKG_VERSION>+dev` for a hand build, and
  derives the ID `<profile>/<variant>` (`esp32s3-psram/trace+jit`) from the port and
  its features; each port asserts at compile time that the ID names its profile. Both
  go in the identity line (`fw=`), in the ESP app descriptor (`version` and
  `project_name`, at the start of the image) and in the Pico binary info (program
  version and name, which `picotool info` prints for a file or a board in BOOTSEL).
- **One version for every port** (docs/TODO.md §5-8). Each port is its own workspace
  (docs/decisions.md A-09) and carries its own `version = "0.1.0"`. The release job
  has to fail when any port's version differs from the tag; nothing enforces it
  today (docs/TODO.md §8-3).

## 5. Pinning a build in a project

```toml
[firmware]
version = "0.3.1"
variant = "notrace"   # default (docs/decisions.md A-20)
```

- Optional. Without it, `deploy` behaves as today.
- **The JIT is not a pin key.** `[runtime] jit = true` (docs/decisions.md A-14) already
  says the app wants a firmware with the tier, so `fw install` / `fw flash` of the pin
  take the `+jit` variant for such a project, and `deploy` checks for it (§6).
- The board profile is not written here; it is the board `deploy` targets.
- With a pin, `deploy` reads the board's build ID (§6) before writing anything. If
  it differs, or cannot be read, `deploy` stops and names `wasmicon fw flash` as the
  fix (docs/TODO.md §8-5). Without a pin or `[runtime] jit`, `deploy` reads nothing
  and behaves as before (implemented 2026-11-30, `deploy::gate`).
- **A hand build is never the release** (docs/TODO.md §8-13): built in a port's workspace
  without `WASMICON_BUILD`, it names itself `0.1.0+dev/esp32s3/notrace`, so a pin on
  0.1.0 refuses it, and the RTT capture, which finds no installed ELF for it, asks for
  `--elf` and names the file the port's build leaves.
- **Pins name releases.** A local build exists only on the machine that built it, so
  a pin on it cannot be reproduced elsewhere, so a project pins releases only
  (docs/TODO.md §8-4).
- A global default (`~/.wasmicon/config.toml`) is the build that `fw flash` uses
  outside a project.

## 6. Reading the board's build ID

Besides the pin, reading the build ID settles the JIT check: without it `deploy` cannot
tell before writing whether the firmware has the tier an app with `[runtime] jit`
asks for, so it prints a note and lets `deploy --monitor` fail on the boot line
`this firmware has none` (docs/decisions.md A-14). With the build ID, `deploy` stops
before writing and names `wasmicon fw install` / `fw flash` of the `+jit` variant.

`deploy` and `fw current` need the build ID of the firmware on the board. The
identity line cannot give it on every board today:

- It is printed once, at boot: on UART0, and on the ESP32 boards on the RTT trace
  channel too. `info` over USB is stage 2 (docs/app-workflow.md §3.8) and does not
  exist yet.
- On the Pico family the trace UART is UART0 behind a separate USB-serial adapter,
  and the firmware does not run while the board is in BOOTSEL for `picotool`.
- On the ESP32 boards reading it means a reset, which runs the old app once.

The alternative is to read the firmware image in the flasher session that writes
the slot, with no firmware running:

- ESP32-S3, -C5, -P4: the ports embed `esp_app_desc!()`, whose version field can
  carry the build name; `espflash read-flash` reads it.
- Pico family: picotool binary info (`picotool info`), with the build name added as
  an entry.

The CLI reads it in the flasher session, because that works in the state `deploy`
already puts the board in, and `deploy` with a pin stops when it cannot be read
(docs/TODO.md §8-6).

## 7. `check` reads the manifest, not a constant

`check --board` judges the board profile and the device backends against `Profile`
constants compiled into the CLI (`ports/common/src/profile.rs`). That holds while every
firmware of a board is built the same way. A local build without the `ili9341`
backend would pass `check` and fail on the board. The firmware cannot fix this by
itself either: `identity::describe` builds the identity line from the same constant.

So:

- **The manifest is the source.** It carries, per build ID, every axis of
  docs/app-workflow.md §3.8, the whole `Config` that docs/app-workflow.md §4.3 checks
  (memory pages, control, call and operand stack limits, arena, scratch), the slot
  formats, and the backends compiled in. The release job writes it; `fw build`
  writes the same for a local build.
- **The firmware's own profile follows its features.** `Interfaces::display_drivers`
  stays the list a release carries, which the CLI judges by. The firmware narrows it to
  what it was built with (`Interfaces::display_built` / `touch_built`, from
  `ports/common/src/backends.rs`): without one of its display drivers it does not link
  the `display` imports and drops `display` from `if=` in the identity line.
- **The identity line does not grow.** It names the build ID, and the CLI looks the
  manifest up by that. The line is assembled in a 256-byte buffer that truncates
  silently (`ports/common/src/identity.rs` says it stays under 232 bytes). The
  rp2350 example in that file is 206 bytes, and the `esp32s3-psram` line is longer;
  a tagged `git describe` and a `+local.<hash>` build name use most of the rest.
  `ports/common/tests/identity.rs` holds the longest line (`esp32s3-psram`, with
  ` jit`) under 232 bytes; at 228 bytes it leaves 4, so a longer build name needs
  that bound and the buffer revisited first.
- **Unknown build ID** (a hand build, or a manifest not on this machine): `check`
  falls back to the `Profile` constant, as today, and says so.
- **`deploy` checks the drivers the app opens** (`deploy::driver_gate`): when it reads
  the board's build (a pinned or `[runtime] jit` project, §5), it looks the build's
  manifest up and stops before writing when the app imports `display` or `touch` and the
  build has no driver of that interface at all (the app would not link), or lacks the
  driver its `[board.<name>.*]` table names. Without a manifest for the
  build it says the drivers were not checked. A release has every driver, so this stops
  only on a local build: it first did on the ESP32-S3 (docs/verification-report.md §83).
  A project with neither a pin nor the JIT is not read, so not checked (docs/TODO.md §8).
- **The CLI and the firmware are separate versions.** CLI 0.4.0 can flash firmware
  0.3.1. Fetching the right tag (§8) does not keep them in step; the manifest's slot
  and config formats do. `deploy` refuses a firmware whose manifest does not read the
  formats this CLI writes.

## 8. Local builds and backend features

- **`fw build`** (implemented 2026-12-07, `tools/wasmicon-cli/src/fw/local.rs`) builds one
  profile and variant (`--variant`, defaulting as `fw install` does), names it
  `<version>+local.<hash>` (§4; the hash is over the full commit and the sorted backend
  set, so every driver named one by one is the build without `--backends`), and stores
  the ELF with a manifest entry whose facts list only the drivers built in. All the
  profiles and variants of one name share its manifest in `~/.wasmicon/firmware/`, so
  `fw flash`, `fw list` (which says `local`), `deploy`'s checks and the RTT capture find
  it like a release. The ELF is copied out of the port's target as soon as cargo ends,
  and its SHA-256 taken from the stored copy, so another build in the same tree cannot
  swap it. A manifest is changed under a lock (`.lock` in its directory) and written
  before the ELF is renamed in. The build is `--locked`, so a stale lock file fails it
  instead of being rewritten. A build of an ID already stored with other bytes (a newer
  toolchain) is refused unless `--replace`: the board may still run the old one, whose
  ELF the RTT capture needs.
- **Version.** The manifest's facts (drivers, formats, config limits) come from the
  CLI's own profiles, not from the source built, so `fw build` stores only a source of
  the CLI's version; another version is built with that version's CLI.
- **Source.** The CLI is installed without the repository, so `fw build <version>` clones
  the tag `v<version>` into `~/.wasmicon/src/` (`WASMICON_FW_REPO` names another
  repository). A clone there is used again only when it is of that repository and at the
  tag. `--source <dir>` builds a working tree instead, for port developers; a version
  given with it must be the port's.
- **Dirty trees.** A dirty tree has no revision to hash, so two different dirty builds
  would get the same name. `fw build --source` of a tree with changes in `ports/`,
  `runtime/`, `wit/` or the root `Cargo.toml`, untracked files included, builds it as a
  build by hand
  (`+dev`): it can be flashed from where the port's build leaves it, but gets no build
  ID of its own, is not stored under `~/.wasmicon` and cannot be pinned. The tree is
  looked at again after the build; one that changed while it ran is not stored.
- **Backend features** (implemented). Each port has one feature per display backend of
  its profile (`backend-ili9341`, `backend-st7789`, and `backend-tab5` on the ESP32-P4),
  default on, next to `trace`, and forwards it to `ports/common`, which takes it with
  `default-features = false`. The touch backends come with their display's: the XPT2046
  shares the ILI9341's bus, and the Tab5's touch panel is the Tab5's. A backend left out
  is a type with no values in its place (`backends::Absent`, `ports/esp32p4/src/tab5_off.rs`),
  so none of its code is linked. A config slot entry that names it is still read: the
  roles stay, the boot line appends ` (not in this firmware)` to the entry, and the
  guest's `open` is `unsupported` when the build has another display driver. A build with
  none links no `display` imports, so an app that imports them fails to instantiate
  (`unknown import [unlinkable]` on the ESP32-S3, 2026-12-07). Cargo features are additive: a plain `--features`
  list cannot remove a default. So a build with fewer backends, by hand or by `fw build`,
  passes `--no-default-features` and lists what it keeps: the variant (`trace`, `jit`,
  both or nothing) and the chosen backends. `fw release-build` does the same with every
  backend of the profile (`fw::backend_features`).
- **Which backends `fw build` takes** (the owner, 2026-12-07; docs/TODO.md §8-14):
  every backend of the board by default, so a local build runs any app a release runs
  and the firmware stays one per board. `--backends <list>` names them by hand;
  `--backends auto` takes those of the project: a driver goes in when the app's Wasm
  imports its interface (`wasmicon:device/display`, `touch`) and the project's
  `[board.<name>.*]` table names it. That makes a firmware per app, so it is asked for,
  never the default. `deploy` never builds firmware; it stops before writing when the
  board's build lacks a driver the app opens (§7). Pins stay releases only (§5).
- **What leaving them out saves** (text, notrace, 2026-12-07): every display backend of
  the RP2350 9.7 KB, the ESP32-S3 10.6 KB, the ESP32-C5 9.3 KB, the ESP32-P4 31.3 KB
  (the Tab5 panel 21 KB of it). The default build grew by up to 0.8 KB, the note on the
  boot line; the RP2040, which has no display, shrank by 2.7 KB.
- **Features that are not backends** stay out of `fw build --features`:
  - `psram` selects a board profile (`esp32s3-psram`, 112 pages; `esp32p4-psram`), and
    `lcd2` the `esp32s3-lcd2` profile. `fw build --board esp32s3-psram` sets it; the
    result is stored under that profile, never under `esp32s3`.
  - `psram-direct-read`, `read-stats` and `hw-probe` are diagnostic builds. They are
    not managed by `fw`.
- **Tools.** `doctor` reports the tools for local builds (the Rust targets, espup for
  the ESP32-S3) as optional; they are not needed to flash a release.

## 9. Release deliverables

- **One version for every port** (§4), one release with all boards.
- **One firmware per board profile and variant, with every backend.** A backend costs
  flash only, so the release does not split by backend set. The JIT costs flash only
  too (about 34 KB of text), but the owner made it a feature so an interpreter-only
  firmware leaves it out, and a release ships both (docs/TODO.md §8-11).
- **Built in CI from the tag**, which needs the espup job of docs/TODO.md §5-7 for the
  ESP32-S3.
- **The manifest** carries, per file: build ID, sha256, size, `git describe`, the axes
  and `Config` (§7), and the backends.
- **What the file holds decides whether the slots survive** (§10). For the ESP chips
  the deliverable must carry the bootloader and the partition table, or a new board
  does not boot, and must not pad to the end of flash (docs/TODO.md §8-8).

## 10. Flash layout constraints

- **The firmware must end below the app slot**, which starts at `0x100000` on the
  Pico family and on the ESP32-S3 (`ports/common/src/profile.rs`).
  - On the ESP chips the app is placed at `0x10000`, the start of the `factory`
    partition (docs/verification-report.md §10), so the app image may be at most
    960 KiB, not 1 MiB.
  - The rule is on the end offset of the image, not its size.
  - The Pico ports refuse at boot when `__flash_binary_end` reaches the slot
    (`slot::SlotError::Overlap`), but by then the slot is overwritten. So their
    `memory.x` asserts it and the link fails. The ESP ports cannot assert it at link
    time (the link addresses are cache mappings), so their cargo runner,
    `tools/flash-esp.sh`, builds the image espflash would write and refuses one over
    960 KiB. `ports/common/tests/fw_end.rs` ties both literals to the profiles. The
    release job and `fw build` reuse these checks.
- **Flashing must not erase the slots.** On the ESP32-S3, `espflash flash` of the ELF
  erases only the app's sectors: a marker at `0x700000` survived it
  (docs/verification-report.md §10). That result does not cover a `.bin`: an image
  from `espflash save-image --merge` is padded with `0xFF` to the end of flash
  unless `--skip-padding` is given, and writing it erases the app, config and assets
  slots. The Pico family (UF2 and `picotool load`) has not been checked.
- **Going back across a config slot format.** An older firmware may not read a newer
  config slot (docs/device-layer.md §5.2 keeps version 1 for that reason).
  `fw flash` of an older build warns when the board's config slot is newer than that
  build's manifest reads.

## 11. Commands and layout

| Command | Does |
|---|---|
| `fw list` | The builds on this machine: build ID, origin (release or local) |
| `fw list --remote` | The releases on GitHub |
| `fw install <version> [--board <name>] [--variant <v>]` | Downloads release files and checks their sha256 against the manifest |
| `fw build <version> --board <name> [--backends <list> \| auto] [--source <dir>] [--replace]` | Builds a local firmware (§8): every backend of the board unless `--backends` names some, or `auto` takes those of the project; `--replace` replaces a stored build of the same ID with other bytes |
| `fw flash [<build>] [--board <name>] [--port <path> \| --ser <serial>]` | Flashes a firmware. Without a build, the project's pin (§5) |
| `fw current [--port <path> \| --ser <serial>]` | The project's pin and the board's build ID (§6), side by side |
| `fw uninstall <build>` | Removes a build from this machine |

Installed firmware lives in `~/.wasmicon/firmware/`, one directory per release laid out
as the release is (docs/TODO.md §8-7; `WASMICON_HOME` replaces `~/.wasmicon`):

```
~/.wasmicon/firmware/
  0.3.1/
    manifest.toml
    wasmicon-esp32s3-trace-0.3.1.elf
    wasmicon-esp32s3-trace-jit-0.3.1.elf
    wasmicon-rp2350-trace-0.3.1.elf
```

Every release file is an ELF: the ESP ones by §8-8, and the Pico ones too, because
`picotool load` takes an ELF and keeps the binary info `fw current` reads, and the CI
runner has no picotool to make a UF2 (an adopted default, docs/TODO.md §8). A file name
writes the variant's `+` as `-`, which release asset names need; the build ID keeps
it.

**What adopting this changed in docs/app-workflow.md** (docs/TODO.md §8-1, done on
2026-11-30):

- §3.8: the sentence "What is needed is not a firmware package manager", and under
  Uses, `flash --fw` and `fw list` showing the version on the device (here that is
  `fw current`).
- §4.2: the `flash --board X [--fw v]` and `fw list` rows of the command table.
- §4.5: `wasmicon flash --board X` and `flash --fw`.
- §4.6: the example under "Flash the firmware once".
- §5: the stage table's `flash` rows and `fw list` in stage 2.
