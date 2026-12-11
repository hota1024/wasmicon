// The workbench: top bar, activity bar, side bar, editor area, panel and status bar.
//
// The layout follows VS Code (so the command palette, panels and key bindings
// are where users expect them), with the board and the Build / Flash actions in
// the top bar because every action targets one board.

import { Allotment } from "allotment";
import "allotment/dist/style.css";
import { Cpu, Files, HardDriveDownload, Moon, Search, Sun, X } from "lucide-react";
import { useEffect } from "react";
import { useTranslation } from "react-i18next";
import { commandForEvent, getCommand, runCommand } from "../../core/commands";
import { boardLabel, profiles } from "../../core/boards";
import { BuildPanel, ProblemsPanel } from "../../features/build";
import { DeviceStatus, DeviceToolbar } from "../../features/device";
import { CodeEditor } from "../../features/editor";
import { FirmwareStatus, FirmwareView } from "../../features/firmware";
import { ManifestEditor, PinsView } from "../../features/manifest";
import { CommandPalette } from "../../features/palette";
import { ExplorerView, ProjectDialogs, Welcome } from "../../features/project";
import { ConsolePanel, UartPanel } from "../../features/terminal";
import { basename } from "../../core/vfs/types";
import { useProject } from "../../state/project";
import { type PanelTab, type SidebarView, useWorkbench } from "../../state/workbench";
import { IconButton, Kbd, Select, cx } from "../primitives";
import s from "./Workbench.module.css";

const views: Array<{ id: SidebarView; icon: typeof Files; title: string; command: string }> = [
  { id: "explorer", icon: Files, title: "common:view.explorer", command: "view.explorer" },
  { id: "pins", icon: Cpu, title: "common:view.pins", command: "view.pins" },
  { id: "firmware", icon: HardDriveDownload, title: "common:view.firmware", command: "view.firmware" },
];

const panels: Array<{ id: PanelTab; title: string }> = [
  { id: "console", title: "common:panel.console" },
  { id: "uart", title: "common:panel.uart" },
  { id: "build", title: "common:panel.build" },
  { id: "problems", title: "common:panel.problems" },
];

/** Runs a command bound to a key before Monaco or the page sees the key. */
function useGlobalKeybindings(): void {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const c = commandForEvent(e);
      if (!c) return;
      e.preventDefault();
      e.stopPropagation();
      void runCommand(c.id);
    };
    window.addEventListener("keydown", onKey, { capture: true });
    return () => window.removeEventListener("keydown", onKey, { capture: true });
  }, []);
}

export function Workbench() {
  useGlobalKeybindings();
  const sidebarVisible = useWorkbench((st) => st.sidebarVisible);
  const panelVisible = useWorkbench((st) => st.panelVisible);
  return (
    <div className={s.root}>
      <TopBar />
      <div className={s.body}>
        <ActivityBar />
        <div className={s.main}>
          <Allotment proportionalLayout={false}>
            <Allotment.Pane preferredSize={260} minSize={180} visible={sidebarVisible} snap>
              <Sidebar />
            </Allotment.Pane>
            <Allotment.Pane>
              <Allotment vertical proportionalLayout={false}>
                <Allotment.Pane minSize={120}>
                  <EditorArea />
                </Allotment.Pane>
                <Allotment.Pane preferredSize={240} minSize={90} visible={panelVisible} snap>
                  <PanelArea />
                </Allotment.Pane>
              </Allotment>
            </Allotment.Pane>
          </Allotment>
        </div>
      </div>
      <StatusBar />
      <CommandPalette />
      <ProjectDialogs />
    </div>
  );
}

function TopBar() {
  const { t } = useTranslation();
  const meta = useProject((st) => st.meta);
  const board = useWorkbench((st) => st.board);
  const setBoard = useWorkbench((st) => st.setBoard);
  const openPalette = useWorkbench((st) => st.openPalette);
  const paletteKey = getCommand("palette.open")?.keybinding ?? "Mod+Shift+P";
  return (
    <header className={s.topbar}>
      <div className={s.brand}>
        <span className={s.logo} aria-hidden />
        <span className={s.brandName}>{t("common:appName")}</span>
        {meta && (
          <>
            <span className={s.sep}>/</span>
            <span className={s.projectName}>{meta.name}</span>
          </>
        )}
      </div>
      <button type="button" className={s.search} onClick={() => openPalette(">")}>
        <Search size={13} />
        <span>{t("palette:placeholderCommands", "Search commands")}</span>
        <Kbd binding={paletteKey} />
      </button>
      <div className={s.actions}>
        <Select
          ariaLabel={t("common:status.board", { board: boardLabel(board) })}
          value={board}
          onChange={setBoard}
          icon={<Cpu size={13} />}
          options={profiles.map((p) => ({ value: p.name, label: boardLabel(p.name), hint: p.name }))}
        />
        <DeviceToolbar />
      </div>
    </header>
  );
}

function ActivityBar() {
  const { t } = useTranslation();
  const view = useWorkbench((st) => st.sidebarView);
  const visible = useWorkbench((st) => st.sidebarVisible);
  const showView = useWorkbench((st) => st.showView);
  return (
    <nav className={s.activitybar} aria-label={t("common:views")}>
      {views.map((v) => (
        <IconButton
          key={v.id}
          label={t(v.title)}
          shortcut={getCommand(v.command)?.keybinding}
          side="right"
          active={visible && view === v.id}
          onClick={() => showView(v.id)}
        >
          <v.icon size={18} strokeWidth={1.6} />
        </IconButton>
      ))}
    </nav>
  );
}

function Sidebar() {
  const { t } = useTranslation();
  const view = useWorkbench((st) => st.sidebarView);
  const title = views.find((v) => v.id === view)?.title ?? "";
  return (
    <section className={s.sidebar}>
      <div className={s.sectionTitle}>{t(title)}</div>
      <div className={s.sidebarBody}>
        {view === "explorer" && <ExplorerView />}
        {view === "pins" && <PinsView />}
        {view === "firmware" && <FirmwareView />}
      </div>
    </section>
  );
}

function EditorArea() {
  const { t } = useTranslation();
  const fs = useProject((st) => st.fs);
  const tabs = useProject((st) => st.tabs);
  const active = useProject((st) => st.active);
  const buffers = useProject((st) => st.buffers);
  const openFile = useProject((st) => st.openFile);
  const closeFile = useProject((st) => st.closeFile);
  const setText = useProject((st) => st.setText);

  if (!fs) return <Welcome />;
  return (
    <section className={s.editorArea}>
      {tabs.length > 0 && (
        <div className={s.tabs} role="tablist">
          {tabs.map((p) => {
            const b = buffers[p];
            const dirty = !!b && b.text !== b.saved;
            return (
              <div key={p} role="tab" aria-selected={p === active} className={cx(s.tab, p === active && s.tabActive)} title={p}>
                <button type="button" className={s.tabLabel} onClick={() => void openFile(p)}>
                  {basename(p)}
                </button>
                <button type="button" className={s.tabClose} aria-label={t("common:close")} onClick={() => closeFile(p)} data-dirty={dirty}>
                  <span className={s.dirtyDot} />
                  <X size={12} />
                </button>
              </div>
            );
          })}
        </div>
      )}
      <div className={s.editorBody}>
        {active && basename(active) === "wasmicon.toml" ? (
          <ManifestEditor key={active} path={active} />
        ) : active ? (
          <CodeEditor key={active} path={active} value={buffers[active]?.text ?? ""} onChange={(v) => setText(active, v)} />
        ) : (
          <EmptyEditor />
        )}
      </div>
    </section>
  );
}

function EmptyEditor() {
  const { t } = useTranslation();
  const rows: Array<[string, string]> = [
    ["palette.open", "palette:showCommands"],
    ["palette.quickOpen", "palette:goToFile"],
    ["build.run", "build:command.build"],
    ["device.flash", "device:command.flash"],
  ];
  return (
    <div className={s.empty}>
      <span className={s.emptyLogo} aria-hidden />
      <dl className={s.hints}>
        {rows.map(([id, key]) => {
          const c = getCommand(id);
          if (!c?.keybinding) return null;
          return (
            <div key={id} className={s.hintRow}>
              <dt>{t(key)}</dt>
              <dd>
                <Kbd binding={c.keybinding} />
              </dd>
            </div>
          );
        })}
      </dl>
    </div>
  );
}

function PanelArea() {
  const { t } = useTranslation();
  const tab = useWorkbench((st) => st.panelTab);
  const showPanel = useWorkbench((st) => st.showPanel);
  return (
    <section className={s.panel}>
      <div className={s.panelTabs} role="tablist">
        {panels.map((p) => (
          <button
            key={p.id}
            type="button"
            role="tab"
            aria-selected={tab === p.id}
            className={cx(s.panelTab, tab === p.id && s.panelTabActive)}
            onClick={() => showPanel(p.id)}
          >
            {t(p.title)}
          </button>
        ))}
      </div>
      {/* Every panel stays mounted so terminals keep their scrollback. */}
      <div className={s.panelBody}>
        <div hidden={tab !== "console"} className={s.panelPane}>
          <ConsolePanel />
        </div>
        <div hidden={tab !== "uart"} className={s.panelPane}>
          <UartPanel />
        </div>
        <div hidden={tab !== "build"} className={s.panelPane}>
          <BuildPanel />
        </div>
        <div hidden={tab !== "problems"} className={s.panelPane}>
          <ProblemsPanel />
        </div>
      </div>
    </section>
  );
}

function StatusBar() {
  const { t } = useTranslation();
  const vim = useWorkbench((st) => st.vim);
  const theme = useWorkbench((st) => st.theme);
  const setTheme = useWorkbench((st) => st.setTheme);
  return (
    <footer className={s.statusbar}>
      <div className={s.statusGroup}>
        <DeviceStatus />
      </div>
      <div className={s.statusGroup}>
        <FirmwareStatus />
        {vim && <span id="vim-status" className={s.statusItem} />}
        <button type="button" className={s.statusItem} onClick={() => void runCommand("preferences.toggleVim")}>
          {vim ? t("common:status.vimOn") : t("common:status.vimOff")}
        </button>
        <button
          type="button"
          className={s.statusItem}
          aria-label={t("common:command.toggleTheme")}
          onClick={() => setTheme(theme === "dark" ? "light" : "dark")}
        >
          {theme === "dark" ? <Moon size={12} /> : <Sun size={12} />}
        </button>
      </div>
    </footer>
  );
}
