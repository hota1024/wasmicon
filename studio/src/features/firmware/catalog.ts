// The simulated firmware catalog and the comparison of a project's pin with the firmware on the board.
//
// No firmware release has been published yet (docs/firmware-manager.md), so
// every entry here is made up for exercising the UI and is always shown with
// the simulated marker. The build name follows the written form of
// docs/firmware-manager.md §4; the 12-hex build ID is a hash of that name, so
// an entry keeps the same ID across reloads.

import type { FirmwarePin } from "../project/manifest";

export const VARIANTS = ["notrace", "trace"] as const;
export type Variant = (typeof VARIANTS)[number];

/** Simulated release versions, newest first. */
export const SIMULATED_VERSIONS = ["0.1.0"] as const;

export interface FirmwareBuild {
  version: string;
  profile: string;
  variant: string;
  /** `<version>/<profile>/<variant>` (docs/firmware-manager.md §4). */
  name: string;
  /** 12 hex digits, derived from the name. */
  id: string;
}

/** 64-bit FNV-1a of the text, as 12 hex digits. Deterministic, not cryptographic. */
export function fakeBuildId(text: string): string {
  let h = 0xcbf29ce484222325n;
  for (const b of new TextEncoder().encode(text)) {
    h ^= BigInt(b);
    h = (h * 0x100000001b3n) & 0xffffffffffffffffn;
  }
  return h.toString(16).padStart(16, "0").slice(0, 12);
}

export function makeBuild(version: string, profile: string, variant: string): FirmwareBuild {
  const name = `${version}/${profile}/${variant}`;
  return { version, profile, variant, name, id: fakeBuildId(name) };
}

/** Every simulated build of one board profile. */
export function catalogFor(profile: string): FirmwareBuild[] {
  return SIMULATED_VERSIONS.flatMap((v) => VARIANTS.map((variant) => makeBuild(v, profile, variant)));
}

export type PinState = "none" | "unknown" | "match" | "mismatch";

/**
 * How the board's firmware relates to the project's pin. An unknown board is
 * never a mismatch: nothing has been read (docs/firmware-manager.md §6).
 */
export function comparePin(pin: FirmwarePin | null, onBoard: FirmwareBuild | null): PinState {
  if (!pin) return "none";
  if (!onBoard) return "unknown";
  return pin.version === onBoard.version && pin.variant === onBoard.variant ? "match" : "mismatch";
}

/** The catalog build a pin names on a profile, if the catalog has it. */
export function buildForPin(pin: FirmwarePin, profile: string): FirmwareBuild | undefined {
  return catalogFor(profile).find((b) => b.version === pin.version && b.variant === pin.variant);
}
