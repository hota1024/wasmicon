// Builds the Monaco themes studio-dark and studio-light from the design tokens in styles/tokens.css.
//
// readToken (ui/theme.ts) reads the theme that is applied right now, but both
// themes are defined up front and the workbench sets `data-theme` in an effect
// that runs after the editor's. So the tokens are read from a hidden probe
// element that carries the `data-theme` of the theme being built.

import type * as Monaco from "monaco-editor";
import type { Theme } from "../../state/workbench";

export const themeName = (theme: Theme): string => `studio-${theme}`;

/** Converts a computed CSS color ("#abc", "#aabbcc", "rgb(...)", "rgba(...)") to Monaco's #RRGGBB[AA]. */
export function toHex(color: string): string {
  const c = color.trim();
  if (/^#[0-9a-f]{3}$/i.test(c)) {
    return "#" + [...c.slice(1)].map((d) => d + d).join("");
  }
  if (/^#[0-9a-f]{6}([0-9a-f]{2})?$/i.test(c)) return c;
  const m = /^rgba?\(\s*([\d.]+)[\s,]+([\d.]+)[\s,]+([\d.]+)(?:[\s,/]+([\d.]+%?))?\s*\)$/i.exec(c);
  if (!m) return "#00000000";
  const hex = (n: number) => Math.round(Math.min(255, Math.max(0, n))).toString(16).padStart(2, "0");
  let out = "#" + hex(Number(m[1])) + hex(Number(m[2])) + hex(Number(m[3]));
  if (m[4] !== undefined) {
    const a = m[4].endsWith("%") ? Number(m[4].slice(0, -1)) / 100 : Number(m[4]);
    if (a < 1) out += hex(a * 255);
  }
  return out;
}

/** Appends an alpha byte to a #RRGGBB color. */
function alpha(hex: string, a: number): string {
  return hex.slice(0, 7) + Math.round(a * 255).toString(16).padStart(2, "0");
}

function readTokens(theme: Theme, names: readonly string[]): Record<string, string> {
  const probe = document.createElement("div");
  probe.dataset.theme = theme;
  probe.style.display = "none";
  document.body.appendChild(probe);
  try {
    const cs = getComputedStyle(probe);
    const out: Record<string, string> = {};
    for (const n of names) out[n] = toHex(cs.getPropertyValue(n));
    return out;
  } finally {
    probe.remove();
  }
}

const TOKENS = [
  "--bg-surface",
  "--bg-raised",
  "--bg-overlay",
  "--bg-hover",
  "--bg-active",
  "--bg-selected",
  "--border-subtle",
  "--border-default",
  "--border-strong",
  "--fg-default",
  "--fg-muted",
  "--fg-subtle",
  "--accent",
  "--success",
  "--warning",
  "--danger",
  "--info",
  "--focus-ring",
] as const;

function buildTheme(theme: Theme): Monaco.editor.IStandaloneThemeData {
  const t = readTokens(theme, TOKENS) as Record<(typeof TOKENS)[number], string>;
  const fg = (hex: string) => hex.slice(1, 7);
  return {
    base: theme === "dark" ? "vs-dark" : "vs",
    inherit: true,
    rules: [
      { token: "", foreground: fg(t["--fg-default"]) },
      { token: "comment", foreground: fg(t["--fg-subtle"]), fontStyle: "italic" },
      { token: "keyword", foreground: fg(t["--accent"]) },
      { token: "string", foreground: fg(t["--success"]) },
      { token: "string.escape", foreground: fg(t["--warning"]) },
      { token: "number", foreground: fg(t["--warning"]) },
      { token: "regexp", foreground: fg(t["--danger"]) },
      { token: "type", foreground: fg(t["--info"]) },
      { token: "type.identifier", foreground: fg(t["--info"]) },
      { token: "metatag", foreground: fg(t["--fg-muted"]) },
      { token: "annotation", foreground: fg(t["--warning"]) },
      { token: "delimiter", foreground: fg(t["--fg-muted"]) },
      { token: "variable.toml", foreground: fg(t["--accent"]) },
      { token: "type.identifier.toml", foreground: fg(t["--info"]), fontStyle: "bold" },
      { token: "invalid", foreground: fg(t["--danger"]) },
    ],
    colors: {
      "editor.background": t["--bg-surface"],
      "editor.foreground": t["--fg-default"],
      "editorLineNumber.foreground": t["--fg-subtle"],
      "editorLineNumber.activeForeground": t["--fg-muted"],
      "editor.lineHighlightBackground": t["--bg-hover"],
      "editor.lineHighlightBorder": "#00000000",
      "editor.selectionBackground": alpha(t["--accent"], 0.28),
      "editor.inactiveSelectionBackground": t["--bg-selected"],
      "editor.selectionHighlightBackground": alpha(t["--accent"], 0.14),
      "editor.wordHighlightBackground": alpha(t["--accent"], 0.12),
      "editor.findMatchBackground": alpha(t["--warning"], 0.4),
      "editor.findMatchHighlightBackground": alpha(t["--warning"], 0.2),
      "editorCursor.foreground": t["--accent"],
      "editorWhitespace.foreground": t["--border-default"],
      "editorIndentGuide.background1": t["--border-subtle"],
      "editorIndentGuide.activeBackground1": t["--border-strong"],
      "editorBracketMatch.background": t["--bg-active"],
      "editorBracketMatch.border": t["--border-strong"],
      "editorGutter.background": t["--bg-surface"],
      "editorError.foreground": t["--danger"],
      "editorWarning.foreground": t["--warning"],
      "editorInfo.foreground": t["--info"],
      "editorWidget.background": t["--bg-overlay"],
      "editorWidget.border": t["--border-default"],
      "editorHoverWidget.background": t["--bg-overlay"],
      "editorHoverWidget.border": t["--border-default"],
      "editorSuggestWidget.background": t["--bg-overlay"],
      "editorSuggestWidget.border": t["--border-default"],
      "editorSuggestWidget.selectedBackground": t["--bg-selected"],
      "input.background": t["--bg-raised"],
      "input.border": t["--border-default"],
      "focusBorder": t["--focus-ring"],
      "scrollbarSlider.background": alpha(t["--fg-subtle"], 0.25),
      "scrollbarSlider.hoverBackground": alpha(t["--fg-subtle"], 0.4),
      "scrollbarSlider.activeBackground": alpha(t["--fg-subtle"], 0.55),
      "editorOverviewRuler.border": "#00000000",
      "widget.shadow": "#00000040",
    },
  };
}

/** Defines both studio themes. Call once after Monaco has loaded. */
export function defineThemes(monaco: typeof Monaco): void {
  monaco.editor.defineTheme(themeName("dark"), buildTheme("dark"));
  monaco.editor.defineTheme(themeName("light"), buildTheme("light"));
}
