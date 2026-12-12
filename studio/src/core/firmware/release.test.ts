// Tests reading the served releases (index, manifest, files) and preparing a build, against a fake fetch and, when present, a real release laid out in public/firmware.

import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { profileByName } from "../boards";
import { CHIP_ID } from "./esp-set";
import {
  type Fetch,
  ReleaseError,
  buildFiles,
  fetchFile,
  loadIndex,
  loadRelease,
  parseManifest,
  prepareBuild,
} from "./release";

const sha = (b: Uint8Array) => createHash("sha256").update(b).digest("hex");
const enc = new TextEncoder();
const BASE = "/fw/";

/** A fake static host: path -> body, served as the given content type; anything else is 404. */
function host(files: Record<string, { body: Uint8Array | string; type?: string }>): Fetch {
  return async (url) => {
    const f = files[url];
    if (!f) return new Response("not found", { status: 404 });
    return new Response(typeof f.body === "string" ? f.body : (f.body as Uint8Array<ArrayBuffer>), {
      headers: { "content-type": f.type ?? "application/octet-stream" },
    });
  };
}

/** An ESP app image whose app descriptor names `id`. */
function appImage(id: string): Uint8Array {
  const b = new Uint8Array(0x3001).fill(0x33);
  b[0] = 0xe9;
  b[12] = CHIP_ID.esp32s3!;
  b[13] = 0;
  // Chip revisions 0.0 to 0.99.
  b.set([0, 0, 99, 0], 15);
  b.set([0x32, 0x54, 0xcd, 0xab], 0x20);
  const [version, ...rest] = id.split("/");
  b.fill(0, 0x30, 0x70);
  b.set(enc.encode(version), 0x30);
  b.set(enc.encode(rest.join("/")), 0x50);
  return b;
}

const ID = "0.2.0/esp32s3/notrace";
const stem = "wasmicon-esp32s3-notrace-0.2.0";

function espRelease(over: { format?: number; id?: string; file?: string } = {}) {
  const boot = new Uint8Array(0x6000).fill(0x11);
  boot[0] = 0xe9;
  boot[3] = 0x3f;
  const files = [
    { what: "bootloader", offset: 0, name: `${stem}.bootloader.bin`, bytes: boot },
    { what: "partition-table", offset: 0x8000, name: `${stem}.partition-table.bin`, bytes: new Uint8Array(0x1000).fill(0x22) },
    { what: "app", offset: 0x10000, name: `${stem}.app.bin`, bytes: appImage(ID) },
  ];
  const flash = files
    .map((f) => `[[build.entry.flash]]\nwhat = "${f.what}"\noffset = ${f.offset}\nfile = "${f.name}"\nsha256 = "${sha(f.bytes)}"\nsize = ${f.bytes.length}\n`)
    .join("\n");
  const manifest = `format = ${over.format ?? 2}
version = "0.2.0"

[[build]]
[build.entry]
id = "${over.id ?? ID}"
profile = "esp32s3"
variant = "notrace"
file = "${over.file ?? `${stem}.elf`}"
sha256 = "00"
size = 1
git = "v0.2.0"
${flash}
[build.facts]
display_drivers = ["ili9341"]
`;
  return { manifest, files };
}

describe("parseManifest", () => {
  it("reads every build with its flash set and drivers", () => {
    const r = parseManifest(espRelease().manifest);
    expect(r.version).toBe("0.2.0");
    expect(r.builds).toHaveLength(1);
    const b = r.builds[0]!;
    expect([b.id, b.profile, b.variant]).toEqual([ID, "esp32s3", "notrace"]);
    expect(b.flash.map((f) => f.what)).toEqual(["bootloader", "partition-table", "app"]);
    expect(b.displayDrivers).toEqual(["ili9341"]);
    expect(buildFiles(b).map((f) => f.file)).toEqual(b.flash.map((f) => f.file));
  });

  it("refuses a newer format, an ID that is not version/profile/variant, and a file name with a path", () => {
    const code = (text: string) => {
      try {
        parseManifest(text);
        return null;
      } catch (e) {
        return (e as ReleaseError).code;
      }
    };
    expect(code(espRelease({ format: 3 }).manifest)).toBe("newerManifest");
    expect(code(espRelease({ id: "0.2.0/rp2350/notrace" }).manifest)).toBe("badManifest");
    expect(code(espRelease({ file: "../x.elf" }).manifest)).toBe("badManifest");
    expect(code("format = 2\n")).toBe("badManifest");
  });
});

describe("loadIndex", () => {
  it("reads the versions, and reads a missing index (404 or an HTML fallback) as nothing published", async () => {
    const json = { body: JSON.stringify({ versions: ["0.2.0", "0.1.0"] }), type: "application/json" };
    expect(await loadIndex(BASE, host({ "/fw/index.json": json }))).toEqual(["0.2.0", "0.1.0"]);
    expect(await loadIndex(BASE, host({}))).toEqual([]);
    expect(await loadIndex(BASE, host({ "/fw/index.json": { body: "<!doctype html>", type: "text/html" } }))).toEqual([]);
  });

  it("says why an index cannot be read", async () => {
    await expect(loadIndex(BASE, host({ "/fw/index.json": { body: "{nope", type: "application/json" } }))).rejects.toMatchObject({ code: "badIndex" });
    await expect(loadIndex(BASE, host({ "/fw/index.json": { body: '{"versions":["../x"]}' } }))).rejects.toMatchObject({ code: "badIndex" });
    await expect(loadIndex(BASE, () => Promise.reject(new TypeError("offline")))).rejects.toMatchObject({ code: "unreachable" });
    await expect(loadIndex(BASE, async () => new Response("", { status: 500 }))).rejects.toMatchObject({ code: "unreachable" });
  });
});

describe("loadRelease and fetchFile", () => {
  const { manifest, files } = espRelease();
  const served = host({
    "/fw/0.2.0/manifest.toml": { body: manifest, type: "application/toml" },
    ...Object.fromEntries(files.map((f) => [`/fw/0.2.0/${f.name}`, { body: f.bytes }])),
    "/fw/0.2.0/changed.bin": { body: new Uint8Array(4) },
  });

  it("loads a release and refuses one listed under another version", async () => {
    expect((await loadRelease("0.2.0", BASE, served)).builds[0]!.id).toBe(ID);
    await expect(loadRelease("0.3.0", BASE, served)).rejects.toMatchObject({ code: "unreachable" });
    const moved = host({ "/fw/0.1.0/manifest.toml": { body: manifest } });
    await expect(loadRelease("0.1.0", BASE, moved)).rejects.toMatchObject({ code: "badManifest" });
  });

  it("downloads a file with progress and checks it against the manifest", async () => {
    const f = files[2]!;
    const seen: number[] = [];
    const got = await fetchFile("0.2.0", { file: f.name, sha256: sha(f.bytes), size: f.bytes.length }, (n) => seen.push(n), BASE, served);
    expect(got).toEqual(f.bytes);
    expect(seen.at(-1)).toBe(f.bytes.length);
    await expect(fetchFile("0.2.0", { file: "changed.bin", sha256: sha(new Uint8Array(4).fill(1)), size: 4 }, undefined, BASE, served)).rejects.toMatchObject({
      code: "mismatch",
    });
    await expect(fetchFile("0.2.0", { file: "gone.bin", sha256: "00", size: 1 }, undefined, BASE, served)).rejects.toMatchObject({ code: "download" });
  });
});

describe("prepareBuild", () => {
  it("turns an ESP flash set into the regions to write, checked against the board", async () => {
    const { manifest, files } = espRelease();
    const release = parseManifest(manifest);
    const bytes = new Map(files.map((f) => [f.name, f.bytes]));
    const ok = await prepareBuild(release, release.builds[0]!, bytes, profileByName("esp32s3")!);
    expect(ok.problems).toEqual([]);
    expect(ok.regions.map((r) => r.offset)).toEqual([0, 0x8000, 0x10000]);
    expect(ok.esp?.flashSize).toBe(8 << 20);
    const other = await prepareBuild(release, release.builds[0]!, bytes, profileByName("esp32c5")!);
    expect(other.problems.map((p) => (p.kind === "esp" ? p.problem.code : p.kind))).toContain("otherBoard");
    await expect(prepareBuild(release, release.builds[0]!, new Map(), profileByName("esp32s3")!)).rejects.toMatchObject({ code: "download" });
  });
});

// A real release laid out by scripts/firmware-site.mjs (`wasmicon fw release-build` + `fw manifest`).
const SITE = fileURLToPath(new URL("../../../public/firmware/", import.meta.url));
const hasSite = existsSync(`${SITE}index.json`);

describe.skipIf(!hasSite)("a real release in public/firmware", () => {
  const disk: Fetch = async (url) => {
    const path = `${SITE}${url.slice(BASE.length)}`;
    if (!existsSync(path)) return new Response("", { status: 404 });
    return new Response(readFileSync(path));
  };

  it("prepares every build for its own board with no problems", async () => {
    const versions = await loadIndex(BASE, disk);
    expect(versions.length).toBeGreaterThan(0);
    let n = 0;
    for (const v of versions) {
      const release = await loadRelease(v, BASE, disk);
      for (const build of release.builds) {
        const profile = profileByName(build.profile);
        if (!profile) continue;
        const files = new Map<string, Uint8Array>();
        for (const f of buildFiles(build)) files.set(f.file, await fetchFile(v, f, undefined, BASE, disk));
        const prepared = await prepareBuild(release, build, files, profile);
        expect(prepared.problems, build.id).toEqual([]);
        n++;
      }
    }
    expect(n).toBeGreaterThan(0);
  });
});
