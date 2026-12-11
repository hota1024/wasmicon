// Unit tests of the palette's fuzzy matcher.

import { describe, expect, it } from "vitest";
import { fuzzyMatch, fuzzyMatchPath, highlightRuns } from "./fuzzy";

describe("fuzzyMatch", () => {
  it("matches an empty query with score 0", () => {
    expect(fuzzyMatch("", "anything")).toEqual({ score: 0, indices: [] });
  });

  it("rejects a query that is not a subsequence", () => {
    expect(fuzzyMatch("xyz", "Format Document")).toBeNull();
    expect(fuzzyMatch("docf", "Format Document")).toBeNull();
  });

  it("is case-insensitive", () => {
    expect(fuzzyMatch("FORMAT", "format document")?.indices).toEqual([0, 1, 2, 3, 4, 5]);
  });

  it("prefers word starts over the first occurrence", () => {
    expect(fuzzyMatch("fd", "Format Document")?.indices).toEqual([0, 7]);
  });

  it("prefers camel-case humps", () => {
    expect(fuzzyMatch("twws", "toggleWordWrapSetting")?.indices).toEqual([0, 6, 10, 14]);
  });

  it("ignores spaces in the query", () => {
    expect(fuzzyMatch("go line", "Go to Line")?.indices).toEqual([0, 1, 6, 7, 8, 9]);
  });

  it("ranks a contiguous match above a scattered one", () => {
    const a = fuzzyMatch("build", "Build: Build Project");
    const b = fuzzyMatch("build", "Board: Uart Install Device");
    expect(a).not.toBeNull();
    expect(b).not.toBeNull();
    expect(a!.score).toBeGreaterThan(b!.score);
  });

  it("ranks a prefix match above a match later in the text", () => {
    const a = fuzzyMatch("tog", "Toggle Panel");
    const b = fuzzyMatch("tog", "View: Toggle Panel");
    expect(a!.score).toBeGreaterThan(b!.score);
  });

  it("returns ascending indices of the right length", () => {
    const m = fuzzyMatch("abc", "a_b_c_abc");
    expect(m?.indices).toHaveLength(3);
    const idx = m!.indices;
    expect([...idx].sort((x, y) => x - y)).toEqual(idx);
  });
});

describe("fuzzyMatchPath", () => {
  it("prefers a match in the file name", () => {
    const m = fuzzyMatchPath("index", "assembly/index.ts");
    expect(m?.indices).toEqual([9, 10, 11, 12, 13]);
  });

  it("falls back to the whole path", () => {
    const m = fuzzyMatchPath("asi", "assembly/index.ts");
    expect(m).not.toBeNull();
    expect(m!.score).toBeLessThan(1000);
  });

  it("ranks a file-name match above a directory match", () => {
    const a = fuzzyMatchPath("main", "src/main.ts")!;
    const b = fuzzyMatchPath("main", "main/other.ts")!;
    expect(a.score).toBeGreaterThan(b.score);
  });
});

describe("highlightRuns", () => {
  it("groups matched and unmatched characters", () => {
    expect(highlightRuns("Format", [0, 1, 4])).toEqual([
      { text: "Fo", match: true },
      { text: "rm", match: false },
      { text: "a", match: true },
      { text: "t", match: false },
    ]);
  });
});
