// The `project.*` commands: new project, open folder, close, reveal the active file and delete a browser-stored project.

import type { Command } from "../../core/commands";
import { useProject } from "../../state/project";
import { closeProject, openFolder, revealInExplorer } from "./actions";
import { hasFsa } from "./fsa";
import { useProjectUi } from "./store";

const project = () => useProject.getState();

export function commands(): Command[] {
  return [
    {
      id: "project.new",
      title: "project:command.new",
      category: "project",
      keybinding: "Mod+Alt+N",
      run: () => useProjectUi.getState().setNewOpen(true),
    },
    {
      id: "project.openFolder",
      title: "project:command.openFolder",
      category: "project",
      when: hasFsa,
      run: () => openFolder(),
    },
    {
      id: "project.close",
      title: "project:command.close",
      category: "project",
      when: () => project().fs !== null,
      run: () => closeProject(),
    },
    {
      id: "project.revealActiveFile",
      title: "project:command.reveal",
      category: "project",
      when: () => project().active !== null,
      run: () => {
        const a = project().active;
        if (a) revealInExplorer(a);
      },
    },
    {
      id: "project.delete",
      title: "project:command.delete",
      category: "project",
      when: () => project().meta?.storage === "opfs",
      run: () => {
        const meta = project().meta;
        if (meta?.storage === "opfs") useProjectUi.getState().setDeleteTarget(meta.id);
      },
    },
  ];
}
