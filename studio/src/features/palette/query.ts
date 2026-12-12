// Splits the palette input into a mode and its text: ">" lists commands, ":" goes to a line, anything else opens a file.

export type PaletteQuery =
  | { mode: "commands"; text: string }
  | { mode: "files"; text: string }
  | { mode: "line"; line: number | null; column: number | null };

export function parseQuery(input: string): PaletteQuery {
  if (input.startsWith(">")) return { mode: "commands", text: input.slice(1).trim() };
  if (input.startsWith(":")) {
    const m = /^:\s*(\d+)?(?:\s*[:,]\s*(\d+)?)?\s*$/.exec(input);
    const line = m?.[1] ? Number(m[1]) : null;
    const column = m?.[2] ? Number(m[2]) : null;
    return { mode: "line", line: line && line > 0 ? line : null, column: column && column > 0 ? column : null };
  }
  return { mode: "files", text: input.trim() };
}
