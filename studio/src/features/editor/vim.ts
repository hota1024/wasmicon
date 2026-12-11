// Vim mode for the editor (monaco-vim), with :w, :q and :wq wired to the project store.

import type * as Monaco from "monaco-editor";
import { useProject } from "../../state/project";
import { pathOfModel } from "./models";

interface VimAdapter {
  dispose(): void;
}

/** The part of monaco-vim's CodeMirror-compatible Vim API used here; it ships untyped. */
interface VimApi {
  defineEx(name: string, prefix: string, fn: (cm: { editor: Monaco.editor.IStandaloneCodeEditor }) => void): void;
}

let exDefined = false;

function pathOf(cm: { editor: Monaco.editor.IStandaloneCodeEditor }): string | null {
  const model = cm.editor.getModel();
  return model ? pathOfModel(model) : null;
}

/** Ex commands are global to monaco-vim; they act on the editor that ran them. */
function defineExCommands(vim: VimApi): void {
  if (exDefined) return;
  exDefined = true;
  const save = (cm: { editor: Monaco.editor.IStandaloneCodeEditor }) => {
    const p = pathOf(cm);
    return p ? useProject.getState().save(p) : Promise.resolve();
  };
  const close = (cm: { editor: Monaco.editor.IStandaloneCodeEditor }) => {
    const p = pathOf(cm);
    if (p) useProject.getState().closeFile(p);
  };
  vim.defineEx("write", "w", (cm) => void save(cm));
  vim.defineEx("quit", "q", (cm) => close(cm));
  vim.defineEx("wq", "wq", (cm) => void save(cm).then(() => close(cm)));
  vim.defineEx("xit", "x", (cm) => void save(cm).then(() => close(cm)));
}

/**
 * Attaches Vim to `editor`, writing the mode and pending keys into
 * `statusNode`. Returns the detach function. monaco-vim is loaded on first use.
 */
export async function attachVim(
  editor: Monaco.editor.IStandaloneCodeEditor,
  statusNode: HTMLElement | null,
): Promise<() => void> {
  const mod = await import("monaco-vim");
  defineExCommands((mod.VimMode as unknown as { Vim: VimApi }).Vim);
  const adapter: VimAdapter = mod.initVimMode(editor, statusNode);
  return () => adapter.dispose();
}
