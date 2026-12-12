// Applies the theme to the document and reads design tokens for non-CSS consumers (Monaco, xterm).

import { useEffect } from "react";
import { type Theme, useWorkbench } from "../state/workbench";

/** Sets `data-theme` on <html> whenever the preference changes. */
export function useApplyTheme(): Theme {
  const theme = useWorkbench((s) => s.theme);
  useEffect(() => {
    document.documentElement.dataset.theme = theme;
  }, [theme]);
  return theme;
}

/** Reads a token such as "--bg-surface" as the computed value for the current theme. */
export function readToken(name: string): string {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
}
