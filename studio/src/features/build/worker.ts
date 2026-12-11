// Web Worker that runs the AssemblyScript compiler off the main thread, so the editor stays responsive.

import { compileAssemblyScript, type CompileInput, type CompileOutput } from "./compile";

export interface WorkerRequest {
  id: number;
  input: CompileInput;
}

export type WorkerResponse = { id: number; output: CompileOutput } | { id: number; crash: string };

self.onmessage = async (e: MessageEvent<WorkerRequest>) => {
  const { id, input } = e.data;
  try {
    const output = await compileAssemblyScript(input);
    // A buffer may back more than one output; listing it twice makes postMessage throw.
    const transfer = [...new Set(Object.values(output.outputs).map((b) => b.buffer as ArrayBuffer))];
    (self as unknown as Worker).postMessage({ id, output } satisfies WorkerResponse, transfer);
  } catch (err) {
    (self as unknown as Worker).postMessage({ id, crash: err instanceof Error ? (err.stack ?? err.message) : String(err) } satisfies WorkerResponse);
  }
};
