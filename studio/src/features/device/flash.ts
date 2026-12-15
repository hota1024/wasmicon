// Writing to the board: Deploy (build if needed, plan the deploy as `wasmicon deploy` does, write the app and
// config slots and reset) and the firmware flash, both through the board's flasher.
//
// The real path picks the flasher from the board profile: esptool-js over
// Web Serial for an espflash board (./esp), PICOBOOT over WebUSB for a
// picotool board (./rp2). The simulated path (`device.deploySimulated`) runs
// the same build, check and plan but sends nothing, and says so everywhere.
//
// The browser shows its port chooser only during a click, so everything up
// to choosing the ESP port runs synchronously in the click handler, before
// the build's first await.

import i18n from "i18next";
import { create } from "zustand";
import { type BoardProfile, boardLabel, profileByName } from "../../core/boards";
import { detectLanguage } from "../../core/build/types";
import { SimulatedFlasher } from "../../core/device/simulated";
import {
  type FlashProgress,
  type FlashRegion,
  type FlashRequest,
  type Flasher,
  hasWebSerial,
  hasWebUsb,
} from "../../core/device/types";
import { planDeploy } from "../../core/pack";
import { useProject } from "../../state/project";
import { useWorkbench } from "../../state/workbench";
import { ensureBuilt } from "../build";
import { DeviceError, isAbortError, messageOf } from "./errors";
import { EspFlasher, leaseEspPort } from "./esp";
import { type GestureKind, Rp2FlashError, Rp2Flasher } from "./rp2";

export type FlashStatus = "idle" | "building" | "flashing" | "done" | "failed" | "cancelled";

export interface FlashState {
  status: FlashStatus;
  progress: FlashProgress | null;
  /** Translated reason when status is "failed". */
  error: string | null;
  /** The check's findings when it refused the app. */
  problems: string[];
  /** The `wasmicon check --board` report when the check refused the app. */
  check: string[];
  /** The deploy plan's summary lines (slot, roles, buses, uart). */
  summary: string[];
  /**
   * What `deploy` would read from the board's firmware before writing (a
   * `[firmware]` pin, `[runtime] jit`). The Studio does not read the board,
   * so these are only shown.
   */
  unchecked: { pin: string | null; jit: boolean };
  board: string | null;
  /** Size of the built module. */
  size: number | null;
  /** Whether this flash only simulates the transfer. */
  simulated: boolean;
  /** Whether Cancel still leaves the board as it was. */
  cancellable: boolean;
  /** Set when the RP2350 flasher needs a click to show the browser's device chooser. */
  gesture: GestureKind | null;
  /** The firmware this flash writes (its name as `flashFirmware` got it); null for an app. Kept across a retry. */
  firmware: string | null;
  /** Whether Run started this deploy, so the Console is opened once the board is written. */
  run: boolean;
  finishedAt: number | null;
}

const idle: FlashState = {
  status: "idle",
  progress: null,
  error: null,
  problems: [],
  check: [],
  summary: [],
  unchecked: { pin: null, jit: false },
  board: null,
  size: null,
  simulated: false,
  cancellable: true,
  gesture: null,
  firmware: null,
  run: false,
  finishedAt: null,
};

export const useFlash = create<FlashState>()(() => ({ ...idle }));

export type FlashMode = "device" | "simulated";

export interface DeployOptions {
  /**
   * Runs once the board is written and reset, also when the write finishes
   * only after the click an RP2350 asks for (`grantAndRetry`). Never after a
   * simulated deploy, a failure or a cancel.
   */
  after?: () => Promise<void>;
}

/**
 * Which flasher writes `profile`, or the device-namespace error key that says
 * why none can. `webSerial` and `webUsb` say what the browser has.
 */
export function flasherKind(
  profile: BoardProfile | undefined,
  mode: FlashMode,
  env: { webSerial: boolean; webUsb: boolean },
): { kind: "simulated" | "esp" | "rp2" } | { error: string } {
  if (!profile) return { error: "unknownBoard" };
  if (mode === "simulated") return { kind: "simulated" };
  switch (profile.flasher) {
    case "espflash":
      return env.webSerial ? { kind: "esp" } : { error: "noWebSerial" };
    case "picotool":
      return env.webUsb ? { kind: "rp2" } : { error: "noWebUsb" };
    default:
      return { error: "noFlasher" };
  }
}

/** Stages after which stopping an ESP flash would leave a half-written slot (esp/index.ts). */
const ESP_CANCELLABLE: ReadonlySet<FlashProgress["stage"]> = new Set(["pack", "connect"]);

/** Kept across flashes: it remembers the board's serial number for the BOOTSEL step. */
const rp2 = new Rp2Flasher();

let controller: AbortController | null = null;
/** The last request, so a flash interrupted for a click can run again with it. */
let lastRequest: FlashRequest | null = null;
/** What runs once the last request is written (Run opens the Console); kept with it for the retry. */
let lastAfter: (() => Promise<void>) | null = null;

const set = (p: Partial<FlashState>) => useFlash.setState(p);
const fail = (error: string, extra: Partial<FlashState> = {}) =>
  set({ status: "failed", error, progress: null, finishedAt: Date.now(), ...extra });

export function isFlashing(): boolean {
  const s = useFlash.getState().status;
  return s === "building" || s === "flashing";
}

/**
 * Builds when needed, checks and packs the app as `wasmicon deploy` does,
 * writes its slots and resets the board. Call it straight from the click (or
 * key press) handler.
 */
export function deployApp(mode: FlashMode = "device", options: DeployOptions = {}): Promise<void> {
  if (isFlashing()) return Promise.resolve();
  const { fs } = useProject.getState();
  if (!fs) return Promise.resolve();
  const board = useWorkbench.getState().board;
  const label = boardLabel(board);
  const profile = profileByName(board);

  const choice = flasherKind(profile, mode, { webSerial: hasWebSerial(), webUsb: hasWebUsb() });
  if ("error" in choice) {
    set({ ...idle, board, simulated: mode === "simulated" });
    fail(i18n.t(`device:error.${choice.error}`, { board: label }));
    return Promise.resolve();
  }
  // Synchronous up to here: leaseEspPort may call requestPort, which needs this click.
  const flasher: Flasher =
    choice.kind === "simulated" ? new SimulatedFlasher() : choice.kind === "esp" ? new EspFlasher(leaseEspPort()) : rp2;
  // A simulated write reaches no board, so nothing may follow it as if one had.
  const after = flasher.simulated ? null : (options.after ?? null);
  lastAfter = null;
  set({ ...idle, status: "building", board, simulated: flasher.simulated, run: after !== null });
  return buildAndFlash(flasher, board, after);
}

/**
 * Flashes a firmware (core/firmware has read and checked it) to the selected
 * board, with the same progress, cancel and click flow as an app: an RP2350
 * image over PICOBOOT, or an ESP flash set from a release (bootloader,
 * partition table, app image) with esptool-js, where `esp` says what to
 * check against the chip first. Call it straight from the click handler.
 */
export function flashFirmware(
  board: string,
  regions: FlashRegion[],
  name: string,
  esp?: NonNullable<FlashRequest["firmware"]>["esp"],
): Promise<void> {
  if (isFlashing()) return Promise.resolve();
  const profile = profileByName(board);
  const choice = flasherKind(profile, "device", { webSerial: hasWebSerial(), webUsb: hasWebUsb() });
  const size = regions.reduce((n, r) => n + r.bytes.length, 0);
  set({ ...idle, board, simulated: false, size, firmware: name, summary: [i18n.t("device:firmware.summary", { name, board: boardLabel(board) })] });
  if ("error" in choice) {
    fail(i18n.t(`device:error.${choice.error}`, { board: boardLabel(board) }));
    return Promise.resolve();
  }
  if (choice.kind === "simulated") {
    fail(i18n.t("device:firmware.noFlasher", { board: boardLabel(board) }));
    return Promise.resolve();
  }
  lastRequest = { board, regions, firmware: { version: name, bytes: new Uint8Array(0), ...(esp ? { esp } : {}) } };
  lastAfter = null;
  // The click that started this is recent: leaseEspPort and Rp2Flasher may
  // show the browser's chooser.
  return runFlasher(choice.kind === "esp" ? new EspFlasher(leaseEspPort()) : rp2, lastRequest);
}

async function buildAndFlash(flasher: Flasher, board: string, after: (() => Promise<void>) | null): Promise<void> {
  const { fs } = useProject.getState();
  if (!fs) return fail(i18n.t("device:error.build"));

  // A Rust project cannot be built here, so say so before attempting a build.
  if ((await detectLanguage(fs)) === "rust") return fail(i18n.t("device:error.rust"));

  const built = await ensureBuilt();
  if (!built.ok || !built.wasm) {
    useWorkbench.getState().showPanel("problems");
    return fail(i18n.t("device:error.build"));
  }
  set({ size: built.wasm.length });

  // The open editor's text is what the user sees, so it wins over the file.
  const project = useProject.getState();
  let manifest: string | null = project.buffers["wasmicon.toml"]?.text ?? null;
  if (manifest === null) {
    try {
      if (await fs.exists("wasmicon.toml")) manifest = await fs.readText("wasmicon.toml");
    } catch {
      manifest = null;
    }
  }

  let plan;
  try {
    plan = await planDeploy(built.wasm, manifest, board);
  } catch (err) {
    return fail(i18n.t("device:error.plan", { message: messageOf(err) }));
  }
  set({ summary: plan.summary, unchecked: { pin: plan.pin, jit: plan.jit } });
  if (!plan.ok) {
    return fail(i18n.t("device:error.check", { board: boardLabel(board) }), {
      problems: plan.problems,
      check: plan.check,
    });
  }

  lastRequest = { board, regions: plan.regions };
  lastAfter = after;
  await runFlasher(flasher, lastRequest);
}

async function runFlasher(flasher: Flasher, req: FlashRequest): Promise<void> {
  const esp = flasher instanceof EspFlasher;
  controller = new AbortController();
  set({ status: "flashing", error: null, gesture: null, cancellable: true });
  try {
    await flasher.flash(
      req,
      (progress) => set({ progress, cancellable: !esp || ESP_CANCELLABLE.has(progress.stage) }),
      controller.signal,
    );
    set({ status: "done", finishedAt: Date.now(), cancellable: true });
  } catch (err) {
    if (isAbortError(err)) {
      set({ status: "cancelled", progress: null, finishedAt: Date.now(), cancellable: true });
    } else {
      fail(describeError(err), {
        cancellable: true,
        gesture: err instanceof Rp2FlashError && err.code === "needs-gesture" ? (err.gesture ?? "pair") : null,
      });
    }
  } finally {
    controller = null;
  }
  // Only a request that was written; a retry after a click comes back here with the same request.
  if (useFlash.getState().status === "done" && lastRequest === req && lastAfter) {
    const after = lastAfter;
    lastAfter = null;
    await after();
  }
}

/** A translated, readable reason for a flasher's failure. */
export function describeError(err: unknown): string {
  if (err instanceof DeviceError) return i18n.t(`device:error.${err.key}`, err.params);
  if (err instanceof Rp2FlashError) {
    const key = err.code === "needs-gesture" ? `needs-gesture-${err.gesture ?? "pair"}` : err.code;
    return i18n.t(`device:rp2.${key}`, { detail: err.message });
  }
  return i18n.t("device:error.flash", { message: messageOf(err) });
}

/**
 * Shows the RP2350 device chooser the last flash asked for, then flashes the
 * same request again. Call it straight from the click handler.
 */
export function grantAndRetry(): Promise<void> {
  const { gesture } = useFlash.getState();
  const req = lastRequest;
  if (!gesture || !req || isFlashing()) return Promise.resolve();
  // requestAccess reaches requestDevice before its first await, inside this click.
  const access = rp2.requestAccess(gesture);
  set({ status: "flashing", error: null, gesture: null, progress: null, simulated: false });
  return access.then(
    () => runFlasher(rp2, req),
    (err: unknown) => fail(describeError(err), { gesture: err instanceof Rp2FlashError && err.code === "needs-gesture" ? (err.gesture ?? gesture) : null }),
  );
}

export function cancelFlash(): void {
  if (useFlash.getState().cancellable) controller?.abort();
}

// A flash result belongs to the project it was made from.
useProject.subscribe((s, prev) => {
  if (s.meta?.id !== prev.meta?.id && !isFlashing()) {
    lastRequest = null;
    lastAfter = null;
    useFlash.setState({ ...idle });
  }
});
