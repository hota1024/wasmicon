// Checks the in-browser compile against the native asc CLI on the generated scaffold, and the diagnostics parser.

import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, describe, expect, it } from "vitest";
import scaffold from "../../generated/scaffold-as.json";
import { ASC_ARGV, HAL_DIR, compileAssemblyScript, parseDiagnostics } from "./compile";

const studioRoot = fileURLToPath(new URL("../../../", import.meta.url));
const bindingsDir = join(studioRoot, "..", "bindings", "assemblyscript", "assembly");

function bindings(): Record<string, string> {
  return {
    [`${HAL_DIR}/index.ts`]: readFileSync(join(bindingsDir, "index.ts"), "utf8"),
    [`${HAL_DIR}/generated.ts`]: readFileSync(join(bindingsDir, "generated.ts"), "utf8"),
  };
}

/** The scaffold as `wasmicon new my-app --lang as` writes it. */
function scaffoldFiles(): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [path, text] of Object.entries(scaffold.files as Record<string, string>)) {
    out[path] = text.replaceAll(scaffold.nameToken, "my-app").replaceAll(scaffold.fileNameToken, "my_app");
  }
  return out;
}

const tempDirs: string[] = [];
afterAll(() => {
  for (const d of tempDirs) rmSync(d, { recursive: true, force: true });
});

describe("compileAssemblyScript", () => {
  it("matches the native asc CLI byte for byte on the scaffold", async () => {
    const files = { ...scaffoldFiles(), ...bindings() };
    const out = await compileAssemblyScript({ files });
    expect(out.stderr).toBe("");
    expect(out.ok).toBe(true);
    const wasm = out.outputs["build/my_app.wasm"];
    expect(wasm).toBeDefined();

    const dir = mkdtempSync(join(tmpdir(), "studio-asc-"));
    tempDirs.push(dir);
    for (const [path, text] of Object.entries(files)) {
      mkdirSync(dirname(join(dir, path)), { recursive: true });
      writeFileSync(join(dir, path), text);
    }
    execFileSync(join(studioRoot, "node_modules", ".bin", "asc"), ASC_ARGV, { cwd: dir, stdio: "pipe" });
    const native = new Uint8Array(readFileSync(join(dir, "build", "my_app.wasm")));
    expect(wasm?.length).toBe(native.length);
    expect(Buffer.from(wasm ?? []).equals(Buffer.from(native))).toBe(true);
  }, 120_000);

  it("reports a type error as a diagnostic with a location", async () => {
    const files = { ...scaffoldFiles(), ...bindings() };
    files["assembly/index.ts"] = 'import { log } from "@wasmicon/hal";\n\nexport function run(): void {\n  log.info(missingName);\n}\n';
    const out = await compileAssemblyScript({ files });
    expect(out.ok).toBe(false);
    expect(out.outputs["build/my_app.wasm"]).toBeUndefined();
    const diags = parseDiagnostics(out.stderr);
    const d = diags.find((x) => x.code === "TS2304");
    expect(d, out.stderr).toBeDefined();
    expect(d).toMatchObject({ severity: "error", path: "assembly/index.ts", line: 4, column: 12 });
    expect(d?.message).toContain("missingName");
  }, 120_000);
});

describe("parseDiagnostics", () => {
  it("reads severity, code, message and the first location of each entry", () => {
    const text = [
      "WARNING AS201: Conversion from type 'f64' to 'i32' will require an explicit cast.",
      "    :",
      " 2 │ let x: i32 = 1.5;",
      "   │              ~~~",
      "   └─ in assembly/a.ts(2,14)",
      "",
      "\u001b[91mERROR\u001b[0m TS2304: Cannot find name 'y'.",
      "   └─ in assembly/b.ts(7,3)",
      "   └─ in ~lib/builtins.ts(1,1)",
      "",
      "FAILURE 1 compile error(s)",
    ].join("\n");
    expect(parseDiagnostics(text)).toEqual([
      {
        severity: "warning",
        code: "AS201",
        message: "Conversion from type 'f64' to 'i32' will require an explicit cast.",
        path: "assembly/a.ts",
        line: 2,
        column: 14,
      },
      { severity: "error", code: "TS2304", message: "Cannot find name 'y'.", path: "assembly/b.ts", line: 7, column: 3 },
    ]);
  });
});
