// Per-file state of the wasmicon.toml editor that outlives a view: the view, the board being edited, and visual undo.
//
// Undo lives here, not in the component, because toggling to the text view
// unmounts the visual one. Monaco's own undo covers typing in the text view
// only; these stacks cover the visual edits.

import { create } from "zustand";

export type ManifestMode = "visual" | "text";

/** One visual edit: the buffer before it and the buffer it produced. */
export interface Step {
  before: string;
  after: string;
}

interface History {
  undo: Step[];
  redo: Step[];
}

/** Older steps are dropped beyond this; the text view still has its own undo. */
const MAX_STEPS = 100;

interface ManifestUiState {
  modes: Record<string, ManifestMode>;
  setMode(path: string, mode: ManifestMode): void;
  /** The `[board.<wiring>]` key the visual view edits, per file; absent means the status bar's board. */
  boards: Record<string, string>;
  setBoard(path: string, wiring: string | null): void;
  history: Record<string, History>;
  record(path: string, step: Step): void;
  /** Moves the newest step of one stack to the other and returns it; null when the stack is empty. */
  take(path: string, from: "undo" | "redo"): Step | null;
  clearHistory(path: string): void;
}

const EMPTY: History = { undo: [], redo: [] };

export const useManifestUi = create<ManifestUiState>()((set, get) => ({
  modes: {},
  setMode: (path, mode) => set((s) => ({ modes: { ...s.modes, [path]: mode } })),
  boards: {},
  setBoard: (path, wiring) =>
    set((s) => {
      const { [path]: _, ...rest } = s.boards;
      return { boards: wiring === null ? rest : { ...rest, [path]: wiring } };
    }),
  history: {},
  record: (path, step) =>
    set((s) => {
      const h = s.history[path] ?? EMPTY;
      return { history: { ...s.history, [path]: { undo: [...h.undo, step].slice(-MAX_STEPS), redo: [] } } };
    }),
  take: (path, from) => {
    const h = get().history[path] ?? EMPTY;
    const step = h[from].at(-1);
    if (!step) return null;
    const to = from === "undo" ? "redo" : "undo";
    set((s) => ({ history: { ...s.history, [path]: { ...h, [from]: h[from].slice(0, -1), [to]: [...h[to], step] } as History } }));
    return step;
  },
  clearHistory: (path) =>
    set((s) => {
      const { [path]: _, ...rest } = s.history;
      return { history: rest };
    }),
}));

/** The view of `path`; visual unless the user chose text. */
export function useManifestMode(path: string): ManifestMode {
  return useManifestUi((s) => s.modes[path] ?? "visual");
}
