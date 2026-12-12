// Workbench state: layout, preferences and the selected board.
//
// Preferences persist in localStorage. Feature state (build results, serial
// lines, firmware) lives in each feature's own store, not here.

import { create } from "zustand";
import { persist } from "zustand/middleware";

export type SidebarView = "explorer" | "pins" | "firmware";
export type PanelTab = "console" | "uart" | "build" | "problems";
export type Theme = "dark" | "light";

interface WorkbenchState {
  sidebarView: SidebarView;
  sidebarVisible: boolean;
  /** The tool panel last asked for (Console, UART, Build, Problems). */
  panelTab: PanelTab;
  /** Whether the tool panels are open in the dock. */
  panelVisible: boolean;
  /**
   * Bumped by every showPanel call. The dock (src/ui/workbench/dock.tsx)
   * watches it, so asking twice for the same panel still brings it forward.
   */
  panelRequest: number;
  theme: Theme;
  vim: boolean;
  /** Selected firmware profile name (`esp32s3`, `rp2350`, ...). */
  board: string;
  /** Whether the command palette is open. */
  paletteOpen: boolean;
  /** Initial query of the palette (">" lists commands, "" lists files). */
  paletteQuery: string;

  showView(view: SidebarView): void;
  toggleSidebar(): void;
  showPanel(tab: PanelTab): void;
  togglePanel(): void;
  setTheme(theme: Theme): void;
  setVim(on: boolean): void;
  setBoard(board: string): void;
  openPalette(query?: string): void;
  closePalette(): void;
}

export const useWorkbench = create<WorkbenchState>()(
  persist(
    (set, get) => ({
      sidebarView: "explorer",
      sidebarVisible: true,
      panelTab: "console",
      panelVisible: true,
      panelRequest: 0,
      theme: "dark",
      vim: false,
      board: "esp32s3",
      paletteOpen: false,
      paletteQuery: ">",

      showView: (view) =>
        set((s) =>
          s.sidebarView === view && s.sidebarVisible
            ? { sidebarVisible: false }
            : { sidebarView: view, sidebarVisible: true },
        ),
      toggleSidebar: () => set({ sidebarVisible: !get().sidebarVisible }),
      showPanel: (tab) => set((s) => ({ panelTab: tab, panelVisible: true, panelRequest: s.panelRequest + 1 })),
      togglePanel: () => set({ panelVisible: !get().panelVisible }),
      setTheme: (theme) => set({ theme }),
      setVim: (vim) => set({ vim }),
      setBoard: (board) => set({ board }),
      openPalette: (query = ">") => set({ paletteOpen: true, paletteQuery: query }),
      closePalette: () => set({ paletteOpen: false }),
    }),
    {
      name: "studio.workbench",
      partialize: (s) => ({
        sidebarView: s.sidebarView,
        sidebarVisible: s.sidebarVisible,
        panelTab: s.panelTab,
        panelVisible: s.panelVisible,
        theme: s.theme,
        vim: s.vim,
        board: s.board,
      }),
    },
  ),
);
