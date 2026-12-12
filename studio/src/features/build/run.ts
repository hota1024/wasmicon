// Runs a project build: saves buffers, snapshots the sources, compiles in the worker and writes the module back.
//
// The build and the flash share one entry point (runBuild / ensureBuilt), so
// a flash never races a build started from the toolbar or the keyboard.

import i18n from "i18next";
import { type BuildResult, type Diagnostic, detectLanguage } from "../../core/build/types";
import type { Vfs } from "../../core/vfs/types";
import { useProject } from "../../state/project";
import { useWorkbench } from "../../state/workbench";
import { halFiles } from "./bindings";
import { ASC_ARGV, type CompileInput, type CompileOutput, parseDiagnostics } from "./compile";
import { useBuild } from "./store";
import type { WorkerRequest, WorkerResponse } from "./worker";

/** Directories that hold outputs or installed packages, never sources of this project. */
const SKIP_DIRS = ["build/", "node_modules/", ".git/"];
/** asc reads only sources and its JSON config; binary assets stay out of the snapshot. */
const SOURCE_EXT = /\.(ts|json)$/;

let worker: Worker | null = null;
let nextId = 1;
const pending = new Map<number, { resolve: (o: CompileOutput) => void; reject: (e: Error) => void }>();

/** Creates the worker on first use: the registry imports this module at startup, and asc is large. */
function getWorker(): Worker {
  if (worker) return worker;
  const w = new Worker(new URL("./worker.ts", import.meta.url), { type: "module" });
  w.onmessage = (e: MessageEvent<WorkerResponse>) => {
    const p = pending.get(e.data.id);
    if (!p) return;
    pending.delete(e.data.id);
    if ("crash" in e.data) p.reject(new Error(e.data.crash));
    else p.resolve(e.data.output);
  };
  w.onerror = (e) => {
    // A worker that failed to load cannot recover; drop it so the next build starts a fresh one.
    for (const p of pending.values()) p.reject(new Error(e.message || "build worker failed"));
    pending.clear();
    w.terminate();
    worker = null;
  };
  worker = w;
  return w;
}

function compileInWorker(input: CompileInput): Promise<CompileOutput> {
  const id = nextId++;
  return new Promise((resolve, reject) => {
    pending.set(id, { resolve, reject });
    getWorker().postMessage({ id, input } satisfies WorkerRequest);
  });
}

/** Reads every source file of the project, skipping outputs and installed packages. */
export async function snapshotSources(fs: Vfs): Promise<Record<string, string>> {
  const files: Record<string, string> = {};
  for (const e of await fs.walk("")) {
    if (e.kind !== "file" || !SOURCE_EXT.test(e.path)) continue;
    if (SKIP_DIRS.some((d) => e.path.startsWith(d))) continue;
    files[e.path] = await fs.readText(e.path);
  }
  return files;
}

/** A cheap fingerprint (FNV-1a over paths and contents) to tell whether sources changed since a build. */
export function signatureOf(files: Record<string, string>): string {
  let h = 0x811c9dc5;
  const mix = (s: string) => {
    for (let i = 0; i < s.length; i++) {
      h ^= s.charCodeAt(i);
      h = Math.imul(h, 0x01000193) >>> 0;
    }
  };
  for (const p of Object.keys(files).sort()) {
    mix(p);
    mix("\0");
    mix(files[p] ?? "");
    mix("\0");
  }
  return `${Object.keys(files).length}:${h.toString(16)}`;
}

function outFileOf(files: Record<string, string>): string | undefined {
  try {
    const cfg = JSON.parse(files["asconfig.json"] ?? "{}") as { targets?: { release?: { outFile?: unknown } } };
    const out = cfg.targets?.release?.outFile;
    return typeof out === "string" ? out.replace(/^\.\//, "") : undefined;
  } catch {
    return undefined;
  }
}

function failure(message: string, started: number): BuildResult {
  const d: Diagnostic = { severity: "error", message };
  return { ok: false, diagnostics: [d], log: message, durationMs: performance.now() - started };
}

let inFlight: Promise<BuildResult> | null = null;

/**
 * Builds the open project and records the result in useBuild. A call while a
 * build runs returns that build instead of starting a second one.
 */
export function runBuild(): Promise<BuildResult> {
  inFlight ??= doBuild().finally(() => {
    inFlight = null;
  });
  return inFlight;
}

async function doBuild(): Promise<BuildResult> {
  const project = useProject.getState();
  const { fs, meta } = project;
  const build = useBuild.getState();
  const started = performance.now();
  if (!fs || !meta) return failure(i18n.t("build:error.noProject"), started);
  build.start(meta.id);
  useWorkbench.getState().showPanel("build");
  const stillCurrent = () => useProject.getState().meta?.id === meta.id;

  try {
    await project.saveAll();
    const language = await detectLanguage(fs);
    if (language === "rust") return finishWith(failure(i18n.t("build:error.rust"), started));
    if (language !== "assemblyscript") return finishWith(failure(i18n.t("build:error.noConfig"), started));

    const sources = await snapshotSources(fs);
    const signature = signatureOf(sources);
    useBuild.getState().appendLog(`$ asc ${ASC_ARGV.join(" ")}`);
    const out = await compileInWorker({ files: { ...sources, ...halFiles }, argv: ASC_ARGV });
    if (!stillCurrent()) {
      useBuild.getState().reset();
      return { ok: false, diagnostics: [], log: "", durationMs: performance.now() - started };
    }

    const log = [out.stdout, out.stderr, out.error && !out.stderr.includes(out.error) ? out.error : ""]
      .filter(Boolean)
      .join("\n")
      .trimEnd();
    for (const line of log.split(/\r?\n/)) if (line !== "") useBuild.getState().appendLog(line);

    const diagnostics = parseDiagnostics(out.stderr);
    const outPath = outFileOf(sources) ?? Object.keys(out.outputs).find((p) => p.endsWith(".wasm"));
    const wasm = outPath ? out.outputs[outPath] : undefined;
    const ok = out.ok && !!wasm && !diagnostics.some((d) => d.severity === "error");
    if (!ok && diagnostics.length === 0) diagnostics.push({ severity: "error", message: out.error ?? i18n.t("build:error.noOutput") });

    if (ok) {
      for (const [path, data] of Object.entries(out.outputs)) await fs.writeBytes(path, data);
      useProject.getState().touchTree();
    }
    const result: BuildResult = {
      ok,
      wasm: ok ? wasm : undefined,
      outPath: ok ? outPath : undefined,
      diagnostics,
      log,
      durationMs: performance.now() - started,
    };
    return finishWith(result, ok ? signature : undefined);
  } catch (err) {
    if (!stillCurrent()) {
      useBuild.getState().reset();
      return { ok: false, diagnostics: [], log: "", durationMs: performance.now() - started };
    }
    const message = err instanceof Error ? err.message : String(err);
    useBuild.getState().appendLog(message);
    return finishWith(failure(i18n.t("build:error.crash", { message }), started));
  }
}

function finishWith(result: BuildResult, signature?: string): BuildResult {
  useBuild.getState().finish(result, signature);
  if (!result.ok) useWorkbench.getState().showPanel("problems");
  return result;
}

/**
 * Returns the module of the last build when the sources have not changed
 * since, and builds otherwise. Used by Flash.
 */
export async function ensureBuilt(): Promise<BuildResult> {
  if (inFlight) return inFlight;
  const { fs, meta } = useProject.getState();
  const b = useBuild.getState();
  if (fs && meta && b.status === "succeeded" && b.last?.wasm && b.projectId === meta.id && b.signature) {
    const dirty = Object.keys(useProject.getState().buffers).some((p) => useProject.getState().isDirty(p));
    if (!dirty && signatureOf(await snapshotSources(fs)) === b.signature) return b.last;
  }
  return runBuild();
}

// A result must never outlive its project: clear it when another project opens or this one closes.
useProject.subscribe((s, prev) => {
  if (s.meta?.id !== prev.meta?.id) useBuild.getState().reset();
});
