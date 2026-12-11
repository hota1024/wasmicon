// Compiles an AssemblyScript project held in a files map with asc's API, independent of the browser.
//
// The worker and the Node test both call compileAssemblyScript, so the test
// exercises exactly the code the Studio runs. Nothing here touches the DOM,
// Vite or the project store.

import type { Diagnostic } from "../../core/build/types";

/** Where asc looks for `import ... from "@wasmicon/hal"` (its node_modules probe). */
export const HAL_DIR = "node_modules/@wasmicon/hal";

/** The command line `npm run build` of the `wasmicon new --lang as` scaffold uses. */
export const ASC_ARGV = ["assembly/index.ts", "--config", "asconfig.json", "--target", "release"];

export interface CompileInput {
  /** Project-relative path to text, including the bindings under HAL_DIR. */
  files: Record<string, string>;
  argv?: string[];
}

export interface CompileOutput {
  ok: boolean;
  /** Every file asc wrote, by project-relative path. */
  outputs: Record<string, Uint8Array>;
  stdout: string;
  stderr: string;
  /** Set when asc failed without reporting a diagnostic (a crash, a bad option). */
  error?: string;
}

/** Turns asc's (filename, baseDir) pair into a normalized project-relative path. */
export function normalizePath(filename: string, baseDir = "."): string {
  const joined = filename.startsWith("/") ? filename : `${baseDir}/${filename}`;
  const out: string[] = [];
  for (const part of joined.split(/[\\/]+/)) {
    if (part === "" || part === ".") continue;
    if (part === "..") out.pop();
    else out.push(part);
  }
  return out.join("/");
}

function textStream() {
  const chunks: string[] = [];
  const decoder = new TextDecoder();
  return {
    write(chunk: Uint8Array | string) {
      chunks.push(typeof chunk === "string" ? chunk : decoder.decode(chunk));
    },
    toString: () => chunks.join(""),
  };
}

/** Runs asc over an in-memory project. Loads the compiler lazily, it is large. */
export async function compileAssemblyScript(input: CompileInput): Promise<CompileOutput> {
  const { default: asc } = await import("assemblyscript/asc");
  const stdout = textStream();
  const stderr = textStream();
  const outputs: Record<string, Uint8Array> = {};
  const encoder = new TextEncoder();

  const dirs = new Set<string>();
  for (const p of Object.keys(input.files)) {
    for (let i = p.lastIndexOf("/"); i > 0; i = p.lastIndexOf("/", i - 1)) dirs.add(p.slice(0, i));
  }

  const result = await asc.main(input.argv ?? ASC_ARGV, {
    stdout,
    stderr,
    // asc probes many candidate paths; null means "not here, try the next".
    readFile: (filename, baseDir) => input.files[normalizePath(filename, baseDir)] ?? null,
    writeFile: (filename, contents, baseDir) => {
      outputs[normalizePath(filename, baseDir)] = typeof contents === "string" ? encoder.encode(contents) : contents;
    },
    listFiles: (dirname, baseDir) => {
      const dir = normalizePath(dirname, baseDir);
      if (dir !== "" && !dirs.has(dir)) return null;
      const prefix = dir === "" ? "" : `${dir}/`;
      return Object.keys(input.files)
        .filter((p) => p.startsWith(prefix) && !p.slice(prefix.length).includes("/"))
        .map((p) => p.slice(prefix.length));
    },
  });

  const err = stderr.toString();
  return {
    ok: result.error === null,
    outputs,
    stdout: stdout.toString(),
    stderr: err,
    error: result.error ? String(result.error.message ?? result.error) : undefined,
  };
}

const ANSI = /\u001b\[[0-9;]*m/g;
const HEADER = /^(ERROR|WARNING|INFO|PEDANTIC)(?:\s+(?:TS|AS)?(\d+))?:\s*(.*)$/;
const CODE_PREFIX = /^(ERROR|WARNING|INFO|PEDANTIC)\s+((?:TS|AS)\d+):/;
const LOCATION = /in\s+(\S+?)\((\d+),(\d+)\)/;

/**
 * Parses asc's text diagnostics: a header such as `ERROR TS2304: Cannot find
 * name 'x'.` followed by a source excerpt and a location line ending in
 * `in assembly/index.ts(3,21)`. Only the first location after a header
 * belongs to it; later ones are related ranges.
 */
export function parseDiagnostics(text: string): Diagnostic[] {
  const out: Diagnostic[] = [];
  let current: Diagnostic | null = null;
  for (const raw of text.replace(ANSI, "").split(/\r?\n/)) {
    const line = raw.trimEnd();
    const header = HEADER.exec(line.trimStart());
    if (header) {
      const kind = header[1] ?? "ERROR";
      const code = CODE_PREFIX.exec(line.trimStart())?.[2];
      current = {
        severity: kind === "ERROR" ? "error" : kind === "INFO" ? "info" : "warning",
        message: (header[3] ?? "").trim(),
        code,
      };
      out.push(current);
      continue;
    }
    if (current && current.path === undefined) {
      const loc = LOCATION.exec(line);
      if (loc) {
        current.path = normalizePath(loc[1] ?? "");
        current.line = Number(loc[2]);
        current.column = Number(loc[3]);
      }
    }
  }
  return out;
}
