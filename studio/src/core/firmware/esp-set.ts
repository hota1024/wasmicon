// Reads an ESP firmware flash set (bootloader, partition table, app image) as a release lists it in manifest.toml, and checks it against a board.
//
// The CLI makes the set from the ELF with espflash (tools/wasmicon-cli/src/fw/espset.rs)
// and lists each file with its offset, SHA-256 and size in the build's
// `flash` entries of manifest.toml (format 2). Studio writes the files at
// those offsets with esptool-js: it has no ELF conversion and no bootloader
// of its own, and the layout is the manifest's, never guessed from the bytes.
//
// What is checked before anything is written: every file is the one the
// manifest names (size and SHA-256), the build is for the selected profile,
// the app image is for the profile's chip and carries the build ID the
// manifest gives it, and nothing reaches the app slot or the sectors between
// the partition table and the app (docs/firmware-manager.md §10).

import { parse } from "smol-toml";
import type { BoardProfile } from "../boards";
import type { FlashRegion } from "../device/types";

/** Newest manifest format this reader takes (`fw::manifest::FORMAT`). */
export const MANIFEST_FORMAT = 2;

/** The sectors after the partition table that a set never writes (`nvs`, `phy_init`). */
export const KEEP_FROM = 0x9000;
export const KEEP_TO = 0x1_0000;

const SECTOR = 0x1000;

/** The image header's chip ID of each chip a profile uses (ESP-IDF `esp_chip_id_t`). */
export const CHIP_ID: Record<string, number> = { esp32s3: 9, esp32p4: 18, esp32c5: 23 };

export type EspSetErrorCode = "noManifest" | "badManifest" | "newerManifest" | "noSet" | "manySets" | "missing" | "mismatch";

export class EspSetError extends Error {
  constructor(
    readonly code: EspSetErrorCode,
    readonly params: Record<string, string> = {},
  ) {
    super(`${code}: ${JSON.stringify(params)}`);
    this.name = "EspSetError";
  }
}

export interface PickedFile {
  name: string;
  bytes: Uint8Array;
}

export interface EspSetFile {
  what: string;
  offset: number;
  file: string;
  bytes: Uint8Array;
}

export interface EspSet {
  /** `<version>/<profile>/<variant>`, from the manifest. */
  id: string;
  profile: string;
  /** The build ID the app image itself carries (`<version>/<profile>/<variant>`), or null without an app descriptor. */
  embeddedId: string | null;
  files: EspSetFile[];
  /** Chip ID from the app image header. */
  chipId: number;
  /** Flash size the bootloader header declares, in bytes. */
  flashSize: number | null;
  /** Chip revisions the app image accepts, as major * 100 + minor. */
  revision: { min: number; max: number };
}

export type EspSetProblemCode = "otherBoard" | "otherChip" | "idMismatch" | "noId" | "overlapsSlot" | "overlapsKept" | "notSector" | "noSlot";

export interface EspSetProblem {
  code: EspSetProblemCode;
  params?: Record<string, string>;
}

interface ManifestFlash {
  what: string;
  offset: number;
  file: string;
  sha256: string;
  size: number;
}

interface ManifestBuild {
  entry: { id: string; profile: string; flash?: ManifestFlash[] };
}

const hex = (n: number) => `0x${n.toString(16)}`;

async function sha256Hex(bytes: Uint8Array): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", bytes as Uint8Array<ArrayBuffer>);
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

function cstr(bytes: Uint8Array): string {
  const end = bytes.indexOf(0);
  return new TextDecoder().decode(end < 0 ? bytes : bytes.subarray(0, end));
}

const u16 = (b: Uint8Array, at: number) => (b[at] ?? 0) | ((b[at + 1] ?? 0) << 8);
const u32 = (b: Uint8Array, at: number) => (u16(b, at) | (u16(b, at + 2) << 16)) >>> 0;

/**
 * The build ID in an ESP app image: the app descriptor after the 24-byte
 * image header and the first segment header holds the build name
 * (`version`) and `<profile>/<variant>` (`project_name`), as
 * `fw::current` reads them from the board.
 */
export function appBuildId(app: Uint8Array): string | null {
  const DESC = 0x20;
  if (app.length < DESC + 0x50 + 32 || app[0] !== 0xe9 || u32(app, DESC) !== 0xabcd_5432) return null;
  const version = cstr(app.subarray(DESC + 0x10, DESC + 0x30));
  const name = cstr(app.subarray(DESC + 0x30, DESC + 0x50));
  return version && name ? `${version}/${name}` : null;
}

/** Flash size from an image header's byte 3 (high nibble: 0 = 1 MB, 1 = 2 MB, ...). */
export function headerFlashSize(image: Uint8Array): number | null {
  if (image.length < 4 || image[0] !== 0xe9) return null;
  return (1 << 20) << ((image[3] ?? 0) >> 4);
}

/**
 * Finds the one build in the picked files' manifest whose flash set was
 * picked too, and checks every file against the manifest.
 */
export async function readEspSet(picked: readonly PickedFile[], board: string): Promise<EspSet> {
  const manifestFile = picked.find((f) => f.name.endsWith(".toml"));
  if (!manifestFile) throw new EspSetError("noManifest");
  let doc: { format?: unknown; build?: unknown };
  try {
    doc = parse(new TextDecoder().decode(manifestFile.bytes)) as typeof doc;
  } catch (err) {
    throw new EspSetError("badManifest", { detail: err instanceof Error ? err.message : String(err) });
  }
  if (typeof doc.format !== "number" || !Array.isArray(doc.build)) throw new EspSetError("badManifest", { detail: manifestFile.name });
  if (doc.format > MANIFEST_FORMAT) throw new EspSetError("newerManifest", { format: String(doc.format), max: String(MANIFEST_FORMAT) });

  const byName = new Map(picked.map((f) => [f.name, f]));
  const withSet = (doc.build as ManifestBuild[]).filter((b) => (b.entry?.flash?.length ?? 0) > 0);
  if (withSet.length === 0) throw new EspSetError("noSet");
  // The builds some of whose files were picked; prefer the selected board's.
  const touched = withSet.filter((b) => b.entry.flash!.some((f) => byName.has(f.file)));
  const candidates = touched.length > 1 ? touched.filter((b) => b.entry.profile === board) : touched;
  if (candidates.length === 0) {
    throw new EspSetError("missing", { files: withSet.find((b) => b.entry.profile === board)?.entry.flash?.map((f) => f.file).join(", ") ?? "" });
  }
  if (candidates.length > 1) throw new EspSetError("manySets", { ids: candidates.map((b) => b.entry.id).join(", ") });
  const build = candidates[0]!;

  const files: EspSetFile[] = [];
  for (const f of build.entry.flash!) {
    const got = byName.get(f.file);
    if (!got) throw new EspSetError("missing", { files: f.file });
    if (got.bytes.length !== f.size || (await sha256Hex(got.bytes)) !== f.sha256) {
      throw new EspSetError("mismatch", { file: f.file });
    }
    files.push({ what: f.what, offset: f.offset, file: f.file, bytes: got.bytes });
  }
  files.sort((a, b) => a.offset - b.offset);

  const app = files.find((f) => f.what === "app")?.bytes ?? new Uint8Array(0);
  const boot = files.find((f) => f.what === "bootloader")?.bytes ?? new Uint8Array(0);
  return {
    id: build.entry.id,
    profile: build.entry.profile,
    embeddedId: appBuildId(app),
    files,
    chipId: app[0] === 0xe9 ? u16(app, 12) : -1,
    flashSize: headerFlashSize(boot),
    revision: { min: u16(app, 15), max: u16(app, 17) },
  };
}

/** Why `set` must not be written to `profile`; empty when it may. */
export function checkEspSet(set: EspSet, profile: BoardProfile): EspSetProblem[] {
  const problems: EspSetProblem[] = [];
  if (set.profile !== profile.name) problems.push({ code: "otherBoard", params: { build: set.profile, board: profile.name } });
  const want = CHIP_ID[profile.chip ?? ""];
  if (want === undefined || set.chipId !== want) problems.push({ code: "otherChip", params: { chip: profile.chip ?? "?" } });
  if (!set.embeddedId) problems.push({ code: "noId" });
  else if (set.embeddedId !== set.id) problems.push({ code: "idMismatch", params: { embedded: set.embeddedId, id: set.id } });
  const slot = profile.appSlotOffset;
  if (slot === null) problems.push({ code: "noSlot" });
  for (const f of set.files) {
    const end = f.offset + f.bytes.length;
    if (f.offset % SECTOR !== 0) problems.push({ code: "notSector", params: { file: f.file, offset: hex(f.offset) } });
    if (slot !== null && end > slot) problems.push({ code: "overlapsSlot", params: { file: f.file, end: hex(end), slot: hex(slot) } });
    if (f.offset < KEEP_TO && end > KEEP_FROM) problems.push({ code: "overlapsKept", params: { file: f.file } });
  }
  return problems;
}

/** The regions to write, each padded with 0xff to whole sectors (the write erases those sectors anyway). */
export function espSetRegions(set: EspSet): FlashRegion[] {
  return set.files.map((f) => {
    const padded = new Uint8Array(Math.ceil(f.bytes.length / SECTOR) * SECTOR).fill(0xff);
    padded.set(f.bytes);
    return { what: f.what, offset: f.offset, bytes: padded };
  });
}
