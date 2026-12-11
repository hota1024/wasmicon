// Command palette: run commands (">"), open project files, and go to a line (":") from one input.

import { Dialog } from "@base-ui/react/dialog";
import { FileText } from "lucide-react";
import { type KeyboardEvent, type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { type Command, isMac, registerCommands, runCommand, useCommands } from "../../core/commands";
import { basename } from "../../core/vfs/types";
import { useProject } from "../../state/project";
import { useWorkbench } from "../../state/workbench";
import { Kbd, cx } from "../../ui/primitives";
import { focusEditor, revealInEditor } from "../editor";
import { fuzzyMatch, fuzzyMatchPath, highlightRuns } from "./fuzzy";
import { parseQuery } from "./query";
import { pushRecent, readRecent } from "./recent";
import s from "./Palette.module.css";

/** Rows rendered at most; more matches than this are never useful to scroll through. */
const MAX_ROWS = 200;
/** Directories quick open never lists: build output and installed packages. */
const SKIPPED_DIRS = ["build", "node_modules", ".git"];

interface Row {
  key: string;
  /** Text matched and shown; `prefixLength` characters at the start are drawn muted. */
  label: string;
  prefixLength: number;
  indices: number[];
  detail?: string;
  detailIndices?: number[];
  keybinding?: string;
  recent?: boolean;
  icon?: ReactNode;
  run: () => void | Promise<void>;
}

/**
 * Returns focus to the editor after the palette closes, unless the command
 * moved it somewhere on purpose (another dialog, an input, a panel). The
 * palette's own elements are gone or inert by then, so focus left on them,
 * on the body or on nothing counts as "not moved".
 */
function restoreFocus(): void {
  requestAnimationFrame(() => {
    const a = document.activeElement;
    const moved =
      a instanceof HTMLElement && a !== document.body && a.isConnected && !a.closest("[data-base-ui-inert]");
    if (!moved) focusEditor();
  });
}

function isSkipped(path: string): boolean {
  return path.split("/").some((part) => SKIPPED_DIRS.includes(part));
}

function Highlighted({ text, indices, offset = 0 }: { text: string; indices: readonly number[]; offset?: number }) {
  const local = indices.filter((i) => i >= offset && i < offset + text.length).map((i) => i - offset);
  return (
    <>
      {highlightRuns(text, local).map((r, i) =>
        r.match ? (
          <mark key={i} className={s.match}>
            {r.text}
          </mark>
        ) : (
          <span key={i}>{r.text}</span>
        ),
      )}
    </>
  );
}

function useCommandRows(text: string, enabled: boolean): Row[] {
  const { t } = useTranslation();
  const all = useCommands();
  return useMemo(() => {
    if (!enabled) return [];
    const recent = readRecent();
    const rank = (c: Command) => {
      const i = recent.indexOf(c.id);
      return i < 0 ? Infinity : i;
    };
    const scored: Array<{ row: Row; score: number; rank: number }> = [];
    for (const c of all) {
      if (c.when && !c.when()) continue;
      const category = t(`common:command.category.${c.category}`);
      const title = t(c.title, c.titleArgs ?? {});
      const prefix = `${category}: `;
      const label = prefix + title;
      const m = fuzzyMatch(text, label);
      if (!m) continue;
      const r = rank(c);
      scored.push({
        score: m.score,
        rank: r,
        row: {
          key: c.id,
          label,
          prefixLength: prefix.length,
          indices: m.indices,
          keybinding: c.keybinding,
          recent: r !== Infinity,
          run: async () => {
            pushRecent(c.id);
            await runCommand(c.id);
          },
        },
      });
    }
    scored.sort((a, b) => {
      // With no query the recently run commands lead; with one, the score does
      // and recency only breaks near ties.
      if (text === "") return a.rank - b.rank || a.row.label.localeCompare(b.row.label);
      const bonus = (r: number) => (r === Infinity ? 0 : 8 - Math.min(r, 8));
      return b.score + bonus(b.rank) - (a.score + bonus(a.rank)) || a.row.label.localeCompare(b.row.label);
    });
    return scored.slice(0, MAX_ROWS).map((x) => x.row);
  }, [all, text, enabled, t]);
}

function useFileList(enabled: boolean): string[] | null {
  const fs = useProject((st) => st.fs);
  const treeVersion = useProject((st) => st.treeVersion);
  const [files, setFiles] = useState<string[] | null>(null);
  useEffect(() => {
    if (!enabled || !fs) {
      setFiles(null);
      return;
    }
    let cancelled = false;
    fs.walk()
      .then((entries) => {
        if (cancelled) return;
        setFiles(
          entries
            .filter((e) => e.kind === "file" && !isSkipped(e.path))
            .map((e) => e.path)
            .sort((a, b) => a.localeCompare(b)),
        );
      })
      .catch((err: unknown) => {
        console.error(err);
        if (!cancelled) setFiles([]);
      });
    return () => {
      cancelled = true;
    };
  }, [enabled, fs, treeVersion]);
  return files;
}

function useFileRows(text: string, files: string[] | null): Row[] {
  const tabs = useProject((st) => st.tabs);
  return useMemo(() => {
    if (!files) return [];
    const scored: Array<{ row: Row; score: number }> = [];
    for (const path of files) {
      const m = fuzzyMatchPath(text, path);
      if (!m) continue;
      const name = basename(path);
      const dir = path.slice(0, path.length - name.length).replace(/\/$/, "");
      const nameStart = path.length - name.length;
      // Open editors come first when nothing is typed yet.
      const open = tabs.indexOf(path);
      scored.push({
        score: text === "" ? (open < 0 ? 0 : 1000 - open) : m.score,
        row: {
          key: path,
          label: name,
          prefixLength: 0,
          indices: m.indices.filter((i) => i >= nameStart).map((i) => i - nameStart),
          detail: dir,
          detailIndices: m.indices.filter((i) => i < dir.length),
          icon: <FileText size={14} />,
          run: () => revealInEditor(path),
        },
      });
    }
    scored.sort((a, b) => b.score - a.score || a.row.key.localeCompare(b.row.key));
    return scored.slice(0, MAX_ROWS).map((x) => x.row);
  }, [files, text, tabs]);
}

export function CommandPalette() {
  const { t } = useTranslation();
  const open = useWorkbench((st) => st.paletteOpen);
  const initialQuery = useWorkbench((st) => st.paletteQuery);
  const closePalette = useWorkbench((st) => st.closePalette);
  const hasProject = useProject((st) => st.fs !== null);
  const active = useProject((st) => st.active);
  const [query, setQuery] = useState(initialQuery);
  const [selected, setSelected] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);

  // Each opening starts from the query the opener asked for (">", "" or ":").
  useEffect(() => {
    if (open) {
      setQuery(initialQuery);
      setSelected(0);
    }
  }, [open, initialQuery]);

  const parsed = parseQuery(query);
  const commandRows = useCommandRows(parsed.mode === "commands" ? parsed.text : "", open && parsed.mode === "commands");
  const files = useFileList(open && parsed.mode === "files");
  const fileRows = useFileRows(parsed.mode === "files" ? parsed.text : "", files);

  let rows: Row[] = [];
  let empty = "";
  if (parsed.mode === "commands") {
    rows = commandRows;
    empty = t("palette:noResults");
  } else if (parsed.mode === "files") {
    rows = fileRows;
    empty = !hasProject ? t("palette:noProject") : files === null ? t("palette:loadingFiles") : t("palette:noResults");
  } else if (!active) {
    empty = t("palette:noActiveEditor");
  } else if (parsed.line === null) {
    empty = t("palette:goToLineHint");
  } else {
    const { line, column } = parsed;
    const label =
      column !== null ? t("palette:goToLineColumn", { line, column }) : t("palette:goToLine", { line });
    rows = [{ key: "line", label, prefixLength: 0, indices: [], run: () => revealInEditor(active, line, column ?? 1) }];
  }

  const current = Math.min(selected, Math.max(0, rows.length - 1));

  useEffect(() => {
    listRef.current?.querySelector<HTMLElement>(`[data-index="${current}"]`)?.scrollIntoView({ block: "nearest" });
  }, [current, rows]);

  const choose = (row: Row | undefined) => {
    if (!row) return;
    closePalette();
    Promise.resolve(row.run()).catch((err: unknown) => console.error(err));
  };

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.nativeEvent.isComposing) return;
    const n = rows.length;
    // Ctrl+N / Ctrl+P move like the arrows on macOS only; elsewhere Ctrl+P is quick open.
    if (e.key === "ArrowDown" || (isMac && e.key === "n" && e.ctrlKey)) {
      e.preventDefault();
      if (n) setSelected((current + 1) % n);
    } else if (e.key === "ArrowUp" || (isMac && e.key === "p" && e.ctrlKey)) {
      e.preventDefault();
      if (n) setSelected((current - 1 + n) % n);
    } else if (e.key === "PageDown") {
      e.preventDefault();
      if (n) setSelected(Math.min(n - 1, current + 10));
    } else if (e.key === "PageUp") {
      e.preventDefault();
      if (n) setSelected(Math.max(0, current - 10));
    } else if (e.key === "Enter") {
      e.preventDefault();
      choose(rows[current]);
    }
  };

  const placeholder =
    parsed.mode === "commands" ? t("palette:placeholderCommandInput") : t("palette:placeholderFiles");
  const optionId = (i: number) => `palette-option-${i}`;

  return (
    <Dialog.Root
      open={open}
      onOpenChange={(o) => !o && closePalette()}
      onOpenChangeComplete={(o) => {
        if (!o) restoreFocus();
      }}
    >
      <Dialog.Portal>
        <Dialog.Backdrop className={s.backdrop} />
        <Dialog.Popup className={s.popup} initialFocus={inputRef} finalFocus={false} aria-label={t("palette:label")}>
          <Dialog.Title className={s.srOnly}>{t("palette:label")}</Dialog.Title>
          <input
            ref={inputRef}
            className={s.input}
            value={query}
            placeholder={placeholder}
            spellCheck={false}
            autoComplete="off"
            role="combobox"
            aria-expanded
            aria-controls="palette-list"
            aria-activedescendant={rows.length ? optionId(current) : undefined}
            aria-label={placeholder}
            onChange={(e) => {
              setQuery(e.target.value);
              setSelected(0);
            }}
            onKeyDown={onKeyDown}
          />
          <div ref={listRef} id="palette-list" role="listbox" className={s.list}>
            {rows.length === 0 && <div className={s.empty}>{empty}</div>}
            {rows.map((row, i) => (
              <div
                key={row.key}
                id={optionId(i)}
                role="option"
                aria-selected={i === current}
                data-index={i}
                className={cx(s.row, i === current && s.rowSelected)}
                onMouseMove={() => i !== current && setSelected(i)}
                // Keep focus in the input so typing continues after a click elsewhere in the list.
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => choose(row)}
              >
                {row.icon && <span className={s.icon}>{row.icon}</span>}
                <span className={s.label}>
                  {row.prefixLength > 0 && (
                    <span className={s.prefix}>
                      <Highlighted text={row.label.slice(0, row.prefixLength)} indices={row.indices} />
                    </span>
                  )}
                  <Highlighted text={row.label.slice(row.prefixLength)} indices={row.indices} offset={row.prefixLength} />
                </span>
                {row.detail && (
                  <span className={s.detail}>
                    <Highlighted text={row.detail} indices={row.detailIndices ?? []} />
                  </span>
                )}
                <span className={s.trailing}>
                  {row.recent && <span className={s.recent}>{t("palette:recentlyUsed")}</span>}
                  {row.keybinding && <Kbd binding={row.keybinding} />}
                </span>
              </div>
            ))}
          </div>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

export function commands(): Command[] {
  const wb = () => useWorkbench.getState();
  return [
    {
      id: "palette.open",
      title: "palette:showCommands",
      category: "view",
      keybinding: "Mod+Shift+P",
      run: () => wb().openPalette(">"),
    },
    {
      id: "palette.quickOpen",
      title: "palette:goToFile",
      category: "file",
      keybinding: "Mod+P",
      when: () => useProject.getState().fs !== null,
      run: () => wb().openPalette(""),
    },
  ];
}

// Registered when the workbench imports the palette, before its first render,
// so the top bar and the empty editor find the bindings with getCommand().
registerCommands(commands());
