// UI state of the project feature that must outlive its components: dialogs and the explorer's expand state.
//
// The welcome screen unmounts when a project opens and the explorer unmounts
// on every side bar switch, so dialogs, expanded folders and the selection
// live here instead of in component state.

import { create } from "zustand";

/** A message for the error dialog: an i18n key of the project namespace and its values. */
export interface ProjectError {
  key: string;
  args?: Record<string, string>;
}

interface ProjectUiState {
  newOpen: boolean;
  /** OPFS project name waiting for delete confirmation. */
  deleteTarget: string | null;
  error: ProjectError | null;
  /** Bumped when the recent list may have changed. */
  recentVersion: number;

  expanded: string[];
  selected: string | null;

  setNewOpen(open: boolean): void;
  setDeleteTarget(name: string | null): void;
  showError(e: ProjectError | null): void;
  touchRecent(): void;
  setExpanded(paths: string[]): void;
  toggleExpanded(path: string, open?: boolean): void;
  select(path: string | null): void;
  resetExplorer(): void;
}

export const useProjectUi = create<ProjectUiState>()((set, get) => ({
  newOpen: false,
  deleteTarget: null,
  error: null,
  recentVersion: 0,
  expanded: [],
  selected: null,

  setNewOpen: (newOpen) => set({ newOpen }),
  setDeleteTarget: (deleteTarget) => set({ deleteTarget }),
  showError: (error) => set({ error }),
  touchRecent: () => set({ recentVersion: get().recentVersion + 1 }),
  setExpanded: (expanded) => set({ expanded }),
  toggleExpanded: (path, open) => {
    const has = get().expanded.includes(path);
    const want = open ?? !has;
    if (want === has) return;
    set({ expanded: want ? [...get().expanded, path] : get().expanded.filter((p) => p !== path) });
  },
  select: (selected) => set({ selected }),
  resetExplorer: () => set({ expanded: [], selected: null }),
}));
