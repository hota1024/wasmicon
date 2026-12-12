// The PICOBOOT protocol of the RP2350 boot ROM over an abstract transport, and the flash sequence `deploy` performs with picotool.
//
// Sources, mirrored as closely as WebUSB allows because no hardware test runs
// in CI:
// - pico-sdk `src/common/boot_picoboot_headers/include/boot/picoboot.h`
//   (https://github.com/raspberrypi/pico-sdk/blob/master/src/common/boot_picoboot_headers/include/boot/picoboot.h):
//   `struct picoboot_cmd`, `enum picoboot_cmd_id`, `enum picoboot_status`,
//   `PICOBOOT_IF_RESET`, `PICOBOOT_IF_CMD_STATUS`.
// - pico-sdk `boot/picoboot_constants.h` (same directory): `REBOOT2_FLAG_*`.
// - picotool `picoboot_connection/picoboot_connection.c`
//   (https://github.com/raspberrypi/picotool/blob/master/picoboot_connection/picoboot_connection.c):
//   `picoboot_reset`, `picoboot_cmd` (data phase and the ack in the opposite
//   direction) and the per-command argument sizes.
// - picotool `picoboot_connection/picoboot_connection_cxx.h`: the
//   `connection` constructor (reset, then EXCLUSIVE_ACCESS = EXCLUSIVE) and
//   destructor (back to NOT_EXCLUSIVE).
// - picotool `main.cpp`: `load_guts` (EXIT_XIP, erase whole 4 KiB sectors,
//   then write; verify by reading back) and `reboot_command::execute`
//   (REBOOT2 with type NORMAL, 500 ms delay, params 0).

import type { FlashProgress, FlashRegion } from "../../../core/device/types";
import { Rp2FlashError, throwIfAborted } from "./errors";
import type { UsbDirection, UsbTransferStatus } from "./webusb";

export const PICOBOOT_MAGIC = 0x431fd10b;

/** Control requests to the PICOBOOT interface (vendor, recipient interface). */
export const PICOBOOT_IF_RESET = 0x41;
export const PICOBOOT_IF_CMD_STATUS = 0x42;

export const PC_EXCLUSIVE_ACCESS = 0x01;
export const PC_FLASH_ERASE = 0x03;
/** The top bit marks a command whose data phase is IN. */
export const PC_READ = 0x84;
export const PC_WRITE = 0x05;
export const PC_EXIT_XIP = 0x06;
export const PC_REBOOT2 = 0x0a;

export const NOT_EXCLUSIVE = 0;
export const EXCLUSIVE = 1;

export const REBOOT2_FLAG_REBOOT_TYPE_NORMAL = 0x0;

/** Start of the XIP window: PICOBOOT takes absolute addresses (`XIP_BASE` in tools/wasmicon-cli/src/pack.rs). */
export const XIP_BASE = 0x1000_0000;
/**
 * The window of the first flash chip select. picotool treats 0x11000000 as
 * the end of flash (the absolute UF2 block location in `main.cpp`). The
 * board's real flash may be smaller; the boot ROM answers INVALID_ADDRESS
 * for an address it cannot reach.
 */
export const FLASH_WINDOW = 0x0100_0000;
/** Erase unit (`FLASH_SECTOR_ERASE_SIZE` in picotool). */
export const SECTOR = 4096;
/** Program unit (`PAGE_SIZE` in picotool); WRITE to flash must be page aligned. */
export const PAGE = 256;
/** Read-back unit for verify: page aligned, and one bulk transfer each. */
export const READ_CHUNK = SECTOR;

const STATUS_NAMES = [
  "OK",
  "UNKNOWN_CMD",
  "INVALID_CMD_LENGTH",
  "INVALID_TRANSFER_LENGTH",
  "INVALID_ADDRESS",
  "BAD_ALIGNMENT",
  "INTERLEAVED_WRITE",
  "REBOOTING",
  "UNKNOWN_ERROR",
  "INVALID_STATE",
  "NOT_PERMITTED",
  "INVALID_ARG",
  "BUFFER_TOO_SMALL",
  "PRECONDITION_NOT_MET",
  "MODIFIED_DATA",
  "INVALID_DATA",
  "NOT_FOUND",
  "UNSUPPORTED_MODIFICATION",
] as const;

export const PICOBOOT_INVALID_ADDRESS = 4;

export function statusName(code: number): string {
  return STATUS_NAMES[code] ?? `status ${code}`;
}

const COMMAND_NAMES: Record<number, string> = {
  [PC_EXCLUSIVE_ACCESS]: "EXCLUSIVE_ACCESS",
  [PC_FLASH_ERASE]: "FLASH_ERASE",
  [PC_READ]: "READ",
  [PC_WRITE]: "WRITE",
  [PC_EXIT_XIP]: "EXIT_XIP",
  [PC_REBOOT2]: "REBOOT2",
};

export function commandName(id: number): string {
  return COMMAND_NAMES[id] ?? `command 0x${id.toString(16)}`;
}

/**
 * The PICOBOOT interface as the protocol sees it: its two bulk endpoints and
 * vendor control requests addressed to it. `features/device/rp2/usb.ts`
 * implements it over WebUSB; the tests implement it with a model of the boot
 * ROM. A transfer that does not finish in time rejects with `timeout`.
 */
export interface PicobootTransport {
  bulkOut(data: Uint8Array): Promise<UsbTransferStatus>;
  bulkIn(length: number): Promise<{ status: UsbTransferStatus; data: Uint8Array }>;
  /** GET_STATUS on the endpoint: whether it is halted. */
  isHalted(direction: UsbDirection): Promise<boolean>;
  clearHalt(direction: UsbDirection): Promise<void>;
  /** A vendor OUT request with no data, index = the interface number. */
  controlOut(request: number, value: number): Promise<UsbTransferStatus>;
  /** A vendor IN request, index = the interface number. */
  controlIn(request: number, length: number): Promise<Uint8Array>;
  /** Max packet size of the IN endpoint (the ack read takes at most this). */
  readonly inPacketSize: number;
}

export interface CommandStatus {
  token: number;
  code: number;
  cmdId: number;
  inProgress: boolean;
}

/** Encodes `struct picoboot_cmd` (32 bytes, little endian); unused argument bytes stay zero. */
export function encodeCommand(token: number, cmdId: number, args: Uint8Array, transferLength: number): Uint8Array {
  if (args.length > 16) throw new RangeError("PICOBOOT arguments are at most 16 bytes");
  const buf = new Uint8Array(32);
  const v = new DataView(buf.buffer);
  v.setUint32(0, PICOBOOT_MAGIC, true);
  v.setUint32(4, token >>> 0, true);
  v.setUint8(8, cmdId);
  v.setUint8(9, args.length);
  v.setUint16(10, 0, true);
  v.setUint32(12, transferLength >>> 0, true);
  buf.set(args, 16);
  return buf;
}

/** `struct picoboot_range_cmd`: address and size (8 bytes). */
export function rangeArgs(addr: number, size: number): Uint8Array {
  const a = new Uint8Array(8);
  const v = new DataView(a.buffer);
  v.setUint32(0, addr >>> 0, true);
  v.setUint32(4, size >>> 0, true);
  return a;
}

/** `struct picoboot_reboot2_cmd`: flags, delay, param0, param1 (16 bytes). */
export function reboot2Args(flags: number, delayMs: number, param0: number, param1: number): Uint8Array {
  const a = new Uint8Array(16);
  const v = new DataView(a.buffer);
  v.setUint32(0, flags >>> 0, true);
  v.setUint32(4, delayMs >>> 0, true);
  v.setUint32(8, param0 >>> 0, true);
  v.setUint32(12, param1 >>> 0, true);
  return a;
}

export function decodeStatus(data: Uint8Array): CommandStatus {
  if (data.length < 16) throw new Rp2FlashError("command-failed", `CMD_STATUS returned ${data.length} bytes, not 16`);
  const v = new DataView(data.buffer, data.byteOffset, data.byteLength);
  return { token: v.getUint32(0, true), code: v.getUint32(4, true), cmdId: v.getUint8(8), inProgress: v.getUint8(9) !== 0 };
}

/** One PICOBOOT session on a claimed interface. */
export class Picoboot {
  /** picotool starts its token at 1 and counts up per command. */
  private token = 1;

  constructor(private readonly t: PicobootTransport) {}

  /**
   * `picoboot_reset`: un-halt the endpoints, then INTERFACE_RESET, so a
   * session left half way (an earlier tab, a cancelled flash) does not
   * confuse this one.
   */
  async reset(): Promise<void> {
    for (const dir of ["in", "out"] as const) {
      if (await this.t.isHalted(dir)) await this.t.clearHalt(dir);
    }
    const s = await this.t.controlOut(PICOBOOT_IF_RESET, 0);
    if (s !== "ok") throw new Rp2FlashError("command-failed", `PICOBOOT interface reset failed (${s})`);
  }

  async status(): Promise<CommandStatus> {
    return decodeStatus(await this.t.controlIn(PICOBOOT_IF_CMD_STATUS, 16));
  }

  /**
   * Sends one command, its data phase and the ack, as `picoboot_cmd` does.
   * The ack runs in the direction opposite to the data: for an IN command the
   * host sends one byte on OUT (picotool sends 1 byte there despite its "zero
   * length" comment, and that is what the boot ROM is known to accept); for
   * an OUT command the host reads the zero-length packet on IN.
   */
  async command(cmdId: number, args: Uint8Array, out?: Uint8Array, inLength = 0): Promise<Uint8Array> {
    const isIn = (cmdId & 0x80) !== 0;
    const transferLength = isIn ? inLength : (out?.length ?? 0);
    const cmd = encodeCommand(this.token++, cmdId, args, transferLength);
    await this.expectOk(cmdId, await this.t.bulkOut(cmd));
    let data: Uint8Array = new Uint8Array(0);
    if (transferLength > 0) {
      if (isIn) {
        const r = await this.t.bulkIn(transferLength);
        await this.expectOk(cmdId, r.status);
        if (r.data.length !== transferLength) {
          throw new Rp2FlashError(
            "command-failed",
            `${commandName(cmdId)} returned ${r.data.length} of ${transferLength} bytes`,
          );
        }
        data = r.data;
      } else if (out) {
        await this.expectOk(cmdId, await this.t.bulkOut(out));
      }
    }
    if (isIn) {
      await this.expectOk(cmdId, await this.t.bulkOut(new Uint8Array(1)));
    } else {
      await this.expectOk(cmdId, (await this.t.bulkIn(Math.max(1, this.t.inPacketSize))).status);
    }
    return data;
  }

  exclusiveAccess(level: number): Promise<Uint8Array> {
    return this.command(PC_EXCLUSIVE_ACCESS, Uint8Array.of(level));
  }

  exitXip(): Promise<Uint8Array> {
    return this.command(PC_EXIT_XIP, new Uint8Array(0));
  }

  flashErase(addr: number, size: number): Promise<Uint8Array> {
    return this.command(PC_FLASH_ERASE, rangeArgs(addr, size));
  }

  write(addr: number, data: Uint8Array): Promise<Uint8Array> {
    return this.command(PC_WRITE, rangeArgs(addr, data.length), data);
  }

  read(addr: number, size: number): Promise<Uint8Array> {
    return this.command(PC_READ, rangeArgs(addr, size), undefined, size);
  }

  reboot2(flags: number, delayMs: number, param0 = 0, param1 = 0): Promise<Uint8Array> {
    return this.command(PC_REBOOT2, reboot2Args(flags, delayMs, param0, param1));
  }

  /**
   * A stalled transfer means the boot ROM refused the command: ask it why
   * (CMD_STATUS), then reset the interface so the next command starts clean,
   * as picotool does after a failed command.
   */
  private async expectOk(cmdId: number, status: UsbTransferStatus): Promise<void> {
    if (status === "ok") return;
    let reason = `transfer ${status}`;
    let code: number | undefined;
    try {
      const s = await this.status();
      code = s.code;
      reason = statusName(s.code);
    } catch {
      // The reason stays the transfer status.
    }
    try {
      await this.reset();
    } catch {
      // Already failing; the original error is the one to report.
    }
    const hint = code === PICOBOOT_INVALID_ADDRESS ? " (the address is outside the flash of this board)" : "";
    throw new Rp2FlashError("command-failed", `${commandName(cmdId)} failed: ${reason}${hint}`);
  }
}

/**
 * Checks what can be checked without the device: whole sectors (the CLI's
 * `pack::regions` guarantees it, this guards against a caller that does not),
 * inside the flash window, and no two regions overlapping.
 */
export function checkRegions(regions: readonly FlashRegion[]): void {
  if (regions.length === 0) throw new Rp2FlashError("bad-request", "nothing to flash");
  for (const r of regions) {
    if (r.offset % SECTOR !== 0 || r.bytes.length % SECTOR !== 0 || r.bytes.length === 0) {
      throw new Rp2FlashError(
        "bad-request",
        `the ${r.what} at 0x${r.offset.toString(16)} (${r.bytes.length} B) is not whole 4 KiB sectors`,
      );
    }
    if (r.offset < 0 || r.offset + r.bytes.length > FLASH_WINDOW) {
      throw new Rp2FlashError(
        "bad-request",
        `the ${r.what} at 0x${r.offset.toString(16)} (${r.bytes.length} B) is outside flash`,
      );
    }
  }
  for (let i = 0; i < regions.length; i++) {
    for (let j = i + 1; j < regions.length; j++) {
      const a = regions[i]!;
      const b = regions[j]!;
      if (a.offset < b.offset + b.bytes.length && b.offset < a.offset + a.bytes.length) {
        throw new Rp2FlashError("bad-request", `the ${a.what} and the ${b.what} overlap`);
      }
    }
  }
}

function isErased(page: Uint8Array): boolean {
  for (const b of page) if (b !== 0xff) return false;
  return true;
}

export interface SequenceOptions {
  onProgress: (p: FlashProgress) => void;
  signal?: AbortSignal;
  /** Reboot into the app at the end (`picotool reboot`). */
  reboot?: boolean;
}

/**
 * The whole flash on an open PICOBOOT session: reset, EXCLUSIVE_ACCESS,
 * EXIT_XIP, erase every sector of every region, write it page by page at
 * `XIP_BASE + offset`, read everything back, drop exclusive access, REBOOT2.
 *
 * Pages that are all 0xff are not written: the erase already left them so,
 * and the verify still reads them. Each stage's fraction runs over all
 * regions, so the bar does not jump back for the config slot. The signal is
 * checked between commands; on abort or error the caller releases the
 * interface (`releaseSession`), and the board stays in BOOTSEL with the slot
 * partly written, which the firmware refuses by its CRC.
 */
export async function runFlashSequence(
  pb: Picoboot,
  regions: readonly FlashRegion[],
  { onProgress, signal, reboot = true }: SequenceOptions,
): Promise<void> {
  checkRegions(regions);
  throwIfAborted(signal);
  onProgress({ stage: "connect", fraction: 0.5, message: "open PICOBOOT" });
  await pb.reset();
  await pb.exclusiveAccess(EXCLUSIVE);
  await pb.exitXip();
  onProgress({ stage: "connect", fraction: 1, message: "open PICOBOOT" });

  const totalSectors = regions.reduce((n, r) => n + r.bytes.length / SECTOR, 0);
  let sectors = 0;
  for (const r of regions) {
    for (let off = 0; off < r.bytes.length; off += SECTOR) {
      onProgress({ stage: "erase", fraction: sectors / totalSectors, message: `erase ${r.what}` });
      throwIfAborted(signal);
      await pb.flashErase(XIP_BASE + r.offset + off, SECTOR);
      sectors++;
    }
  }
  onProgress({ stage: "erase", fraction: 1, message: "erase" });

  const totalPages = regions.reduce((n, r) => n + r.bytes.length / PAGE, 0);
  let pages = 0;
  for (const r of regions) {
    for (let off = 0; off < r.bytes.length; off += PAGE) {
      const page = r.bytes.subarray(off, off + PAGE);
      onProgress({ stage: "write", fraction: pages / totalPages, message: `write ${r.what}` });
      throwIfAborted(signal);
      if (!isErased(page)) await pb.write(XIP_BASE + r.offset + off, page);
      pages++;
    }
  }
  onProgress({ stage: "write", fraction: 1, message: "write" });

  const totalBytes = regions.reduce((n, r) => n + r.bytes.length, 0);
  let read = 0;
  for (const r of regions) {
    for (let off = 0; off < r.bytes.length; off += READ_CHUNK) {
      onProgress({ stage: "verify", fraction: read / totalBytes, message: `verify ${r.what}` });
      throwIfAborted(signal);
      const len = Math.min(READ_CHUNK, r.bytes.length - off);
      const got = await pb.read(XIP_BASE + r.offset + off, len);
      for (let i = 0; i < len; i++) {
        if (got[i] !== r.bytes[off + i]) {
          const at = r.offset + off + i;
          throw new Rp2FlashError(
            "verify-mismatch",
            `the ${r.what} does not read back as written at flash offset 0x${at.toString(16)} ` +
              `(wrote 0x${r.bytes[off + i]!.toString(16)}, read 0x${got[i]!.toString(16)})`,
          );
        }
      }
      read += len;
    }
  }
  onProgress({ stage: "verify", fraction: 1, message: "verify" });

  throwIfAborted(signal);
  // picotool's connection destructor gives exclusive access back before the
  // separate `picotool reboot` opens a non-exclusive connection; do the same.
  await pb.exclusiveAccess(NOT_EXCLUSIVE);
  if (reboot) {
    onProgress({ stage: "reset", fraction: 0, message: "reboot into the app" });
    await pb.reboot2(REBOOT2_FLAG_REBOOT_TYPE_NORMAL, 500);
    onProgress({ stage: "reset", fraction: 1, message: "reboot into the app" });
  }
  onProgress({ stage: "done", fraction: 1, message: "done" });
}

/** Best effort after an error or abort: give exclusive access back, as picotool's destructor does. */
export async function releaseSession(pb: Picoboot): Promise<void> {
  try {
    await pb.exclusiveAccess(NOT_EXCLUSIVE);
  } catch {
    try {
      await pb.reset();
    } catch {
      // The device may be gone; closing it is all that is left.
    }
  }
}
