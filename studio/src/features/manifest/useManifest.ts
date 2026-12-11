// React access to a wasmicon.toml buffer: its parsed model, its analysis for a board, edits and their undo.

import { useCallback, useMemo, useState } from "react";
import { parse } from "smol-toml";
import { type BoardProfile, profileByName } from "../../core/boards";
import { useProject } from "../../state/project";
import { useWorkbench } from "../../state/workbench";
import { type Analysis, type ManifestModel, analyze, readManifest } from "./model";
import { useManifestUi } from "./store";
import { PatchError } from "./toml-patch";

export const MANIFEST_PATH = "wasmicon.toml";

export interface ManifestDoc {
  /** Undefined while the buffer is not loaded. */
  text: string | undefined;
  /** The TOML parser's message when the text does not parse. */
  parseError: string | null;
  model: ManifestModel | null;
  /** The board selected in the status bar. */
  board: string;
  /** The `[board.<wiring>]` key being edited: the editor's choice, else the status bar board's. */
  wiring: string;
  /** The profile `wiring` is checked against, or null for a key that names no circuit board. */
  profile: BoardProfile | null;
  /** Null when the text does not parse or `wiring` names no known board. */
  analysis: Analysis | null;
  /** Chooses the board to edit; null follows the status bar again. */
  setWiring(wiring: string | null): void;
  /** Runs an edit on the latest text and stores the result; false when the edit was refused. */
  apply(edit: (text: string) => string): boolean;
  /** Why the last edit was refused, if it was. */
  editError: string | null;
  clearEditError(): void;
  canUndo: boolean;
  canRedo: boolean;
  /** Reverts the last visual edit while the buffer is still what it produced. */
  undo(): boolean;
  redo(): boolean;
}

/**
 * The profile to check `[board.<wiring>]` against. The status bar's board
 * when it reads that table, so a variant's own limits apply (the variants
 * of a board share its pins and drivers); else the board itself, which is
 * only a circuit board when its wiring is its own.
 */
export function profileForWiring(wiring: string, statusBoard: string): BoardProfile | null {
  const own = profileByName(statusBoard);
  if (own && own.wiring === wiring) return own;
  const p = profileByName(wiring);
  return p && p.wiring === p.name ? p : null;
}

/**
 * `editing` is the visual editor: it edits the board chosen in the editor.
 * Other callers (the Pins side bar view) follow the status bar.
 */
export function useManifest(path: string, editing = false): ManifestDoc {
  const text = useProject((s) => s.buffers[path]?.text);
  const board = useWorkbench((s) => s.board);
  const chosen = useManifestUi((s) => (editing ? s.boards[path] : undefined));
  const setBoard = useManifestUi((s) => s.setBoard);
  const history = useManifestUi((s) => s.history[path]);
  const [editError, setEditError] = useState<string | null>(null);

  const wiring = chosen ?? profileByName(board)?.wiring ?? board;
  const profile = profileForWiring(wiring, board);

  const parsed = useMemo(() => {
    if (text === undefined) return { value: null, error: null };
    try {
      return { value: parse(text) as unknown, error: null };
    } catch (e) {
      return { value: null, error: (e as Error).message };
    }
  }, [text]);
  const model = useMemo(() => (parsed.error === null && text !== undefined ? readManifest(parsed.value) : null), [parsed, text]);
  const analysis = useMemo(() => (model && profile ? analyze(model, profile) : null), [model, profile]);

  const apply = useCallback(
    (edit: (text: string) => string) => {
      const cur = useProject.getState().buffers[path]?.text;
      if (cur === undefined) return false;
      try {
        const next = edit(cur);
        if (next !== cur) {
          useProject.getState().setText(path, next);
          useManifestUi.getState().record(path, { before: cur, after: next });
        }
        setEditError(null);
        return true;
      } catch (e) {
        if (!(e instanceof PatchError)) throw e;
        setEditError(e.message);
        return false;
      }
    },
    [path],
  );

  const step = useCallback(
    (from: "undo" | "redo") => {
      const ui = useManifestUi.getState();
      const top = ui.history[path]?.[from].at(-1);
      const cur = useProject.getState().buffers[path]?.text;
      if (!top || cur === undefined) return false;
      // A step is only valid on the text it left behind; typing in the text view ends the history.
      if (cur !== (from === "undo" ? top.after : top.before)) {
        ui.clearHistory(path);
        return false;
      }
      ui.take(path, from);
      useProject.getState().setText(path, from === "undo" ? top.before : top.after);
      setEditError(null);
      return true;
    },
    [path],
  );

  const lastUndo = history?.undo.at(-1);
  const lastRedo = history?.redo.at(-1);
  return {
    text,
    parseError: parsed.error,
    model,
    board,
    wiring,
    profile,
    analysis,
    setWiring: (w) => setBoard(path, w),
    apply,
    editError,
    clearEditError: () => setEditError(null),
    canUndo: lastUndo !== undefined && lastUndo.after === text,
    canRedo: lastRedo !== undefined && lastRedo.before === text,
    undo: () => step("undo"),
    redo: () => step("redo"),
  };
}
