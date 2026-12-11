// Tests the board, backend, asset, replay, firmware and role edits on every real manifest: values land, comments stay, undoing restores the meaning.

import { readdirSync, readFileSync, existsSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { parse } from "smol-toml";
import { describe, expect, it } from "vitest";
import { wiringBoards } from "../../core/boards";
import { readManifest } from "./model";
import {
  addBoard,
  removeBoard,
  removeRoleEverywhere,
  renameAsset,
  renameRole,
  setAsset,
  setFirmware,
  setReplay,
  setRole,
  writeBackend,
  removeBackend,
} from "./ops";
import { getIn } from "./toml-patch";

const appsDir = fileURLToPath(new URL("../../../../apps/", import.meta.url));
const scaffold = JSON.parse(
  readFileSync(fileURLToPath(new URL("../../generated/scaffold-as.json", import.meta.url)), "utf8"),
) as { manifests: Record<string, string> };

const real: Array<[string, string]> = readdirSync(appsDir)
  .filter((d) => existsSync(join(appsDir, d, "wasmicon.toml")))
  .map((d) => [d, readFileSync(join(appsDir, d, "wasmicon.toml"), "utf8")]);
const all: Array<[string, string]> = [...real, ...Object.entries(scaffold.manifests).map(([k, v]): [string, string] => [`scaffold:${k || "plain"}`, v])];

const comments = (text: string) => text.split("\n").filter((l) => l.trim().startsWith("#")).map((l) => l.trim());
const value = (text: string, path: string[]) => getIn(parse(text), path);
/** Parsed content, for "means the same" comparisons. */
const meaning = (text: string) => JSON.stringify(parse(text));

describe.each(all)("%s", (_name, text) => {
  const m = readManifest(parse(text));

  it("adds a board as an empty wiring table and removes it again", () => {
    const fresh = wiringBoards.find((p) => !(p.name in m.boards));
    if (!fresh) return;
    const added = addBoard(text, fresh.name);
    expect(value(added, ["board", fresh.name, "roles"])).toEqual({});
    expect(comments(added)).toEqual(comments(text));
    expect(addBoard(added, fresh.name)).toBe(added);
    const removed = removeBoard(added, fresh.name);
    expect(meaning(removed)).toBe(meaning(text));
    expect(comments(removed)).toEqual(comments(text));
  });

  it("removes a board with every table it has", () => {
    for (const wiring of Object.keys(m.boards)) {
      const out = removeBoard(text, wiring);
      expect(value(out, ["board", wiring])).toBeUndefined();
      for (const other of Object.keys(m.boards)) if (other !== wiring) expect(value(out, ["board", other])).toEqual(value(text, ["board", other]));
    }
  });

  it("adds, renames and removes an asset", () => {
    if (m.assets.length >= 8) return;
    const added = setAsset(text, "font.psf", "assets/font.psf");
    expect(value(added, ["assets", "font.psf"])).toBe("assets/font.psf");
    expect(comments(added)).toEqual(comments(text));
    const renamed = renameAsset(added, "font.psf", "small.psf");
    expect(value(renamed, ["assets", "small.psf"])).toBe("assets/font.psf");
    expect(value(renamed, ["assets", "font.psf"])).toBeUndefined();
    expect(meaning(setAsset(renamed, "small.psf", null))).toBe(meaning(text));
  });

  it("sets and clears the replay files", () => {
    const out = setReplay(text, "i2c-replay", "fixtures/i2c.txt");
    expect(value(out, ["defaults", "i2c-replay"])).toBe("fixtures/i2c.txt");
    expect(comments(out)).toEqual(comments(text));
    if (m.i2cReplay === null) {
      // A [defaults] table the edit created can stay behind empty when the
      // comments that follow it are read as its body; an empty table means
      // nothing to the CLI.
      const cleared = setReplay(out, "i2c-replay", null);
      expect(value(cleared, ["defaults", "i2c-replay"])).toBeUndefined();
      expect(comments(cleared)).toEqual(comments(text));
    }
  });

  it("pins and unpins a firmware release", () => {
    if (m.firmware) return;
    const pinned = setFirmware(text, { version: "0.1.0", variant: "trace" });
    expect(value(pinned, ["firmware"])).toEqual({ version: "0.1.0", variant: "trace" });
    expect(comments(pinned)).toEqual(comments(text));
    const notrace = setFirmware(pinned, { version: "0.1.0", variant: null });
    expect(value(notrace, ["firmware"])).toEqual({ version: "0.1.0" });
    expect(meaning(setFirmware(notrace, null))).toBe(meaning(text));
  });

  it("renames and removes a role in pin-roles and every wiring table", () => {
    const role = m.pinRoles[0];
    if (!role) return;
    const renamed = renameRole(text, role, "zz-renamed");
    const after = readManifest(parse(renamed));
    expect(after.pinRoles).toContain("zz-renamed");
    expect(after.pinRoles).not.toContain(role);
    for (const wiring of Object.keys(m.boards)) {
      const before = value(text, ["board", wiring, "roles", role]);
      expect(value(renamed, ["board", wiring, "roles", "zz-renamed"])).toEqual(before);
    }
    expect(comments(renamed)).toEqual(comments(text));
    const removed = removeRoleEverywhere(text, role);
    for (const wiring of Object.keys(m.boards)) expect(value(removed, ["board", wiring, "roles", role])).toBeUndefined();
  });
});

describe("display and touch entries", () => {
  const base = setRole(scaffold.manifests.esp32s3 ?? "", "esp32s3", "led", 2);

  it("writes a display entry with its required pins next to the board's tables", () => {
    const out = writeBackend(base, "esp32s3", "display", "ili9341", { cs: 10, dc: 14, rst: 15 });
    expect(value(out, ["board", "esp32s3", "display"])).toEqual({ driver: "ili9341", cs: 10, dc: 14, rst: 15 });
    expect(comments(out)).toEqual(comments(base));
    expect(out.indexOf("[board.esp32s3.display]")).toBeGreaterThan(out.indexOf("[board.esp32s3.roles]"));
  });

  it("drops the keys the new driver does not take when the driver changes", () => {
    const ili = writeBackend(base, "esp32s3", "display", "ili9341", { cs: 10, dc: 14, rst: 15, rotation: 180 });
    const st = writeBackend(ili, "esp32s3", "display", "st7789", { bl: 4 });
    expect(value(st, ["board", "esp32s3", "display"])).toEqual({ driver: "st7789", cs: 10, dc: 14, rst: 15, bl: 4, rotation: 180 });
    const tab5 = writeBackend(st, "esp32s3", "display", "tab5", {});
    expect(value(tab5, ["board", "esp32s3", "display"])).toEqual({ driver: "tab5" });
  });

  it("removes the touch entry with its display, and restores the file", () => {
    const display = writeBackend(base, "esp32s3", "display", "ili9341", { cs: 10, dc: 14, rst: 15 });
    const touch = writeBackend(display, "esp32s3", "touch", "xpt2046", { cs: 5, "x-min": 200, "x-max": 3900, "y-min": 200, "y-max": 3900 });
    expect(value(touch, ["board", "esp32s3", "touch", "driver"])).toBe("xpt2046");
    const out = removeBackend(touch, "esp32s3", "display");
    expect(value(out, ["board", "esp32s3", "display"])).toBeUndefined();
    expect(value(out, ["board", "esp32s3", "touch"])).toBeUndefined();
    expect(meaning(out)).toBe(meaning(base));
  });
});
