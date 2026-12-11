// The file system interface every project storage backend implements.
//
// Paths are POSIX-style and relative to the project root, without a leading
// slash ("assembly/index.ts"). Backends: OPFS and a local folder opened with
// the File System Access API (both are FileSystemDirectoryHandle, see
// handle-fs.ts), and an in-memory one for tests.

export interface DirEntry {
  /** Path relative to the project root. */
  path: string;
  name: string;
  kind: "file" | "directory";
}

export interface Vfs {
  /** Where the files live, for display ("Browser storage", a folder name). */
  readonly label: string;
  readonly kind: "opfs" | "local" | "memory";
  readText(path: string): Promise<string>;
  readBytes(path: string): Promise<Uint8Array>;
  writeText(path: string, text: string): Promise<void>;
  writeBytes(path: string, data: Uint8Array): Promise<void>;
  exists(path: string): Promise<boolean>;
  /** Removes a file or a directory with everything below it. */
  remove(path: string): Promise<void>;
  rename(from: string, to: string): Promise<void>;
  mkdir(path: string): Promise<void>;
  /** Lists one directory ("" is the root), directories first, then by name. */
  list(dir: string): Promise<DirEntry[]>;
  /** Lists every file below `dir`, recursively. */
  walk(dir?: string): Promise<DirEntry[]>;
}

/** Splits "a/b/c.ts" into ["a", "b", "c.ts"], rejecting ".." and empty parts. */
export function splitPath(path: string): string[] {
  const parts = path.split("/").filter((p) => p !== "" && p !== ".");
  if (parts.some((p) => p === "..")) throw new Error(`path leaves the project: ${path}`);
  return parts;
}

export function joinPath(...parts: string[]): string {
  return parts.filter(Boolean).join("/");
}

export function dirname(path: string): string {
  const i = path.lastIndexOf("/");
  return i < 0 ? "" : path.slice(0, i);
}

export function basename(path: string): string {
  return path.slice(path.lastIndexOf("/") + 1);
}

export function sortEntries(entries: DirEntry[]): DirEntry[] {
  return entries.sort((a, b) =>
    a.kind === b.kind ? a.name.localeCompare(b.name) : a.kind === "directory" ? -1 : 1,
  );
}
