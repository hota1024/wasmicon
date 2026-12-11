// Tests that wasmicon.toml edits keep comments and layout and reparse to the intended values.

import { readdirSync, readFileSync, existsSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { parse } from "smol-toml";
import { describe, expect, it } from "vitest";
import { profileByName } from "../../core/boards";
import { analyze, readManifest } from "./model";
import { addRequiredRole, assignRole, removeRequiredRole, setBus, setDefaultBoard, setJit, setRole } from "./ops";
import { PatchError, getIn, setKey } from "./toml-patch";

const appsDir = fileURLToPath(new URL("../../../../apps/", import.meta.url));
const scaffold = JSON.parse(
  readFileSync(fileURLToPath(new URL("../../generated/scaffold-as.json", import.meta.url)), "utf8"),
) as { manifests: Record<string, string> };

const real: Array<[string, string]> = readdirSync(appsDir)
  .filter((d) => existsSync(join(appsDir, d, "wasmicon.toml")))
  .map((d) => [d, readFileSync(join(appsDir, d, "wasmicon.toml"), "utf8")]);
const scaffolds: Array<[string, string]> = Object.entries(scaffold.manifests).map(([k, v]) => [`scaffold:${k || "plain"}`, v]);
const all = [...real, ...scaffolds];

const comments = (text: string) => text.split("\n").filter((l) => l.trim().startsWith("#")).map((l) => l.trim());
const value = (text: string, path: string[]) => getIn(parse(text), path);

describe("fixtures", () => {
  it("finds the real manifests", () => {
    expect(real.length).toBeGreaterThan(10);
    expect(scaffolds.length).toBeGreaterThan(0);
  });
});

describe.each(all)("%s", (_name, text) => {
  it("is unchanged by no-op edits", () => {
    const m = readManifest(parse(text));
    expect(setDefaultBoard(text, m.defaultBoard)).toBe(text);
    expect(setJit(text, m.jit)).toBe(text);
    for (const r of m.pinRoles) expect(addRequiredRole(text, r)).toBe(text);
    expect(removeRequiredRole(text, "not-declared")).toBe(text);
    for (const [wiring, b] of Object.entries(m.boards)) {
      for (const [role, v] of Object.entries(b.roles)) {
        if (v.kind === "pin") expect(setRole(text, wiring, role, v.pin)).toBe(text);
        if (v.kind === "none") expect(setRole(text, wiring, role, "none")).toBe(text);
      }
      expect(setRole(text, wiring, "absent-role", null)).toBe(text);
    }
  });

  it("keeps every comment through a role edit and round trips", () => {
    const before = comments(text);
    let t = addRequiredRole(text, "buzzer");
    t = setRole(t, "esp32s3", "buzzer", 7);
    t = setRole(t, "rp2350", "buzzer", "none");
    expect(comments(t)).toEqual(before);
    const m = readManifest(parse(t));
    expect(m.pinRoles).toContain("buzzer");
    expect(m.boards.esp32s3?.roles.buzzer).toEqual({ kind: "pin", pin: 7 });
    expect(m.boards.rp2350?.roles.buzzer).toEqual({ kind: "none" });
    // Undo restores the original bytes when the edits added tables or keys only.
    let u = setRole(t, "rp2350", "buzzer", null);
    u = setRole(u, "esp32s3", "buzzer", null);
    u = removeRequiredRole(u, "buzzer");
    expect(u).toBe(text);
  });

  it("moves and restores a bus, sets the default board and the JIT", () => {
    let t = setBus(text, "esp32s3", "spi", { sck: 1, mosi: 2, miso: 3 });
    t = setBus(t, "esp32s3", "uart", { tx: 17, rx: 18 });
    t = setDefaultBoard(t, "esp32c5");
    t = setJit(t, true);
    expect(comments(t)).toEqual(comments(text));
    expect(value(t, ["board", "esp32s3", "spi", "0"])).toEqual({ sck: 1, mosi: 2, miso: 3 });
    expect(value(t, ["board", "esp32s3", "uart", "1"])).toEqual({ tx: 17, rx: 18 });
    expect(value(t, ["defaults", "board"])).toBe("esp32c5");
    expect(value(t, ["runtime", "jit"])).toBe(true);
    t = setBus(t, "esp32s3", "spi", null);
    expect(value(t, ["board", "esp32s3", "spi"])).toBeUndefined();
    expect(readManifest(parse(t)).boards.esp32s3?.uart["1"]).toEqual({ tx: 17, rx: 18 });
  });
});

describe("layout", () => {
  const blink = real.find(([n]) => n === "blink-rs")![1];

  it("reassigns a pin without moving the table", () => {
    const t = assignRole(blink, "esp32s3", ["led"], "buzzer", 2, "led");
    expect(t).toBe(blink.replace("[board.esp32s3.roles]\nled = 2\n", "[board.esp32s3.roles]\nbuzzer = 2\n").replace('pin-roles = ["led"]', 'pin-roles = ["led", "buzzer"]'));
  });

  it("replaces only the value token", () => {
    const t = setRole(blink, "esp32c5", "led", 5);
    expect(t).toBe(blink.replace("led = 4", "led = 5"));
  });

  it("keeps a trailing comment on the line", () => {
    const src = "version = 1\n\n[board.esp32s3.roles]\nled = 2 # on the header\n";
    expect(setRole(src, "esp32s3", "led", 3)).toBe("version = 1\n\n[board.esp32s3.roles]\nled = 3 # on the header\n");
  });

  it("adds a role at the end of its table, not under the next table's comments", () => {
    const t = setRole(blink, "esp32s3", "buzzer", 5);
    expect(t).toContain("[board.esp32s3.roles]\nled = 2\nbuzzer = 5\n\n[board.esp32c5.roles]");
  });

  it("adds a real table after the scaffold's commented-out example", () => {
    const src = scaffold.manifests[""]!;
    const t = setRole(src, "esp32s3", "led", 2);
    expect(t).toContain("# led = 2\n\n[board.esp32s3.roles]\nled = 2\n\n# Read-only data");
    expect(t).toContain("# [board.esp32s3.roles]");
  });

  it("adds [defaults] after the scaffold's commented-out example", () => {
    const src = scaffold.manifests[""]!;
    const t = setDefaultBoard(src, "rp2350");
    expect(t).toContain('# board = "rp2350"\n\n[defaults]\nboard = "rp2350"\n\n# Per-board wiring');
  });

  it("removes a table emptied by an edit, keeping the next table's comments", () => {
    const t = setRole(blink, "esp32s3", "led", null);
    expect(t).not.toContain("[board.esp32s3.roles]");
    expect(t).toContain("[board.rp2350.roles]\nled = 15\n\n[board.esp32c5.roles]\n# GPIO4");
  });

  it("edits single-line and multi-line string arrays", () => {
    const one = 'version = 1\n[requirements]\npin-roles = ["a", "b"]\n';
    expect(addRequiredRole(one, "c")).toBe('version = 1\n[requirements]\npin-roles = ["a", "b", "c"]\n');
    expect(removeRequiredRole(one, "a")).toBe('version = 1\n[requirements]\npin-roles = ["b"]\n');
    expect(removeRequiredRole(one, "b")).toBe('version = 1\n[requirements]\npin-roles = ["a"]\n');
    const multi = 'version = 1\n[requirements]\npin-roles = [\n  "a", # first\n  "b",\n]\n';
    expect(addRequiredRole(multi, "c")).toBe('version = 1\n[requirements]\npin-roles = [\n  "a", # first\n  "b",\n  "c",\n]\n');
    expect(removeRequiredRole(multi, "b")).toBe('version = 1\n[requirements]\npin-roles = [\n  "a", # first\n]\n');
    expect(addRequiredRole('version = 1\n[requirements]\npin-roles = []\n', "x")).toBe('version = 1\n[requirements]\npin-roles = ["x"]\n');
  });

  it("creates [requirements] after the root keys", () => {
    const t = addRequiredRole("version = 1\n\n[board.rp2350.roles]\nled = 15\n", "led");
    expect(t).toBe('version = 1\n\n[requirements]\npin-roles = ["led"]\n\n[board.rp2350.roles]\nled = 15\n');
  });

  it("keeps CRLF line endings and ends a last line that had no newline", () => {
    const src = "version = 1\r\n\r\n[board.esp32s3.roles]\r\nled = 2";
    expect(setRole(src, "esp32s3", "buzzer", 4)).toBe("version = 1\r\n\r\n[board.esp32s3.roles]\r\nled = 2\r\nbuzzer = 4\r\n");
    expect(setJit(src, true)).toBe("version = 1\r\n\r\n[board.esp32s3.roles]\r\nled = 2\r\n\r\n[runtime]\r\njit = true\r\n");
  });

  it("refuses a layout it cannot patch instead of writing something else", () => {
    const inline = "version = 1\n[board.esp32s3]\nroles = { led = 2 }\n";
    expect(() => setRole(inline, "esp32s3", "led", 3)).toThrow(PatchError);
    expect(() => setKey("version = 1\n[x\n", ["a"], "b", "1")).toThrow(PatchError);
  });

  it("quotes keys that need it", () => {
    const t = setKey("version = 1\n", ["assets"], "font.psf", '"a.psf"');
    expect(t).toBe('version = 1\n\n[assets]\n"font.psf" = "a.psf"\n');
  });
});

describe("advisory validation", () => {
  const s3 = profileByName("esp32s3")!;
  const check = (text: string, board = s3) => analyze(readManifest(parse(text)), board);
  const codes = (text: string, board = s3) => check(text, board).issues.map((i) => i.code);

  it("accepts every real manifest without errors on its boards", () => {
    for (const [name, text] of real) {
      const m = readManifest(parse(text));
      for (const b of Object.keys(m.boards)) {
        const errors = analyze(m, profileByName(b)!).issues.filter((i) => i.severity === "error");
        expect(errors, `${name} on ${b}`).toEqual([]);
      }
    }
  });

  it("finds the CLI's offline wiring mistakes", () => {
    expect(codes("version = 1\n[board.esp32s3.roles]\nx = 19\n")).toContain("reserved");
    expect(codes("version = 1\n[board.rp2350.roles]\nx = 4\n", profileByName("rp2350"))).toContain("busPin");
    expect(codes("version = 1\n[board.rp2350.roles]\na = 15\nb = 15\n", profileByName("rp2350"))).toContain("duplicatePin");
    expect(codes("version = 1\n[board.rp2350.roles]\nx = 30\n", profileByName("rp2350"))).toContain("outOfRange");
    expect(codes("version = 1\n[board.nope.roles]\nx = 2\n")).toContain("unknownBoard");
    expect(codes("version = 1\n[board.esp32s3-psram.roles]\nx = 2\n")).toContain("variantTable");
    expect(codes('version = 1\n[requirements]\npin-roles = ["LCD_CS"]\n')).toContain("badRoleName");
    expect(codes('version = 1\n[board.esp32s3.roles]\nx = "GP22"\n')).toContain("badRoleValue");
    expect(codes('version = 1\n[requirements]\npin-roles = ["led"]\n')).toContain("missingRole");
    expect(codes("version = 1\n[board.esp32s3.roles]\nx = 48\n")).toContain("busPin");
    expect(codes("version = 1\n[board.esp32s3.uart.1]\ntx = 17\nrx = 20\n")).toContain("reserved");
    expect(codes("version = 1\n[board.esp32s3.uart.1]\ntx = 11\nrx = 18\n")).toContain("uartBusPin");
    expect(codes("version = 1\n[board.esp32s3.spi.0]\nsck = 1\nmosi = 2\n")).toContain("busIncomplete");
    expect(codes("version = 1\n[board.esp32s3.spi.0]\nsck = 8\nmosi = 2\nmiso = 3\n")).toContain("busShared");
    expect(codes("version = 1\n[board.rp2040.spi.0]\nsck = 2\nmosi = 3\nmiso = 4\n", profileByName("rp2040"))).toContain("busFixed");
    expect(codes("version = 1\n[board.rp2350.spi.0]\nsck = 7\nmosi = 3\nmiso = 4\n", profileByName("rp2350"))).toContain("notRoutable");
    expect(
      codes('version = 1\n[board.esp32s3.display]\ndriver = "ili9341"\ncs = 10\ndc = 14\nrst = 15\n[board.esp32s3.roles]\nx = 10\n'),
    ).toContain("displayPin");
  });

  it("reads the variant's wiring board and colors the grid", () => {
    const psram = profileByName("esp32s3-psram")!;
    const a = check("version = 1\n[board.esp32s3.roles]\nled = 2\nbad = 19\n", psram);
    expect(a.wiring).toBe("esp32s3");
    expect(a.pins).toHaveLength(psram.gpioCount);
    expect(a.pins[2]?.state).toBe("assigned");
    expect(a.pins[19]?.state).toBe("conflict");
    expect(a.pins[20]?.state).toBe("reserved");
    expect(a.pins[12]?.state).toBe("bus");
    expect(a.pins[48]?.state).toBe("bus");
    expect(a.pins[3]?.state).toBe("free");
  });

  it("does not crash on wrong shapes", () => {
    const m = readManifest(parse('version = 1\nboard = 3\n[requirements]\npin-roles = "led"\n[runtime]\njit = "yes"\n'));
    expect(m.pinRoles).toEqual([]);
    expect(m.pinRolesMalformed).toBe(true);
    expect(analyze(m, s3).issues.map((i) => i.code)).toContain("pinRolesMalformed");
  });
});
