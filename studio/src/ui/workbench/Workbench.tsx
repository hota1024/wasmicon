// The workbench: top bar, activity bar, side bar, the dock and the status bar.
//
// The frame follows VS Code (so the command palette, views and key bindings
// are where users expect them), with the board and the Build / Run / Deploy
// actions in the top bar because every action targets one board. Editors and
// tool panels live in the dock (dock.tsx), where any tab can be dragged to
// split the screen.

import { Allotment } from "allotment";
import "allotment/dist/style.css";
import { Cpu, Files, HardDriveDownload, Moon, Search, Sun } from "lucide-react";
import { useEffect } from "react";
import { useTranslation } from "react-i18next";
import { commandForEvent, getCommand, runCommand } from "../../core/commands";
import { boardLabel, profiles } from "../../core/boards";
import { DeviceStatus, DeviceToolbar } from "../../features/device";
import { FirmwareStatus, FirmwareView } from "../../features/firmware";
import { PinsView } from "../../features/manifest";
import { CommandPalette } from "../../features/palette";
import { ExplorerView, ProjectDialogs } from "../../features/project";
import { useProject } from "../../state/project";
import { type SidebarView, useWorkbench } from "../../state/workbench";
import { IconButton, Kbd, Select } from "../primitives";
import { Dock } from "./dock";
import s from "./Workbench.module.css";

const views: Array<{ id: SidebarView; icon: typeof Files; title: string; command: string }> = [
  { id: "explorer", icon: Files, title: "common:view.explorer", command: "view.explorer" },
  { id: "pins", icon: Cpu, title: "common:view.pins", command: "view.pins" },
  { id: "firmware", icon: HardDriveDownload, title: "common:view.firmware", command: "view.firmware" },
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
              <Dock empty={EmptyDock} />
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
        <span>{t("palette:placeholderCommands")}</span>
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

/** Shown when every panel of the dock is closed: the key bindings to get going. */
function EmptyDock() {
  const { t } = useTranslation();
  const rows: Array<[string, string]> = [
    ["palette.open", "palette:showCommands"],
    ["palette.quickOpen", "palette:goToFile"],
    ["build.run", "build:command.build"],
    ["device.run", "device:command.run"],
    ["device.deploy", "device:command.deploy"],
    ["view.togglePanel", "common:command.togglePanel"],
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
