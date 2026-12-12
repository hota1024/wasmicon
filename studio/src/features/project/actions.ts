// Project actions: create, open, close, delete and restore projects, and create, rename or delete files in one.
//
// The welcome screen, the dialogs, the explorer and the commands all call
// these, so a project opens the same way from each of them (board taken from
// the manifest, last project and recent list updated).

import { profileByName } from "../../core/boards";
import i18n from "../../i18n";
import { HandleFs, opfsProjectsRoot } from "../../core/vfs/handle-fs";
import { basename, dirname, joinPath } from "../../core/vfs/types";
import { type Buffer, type ProjectMeta, useProject } from "../../state/project";
import { useWorkbench } from "../../state/workbench";
import { hasEntry, isProjectFolder, pickDirectory, queryPermission, requestPermission } from "./fsa";
import { readDefaultBoard } from "./manifest";
import {
  type RecentProject,
  findLocalByHandle,
  forgetOpened,
  getLocal,
  markOpened,
  putLocal,
  readLast,
  removeLocal,
  writeLast,
} from "./recent";
import { buildScaffold } from "./scaffold";
import { useProjectUi } from "./store";
import { ancestors, isUnder } from "./tree";

const ui = () => useProjectUi.getState();
const MAIN_FILE = "assembly/index.ts";
const MANIFEST = "wasmicon.toml";
const PERSIST_KEY = "studio.persistRequested";

/** The display label of browser storage (Vfs.label), in the current language. */
const browserLabel = () => i18n.t("project:storage.browser");

function errorMessage(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

async function openWith(dir: FileSystemDirectoryHandle, meta: ProjectMeta, label: string): Promise<void> {
  const fs = new HandleFs(dir, meta.storage, label);
  ui().resetExplorer();
  await useProject.getState().open(fs, meta, MAIN_FILE);
  if (await fs.exists(MANIFEST)) {
    try {
      const board = readDefaultBoard(await fs.readText(MANIFEST));
      if (board && profileByName(board)) useWorkbench.getState().setBoard(board);
    } catch {
      // An unreadable manifest leaves the selected board as it is.
    }
  }
  writeLast({ storage: meta.storage, id: meta.id });
  markOpened(meta.storage, meta.id);
  ui().touchRecent();
}

export async function openOpfsProject(name: string): Promise<void> {
  const root = await opfsProjectsRoot();
  const dir = await root.getDirectoryHandle(name);
  await openWith(dir, { id: name, name, storage: "opfs" }, browserLabel());
}

/** Reopens a stored local folder. Must run from a user gesture: it may ask for permission. */
export async function openLocalProject(id: string): Promise<void> {
  const entry = await getLocal(id);
  if (!entry) {
    ui().showError({ key: "error.vanished" });
    ui().touchRecent();
    return;
  }
  let state: PermissionState;
  try {
    state = await requestPermission(entry.handle);
  } catch {
    state = "denied";
  }
  if (state !== "granted") {
    // A dismissed prompt ("prompt") keeps the entry; only a refusal drops it.
    if (state === "denied") {
      await removeLocal(id);
      forgetOpened("local", id);
      ui().touchRecent();
    }
    ui().showError({ key: "error.permission", args: { name: entry.name } });
    return;
  }
  try {
    // Listing proves the folder still exists; a moved or deleted folder throws NotFoundError.
    await hasEntry(entry.handle, MANIFEST);
  } catch {
    await removeLocal(id);
    forgetOpened("local", id);
    ui().touchRecent();
    ui().showError({ key: "error.vanished" });
    return;
  }
  await putLocal({ ...entry, openedAt: Date.now() });
  await openWith(entry.handle, { id, name: entry.name, storage: "local" }, entry.name);
}

export async function openRecent(p: RecentProject): Promise<void> {
  try {
    if (p.storage === "opfs") await openOpfsProject(p.id);
    else await openLocalProject(p.id);
  } catch (e) {
    ui().showError({ key: "error.open", args: { message: errorMessage(e) } });
  }
}

async function rememberLocal(handle: FileSystemDirectoryHandle): Promise<string> {
  const known = await findLocalByHandle(handle);
  const id = known?.id ?? crypto.randomUUID();
  await putLocal({ id, name: handle.name, handle, openedAt: Date.now() });
  return id;
}

/** Asks for a folder and opens it when it is a project. */
export async function openFolder(): Promise<void> {
  try {
    const handle = await pickDirectory();
    if (!handle) return;
    if (!(await isProjectFolder(handle))) {
      ui().showError({ key: "error.notProject", args: { name: handle.name } });
      return;
    }
    const id = await rememberLocal(handle);
    await openWith(handle, { id, name: handle.name, storage: "local" }, handle.name);
  } catch (e) {
    ui().showError({ key: "error.open", args: { message: errorMessage(e) } });
  }
}

export type Location = { kind: "opfs" } | { kind: "local"; parent: FileSystemDirectoryHandle };

/** Whether a project of this name already exists where it would be created. */
export async function projectExists(name: string, location: Location): Promise<boolean> {
  try {
    const parent = location.kind === "opfs" ? await opfsProjectsRoot() : location.parent;
    return await hasEntry(parent, name);
  } catch {
    return false;
  }
}

/** Asks the browser once to keep browser storage from being evicted under pressure. */
async function requestPersistenceOnce(): Promise<void> {
  try {
    if (localStorage.getItem(PERSIST_KEY)) return;
    localStorage.setItem(PERSIST_KEY, "1");
    await navigator.storage?.persist?.();
  } catch {
    // Persistence is best effort.
  }
}

/** Writes the scaffold, opens the project and its two main files. Throws when the name is taken. */
export async function createProject(name: string, board: string | null, location: Location): Promise<void> {
  const files = buildScaffold(name, board);
  if (await projectExists(name, location)) throw new Error(`\`${name}\` already exists`);
  const parent = location.kind === "opfs" ? await opfsProjectsRoot() : location.parent;
  const dir = await parent.getDirectoryHandle(name, { create: true });
  const fs = new HandleFs(dir, location.kind, location.kind === "opfs" ? browserLabel() : name);
  for (const [path, text] of Object.entries(files)) await fs.writeText(path, text);
  await requestPersistenceOnce();

  if (location.kind === "opfs") {
    await openWith(dir, { id: name, name, storage: "opfs" }, browserLabel());
  } else {
    const id = await rememberLocal(dir);
    await openWith(dir, { id, name, storage: "local" }, name);
  }
  if (board) useWorkbench.getState().setBoard(board);
  // The manifest first, so the main file ends up the active tab.
  await useProject.getState().openFile(MANIFEST);
  await useProject.getState().openFile(MAIN_FILE);
}

export function closeProject(): void {
  useProject.getState().close();
  ui().resetExplorer();
  writeLast(null);
  ui().touchRecent();
}

export async function deleteOpfsProject(name: string): Promise<void> {
  const meta = useProject.getState().meta;
  if (meta?.storage === "opfs" && meta.id === name) closeProject();
  const root = await opfsProjectsRoot();
  await root.removeEntry(name, { recursive: true });
  const last = readLast();
  if (last?.storage === "opfs" && last.id === name) writeLast(null);
  forgetOpened("opfs", name);
  ui().touchRecent();
}

let restoring: Promise<void> | null = null;

/** Reopens the last project; a local folder only when its permission is still granted. Never throws. */
export function restoreLastProject(): Promise<void> {
  // StrictMode runs the startup effect twice; open once.
  restoring ??= (async () => {
    try {
      const last = readLast();
      if (!last || useProject.getState().fs) return;
      if (last.storage === "opfs") {
        await openOpfsProject(last.id);
        return;
      }
      const entry = await getLocal(last.id);
      if (!entry) return;
      if ((await queryPermission(entry.handle)) === "granted") {
        await openWith(entry.handle, { id: entry.id, name: entry.name, storage: "local" }, entry.name);
      }
      // Otherwise the welcome screen lists it first; reopening needs a click for the permission prompt.
    } catch {
      // A vanished project leaves the welcome screen.
    }
  })();
  return restoring;
}

/** Shows a file in the explorer: expands its folders and selects it. */
export function revealInExplorer(path: string): void {
  const expanded = new Set(ui().expanded);
  for (const a of ancestors(path)) expanded.add(a);
  ui().setExpanded([...expanded]);
  ui().select(path);
  useWorkbench.setState({ sidebarView: "explorer", sidebarVisible: true });
}

// File operations inside the open project.

function remapOpenFiles(from: string, to: string | null): void {
  const map = (p: string) => (to === null ? null : to + p.slice(from.length));
  useProject.setState((s) => {
    const buffers: Record<string, Buffer> = {};
    for (const [p, b] of Object.entries(s.buffers)) {
      if (!isUnder(p, from)) buffers[p] = b;
      else {
        const n = map(p);
        if (n !== null) buffers[n] = b;
      }
    }
    const tabs = s.tabs.flatMap((p) => (isUnder(p, from) ? (map(p) === null ? [] : [map(p) as string]) : [p]));
    let active = s.active;
    if (active && isUnder(active, from)) active = map(active) ?? tabs[tabs.length - 1] ?? null;
    return { buffers, tabs, active };
  });
}

function requireFs() {
  const fs = useProject.getState().fs;
  if (!fs) throw new Error("no project open");
  return fs;
}

export async function createEntry(parent: string, name: string, kind: "file" | "directory"): Promise<void> {
  const fs = requireFs();
  const path = joinPath(parent, name);
  if (await fs.exists(path)) {
    ui().showError({ key: "error.exists", args: { name } });
    return;
  }
  if (kind === "file") await fs.writeText(path, "");
  else await fs.mkdir(path);
  if (parent) ui().toggleExpanded(parent, true);
  ui().select(path);
  useProject.getState().touchTree();
  if (kind === "file") await useProject.getState().openFile(path);
}

export async function renameEntry(from: string, name: string, kind: "file" | "directory"): Promise<void> {
  const fs = requireFs();
  const to = joinPath(dirname(from), name);
  if (to === from) return;
  const caseOnly = to.toLowerCase() === from.toLowerCase();
  if (!caseOnly && (await fs.exists(to))) {
    ui().showError({ key: "error.exists", args: { name } });
    return;
  }
  // HandleFs.rename copies files only: create the directory first so an empty one survives.
  const move = async (a: string, b: string) => {
    if (kind === "directory") await fs.mkdir(b);
    await fs.rename(a, b);
  };
  if (caseOnly) {
    // On a case-insensitive folder, copying onto the same name then removing the source would delete the file.
    const tmp = joinPath(dirname(from), `.${basename(from)}.renaming`);
    await move(from, tmp);
    await move(tmp, to);
  } else {
    await move(from, to);
  }
  remapOpenFiles(from, to);
  const ex = ui().expanded.map((p) => (isUnder(p, from) ? to + p.slice(from.length) : p));
  ui().setExpanded(ex);
  ui().select(to);
  useProject.getState().touchTree();
}

export async function deleteEntry(path: string): Promise<void> {
  const fs = requireFs();
  await fs.remove(path);
  // Drop the buffers too, or saving all would write a deleted file back.
  remapOpenFiles(path, null);
  ui().setExpanded(ui().expanded.filter((p) => !isUnder(p, path)));
  if (ui().selected && isUnder(ui().selected ?? "", path)) ui().select(null);
  useProject.getState().touchTree();
}
