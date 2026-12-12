// The command registry: one list that the command palette, menus and key bindings all read.
//
// A feature registers its commands once (features/<name>/commands.ts). A
// command's title is an i18n key, never a literal string, so the palette and
// the menus switch language together.

import { useSyncExternalStore } from "react";

export type CommandCategory =
  | "view"
  | "file"
  | "project"
  | "build"
  | "device"
  | "firmware"
  | "editor"
  | "preferences";

export interface Command {
  /** Stable id, `<feature>.<action>` (for example "build.run"). */
  id: string;
  /** i18n key of the title, `namespace:key`. */
  title: string;
  /** Values interpolated into the title. */
  titleArgs?: Record<string, string>;
  category: CommandCategory;
  /**
   * Key binding in a portable form: "Mod+Shift+P", "Mod+B", "F5". `Mod` is Cmd
   * on macOS and Ctrl elsewhere. Bindings are global; the editor gives them
   * up while Vim is in insert mode only where Monaco itself claims the key.
   */
  keybinding?: string;
  /** Whether the command can run now. Hidden from the palette when false. */
  when?: () => boolean;
  run: () => void | Promise<void>;
}

const commands = new Map<string, Command>();
const listeners = new Set<() => void>();
let snapshot: Command[] = [];

function emit(): void {
  snapshot = [...commands.values()];
  for (const l of listeners) l();
}

/** Registers commands, replacing any with the same id. Returns an unregister function. */
export function registerCommands(list: Command[]): () => void {
  for (const c of list) commands.set(c.id, c);
  emit();
  return () => {
    for (const c of list) if (commands.get(c.id) === c) commands.delete(c.id);
    emit();
  };
}

export function getCommand(id: string): Command | undefined {
  return commands.get(id);
}

export async function runCommand(id: string): Promise<void> {
  const c = commands.get(id);
  if (!c) throw new Error(`unknown command ${id}`);
  if (c.when && !c.when()) return;
  await c.run();
}

export function allCommands(): Command[] {
  return snapshot;
}

/** React hook: the current command list, re-rendering when it changes. */
export function useCommands(): Command[] {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => snapshot,
  );
}

export const isMac = typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform);

/** Normalizes a KeyboardEvent to the binding form ("Mod+Shift+P"). */
export function eventToBinding(e: KeyboardEvent): string {
  const parts: string[] = [];
  if (isMac ? e.metaKey : e.ctrlKey) parts.push("Mod");
  if (isMac && e.ctrlKey) parts.push("Ctrl");
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");
  let key = e.key;
  // With Option held, macOS reports the composed character (Option+N is "˜"),
  // so letters and digits come from the physical key instead.
  // Other keys keep e.key, so bindings follow the user's keyboard layout.
  const code = e.altKey ? /^Key([A-Z])$|^Digit([0-9])$/.exec(e.code) : null;
  if (code) key = code[1] ?? code[2] ?? key;
  else if (key.length === 1) key = key.toUpperCase();
  if (key === " ") key = "Space";
  parts.push(key);
  return parts.join("+");
}

/** Renders a binding for display ("Mod+Shift+P" becomes "⇧⌘P" or "Ctrl+Shift+P"). */
export function formatBinding(binding: string): string {
  if (!isMac) return binding.replace(/Mod/g, "Ctrl");
  const map: Record<string, string> = { Mod: "⌘", Shift: "⇧", Alt: "⌥", Ctrl: "⌃" };
  const parts = binding.split("+");
  const key = parts.pop() ?? "";
  const order = ["Ctrl", "Alt", "Shift", "Mod"];
  return parts.sort((a, b) => order.indexOf(a) - order.indexOf(b)).map((p) => map[p] ?? p).join("") + key;
}

/** Finds the command bound to an event, if any. */
export function commandForEvent(e: KeyboardEvent): Command | undefined {
  const b = eventToBinding(e);
  for (const c of commands.values()) {
    if (c.keybinding === b && (!c.when || c.when())) return c;
  }
  return undefined;
}
