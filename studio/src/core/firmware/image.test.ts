// Tests that firmware files read into the flash bytes picotool would write, with the build ID, and that unsafe images are refused.

import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { profileByName } from "../boards";
import { FirmwareError, UF2_FAMILY, XIP_BASE, checkFirmware, firmwareRegions, readFirmware } from "./image";

const rp2350 = profileByName("rp2350")!;

/** A minimal ELF32 with the given PT_LOAD segments (paddr, data). */
function elf(segments: Array<{ paddr: number; data: Uint8Array; memsz?: number }>, machine = 40): Uint8Array {
  const phoff = 52;
  const dataStart = phoff + segments.length * 32;
  const total = dataStart + segments.reduce((n, s) => n + s.data.length, 0);
  const out = new Uint8Array(total);
  const v = new DataView(out.buffer);
  v.setUint32(0, 0x464c457f, true);
  out[4] = 1;
  out[5] = 1;
  out[6] = 1;
  v.setUint16(16, 2, true);
  v.setUint16(18, machine, true);
  v.setUint32(28, phoff, true);
  v.setUint16(40, 52, true);
  v.setUint16(42, 32, true);
  v.setUint16(44, segments.length, true);
  let off = dataStart;
  segments.forEach((s, i) => {
    const h = phoff + i * 32;
    v.setUint32(h, 1, true);
    v.setUint32(h + 4, off, true);
    v.setUint32(h + 8, s.paddr, true);
    v.setUint32(h + 12, s.paddr, true);
    v.setUint32(h + 16, s.data.length, true);
    v.setUint32(h + 20, s.memsz ?? s.data.length, true);
    out.set(s.data, off);
    off += s.data.length;
  });
  return out;
}

/** A UF2 of 256-byte blocks for `data` at `addr`, plus optional extra blocks. */
function uf2(addr: number, data: Uint8Array, family: number = UF2_FAMILY.rp2350ArmS, extra: Array<{ addr: number; family: number }> = []): Uint8Array {
  const blocks: Array<{ addr: number; data: Uint8Array; family: number }> = [];
  for (let o = 0; o < data.length; o += 256) blocks.push({ addr: addr + o, data: data.subarray(o, o + 256), family });
  for (const e of extra) blocks.push({ addr: e.addr, data: new Uint8Array(256), family: e.family });
  const out = new Uint8Array(blocks.length * 512);
  const v = new DataView(out.buffer);
  blocks.forEach((b, i) => {
    const o = i * 512;
    v.setUint32(o, 0x0a324655, true);
    v.setUint32(o + 4, 0x9e5d5157, true);
    v.setUint32(o + 8, 0x2000, true);
    v.setUint32(o + 12, b.addr, true);
    v.setUint32(o + 16, b.data.length, true);
    v.setUint32(o + 20, i, true);
    v.setUint32(o + 24, blocks.length, true);
    v.setUint32(o + 28, b.family, true);
    out.set(b.data, o + 32);
    v.setUint32(o + 508, 0x0ab16f30, true);
  });
  return out;
}

const bytes = (n: number, fill: number) => new Uint8Array(n).fill(fill);

/** An image whose binary info names `id` and `build`, as the RP2350 port lays it out. */
function withBinaryInfo(id: string, build: string): Uint8Array {
  const img = new Uint8Array(0x400).fill(0);
  const v = new DataView(img.buffer);
  const a = (off: number) => XIP_BASE + off;
  // Header at 0x100: markers, entries 0x200..0x208, mapping table at 0x300 (empty).
  v.setUint32(0x100, 0x7188ebf2, true);
  v.setUint32(0x104, a(0x200), true);
  v.setUint32(0x108, a(0x208), true);
  v.setUint32(0x10c, a(0x300), true);
  v.setUint32(0x110, 0xe71aa390, true);
  v.setUint32(0x200, a(0x220), true);
  v.setUint32(0x204, a(0x230), true);
  const entry = (at: number, idNum: number, str: number) => {
    v.setUint16(at, 6, true);
    v.setUint16(at + 2, 0x5052, true);
    v.setUint32(at + 4, idNum, true);
    v.setUint32(at + 8, a(str), true);
  };
  entry(0x220, 0x02031c86, 0x340);
  entry(0x230, 0x11a9bc3a, 0x380);
  img.set(new TextEncoder().encode(`${id}\0`), 0x340);
  img.set(new TextEncoder().encode(`${build}\0`), 0x380);
  return img;
}

describe("readFirmware", () => {
  it("reads an ELF's flash segments, skipping .bss", () => {
    const f = readFirmware(
      elf([
        { paddr: XIP_BASE, data: bytes(100, 1) },
        { paddr: XIP_BASE + 100, data: bytes(20, 2) },
        { paddr: XIP_BASE + 0x2000, data: new Uint8Array(0), memsz: 64 },
      ]),
    );
    expect(f.format).toBe("elf");
    expect(f.chunks).toHaveLength(1);
    expect(f.start).toBe(0);
    expect(f.end).toBe(120);
    expect(f.size).toBe(120);
  });

  it("refuses an ELF that loads into RAM", () => {
    expect(() => readFirmware(elf([{ paddr: 0x2000_0000, data: bytes(16, 1) }]))).toThrowError(
      expect.objectContaining({ code: "ramImage" }) as unknown as Error,
    );
  });

  it("reads a UF2 and drops the RP2350-E10 workaround block", () => {
    const f = readFirmware(uf2(XIP_BASE, bytes(1024, 7), UF2_FAMILY.rp2350ArmS, [{ addr: 0x10ffff00, family: UF2_FAMILY.absolute }]));
    expect(f.format).toBe("uf2");
    expect(f.end).toBe(1024);
    expect(f.family).toBe(UF2_FAMILY.rp2350ArmS);
  });

  it("refuses an RP2040 UF2 and a file that is neither", () => {
    expect(() => readFirmware(uf2(XIP_BASE, bytes(256, 1), UF2_FAMILY.rp2040))).toThrow(FirmwareError);
    expect(() => readFirmware(new Uint8Array(600))).toThrow(/not an ELF or UF2/);
  });

  it("reads the build ID and name from the binary info", () => {
    const f = readFirmware(elf([{ paddr: XIP_BASE, data: withBinaryInfo("rp2350/notrace", "0.1.0+dev") }]));
    expect(f.id).toBe("rp2350/notrace");
    expect(f.build).toBe("0.1.0+dev");
  });
});

describe("checkFirmware", () => {
  it("accepts an RP2350 build that ends below the app slot", () => {
    const f = readFirmware(elf([{ paddr: XIP_BASE, data: withBinaryInfo("rp2350/trace+jit", "0.1.0") }]));
    expect(checkFirmware(f, rp2350)).toEqual([]);
  });

  it("refuses an image that reaches the app slot, one for another board, and one with no ID", () => {
    const slot = rp2350.appSlotOffset!;
    const big = readFirmware(elf([{ paddr: XIP_BASE, data: withBinaryInfo("rp2350/notrace", "0.1.0") }, { paddr: XIP_BASE + slot - 16, data: bytes(32, 1) }]));
    expect(checkFirmware(big, rp2350).map((p) => p.code)).toEqual(["overlapsSlot"]);
    const other = readFirmware(elf([{ paddr: XIP_BASE, data: withBinaryInfo("rp2040/notrace", "0.1.0") }]));
    expect(checkFirmware(other, rp2350).map((p) => p.code)).toEqual(["otherBoard"]);
    const bare = readFirmware(elf([{ paddr: XIP_BASE, data: bytes(64, 1) }]));
    expect(checkFirmware(bare, rp2350).map((p) => p.code)).toEqual(["noId"]);
  });
});

describe("firmwareRegions", () => {
  it("writes only the sectors the image touches, padded with 0xff", () => {
    const f = readFirmware(
      elf([
        { paddr: XIP_BASE + 10, data: bytes(100, 1) },
        { paddr: XIP_BASE + 0x1800, data: bytes(16, 2) },
        { paddr: XIP_BASE + 0x9000, data: bytes(8, 3) },
      ]),
    );
    const r = firmwareRegions(f);
    expect(r.map((x) => [x.offset, x.bytes.length])).toEqual([
      [0, 0x2000],
      [0x9000, 0x1000],
    ]);
    expect(r[0]!.bytes[0]).toBe(0xff);
    expect(r[0]!.bytes[10]).toBe(1);
    expect(r[0]!.bytes[0x1800]).toBe(2);
    expect(r[1]!.bytes[0]).toBe(3);
    expect(r[1]!.bytes[8]).toBe(0xff);
  });
});

// The real RP2350 firmware, when it has been built, against picotool's own reading of it.
const elfPath = fileURLToPath(new URL("../../../../ports/rp2350/target/thumbv8m.main-none-eabihf/release/wasmicon-rp2350", import.meta.url));
const hasPicotool = (() => {
  try {
    execFileSync("picotool", ["version"], { stdio: "ignore" });
    return true;
  } catch {
    return false;
  }
})();

describe.skipIf(!existsSync(elfPath) || !hasPicotool)("the built RP2350 firmware", () => {
  it("names the same build as `picotool info` and writes the same bytes as its UF2", () => {
    const dir = mkdtempSync(join(tmpdir(), "studio-fw-"));
    try {
      const elfFile = join(dir, "fw.elf");
      execFileSync("cp", [elfPath, elfFile]);
      const info = execFileSync("picotool", ["info", elfFile], { encoding: "utf8" });
      const fromElf = readFirmware(readFileSync(elfFile));
      expect(fromElf.id).not.toBeNull();
      expect(info).toMatch(new RegExp(`name:\\s+${fromElf.id!.replace(/[+.]/g, "\\$&")}\\s`));
      expect(info).toMatch(new RegExp(`version:\\s+${fromElf.build!.replace(/[+.]/g, "\\$&")}\\s`));
      expect(checkFirmware(fromElf, rp2350)).toEqual([]);

      execFileSync("picotool", ["uf2", "convert", elfFile, join(dir, "fw.uf2")], { stdio: "ignore" });
      const fromUf2 = readFirmware(readFileSync(join(dir, "fw.uf2")));
      expect(fromUf2.id).toBe(fromElf.id);
      const a = firmwareRegions(fromElf);
      const b = firmwareRegions(fromUf2);
      expect(b.map((r) => [r.offset, r.bytes.length])).toEqual(a.map((r) => [r.offset, r.bytes.length]));
      // picotool pads the UF2's last block with zeros, where the ELF has nothing: compare the image's own bytes.
      for (const c of fromElf.chunks) {
        const r = b.find((x) => x.offset <= c.offset && c.offset + c.bytes.length <= x.offset + x.bytes.length)!;
        expect(Buffer.from(r.bytes.subarray(c.offset - r.offset, c.offset - r.offset + c.bytes.length)).equals(Buffer.from(c.bytes))).toBe(true);
      }
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
