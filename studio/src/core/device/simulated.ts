// A Flasher that sends nothing: it walks through the stages with delays so the UI can be exercised.
//
// It still checks what can be checked without a device: that the board
// exists and that the app fits the board's app slot (sizes from the profile).

import { profileByName } from "../boards";
import type { FlashProgress, FlashRequest, Flasher } from "./types";

function sleep(ms: number, signal?: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    const t = setTimeout(resolve, ms);
    signal?.addEventListener("abort", () => {
      clearTimeout(t);
      reject(new DOMException("aborted", "AbortError"));
    });
  });
}

export class SimulatedFlasher implements Flasher {
  readonly simulated = true;

  constructor(private readonly stepMs = 120) {}

  async flash(req: FlashRequest, onProgress: (p: FlashProgress) => void, signal?: AbortSignal): Promise<void> {
    const profile = profileByName(req.board);
    if (!profile) throw new Error(`unknown board \`${req.board}\``);
    const size = req.firmware?.bytes.length ?? req.wasm?.length ?? 0;
    if (req.wasm && profile.appSlotBytes !== null && req.wasm.length > profile.appSlotBytes) {
      throw new Error(`does not fit in the ${profile.name} slot (${req.wasm.length} B > ${profile.appSlotBytes} B)`);
    }
    const tool = profile.flasher === "espflash" ? "esptool" : "PICOBOOT";
    const what = req.firmware ? `firmware ${req.firmware.version}` : "app slot";
    const stages: Array<[FlashProgress["stage"], string, number]> = [
      ["pack", `pack ${what} (${size} B)`, 1],
      ["connect", `connect to ${profile.name} over ${tool}`, 2],
      ["erase", `erase ${what}`, 2],
      ["write", `write ${what}`, 6],
      ["verify", "verify", 2],
      ["reset", "reset the board", 1],
    ];
    for (const [stage, message, steps] of stages) {
      for (let i = 0; i < steps; i++) {
        onProgress({ stage, fraction: i / steps, message });
        await sleep(this.stepMs, signal);
      }
      onProgress({ stage, fraction: 1, message });
    }
    onProgress({ stage: "done", fraction: 1, message: "done" });
  }
}
