// Picking builds from the published releases: the project's pin, the default build, and how the board's firmware relates to the pin.

import type { Release, ReleaseBuild } from "../../core/firmware/release";
import type { FirmwarePin } from "../project/manifest";

/** A build by name only, as kept for what was installed or flashed. */
export interface BuildRef {
  /** `<version>/<profile>/<variant>`. */
  id: string;
  version: string;
  profile: string;
  variant: string;
}

export const refOf = (b: ReleaseBuild): BuildRef => ({ id: b.id, version: b.version, profile: b.profile, variant: b.variant });

export type PinState = "none" | "unknown" | "match" | "mismatch";

/**
 * How the build Studio last flashed to the board relates to the project's
 * pin. Without such a build it is unknown, never a mismatch: Studio does not
 * read the board (docs/firmware-manager.md §6).
 */
export function comparePin(pin: FirmwarePin | null, onBoard: BuildRef | null): PinState {
  if (!pin) return "none";
  if (!onBoard) return "unknown";
  return pin.version === onBoard.version && pin.variant === onBoard.variant ? "match" : "mismatch";
}

/** The builds of one board in a release, in the manifest's order. */
export function buildsFor(release: Release, profile: string): ReleaseBuild[] {
  return release.builds.filter((b) => b.profile === profile);
}

/** The build a pin names on a board, if its release has one. */
export function buildForPin(release: Release, pin: FirmwarePin, profile: string): ReleaseBuild | undefined {
  return pin.version === release.version ? buildsFor(release, profile).find((b) => b.variant === pin.variant) : undefined;
}

/**
 * The variant `wasmicon fw install` takes when none is named: `notrace`, or
 * `notrace+jit` for an app with `[runtime] jit` (docs/decisions.md A-20).
 */
export function defaultVariant(jit: boolean): string {
  return jit ? "notrace+jit" : "notrace";
}
