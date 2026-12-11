// The explorer side bar: the project's file tree with lazy folders, a context menu, inline create and rename, and keyboard navigation.

import { ContextMenu } from "@base-ui/react/context-menu";
import {
  ChevronDown,
  ChevronRight,
  ChevronsDownUp,
  File,
  FileCode,
  FileJson,
  FilePlus,
  FileText,
  Folder,
  FolderOpen,
  FolderPlus,
  RefreshCw,
} from "lucide-react";
import { type KeyboardEvent, type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { type DirEntry, basename, dirname } from "../../core/vfs/types";
import { useProject } from "../../state/project";
import { Button, Dialog, IconButton } from "../../ui/primitives";
import { createEntry, deleteEntry, renameEntry } from "./actions";
import { useProjectUi } from "./store";
import { type TreeRow, flattenTree, isBuildOutput, validEntryName } from "./tree";
import s from "./project.module.css";

type Editing =
  | { mode: "create"; parent: string; kind: "file" | "directory" }
  | { mode: "rename"; entry: DirEntry }
  | null;

const INDENT = 12;

function iconFor(entry: DirEntry, open: boolean) {
  if (entry.kind === "directory") return open ? <FolderOpen size={14} /> : <Folder size={14} />;
  if (/\.(ts|js|rs|wat)$/.test(entry.name)) return <FileCode size={14} />;
  if (/\.json$/.test(entry.name)) return <FileJson size={14} />;
  if (/\.(md|txt|toml)$/.test(entry.name) || entry.name.startsWith(".")) return <FileText size={14} />;
  return <File size={14} />;
}

/** Loads the root and every expanded folder; re-reads all of them when the tree changes. */
function useChildren(): Record<string, DirEntry[]> {
  const fs = useProject((st) => st.fs);
  const version = useProject((st) => st.treeVersion);
  const expanded = useProjectUi((st) => st.expanded);
  const [children, setChildren] = useState<Record<string, DirEntry[]>>({});
  const loaded = useRef<{ fs: unknown; version: number; dirs: Record<string, DirEntry[]> }>({ fs: null, version: -1, dirs: {} });

  useEffect(() => {
    if (!fs) return;
    let live = true;
    const full = loaded.current.fs !== fs || loaded.current.version !== version;
    const dirs = ["", ...expanded].filter((d) => full || !(d in loaded.current.dirs));
    if (dirs.length === 0) return;
    void Promise.all(dirs.map(async (d) => [d, await fs.list(d).catch(() => null)] as const)).then((lists) => {
      if (!live) return;
      const next = full ? {} : { ...loaded.current.dirs };
      for (const [d, list] of lists) if (list) next[d] = list;
      loaded.current = { fs, version, dirs: next };
      setChildren(next);
    });
    return () => {
      live = false;
    };
  }, [fs, version, expanded]);

  return fs ? children : {};
}

function InlineInput({
  initial,
  depth,
  icon,
  onCommit,
  onCancel,
}: {
  initial: string;
  depth: number;
  icon: ReactNode;
  onCommit: (name: string) => void;
  onCancel: () => void;
}) {
  const { t } = useTranslation();
  const [value, setValue] = useState(initial);
  const ref = useRef<HTMLInputElement>(null);
  const done = useRef(false);

  useEffect(() => {
    // Deferred: the context menu returns focus to its trigger as it closes.
    const id = setTimeout(() => {
      const el = ref.current;
      if (!el) return;
      el.focus();
      const dot = initial.lastIndexOf(".");
      el.setSelectionRange(0, dot > 0 ? dot : initial.length);
    }, 0);
    return () => clearTimeout(id);
  }, [initial]);

  const finish = (commit: boolean) => {
    if (done.current) return;
    done.current = true;
    if (commit && validEntryName(value) && value !== initial) onCommit(value);
    else onCancel();
  };

  return (
    <div className={s.row} style={{ paddingLeft: 8 + depth * INDENT + 14 }}>
      <span className={s.rowIcon}>{icon}</span>
      <input
        ref={ref}
        className={s.inlineInput}
        value={value}
        spellCheck={false}
        aria-label={t("project:explorer.nameInput")}
        aria-invalid={value !== "" && !validEntryName(value)}
        onChange={(e) => setValue(e.target.value)}
        onBlur={() => finish(true)}
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          e.stopPropagation();
          if (e.key === "Enter") finish(true);
          else if (e.key === "Escape") finish(false);
        }}
      />
    </div>
  );
}

export function ExplorerView() {
  const { t } = useTranslation();
  const fs = useProject((st) => st.fs);
  const meta = useProject((st) => st.meta);
  const active = useProject((st) => st.active);
  const openFile = useProject((st) => st.openFile);
  const touchTree = useProject((st) => st.touchTree);
  const expanded = useProjectUi((st) => st.expanded);
  const selected = useProjectUi((st) => st.selected);
  const select = useProjectUi((st) => st.select);
  const toggle = useProjectUi((st) => st.toggleExpanded);
  const setExpanded = useProjectUi((st) => st.setExpanded);
  const showError = useProjectUi((st) => st.showError);

  const children = useChildren();
  const [editing, setEditing] = useState<Editing>(null);
  const [confirm, setConfirm] = useState<DirEntry | null>(null);
  const [menuTarget, setMenuTarget] = useState<DirEntry | null>(null);
  const opensInput = useRef(false);
  const treeRef = useRef<HTMLDivElement>(null);

  const expandedSet = useMemo(() => new Set(expanded), [expanded]);
  const rows = useMemo(
    () => flattenTree(children, expandedSet, editing?.mode === "create" ? editing.parent : null),
    [children, expandedSet, editing],
  );
  const entries = rows.flatMap((r) => (r.type === "entry" ? [r.entry] : []));
  const byPath = useMemo(() => new Map(entries.map((e) => [e.path, e])), [entries]);

  useEffect(() => {
    if (!selected) return;
    treeRef.current?.querySelector(`[data-path="${CSS.escape(selected)}"]`)?.scrollIntoView({ block: "nearest" });
  }, [selected, rows]);

  if (!fs || !meta) return <div className={s.emptyTree}>{t("project:explorer.noProject")}</div>;

  const run = (p: Promise<void>) =>
    p.catch((e: unknown) => showError({ key: "error.op", args: { message: e instanceof Error ? e.message : String(e) } }));

  /** The folder new entries go in: the target folder itself, or the folder holding the target file. */
  const parentFor = (target: DirEntry | null) => (!target ? "" : target.kind === "directory" ? target.path : dirname(target.path));

  const startCreate = (kind: "file" | "directory", target: DirEntry | null = selected ? (byPath.get(selected) ?? null) : null) => {
    const parent = parentFor(target);
    if (parent) toggle(parent, true);
    opensInput.current = true;
    setEditing({ mode: "create", parent, kind });
  };

  const startRename = (entry: DirEntry | null) => {
    if (!entry) return;
    opensInput.current = true;
    setEditing({ mode: "rename", entry });
  };

  const activate = (entry: DirEntry) => {
    select(entry.path);
    if (entry.kind === "directory") toggle(entry.path);
    else void run(openFile(entry.path));
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (editing) return;
    const i = selected ? entries.findIndex((x) => x.path === selected) : -1;
    const cur = i >= 0 ? entries[i] : undefined;
    const handled = () => {
      e.preventDefault();
      e.stopPropagation();
    };
    switch (e.key) {
      case "ArrowDown": {
        const next = entries[Math.min(i + 1, entries.length - 1)];
        if (next) select(next.path);
        return handled();
      }
      case "ArrowUp": {
        const prev = entries[Math.max(i - 1, 0)];
        if (prev) select(prev.path);
        return handled();
      }
      case "ArrowRight":
        if (cur?.kind === "directory") {
          if (!expandedSet.has(cur.path)) toggle(cur.path, true);
          else {
            const first = entries[i + 1];
            if (first && dirname(first.path) === cur.path) select(first.path);
          }
        }
        return handled();
      case "ArrowLeft":
        if (cur?.kind === "directory" && expandedSet.has(cur.path)) toggle(cur.path, false);
        else if (cur && dirname(cur.path)) select(dirname(cur.path));
        return handled();
      case "Home":
        if (entries[0]) select(entries[0].path);
        return handled();
      case "End": {
        const last = entries[entries.length - 1];
        if (last) select(last.path);
        return handled();
      }
      case "Enter":
        if (cur) activate(cur);
        return handled();
      case "F2":
        startRename(cur ?? null);
        return handled();
      case "Delete":
        if (cur) setConfirm(cur);
        return handled();
      case "Backspace":
        // Cmd+Backspace is the macOS delete key in file lists.
        if (cur && (e.metaKey || e.ctrlKey)) {
          setConfirm(cur);
          return handled();
        }
        return;
    }
  };

  const renderRow = (row: TreeRow) => {
    if (row.type === "input" && editing?.mode === "create") {
      const kind = editing.kind;
      return (
        <InlineInput
          key={`input:${row.parent}`}
          initial=""
          depth={row.depth}
          icon={kind === "directory" ? <Folder size={14} /> : <File size={14} />}
          onCancel={() => setEditing(null)}
          onCommit={(name) => {
            setEditing(null);
            void run(createEntry(row.parent, name, kind));
          }}
        />
      );
    }
    if (row.type !== "entry") return null;
    const { entry, depth } = row;
    if (editing?.mode === "rename" && editing.entry.path === entry.path) {
      return (
        <InlineInput
          key={entry.path}
          initial={entry.name}
          depth={depth}
          icon={iconFor(entry, row.expanded)}
          onCancel={() => setEditing(null)}
          onCommit={(name) => {
            setEditing(null);
            void run(renameEntry(entry.path, name, entry.kind));
          }}
        />
      );
    }
    const isDir = entry.kind === "directory";
    return (
      <div
        key={entry.path}
        role="treeitem"
        aria-level={depth + 1}
        aria-expanded={isDir ? row.expanded : undefined}
        aria-selected={selected === entry.path}
        data-path={entry.path}
        data-selected={selected === entry.path}
        data-active={active === entry.path}
        data-dimmed={isBuildOutput(entry.path)}
        className={s.row}
        style={{ paddingLeft: 8 + depth * INDENT }}
        title={entry.path}
        onClick={() => {
          activate(entry);
          treeRef.current?.focus();
        }}
        onContextMenu={() => {
          select(entry.path);
          setMenuTarget(entry);
        }}
      >
        <span className={s.rowIcon}>{isDir ? row.expanded ? <ChevronDown size={14} /> : <ChevronRight size={14} /> : <span style={{ width: 14 }} />}</span>
        <span className={s.rowIcon}>{iconFor(entry, row.expanded)}</span>
        <span className={s.rowName}>{entry.name}</span>
      </div>
    );
  };

  const storage = meta.storage === "opfs" ? t("project:storage.browser") : fs.label || meta.name;
  const target = menuTarget;

  return (
    <div className={s.explorer}>
      <div className={s.explorerHeader}>
        <div className={s.explorerTitle} title={storage}>
          <span className={s.explorerName}>{meta.name}</span>
          <span className={s.storage}>{meta.storage === "opfs" ? storage : t("project:explorer.inFolder", { folder: storage })}</span>
        </div>
        <IconButton label={t("project:explorer.newFile")} onClick={() => startCreate("file")}>
          <FilePlus size={14} />
        </IconButton>
        <IconButton label={t("project:explorer.newFolder")} onClick={() => startCreate("directory")}>
          <FolderPlus size={14} />
        </IconButton>
        <IconButton label={t("project:explorer.refresh")} onClick={touchTree}>
          <RefreshCw size={14} />
        </IconButton>
        <IconButton label={t("project:explorer.collapseAll")} onClick={() => setExpanded([])}>
          <ChevronsDownUp size={14} />
        </IconButton>
      </div>

      <ContextMenu.Root>
        <ContextMenu.Trigger
          ref={treeRef}
          className={s.tree}
          role="tree"
          aria-label={t("project:explorer.treeLabel")}
          tabIndex={0}
          onKeyDown={onKeyDown}
          onContextMenuCapture={() => setMenuTarget(null)}
        >
          {rows.map(renderRow)}
          {rows.length === 0 && children[""] && <div className={s.emptyTree}>{t("project:explorer.empty")}</div>}
        </ContextMenu.Trigger>
        <ContextMenu.Portal>
          <ContextMenu.Positioner>
            <ContextMenu.Popup
              className={s.menu}
              finalFocus={() => {
                // Keep focus away from the tree when an item opened an inline input.
                const keep = !opensInput.current;
                opensInput.current = false;
                return keep;
              }}
            >
              <ContextMenu.Item className={s.menuItem} onClick={() => startCreate("file", target)}>
                <FilePlus size={13} />
                {t("project:explorer.newFile")}
              </ContextMenu.Item>
              <ContextMenu.Item className={s.menuItem} onClick={() => startCreate("directory", target)}>
                <FolderPlus size={13} />
                {t("project:explorer.newFolder")}
              </ContextMenu.Item>
              <ContextMenu.Separator className={s.menuSeparator} />
              <ContextMenu.Item className={s.menuItem} disabled={!target} onClick={() => startRename(target)}>
                {t("project:explorer.rename")}
                <span className={s.menuKey}>F2</span>
              </ContextMenu.Item>
              <ContextMenu.Item className={s.menuItem} data-danger disabled={!target} onClick={() => target && setConfirm(target)}>
                {t("project:explorer.delete")}
                <span className={s.menuKey}>{t("project:explorer.deleteKey")}</span>
              </ContextMenu.Item>
            </ContextMenu.Popup>
          </ContextMenu.Positioner>
        </ContextMenu.Portal>
      </ContextMenu.Root>

      <Dialog
        open={confirm !== null}
        onOpenChange={(o) => !o && setConfirm(null)}
        title={t("project:explorer.deleteTitle", { name: confirm ? basename(confirm.path) : "" })}
        description={
          confirm?.kind === "directory"
            ? t("project:explorer.deleteFolderBody", { path: confirm.path })
            : t("project:explorer.deleteFileBody", { path: confirm?.path ?? "" })
        }
        footer={
          <>
            <Button variant="ghost" onClick={() => setConfirm(null)}>
              {t("project:action.cancel")}
            </Button>
            <Button
              variant="danger"
              onClick={() => {
                const c = confirm;
                setConfirm(null);
                if (c) void run(deleteEntry(c.path));
                treeRef.current?.focus();
              }}
            >
              {t("project:action.delete")}
            </Button>
          </>
        }
      />
    </div>
  );
}
