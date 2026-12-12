// Tests the explorer's row flattening and path helpers.

import { describe, expect, it } from "vitest";
import type { DirEntry } from "../../core/vfs/types";
import { ancestors, flattenTree, isBuildOutput, validEntryName } from "./tree";

const d = (path: string): DirEntry => ({ path, name: path.split("/").pop() ?? path, kind: "directory" });
const f = (path: string): DirEntry => ({ path, name: path.split("/").pop() ?? path, kind: "file" });

const children: Record<string, DirEntry[]> = {
  "": [d("assembly"), d("build"), f("asconfig.json")],
  assembly: [d("assembly/lib"), f("assembly/index.ts")],
  "assembly/lib": [f("assembly/lib/a.ts")],
};

const shape = (rows: ReturnType<typeof flattenTree>) =>
  rows.map((r) => (r.type === "entry" ? `${r.depth}:${r.entry.path}` : `${r.depth}:<input ${r.parent}>`));

describe("flattenTree", () => {
  it("shows only the root when nothing is expanded", () => {
    expect(shape(flattenTree(children, new Set()))).toEqual(["0:assembly", "0:build", "0:asconfig.json"]);
  });

  it("nests expanded directories in order", () => {
    expect(shape(flattenTree(children, new Set(["assembly", "assembly/lib"])))).toEqual([
      "0:assembly",
      "1:assembly/lib",
      "2:assembly/lib/a.ts",
      "1:assembly/index.ts",
      "0:build",
      "0:asconfig.json",
    ]);
  });

  it("hides children of a collapsed parent even if they are expanded", () => {
    expect(shape(flattenTree(children, new Set(["assembly/lib"])))).toEqual(["0:assembly", "0:build", "0:asconfig.json"]);
  });

  it("puts the create input first in its directory", () => {
    expect(shape(flattenTree(children, new Set(["assembly"]), "assembly"))).toEqual([
      "0:assembly",
      "1:<input assembly>",
      "1:assembly/lib",
      "1:assembly/index.ts",
      "0:build",
      "0:asconfig.json",
    ]);
    expect(shape(flattenTree(children, new Set(), ""))[0]).toBe("0:<input >");
  });
});

describe("helpers", () => {
  it("lists ancestors", () => {
    expect(ancestors("a/b/c.ts")).toEqual(["a", "a/b"]);
    expect(ancestors("c.ts")).toEqual([]);
  });

  it("recognizes the build output", () => {
    expect(isBuildOutput("build")).toBe(true);
    expect(isBuildOutput("build/a.wasm")).toBe(true);
    expect(isBuildOutput("builder.ts")).toBe(false);
  });

  it("validates entry names", () => {
    expect(validEntryName("a.ts")).toBe(true);
    for (const n of ["", " ", "a/b", "..", ".", " a"]) expect(validEntryName(n)).toBe(false);
  });
});
