// Unit tests of the palette's input modes.

import { describe, expect, it } from "vitest";
import { parseQuery } from "./query";

describe("parseQuery", () => {
  it("lists commands after >", () => {
    expect(parseQuery(">")).toEqual({ mode: "commands", text: "" });
    expect(parseQuery("> build ")).toEqual({ mode: "commands", text: "build" });
  });

  it("lists files without a prefix", () => {
    expect(parseQuery("")).toEqual({ mode: "files", text: "" });
    expect(parseQuery("index")).toEqual({ mode: "files", text: "index" });
  });

  it("goes to a line after :", () => {
    expect(parseQuery(":")).toEqual({ mode: "line", line: null, column: null });
    expect(parseQuery(":42")).toEqual({ mode: "line", line: 42, column: null });
    expect(parseQuery(":42:7")).toEqual({ mode: "line", line: 42, column: 7 });
    expect(parseQuery(": 42, 7")).toEqual({ mode: "line", line: 42, column: 7 });
  });

  it("rejects line 0 and text that is not a number", () => {
    expect(parseQuery(":0")).toEqual({ mode: "line", line: null, column: null });
    expect(parseQuery(":abc")).toEqual({ mode: "line", line: null, column: null });
  });
});
