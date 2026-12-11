// The build interface: a project's sources in, a .wasm out.
//
// Only AssemblyScript is implemented, in the browser. Rust needs a build
// server (docs/TODO.md tracks it); it plugs in as another BuildProvider.

import type { Vfs } from "../vfs/types";

export type Language = "assemblyscript" | "rust";

export interface Diagnostic {
  severity: "error" | "warning" | "info";
  message: string;
  /** Project-relative path, when the compiler named one. */
  path?: string;
  /** 1-based. */
  line?: number;
  column?: number;
  /** asc's code, such as "TS2304". */
  code?: string;
}

export interface BuildResult {
  ok: boolean;
  /** The compiled module. Present when ok. */
  wasm?: Uint8Array;
  /** Project-relative path the module was written to (asconfig outFile). */
  outPath?: string;
  diagnostics: Diagnostic[];
  /** Raw compiler output, for the Build panel. */
  log: string;
  durationMs: number;
}

export interface BuildProvider {
  readonly language: Language;
  /** Whether this provider can build in the current environment. */
  available(): boolean;
  build(fs: Vfs, onLog?: (line: string) => void): Promise<BuildResult>;
}

/** Detects the project language from its files (`asconfig.json` or `Cargo.toml`). */
export async function detectLanguage(fs: Vfs): Promise<Language | undefined> {
  if (await fs.exists("asconfig.json")) return "assemblyscript";
  if (await fs.exists("Cargo.toml")) return "rust";
  return undefined;
}
