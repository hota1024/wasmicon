// Reads the firmware releases a Studio deployment serves next to itself, downloads one build's files and checks them.
//
// Layout under `FIRMWARE_BASE` (written by scripts/firmware-site.mjs from
// the GitHub releases, docs/firmware-manager.md §9):
//
//   index.json                 {"versions": ["0.3.1", "0.3.0"]}, newest first
//   <version>/manifest.toml    the release's manifest (`fw::manifest`)
//   <version>/<file>           every file the manifest lists
//
// The files come from the same origin as Studio, so no CORS is involved.
// Everything a build is, is read from its manifest entry: its ID, variant,
// file names and the ESP flash set. Nothing is named or guessed here. A
// downloaded file is used only when its size and SHA-256 are the manifest's,
// and then goes through the same readers and checks as a file the user
// picks (./image for the Pico family, ./esp-set for the ESP boards).

import { parse } from "smol-toml";
import type { BoardProfile } from "../boards";
import type { FlashRegion, FlashRequest } from "../device/types";
import { type EspSetProblem, EspSetError, MANIFEST_FORMAT, checkEspSet, espSetRegions, readEspSet } from "./esp-set";
import { type FirmwareProblem, FirmwareError, checkFirmware, firmwareRegions, readFirmware } from "./image";

/** Where the releases are served: `VITE_FIRMWARE_BASE`, else `firmware/` under Studio's own base. */
export const FIRMWARE_BASE: string = import.meta.env.VITE_FIRMWARE_BASE ?? `${import.meta.env.BASE_URL}firmware/`;

export type ReleaseErrorCode = "unreachable" | "badIndex" | "badManifest" | "newerManifest" | "download" | "mismatch";

export class ReleaseError extends Error {
  constructor(
    readonly code: ReleaseErrorCode,
    readonly params: Record<string, string> = {},
  ) {
    super(`${code}: ${JSON.stringify(params)}`);
    this.name = "ReleaseError";
  }
}

export interface ReleaseFlashFile {
  what: string;
  offset: number;
  file: string;
  sha256: string;
  size: number;
}

/** One build of a release, as its manifest entry gives it. */
export interface ReleaseBuild {
  /** `<version>/<profile>/<variant>`. */
  id: string;
  version: string;
  profile: string;
  variant: string;
  file: string;
  sha256: string;
  size: number;
  /** The ESP flash set (bootloader, partition table, app image); empty on the Pico family. */
  flash: ReleaseFlashFile[];
  /** The display drivers built in (`facts.display_drivers`). */
  displayDrivers: string[];
}

export interface Release {
  version: string;
  /** The manifest as served, for readEspSet. */
  manifestText: string;
  builds: ReleaseBuild[];
}

export type Fetch = (url: string) => Promise<Response>;

const defaultFetch: Fetch = (url) => fetch(url);

/**
 * A response that is the file asked for. A static host that falls back to
 * the app's index.html serves a missing file as HTML with status 200, so
 * HTML never counts as a release file.
 */
function served(res: Response): boolean {
  return res.ok && !(res.headers.get("content-type") ?? "").includes("text/html");
}

async function get(url: string, fetchImpl: Fetch): Promise<Response | null> {
  let res: Response;
  try {
    res = await fetchImpl(url);
  } catch (err) {
    throw new ReleaseError("unreachable", { url, detail: err instanceof Error ? err.message : String(err) });
  }
  if (res.status === 404 || (res.ok && !served(res))) return null;
  if (!res.ok) throw new ReleaseError("unreachable", { url, detail: `HTTP ${res.status}` });
  return res;
}

/** The published versions, newest first; empty when the deployment serves no releases. */
export async function loadIndex(base = FIRMWARE_BASE, fetchImpl: Fetch = defaultFetch): Promise<string[]> {
  const res = await get(`${base}index.json`, fetchImpl);
  if (!res) return [];
  let doc: unknown;
  try {
    doc = await res.json();
  } catch {
    throw new ReleaseError("badIndex", { url: `${base}index.json` });
  }
  const versions = (doc as { versions?: unknown })?.versions;
  if (!Array.isArray(versions) || !versions.every((v) => typeof v === "string" && /^[0-9A-Za-z.+-]+$/.test(v))) {
    throw new ReleaseError("badIndex", { url: `${base}index.json` });
  }
  return versions as string[];
}

const str = (v: unknown): v is string => typeof v === "string";
const num = (v: unknown): v is number => typeof v === "number" && Number.isSafeInteger(v) && v >= 0;
/** A file name the manifest may give: no directory part, nothing to escape. */
const fileName = (v: unknown): v is string => str(v) && /^[A-Za-z0-9._+-]+$/.test(v) && !v.startsWith(".");

/** Reads manifest.toml (format up to MANIFEST_FORMAT) into its builds. */
export function parseManifest(text: string): Release {
  let doc: Record<string, unknown>;
  try {
    doc = parse(text) as Record<string, unknown>;
  } catch (err) {
    throw new ReleaseError("badManifest", { detail: err instanceof Error ? err.message : String(err) });
  }
  if (!num(doc.format) || !str(doc.version) || !Array.isArray(doc.build)) throw new ReleaseError("badManifest", { detail: "format, version or build" });
  if (doc.format > MANIFEST_FORMAT) throw new ReleaseError("newerManifest", { format: String(doc.format), max: String(MANIFEST_FORMAT) });
  const version = doc.version;
  const builds = (doc.build as Array<{ entry?: Record<string, unknown>; facts?: Record<string, unknown> }>).map((b, i): ReleaseBuild => {
    const e = b.entry ?? {};
    const bad = (what: string) => new ReleaseError("badManifest", { detail: `build ${i + 1}: ${what}` });
    if (!str(e.id) || !str(e.profile) || !str(e.variant) || !fileName(e.file) || !str(e.sha256) || !num(e.size)) throw bad("entry");
    if (e.id !== `${version}/${e.profile}/${e.variant}`) throw bad(`id ${e.id}`);
    const flash = ((e.flash as unknown[] | undefined) ?? []).map((f) => {
      const x = f as Record<string, unknown>;
      if (!str(x.what) || !num(x.offset) || !fileName(x.file) || !str(x.sha256) || !num(x.size)) throw bad("flash");
      return { what: x.what, offset: x.offset, file: x.file, sha256: x.sha256, size: x.size };
    });
    const drivers = b.facts?.display_drivers;
    return {
      id: e.id,
      version,
      profile: e.profile,
      variant: e.variant,
      file: e.file,
      sha256: e.sha256,
      size: e.size,
      flash,
      displayDrivers: Array.isArray(drivers) ? drivers.filter(str) : [],
    };
  });
  return { version, manifestText: text, builds };
}

/** A version's manifest. */
export async function loadRelease(version: string, base = FIRMWARE_BASE, fetchImpl: Fetch = defaultFetch): Promise<Release> {
  const url = `${base}${version}/manifest.toml`;
  const res = await get(url, fetchImpl);
  if (!res) throw new ReleaseError("unreachable", { url, detail: "HTTP 404" });
  const release = parseManifest(await res.text());
  if (release.version !== version) throw new ReleaseError("badManifest", { detail: `version ${release.version}, listed as ${version}` });
  return release;
}

async function sha256Hex(bytes: Uint8Array): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", bytes as Uint8Array<ArrayBuffer>);
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

/** Whether `bytes` are the file the manifest lists (size and SHA-256). */
export async function isListedFile(f: { size: number; sha256: string }, bytes: Uint8Array): Promise<boolean> {
  return bytes.length === f.size && (await sha256Hex(bytes)) === f.sha256;
}

/** The files a build needs downloaded: the flash set on an ESP board, else the ELF. */
export function buildFiles(build: ReleaseBuild): Array<{ file: string; sha256: string; size: number }> {
  return build.flash.length > 0 ? build.flash : [{ file: build.file, sha256: build.sha256, size: build.size }];
}

/**
 * Downloads one file of `version` and checks it against the manifest.
 * `onBytes` gets the bytes received so far.
 */
export async function fetchFile(
  version: string,
  f: { file: string; sha256: string; size: number },
  onBytes: (n: number) => void = () => {},
  base = FIRMWARE_BASE,
  fetchImpl: Fetch = defaultFetch,
): Promise<Uint8Array> {
  const url = `${base}${version}/${f.file}`;
  const res = await get(url, fetchImpl);
  if (!res) throw new ReleaseError("download", { file: f.file, detail: "HTTP 404" });
  let bytes: Uint8Array;
  if (res.body) {
    const parts: Uint8Array[] = [];
    let n = 0;
    const reader = res.body.getReader();
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      parts.push(value);
      n += value.length;
      if (n > f.size) throw new ReleaseError("mismatch", { file: f.file });
      onBytes(n);
    }
    bytes = new Uint8Array(n);
    let at = 0;
    for (const p of parts) {
      bytes.set(p, at);
      at += p.length;
    }
  } else {
    bytes = new Uint8Array(await res.arrayBuffer());
    onBytes(bytes.length);
  }
  if (!(await isListedFile(f, bytes))) throw new ReleaseError("mismatch", { file: f.file });
  return bytes;
}

export type PreparedProblem = { kind: "pico"; problem: FirmwareProblem } | { kind: "esp"; problem: EspSetProblem } | { kind: "idMismatch"; embedded: string; id: string };

/** A build read and checked against a board, ready to flash. */
export interface Prepared {
  id: string;
  regions: FlashRegion[];
  /** Total bytes written. */
  bytes: number;
  esp?: NonNullable<FlashRequest["firmware"]>["esp"];
  /** Reasons not to flash it to the board; empty when it may be. */
  problems: PreparedProblem[];
}

/**
 * Turns the downloaded files of `build` into the regions to write and checks
 * them against `profile`, with the same readers as a picked file. `files`
 * maps each file name of `buildFiles(build)` to its verified bytes.
 */
export async function prepareBuild(release: Release, build: ReleaseBuild, files: ReadonlyMap<string, Uint8Array>, profile: BoardProfile): Promise<Prepared> {
  const need = (name: string) => {
    const b = files.get(name);
    if (!b) throw new ReleaseError("download", { file: name, detail: "missing" });
    return b;
  };
  if (build.flash.length > 0) {
    try {
      const set = await readEspSet(
        [{ name: "manifest.toml", bytes: new TextEncoder().encode(release.manifestText) }, ...build.flash.map((f) => ({ name: f.file, bytes: need(f.file) }))],
        profile.name,
      );
      const regions = espSetRegions(set);
      return {
        id: build.id,
        regions,
        bytes: regions.reduce((n, r) => n + r.bytes.length, 0),
        esp: { flashSize: set.flashSize, revision: set.revision },
        problems: [
          ...(set.id !== build.id ? [{ kind: "idMismatch" as const, embedded: set.id, id: build.id }] : []),
          ...checkEspSet(set, profile).map((problem) => ({ kind: "esp" as const, problem })),
        ],
      };
    } catch (err) {
      if (err instanceof EspSetError) throw new ReleaseError("badManifest", { detail: `${err.code} ${JSON.stringify(err.params)}` });
      throw err;
    }
  }
  let image;
  try {
    image = readFirmware(need(build.file));
  } catch (err) {
    if (err instanceof FirmwareError) throw new ReleaseError("badManifest", { detail: `${build.file}: ${err.message}` });
    throw err;
  }
  const regions = firmwareRegions(image);
  // The Pico binary info carries the build name and `<profile>/<variant>`.
  const embedded = image.build && image.id ? `${image.build}/${image.id}` : null;
  return {
    id: build.id,
    regions,
    bytes: regions.reduce((n, r) => n + r.bytes.length, 0),
    problems: [
      ...(embedded !== null && embedded !== build.id ? [{ kind: "idMismatch" as const, embedded, id: build.id }] : []),
      ...checkFirmware(image, profile).map((problem) => ({ kind: "pico" as const, problem })),
    ],
  };
}
