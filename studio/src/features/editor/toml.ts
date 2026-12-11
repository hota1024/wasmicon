// Monarch tokenizer and language configuration for TOML (wasmicon.toml, Cargo.toml).
//
// Monaco ships no TOML grammar. This one covers TOML 1.0: tables and array
// tables, bare / quoted / dotted keys, the four string forms, integers in every
// base, floats, booleans, offset and local date-times, and comments.
//
// `includeLF` is on because Monarch never evaluates a rule at the end of a
// non-empty line: the line-ending "\n" is the only reliable way to leave the
// one-line states (a key, a value, a table header).

import type * as Monaco from "monaco-editor";

type Rules = Monaco.languages.IMonarchLanguageRule[];

/** A basic ("...") string that ends at the closing quote or, unterminated, at the end of the line. */
function basicString(token: string): Rules {
  return [
    [/[^"\\\n]+/, token],
    [/\\(["\\bfnrt]|u[0-9A-Fa-f]{4}|U[0-9A-Fa-f]{8})/, "string.escape"],
    [/\\./, "string.escape.invalid"],
    [/"/, { token, next: "@pop" }],
    [/\n/, { token: "invalid", next: "@pop" }],
  ];
}

export const tomlLanguage: Monaco.languages.IMonarchLanguage = {
  defaultToken: "",
  tokenPostfix: ".toml",
  includeLF: true,
  brackets: [
    { open: "[", close: "]", token: "delimiter.bracket" },
    { open: "{", close: "}", token: "delimiter.curly" },
  ],

  tokenizer: {
    root: [
      // [[array.of.tables]] and [table]; before whitespace, which would eat the indentation.
      [/^\s*\[\[/, { token: "metatag", next: "@tableHeader.]]" }],
      [/^\s*\[/, { token: "metatag", next: "@tableHeader.]" }],
      { include: "@whitespace" },
      // A key at the start of a line, up to "=".
      [/(?=[A-Za-z0-9_\-"'])/, { token: "", next: "@key" }],
    ],

    tableHeader: [
      [/\]\]|\]/, { cases: { "$0==$S2": { token: "metatag", next: "@pop" }, "@default": "invalid" } }],
      [/"/, { token: "type.identifier", next: "@headerString" }],
      [/'[^'\n]*'/, "type.identifier"],
      [/[A-Za-z0-9_-]+/, "type.identifier"],
      [/\./, "delimiter"],
      [/[ \t]+/, ""],
      [/\n/, { token: "", next: "@pop" }],
      [/./, "invalid"],
    ],

    key: [
      [/[A-Za-z0-9_-]+/, "variable"],
      [/"/, { token: "variable", next: "@keyString" }],
      [/'[^'\n]*'/, "variable"],
      [/\./, "delimiter"],
      [/[ \t]+/, ""],
      [/=/, { token: "delimiter", switchTo: "@value" }],
      [/\n/, { token: "", next: "@pop" }],
      [/./, "invalid"],
    ],

    // The right-hand side of "key = value"; pops at the end of the line.
    value: [
      [/[ \t]+/, ""],
      [/#.*/, "comment"],
      { include: "@literal" },
      [/\[/, { token: "delimiter.bracket", next: "@array" }],
      [/\{/, { token: "delimiter.curly", next: "@inlineTable" }],
      [/\n/, { token: "", next: "@pop" }],
      [/./, "invalid"],
    ],

    // Arrays may span lines, so they carry their own whitespace and comment rules.
    array: [
      { include: "@whitespace" },
      { include: "@literal" },
      [/,/, "delimiter"],
      [/\[/, { token: "delimiter.bracket", next: "@array" }],
      [/\{/, { token: "delimiter.curly", next: "@inlineTable" }],
      [/\]/, { token: "delimiter.bracket", next: "@pop" }],
      [/./, "invalid"],
    ],

    // Keys of "{ a = 1, b.c = 2 }"; each "=" pushes inlineValue, which pops before "," or "}".
    inlineTable: [
      [/[ \t]+/, ""],
      [/\}/, { token: "delimiter.curly", next: "@pop" }],
      [/,/, "delimiter"],
      [/[A-Za-z0-9_-]+/, "variable"],
      [/"[^"\n]*"/, "variable"],
      [/'[^'\n]*'/, "variable"],
      [/\./, "delimiter"],
      [/=/, { token: "delimiter", next: "@inlineValue" }],
      [/\n/, { token: "invalid", next: "@pop" }],
      [/./, "invalid"],
    ],

    inlineValue: [
      [/[ \t]+/, ""],
      [/(?=[,}])/, { token: "", next: "@pop" }],
      { include: "@literal" },
      [/\[/, { token: "delimiter.bracket", next: "@array" }],
      [/\{/, { token: "delimiter.curly", next: "@inlineTable" }],
      [/\n/, { token: "invalid", next: "@pop" }],
      [/./, "invalid"],
    ],

    literal: [
      [/"""/, { token: "string", next: "@multiBasicString" }],
      [/'''/, { token: "string", next: "@multiLiteralString" }],
      [/"/, { token: "string", next: "@valueString" }],
      [/'[^'\n]*'/, "string"],
      [/(true|false)(?![A-Za-z0-9_-])/, "keyword"],
      // Dates and times before numbers, since "1979-05-27" starts like an integer.
      [/\d{4}-\d{2}-\d{2}([Tt ]\d{2}:\d{2}:\d{2}(\.\d+)?)?([Zz]|[+-]\d{2}:\d{2})?/, "number.date"],
      [/\d{2}:\d{2}:\d{2}(\.\d+)?/, "number.date"],
      [/[+-]?(inf|nan)(?![A-Za-z0-9_-])/, "number.float"],
      [/0x[0-9A-Fa-f](_?[0-9A-Fa-f])*/, "number.hex"],
      [/0o[0-7](_?[0-7])*/, "number.octal"],
      [/0b[01](_?[01])*/, "number.binary"],
      [/[+-]?\d(_?\d)*(\.\d(_?\d)*)?([eE][+-]?\d(_?\d)*)?/, "number"],
    ],

    headerString: basicString("type.identifier"),
    keyString: basicString("variable"),
    valueString: basicString("string"),

    multiBasicString: [
      [/[^"\\]+/, "string"],
      [/\\(["\\bfnrt]|u[0-9A-Fa-f]{4}|U[0-9A-Fa-f]{8})/, "string.escape"],
      // A backslash at the end of a line trims the line break and the indentation after it.
      [/\\[ \t]*\n/, "string.escape"],
      [/\\./, "string.escape.invalid"],
      [/"""/, { token: "string", next: "@pop" }],
      [/"/, "string"],
    ],

    multiLiteralString: [
      [/[^']+/, "string"],
      [/'''/, { token: "string", next: "@pop" }],
      [/'/, "string"],
    ],

    whitespace: [
      [/[ \t\r\n]+/, ""],
      [/#.*/, "comment"],
    ],
  },
};

export const tomlConfiguration: Monaco.languages.LanguageConfiguration = {
  comments: { lineComment: "#" },
  brackets: [
    ["[", "]"],
    ["{", "}"],
  ],
  autoClosingPairs: [
    { open: "[", close: "]" },
    { open: "{", close: "}" },
    { open: '"', close: '"', notIn: ["string"] },
    { open: "'", close: "'", notIn: ["string"] },
  ],
  surroundingPairs: [
    { open: "[", close: "]" },
    { open: "{", close: "}" },
    { open: '"', close: '"' },
    { open: "'", close: "'" },
  ],
};
