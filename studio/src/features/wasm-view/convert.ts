// Turns a Wasm binary into WAT text with wabt, plus a summary of its sections, independent of the browser.
//
// The worker and the Node test both call wasmToWat, so the test exercises the
// code the Studio runs. Nothing here touches the DOM, Monaco or the stores.

/** Counts shown in the viewer's header. */
export interface WasmSummary {
  /** Size of the binary in bytes. */
  size: number;
  imports: number;
  exports: number;
  /** Functions defined in the module (imported functions are counted in `imports`). */
  functions: number;
}

export interface WatResult {
  wat: string;
  summary: WasmSummary;
}

/** `notModule`: not a Wasm binary at all. `invalid`: a Wasm binary wabt rejects (malformed, or a feature that is off). */
export type WasmViewErrorKind = "notModule" | "invalid";

export class WasmViewError extends Error {
  constructor(
    readonly kind: WasmViewErrorKind,
    message: string,
  ) {
    super(message);
    this.name = "WasmViewError";
  }
}

/**
 * Post-MVP features Wasmicon guests are built with: the five the Rust target
 * keeps on and the four asconfig.json enables (tools/wasmicon-cli/src/flags.rs).
 * That is the supported set of docs/decisions.md D-07. wabt turns SIMD and
 * reference types on by default, so every feature is listed: the viewer
 * rejects what the runtime would reject.
 */
export const GUEST_FEATURES = {
  sign_extension: true,
  sat_float_to_int: true,
  bulk_memory: true,
  mutable_globals: true,
  multi_value: true,
  simd: false,
  reference_types: false,
  threads: false,
  exceptions: false,
  tail_call: false,
  function_references: false,
  gc: false,
  memory64: false,
  extended_const: false,
  relaxed_simd: false,
  annotations: false,
  code_metadata: false,
} as const;

const MAGIC = [0x00, 0x61, 0x73, 0x6d];
const VERSION_1 = [0x01, 0x00, 0x00, 0x00];

function startsWith(bytes: Uint8Array, prefix: readonly number[], at = 0): boolean {
  return bytes.length >= at + prefix.length && prefix.every((b, i) => bytes[at + i] === b);
}

/** Reads an unsigned LEB128 at `pos`; returns the value and the position after it, or null past the end. */
function readU32(bytes: Uint8Array, pos: number): [number, number] | null {
  let result = 0;
  let shift = 0;
  for (let i = pos; i < bytes.length && shift < 35; i++) {
    const b = bytes[i] ?? 0;
    result += (b & 0x7f) * 2 ** shift;
    shift += 7;
    if ((b & 0x80) === 0) return [result, i + 1];
  }
  return null;
}

/**
 * Counts imports, exports and defined functions from the section headers.
 * Each of those sections starts with its entry count, so no entry is decoded.
 * Throws WasmViewError("notModule") when the preamble is wrong.
 */
export function summarize(bytes: Uint8Array): WasmSummary {
  if (!startsWith(bytes, MAGIC)) {
    throw new WasmViewError("notModule", "the file does not start with the WebAssembly magic number \\0asm");
  }
  if (!startsWith(bytes, VERSION_1, 4)) {
    throw new WasmViewError("notModule", "the file is not a version 1 WebAssembly module (a component, or a newer binary format)");
  }
  const summary: WasmSummary = { size: bytes.length, imports: 0, exports: 0, functions: 0 };
  let pos = 8;
  while (pos < bytes.length) {
    const id = bytes[pos] ?? 0;
    const size = readU32(bytes, pos + 1);
    if (!size) break;
    const [len, body] = size;
    const count = body < bytes.length ? readU32(bytes, body)?.[0] : undefined;
    if (count !== undefined) {
      if (id === 2) summary.imports = count;
      else if (id === 3) summary.functions = count;
      else if (id === 7) summary.exports = count;
    }
    pos = body + len;
  }
  return summary;
}

type Wabt = Awaited<ReturnType<typeof import("wabt")>>;

let wabtPromise: Promise<Wabt> | null = null;

/** Loads wabt once. It embeds its own Wasm (several hundred KiB), so it is imported only on first use. */
function loadWabt(): Promise<Wabt> {
  wabtPromise ??= import("wabt")
    .then((m) => {
      // wabt is CommonJS (`export = wabt`); bundlers expose it as the default export.
      const init = (m as unknown as { default?: () => Promise<Wabt> }).default ?? (m as unknown as () => Promise<Wabt>);
      return init();
    })
    .catch((err: unknown) => {
      // Forget the failure, so the next file tries again instead of failing forever.
      wabtPromise = null;
      throw err;
    });
  return wabtPromise;
}

/** Strips wabt's "readWasm failed:" prefix and keeps its error lines. */
function wabtMessage(err: unknown): string {
  const text = err instanceof Error ? err.message : String(err);
  return text.replace(/^readWasm failed:\s*/, "").trim();
}

/**
 * Disassembles `bytes` to WAT. Names come from the name section when there is
 * one; the rest get generated names ($f12, $t3) so calls and branches stay
 * readable. Throws WasmViewError for input that is not a valid module.
 */
export async function wasmToWat(bytes: Uint8Array): Promise<WatResult> {
  const summary = summarize(bytes);
  const wabt = await loadWabt();
  let module;
  try {
    module = wabt.readWasm(bytes, { readDebugNames: true, ...GUEST_FEATURES });
  } catch (err) {
    throw new WasmViewError("invalid", wabtMessage(err));
  }
  try {
    try {
      module.generateNames();
      module.applyNames();
    } catch {
      // Name generation only adds labels; the text without them is still correct.
    }
    const wat = module.toText({ foldExprs: false, inlineExport: false });
    return { wat, summary };
  } finally {
    module.destroy();
  }
}
