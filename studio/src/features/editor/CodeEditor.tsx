// The Monaco editor of one open file; the workbench mounts one per active tab.

import { useEffect, useRef } from "react";
import { useWorkbench } from "../../state/workbench";
import { readToken } from "../../ui/theme";
import { modelFor, syncModel } from "./models";
import {
  applyReveal,
  getLive,
  getWordWrap,
  pendingReveal,
  setLive,
  setPendingReveal,
  toggleWordWrap,
  viewStates,
} from "./session";
import { monaco } from "./setup";
import { themeName } from "./themes";
import { attachVim } from "./vim";
import s from "./CodeEditor.module.css";

export interface CodeEditorProps {
  path: string;
  value: string;
  onChange: (value: string) => void;
  readOnly?: boolean;
}

export default function CodeEditor({ path, value, onChange, readOnly }: CodeEditorProps) {
  const host = useRef<HTMLDivElement>(null);
  const editorRef = useRef<monaco.editor.IStandaloneCodeEditor | null>(null);
  const onChangeRef = useRef(onChange);
  onChangeRef.current = onChange;
  // Set while this component writes `value` into the model, so that edit is not echoed back.
  const applying = useRef(false);
  const theme = useWorkbench((st) => st.theme);
  const vim = useWorkbench((st) => st.vim);

  // Create the editor once per mount; the workbench remounts per file.
  useEffect(() => {
    const el = host.current;
    if (!el) return;
    const model = modelFor(path, value);
    syncModel(model, value);
    const editor = monaco.editor.create(el, {
      model,
      theme: themeName(useWorkbench.getState().theme),
      fontFamily: readToken("--font-mono") || "monospace",
      fontSize: 13,
      lineHeight: 20,
      automaticLayout: true,
      minimap: { enabled: false },
      scrollBeyondLastLine: false,
      renderLineHighlight: "line",
      smoothScrolling: true,
      tabSize: 2,
      wordWrap: getWordWrap() ? "on" : "off",
      readOnly: !!readOnly,
      fixedOverflowWidgets: true,
      padding: { top: 8 },
    });
    editorRef.current = editor;

    const state = viewStates.get(path);
    if (state) editor.restoreViewState(state);
    if (pendingReveal && pendingReveal.path === path) {
      applyReveal(editor, pendingReveal.line, pendingReveal.column);
      setPendingReveal(null);
    } else {
      editor.focus();
    }

    // macOS turns Alt+Z into a character, so the global key binding cannot
    // see it; Monaco matches key codes and catches it here instead.
    editor.addCommand(monaco.KeyMod.Alt | monaco.KeyCode.KeyZ, () => toggleWordWrap());

    const sub = model.onDidChangeContent(() => {
      if (!applying.current) onChangeRef.current(model.getValue());
    });
    setLive({ path, editor });

    return () => {
      sub.dispose();
      viewStates.set(path, editor.saveViewState() as monaco.editor.ICodeEditorViewState);
      if (getLive()?.editor === editor) setLive(null);
      // The model stays: it keeps the undo history for when the tab comes back.
      editor.dispose();
      editorRef.current = null;
    };
    // `value` only seeds a new model; later values arrive through the effect below.
  }, [path]);

  // Text changed outside this editor (the manifest editor, a revert).
  useEffect(() => {
    const model = editorRef.current?.getModel();
    if (!model) return;
    applying.current = true;
    try {
      syncModel(model, value);
    } finally {
      applying.current = false;
    }
  }, [value]);

  useEffect(() => {
    editorRef.current?.updateOptions({ readOnly: !!readOnly });
  }, [readOnly]);

  useEffect(() => {
    monaco.editor.setTheme(themeName(theme));
  }, [theme]);

  useEffect(() => {
    const editor = editorRef.current;
    if (!vim || !editor) return;
    let detach: (() => void) | null = null;
    let cancelled = false;
    void attachVim(editor, document.getElementById("vim-status")).then((d) => {
      if (cancelled) d();
      else detach = d;
    });
    return () => {
      cancelled = true;
      detach?.();
    };
  }, [vim, path]);

  return <div ref={host} className={s.root} data-path={path} />;
}
