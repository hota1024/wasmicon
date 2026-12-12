// Firmware state: the releases this deployment serves, the builds downloaded into the browser, and the build Studio last flashed to each board.
//
// Downloaded files live in the browser's Cache Storage under their URL, so an
// installed build survives a reload; they are checked against the manifest
// again whenever they are read back. A build is "prepared" once its files are
// read and checked against the board: then its regions are in memory, and
// Flash can start the flasher inside the click, which the browser's port
// and device choosers need (features/device/flash.ts).
//
// "On the board" is the build Studio flashed in this session, kept in memory
// only: Studio does not read the board, so after a reload it is unknown
// again (docs/firmware-manager.md §6).

import { create } from "zustand";
import { persist } from "zustand/middleware";
import { profileByName } from "../../core/boards";
import {
  FIRMWARE_BASE,
  type Prepared,
  type Release,
  ReleaseError,
  buildFiles,
  fetchFile,
  isListedFile,
  loadIndex,
  loadRelease,
  prepareBuild,
} from "../../core/firmware/release";
import { flashFirmware, useFlash } from "../device";
import { type BuildRef, refOf } from "./catalog";

/** A reason something failed, translated by the view (`firmware:release.error.<code>`). */
export interface Failure {
  code: string;
  params: Record<string, string>;
}

export type Load<T> = { status: "loading" } | { status: "ready"; value: T } | { status: "failed"; error: Failure };

function failure(err: unknown): Failure {
  if (err instanceof ReleaseError) return { code: err.code, params: err.params };
  return { code: "other", params: { detail: err instanceof Error ? err.message : String(err) } };
}

const CACHE = "studio-firmware-v1";
/** Where files go when the browser has no Cache Storage (tests). */
const memory = new Map<string, Uint8Array>();

const urlOf = (version: string, file: string) => new URL(`${FIRMWARE_BASE}${version}/${file}`, globalThis.location?.href ?? "http://localhost/").href;

async function readCached(url: string): Promise<Uint8Array | null> {
  if (typeof caches === "undefined") return memory.get(url) ?? null;
  const res = await (await caches.open(CACHE)).match(url);
  return res ? new Uint8Array(await res.arrayBuffer()) : null;
}

async function writeCached(url: string, bytes: Uint8Array): Promise<void> {
  if (typeof caches === "undefined") {
    memory.set(url, bytes);
    return;
  }
  await (await caches.open(CACHE)).put(url, new Response(bytes as Uint8Array<ArrayBuffer>));
}

async function dropCached(urls: string[]): Promise<void> {
  if (typeof caches === "undefined") {
    for (const u of urls) memory.delete(u);
    return;
  }
  const cache = await caches.open(CACHE);
  await Promise.all(urls.map((u) => cache.delete(u)));
}

/** Release builds whose flash this store started, by build ID. */
const started = new Map<string, BuildRef>();

let loadingIndex: Promise<string[]> | null = null;
const loadingReleases = new Map<string, Promise<Release | null>>();

interface FirmwareState {
  /** The published versions, newest first (empty: none published). */
  index: Load<string[]> | null;
  releases: Record<string, Load<Release>>;
  /** Builds downloaded into the browser (persisted). */
  installed: BuildRef[];
  /** Download progress (0..1) by build ID. */
  installing: Record<string, number>;
  /** Why the last install of a build failed, by build ID. */
  installError: Record<string, Failure>;
  /** Builds read back and checked against their board, by build ID. */
  prepared: Record<string, Load<Prepared>>;
  /** The build Studio last flashed to each profile in this session. */
  onBoard: Record<string, BuildRef>;

  loadIndex(force?: boolean): Promise<string[]>;
  loadRelease(version: string): Promise<Release | null>;
  isInstalled(id: string): boolean;
  install(ref: BuildRef): Promise<void>;
  prepare(ref: BuildRef): Promise<void>;
  remove(ref: BuildRef): Promise<void>;
  /** Starts the flash of a prepared build. Call it from the click itself. */
  flash(ref: BuildRef): void;
  forget(profile: string): void;
}

/** The build of `ref` in its release, or null when the release does not have it. */
async function releaseBuild(get: () => FirmwareState, ref: BuildRef) {
  const release = await get().loadRelease(ref.version);
  const build = release?.builds.find((b) => b.id === ref.id);
  if (!release || !build) throw new ReleaseError("badManifest", { detail: `${ref.id} is not in the release` });
  return { release, build };
}

export const useFirmware = create<FirmwareState>()(
  persist(
    (set, get) => ({
      index: null,
      releases: {},
      installed: [],
      installing: {},
      installError: {},
      prepared: {},
      onBoard: {},

      loadIndex(force = false) {
        const cur = get().index;
        if (cur?.status === "ready" && !force) return Promise.resolve(cur.value);
        if (loadingIndex) return loadingIndex;
        if (cur?.status === "failed" && !force) return Promise.resolve([]);
        set({ index: { status: "loading" } });
        loadingIndex = loadIndex()
          .then((versions) => {
            set({ index: { status: "ready", value: versions } });
            return versions;
          })
          .catch((err: unknown) => {
            set({ index: { status: "failed", error: failure(err) } });
            return [] as string[];
          })
          .finally(() => {
            loadingIndex = null;
          });
        return loadingIndex;
      },

      loadRelease(version) {
        const cur = get().releases[version];
        if (cur?.status === "ready") return Promise.resolve(cur.value);
        // One request per version at a time: the view and an install may ask together.
        const running = loadingReleases.get(version);
        if (running) return running;
        set((s) => ({ releases: { ...s.releases, [version]: { status: "loading" } } }));
        const p = loadRelease(version)
          .then((release) => {
            set((s) => ({ releases: { ...s.releases, [version]: { status: "ready", value: release } } }));
            return release;
          })
          .catch((err: unknown) => {
            set((s) => ({ releases: { ...s.releases, [version]: { status: "failed", error: failure(err) } } }));
            return null;
          })
          .finally(() => loadingReleases.delete(version));
        loadingReleases.set(version, p);
        return p;
      },

      isInstalled: (id) => get().installed.some((b) => b.id === id),

      async install(ref) {
        if (ref.id in get().installing) return;
        set((s) => {
          const { [ref.id]: _old, ...installError } = s.installError;
          return { installing: { ...s.installing, [ref.id]: 0 }, installError };
        });
        try {
          const { build } = await releaseBuild(get, ref);
          const files = buildFiles(build);
          const total = files.reduce((n, f) => n + f.size, 0);
          let before = 0;
          for (const f of files) {
            const bytes = await fetchFile(ref.version, f, (n) =>
              set((s) => ({ installing: { ...s.installing, [ref.id]: (before + n) / total } })),
            );
            await writeCached(urlOf(ref.version, f.file), bytes);
            before += f.size;
          }
          set((s) => ({ installed: [...s.installed.filter((b) => b.id !== ref.id), refOf(build)] }));
          await get().prepare(ref);
        } catch (err) {
          set((s) => ({ installError: { ...s.installError, [ref.id]: failure(err) } }));
        } finally {
          set((s) => {
            const { [ref.id]: _done, ...installing } = s.installing;
            return { installing };
          });
        }
      },

      async prepare(ref) {
        const cur = get().prepared[ref.id];
        if (cur && cur.status !== "failed") return;
        set((s) => ({ prepared: { ...s.prepared, [ref.id]: { status: "loading" } } }));
        try {
          const profile = profileByName(ref.profile);
          if (!profile) throw new ReleaseError("badManifest", { detail: `unknown board ${ref.profile}` });
          const { release, build } = await releaseBuild(get, ref);
          const files = new Map<string, Uint8Array>();
          for (const f of buildFiles(build)) {
            const bytes = await readCached(urlOf(ref.version, f.file));
            if (!bytes || !(await isListedFile(f, bytes))) {
              // Gone from the cache or changed: the build is no longer installed,
              // and its card says why next to Install.
              const why = failure(new ReleaseError("mismatch", { file: f.file }));
              set((s) => ({ installed: s.installed.filter((b) => b.id !== ref.id), installError: { ...s.installError, [ref.id]: why } }));
              throw new ReleaseError("mismatch", { file: f.file });
            }
            files.set(f.file, bytes);
          }
          const value = await prepareBuild(release, build, files, profile);
          set((s) => ({ prepared: { ...s.prepared, [ref.id]: { status: "ready", value } } }));
        } catch (err) {
          set((s) => ({ prepared: { ...s.prepared, [ref.id]: { status: "failed", error: failure(err) } } }));
        }
      },

      async remove(ref) {
        const build = (await get().loadRelease(ref.version))?.builds.find((b) => b.id === ref.id);
        if (build) await dropCached(buildFiles(build).map((f) => urlOf(ref.version, f.file)));
        set((s) => {
          const { [ref.id]: _p, ...prepared } = s.prepared;
          return { installed: s.installed.filter((b) => b.id !== ref.id), prepared };
        });
      },

      flash(ref) {
        const p = get().prepared[ref.id];
        if (p?.status !== "ready" || p.value.problems.length > 0) return;
        const busy = useFlash.getState().status;
        if (busy === "flashing" || busy === "building") return;
        started.set(ref.id, ref);
        // Synchronous up to the flasher: the browser's choosers need the click.
        // The flash names itself with the build ID (useFlash's `firmware`),
        // which the subscription below follows through a BOOTSEL retry.
        void flashFirmware(ref.profile, p.value.regions, ref.id, p.value.esp);
      },

      forget: (profile) =>
        set((s) => {
          const { [profile]: _gone, ...onBoard } = s.onBoard;
          return { onBoard };
        }),
    }),
    {
      // The simulated catalog kept made-up builds under "studio.firmware.installed".
      name: "studio.firmware.v2",
      partialize: (s) => ({ installed: s.installed }),
      onRehydrateStorage: () => () => {
        try {
          globalThis.localStorage?.removeItem("studio.firmware.installed");
        } catch {
          // No storage: nothing to clean up.
        }
      },
    },
  ),
);

// A release build's flash that ends written makes it the board's build.
useFlash.subscribe((s, prev) => {
  if (s.status !== "done" || prev.status === "done" || !s.firmware) return;
  const ref = started.get(s.firmware);
  if (!ref || s.board !== ref.profile) return;
  started.delete(s.firmware);
  useFirmware.setState((st) => ({ onBoard: { ...st.onBoard, [ref.profile]: ref } }));
});
