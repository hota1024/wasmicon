// A Vfs over a FileSystemDirectoryHandle: OPFS projects and local folders share this code.

import { type DirEntry, type Vfs, dirname, joinPath, sortEntries, splitPath } from "./types";

export class HandleFs implements Vfs {
  constructor(
    private readonly root: FileSystemDirectoryHandle,
    readonly kind: "opfs" | "local",
    readonly label: string,
  ) {}

  private async dir(parts: string[], create: boolean): Promise<FileSystemDirectoryHandle> {
    let d = this.root;
    for (const p of parts) d = await d.getDirectoryHandle(p, { create });
    return d;
  }

  private async file(path: string, create: boolean): Promise<FileSystemFileHandle> {
    const parts = splitPath(path);
    const name = parts.pop();
    if (!name) throw new Error(`not a file path: ${path}`);
    const d = await this.dir(parts, create);
    return d.getFileHandle(name, { create });
  }

  async readBytes(path: string): Promise<Uint8Array> {
    const f = await (await this.file(path, false)).getFile();
    return new Uint8Array(await f.arrayBuffer());
  }

  async readText(path: string): Promise<string> {
    const f = await (await this.file(path, false)).getFile();
    return f.text();
  }

  async writeBytes(path: string, data: Uint8Array): Promise<void> {
    const h = await this.file(path, true);
    const w = await h.createWritable();
    await w.write(data as Uint8Array<ArrayBuffer>);
    await w.close();
  }

  async writeText(path: string, text: string): Promise<void> {
    await this.writeBytes(path, new TextEncoder().encode(text));
  }

  async exists(path: string): Promise<boolean> {
    const parts = splitPath(path);
    const name = parts.pop();
    if (!name) return true;
    try {
      const d = await this.dir(parts, false);
      for await (const n of d.keys()) if (n === name) return true;
      return false;
    } catch {
      return false;
    }
  }

  async remove(path: string): Promise<void> {
    const parts = splitPath(path);
    const name = parts.pop();
    if (!name) throw new Error("cannot remove the project root");
    const d = await this.dir(parts, false);
    await d.removeEntry(name, { recursive: true });
  }

  async rename(from: string, to: string): Promise<void> {
    // There is no portable move() on handles yet, so copy then remove.
    if (await this.isDir(from)) {
      // Directories are recreated too, so empty ones survive the move.
      await this.mkdir(to);
      for (const e of await this.walkAll(from)) {
        const target = joinPath(to, e.path.slice(from.length + 1));
        if (e.kind === "directory") await this.mkdir(target);
        else await this.writeBytes(target, await this.readBytes(e.path));
      }
    } else {
      await this.writeBytes(to, await this.readBytes(from));
    }
    await this.remove(from);
  }

  private async isDir(path: string): Promise<boolean> {
    try {
      await this.dir(splitPath(path), false);
      return true;
    } catch {
      return false;
    }
  }

  async mkdir(path: string): Promise<void> {
    await this.dir(splitPath(path), true);
  }

  async list(dir: string): Promise<DirEntry[]> {
    const d = await this.dir(splitPath(dir), false);
    const out: DirEntry[] = [];
    for await (const [name, h] of d.entries()) {
      out.push({ path: joinPath(dir, name), name, kind: h.kind });
    }
    return sortEntries(out);
  }

  /** Every file and directory below `dir`, parents before children. */
  private async walkAll(dir: string): Promise<DirEntry[]> {
    const out: DirEntry[] = [];
    for (const e of await this.list(dir)) {
      out.push(e);
      if (e.kind === "directory") out.push(...(await this.walkAll(e.path)));
    }
    return out;
  }

  async walk(dir = ""): Promise<DirEntry[]> {
    const out: DirEntry[] = [];
    for (const e of await this.list(dir)) {
      if (e.kind === "directory") out.push(...(await this.walk(e.path)));
      else out.push(e);
    }
    return out;
  }
}

/** The OPFS directory that holds every browser-stored project. */
export async function opfsProjectsRoot(): Promise<FileSystemDirectoryHandle> {
  const root = await navigator.storage.getDirectory();
  return root.getDirectoryHandle("projects", { create: true });
}

export { dirname };
