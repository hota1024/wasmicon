// An in-memory Vfs for tests and for building scaffolds before they are written.

import { type DirEntry, type Vfs, basename, dirname, sortEntries, splitPath } from "./types";

export class MemoryFs implements Vfs {
  readonly kind = "memory" as const;
  readonly label = "Memory";
  private readonly files = new Map<string, Uint8Array>();
  private readonly dirs = new Set<string>([""]);

  constructor(initial: Record<string, string> = {}) {
    for (const [p, t] of Object.entries(initial)) this.put(p, new TextEncoder().encode(t));
  }

  private norm(path: string): string {
    return splitPath(path).join("/");
  }

  private put(path: string, data: Uint8Array): void {
    const p = this.norm(path);
    this.files.set(p, data);
    for (let d = dirname(p); d !== ""; d = dirname(d)) this.dirs.add(d);
  }

  async readBytes(path: string): Promise<Uint8Array> {
    const d = this.files.get(this.norm(path));
    if (!d) throw new Error(`no such file: ${path}`);
    return d;
  }
  async readText(path: string): Promise<string> {
    return new TextDecoder().decode(await this.readBytes(path));
  }
  async writeBytes(path: string, data: Uint8Array): Promise<void> {
    this.put(path, data);
  }
  async writeText(path: string, text: string): Promise<void> {
    this.put(path, new TextEncoder().encode(text));
  }
  async exists(path: string): Promise<boolean> {
    const p = this.norm(path);
    return this.files.has(p) || this.dirs.has(p);
  }
  async remove(path: string): Promise<void> {
    const p = this.norm(path);
    for (const k of [...this.files.keys()]) if (k === p || k.startsWith(p + "/")) this.files.delete(k);
    for (const k of [...this.dirs]) if (k === p || k.startsWith(p + "/")) this.dirs.delete(k);
  }
  async rename(from: string, to: string): Promise<void> {
    const f = this.norm(from);
    const t = this.norm(to);
    for (const [k, v] of [...this.files]) {
      if (k === f || k.startsWith(f + "/")) {
        this.files.delete(k);
        this.put(t + k.slice(f.length), v);
      }
    }
    await this.remove(f);
  }
  async mkdir(path: string): Promise<void> {
    const p = this.norm(path);
    for (let d = p; d !== ""; d = dirname(d)) this.dirs.add(d);
  }
  async list(dir: string): Promise<DirEntry[]> {
    const d = this.norm(dir);
    const out: DirEntry[] = [];
    for (const k of this.dirs) if (k !== "" && dirname(k) === d) out.push({ path: k, name: basename(k), kind: "directory" });
    for (const k of this.files.keys()) if (dirname(k) === d) out.push({ path: k, name: basename(k), kind: "file" });
    return sortEntries(out);
  }
  async walk(dir = ""): Promise<DirEntry[]> {
    const d = this.norm(dir);
    return sortEntries(
      [...this.files.keys()]
        .filter((k) => d === "" || k.startsWith(d + "/"))
        .map((k) => ({ path: k, name: basename(k), kind: "file" as const })),
    );
  }
}
