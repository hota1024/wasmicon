// Code editor feature: Monaco with Vim mode, loaded on demand, and the editor.* commands.
//
// This entry imports no Monaco code at runtime. The editor itself lives in
// CodeEditor.tsx, a lazy chunk, so the welcome screen and the rest of the
// workbench load without it.

import { Suspense, lazy } from "react";
import { type Command, isMac } from "../../core/commands";
import { useProject } from "../../state/project";
import { useWorkbench } from "../../state/workbench";
import type { CodeEditorProps } from "./CodeEditor";
import { applyReveal, getLive, setPendingReveal, toggleWordWrap } from "./session";
import s from "./CodeEditor.module.css";

export type { CodeEditorProps };
export { focusEditor } from "./session";

const LazyEditor = lazy(() => import("./CodeEditor"));

/**
 * Opens `path` and moves the cursor to a 1-based line and column. The
 * Problems panel and the palette's go-to-line call it. Works whether or not
 * the file is open: the reveal waits for its editor to mount.
 */
export async function revealInEditor(path: string, line?: number, column?: number): Promise<void> {
  await useProject.getState().openFile(path);
  const live = getLive();
  if (live && live.path === path) {
    if (line !== undefined) applyReveal(live.editor, line, column ?? 1);
    else live.editor.focus();
    return;
  }
  setPendingReveal(line !== undefined ? { path, line, column: column ?? 1 } : null);
}

export function CodeEditor(props: CodeEditorProps) {
  return (
    <Suspense fallback={<div className={s.fallback} />}>
      <LazyEditor {...props} />
    </Suspense>
  );
}

export function commands(): Command[] {
  return [
    {
      id: "editor.toggleWordWrap",
      title: "editor:command.toggleWordWrap",
      category: "editor",
      keybinding: "Alt+Z",
      run: () => toggleWordWrap(),
    },
    {
      id: "editor.formatDocument",
      title: "editor:command.formatDocument",
      category: "editor",
      keybinding: "Shift+Alt+F",
      when: () => getLive() !== null,
      run: async () => {
        const live = getLive();
        await live?.editor.getAction("editor.action.formatDocument")?.run();
      },
    },
    {
      id: "editor.goToLine",
      title: "editor:command.goToLine",
      category: "editor",
      // Cmd+G is "find next" on macOS, so go-to-line keeps Ctrl+G there as VS Code does.
      keybinding: isMac ? "Ctrl+G" : "Mod+G",
      when: () => useProject.getState().active !== null,
      run: () => useWorkbench.getState().openPalette(":"),
    },
  ];
}
