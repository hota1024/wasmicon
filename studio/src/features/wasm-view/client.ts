// Main-thread side of the disassembly worker: one shared worker, requests matched to replies by id.

import { WasmViewError, type WatResult } from "./convert";
import type { WorkerRequest, WorkerResponse } from "./worker";

let worker: Worker | null = null;
let nextId = 1;
const pending = new Map<number, { resolve: (r: WatResult) => void; reject: (e: Error) => void }>();

function getWorker(): Worker {
  if (worker) return worker;
  const w = new Worker(new URL("./worker.ts", import.meta.url), { type: "module" });
  w.onmessage = (e: MessageEvent<WorkerResponse>) => {
    const p = pending.get(e.data.id);
    if (!p) return;
    pending.delete(e.data.id);
    if ("result" in e.data) p.resolve(e.data.result);
    else p.reject(new WasmViewError(e.data.error.kind, e.data.error.message));
  };
  // A worker that failed to load (or crashed) answers nothing; fail every
  // pending request and start a fresh worker next time.
  w.onerror = (e) => {
    const err = new WasmViewError("invalid", e.message || "the disassembler stopped unexpectedly");
    for (const p of pending.values()) p.reject(err);
    pending.clear();
    w.terminate();
    if (worker === w) worker = null;
  };
  worker = w;
  return w;
}

/** Disassembles `bytes` in the worker. The bytes are copied, so the caller keeps its buffer. */
export function disassemble(bytes: Uint8Array): Promise<WatResult> {
  const id = nextId++;
  return new Promise((resolve, reject) => {
    pending.set(id, { resolve, reject });
    getWorker().postMessage({ id, bytes } satisfies WorkerRequest);
  });
}
