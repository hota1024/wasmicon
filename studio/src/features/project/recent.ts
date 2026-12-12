// Remembers projects across sessions: local folder handles in IndexedDB, the last project and open times in localStorage.
//
// Folder handles cannot be serialized to localStorage; IndexedDB stores them
// with structured clone, which is the only way to reopen a local folder
// without picking it again. Every access is guarded: storage can be missing
// or blocked (private windows), and the welcome screen must still render.

import { opfsProjectsRoot } from "../../core/vfs/handle-fs";

export interface LocalEntry {
  id: string;
  name: string;
  handle: FileSystemDirectoryHandle;
  openedAt: number;
}

export interface LastProject {
  storage: "opfs" | "local";
  /** The OPFS directory name, or the local entry's id. */
  id: string;
}

export interface RecentProject {
  storage: "opfs" | "local";
  id: string;
  name: string;
  openedAt: number;
}

const DB = "studio.projects";
const STORE = "local";
const LAST_KEY = "studio.lastProject";
const OPENED_KEY = "studio.projectOpenedAt";

function openDb(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const req = indexedDB.open(DB, 1);
    req.onupgradeneeded = () => req.result.createObjectStore(STORE, { keyPath: "id" });
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  });
}

async function tx<T>(mode: IDBTransactionMode, fn: (s: IDBObjectStore) => IDBRequest<T>): Promise<T> {
  const db = await openDb();
  try {
    return await new Promise<T>((resolve, reject) => {
      const req = fn(db.transaction(STORE, mode).objectStore(STORE));
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => reject(req.error);
    });
  } finally {
    db.close();
  }
}

export async function listLocal(): Promise<LocalEntry[]> {
  try {
    return await tx<LocalEntry[]>("readonly", (s) => s.getAll());
  } catch {
    return [];
  }
}

export async function getLocal(id: string): Promise<LocalEntry | undefined> {
  try {
    return await tx<LocalEntry | undefined>("readonly", (s) => s.get(id));
  } catch {
    return undefined;
  }
}

export async function putLocal(entry: LocalEntry): Promise<void> {
  await tx("readwrite", (s) => s.put(entry));
}

export async function removeLocal(id: string): Promise<void> {
  try {
    await tx("readwrite", (s) => s.delete(id));
  } catch {
    // Nothing to clean up when storage is unavailable.
  }
}

/** The stored entry for the same folder, so reopening it keeps its id. */
export async function findLocalByHandle(handle: FileSystemDirectoryHandle): Promise<LocalEntry | undefined> {
  for (const e of await listLocal()) {
    try {
      if (await e.handle.isSameEntry(handle)) return e;
    } catch {
      // A handle whose folder vanished cannot be compared; skip it.
    }
  }
  return undefined;
}

function readJson<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    return raw ? (JSON.parse(raw) as T) : fallback;
  } catch {
    return fallback;
  }
}

function writeJson(key: string, value: unknown): void {
  try {
    if (value === null) localStorage.removeItem(key);
    else localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // Remembering is a convenience; losing it is harmless.
  }
}

export function readLast(): LastProject | null {
  const v = readJson<LastProject | null>(LAST_KEY, null);
  return v && (v.storage === "opfs" || v.storage === "local") && typeof v.id === "string" ? v : null;
}

export function writeLast(last: LastProject | null): void {
  writeJson(LAST_KEY, last);
}

function openedKey(storage: "opfs" | "local", id: string): string {
  return `${storage}:${id}`;
}

export function markOpened(storage: "opfs" | "local", id: string): void {
  const map = readJson<Record<string, number>>(OPENED_KEY, {});
  map[openedKey(storage, id)] = Date.now();
  writeJson(OPENED_KEY, map);
}

export function forgetOpened(storage: "opfs" | "local", id: string): void {
  const map = readJson<Record<string, number>>(OPENED_KEY, {});
  delete map[openedKey(storage, id)];
  writeJson(OPENED_KEY, map);
}

/** Names of the projects in browser storage. */
export async function listOpfs(): Promise<string[]> {
  try {
    const root = await opfsProjectsRoot();
    const out: string[] = [];
    for await (const [name, h] of root.entries()) if (h.kind === "directory") out.push(name);
    return out;
  } catch {
    return [];
  }
}

/** Every known project, most recently opened first. */
export async function listRecent(): Promise<RecentProject[]> {
  const opened = readJson<Record<string, number>>(OPENED_KEY, {});
  const out: RecentProject[] = [];
  for (const name of await listOpfs()) {
    out.push({ storage: "opfs", id: name, name, openedAt: opened[openedKey("opfs", name)] ?? 0 });
  }
  for (const e of await listLocal()) out.push({ storage: "local", id: e.id, name: e.name, openedAt: e.openedAt });
  return out.sort((a, b) => b.openedAt - a.openedAt || a.name.localeCompare(b.name));
}
