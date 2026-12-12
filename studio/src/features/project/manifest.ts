// Reads the few `wasmicon.toml` values the project and firmware features need: the default board and the firmware pin.
//
// Parsing is lenient on purpose: the file is user text that may be mid-edit,
// so a parse error reads as "not set" rather than an exception.

import { parse } from "smol-toml";

export interface FirmwarePin {
  version: string;
  /** `notrace` when the pin leaves it out (docs/firmware-manager.md §5). */
  variant: string;
}

function table(text: string): Record<string, unknown> | null {
  try {
    return parse(text) as Record<string, unknown>;
  } catch {
    return null;
  }
}

function sub(t: Record<string, unknown> | null, key: string): Record<string, unknown> | null {
  const v = t?.[key];
  return v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
}

/** `[defaults] board`, or null when absent or unreadable. */
export function readDefaultBoard(text: string): string | null {
  const b = sub(table(text), "defaults")?.board;
  return typeof b === "string" ? b : null;
}

/** `[runtime] jit`: the app wants a firmware with the JIT tier. False when absent or unreadable. */
export function readRuntimeJit(text: string): boolean {
  return sub(table(text), "runtime")?.jit === true;
}

/** The `[firmware]` pin, or null when the project pins nothing (or the file does not parse). */
export function readFirmwarePin(text: string): FirmwarePin | null {
  const fw = sub(table(text), "firmware");
  if (!fw || typeof fw.version !== "string") return null;
  return { version: fw.version, variant: typeof fw.variant === "string" ? fw.variant : "notrace" };
}
