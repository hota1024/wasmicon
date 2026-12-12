// Tests of the ESP flasher against a fake esptool-js: order of writes, resets, chip check, error mapping.

import { createHash } from "node:crypto";
import { describe, expect, it } from "vitest";
import type { FlashOptions } from "esptool-js";
import type { FlashProgress, FlashRegion, FlashRequest } from "../../../core/device/types";
import type { WebSerialPort } from "../../terminal/serial";
import { DeviceError } from "../errors";
import { EspFlasher, type Esptool, type LoaderLike, type TransportLike, checkRegions, connectError, normalizeChip } from ".";
import { md5Hex } from "./md5";
import { ESPRESSIF_VID, type PortLease, choosePort, requestError } from "./port";

const SECTOR = 4096;

function region(what: string, offset: number, sectors: number, fill: number): FlashRegion {
  return { what, offset, bytes: new Uint8Array(sectors * SECTOR).fill(fill) };
}

const app = region("app slot", 0x110000, 2, 0xaa);
const config = region("config slot", 0x210000, 1, 0xbb);

interface Fake {
  esptool: Esptool;
  events: string[];
  writes: Array<{ address: number; data: Uint8Array; md5: string | undefined }>;
}

/** A fake esptool-js that records what the flasher asks of it. */
function fakeEsptool(
  opts: { chip?: string; failMain?: unknown; failWriteAt?: number; flashLog2?: number; revision?: number } = {},
): Fake {
  const events: string[] = [];
  const writes: Fake["writes"] = [];
  const transport: TransportLike = {
    setRTS: async (v) => void events.push(`rts=${v}`),
    setDTR: async (v) => void events.push(`dtr=${v}`),
    disconnect: async () => void events.push("disconnect"),
  };
  const loader: LoaderLike = {
    chip: {
      CHIP_NAME: opts.chip ?? "ESP32-S3",
      ...(opts.revision !== undefined ? { getChipRevision: async () => opts.revision as number } : {}),
    },
    readFlashId: async () => {
      events.push("flash id");
      return ((opts.flashLog2 ?? 23) << 16) | 0x40ef;
    },
    main: async () => {
      events.push("main");
      if (opts.failMain) throw opts.failMain;
      return "ESP32-S3 (QFN56) (revision v0.2)";
    },
    writeFlash: async (o: FlashOptions) => {
      const file = o.fileArray[0];
      if (!file) throw new Error("no file");
      events.push(`write ${file.address.toString(16)}`);
      expect(o.flashMode).toBe("keep");
      expect(o.flashFreq).toBe("keep");
      expect(o.flashSize).toBe("keep");
      expect(o.eraseAll).toBe(false);
      o.reportProgress?.(0, 0, 100);
      if (opts.failWriteAt === writes.length) throw new Error("timed out waiting for packet");
      o.reportProgress?.(0, 50, 100);
      o.reportProgress?.(0, 100, 100);
      writes.push({ address: file.address, data: file.data, md5: o.calculateMD5Hash?.(file.data) });
    },
  };
  return {
    events,
    writes,
    esptool: {
      newTransport: () => transport,
      newLoader: () => loader,
    },
  };
}

function fakeLease(events: string[]): PortLease {
  const port = {} as WebSerialPort;
  return {
    take: async () => {
      events.push("take");
      return port;
    },
    give: async () => void events.push("give"),
  };
}

async function run(
  fake: Fake,
  regions: FlashRegion[] = [app, config],
  board = "esp32s3",
  firmware?: FlashRequest["firmware"],
) {
  const progress: FlashProgress[] = [];
  const flasher = new EspFlasher(fakeLease(fake.events), async () => fake.esptool);
  const result = await flasher.flash({ board, regions, ...(firmware ? { firmware } : {}) }, (p) => progress.push(p)).then(
    () => null,
    (e: unknown) => e,
  );
  return { progress, error: result };
}

describe("EspFlasher", () => {
  it("writes the regions in order, verifies each, then resets once and gives the port back", async () => {
    const fake = fakeEsptool();
    const { progress, error } = await run(fake);
    expect(error).toBeNull();
    expect(fake.events).toEqual([
      "take",
      "main",
      "write 110000",
      "write 210000",
      "dtr=false",
      "rts=true",
      "rts=false",
      "disconnect",
      "give",
    ]);
    expect(fake.writes.map((w) => w.md5)).toEqual([md5Hex(app.bytes), md5Hex(config.bytes)]);
    expect(progress.at(-1)?.stage).toBe("done");
  });

  it("reports progress that never moves back", async () => {
    const order = ["pack", "connect", "erase", "write", "verify", "reset", "done"];
    const { progress } = await run(fakeEsptool());
    const values = progress.map((p) => order.indexOf(p.stage) + Math.min(p.fraction, 1));
    for (let i = 1; i < values.length; i++) expect(values[i]).toBeGreaterThanOrEqual(values[i - 1] as number);
  });

  it("refuses another chip, writes nothing and restarts the board's app", async () => {
    const fake = fakeEsptool({ chip: "ESP32-C5" });
    const { error } = await run(fake);
    expect(error).toBeInstanceOf(DeviceError);
    expect((error as DeviceError).key).toBe("chipMismatch");
    expect((error as DeviceError).params).toMatchObject({ detected: "ESP32-C5", expected: "esp32s3" });
    expect(fake.writes).toHaveLength(0);
    expect(fake.events).toContain("rts=true");
    expect(fake.events.slice(-2)).toEqual(["disconnect", "give"]);
  });

  it("does not reset after the app slot is written but the config slot fails", async () => {
    const fake = fakeEsptool({ failWriteAt: 1 });
    const { error } = await run(fake);
    expect((error as DeviceError).key).toBe("partialLater");
    expect((error as DeviceError).params).toMatchObject({ what: "config slot", previous: "app slot" });
    expect(fake.events).not.toContain("rts=true");
    expect(fake.events.slice(-2)).toEqual(["disconnect", "give"]);
  });

  it("does not reset when the app slot write fails partway", async () => {
    const fake = fakeEsptool({ failWriteAt: 0 });
    const { error } = await run(fake);
    expect((error as DeviceError).key).toBe("partialFirst");
    expect(fake.events).not.toContain("write 210000");
    expect(fake.events).not.toContain("rts=true");
  });

  it("maps a port held by another program", async () => {
    const fake = fakeEsptool({ failMain: new DOMException("Failed to open serial port.", "NetworkError") });
    const { error } = await run(fake);
    expect((error as DeviceError).key).toBe("portBusy");
    expect(fake.events.slice(-2)).toEqual(["disconnect", "give"]);
  });

  it("stops before taking the port when cancelled first", async () => {
    const fake = fakeEsptool();
    const controller = new AbortController();
    controller.abort();
    const flasher = new EspFlasher(fakeLease(fake.events), async () => fake.esptool);
    await expect(flasher.flash({ board: "esp32s3", regions: [app] }, () => {}, controller.signal)).rejects.toMatchObject({
      name: "AbortError",
    });
    expect(fake.events).toEqual([]);
  });

  it("refuses a board that is not flashed with espflash", async () => {
    const { error } = await run(fakeEsptool(), [app], "rp2350");
    expect((error as DeviceError).key).toBe("notEsp");
  });
});

const sector = (what: string, offset: number, sectors = 1): FlashRegion => ({
  what,
  offset,
  bytes: new Uint8Array(sectors * 4096).fill(0x5a),
});
const fwSet = [sector("bootloader", 0x0, 6), sector("partition-table", 0x8000), sector("app", 0x10000, 60)];
const fw = (flashSize: number | null, revision = { min: 0, max: 99 }) => ({
  version: "0.1.0/esp32s3/notrace",
  bytes: new Uint8Array(0),
  esp: { flashSize, revision },
});

describe("EspFlasher with a firmware set", () => {
  it("checks the flash size, writes the three files in order and resets once", async () => {
    const fake = fakeEsptool({ flashLog2: 24 });
    const { error } = await run(fake, fwSet, "esp32s3", fw(8 << 20));
    expect(error).toBeNull();
    expect(fake.events).toEqual(["take", "main", "flash id", "write 0", "write 8000", "write 10000", "dtr=false", "rts=true", "rts=false", "disconnect", "give"]);
  });

  it("refuses a set that reaches the app slot or covers 0x9000..0x10000 before taking the port", async () => {
    for (const regions of [[...fwSet, sector("app", 0xff000, 2)], [sector("bootloader", 0x0, 6), sector("nvs", 0x9000)]]) {
      const fake = fakeEsptool();
      const { error } = await run(fake, regions, "esp32s3", fw(null));
      expect((error as DeviceError).key).toBe("regions");
      expect(fake.events).toEqual([]);
    }
  });

  it("refuses a chip with less flash than the bootloader declares, writes nothing and restarts the app", async () => {
    const fake = fakeEsptool({ flashLog2: 22 });
    const { error } = await run(fake, fwSet, "esp32s3", fw(8 << 20));
    expect((error as DeviceError).key).toBe("flashTooSmall");
    expect(fake.writes).toEqual([]);
    expect(fake.events).toContain("rts=true");
  });

  it("refuses an ESP32-P4 revision outside the image's range", async () => {
    const fake = fakeEsptool({ chip: "ESP32-P4", revision: 300 });
    const { error } = await run(fake, fwSet, "esp32p4", fw(null, { min: 100, max: 199 }));
    expect((error as DeviceError).key).toBe("chipRevision");
    expect(fake.writes).toEqual([]);
  });

  it("says the board has no complete firmware when a write fails part way", async () => {
    const fake = fakeEsptool({ failWriteAt: 1 });
    const { error } = await run(fake, fwSet, "esp32s3", fw(null));
    expect((error as DeviceError).key).toBe("firmwarePartial");
    expect((error as DeviceError).params.what).toBe("partition-table");
  });
});

describe("checkRegions", () => {
  it("accepts whole sectors that do not overlap", () => {
    expect(checkRegions([app, config])).toBeNull();
  });
  it("refuses an empty plan, a partial sector, a misaligned offset and an overlap", () => {
    expect(checkRegions([])).not.toBeNull();
    expect(checkRegions([{ what: "app slot", offset: 0, bytes: new Uint8Array(100) }])).toMatch(/sectors/);
    expect(checkRegions([{ ...app, offset: 0x110001 }])).toMatch(/sector/);
    expect(checkRegions([app, { ...config, offset: 0x111000 }])).toMatch(/overlaps/);
  });
});

describe("normalizeChip", () => {
  it("matches esptool-js names with profile names", () => {
    expect(normalizeChip("ESP32-S3")).toBe("esp32s3");
    expect(normalizeChip("ESP32-C5")).toBe("esp32c5");
    expect(normalizeChip("ESP32-P4")).toBe("esp32p4");
    expect(normalizeChip("ESP32-S31")).not.toBe("esp32s3");
  });
});

describe("connectError", () => {
  it("tells a busy port, a port open in the Studio, and an unreachable loader apart", () => {
    expect(connectError(new DOMException("x", "NetworkError")).key).toBe("portBusy");
    expect(connectError(new DOMException("x", "InvalidStateError")).key).toBe("portOpen");
    expect(connectError(new Error("Failed to connect with the device")).key).toBe("noLoader");
    expect(connectError(new Error("other")).key).toBe("connect");
  });
});

describe("choosePort", () => {
  const port = (vid?: number) => ({ getInfo: () => ({ usbVendorId: vid }) });
  const esp = port(ESPRESSIF_VID);
  const esp2 = port(ESPRESSIF_VID);
  const bridge = port(0x1a86);

  it("prefers the Console's port", () => {
    expect(choosePort(true, [esp], [])).toEqual({ kind: "console" });
  });
  it("takes the only granted Espressif port", () => {
    expect(choosePort(false, [bridge, esp], [])).toEqual({ kind: "granted", port: esp });
  });
  it("skips a port another line holds", () => {
    expect(choosePort(false, [esp, esp2], [esp2])).toEqual({ kind: "granted", port: esp });
  });
  it("asks when there is no Espressif port, or several", () => {
    expect(choosePort(false, [bridge], [])).toEqual({ kind: "request" });
    expect(choosePort(false, [esp, esp2], [])).toEqual({ kind: "request" });
    expect(choosePort(false, [], [])).toEqual({ kind: "request" });
  });
});

describe("requestError", () => {
  it("maps a closed chooser and a missing click", () => {
    expect(requestError(new DOMException("x", "NotFoundError")).key).toBe("noPortSelected");
    expect(requestError(new DOMException("x", "SecurityError")).key).toBe("needGesture");
  });
});

describe("md5Hex", () => {
  it("matches node's MD5", () => {
    for (const n of [0, 1, 55, 56, 63, 64, 65, 4096, 100_000]) {
      const data = new Uint8Array(n).map((_, i) => (i * 31 + 7) & 0xff);
      expect(md5Hex(data)).toBe(createHash("md5").update(data).digest("hex"));
    }
  });
});
