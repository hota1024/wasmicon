import { createHash } from "node:crypto";
import { describe, expect, it } from "vitest";
import { profileByName } from "../boards";
import { CHIP_ID, EspSetError, appBuildId, checkEspSet, espSetRegions, headerFlashSize, readEspSet } from "./esp-set";

const sha = (b: Uint8Array) => createHash("sha256").update(b).digest("hex");
const enc = new TextEncoder();

/** An ESP app image with an app descriptor naming `id` (`<version>/<profile>/<variant>`). */
function appImage(id: string, chip = CHIP_ID.esp32s3!, len = 0x3001): Uint8Array {
  const b = new Uint8Array(len).fill(0x33);
  b[0] = 0xe9;
  b[12] = chip & 0xff;
  b[13] = chip >> 8;
  b[15] = 0;
  b[16] = 0;
  b[17] = 99;
  b[18] = 0;
  b.set([0x32, 0x54, 0xcd, 0xab], 0x20);
  const [version, ...rest] = id.split("/");
  b.fill(0, 0x30, 0x70);
  b.set(enc.encode(version), 0x30);
  b.set(enc.encode(rest.join("/")), 0x50);
  return b;
}

function bootloader(sizeNibble = 3): Uint8Array {
  const b = new Uint8Array(0x6000).fill(0x11);
  b[0] = 0xe9;
  b[3] = (sizeNibble << 4) | 0x0f;
  return b;
}

const ID = "0.1.0/esp32s3/notrace";
const stem = "wasmicon-esp32s3-notrace-0.1.0";

function release(over: { app?: Uint8Array; boot?: Uint8Array; tableAt?: number; profile?: string; format?: number } = {}) {
  const boot = over.boot ?? bootloader();
  const table = new Uint8Array(0x1000).fill(0x22);
  const app = over.app ?? appImage(ID);
  const files = [
    { what: "bootloader", offset: 0, name: `${stem}.bootloader.bin`, bytes: boot },
    { what: "partition-table", offset: over.tableAt ?? 0x8000, name: `${stem}.partition-table.bin`, bytes: table },
    { what: "app", offset: 0x10000, name: `${stem}.app.bin`, bytes: app },
  ];
  const flash = files
    .map((f) => `[[build.entry.flash]]\nwhat = "${f.what}"\noffset = ${f.offset}\nfile = "${f.name}"\nsha256 = "${sha(f.bytes)}"\nsize = ${f.bytes.length}\n`)
    .join("\n");
  const manifest = `format = ${over.format ?? 2}
version = "0.1.0"

[[build]]
[build.entry]
id = "${over.profile ? `0.1.0/${over.profile}/notrace` : ID}"
profile = "${over.profile ?? "esp32s3"}"
variant = "notrace"
file = "${stem}.elf"
sha256 = "00"
size = 1
git = "v0.1.0"

${flash}
[build.facts]
abi = "wasmicon:hal@0.1.0"
`;
  return [{ name: "manifest.toml", bytes: enc.encode(manifest) }, ...files.map((f) => ({ name: f.name, bytes: f.bytes }))];
}

const s3 = profileByName("esp32s3")!;

describe("readEspSet", () => {
  it("reads the build, its files in offset order and what the images declare", async () => {
    const set = await readEspSet(release(), "esp32s3");
    expect(set.id).toBe(ID);
    expect(set.embeddedId).toBe(ID);
    expect(set.files.map((f) => [f.what, f.offset])).toEqual([
      ["bootloader", 0],
      ["partition-table", 0x8000],
      ["app", 0x10000],
    ]);
    expect(set.flashSize).toBe(8 << 20);
    expect(set.revision).toEqual({ min: 0, max: 99 });
    expect(checkEspSet(set, s3)).toEqual([]);
  });

  it("pads each region to whole sectors with 0xff", async () => {
    const regions = espSetRegions(await readEspSet(release(), "esp32s3"));
    const app = regions[2]!;
    expect(app.bytes.length).toBe(0x4000);
    expect(app.bytes[0x3001]).toBe(0xff);
    expect(app.bytes[0x3000]).toBe(0x33);
  });

  it("refuses a file that is not the one the manifest lists", async () => {
    const files = release();
    files[3] = { name: files[3]!.name, bytes: appImage("0.1.0/esp32s3/trace") };
    await expect(readEspSet(files, "esp32s3")).rejects.toMatchObject({ code: "mismatch" });
  });

  it("asks for the manifest, a missing file, and refuses a newer format", async () => {
    const files = release();
    await expect(readEspSet(files.slice(1), "esp32s3")).rejects.toBeInstanceOf(EspSetError);
    await expect(readEspSet(files.slice(0, 3), "esp32s3")).rejects.toMatchObject({ code: "missing" });
    await expect(readEspSet(release({ format: 3 }), "esp32s3")).rejects.toMatchObject({ code: "newerManifest" });
  });
});

describe("checkEspSet", () => {
  it("names another board, another chip and an ID the app does not carry", async () => {
    const set = await readEspSet(release({ profile: "esp32c5", app: appImage("0.1.0/esp32s3/trace", CHIP_ID.esp32c5) }), "esp32c5");
    expect(checkEspSet(set, s3).map((p) => p.code)).toEqual(["otherBoard", "otherChip", "idMismatch"]);
  });

  it("refuses a file reaching the app slot or the kept sectors", async () => {
    const big = await readEspSet(release({ app: appImage(ID, CHIP_ID.esp32s3, 0xf_0001) }), "esp32s3");
    expect(checkEspSet(big, s3).map((p) => p.code)).toEqual(["overlapsSlot"]);
    const kept = await readEspSet(release({ tableAt: 0x9000 }), "esp32s3");
    expect(checkEspSet(kept, s3).map((p) => p.code)).toEqual(["overlapsKept"]);
  });
});

describe("image headers", () => {
  it("read the flash size and the build ID", () => {
    expect(headerFlashSize(bootloader(4))).toBe(16 << 20);
    expect(appBuildId(appImage("0.2.0+dev/esp32c5/trace+jit"))).toBe("0.2.0+dev/esp32c5/trace+jit");
    expect(appBuildId(new Uint8Array(0x100))).toBeNull();
  });
});
