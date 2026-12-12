// The open project: its file system, open editors and unsaved buffers.
//
// Every feature reads and writes project files through this store, so an edit
// in the visual wasmicon.toml editor and one in the text editor share a buffer.

import { create } from "zustand";
import type { Vfs } from "../core/vfs/types";

export interface ProjectMeta {
  /** Stable id: the OPFS directory name, or a generated id for a local folder. */
  id: string;
  name: string;
  storage: "opfs" | "local";
}

/** Files opened with a viewer instead of the text editor. */
export function isBinaryPath(path: string): boolean {
  return /\.(wasm|bin|uf2|png|jpe?g|gif|psf|wad)$/i.test(path);
}

export interface Buffer {
  /** Current text in the editor. */
  text: string;
  /** Text last read from or written to the file system. */
  saved: string;
}

interface ProjectState {
  fs: Vfs | null;
  meta: ProjectMeta | null;
  /** Bumped whenever files are added, removed or renamed; the tree re-reads on change. */
  treeVersion: number;
  tabs: string[];
  active: string | null;
  buffers: Record<string, Buffer>;

  open(fs: Vfs, meta: ProjectMeta, initialFile?: string): Promise<void>;
  close(): void;
  openFile(path: string): Promise<void>;
  closeFile(path: string): void;
  /** Makes an open tab the active one (the dock reports a tab the user clicked). */
  setActive(path: string): void;
  /** Loads a file into a buffer without opening a tab (for the manifest editor and builds). */
  load(path: string): Promise<string>;
  setText(path: string, text: string): void;
  save(path?: string): Promise<void>;
  saveAll(): Promise<void>;
  isDirty(path: string): boolean;
  touchTree(): void;
}

export const useProject = create<ProjectState>()((set, get) => ({
  fs: null,
  meta: null,
  treeVersion: 0,
  tabs: [],
  active: null,
  buffers: {},

  async open(fs, meta, initialFile) {
    set({ fs, meta, tabs: [], active: null, buffers: {}, treeVersion: get().treeVersion + 1 });
    if (initialFile && (await fs.exists(initialFile))) await get().openFile(initialFile);
  },

  close() {
    set({ fs: null, meta: null, tabs: [], active: null, buffers: {} });
  },

  async load(path) {
    const b = get().buffers[path];
    if (b) return b.text;
    const fs = get().fs;
    if (!fs) throw new Error("no project open");
    const text = await fs.readText(path);
    set((s) => ({ buffers: { ...s.buffers, [path]: { text, saved: text } } }));
    return text;
  },

  async openFile(path) {
    // Binary files get a tab but no text buffer: their viewer reads the bytes
    // itself, and a buffer would let save write decoded text back over them.
    if (!isBinaryPath(path)) await get().load(path);
    set((s) => ({ tabs: s.tabs.includes(path) ? s.tabs : [...s.tabs, path], active: path }));
  },

  closeFile(path) {
    set((s) => {
      const i = s.tabs.indexOf(path);
      const tabs = s.tabs.filter((t) => t !== path);
      const active = s.active === path ? (tabs[Math.min(i, tabs.length - 1)] ?? null) : s.active;
      return { tabs, active };
    });
  },

  setActive(path) {
    if (get().active !== path && get().tabs.includes(path)) set({ active: path });
  },

  setText(path, text) {
    set((s) => {
      const b = s.buffers[path];
      return { buffers: { ...s.buffers, [path]: { text, saved: b?.saved ?? "" } } };
    });
  },

  async save(path) {
    const p = path ?? get().active;
    const fs = get().fs;
    if (!p || !fs) return;
    const b = get().buffers[p];
    if (!b) return;
    await fs.writeText(p, b.text);
    set((s) => ({ buffers: { ...s.buffers, [p]: { text: b.text, saved: b.text } } }));
  },

  async saveAll() {
    for (const p of Object.keys(get().buffers)) if (get().isDirty(p)) await get().save(p);
  },

  isDirty(path) {
    const b = get().buffers[path];
    return !!b && b.text !== b.saved;
  },

  touchTree() {
    set((s) => ({ treeVersion: s.treeVersion + 1 }));
  },
}));
