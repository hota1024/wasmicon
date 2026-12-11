// The WAT view of one .wasm file: a summary header and a read-only Monaco editor, loaded as a lazy chunk.

import { Check, Copy, LoaderCircle, TriangleAlert } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useProject } from "../../state/project";
import { useWorkbench } from "../../state/workbench";
import { readToken } from "../../ui/theme";
import { Button } from "../../ui/primitives";
import { formatBytes, useBuild } from "../build";
import { monaco } from "../editor/setup";
import { themeName } from "../editor/themes";
import { disassemble } from "./client";
import { WasmViewError, type WatResult } from "./convert";
import { setShownWat } from "./session";
import { WAT_LANGUAGE_ID, registerWat } from "./wat";
import s from "./wasmView.module.css";

registerWat(monaco);

type ViewState =
  | { status: "loading" }
  | { status: "ready"; result: WatResult }
  | { status: "error"; kind: "notModule" | "invalid" | "read"; message: string };

export default function WasmViewer({ path }: { path: string }) {
  const { t } = useTranslation();
  const fs = useProject((st) => st.fs);
  // A rebuild rewrites build/*.wasm in place and a file operation may replace
  // the file, so either one is a reason to read the bytes again.
  const treeVersion = useProject((st) => st.treeVersion);
  const finishedAt = useBuild((st) => st.finishedAt);
  const theme = useWorkbench((st) => st.theme);
  const [view, setView] = useState<ViewState>({ status: "loading" });
  const [busy, setBusy] = useState(true);
  const [copied, setCopied] = useState(false);
  const host = useRef<HTMLDivElement>(null);
  const editorRef = useRef<monaco.editor.IStandaloneCodeEditor | null>(null);

  useEffect(() => {
    if (!fs) return;
    let cancelled = false;
    setBusy(true);
    void (async () => {
      let next: ViewState;
      let bytes: Uint8Array | null = null;
      try {
        bytes = await fs.readBytes(path);
        next = { status: "ready", result: await disassemble(bytes) };
      } catch (err) {
        const message = err instanceof Error ? err.message : String(err);
        if (bytes === null) next = { status: "error", kind: "read", message };
        else next = { status: "error", kind: err instanceof WasmViewError ? err.kind : "invalid", message };
      }
      if (cancelled) return;
      if (next.status === "error") setShownWat(path, null);
      setView(next);
      setBusy(false);
    })();
    return () => {
      cancelled = true;
    };
  }, [fs, path, treeVersion, finishedAt]);

  // One editor per mount; the workbench remounts the viewer per file.
  useEffect(() => {
    const el = host.current;
    if (!el) return;
    const model = monaco.editor.createModel("", WAT_LANGUAGE_ID);
    const editor = monaco.editor.create(el, {
      model,
      theme: themeName(useWorkbench.getState().theme),
      fontFamily: readToken("--font-mono") || "monospace",
      fontSize: 13,
      lineHeight: 20,
      readOnly: true,
      domReadOnly: true,
      automaticLayout: true,
      minimap: { enabled: false },
      scrollBeyondLastLine: false,
      renderLineHighlight: "line",
      smoothScrolling: true,
      fixedOverflowWidgets: true,
      padding: { top: 8 },
    });
    editorRef.current = editor;
    return () => {
      editor.dispose();
      model.dispose();
      editorRef.current = null;
      setShownWat(path, null);
    };
  }, [path]);

  const wat = view.status === "ready" ? view.result.wat : null;
  useEffect(() => {
    const editor = editorRef.current;
    const model = editor?.getModel();
    if (!editor || !model || wat === null) return;
    setShownWat(path, wat);
    if (model.getValue() === wat) return;
    // A refresh after a rebuild keeps the reader where they were.
    const top = editor.getScrollTop();
    const left = editor.getScrollLeft();
    model.setValue(wat);
    editor.setScrollPosition({ scrollTop: top, scrollLeft: left });
  }, [wat, path]);

  useEffect(() => {
    monaco.editor.setTheme(themeName(theme));
  }, [theme]);

  async function copy() {
    if (wat === null) return;
    try {
      await navigator.clipboard.writeText(wat);
    } catch {
      // Clipboard access denied: the button simply does not confirm.
      return;
    }
    setCopied(true);
    setTimeout(() => setCopied(false), 1500);
  }

  const summary = view.status === "ready" ? view.result.summary : null;

  return (
    <div className={s.root}>
      <div className={s.header}>
        {summary && (
          <div className={s.stats}>
            <span>{formatBytes(summary.size)}</span>
            <span>{t("wasmView:stats.imports", { count: summary.imports })}</span>
            <span>{t("wasmView:stats.exports", { count: summary.exports })}</span>
            <span>{t("wasmView:stats.functions", { count: summary.functions })}</span>
          </div>
        )}
        {busy && (
          <span className={s.busy}>
            <LoaderCircle size={13} className={s.spin} />
            {t("wasmView:converting")}
          </span>
        )}
        <span className={s.spacer} />
        <Button variant="ghost" onClick={() => void copy()} disabled={wat === null}>
          {copied ? <Check size={13} /> : <Copy size={13} />}
          {copied ? t("wasmView:copied") : t("wasmView:copyWat")}
        </Button>
      </div>
      <div className={s.body}>
        <div ref={host} className={s.editor} hidden={view.status !== "ready"} />
        {view.status === "loading" && (
          <div className={s.placeholder}>
            <LoaderCircle size={20} className={s.spin} />
            {t("wasmView:converting")}
          </div>
        )}
        {view.status === "error" && (
          <div className={s.placeholder} role="alert">
            <div className={s.errorTitle}>
              <TriangleAlert size={16} />
              {t(`wasmView:error.${view.kind}`)}
            </div>
            <pre className={s.errorDetail}>{view.message}</pre>
          </div>
        )}
      </div>
    </div>
  );
}
