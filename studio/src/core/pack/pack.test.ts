// Checks the wasm32 build of the CLI's deploy decision in Node against the regions the native `deploy` writes.

import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import scaffold from "../../generated/scaffold-as.json";
import { HAL_DIR, compileAssemblyScript } from "../../features/build/compile";
import { planDeploy, setPackWasm } from "./index";

const studioRoot = fileURLToPath(new URL("../../../", import.meta.url));
const repoRoot = join(studioRoot, "..");
const bindingsDir = join(repoRoot, "bindings", "assemblyscript", "assembly");

/** The scaffold's manifest with a wiring table on the ESP32-S3 only. */
const manifest = `${(scaffold.manifests as Record<string, string>)[""]}\n[board.esp32s3.roles]\nled = 2\n`;

const tempDirs: string[] = [];
let app: Uint8Array;

beforeAll(async () => {
  // `npm test` builds it first (`pretest`).
  setPackWasm(new Uint8Array(readFileSync(join(studioRoot, "src", "core", "pack", "build", "studio_pack.wasm"))));
  const files: Record<string, string> = {
    [`${HAL_DIR}/index.ts`]: readFileSync(join(bindingsDir, "index.ts"), "utf8"),
    [`${HAL_DIR}/generated.ts`]: readFileSync(join(bindingsDir, "generated.ts"), "utf8"),
  };
  for (const [path, text] of Object.entries(scaffold.files as Record<string, string>)) {
    files[path] = text.replaceAll(scaffold.nameToken, "my-app").replaceAll(scaffold.fileNameToken, "my_app");
  }
  const out = await compileAssemblyScript({ files });
  expect(out.stderr).toBe("");
  const wasm = out.outputs["build/my_app.wasm"];
  if (!wasm) throw new Error("the scaffold did not build");
  app = wasm;
}, 120_000);

afterAll(() => {
  for (const d of tempDirs) rmSync(d, { recursive: true, force: true });
});

interface Native {
  regions: { what: string; offset: number; hex: string }[];
  appSlot: number;
  configSlot: number;
}

/** The regions the native `deploy::prepare` writes, from tools/studio-pack's example, in a scratch directory. */
function nativeDeploy(board: string): Native {
  const dir = mkdtempSync(join(tmpdir(), "studio-pack-"));
  tempDirs.push(dir);
  writeFileSync(join(dir, "app.wasm"), app);
  writeFileSync(join(dir, "wasmicon.toml"), manifest);
  const stdout = execFileSync(
    "cargo",
    ["run", "-q", "-p", "studio-pack", "--example", "deploy_regions", "--", join(dir, "app.wasm"), board],
    { cwd: repoRoot, encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] },
  );
  return JSON.parse(stdout) as Native;
}

describe("planDeploy", () => {
  for (const board of ["esp32s3", "rp2350"]) {
    it(`writes what deploy writes on ${board}`, async () => {
      const plan = await planDeploy(app, manifest, board);
      expect(plan.problems).toEqual([]);
      expect(plan.ok).toBe(true);
      expect(plan.regions.map((r) => r.what)).toEqual(["app slot", "config slot"]);
      const [appRegion, configRegion] = plan.regions;
      expect(new TextDecoder().decode(appRegion?.bytes.subarray(0, 4))).toBe("WMCA");
      for (const r of plan.regions) expect(r.bytes.length % 4096).toBe(0);

      const native = nativeDeploy(board);
      expect(appRegion?.offset).toBe(native.appSlot);
      expect(configRegion?.offset).toBe(native.configSlot);
      expect(plan.regions.map((r) => ({ what: r.what, offset: r.offset, hex: Buffer.from(r.bytes).toString("hex") }))).toEqual(
        native.regions,
      );

      expect(plan.summary[0]).toMatch(new RegExp(`^app\\.wasm -> ${board}  wasm ${app.length} B, crc32 [0-9a-f]{8}$`));
      expect(plan.summary).toContain(board === "esp32s3" ? "  wiring: led=2" : "  wiring: none (no roles handed out; see [board.rp2350.roles] in wasmicon.toml)");
      expect(plan.pin).toBeNull();
      expect(plan.jit).toBe(false);
    }, 600_000);
  }

  it("refuses an app whose declared role has no pin, with the check's words", async () => {
    const declared = manifest.replace("pin-roles = []", 'pin-roles = ["led"]');
    const plan = await planDeploy(app, declared, "rp2350");
    expect(plan.ok).toBe(false);
    expect(plan.regions).toEqual([]);
    expect(plan.problems[0]).toContain("check failed (1 failures on rp2350)");
    expect(plan.check.some((l) => l.includes("not in the rp2350 wiring table: led"))).toBe(true);
  });

  it("refuses a file that is not a module", async () => {
    const plan = await planDeploy(new TextEncoder().encode("not wasm"), null, "esp32s3");
    expect(plan.ok).toBe(false);
    expect(plan.problems).toHaveLength(1);
    expect(plan.regions).toEqual([]);
  });

  it("takes the manifest's default board when none is named", async () => {
    const plan = await planDeploy(app, (scaffold.manifests as Record<string, string>)["esp32c5"] ?? "", "");
    expect(plan.ok).toBe(true);
    expect(plan.summary[0]).toContain("-> esp32c5");
  });
});
