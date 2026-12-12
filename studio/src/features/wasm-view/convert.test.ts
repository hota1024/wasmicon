// Checks the disassembly of the scaffold app built in-process, the section summary and the error kinds.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { beforeAll, describe, expect, it } from "vitest";
import scaffold from "../../generated/scaffold-as.json";
import { HAL_DIR, compileAssemblyScript } from "../build/compile";
import { WasmViewError, summarize, wasmToWat } from "./convert";

const studioRoot = fileURLToPath(new URL("../../../", import.meta.url));
const bindingsDir = join(studioRoot, "..", "bindings", "assemblyscript", "assembly");

/** The scaffold as `wasmicon new my-app --lang as` writes it, with the bindings asc resolves. */
function scaffoldFiles(): Record<string, string> {
  const out: Record<string, string> = {
    [`${HAL_DIR}/index.ts`]: readFileSync(join(bindingsDir, "index.ts"), "utf8"),
    [`${HAL_DIR}/generated.ts`]: readFileSync(join(bindingsDir, "generated.ts"), "utf8"),
  };
  for (const [path, text] of Object.entries(scaffold.files as Record<string, string>)) {
    out[path] = text.replaceAll(scaffold.nameToken, "my-app").replaceAll(scaffold.fileNameToken, "my_app");
  }
  return out;
}

/** A hand-assembled module: one import, one defined function using sign extension, one export. */
const TINY = new Uint8Array([
  0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00,
  // type section: 1 type, (func)
  0x01, 0x04, 0x01, 0x60, 0x00, 0x00,
  // import section: 1 import, "m" "f" func type 0
  0x02, 0x07, 0x01, 0x01, 0x6d, 0x01, 0x66, 0x00, 0x00,
  // function section: 1 function of type 0
  0x03, 0x02, 0x01, 0x00,
  // export section: 1 export, "run" func 1
  0x07, 0x07, 0x01, 0x03, 0x72, 0x75, 0x6e, 0x00, 0x01,
  // code section: 1 body, no locals, i32.const -1; i32.extend8_s; drop; end
  0x0a, 0x08, 0x01, 0x06, 0x00, 0x41, 0x7f, 0xc0, 0x1a, 0x0b,
]);
/** Length of TINY's code section, which the SIMD case replaces. */
const TINY_CODE = 10;

let scaffoldWasm: Uint8Array;

beforeAll(async () => {
  const out = await compileAssemblyScript({ files: scaffoldFiles() });
  expect(out.ok, out.stderr).toBe(true);
  const wasm = out.outputs["build/my_app.wasm"];
  if (!wasm) throw new Error("the scaffold build wrote no module");
  scaffoldWasm = wasm;
}, 120_000);

describe("wasmToWat", () => {
  it("disassembles the scaffold app with its HAL import and run export", async () => {
    const { wat, summary } = await wasmToWat(scaffoldWasm);
    expect(wat.startsWith("(module")).toBe(true);
    expect(wat).toMatch(/\(import "wasmicon:hal\/console@0\.1\.0" "[^"]+"/);
    expect(wat).toMatch(/\(export "run" \(func /);
    expect(summary.size).toBe(scaffoldWasm.length);
    expect(summary.imports).toBeGreaterThan(0);
    expect(summary.exports).toBeGreaterThan(0);
    expect(summary.functions).toBeGreaterThan(0);
  });

  it("reads a module that uses a guest feature (sign extension)", async () => {
    const { wat, summary } = await wasmToWat(TINY);
    expect(wat).toContain('(import "m" "f" (func');
    expect(wat).toContain('(export "run" (func');
    expect(wat).toContain("i32.extend8_s");
    expect(summary).toEqual({ size: TINY.length, imports: 1, exports: 1, functions: 1 });
  });

  it("reports garbage as not a module, with a readable message", async () => {
    const err = await wasmToWat(new TextEncoder().encode("hello, world")).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(WasmViewError);
    expect((err as WasmViewError).kind).toBe("notModule");
    expect((err as WasmViewError).message).toContain("WebAssembly magic number");
  });

  it("reports a truncated module as invalid, with wabt's reason", async () => {
    const err = await wasmToWat(scaffoldWasm.slice(0, scaffoldWasm.length - 3)).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(WasmViewError);
    expect((err as WasmViewError).kind).toBe("invalid");
    expect((err as WasmViewError).message).toMatch(/error/);
    expect((err as WasmViewError).message).not.toContain("readWasm failed");
  });

  it("rejects a feature Wasmicon guests do not enable (SIMD)", async () => {
    // Same as TINY, with the body `v128.const 0; drop; end` instead.
    const body = [0x00, 0xfd, 0x0c, ...new Array<number>(16).fill(0), 0x1a, 0x0b];
    const code = [0x0a, body.length + 2, 0x01, body.length, ...body];
    const simd = new Uint8Array([...TINY.slice(0, TINY.length - TINY_CODE), ...code]);
    const err = await wasmToWat(simd).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(WasmViewError);
    expect((err as WasmViewError).kind).toBe("invalid");
  });
});

describe("summarize", () => {
  it("rejects a component (version 0x0d) as not a module", () => {
    const component = new Uint8Array([0x00, 0x61, 0x73, 0x6d, 0x0d, 0x00, 0x01, 0x00]);
    expect(() => summarize(component)).toThrow(WasmViewError);
  });
});
