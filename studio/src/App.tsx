// Root component: registers commands, applies the theme and restores the last project.

import { useEffect } from "react";
import { registerAll } from "./features/registry";
import { restoreLastProject } from "./features/project";
import { TooltipProvider } from "./ui/primitives";
import { useApplyTheme } from "./ui/theme";
import { Workbench } from "./ui/workbench/Workbench";

registerAll();

export function App() {
  useApplyTheme();
  useEffect(() => {
    void restoreLastProject();
  }, []);
  return (
    <TooltipProvider delay={500}>
      <Workbench />
    </TooltipProvider>
  );
}
