// Tests that the scaffold builder writes what `wasmicon new --lang as` writes for a given name and board.

import { parse } from "smol-toml";
import { describe, expect, it } from "vitest";
import { buildScaffold, scaffoldBoards, scaffoldTokens, validateAppName } from "./scaffold";

describe("validateAppName", () => {
  it("accepts the names new.rs accepts", () => {
    for (const n of ["a", "my-app", "My_App2", "x-1_y"]) expect(validateAppName(n)).toBeNull();
  });

  it("rejects the names new.rs rejects", () => {
    expect(validateAppName("")).toBe("empty");
    expect(validateAppName("1app")).toBe("startLetter");
    expect(validateAppName("-app")).toBe("startLetter");
    expect(validateAppName("_app")).toBe("startLetter");
    expect(validateAppName("my app")).toBe("badChar");
    expect(validateAppName("my.app")).toBe("badChar");
    expect(validateAppName("café")).toBe("badChar");
  });

  it("is enforced by buildScaffold", () => {
    expect(() => buildScaffold("1app", null)).toThrow();
  });
});

describe("buildScaffold", () => {
  it("writes the CLI's file set", () => {
    expect(Object.keys(buildScaffold("my-app", null)).sort()).toEqual(
      [".gitignore", "asconfig.json", "assembly/index.ts", "package.json", "wasmicon.toml"].sort(),
    );
  });

  it("leaves no placeholder behind", () => {
    for (const board of [null, ...scaffoldBoards()]) {
      for (const text of Object.values(buildScaffold("my-app", board))) {
        expect(text).not.toContain(scaffoldTokens.name);
        expect(text).not.toContain(scaffoldTokens.fileName);
      }
    }
  });

  it("names the output file with underscores", () => {
    const files = buildScaffold("my-app", null);
    const asconfig = JSON.parse(files["asconfig.json"] ?? "") as { targets: { release: { outFile: string } } };
    expect(asconfig.targets.release.outFile).toBe("build/my_app.wasm");
    expect(JSON.parse(files["package.json"] ?? "").name).toBe("my-app");
    expect(files["assembly/index.ts"]).toContain('log.info("my-app start")');
  });

  it("does not substitute inside a name that contains a placeholder", () => {
    const name = `${scaffoldTokens.fileName}-x`;
    const files = buildScaffold(name, null);
    expect(JSON.parse(files["package.json"] ?? "").name).toBe(name);
  });

  it("sets [defaults] board to the chosen board", () => {
    const boards = scaffoldBoards();
    expect(boards.length).toBeGreaterThan(0);
    for (const board of boards) {
      const manifest = parse(buildScaffold("my-app", board)["wasmicon.toml"] ?? "") as { defaults?: { board?: string } };
      expect(manifest.defaults?.board).toBe(board);
    }
  });

  it("writes no [defaults] without a board", () => {
    const manifest = parse(buildScaffold("my-app", null)["wasmicon.toml"] ?? "") as Record<string, unknown>;
    expect(manifest.defaults).toBeUndefined();
    expect(manifest.version).toBe(1);
  });

  it("rejects a board the scaffold has no manifest for", () => {
    expect(() => buildScaffold("my-app", "no-such-board")).toThrow();
  });
});
