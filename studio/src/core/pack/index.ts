// What `deploy` would write for an app on a board, computed by the CLI's own code built for wasm32.
//
// `npm run pack-wasm` (run before dev, build and test) builds tools/studio-pack
// and copies it to ./build/, which git ignores. The module is fetched on the
// first plan, not at startup.

import wasmUrl from "./build/studio_pack.wasm?url";
import { planWith } from "./engine";
import type { DeployPlan } from "./engine";

export type { DeployPlan } from "./engine";

let compiled: Promise<WebAssembly.Module> | null = null;

async function fetchModule(): Promise<WebAssembly.Module> {
  const res = await fetch(wasmUrl);
  if (!res.ok) throw new Error(`cannot load the deploy planner (${res.status} ${wasmUrl})`);
  return WebAssembly.compile(await res.arrayBuffer());
}

function packModule(): Promise<WebAssembly.Module> {
  compiled ??= fetchModule().catch((e: unknown) => {
    // A failed fetch is tried again on the next plan.
    compiled = null;
    throw e;
  });
  return compiled;
}

/** Uses these bytes as the planner instead of fetching it (Node, where there is no dev server). */
export function setPackWasm(bytes: Uint8Array): void {
  compiled = WebAssembly.compile(bytes as Uint8Array<ArrayBuffer>);
}

/**
 * Plans a deploy: checks `app` against `board` with the manifest text (or
 * none), then builds the app slot image and the config slot exactly as
 * `wasmicon deploy` does. An empty `board` takes the manifest's
 * `[defaults] board`.
 */
export async function planDeploy(app: Uint8Array, manifest: string | null, board: string): Promise<DeployPlan> {
  let module: WebAssembly.Module;
  try {
    module = await packModule();
  } catch (e) {
    const why = e instanceof Error ? e.message : String(e);
    return { ok: false, problems: [why], check: [], summary: [], regions: [], pin: null, jit: false };
  }
  return planWith(module, app, manifest, board);
}
