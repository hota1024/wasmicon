// Calls the CLI's deploy decision, built for wasm32 (tools/studio-pack), through its plain C ABI.
//
// The module has no imports and exports `memory`, `studio_pack_alloc`,
// `studio_pack_free` and `studio_pack_plan`. A plan returns one buffer: its
// total length (u32 LE), the JSON length (u32 LE), the JSON, then the region
// bytes back to back (tools/studio-pack/src/lib.rs, `encode`).

import type { FlashRegion } from "../device/types";

export interface DeployPlan {
  /** False when the check fails or the regions cannot be built; nothing may be flashed then. */
  ok: boolean;
  /** The check's findings and pack errors, as the CLI words them. */
  problems: string[];
  /** When the check fails: the `wasmicon check --board` report, line by line (no `[assets]` rows). */
  check: string[];
  /** Lines like the CLI's deploy summary (slot, roles, buses, uart). */
  summary: string[];
  /** The app slot, then the config slot. Empty when not ok. */
  regions: FlashRegion[];
  /** The build `[firmware]` pins on this board; `deploy` checks that the board runs it before writing. */
  pin: string | null;
  /** `[runtime] jit`: `deploy` refuses a board whose build has no JIT tier. */
  jit: boolean;
}

interface Exports {
  memory: WebAssembly.Memory;
  studio_pack_alloc(len: number): number;
  studio_pack_free(ptr: number, len: number): void;
  studio_pack_plan(app: number, appLen: number, manifest: number, manifestLen: number, board: number, boardLen: number): number;
}

interface RawPlan {
  ok: boolean;
  problems: string[];
  check: string[];
  summary: string[];
  regions: { what: string; offset: number; start: number; len: number }[];
  pin: string | null;
  jit: boolean;
}

/**
 * Plans with a fresh instance of `module`. A fresh instance per plan means a
 * trap (a Rust panic) never leaves a half-updated allocator behind for the
 * next call.
 */
export async function planWith(
  module: WebAssembly.Module,
  app: Uint8Array,
  manifest: string | null,
  board: string,
): Promise<DeployPlan> {
  const instance = await WebAssembly.instantiate(module, {});
  const x = instance.exports as unknown as Exports;
  try {
    const put = (bytes: Uint8Array): [number, number] => {
      const ptr = x.studio_pack_alloc(bytes.length);
      new Uint8Array(x.memory.buffer, ptr, bytes.length).set(bytes);
      return [ptr, bytes.length];
    };
    const enc = new TextEncoder();
    const a = put(app);
    const m = put(enc.encode(manifest ?? ""));
    const b = put(enc.encode(board));
    const res = x.studio_pack_plan(a[0], a[1], m[0], m[1], b[0], b[1]);
    // Read after the call: the memory may have grown, which detaches older views.
    const view = new DataView(x.memory.buffer);
    const total = view.getUint32(res, true);
    const jsonLen = view.getUint32(res + 4, true);
    const raw = JSON.parse(new TextDecoder().decode(new Uint8Array(x.memory.buffer, res + 8, jsonLen))) as RawPlan;
    const bytesAt = res + 8 + jsonLen;
    const regions = raw.regions.map((r) => ({
      what: r.what,
      offset: r.offset,
      // A copy: the instance and its memory are dropped after this call.
      bytes: new Uint8Array(x.memory.buffer, bytesAt + r.start, r.len).slice(),
    }));
    for (const [ptr, len] of [a, m, b, [res, total] as [number, number]]) x.studio_pack_free(ptr, len);
    return { ok: raw.ok, problems: raw.problems, check: raw.check, summary: raw.summary, regions, pin: raw.pin, jit: raw.jit };
  } catch (e) {
    if (e instanceof WebAssembly.RuntimeError) {
      return {
        ok: false,
        problems: [`the deploy planner stopped: ${e.message}`],
        check: [],
        summary: [],
        regions: [],
        pin: null,
        jit: false,
      };
    }
    throw e;
  }
}
