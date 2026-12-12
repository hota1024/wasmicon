# Wasmicon Studio

A browser development environment for Wasmicon apps. Create a project, edit it in
Monaco (with an optional Vim mode), assign pins in a visual `wasmicon.toml` editor,
build AssemblyScript in the browser, and talk to the board over its USB console or a
UART adapter.

Requires a Chromium-based browser (Chrome, Edge): Web Serial and the File System
Access API are not available in Firefox or Safari.

## Run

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
| Flashing an app or firmware | Simulated. Nothing is sent to the board |
| Firmware catalog | Simulated. No release is published yet |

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
