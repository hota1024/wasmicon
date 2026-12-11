// Flattens the explorer's lazily loaded directories into the visible rows, in display order.
//
// The tree renders and navigates by keyboard over this one list, so arrow keys
// and the rendered order can never disagree.

import type { DirEntry } from "../../core/vfs/types";

export type TreeRow =
  | { type: "entry"; entry: DirEntry; depth: number; expanded: boolean }
  /** The inline input for a new file or folder, first among its directory's children. */
  | { type: "input"; parent: string; depth: number };

/**
 * @param children loaded listings by directory path ("" is the root)
 * @param expanded directories whose children are shown
 * @param inputIn directory that shows the inline create input, or null
 */
export function flattenTree(
  children: Record<string, DirEntry[]>,
  expanded: ReadonlySet<string>,
  inputIn: string | null = null,
): TreeRow[] {
  const rows: TreeRow[] = [];
  const walk = (dir: string, depth: number) => {
    if (inputIn === dir) rows.push({ type: "input", parent: dir, depth });
    for (const entry of children[dir] ?? []) {
      const open = entry.kind === "directory" && expanded.has(entry.path);
      rows.push({ type: "entry", entry, depth, expanded: open });
      if (open) walk(entry.path, depth + 1);
    }
  };
  walk("", 0);
  return rows;
}

/** Every ancestor directory of a path, nearest last ("a/b/c.ts" gives ["a", "a/b"]). */
export function ancestors(path: string): string[] {
  const parts = path.split("/");
  const out: string[] = [];
  for (let i = 1; i < parts.length; i++) out.push(parts.slice(0, i).join("/"));
  return out;
}

/** Whether `path` is `base` or below it. */
export function isUnder(path: string, base: string): boolean {
  return path === base || path.startsWith(`${base}/`);
}

/** The project's build output directory, shown dimmed. */
export function isBuildOutput(path: string): boolean {
  return isUnder(path, "build");
}

/** Whether a single file or folder name is usable (no separators, not "." or ".."). */
export function validEntryName(name: string): boolean {
  return name.trim() !== "" && name === name.trim() && !/[/\\]/.test(name) && name !== "." && name !== "..";
}
