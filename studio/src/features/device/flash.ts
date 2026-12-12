// The Flash action: build if the sources changed, check the app slot, then hand the module to the (simulated) flasher.

import i18n from "i18next";
import { create } from "zustand";
import { boardLabel, profileByName } from "../../core/boards";
import { detectLanguage } from "../../core/build/types";
import type { FlashProgress, Flasher } from "../../core/device/types";
import { SimulatedFlasher } from "../../core/device/simulated";
import { useProject } from "../../state/project";
import { useWorkbench } from "../../state/workbench";
import { ensureBuilt } from "../build";

export type FlashStatus = "idle" | "building" | "flashing" | "done" | "failed" | "cancelled";

export interface FlashState {
  status: FlashStatus;
  progress: FlashProgress | null;
  /** Translated reason when status is "failed". */
  error: string | null;
  board: string | null;
  size: number | null;
  /** Whether the last flash only simulated the transfer. */
  simulated: boolean;
  finishedAt: number | null;
}

const idle: FlashState = {
  status: "idle",
  progress: null,
  error: null,
  board: null,
  size: null,
  simulated: true,
  finishedAt: null,
};

export const useFlash = create<FlashState>()(() => ({ ...idle }));

/** Every board is flashed by the simulated flasher in this version (core/device/simulated.ts). */
const flasher: Flasher = new SimulatedFlasher();

let controller: AbortController | null = null;

const set = (p: Partial<FlashState>) => useFlash.setState(p);
const fail = (error: string) => set({ status: "failed", error, progress: null, finishedAt: Date.now() });

export function isFlashing(): boolean {
  const s = useFlash.getState().status;
  return s === "building" || s === "flashing";
}

/** Builds when needed and flashes the module to the selected board's app slot. */
export async function flashApp(): Promise<void> {
  if (isFlashing()) return;
  const { fs } = useProject.getState();
  const board = useWorkbench.getState().board;
  if (!fs) return;
  set({ ...idle, status: "building", board, simulated: flasher.simulated });

  // A Rust project cannot be built here, so say so before attempting a build.
  if ((await detectLanguage(fs)) === "rust") return fail(i18n.t("device:error.rust"));

  const built = await ensureBuilt();
  if (!built.ok || !built.wasm) {
    useWorkbench.getState().showPanel("problems");
    return fail(i18n.t("device:error.build"));
  }
  const wasm = built.wasm;
  set({ size: wasm.length });

  const profile = profileByName(board);
  if (!profile) return fail(i18n.t("device:error.unknownBoard", { board }));
  if (profile.appSlotBytes !== null && wasm.length > profile.appSlotBytes) {
    return fail(
      i18n.t("device:error.tooLarge", { size: wasm.length, slot: profile.appSlotBytes, board: boardLabel(board) }),
    );
  }

  let wiring: string | undefined;
  try {
    if (await fs.exists("wasmicon.toml")) wiring = await fs.readText("wasmicon.toml");
  } catch {
    // The wiring table is optional for the flash itself.
  }

  controller = new AbortController();
  set({ status: "flashing" });
  try {
    await flasher.flash({ board, wasm, wiring }, (progress) => set({ progress }), controller.signal);
    set({ status: "done", finishedAt: Date.now() });
  } catch (err) {
    if (err instanceof DOMException && err.name === "AbortError") {
      set({ status: "cancelled", progress: null, finishedAt: Date.now() });
    } else {
      fail(i18n.t("device:error.flash", { message: err instanceof Error ? err.message : String(err) }));
    }
  } finally {
    controller = null;
  }
}

export function cancelFlash(): void {
  controller?.abort();
}

// A flash result belongs to the project it was made from.
useProject.subscribe((s, prev) => {
  if (s.meta?.id !== prev.meta?.id && !isFlashing()) useFlash.setState({ ...idle });
});
