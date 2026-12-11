// Comment-preserving edits to wasmicon.toml: each operation changes only the bytes it must.
//
// The text in the buffer is the source of truth, so the visual editor never
// re-serializes the document: smol-toml reads it, and a small scanner finds
// the exact span of a table header, a key line or a value to replace. After
// every edit the result is parsed again and compared with the intent; a file
// laid out in a way the scanner does not follow (inline tables, dotted keys)
// makes the edit fail instead of writing something else, and the user edits
// that part in the text view.

import { parse } from "smol-toml";

export class PatchError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "PatchError";
  }
}

/** One `key = value` line (or a value spanning lines) inside a table. */
interface Entry {
  key: string[];
  /** Offset of the line start. */
  start: number;
  valueStart: number;
  valueEnd: number;
  /** Offset after the line's newline (or the end of the text). */
  end: number;
}

interface Table {
  path: string[];
  /** `[[...]]` array of tables. */
  array: boolean;
  /** Line start of the header; 0 for the root table. */
  headerStart: number;
  /** Offset after the header line; 0 for the root table. */
  headerEnd: number;
  entries: Entry[];
  /** Line start of the next header, or the end of the text. */
  bodyEnd: number;
}

interface Doc {
  text: string;
  tables: Table[];
  /** Line-start offsets of every physical line that is a comment only. */
  commentLines: Array<{ start: number; end: number; body: string }>;
  newline: string;
}

const BARE_KEY = /^[A-Za-z0-9_-]+$/;

/** Renders one key segment, quoting it when TOML needs that. */
export function renderKey(key: string): string {
  return BARE_KEY.test(key) ? key : JSON.stringify(key);
}

/** Renders a value the editor writes: integers, booleans, strings and string arrays. */
export function renderValue(v: number | boolean | string | string[]): string {
  if (Array.isArray(v)) return `[${v.map((s) => JSON.stringify(s)).join(", ")}]`;
  if (typeof v === "string") return JSON.stringify(v);
  return String(v);
}

function isWs(c: string | undefined): boolean {
  return c === " " || c === "\t";
}

function lineEnd(text: string, p: number): number {
  const i = text.indexOf("\n", p);
  return i < 0 ? text.length : i + 1;
}

/** Reads a dotted key starting at `p`; stops at `stop` (']' or '='). */
function readKeyPath(text: string, p: number, stop: string): { path: string[]; end: number } {
  const path: string[] = [];
  for (;;) {
    while (isWs(text[p])) p++;
    const c = text[p];
    if (c === '"') {
      let s = p + 1;
      let raw = "";
      while (s < text.length && text[s] !== '"') {
        if (text[s] === "\\") {
          raw += text.slice(s, s + 2);
          s += 2;
        } else raw += text[s++];
      }
      path.push(JSON.parse(`"${raw}"`) as string);
      p = s + 1;
    } else if (c === "'") {
      const s = text.indexOf("'", p + 1);
      if (s < 0) throw new PatchError("unterminated key");
      path.push(text.slice(p + 1, s));
      p = s + 1;
    } else {
      const s = p;
      while (p < text.length && /[A-Za-z0-9_-]/.test(text[p] ?? "")) p++;
      if (p === s) throw new PatchError("malformed key");
      path.push(text.slice(s, p));
    }
    while (isWs(text[p])) p++;
    if (text[p] === ".") {
      p++;
      continue;
    }
    if (text[p] !== stop) throw new PatchError("malformed key");
    return { path, end: p };
  }
}

/**
 * Scans a value starting at `p` and returns where the value token ends
 * (before trailing spaces and a comment) and where its last line ends.
 */
function scanValue(text: string, p: number): { valueEnd: number; end: number } {
  let depth = 0;
  let last = p;
  while (p < text.length) {
    const c = text[p];
    if (text.startsWith('"""', p) || text.startsWith("'''", p)) {
      const q = text.slice(p, p + 3);
      let s = p + 3;
      for (;;) {
        const i = text.indexOf(q, s);
        if (i < 0) throw new PatchError("unterminated string");
        if (q === '"""' && countBackslashes(text, i) % 2 === 1) {
          s = i + 1;
          continue;
        }
        p = i + 3;
        while (text[p] === q[0]) p++;
        break;
      }
      last = p;
    } else if (c === '"') {
      let s = p + 1;
      while (s < text.length && text[s] !== '"' && text[s] !== "\n") s += text[s] === "\\" ? 2 : 1;
      p = s + 1;
      last = p;
    } else if (c === "'") {
      const s = text.indexOf("'", p + 1);
      p = s < 0 ? text.length : s + 1;
      last = p;
    } else if (c === "#") {
      p = lineEnd(text, p);
      if (depth === 0) return { valueEnd: last, end: p };
    } else if (c === "\n") {
      if (depth === 0) return { valueEnd: last, end: p + 1 };
      p++;
    } else if (c === "[" || c === "{") {
      depth++;
      p++;
      last = p;
    } else if (c === "]" || c === "}") {
      depth--;
      p++;
      last = p;
    } else if (isWs(c) || c === "\r") {
      p++;
    } else {
      p++;
      last = p;
    }
  }
  return { valueEnd: last, end: text.length };
}

function countBackslashes(text: string, i: number): number {
  let n = 0;
  while (text[i - 1 - n] === "\\") n++;
  return n;
}

/** Splits the document into tables and entries with their offsets. */
function scan(text: string): Doc {
  const root: Table = { path: [], array: false, headerStart: 0, headerEnd: 0, entries: [], bodyEnd: text.length };
  const tables: Table[] = [root];
  const commentLines: Doc["commentLines"] = [];
  let cur = root;
  let p = 0;
  while (p < text.length) {
    const start = p;
    while (isWs(text[p])) p++;
    const c = text[p];
    if (c === "\n" || c === "\r" || c === undefined) {
      p = lineEnd(text, p);
      continue;
    }
    if (c === "#") {
      const end = lineEnd(text, p);
      commentLines.push({ start, end, body: text.slice(p, end).trim() });
      p = end;
      continue;
    }
    if (c === "[") {
      const array = text[p + 1] === "[";
      const { path, end } = readKeyPath(text, p + (array ? 2 : 1), "]");
      const after = end + (array ? 2 : 1);
      cur.bodyEnd = start;
      cur = { path, array, headerStart: start, headerEnd: lineEnd(text, after), entries: [], bodyEnd: text.length };
      tables.push(cur);
      p = cur.headerEnd;
      continue;
    }
    const { path, end: eq } = readKeyPath(text, p, "=");
    let v = eq + 1;
    while (isWs(text[v])) v++;
    const { valueEnd, end } = scanValue(text, v);
    cur.entries.push({ key: path, start, valueStart: v, valueEnd, end });
    p = end;
  }
  return { text, tables, commentLines, newline: text.includes("\r\n") ? "\r\n" : "\n" };
}

const samePath = (a: string[], b: string[]) => a.length === b.length && a.every((x, i) => x === b[i]);

function findTable(doc: Doc, path: string[]): Table | undefined {
  return doc.tables.find((t) => !t.array && samePath(t.path, path));
}

/** Where a table's content ends: after its last entry, or after its header. */
function contentEnd(t: Table): number {
  const last = t.entries[t.entries.length - 1];
  return last ? last.end : t.headerEnd;
}

function splice(text: string, from: number, to: number, insert: string): string {
  return text.slice(0, from) + insert + text.slice(to);
}

/** Inserts lines at `pos` (a line start or the end), adding a newline first if needed. */
function insertLines(doc: Doc, pos: number, lines: string): string {
  const { text, newline } = doc;
  const needNl = pos > 0 && text[pos - 1] !== "\n";
  return splice(text, pos, pos, (needNl ? newline : "") + lines);
}

function isBlankLine(text: string, start: number): boolean {
  if (start >= text.length) return false;
  const end = lineEnd(text, start);
  return text.slice(start, end).trim() === "";
}

function prevLineStart(text: string, pos: number): number {
  if (pos <= 0) return -1;
  const i = text.lastIndexOf("\n", pos - 2);
  return i + 1;
}

/** Inserts a new table block at `pos`, separated from its neighbors by one blank line. */
function insertTable(doc: Doc, pos: number, path: string[], body: Array<[string, string]>): string {
  const nl = doc.newline;
  const text = doc.text;
  let block = `[${path.map(renderKey).join(".")}]${nl}`;
  for (const [k, v] of body) block += `${renderKey(k)} = ${v}${nl}`;
  if (pos > 0 && text[pos - 1] !== "\n") {
    // At the end of a file without a final newline: end that line, then a blank one.
    block = nl + nl + block;
  } else if (pos > 0 && text.slice(prevLineStart(text, pos), pos).trim() !== "") {
    block = nl + block;
  }
  if (pos < text.length && !isBlankLine(text, pos)) block += nl;
  return splice(text, pos, pos, block);
}

/** Removes the lines [from, to) and one blank line around them if two would meet. */
function removeLines(text: string, from: number, to: number): string {
  const before = from > 0 && prevLineStart(text, from) >= 0 && text.slice(prevLineStart(text, from), from).trim() === "";
  if ((before || from === 0) && isBlankLine(text, to)) to = lineEnd(text, to);
  else if (before && to >= text.length) from = prevLineStart(text, from);
  return splice(text, from, to, "");
}

/** Structural equality with table keys compared regardless of order. */
function valueEquals(a: unknown, b: unknown): boolean {
  return canonical(a) === canonical(b);
}

function canonical(v: unknown): string {
  if (v === undefined) return "undefined";
  if (v instanceof Date) return JSON.stringify(v.toISOString());
  if (Array.isArray(v)) return `[${v.map(canonical).join(",")}]`;
  if (v !== null && typeof v === "object") {
    const o = v as Record<string, unknown>;
    return `{${Object.keys(o)
      .sort()
      .map((k) => `${JSON.stringify(k)}:${canonical(o[k])}`)
      .join(",")}}`;
  }
  return typeof v === "bigint" ? `${v}n` : JSON.stringify(v);
}

function parseValueText(valueText: string): unknown {
  try {
    return (parse(`v = ${valueText}`) as { v: unknown }).v;
  } catch {
    return undefined;
  }
}

/** Reads a nested value from parsed TOML. */
export function getIn(obj: unknown, path: string[]): unknown {
  let o = obj;
  for (const k of path) {
    if (o === null || typeof o !== "object" || Array.isArray(o)) return undefined;
    o = (o as Record<string, unknown>)[k];
  }
  return o;
}

export function parseOrThrow(text: string): unknown {
  try {
    return parse(text);
  } catch (e) {
    throw new PatchError(`not valid TOML: ${(e as Error).message}`);
  }
}

/** Checks the edit did what it says; refuses the result otherwise. */
function verify(text: string, path: string[], want: unknown): string {
  const got = getIn(parseOrThrow(text), path);
  if (!valueEquals(got, want)) throw new PatchError(`edit of ${path.join(".")} did not apply cleanly`);
  return text;
}

/** Where a new table goes when its own neighbors are not there. */
export type Placement = (doc: { tables: Array<{ path: string[]; end: number; start: number }>; comments: Array<{ start: number; end: number; body: string }>; length: number }) => number;

function placementView(doc: Doc) {
  return {
    tables: doc.tables.filter((t) => t.path.length > 0).map((t) => ({ path: t.path, start: t.headerStart, end: contentEnd(t) })),
    comments: doc.commentLines,
    length: doc.text.length,
  };
}

/**
 * Sets `key` in the table at `tablePath` to `value` (TOML text), or removes it
 * when `value` is null. A missing table is created at `place(doc)`; a table
 * left empty by a removal is removed when nothing else (not even a comment)
 * is in it.
 */
export function setKey(
  text: string,
  tablePath: string[],
  key: string,
  value: string | null,
  place: Placement = (d) => d.length,
): string {
  const before = parseOrThrow(text);
  const full = [...tablePath, key];
  const want = value === null ? undefined : parseValueText(value);
  if (value !== null && want === undefined) throw new PatchError(`not a TOML value: ${value}`);
  const current = getIn(before, full);
  if (valueEquals(current, want)) return text;

  const doc = scan(text);
  const table = findTable(doc, tablePath);
  const entry = table?.entries.find((e) => samePath(e.key, [key]));

  if (value === null) {
    if (!table || !entry) throw new PatchError(`${full.join(".")} is not written as a plain key`);
    let out = splice(text, entry.start, entry.end, "");
    const d2 = scan(out);
    const t2 = findTable(d2, tablePath);
    if (t2 && t2.path.length > 0 && t2.entries.length === 0) {
      // Comments right above the next header are that header's, not this table's.
      const own = startWithComments(placementView(d2), t2.bodyEnd);
      if (out.slice(t2.headerEnd, own).trim() === "") out = removeLines(out, t2.headerStart, t2.headerEnd);
    }
    return verify(out, full, undefined);
  }

  if (entry) return verify(splice(text, entry.valueStart, entry.valueEnd, value), full, want);
  if (current !== undefined) throw new PatchError(`${full.join(".")} is not written as a plain key`);

  if (table) {
    const last = table.entries[table.entries.length - 1];
    const indent = last ? (/^[ \t]*/.exec(text.slice(last.start)) ?? [""])[0] : "";
    const pos = contentEnd(table);
    return verify(insertLines(doc, pos, `${indent}${renderKey(key)} = ${value}${doc.newline}`), full, want);
  }
  if (getIn(before, tablePath) !== undefined) throw new PatchError(`${tablePath.join(".")} is not written as a table`);
  const pos = place(placementView(doc));
  return verify(insertTable(doc, pos, tablePath, [[key, value]]), full, want);
}

/** Replaces a whole table with `body` (key -> TOML text), or removes it when `body` is null. */
export function setTable(
  text: string,
  tablePath: string[],
  body: Array<[string, string]> | null,
  place: Placement = (d) => d.length,
): string {
  const before = parseOrThrow(text);
  const want = body === null ? undefined : Object.fromEntries(body.map(([k, v]) => [k, parseValueText(v)]));
  if (valueEquals(getIn(before, tablePath), want)) return text;
  const doc = scan(text);
  const table = findTable(doc, tablePath);
  if (body === null) {
    if (!table) throw new PatchError(`${tablePath.join(".")} is not written as a table`);
    if (doc.tables.some((t) => t !== table && t.path.length > tablePath.length && samePath(t.path.slice(0, tablePath.length), tablePath))) {
      throw new PatchError(`${tablePath.join(".")} has sub-tables`);
    }
    return verify(removeLines(text, table.headerStart, contentEnd(table)), tablePath, undefined);
  }
  if (!table) {
    if (getIn(before, tablePath) !== undefined) throw new PatchError(`${tablePath.join(".")} is not written as a table`);
    return verify(insertTable(doc, place(placementView(doc)), tablePath, body), tablePath, want);
  }
  let out = text;
  for (const [k, v] of body) out = setKey(out, tablePath, k, v);
  const keep = new Set(body.map(([k]) => k));
  const cur = getIn(parseOrThrow(out), tablePath);
  if (cur && typeof cur === "object") {
    for (const k of Object.keys(cur)) if (!keep.has(k)) out = setKey(out, tablePath, k, null);
  }
  return verify(out, tablePath, want);
}

/** A deep copy of `obj` without the value at `path`; a table left empty on the way up goes too. */
function without(obj: unknown, path: string[]): unknown {
  if (path.length === 0 || obj === null || typeof obj !== "object" || Array.isArray(obj)) return obj;
  const [head, ...rest] = path as [string, ...string[]];
  const o = { ...(obj as Record<string, unknown>) };
  if (!(head in o)) return obj;
  if (rest.length === 0) delete o[head];
  else {
    const inner = without(o[head], rest);
    if (inner !== null && typeof inner === "object" && !Array.isArray(inner) && Object.keys(inner).length === 0) delete o[head];
    else o[head] = inner;
  }
  return o;
}

/**
 * Removes every table at or under `prefix` (`[board.esp32s3.roles]`,
 * `[board.esp32s3.spi.0]`, ...), wherever they are in the file. Comments
 * inside a table's body go with it; comment lines above a header stay, since
 * they may speak for more than that table. Refuses when the value at
 * `prefix` is also written some other way (an inline table, a dotted key),
 * because removing only the headers would leave part of it behind.
 */
export function removeTables(text: string, prefix: string[]): string {
  const before = parseOrThrow(text);
  if (getIn(before, prefix) === undefined) return text;
  const want = without(before, prefix);
  const doc = scan(text);
  const under = doc.tables
    .filter((t) => t.path.length >= prefix.length && samePath(t.path.slice(0, prefix.length), prefix))
    .sort((a, b) => b.headerStart - a.headerStart);
  if (under.some((t) => t.array)) throw new PatchError(`${prefix.join(".")} has an array of tables`);
  let out = text;
  for (const t of under) out = removeLines(out, t.headerStart, contentEnd(t));
  if (!valueEquals(parseOrThrow(out), want)) throw new PatchError(`${prefix.join(".")} is not written as plain tables only`);
  return out;
}

/** Renames `key` of the table at `tablePath` in place, keeping its value, comment and position. */
export function renameKey(text: string, tablePath: string[], from: string, to: string): string {
  if (from === to) return text;
  const before = parseOrThrow(text);
  const table = getIn(before, tablePath);
  if (table === null || typeof table !== "object" || Array.isArray(table)) throw new PatchError(`${tablePath.join(".")} is not a table`);
  const o = table as Record<string, unknown>;
  if (!(from in o)) return text;
  if (to in o) throw new PatchError(`${[...tablePath, to].join(".")} already exists`);
  const entry = findTable(scan(text), tablePath)?.entries.find((e) => samePath(e.key, [from]));
  if (!entry) throw new PatchError(`${[...tablePath, from].join(".")} is not written as a plain key`);
  let p = entry.start;
  while (isWs(text[p])) p++;
  const { end } = readKeyPath(text, p, "=");
  let keyEnd = end;
  while (keyEnd > p && isWs(text[keyEnd - 1])) keyEnd--;
  const out = splice(text, p, keyEnd, renderKey(to));
  const wantTable = Object.fromEntries(Object.entries(o).map(([k, v]) => [k === from ? to : k, v]));
  return verify(out, tablePath, wantTable);
}

interface ArrayElement {
  start: number;
  end: number;
  value: string;
}

/** Splits a one-level array of strings into elements with offsets relative to the value. */
function arrayElements(value: string): ArrayElement[] | null {
  if (!value.startsWith("[")) return null;
  const out: ArrayElement[] = [];
  let p = 1;
  while (p < value.length) {
    const c = value[p];
    if (c === "]") return out;
    if (c === "#") {
      p = lineEnd(value, p);
    } else if (c === '"' || c === "'") {
      let s = p + 1;
      while (s < value.length && value[s] !== c) s += c === '"' && value[s] === "\\" ? 2 : 1;
      const raw = value.slice(p, s + 1);
      const v = parseValueText(raw);
      if (typeof v !== "string") return null;
      out.push({ start: p, end: s + 1, value: v });
      p = s + 1;
    } else if (c === "," || c === " " || c === "\t" || c === "\n" || c === "\r") {
      p++;
    } else {
      return null;
    }
  }
  return null;
}

/**
 * Adds a string to, removes one from, or renames one in place in an array of
 * strings at `tablePath.key`.
 */
export function editStringArray(
  text: string,
  tablePath: string[],
  key: string,
  op: { add: string } | { remove: string } | { rename: string; to: string },
  place: Placement = (d) => d.length,
): string {
  const before = parseOrThrow(text);
  const full = [...tablePath, key];
  const cur = getIn(before, full);
  const list = Array.isArray(cur) ? (cur as unknown[]) : cur === undefined ? [] : null;
  if (list === null) throw new PatchError(`${full.join(".")} is not an array`);
  const want =
    "add" in op
      ? list.includes(op.add)
        ? list
        : [...list, op.add]
      : "remove" in op
        ? list.filter((x) => x !== op.remove)
        : list.includes(op.to)
          ? list.filter((x) => x !== op.rename)
          : list.map((x) => (x === op.rename ? op.to : x));
  if (valueEquals(list, want)) return text;
  if (cur === undefined) return setKey(text, tablePath, key, renderValue(want as string[]), place);
  if ("rename" in op && list.includes(op.to)) return editStringArray(text, tablePath, key, { remove: op.rename });

  const doc = scan(text);
  const entry = findTable(doc, tablePath)?.entries.find((e) => samePath(e.key, [key]));
  if (!entry) throw new PatchError(`${full.join(".")} is not written as a plain key`);
  const value = text.slice(entry.valueStart, entry.valueEnd);
  const els = arrayElements(value);
  if (!els) return setKey(text, tablePath, key, renderValue(want as string[]));
  let next: string;
  if ("rename" in op) {
    next = value;
    for (let i = els.length - 1; i >= 0; i--) {
      const el = els[i];
      if (el && el.value === op.rename) next = splice(next, el.start, el.end, JSON.stringify(op.to));
    }
  } else if ("add" in op) {
    const item = JSON.stringify(op.add);
    const last = els[els.length - 1];
    if (!last) next = `[${item}${value.slice(1)}`;
    else if (value.includes("\n")) {
      const ls = value.lastIndexOf("\n", last.start) + 1;
      const indent = (/^[ \t]*/.exec(value.slice(ls)) ?? [""])[0];
      next = splice(value, last.end, last.end, `,${doc.newline}${indent}${item}`);
    } else next = splice(value, last.end, last.end, `, ${item}`);
  } else {
    next = value;
    for (let i = els.length - 1; i >= 0; i--) {
      const el = els[i];
      if (!el || el.value !== op.remove) continue;
      const after = els[i + 1];
      const prev = els[i - 1];
      const ls = next.lastIndexOf("\n", el.start) + 1;
      const le = next.indexOf("\n", el.end);
      const rest = next.slice(el.end, le < 0 ? next.length : le).replace(/^\s*,?\s*$/, "");
      if (ls > 0 && le >= 0 && next.slice(ls, el.start).trim() === "" && rest === "") {
        // An element on a line of its own goes with its line.
        next = splice(next, ls, le + 1, "");
      } else if (after) next = splice(next, el.start, after.start, "");
      else if (prev) next = splice(next, prev.end, el.end, "");
      else {
        let e = el.end;
        while (isWs(next[e])) e++;
        if (next[e] === ",") e++;
        next = splice(next, el.start, e, "");
      }
    }
  }
  return verify(splice(text, entry.valueStart, entry.valueEnd, next), full, want);
}

// Placement rules for wasmicon.toml. Comment lines directly above a header
// belong to that header, so a new table never goes between them.

function startWithComments(d: Parameters<Placement>[0], headerStart: number): number {
  let pos = headerStart;
  for (;;) {
    const c = d.comments.find((x) => x.end === pos);
    if (!c) return pos;
    pos = c.start;
  }
}

/** End of the comment paragraph that contains a line matching `re` (a commented-out example). */
function afterCommentedExample(d: Parameters<Placement>[0], re: RegExp): number | null {
  const i = d.comments.findIndex((c) => re.test(c.body));
  if (i < 0) return null;
  let end = d.comments[i]!.end;
  for (let j = i + 1; j < d.comments.length && d.comments[j]!.start === end; j++) end = d.comments[j]!.end;
  return end;
}

function beforeFirst(d: Parameters<Placement>[0], names: string[]): number | null {
  const t = d.tables.find((x) => names.includes(x.path[0] ?? ""));
  return t ? startWithComments(d, t.start) : null;
}

const AFTER_BOARDS = ["assets", "runtime", "firmware"];

/** A new `[board.<wiring>.*]` table: next to that board, then next to other boards. */
export function boardPlacement(wiring: string): Placement {
  return (d) => {
    const own = d.tables.filter((t) => t.path[0] === "board" && t.path[1] === wiring);
    const any = d.tables.filter((t) => t.path[0] === "board");
    const last = (own.length ? own : any).at(-1);
    if (last) return last.end;
    return afterCommentedExample(d, /^#\s*\[board\./) ?? beforeFirst(d, AFTER_BOARDS) ?? d.length;
  };
}

/** `[requirements]`: after the root keys (`version`). */
export const requirementsPlacement: Placement = (d) => beforeFirst(d, ["defaults", "board", ...AFTER_BOARDS]) ?? d.length;

/** `[defaults]`: after a commented-out example, else after `[requirements]`. */
export const defaultsPlacement: Placement = (d) => {
  const ex = afterCommentedExample(d, /^#\s*\[defaults\]/);
  if (ex !== null) return ex;
  const req = d.tables.find((t) => t.path[0] === "requirements");
  return req ? req.end : (beforeFirst(d, ["board", ...AFTER_BOARDS]) ?? d.length);
};

/** `[runtime]`: before `[firmware]`, else at the end. */
export const runtimePlacement: Placement = (d) => beforeFirst(d, ["firmware"]) ?? d.length;

/** `[assets]`: after a commented-out example, else before `[runtime]` / `[firmware]`. */
export const assetsPlacement: Placement = (d) =>
  afterCommentedExample(d, /^#\s*\[assets\]/) ?? beforeFirst(d, ["runtime", "firmware"]) ?? d.length;
