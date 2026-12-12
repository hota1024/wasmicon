// One Monaco model per project file, the build's diagnostics as markers, and cleanup when the project changes.

import type { Diagnostic } from "../../core/build/types";
import { useBuild } from "../build/store";
import { useProject } from "../../state/project";
import { monaco } from "./setup";
import { languageOf, uriPathOf, viewStates } from "./session";

const MARKER_OWNER = "wasmicon-build";

export function uriOf(path: string): monaco.Uri {
  return monaco.Uri.from({ scheme: "file", path: uriPathOf(path) });
}

/** Project path of a model, or null for models that are not project files (extra libs, diff inputs). */
export function pathOfModel(model: monaco.editor.ITextModel): string | null {
  if (model.uri.scheme !== "file") return null;
  if (model.uri.path.startsWith("/node_modules/")) return null;
  return model.uri.path.replace(/^\/+/, "");
}

/** Returns the model of `path`, creating it with `value` when it does not exist yet. */
export function modelFor(path: string, value: string): monaco.editor.ITextModel {
  const uri = uriOf(path);
  const existing = monaco.editor.getModel(uri);
  if (existing) return existing;
  const model = monaco.editor.createModel(value, languageOf(path), uri);
  applyMarkers(model, useBuild.getState().diagnostics);
  return model;
}

/**
 * Replaces the model text with `next`, editing only the range that differs so
 * the cursor, selections and undo history survive an edit made elsewhere (the
 * visual wasmicon.toml editor writes the same buffer).
 */
export function syncModel(model: monaco.editor.ITextModel, next: string): boolean {
  const prev = model.getValue();
  if (prev === next) return false;
  let start = 0;
  const max = Math.min(prev.length, next.length);
  while (start < max && prev.charCodeAt(start) === next.charCodeAt(start)) start++;
  let endPrev = prev.length;
  let endNext = next.length;
  while (endPrev > start && endNext > start && prev.charCodeAt(endPrev - 1) === next.charCodeAt(endNext - 1)) {
    endPrev--;
    endNext--;
  }
  const a = model.getPositionAt(start);
  const b = model.getPositionAt(endPrev);
  model.pushEditOperations(
    [],
    [{ range: new monaco.Range(a.lineNumber, a.column, b.lineNumber, b.column), text: next.slice(start, endNext) }],
    () => null,
  );
  return true;
}

function normalize(p: string): string {
  return p.replace(/\\/g, "/").replace(/^(\.\/)+/, "").replace(/^\/+/, "");
}

function severityOf(d: Diagnostic): monaco.MarkerSeverity {
  if (d.severity === "error") return monaco.MarkerSeverity.Error;
  if (d.severity === "warning") return monaco.MarkerSeverity.Warning;
  return monaco.MarkerSeverity.Info;
}

function applyMarkers(model: monaco.editor.ITextModel, diagnostics: readonly Diagnostic[]): void {
  const path = pathOfModel(model);
  if (path === null) return;
  const markers: monaco.editor.IMarkerData[] = [];
  for (const d of diagnostics) {
    if (!d.path || normalize(d.path) !== path) continue;
    const line = Math.min(Math.max(1, d.line ?? 1), model.getLineCount());
    const column = Math.max(1, d.column ?? 1);
    // The compiler reports a point; mark the word there, or the rest of the line.
    const word = model.getWordAtPosition({ lineNumber: line, column });
    const endColumn = word && word.startColumn <= column ? word.endColumn : model.getLineMaxColumn(line);
    markers.push({
      severity: severityOf(d),
      message: d.message,
      code: d.code,
      source: "asc",
      startLineNumber: line,
      startColumn: word && word.startColumn <= column ? word.startColumn : column,
      endLineNumber: line,
      endColumn: Math.max(endColumn, column + 1),
    });
  }
  monaco.editor.setModelMarkers(model, MARKER_OWNER, markers);
}

function applyAllMarkers(diagnostics: readonly Diagnostic[]): void {
  for (const model of monaco.editor.getModels()) applyMarkers(model, diagnostics);
}

function disposeProjectModels(): void {
  for (const model of monaco.editor.getModels()) if (pathOfModel(model) !== null) model.dispose();
  viewStates.clear();
}

// Module-level subscriptions: this module loads once with the editor chunk
// and lives as long as the page.
useBuild.subscribe((s, prev) => {
  if (s.diagnostics !== prev.diagnostics) applyAllMarkers(s.diagnostics);
});

useProject.subscribe((s, prev) => {
  // Another project (or none): its files must not show up in the next one.
  if (s.fs !== prev.fs) {
    disposeProjectModels();
    return;
  }
  // A buffer that is gone (file deleted or renamed) takes its model with it.
  if (s.buffers !== prev.buffers) {
    for (const model of monaco.editor.getModels()) {
      const p = pathOfModel(model);
      if (p !== null && !(p in s.buffers) && p in prev.buffers) {
        model.dispose();
        viewStates.delete(p);
      }
    }
  }
});
