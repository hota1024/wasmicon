// The dock: editor tabs and tool panels (Console, UART, Build, Problems) as dockview panels.
//
// Every tab can be dragged into any group or onto a group's edge to split it,
// so the user composes the screen freely. The project store stays the source
// of truth for which files are open and which one is active; this module keeps
// the dock in step with it in both directions. The arrangement is saved per
// project in localStorage and restored when the project opens again.

import {
  type DockviewApi,
  type DockviewGroupPanel,
  DockviewReact,
  type DockviewReadyEvent,
  type DockviewTheme,
  type IDockviewPanel,
  type IDockviewPanelHeaderProps,
  type IDockviewPanelProps,
  type SerializedDockview,
} from "dockview-react";
import "dockview-react/dist/styles/dockview.css";
import {
  Binary,
  Braces,
  Cable,
  CircleAlert,
  File,
  FileCode2,
  FileCog,
  FileText,
  Hammer,
  House,
  type LucideIcon,
  SquareTerminal,
  X,
} from "lucide-react";
import { type ReactNode, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { BuildPanel, ProblemsPanel, useBuild } from "../../features/build";
import { CodeEditor } from "../../features/editor";
import { ManifestEditor } from "../../features/manifest";
import { Welcome } from "../../features/project";
import { ConsolePanel, UartPanel } from "../../features/terminal";
import { WasmViewer } from "../../features/wasm-view";
import { basename } from "../../core/vfs/types";
import i18n from "../../i18n";
import { isBinaryPath, useProject } from "../../state/project";
import { type PanelTab, useWorkbench } from "../../state/workbench";
import s from "./Workbench.module.css";

const TOOLS: Array<{ id: PanelTab; title: string; render: () => ReactNode }> = [
  { id: "console", title: "common:panel.console", render: () => <ConsolePanel /> },
  { id: "uart", title: "common:panel.uart", render: () => <UartPanel /> },
  { id: "build", title: "common:panel.build", render: () => <BuildPanel /> },
  { id: "problems", title: "common:panel.problems", render: () => <ProblemsPanel /> },
];

/** Height of the tool group when the dock places it under the editors. */
const TOOL_HEIGHT = 240;
const WELCOME = "welcome";
const LAYOUT_PREFIX = "studio.layout.";

const fileId = (path: string) => `file:${path}`;
const toolId = (tool: PanelTab) => `tool:${tool}`;

function filePath(p: IDockviewPanel): string | null {
  return p.id.startsWith("file:") ? p.id.slice(5) : null;
}
function isTool(p: IDockviewPanel): boolean {
  return p.id.startsWith("tool:");
}
/** Panels that belong in the editor area: files and the welcome page. */
function isEditorLike(p: IDockviewPanel): boolean {
  return filePath(p) !== null || p.id === WELCOME;
}

// A theme without its own variables: the dock's wrapper element supplies
// them from the design tokens (Workbench.module.css), so dark and light
// follow the rest of the workbench.
const theme: DockviewTheme = { name: "studio", className: "studio-dock" };

let api: DockviewApi | null = null;
/** Set while this module changes the dock, so its own changes are not echoed back to the stores. */
let syncing = false;
let layoutKey = "none";
let saveTimer: ReturnType<typeof setTimeout> | undefined;

function withSync(fn: () => void): void {
  const was = syncing;
  syncing = true;
  try {
    fn();
  } finally {
    syncing = was;
  }
}

function groupOf(a: DockviewApi, pick: (p: IDockviewPanel) => boolean): DockviewGroupPanel | undefined {
  const active = a.activePanel;
  if (active && pick(active)) return active.group;
  return a.panels.find(pick)?.group;
}

function addFile(a: DockviewApi, path: string, inactive: boolean): void {
  const editors = groupOf(a, isEditorLike);
  const tools = groupOf(a, isTool);
  const below = !editors && tools;
  a.addPanel({
    id: fileId(path),
    component: "file",
    params: { path },
    title: basename(path),
    inactive,
    ...(editors
      ? { position: { referenceGroup: editors } }
      : tools
        ? { position: { referenceGroup: tools, direction: "above" as const } }
        : {}),
  });
  if (below) tools.api.setSize({ height: TOOL_HEIGHT });
}

function addTool(a: DockviewApi, tool: PanelTab, inactive: boolean): void {
  const tools = groupOf(a, isTool);
  const editors = groupOf(a, isEditorLike);
  const def = TOOLS.find((t) => t.id === tool);
  if (!def) return;
  a.addPanel({
    id: toolId(tool),
    component: "tool",
    params: { tool },
    title: i18n.t(def.title),
    // Terminals keep their scrollback while another tab covers them.
    renderer: "always",
    inactive,
    ...(tools
      ? { position: { referenceGroup: tools } }
      : editors
        ? { position: { referenceGroup: editors, direction: "below" as const } }
        : {}),
  });
  if (!tools && editors) a.getPanel(toolId(tool))?.group.api.setSize({ height: TOOL_HEIGHT });
}

function addWelcome(a: DockviewApi): void {
  const tools = groupOf(a, isTool);
  a.addPanel({
    id: WELCOME,
    component: "welcome",
    title: i18n.t("common:welcome"),
    ...(tools ? { position: { referenceGroup: tools, direction: "above" as const } } : {}),
  });
  if (tools) tools.api.setSize({ height: TOOL_HEIGHT });
}

function defaultLayout(a: DockviewApi): void {
  TOOLS.forEach((t, i) => addTool(a, t.id, i > 0));
}

/** Brings the dock in line with the project store: open files, the active file, the welcome page. */
function reconcile(): void {
  const a = api;
  if (!a) return;
  const { fs, tabs, active } = useProject.getState();
  withSync(() => {
    const welcome = a.getPanel(WELCOME);
    if (fs && welcome) welcome.api.close();
    if (!fs && !welcome) addWelcome(a);
    for (const p of [...a.panels]) {
      const path = filePath(p);
      if (path !== null && !tabs.includes(path)) p.api.close();
    }
    for (const t of tabs) if (!a.getPanel(fileId(t))) addFile(a, t, t !== active);
    if (active) {
      const p = a.getPanel(fileId(active));
      if (p && a.activePanel !== p) p.api.setActive();
    }
  });
}

function save(): void {
  if (!api) return;
  try {
    localStorage.setItem(LAYOUT_PREFIX + layoutKey, JSON.stringify(api.toJSON()));
  } catch {
    // A full or blocked storage loses the arrangement, nothing else.
  }
}

function scheduleSave(): void {
  clearTimeout(saveTimer);
  saveTimer = setTimeout(save, 300);
}

/** Replaces the dock with the layout saved for `key`, or the default one. */
async function load(key: string): Promise<void> {
  const a = api;
  if (!a) return;
  layoutKey = key;
  const raw = localStorage.getItem(LAYOUT_PREFIX + key);
  withSync(() => {
    a.clear();
    try {
      if (raw) a.fromJSON(JSON.parse(raw) as SerializedDockview);
      else defaultLayout(a);
    } catch {
      a.clear();
      defaultLayout(a);
    }
  });
  // Files the saved layout shows are opened in the project store; a file
  // that is gone takes its panel with it.
  const project = useProject.getState();
  const shown = a.panels.map(filePath).filter((p): p is string => p !== null);
  const focused = a.activePanel ? filePath(a.activePanel) : null;
  for (const path of shown) {
    if (project.tabs.includes(path)) continue;
    const exists = project.fs ? await project.fs.exists(path) : false;
    if (exists) {
      await useProject.getState().openFile(path);
    } else {
      withSync(() => a.getPanel(fileId(path))?.api.close());
    }
  }
  if (focused && useProject.getState().tabs.includes(focused)) useProject.getState().setActive(focused);
  reconcile();
}

/** Forgets the saved arrangement of the current project and lays the dock out afresh. */
export function resetLayout(): void {
  localStorage.removeItem(LAYOUT_PREFIX + layoutKey);
  void load(layoutKey);
}

function onReady(e: DockviewReadyEvent): void {
  api = e.api;
  e.api.onDidRemovePanel((p) => {
    if (syncing) return;
    const path = filePath(p);
    if (path !== null && useProject.getState().tabs.includes(path)) useProject.getState().closeFile(path);
    if (isTool(p) && !e.api.panels.some(isTool)) useWorkbench.setState({ panelVisible: false });
  });
  e.api.onDidActivePanelChange((ev) => {
    if (syncing || !ev.panel) return;
    const path = filePath(ev.panel);
    if (path !== null) useProject.getState().setActive(path);
  });
  e.api.onDidLayoutChange(() => scheduleSave());
  const meta = useProject.getState().meta;
  void load(meta?.id ?? "none");
}

// Store subscriptions live for the page's lifetime; the dock is mounted once.
let lastProject: string | null = null;
useProject.subscribe((st, prev) => {
  const id = st.meta?.id ?? null;
  if (id !== lastProject) {
    // Another project: keep the old arrangement, then show the new one's.
    save();
    lastProject = id;
    void load(id ?? "none");
    return;
  }
  if (st.tabs !== prev.tabs || st.active !== prev.active || st.fs !== prev.fs) reconcile();
});

useWorkbench.subscribe((st, prev) => {
  const a = api;
  if (!a) return;
  if (st.panelRequest !== prev.panelRequest) {
    withSync(() => {
      const p = a.getPanel(toolId(st.panelTab));
      if (p) p.api.setActive();
      else addTool(a, st.panelTab, false);
    });
  } else if (st.panelVisible !== prev.panelVisible) {
    withSync(() => {
      if (st.panelVisible) {
        if (!a.panels.some(isTool)) TOOLS.forEach((t, i) => addTool(a, t.id, i > 0));
      } else {
        for (const p of a.panels.filter(isTool)) p.api.close();
      }
    });
  }
});

function FileView({ params }: IDockviewPanelProps<{ path: string }>) {
  const path = params.path;
  const text = useProject((st) => st.buffers[path]?.text);
  const setText = useProject((st) => st.setText);
  if (path.endsWith(".wasm")) return <WasmViewer path={path} />;
  if (isBinaryPath(path)) return <div className={s.unsupported}>{basename(path)}</div>;
  // A restored layout can show a file a moment before its buffer is loaded.
  if (text === undefined) return null;
  if (basename(path) === "wasmicon.toml") return <ManifestEditor path={path} />;
  return <CodeEditor path={path} value={text} onChange={(v) => setText(path, v)} />;
}

function ToolView({ params }: IDockviewPanelProps<{ tool: PanelTab }>) {
  return <div className={s.toolPane}>{TOOLS.find((t) => t.id === params.tool)?.render()}</div>;
}

function WelcomeView() {
  return <Welcome />;
}

type TabKind = "code" | "config" | "data" | "binary" | "text" | "file" | PanelTab | "welcome";

/** Picks the tab icon's kind from a file name, so the icon tells file types apart at a glance. */
function fileKind(path: string): TabKind {
  if (/\.(ts|rs|c|h)$/i.test(path)) return "code";
  if (/\.toml$/i.test(path)) return "config";
  if (/\.json$/i.test(path)) return "data";
  if (isBinaryPath(path)) return "binary";
  if (/\.(md|txt)$/i.test(path)) return "text";
  return "file";
}

const TAB_ICONS: Record<TabKind, LucideIcon> = {
  code: FileCode2,
  config: FileCog,
  data: Braces,
  binary: Binary,
  text: FileText,
  file: File,
  console: SquareTerminal,
  uart: Cable,
  build: Hammer,
  problems: CircleAlert,
  welcome: House,
};

/**
 * The tab of every panel: an icon for its kind, the title, and a close
 * button that shows on hover and on the active tab. An editor with unsaved
 * changes shows a dot in place of the close button until hovered, as in
 * VS Code. A middle click closes the tab. Dragging is dockview's: it listens
 * on the tab element around this content.
 */
function StudioTab({ api, params }: IDockviewPanelHeaderProps<{ path?: string; tool?: PanelTab }>) {
  const { t } = useTranslation();
  const [title, setTitle] = useState(api.title ?? "");
  useEffect(() => {
    const d = api.onDidTitleChange((e) => setTitle(e.title));
    return () => d.dispose();
  }, [api]);
  const path = params.path;
  const dirty = useProject((st) => {
    const b = path ? st.buffers[path] : undefined;
    return !!b && b.text !== b.saved;
  });
  const problems = useBuild((st) => (params.tool === "problems" ? st.diagnostics.length : 0));
  const kind: TabKind = path ? fileKind(path) : (params.tool ?? "welcome");
  const Icon = TAB_ICONS[kind];
  return (
    <div
      className={s.tab}
      data-dirty={dirty}
      title={path ?? title}
      onMouseUp={(e) => {
        if (e.button === 1) {
          e.preventDefault();
          api.close();
        }
      }}
    >
      <Icon size={14} strokeWidth={1.75} className={s.tabIcon} data-kind={kind} aria-hidden />
      <span className={s.tabTitle}>{title}</span>
      {problems > 0 && <span className={s.tabCount}>{problems}</span>}
      <button
        type="button"
        className={s.tabClose}
        aria-label={t("common:close")}
        // Keeps dockview from starting a drag or activating the tab under the button.
        onPointerDown={(e) => e.stopPropagation()}
        onClick={(e) => {
          e.stopPropagation();
          api.close();
        }}
      >
        <span className={s.tabDot} aria-hidden />
        <X size={13} strokeWidth={2} className={s.tabX} aria-hidden />
      </button>
    </div>
  );
}

const components = { file: FileView, tool: ToolView, welcome: WelcomeView };
// "file" stays as a named tab component: layouts saved before every tab used
// StudioTab still name it.
const tabComponents = { file: StudioTab };

export function Dock({ empty }: { empty: () => ReactNode }) {
  const { t } = useTranslation();
  return (
    <div className={`dockview-theme-dark ${s.dock}`} aria-label={t("common:dock")}>
      <DockviewReact
        theme={theme}
        components={components}
        tabComponents={tabComponents}
        defaultTabComponent={StudioTab}
        watermarkComponent={empty}
        onReady={onReady}
        disableFloatingGroups
      />
    </div>
  );
}
