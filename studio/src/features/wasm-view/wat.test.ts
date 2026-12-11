// Checks the WAT tokenizer through Monaco's own tokenizer, which needs a DOM to load.
// @vitest-environment jsdom

import { beforeAll, describe, expect, it } from "vitest";
import type * as Monaco from "monaco-editor";
import { WAT_LANGUAGE_ID, registerWat } from "./wat";

let monaco: typeof Monaco;

beforeAll(async () => {
  monaco = await import("monaco-editor");
  registerWat(monaco);
}, 60_000);

/** Tokenizes one line and pairs each token type with its text. */
function tokens(line: string): Array<[string, string]> {
  const [row] = monaco.editor.tokenize(line, WAT_LANGUAGE_ID);
  const out: Array<[string, string]> = [];
  (row ?? []).forEach((tok, i, all) => {
    const end = all[i + 1]?.offset ?? line.length;
    const text = line.slice(tok.offset, end);
    if (tok.type !== "white.wat") out.push([tok.type, text]);
  });
  return out;
}

describe("watLanguage", () => {
  it("separates structure keywords, names, strings and types", () => {
    expect(tokens('(import "wasmicon:hal/console@0.1.0" "log" (func $log (param i32 i32)))')).toEqual([
      ["delimiter.parenthesis.wat", "("],
      ["keyword.wat", "import"],
      ["string.wat", '"wasmicon:hal/console@0.1.0"'],
      ["string.wat", '"log"'],
      ["delimiter.parenthesis.wat", "("],
      ["keyword.wat", "func"],
      ["metatag.wat", "$log"],
      ["delimiter.parenthesis.wat", "("],
      ["keyword.wat", "param"],
      ["type.wat", "i32"],
      ["type.wat", "i32"],
      ["delimiter.parenthesis.wat", ")))"],
    ]);
  });

  it("colors control flow, leaves plain instructions default and reads numbers", () => {
    expect(tokens("i32.load offset=8 align=1 br_if 0 i64.const -0x1F f64.const nan:0x1")).toEqual([
      ["identifier.wat", "i32.load"],
      ["keyword.wat", "offset="],
      ["number.wat", "8"],
      ["keyword.wat", "align="],
      ["number.wat", "1"],
      ["keyword.wat", "br_if"],
      ["number.wat", "0"],
      ["identifier.wat", "i64.const"],
      ["number.wat", "-0x1F"],
      ["identifier.wat", "f64.const"],
      ["number.wat", "nan:0x1"],
    ]);
  });

  it("reads line comments and nested block comments", () => {
    expect(tokens("nop ;; trailing")).toEqual([
      ["keyword.wat", "nop"],
      ["comment.wat", ";; trailing"],
    ]);
    expect(tokens("(; a (; b ;) c ;) drop")).toEqual([
      ["comment.wat", "(; a (; b ;) c ;)"],
      ["keyword.wat", "drop"],
    ]);
  });
});
