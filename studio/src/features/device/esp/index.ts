// ESP32 flasher: writes the app slot and the config slot with esptool-js over Web Serial, then resets into the app.
//
// It does what `wasmicon deploy` does for an espflash board
// (tools/wasmicon-cli/src/deploy.rs, `write_slot`): each region at its flash
// offset, in order (app slot, then config slot), flash mode, frequency and
// size kept as they are, and one hard reset after the last region so the app
// starts once. espflash needs one call per file; esptool-js writes every
// region in one session, so the CLI's merging of nearby regions has no use
// here. A failed write leaves the board as the CLI describes it: failing in
// the app slot leaves nothing after it written, and failing after the app
// slot leaves the new app with the previous wiring table, so the board is
// then not reset.
//
// esptool-js is loaded on the first flash (dynamic import) to keep it out of
// the main chunk.

import type { FlashOptions } from "esptool-js";
import { type BoardProfile, profileByName } from "../../../core/boards";
import type { FlashProgress, FlashRegion, FlashRequest, Flasher } from "../../../core/device/types";
import type { WebSerialPort } from "../../terminal/serial";
import { DeviceError, abortError, messageOf } from "../errors";
import { md5Hex } from "./md5";
import type { PortLease } from "./port";

export { leaseEspPort } from "./port";

/** The part of esptool-js's Transport used here. */
export interface TransportLike {
  setRTS(state: boolean): Promise<void>;
  setDTR(state: boolean): Promise<void>;
  disconnect(): Promise<void>;
}

/** The part of esptool-js's ESPLoader used here. */
export interface LoaderLike {
  chip: { CHIP_NAME: string; getChipRevision?(loader: never): Promise<number> };
  main(mode?: "default_reset"): Promise<string>;
  writeFlash(options: FlashOptions): Promise<void>;
  /** The SPI flash's JEDEC ID; its third byte is log2 of the size. */
  readFlashId(): Promise<number>;
}

export interface LoaderTerminal {
  clean(): void;
  write(data: string): void;
  writeLine(data: string): void;
}

/** What the flasher takes from esptool-js; tests pass a fake. */
export interface Esptool {
  newTransport(port: WebSerialPort): TransportLike;
  newLoader(transport: TransportLike, terminal: LoaderTerminal): LoaderLike;
}

/**
 * The ROM loader's speed. The USB-Serial-JTAG port ignores the rate, and
 * keeping the loader at the ROM's rate skips the port reopen that changing it
 * needs (which can reset a board through its EN/IO0 lines).
 */
const BAUD = 115200;

const SECTOR = 4096;

async function loadEsptool(): Promise<Esptool> {
  const m = await import("esptool-js");
  return {
    newTransport: (port) => new m.Transport(port as unknown as ConstructorParameters<typeof m.Transport>[0], false),
    newLoader: (transport, terminal) =>
      new m.ESPLoader({
        transport: transport as InstanceType<typeof m.Transport>,
        baudrate: BAUD,
        romBaudrate: BAUD,
        terminal,
      }),
  };
}

/** "ESP32-S3" (esptool-js) and "esp32s3" (the profile) name the same chip. */
export function normalizeChip(name: string): string {
  return name.toLowerCase().replace(/[^a-z0-9]/g, "");
}

/** Why the regions cannot be written as given, or null. `planDeploy` builds them; this only guards the transfer. */
export function checkRegions(regions: readonly FlashRegion[]): string | null {
  if (regions.length === 0) return "nothing to write";
  const sorted = [...regions].sort((a, b) => a.offset - b.offset);
  for (const r of regions) {
    if (r.offset % SECTOR !== 0) return `the ${r.what} starts at ${hex(r.offset)}, not on a 4 KiB sector`;
    if (r.bytes.length === 0 || r.bytes.length % SECTOR !== 0) {
      return `the ${r.what} is ${r.bytes.length} B, not whole 4 KiB sectors`;
    }
  }
  for (let i = 1; i < sorted.length; i++) {
    const prev = sorted[i - 1] as FlashRegion;
    const cur = sorted[i] as FlashRegion;
    if (prev.offset + prev.bytes.length > cur.offset) return `the ${prev.what} overlaps the ${cur.what}`;
  }
  return null;
}

/** The sectors after the partition table (`nvs`, `phy_init`) that a firmware set never writes. */
const KEEP_FROM = 0x9000;
const KEEP_TO = 0x1_0000;

/**
 * Why a firmware's regions cannot be written to `profile`, or null: they
 * must end at or below the app slot (docs/firmware-manager.md §10) and leave
 * the sectors between the partition table and the app alone.
 * core/firmware/esp-set checks the set first; this guards the transfer.
 */
export function checkFirmwareRegions(regions: readonly FlashRegion[], profile: BoardProfile): string | null {
  const slot = profile.appSlotOffset;
  if (slot === null) return `${profile.name} has no app slot`;
  for (const r of regions) {
    const end = r.offset + r.bytes.length;
    if (end > slot) return `the ${r.what} reaches ${hex(end)}, past the app slot at ${hex(slot)}`;
    if (r.offset < KEEP_TO && end > KEEP_FROM) return `the ${r.what} covers ${hex(KEEP_FROM)}..${hex(KEEP_TO)}`;
  }
  return null;
}

/**
 * Checks the connected chip against a firmware set before writing it: its
 * flash must hold what the bootloader declares, and on the ESP32-P4 its
 * revision must be one the image accepts (the P4 port supports silicon
 * before v3.0 only, docs/TODO.md §8). Other chips' revisions are left to the
 * bootloader, which refuses an image outside its range.
 */
async function checkChip(
  loader: LoaderLike,
  profile: BoardProfile,
  esp: NonNullable<NonNullable<FlashRequest["firmware"]>["esp"]>,
): Promise<void> {
  if (esp.flashSize !== null) {
    const log2 = ((await loader.readFlashId()) >> 16) & 0xff;
    const have = log2 >= 18 && log2 <= 31 ? 2 ** log2 : null;
    if (have !== null && have < esp.flashSize) {
      throw new DeviceError("flashTooSmall", { have: `${have / 2 ** 20} MB`, want: `${esp.flashSize / 2 ** 20} MB`, board: profile.name });
    }
  }
  if (profile.chip === "esp32p4" && loader.chip.getChipRevision) {
    const rev = await loader.chip.getChipRevision(loader as never);
    if (rev < esp.revision.min || rev > esp.revision.max) {
      const v = (n: number) => `v${Math.floor(n / 100)}.${n % 100}`;
      throw new DeviceError("chipRevision", { have: v(rev), min: v(esp.revision.min), max: v(esp.revision.max), board: profile.name });
    }
  }
}

function hex(n: number): string {
  return `0x${n.toString(16)}`;
}

/** Maps a failure to reach the board's ROM loader to a flash error. */
export function connectError(err: unknown): DeviceError {
  const name = err instanceof DOMException ? err.name : err instanceof Error ? err.name : "";
  const detail = messageOf(err);
  // Chrome rejects open() with NetworkError when another program holds the port.
  if (name === "NetworkError") return new DeviceError("portBusy", { detail });
  if (name === "InvalidStateError") return new DeviceError("portOpen", { detail });
  if (/failed to connect/i.test(detail)) return new DeviceError("noLoader", { detail });
  return new DeviceError("connect", { detail });
}

const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

/**
 * Resets the chip into its app: EN low through RTS with IO0 released (DTR
 * low), then EN high. esptool-js 0.7.1's own `after("hard_reset")` only
 * releases RTS, which resets nothing unless RTS was already held.
 */
async function hardReset(t: TransportLike): Promise<void> {
  await t.setDTR(false);
  await t.setRTS(true);
  await sleep(100);
  await t.setRTS(false);
}

export class EspFlasher implements Flasher {
  readonly simulated = false;

  constructor(
    private readonly lease: PortLease,
    private readonly esptool: () => Promise<Esptool> = loadEsptool,
  ) {}

  async flash(req: FlashRequest, onProgress: (p: FlashProgress) => void, signal?: AbortSignal): Promise<void> {
    const profile = profileByName(req.board);
    if (!profile || profile.flasher !== "espflash" || !profile.chip) {
      throw new DeviceError("notEsp", { board: req.board });
    }
    const bad = checkRegions(req.regions) ?? (req.firmware ? checkFirmwareRegions(req.regions, profile) : null);
    if (bad) throw new DeviceError("regions", { detail: bad });
    if (signal?.aborted) throw abortError();

    onProgress({ stage: "connect", fraction: 0, message: "load esptool-js" });
    const esptool = await this.esptool();
    const port = await this.lease.take();
    try {
      await this.session(esptool, port, profile, req, onProgress, signal);
    } finally {
      await this.lease.give(port);
    }
  }

  private async session(
    esptool: Esptool,
    port: WebSerialPort,
    profile: BoardProfile,
    req: FlashRequest,
    onProgress: (p: FlashProgress) => void,
    signal?: AbortSignal,
  ): Promise<void> {
    const regions = req.regions;
    const log: string[] = [];
    const terminal: LoaderTerminal = {
      clean: () => {},
      write: (s) => log.push(s),
      writeLine: (s) => log.push(s),
    };
    const transport = esptool.newTransport(port);
    const loader = esptool.newLoader(transport, terminal);
    // Connected and nothing written yet: a failure then resets the board back into its old app.
    let untouched = false;
    try {
      onProgress({ stage: "connect", fraction: 0.3, message: `connect to ${profile.name}` });
      try {
        await loader.main("default_reset");
      } catch (err) {
        // The reset sequences may have left the chip in its loader; try to start the app
        // again (this fails harmlessly when the port never opened).
        await hardReset(transport).catch(() => {});
        throw connectError(err);
      }
      untouched = true;

      const detected = loader.chip.CHIP_NAME;
      if (normalizeChip(detected) !== normalizeChip(profile.chip ?? "")) {
        throw new DeviceError("chipMismatch", { detected, expected: profile.chip ?? "", board: profile.name });
      }
      if (req.firmware?.esp) await checkChip(loader, profile, req.firmware.esp);
      // The last point where cancelling leaves the board as it was. From the
      // first write on, stopping would leave a half-written slot.
      if (signal?.aborted) throw abortError();
      onProgress({ stage: "connect", fraction: 1, message: `connected to ${detected}` });

      // From here a failure leaves the board in its loader on purpose (see the header).
      untouched = false;
      try {
        await writeRegions(loader, regions, onProgress);
      } catch (err) {
        // A firmware write that stops part way leaves no bootable firmware,
        // whatever region it stopped in; the slots were never in the plan.
        if (req.firmware && err instanceof DeviceError) {
          throw new DeviceError("firmwarePartial", { what: err.params.what ?? "", detail: err.params.detail ?? "" });
        }
        throw err;
      }

      onProgress({ stage: "reset", fraction: 0, message: "reset into the app" });
      await hardReset(transport);
      onProgress({ stage: "reset", fraction: 1, message: "reset into the app" });
      onProgress({ stage: "done", fraction: 1, message: "done" });
    } catch (err) {
      // Nothing written yet: restart the old app instead of leaving the board in its loader.
      if (untouched) await hardReset(transport).catch(() => {});
      throw err;
    } finally {
      await transport.disconnect().catch(() => {});
    }
  }
}

/**
 * Writes the regions in the order given, reporting one progress bar across
 * all of them. A failure names what was left behind, as `write_slot` does.
 */
export async function writeRegions(
  loader: LoaderLike,
  regions: readonly FlashRegion[],
  onProgress: (p: FlashProgress) => void,
): Promise<void> {
  const total = regions.reduce((n, r) => n + r.bytes.length, 0);
  let before = 0;
  for (const [i, region] of regions.entries()) {
    const last = i === regions.length - 1;
    // One erase stage for the first region; later regions are erased inside
    // the write stage so the bar never moves back.
    onProgress(
      i === 0
        ? { stage: "erase", fraction: 0, message: `erase the ${region.what}` }
        : { stage: "write", fraction: before / total, message: `erase the ${region.what}` },
    );
    try {
      await loader.writeFlash({
        fileArray: [{ data: region.bytes, address: region.offset }],
        flashMode: "keep",
        flashFreq: "keep",
        flashSize: "keep",
        eraseAll: false,
        compress: true,
        calculateMD5Hash: md5Hex,
        reportProgress: (_file, written, size) => {
          const done = size > 0 ? written / size : 1;
          if (last && written >= size) {
            onProgress({ stage: "verify", fraction: 0, message: `verify the ${region.what}` });
          } else {
            const fraction = (before + region.bytes.length * done) / total;
            onProgress({ stage: "write", fraction, message: `write the ${region.what}` });
          }
        },
      });
    } catch (err) {
      const detail = messageOf(err);
      if (i === 0) throw new DeviceError("partialFirst", { what: region.what, detail });
      const previous = regions[i - 1] as FlashRegion;
      throw new DeviceError("partialLater", { what: region.what, previous: previous.what, detail });
    }
    before += region.bytes.length;
  }
  onProgress({ stage: "verify", fraction: 1, message: "verified" });
}
