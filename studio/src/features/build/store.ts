// Build state shared with the editor (markers), the Problems panel and the device toolbar.

import { create } from "zustand";
import type { BuildResult, Diagnostic } from "../../core/build/types";

export type BuildStatus = "idle" | "building" | "succeeded" | "failed";

interface BuildState {
  status: BuildStatus;
  /** Diagnostics of the last build. The editor turns them into Monaco markers. */
  diagnostics: Diagnostic[];
  /** Build panel lines of the last build. */
  log: string[];
  last: BuildResult | null;
  /** Project id the last result belongs to, so a result never leaks into another project. */
  projectId: string | null;
  /** Fingerprint of the sources the last result was built from; flashing rebuilds when it differs. */
  signature: string | null;
  /** When the last build finished (ms since the epoch). */
  finishedAt: number | null;

  start(projectId: string): void;
  appendLog(line: string): void;
  finish(result: BuildResult, signature?: string): void;
  reset(): void;
}

export const useBuild = create<BuildState>()((set) => ({
  status: "idle",
  diagnostics: [],
  log: [],
  last: null,
  projectId: null,
  signature: null,
  finishedAt: null,

  start: (projectId) => set({ status: "building", log: [], diagnostics: [], projectId, signature: null }),
  appendLog: (line) => set((s) => ({ log: [...s.log, line] })),
  finish: (result, signature) =>
    set({
      status: result.ok ? "succeeded" : "failed",
      last: result,
      diagnostics: result.diagnostics,
      signature: signature ?? null,
      finishedAt: Date.now(),
    }),
  reset: () =>
    set({ status: "idle", diagnostics: [], log: [], last: null, projectId: null, signature: null, finishedAt: null }),
}));
