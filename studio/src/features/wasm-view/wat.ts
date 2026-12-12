// Monarch tokenizer and language configuration for the WebAssembly text format (WAT).
//
// Monaco ships no WAT grammar. The token names reuse the rules the studio
// themes already color (keyword, type, number, string, comment, metatag,
// delimiter), so the viewer needs no theme of its own. Plain instructions
// (i32.add, local.get) keep the default color; module structure and control
// flow are keywords, which makes the shape of a function stand out.

import type * as Monaco from "monaco-editor";

export const WAT_LANGUAGE_ID = "wat";

/** Module fields and their parts. */
const STRUCTURE = [
  "module", "type", "func", "param", "result", "local", "global", "import", "export",
  "memory", "table", "data", "elem", "start", "mut", "offset", "item", "declare",
  "then", "shared",
];

/** Value and reference types. */
const TYPES = ["i32", "i64", "f32", "f64", "v128", "funcref", "externref", "anyref"];

/** Control instructions: they shape a function body, so they share the keyword color. */
const CONTROL = [
  "block", "loop", "if", "else", "end", "br", "br_if", "br_table", "return", "call",
  "call_indirect", "return_call", "return_call_indirect", "unreachable", "nop", "drop",
  "select", "try", "catch", "catch_all", "throw", "rethrow", "delegate",
];

export const watLanguage: Monaco.languages.IMonarchLanguage = {
  defaultToken: "",
  tokenPostfix: ".wat",
  brackets: [{ open: "(", close: ")", token: "delimiter.parenthesis" }],
  structure: STRUCTURE,
  types: TYPES,
  control: CONTROL,

  tokenizer: {
    root: [
      [/;;.*$/, "comment"],
      [/\(;/, { token: "comment", next: "@blockComment" }],
      [/[()]/, "@brackets"],
      [/"/, { token: "string", next: "@string" }],
      // Identifiers: `$` followed by the idchars of the text format.
      [/\$[0-9A-Za-z!#$%&'*+\-./:<=>?@\\^_`|~]+/, "metatag"],
      // Memory immediates (`offset=8 align=1`): the key, then the number below.
      [/(offset|align)=/, "keyword"],
      // Numbers before words, so `inf`, `nan` and `nan:0x...` are not read as instructions.
      [/[+-]?(inf|nan(:0x[0-9a-fA-F_]+)?)\b/, "number"],
      [/[+-]?0x[0-9a-fA-F_]*(\.[0-9a-fA-F_]*)?([pP][+-]?[0-9_]+)?/, "number"],
      [/[+-]?[0-9][0-9_]*(\.[0-9_]*)?([eE][+-]?[0-9_]+)?/, "number"],
      [
        /[a-z][0-9A-Za-z_.\-/:]*/,
        {
          cases: {
            "@structure": "keyword",
            "@types": "type",
            "@control": "keyword",
            "@default": "identifier",
          },
        },
      ],
      [/\s+/, "white"],
    ],

    // Block comments nest in WAT: `(; a (; b ;) c ;)` is one comment.
    blockComment: [
      [/[^(;]+/, "comment"],
      [/\(;/, { token: "comment", next: "@push" }],
      [/;\)/, { token: "comment", next: "@pop" }],
      [/[(;]/, "comment"],
    ],

    string: [
      [/[^"\\]+/, "string"],
      [/\\([tnr"'\\]|[0-9a-fA-F]{2}|u\{[0-9a-fA-F]+\})/, "string.escape"],
      [/\\./, "string.escape.invalid"],
      [/"/, { token: "string", next: "@pop" }],
    ],
  },
};

export const watConfiguration: Monaco.languages.LanguageConfiguration = {
  comments: { lineComment: ";;", blockComment: ["(;", ";)"] },
  brackets: [["(", ")"]],
  autoClosingPairs: [
    { open: "(", close: ")" },
    { open: '"', close: '"', notIn: ["string", "comment"] },
  ],
  // `$` and `.` belong to names and instructions, so a double click selects `$f12` or `i32.add` whole.
  wordPattern: /(-?\d*\.\d\w*)|(\$?[^\s()";]+)/g,
};

let registered = false;

/** Registers the WAT language with Monaco once. */
export function registerWat(monaco: typeof Monaco): void {
  if (registered) return;
  registered = true;
  monaco.languages.register({ id: WAT_LANGUAGE_ID, extensions: [".wat", ".wast"], aliases: ["WebAssembly Text", "wat"] });
  monaco.languages.setMonarchTokensProvider(WAT_LANGUAGE_ID, watLanguage);
  monaco.languages.setLanguageConfiguration(WAT_LANGUAGE_ID, watConfiguration);
}
