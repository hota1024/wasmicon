# studio/

Wasmicon Studio: a browser development environment (React + TypeScript + Vite,
CSS Modules, Base UI, Monaco). Its own npm project with its own lockfile, kept out
of the root npm workspace. Remaining work and open questions: docs/TODO.md §10.

- Facts about boards and the scaffold are generated, never written in TypeScript:
  `src/generated/*.json` comes from `cargo run -p studio-data` (tools/studio-data,
  which reads `wasmicon_port::profile` and runs `new::create`). Regenerate after a
  profile or `new.rs` change; `cargo run -p studio-data -- --check` and its test fail
  otherwise.
- The picture of a board in the pin diagram comes from `tools/studio-data/layouts/<wiring>.toml`:
  the header pin order from the board maker's pinout, with the sources named in the file
  and every GPIO checked against the profile. A board whose pin order no source settles
  gets no layout (the GPIO grid), never a guessed one.
- The AssemblyScript bindings are read from `bindings/assemblyscript/assembly/` with
  Vite `?raw` imports. Never copy them into `studio/`.
- `assemblyscript` is pinned to the version in the root `package-lock.json`, so the
  in-browser build matches the `asc` CLI byte for byte (a test checks it).
- Device actions that do not reach a device are labeled simulated in the UI
  (`SimulatedBadge`). Do not fake device output in the terminals.
- UI strings go through i18next. Each feature owns `src/i18n/en/<feature>.json`;
  keys are `feature:key`. Command titles are keys too.
- Components use the shared controls in `src/ui/primitives.tsx` and the tokens in
  `src/styles/tokens.css`; no literal colors in component CSS.
- Layout: `src/core` (VFS, commands, build and device interfaces, board data),
  `src/state` (workbench and project stores), `src/ui` (workbench, primitives),
  `src/features/<feature>` (each feature's components, store and `commands()`),
  registered in `src/features/registry.ts`.
- What a flash writes comes only from `src/core/pack` (`planDeploy`), which runs the
  CLI's `deploy::decide` built for wasm32 (tools/studio-pack). Never build slot images
  or config slots in TypeScript.
- Verify from `studio/`: `npm ci && npm run typecheck && npm test && npx vite build`.
  Run it in the browser with `npm run dev` (Chrome or Edge).
