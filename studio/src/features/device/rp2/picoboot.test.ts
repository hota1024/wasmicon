// Tests the PICOBOOT encoding and the flash sequence against a model of the boot ROM.

import { describe, expect, it } from "vitest";
import type { FlashProgress, FlashRegion } from "../../../core/device/types";
import { Rp2FlashError } from "./errors";
import { decodeCommand, FakeBootrom } from "./fake-bootrom";
import {
  encodeCommand,
  EXCLUSIVE,
  NOT_EXCLUSIVE,
  PAGE,
  PC_EXCLUSIVE_ACCESS,
  PC_EXIT_XIP,
  PC_FLASH_ERASE,
  PC_READ,
  PC_REBOOT2,
  PC_WRITE,
  Picoboot,
  PICOBOOT_MAGIC,
  rangeArgs,
  reboot2Args,
  runFlashSequence,
  SECTOR,
  XIP_BASE,
} from "./picoboot";

function region(what: string, offset: number, sectors: number, fill: (i: number) => number): FlashRegion {
  const bytes = new Uint8Array(sectors * SECTOR);
  for (let i = 0; i < bytes.length; i++) bytes[i] = fill(i);
  return { what, offset, bytes };
}

const APP_OFFSET = 0x10_0000;
const CONFIG_OFFSET = 0x18_0000;

function appAndConfig(): FlashRegion[] {
  // The app is 1.5 sectors of data and 0xff padding, as `pack::regions` pads it.
  const app = region("app slot", APP_OFFSET, 2, (i) => (i < SECTOR + SECTOR / 2 ? (i * 7 + 3) & 0xff : 0xff));
  const config = region("config slot", CONFIG_OFFSET, 1, (i) => (i < 40 ? i + 1 : 0xff));
  return [app, config];
}

async function run(rom: FakeBootrom, regions: FlashRegion[], signal?: AbortSignal, seen: FlashProgress[] = []) {
  await runFlashSequence(new Picoboot(rom), regions, { onProgress: (p) => seen.push(p), signal });
  return seen;
}

describe("encodeCommand", () => {
  it("lays out struct picoboot_cmd in 32 little-endian bytes", () => {
    const b = encodeCommand(7, PC_WRITE, rangeArgs(0x1010_0000, 256), 256);
    expect(b.length).toBe(32);
    const c = decodeCommand(b);
    expect(c.magic).toBe(PICOBOOT_MAGIC);
    expect(Array.from(b.subarray(0, 4))).toEqual([0x0b, 0xd1, 0x1f, 0x43]);
    expect(c.token).toBe(7);
    expect(c.cmdId).toBe(0x05);
    expect(c.cmdSize).toBe(8);
    expect(b[10]).toBe(0);
    expect(b[11]).toBe(0);
    expect(c.transferLength).toBe(256);
    expect(c.addr).toBe(0x1010_0000);
    expect(c.size).toBe(256);
    expect(Array.from(b.subarray(24))).toEqual(new Array(8).fill(0));
  });

  it("encodes each command with picotool's argument size", () => {
    const sizes: Array<[number, Uint8Array, number]> = [
      [PC_EXCLUSIVE_ACCESS, Uint8Array.of(EXCLUSIVE), 1],
      [PC_EXIT_XIP, new Uint8Array(0), 0],
      [PC_FLASH_ERASE, rangeArgs(XIP_BASE, SECTOR), 8],
      [PC_READ, rangeArgs(XIP_BASE, SECTOR), 8],
      [PC_REBOOT2, reboot2Args(0, 500, 0, 0), 16],
    ];
    for (const [id, args, size] of sizes) {
      const c = decodeCommand(encodeCommand(1, id, args, 0));
      expect(c.cmdSize).toBe(size);
      expect(Array.from(c.args.subarray(size)).every((x) => x === 0)).toBe(true);
    }
    const r = decodeCommand(encodeCommand(1, PC_REBOOT2, reboot2Args(0, 500, 0, 0), 0));
    expect(Array.from(r.args)).toEqual([0, 0, 0, 0, 0xf4, 0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
  });

  it("rejects more than 16 bytes of arguments", () => {
    expect(() => encodeCommand(1, PC_WRITE, new Uint8Array(17), 0)).toThrow(RangeError);
  });
});

describe("Picoboot", () => {
  it("counts tokens up from 1", async () => {
    const rom = new FakeBootrom();
    const pb = new Picoboot(rom);
    await pb.exclusiveAccess(EXCLUSIVE);
    await pb.exitXip();
    await pb.exclusiveAccess(NOT_EXCLUSIVE);
    expect(rom.commands.map((c) => c.token)).toEqual([1, 2, 3]);
  });

  it("acks an IN command with one byte on OUT, as picotool does", async () => {
    const rom = new FakeBootrom();
    const pb = new Picoboot(rom);
    await pb.exitXip();
    const data = await pb.read(XIP_BASE, PAGE);
    expect(data.length).toBe(PAGE);
    expect(rom.outAcks).toEqual([1]);
  });

  it("un-halts only halted endpoints, then resets the interface", async () => {
    const rom = new FakeBootrom();
    rom.halted.add("out");
    await new Picoboot(rom).reset();
    expect(rom.control).toEqual(["halt?in", "halt?out", "clear:out", "reset"]);
  });

  it("reports the boot ROM's status on a stall and resets the interface", async () => {
    const rom = new FakeBootrom(64 * 1024);
    const pb = new Picoboot(rom);
    await pb.exitXip();
    const err = await pb.flashErase(XIP_BASE + 0x10_0000, SECTOR).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(Rp2FlashError);
    expect((err as Rp2FlashError).code).toBe("command-failed");
    expect((err as Rp2FlashError).message).toMatch(/FLASH_ERASE failed: INVALID_ADDRESS \(the address is outside/);
    const status = rom.control.lastIndexOf("status");
    expect(status).toBeGreaterThanOrEqual(0);
    expect(rom.control.lastIndexOf("reset")).toBeGreaterThan(status);
    // The session still works after the reset.
    await pb.exitXip();
  });
});

describe("runFlashSequence", () => {
  it("writes both regions so they read back, and reboots into the app", async () => {
    const rom = new FakeBootrom();
    const regions = appAndConfig();
    await run(rom, regions);
    for (const r of regions) {
      expect(rom.flash.subarray(r.offset, r.offset + r.bytes.length)).toEqual(r.bytes);
    }
    // Neighbouring flash is untouched.
    expect(rom.flash[APP_OFFSET - 1]).toBe(0x5a);
    expect(rom.flash[APP_OFFSET + 2 * SECTOR]).toBe(0x5a);
    expect(rom.rebooted).toEqual({ flags: 0, delayMs: 500 });
    expect(rom.exclusive).toBe(NOT_EXCLUSIVE);
  });

  it("runs reset, exclusive access, EXIT_XIP, erase, write, read, then gives access back before REBOOT2", async () => {
    const rom = new FakeBootrom();
    await run(rom, appAndConfig());
    expect(rom.control.at(-1)).toBe("reset");
    const ids = rom.commands.map((c) => c.cmdId);
    const firstWrite = ids.indexOf(PC_WRITE);
    const lastErase = ids.lastIndexOf(PC_FLASH_ERASE);
    const firstRead = ids.indexOf(PC_READ);
    const lastWrite = ids.lastIndexOf(PC_WRITE);
    expect(ids.slice(0, 2)).toEqual([PC_EXCLUSIVE_ACCESS, PC_EXIT_XIP]);
    expect(rom.commands[0]!.args[0]).toBe(EXCLUSIVE);
    expect(lastErase).toBeLessThan(firstWrite);
    expect(lastWrite).toBeLessThan(firstRead);
    expect(ids.slice(-2)).toEqual([PC_EXCLUSIVE_ACCESS, PC_REBOOT2]);
    expect(rom.commands.at(-2)!.args[0]).toBe(NOT_EXCLUSIVE);
  });

  it("erases whole sectors and writes whole pages at XIP_BASE + offset", async () => {
    const rom = new FakeBootrom();
    await run(rom, appAndConfig());
    const erases = rom.of(PC_FLASH_ERASE).map((c) => [c.addr, c.size]);
    expect(erases).toEqual([
      [XIP_BASE + APP_OFFSET, SECTOR],
      [XIP_BASE + APP_OFFSET + SECTOR, SECTOR],
      [XIP_BASE + CONFIG_OFFSET, SECTOR],
    ]);
    const writes = rom.of(PC_WRITE);
    for (const w of writes) {
      expect(w.size).toBe(PAGE);
      expect(w.transferLength).toBe(PAGE);
      expect(w.addr % PAGE).toBe(0);
    }
    // 16 pages of the first sector, 8 of the half-filled second, 1 of the config.
    expect(writes.length).toBe(16 + 8 + 1);
    expect(writes[0]!.addr).toBe(XIP_BASE + APP_OFFSET);
    expect(writes.at(-1)!.addr).toBe(XIP_BASE + CONFIG_OFFSET);
    const reads = rom.of(PC_READ).map((c) => [c.addr, c.size]);
    expect(reads).toEqual([
      [XIP_BASE + APP_OFFSET, SECTOR],
      [XIP_BASE + APP_OFFSET + SECTOR, SECTOR],
      [XIP_BASE + CONFIG_OFFSET, SECTOR],
    ]);
  });

  it("reports monotonic progress per stage across both regions", async () => {
    const seen = await run(new FakeBootrom(), appAndConfig());
    const order = ["connect", "erase", "write", "verify", "reset", "done"];
    let last = -1;
    let lastFraction = 0;
    for (const p of seen) {
      const i = order.indexOf(p.stage);
      expect(i).toBeGreaterThanOrEqual(last);
      if (i > last) lastFraction = 0;
      expect(p.fraction).toBeGreaterThanOrEqual(lastFraction);
      expect(p.fraction).toBeLessThanOrEqual(1);
      last = i;
      lastFraction = p.fraction;
    }
    expect(seen.some((p) => p.message === "write config slot")).toBe(true);
    expect(seen.at(-1)!.stage).toBe("done");
  });

  it("fails the verify when the flash does not read back as written", async () => {
    const rom = new FakeBootrom();
    rom.corruptRead = (addr, data) => {
      if (addr === XIP_BASE + CONFIG_OFFSET) data[5] = data[5]! ^ 0x10;
    };
    const err = await run(rom, appAndConfig()).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(Rp2FlashError);
    expect((err as Rp2FlashError).code).toBe("verify-mismatch");
    expect((err as Rp2FlashError).message).toContain("config slot");
    expect((err as Rp2FlashError).message).toContain("0x180005");
    expect(rom.rebooted).toBeNull();
  });

  it("stops between pages when aborted", async () => {
    const rom = new FakeBootrom();
    const ctl = new AbortController();
    let writes = 0;
    const onProgress = (p: FlashProgress) => {
      if (p.stage === "write" && ++writes === 4) ctl.abort();
    };
    const err = await runFlashSequence(new Picoboot(rom), appAndConfig(), { onProgress, signal: ctl.signal }).catch(
      (e: unknown) => e,
    );
    expect(err).toBeInstanceOf(DOMException);
    expect((err as DOMException).name).toBe("AbortError");
    expect(rom.of(PC_WRITE).length).toBe(3);
    expect(rom.of(PC_READ).length).toBe(0);
    expect(rom.rebooted).toBeNull();
  });

  it("does not start when the signal is already aborted", async () => {
    const rom = new FakeBootrom();
    const ctl = new AbortController();
    ctl.abort();
    await expect(run(rom, appAndConfig(), ctl.signal)).rejects.toMatchObject({ name: "AbortError" });
    expect(rom.commands.length).toBe(0);
  });

  it("rejects regions that are not whole sectors, overlap or leave the flash window", async () => {
    const cases: FlashRegion[][] = [
      [{ what: "app slot", offset: 0x10_0100, bytes: new Uint8Array(SECTOR) }],
      [{ what: "app slot", offset: 0x10_0000, bytes: new Uint8Array(100) }],
      [{ what: "app slot", offset: 0x10_0000, bytes: new Uint8Array(0) }],
      [{ what: "app slot", offset: 0x0100_0000, bytes: new Uint8Array(SECTOR) }],
      [region("app slot", 0x10_0000, 2, () => 0), region("config slot", 0x10_1000, 1, () => 0)],
      [],
    ];
    for (const regions of cases) {
      const rom = new FakeBootrom();
      const err = await run(rom, regions).catch((e: unknown) => e);
      expect((err as Rp2FlashError).code).toBe("bad-request");
      expect(rom.commands.length).toBe(0);
    }
  });

  it("surfaces INVALID_ADDRESS for a region past the board's flash", async () => {
    const rom = new FakeBootrom(1024 * 1024);
    const err = await run(rom, [region("app slot", 0x10_0000, 1, () => 1)]).catch((e: unknown) => e);
    expect((err as Rp2FlashError).code).toBe("command-failed");
    expect((err as Rp2FlashError).message).toContain("INVALID_ADDRESS");
  });
});
