# Wasmicon Studio

A browser development environment for Wasmicon apps. Create a project, edit it in
Monaco (with an optional Vim mode), assign pins in a visual `wasmicon.toml` editor,
build AssemblyScript in the browser, and talk to the board over its USB console or a
UART adapter.

Requires a Chromium-based browser (Chrome, Edge): Web Serial and the File System
Access API are not available in Firefox or Safari.

## Run

`npm run dev`, `build` and `test` first build tools/studio-pack for wasm32, so the
Rust toolchain of this repository with its wasm32 target is needed
(`rustup target add wasm32-unknown-unknown`).

```sh
cd studio
npm ci
npm run dev        # http://localhost:5173
```

## What is real and what is simulated

| Part | State |
|---|---|
| Projects in browser storage (OPFS) or a local folder | Real. A project is what `wasmicon new --lang as` writes outside the repository; `wasmicon check` accepts its module and its `wasmicon.toml`. Building it with the `asc` CLI needs the bindings at `node_modules/@wasmicon/hal/`, which are not published yet (docs/TODO.md §10-1) |
| AssemblyScript build | Real, in a Web Worker. Byte-identical to the `asc` CLI on the scaffold (a test checks it) |
| Rust build | Not available: it needs a build server (docs/TODO.md §10-2) |
| USB console and UART terminals | Implemented over Web Serial; not yet run against a board (docs/TODO.md §10) |
| Visual `wasmicon.toml` editor and pin diagram | Real. The wiring checks are advisory; `wasmicon check` is authoritative |
| Deploy (an app to the board) | Implemented, not yet run on a board. Deploy is `wasmicon deploy`: build if needed, check, write the app and config slots and reset the board, with esptool-js over Web Serial (ESP32 boards) or PICOBOOT over WebUSB (RP2350). What is written comes from the CLI's own `deploy` code built for wasm32 (tools/studio-pack). A simulated deploy stays available without a board |
| Run | Deploy, then the Console attaches to the board's USB console (`wasmicon deploy`, then `wasmicon monitor --console`). After the write the browser no longer has the click it needs to show its port chooser, so Run opens only a port already granted with the board's USB IDs; otherwise the Console asks you to press Connect. Never simulated. Not yet run on a board |
| Flashing firmware (`wasmicon fw flash`) | RP2350: a firmware file you pick (ELF or UF2) over PICOBOOT, after its build ID and its end below the app slot are checked. ESP32 boards: a release's flash set (its `manifest.toml` with the bootloader, partition table and app image of one build, docs/TODO.md §8-8) with esptool-js, after the files, the build ID, the chip and its flash size are checked. Both implemented, not yet run on a board |
| Layout | Every editor and tool tab (Console, UART, Build, Problems) can be dragged to split the screen; the arrangement is saved per project |
| `.wasm` files | Shown as WAT (wabt, in a worker) |
| Firmware releases | Real: the releases the deployment serves under `firmware/` (below). Install downloads one build's files into the browser's Cache Storage and checks them against the release's `manifest.toml` (size, SHA-256), then the same checks as a picked file. Flash writes them as above. No release is published yet, so a deployment shows none. Studio does not read the board's firmware: "On the board" is the build it flashed in this session |

## Firmware releases

Studio reads the firmware releases from its own origin, so the browser needs no
CORS access to GitHub: `firmware/index.json` (`{"versions": [...]}`, newest first) and
`firmware/<version>/` with the release's `manifest.toml` and every file it lists
(`VITE_FIRMWARE_BASE` moves the directory). `scripts/firmware-site.mjs` lays them out
from release directories, checking every file against its manifest:

```sh
gh release download v0.3.1 -R hota1024/wasmicon -D /tmp/v0.3.1    # or fw release-build + fw manifest
node scripts/firmware-site.mjs --out public/firmware /tmp/v0.3.1
```

`npm run dev` and `vite build` serve and copy `public/firmware/` (git ignores it).

## Deploy

Studio is served by Cloudflare Workers as static assets only (`wrangler.jsonc`: no Worker
code, a missing file is a plain 404). `public/_headers` sets the caching: the hashed
files under `assets/` are immutable, `firmware/index.json` is revalidated.

The `studio` workflow (`.github/workflows/studio.yml`) deploys on a push to `main` that
touches Studio, after each firmware release, and by hand. It downloads every published
release, lays them out with `firmware-site.mjs`, builds and runs `wrangler deploy`. It
needs the repository secrets `CLOUDFLARE_API_TOKEN` (an API token with "Edit Cloudflare
Workers") and `CLOUDFLARE_ACCOUNT_ID`; without them it builds and does not deploy.

By hand, from `studio/` (`wrangler login` first; leave `public/firmware/` empty unless it
holds published releases, since the build copies it):

```sh
npm run build
npx wrangler dev        # the built site, as Workers serves it
npx wrangler deploy
```

## Layout

```
src/core/        VFS, command registry, build and device interfaces, board data
src/state/       workbench and project stores
src/ui/          workbench layout, shared controls
src/features/    editor, palette, manifest, build, terminal, device, project, firmware
src/generated/   board data and scaffold (cargo run -p studio-data)
src/i18n/en/     UI strings, one namespace per feature
```

Remaining work: docs/TODO.md §10.
