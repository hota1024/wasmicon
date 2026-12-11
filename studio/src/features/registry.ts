// Collects every feature's commands and the workbench's own, and registers them once.

import { type Command, registerCommands } from "../core/commands";
import { boardLabel, profiles } from "../core/boards";
import { useProject } from "../state/project";
import { useWorkbench } from "../state/workbench";
import { resetLayout } from "../ui/workbench/dock";
import * as build from "./build";
import * as device from "./device";
import * as editor from "./editor";
import * as firmware from "./firmware";
import * as manifest from "./manifest";
import * as palette from "./palette";
import * as project from "./project";
import * as terminal from "./terminal";
import * as wasmView from "./wasm-view";

const wb = () => useWorkbench.getState();
const hasProject = () => useProject.getState().fs !== null;

function workbenchCommands(): Command[] {
  return [
    { id: "view.toggleSidebar", title: "common:command.toggleSidebar", category: "view", keybinding: "Mod+B", run: () => wb().toggleSidebar() },
    { id: "view.togglePanel", title: "common:command.togglePanel", category: "view", keybinding: "Mod+J", run: () => wb().togglePanel() },
    { id: "view.explorer", title: "common:command.showExplorer", category: "view", keybinding: "Mod+Shift+E", run: () => wb().showView("explorer") },
    { id: "view.pins", title: "common:command.showPins", category: "view", run: () => wb().showView("pins") },
    { id: "view.firmware", title: "common:command.showFirmware", category: "view", run: () => wb().showView("firmware") },
    { id: "view.console", title: "common:command.showConsole", category: "view", run: () => wb().showPanel("console") },
    { id: "view.uart", title: "common:command.showUart", category: "view", run: () => wb().showPanel("uart") },
    { id: "view.build", title: "common:command.showBuild", category: "view", run: () => wb().showPanel("build") },
    { id: "view.problems", title: "common:command.showProblems", category: "view", run: () => wb().showPanel("problems") },
    {
      id: "file.save",
      title: "common:command.saveFile",
      category: "file",
      keybinding: "Mod+S",
      when: hasProject,
      run: () => useProject.getState().save(),
    },
    {
      id: "file.close",
      title: "common:command.closeEditor",
      category: "file",
      keybinding: "Alt+W",
      when: () => useProject.getState().active !== null,
      run: () => {
        const a = useProject.getState().active;
        if (a) useProject.getState().closeFile(a);
      },
    },
    { id: "view.resetLayout", title: "common:command.resetLayout", category: "view", run: () => resetLayout() },
    {
      id: "preferences.toggleTheme",
      title: "common:command.toggleTheme",
      category: "preferences",
      run: () => wb().setTheme(wb().theme === "dark" ? "light" : "dark"),
    },
    { id: "preferences.toggleVim", title: "common:command.toggleVim", category: "preferences", run: () => wb().setVim(!wb().vim) },
    ...profiles.map(
      (p): Command => ({
        id: `device.selectBoard.${p.name}`,
        title: "common:command.selectBoard",
        titleArgs: { board: boardLabel(p.name) },
        category: "device",
        run: () => wb().setBoard(p.name),
      }),
    ),
  ];
}

let registered = false;

/** Registers every command. Safe to call more than once. */
export function registerAll(): void {
  if (registered) return;
  registered = true;
  registerCommands([
    ...workbenchCommands(),
    ...editor.commands(),
    ...palette.commands(),
    ...manifest.commands(),
    ...build.commands(),
    ...terminal.commands(),
    ...device.commands(),
    ...project.commands(),
    ...firmware.commands(),
    ...wasmView.commands(),
  ]);
}
