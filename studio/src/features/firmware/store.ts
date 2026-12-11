// Firmware state: installed builds (kept in localStorage), simulated install and flash progress, and what each board runs.
//
// Install and flash run here rather than in the view, so they continue when
// the side bar switches views and the status bar and commands see them.
// "On the board" is kept in memory only: after a reload nothing has been
// read from the board, so it is unknown again (docs/firmware-manager.md §6).

import { create } from "zustand";
import { persist } from "zustand/middleware";
import { SimulatedFlasher } from "../../core/device/simulated";
import type { FlashProgress } from "../../core/device/types";
import type { FirmwareBuild } from "./catalog";

export interface FlashState {
  build: FirmwareBuild;
  progress: FlashProgress | null;
  error: string | null;
}

interface FirmwareState {
  installed: FirmwareBuild[];
  /** Download progress (0..1) by build ID. */
  installing: Record<string, number>;
  /** The flash in progress or last failed, by profile. */
  flashing: Record<string, FlashState>;
  /** The build last flashed to each profile in this session. */
  onBoard: Record<string, FirmwareBuild>;

  isInstalled(id: string): boolean;
  install(build: FirmwareBuild): Promise<void>;
  remove(id: string): void;
  flash(build: FirmwareBuild): Promise<void>;
  forget(profile: string): void;
  dismissFlash(profile: string): void;
}

const INSTALL_STEPS = 12;
const INSTALL_STEP_MS = 90;
/** A stand-in image: only its size reaches the simulated flasher. */
const IMAGE_BYTES = 4096;

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

export const useFirmware = create<FirmwareState>()(
  persist(
    (set, get) => ({
      installed: [],
      installing: {},
      flashing: {},
      onBoard: {},

      isInstalled: (id) => get().installed.some((b) => b.id === id),

      async install(build) {
        if (get().isInstalled(build.id) || build.id in get().installing) return;
        for (let i = 0; i <= INSTALL_STEPS; i++) {
          set((s) => ({ installing: { ...s.installing, [build.id]: i / INSTALL_STEPS } }));
          if (i < INSTALL_STEPS) await sleep(INSTALL_STEP_MS);
        }
        set((s) => {
          const { [build.id]: _done, ...installing } = s.installing;
          return { installing, installed: [...s.installed.filter((b) => b.id !== build.id), build] };
        });
      },

      remove: (id) => set((s) => ({ installed: s.installed.filter((b) => b.id !== id) })),

      async flash(build) {
        const profile = build.profile;
        const busy = get().flashing[profile];
        if (busy && !busy.error && busy.progress?.stage !== "done") return;
        const update = (f: Partial<FlashState>) =>
          set((s) => ({ flashing: { ...s.flashing, [profile]: { build, progress: null, error: null, ...s.flashing[profile], ...f } } }));
        set((s) => ({ flashing: { ...s.flashing, [profile]: { build, progress: null, error: null } } }));
        try {
          await new SimulatedFlasher().flash(
            { board: profile, regions: [], firmware: { version: build.version, bytes: new Uint8Array(IMAGE_BYTES) } },
            (progress) => update({ progress }),
          );
          set((s) => {
            const { [profile]: _done, ...flashing } = s.flashing;
            return { flashing, onBoard: { ...s.onBoard, [profile]: build } };
          });
        } catch (e) {
          update({ error: e instanceof Error ? e.message : String(e) });
        }
      },

      forget: (profile) =>
        set((s) => {
          const { [profile]: _gone, ...onBoard } = s.onBoard;
          return { onBoard };
        }),

      dismissFlash: (profile) =>
        set((s) => {
          const { [profile]: _gone, ...flashing } = s.flashing;
          return { flashing };
        }),
    }),
    {
      name: "studio.firmware.installed",
      partialize: (s) => ({ installed: s.installed }),
    },
  ),
);
