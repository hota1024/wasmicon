// Editor state that outlives one mounted editor: the live instance, pending reveals and view states.
//
// The workbench remounts CodeEditor on every tab switch (`key={active}`), so
// anything that must survive a switch lives here. This module imports Monaco
// only as types, so commands and the palette can use it without loading Monaco.

import type * as Monaco from "monaco-editor";

export interface LiveEditor {
  path: string;
  editor: Monaco.editor.IStandaloneCodeEditor;
}

let live: LiveEditor | null = null;
const listeners = new Set<() => void>();

/** Cursor and scroll of each file, restored when its tab is shown again. */
export const viewStates = new Map<string, Monaco.editor.ICodeEditorViewState>();

/** A reveal requested before the editor of that file was mounted. */
export let pendingReveal: { path: string; line: number; column: number } | null = null;

export function setPendingReveal(r: typeof pendingReveal): void {
  pendingReveal = r;
}

export function getLive(): LiveEditor | null {
  return live;
}

export function setLive(next: LiveEditor | null): void {
  live = next;
  for (const l of listeners) l();
}

export function onLiveChange(l: () => void): () => void {
  listeners.add(l);
  return () => listeners.delete(l);
}

const WRAP_KEY = "studio.editor.wordWrap";

function readWrap(): boolean {
  try {
    return localStorage.getItem(WRAP_KEY) === "on";
  } catch {
    return false;
  }
}

let wordWrap = readWrap();

export function getWordWrap(): boolean {
  return wordWrap;
}

export function toggleWordWrap(): void {
  wordWrap = !wordWrap;
  try {
    localStorage.setItem(WRAP_KEY, wordWrap ? "on" : "off");
  } catch {
    // Private windows may refuse storage; the setting then lasts for this session.
  }
  live?.editor.updateOptions({ wordWrap: wordWrap ? "on" : "off" });
}

/** Moves the cursor of a mounted editor to a 1-based position and scrolls it into view. */
export function applyReveal(editor: Monaco.editor.IStandaloneCodeEditor, line: number, column: number): void {
  const model = editor.getModel();
  if (!model) return;
  const l = Math.min(Math.max(1, line), model.getLineCount());
  const c = Math.min(Math.max(1, column), model.getLineMaxColumn(l));
  editor.setPosition({ lineNumber: l, column: c });
  editor.revealLineInCenterIfOutsideViewport(l);
  editor.focus();
}

/** Focuses the mounted editor, if any. The palette calls it when it closes. */
export function focusEditor(): boolean {
  if (!live) return false;
  live.editor.focus();
  return true;
}

/** Monaco model URI path of a project file: "assembly/index.ts" becomes "/assembly/index.ts". */
export function uriPathOf(path: string): string {
  return "/" + path.replace(/^\/+/, "");
}

/** Monaco language id of a project file, from its extension. */
export function languageOf(path: string): string {
  const name = path.slice(path.lastIndexOf("/") + 1).toLowerCase();
  const ext = name.includes(".") ? name.slice(name.lastIndexOf(".") + 1) : "";
  switch (ext) {
    case "ts":
      return "typescript";
    case "js":
    case "mjs":
      return "javascript";
    case "json":
      return "json";
    case "toml":
      return "toml";
    case "rs":
      return "rust";
    case "md":
      return "markdown";
    default:
      return "plaintext";
  }
}
