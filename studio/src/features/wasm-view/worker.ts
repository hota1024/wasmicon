// Web Worker that disassembles Wasm with wabt off the main thread, so large modules never freeze the workbench.

import { WasmViewError, type WasmViewErrorKind, type WatResult, wasmToWat } from "./convert";

export interface WorkerRequest {
  id: number;
  bytes: Uint8Array;
}

export type WorkerResponse =
  | { id: number; result: WatResult }
  | { id: number; error: { kind: WasmViewErrorKind; message: string } };

self.onmessage = async (e: MessageEvent<WorkerRequest>) => {
  const { id, bytes } = e.data;
  let response: WorkerResponse;
  try {
    response = { id, result: await wasmToWat(bytes) };
  } catch (err) {
    // Anything that is not a WasmViewError is a wabt crash on a module it
    // accepted; it is still reported as an invalid module, with its text.
    const kind = err instanceof WasmViewError ? err.kind : "invalid";
    response = { id, error: { kind, message: err instanceof Error ? err.message : String(err) } };
  }
  (self as unknown as Worker).postMessage(response);
};
