// React access to a wasmicon.toml buffer: its parsed model, its analysis for the selected board, and edits.

import { useCallback, useMemo, useState } from "react";
import { parse } from "smol-toml";
import { profileByName } from "../../core/boards";
import { useProject } from "../../state/project";
import { useWorkbench } from "../../state/workbench";
import { type Analysis, type ManifestModel, analyze, readManifest } from "./model";
import { PatchError } from "./toml-patch";

export const MANIFEST_PATH = "wasmicon.toml";

export interface ManifestDoc {
  /** Undefined while the buffer is not loaded. */
  text: string | undefined;
  /** The TOML parser's message when the text does not parse. */
  parseError: string | null;
  model: ManifestModel | null;
  /** Null when the text does not parse or the selected board is unknown. */
  analysis: Analysis | null;
  board: string;
  /** Runs an edit on the latest text and stores the result; false when the edit was refused. */
  apply(edit: (text: string) => string): boolean;
  /** Why the last edit was refused, if it was. */
  editError: string | null;
  clearEditError(): void;
}

export function useManifest(path: string): ManifestDoc {
  const text = useProject((s) => s.buffers[path]?.text);
  const board = useWorkbench((s) => s.board);
  const [editError, setEditError] = useState<string | null>(null);

  const parsed = useMemo(() => {
    if (text === undefined) return { value: null, error: null };
    try {
      return { value: parse(text) as unknown, error: null };
    } catch (e) {
      return { value: null, error: (e as Error).message };
    }
  }, [text]);
  const model = useMemo(() => (parsed.error === null && text !== undefined ? readManifest(parsed.value) : null), [parsed, text]);
  const analysis = useMemo(() => {
    const p = profileByName(board);
    return model && p ? analyze(model, p) : null;
  }, [model, board]);

  const apply = useCallback(
    (edit: (text: string) => string) => {
      const cur = useProject.getState().buffers[path]?.text;
      if (cur === undefined) return false;
      try {
        const next = edit(cur);
        if (next !== cur) useProject.getState().setText(path, next);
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

  return {
    text,
    parseError: parsed.error,
    model,
    analysis,
    board,
    apply,
    editError,
    clearEditError: () => setEditError(null),
  };
}
