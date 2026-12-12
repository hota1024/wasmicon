// Which view (visual or text) each wasmicon.toml editor shows; commands set it from outside the editor.

import { create } from "zustand";

export type ManifestMode = "visual" | "text";

interface ManifestUiState {
  modes: Record<string, ManifestMode>;
  setMode(path: string, mode: ManifestMode): void;
}

export const useManifestUi = create<ManifestUiState>()((set) => ({
  modes: {},
  setMode: (path, mode) => set((s) => ({ modes: { ...s.modes, [path]: mode } })),
}));

/** The view of `path`; visual unless the user chose text. */
export function useManifestMode(path: string): ManifestMode {
  return useManifestUi((s) => s.modes[path] ?? "visual");
}
