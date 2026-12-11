// A model of the RP2350 boot ROM's PICOBOOT interface for tests: it keeps a flash array and enforces the protocol's phases and alignment.
//
// Erase sets 0xff, write ANDs into what is there (as NOR flash does), and a
// misaligned or out-of-range command stalls with the status code the boot ROM
// would report, so a missing erase or a wrong address fails the verify instead
// of only showing up in a command log.

import {
  PAGE,
  PC_EXCLUSIVE_ACCESS,
  PC_EXIT_XIP,
  PC_FLASH_ERASE,
  PC_READ,
  PC_REBOOT2,
  PC_WRITE,
  PICOBOOT_IF_CMD_STATUS,
  PICOBOOT_IF_RESET,
  PICOBOOT_INVALID_ADDRESS,
  PICOBOOT_MAGIC,
  type PicobootTransport,
  SECTOR,
  XIP_BASE,
} from "./picoboot";
import type { UsbDirection, UsbTransferStatus } from "./webusb";

const BAD_ALIGNMENT = 5;
const INVALID_CMD_LENGTH = 2;
const UNKNOWN_CMD = 1;

export interface Decoded {
  magic: number;
  token: number;
  cmdId: number;
  cmdSize: number;
  transferLength: number;
  args: Uint8Array;
  addr: number;
  size: number;
}

export function decodeCommand(buf: Uint8Array): Decoded {
  const v = new DataView(buf.buffer, buf.byteOffset, buf.byteLength);
  return {
    magic: v.getUint32(0, true),
    token: v.getUint32(4, true),
    cmdId: v.getUint8(8),
    cmdSize: v.getUint8(9),
    transferLength: v.getUint32(12, true),
    args: buf.slice(16, 32),
    addr: v.getUint32(16, true),
    size: v.getUint32(20, true),
  };
}

type Phase = "cmd" | "data-out" | "data-in" | "ack-in" | "ack-out";

export class FakeBootrom implements PicobootTransport {
  readonly inPacketSize = 64;
  readonly flash: Uint8Array;
  /** Every command received, in order. */
  readonly commands: Decoded[] = [];
  /** Control and halt traffic, in order ("reset", "status", "halt?in", "clear:out", ...). */
  readonly control: string[] = [];
  /** Lengths of the OUT acks the host sent after IN commands. */
  readonly outAcks: number[] = [];
  exclusive = 0;
  xipExited = false;
  rebooted: { flags: number; delayMs: number } | null = null;
  /** Called on each READ; may change the returned bytes. */
  corruptRead?: (addr: number, data: Uint8Array) => void;
  /** Endpoints reported halted on the next GET_STATUS. */
  halted = new Set<UsbDirection>();

  private phase: Phase = "cmd";
  private pending: Decoded | null = null;
  private inData: Uint8Array | null = null;
  private lastToken = 0;
  private lastCmd = 0;
  private lastCode = 0;

  constructor(flashSize = 2 * 1024 * 1024) {
    // Not 0xff: a sector that was never erased must not pass for erased.
    this.flash = new Uint8Array(flashSize).fill(0x5a);
  }

  /** Commands of one kind, by name of the id constant. */
  of(cmdId: number): Decoded[] {
    return this.commands.filter((c) => c.cmdId === cmdId);
  }

  private fail(code: number): UsbTransferStatus {
    this.lastCode = code;
    this.phase = "cmd";
    this.pending = null;
    return "stall";
  }

  private inFlash(addr: number, size: number): boolean {
    return addr >= XIP_BASE && addr + size <= XIP_BASE + this.flash.length;
  }

  private expectedSize(cmdId: number): number {
    switch (cmdId) {
      case PC_EXCLUSIVE_ACCESS:
        return 1;
      case PC_EXIT_XIP:
        return 0;
      case PC_FLASH_ERASE:
      case PC_WRITE:
      case PC_READ:
        return 8;
      case PC_REBOOT2:
        return 16;
      default:
        return -1;
    }
  }

  async bulkOut(data: Uint8Array): Promise<UsbTransferStatus> {
    switch (this.phase) {
      case "cmd":
        return this.onCommand(data);
      case "data-out": {
        const c = this.pending!;
        if (data.length !== c.transferLength) return this.fail(3);
        const at = c.addr - XIP_BASE;
        for (let i = 0; i < data.length; i++) this.flash[at + i]! &= data[i]!;
        this.phase = "ack-in";
        return "ok";
      }
      case "ack-out":
        this.outAcks.push(data.length);
        this.phase = "cmd";
        return "ok";
      default:
        return this.fail(9);
    }
  }

  private onCommand(buf: Uint8Array): UsbTransferStatus {
    if (buf.length !== 32) return this.fail(INVALID_CMD_LENGTH);
    const c = decodeCommand(buf);
    this.commands.push(c);
    this.lastToken = c.token;
    this.lastCmd = c.cmdId;
    this.lastCode = 0;
    if (c.magic !== PICOBOOT_MAGIC) return this.fail(UNKNOWN_CMD);
    const want = this.expectedSize(c.cmdId);
    if (want < 0) return this.fail(UNKNOWN_CMD);
    if (c.cmdSize !== want) return this.fail(INVALID_CMD_LENGTH);
    // Bytes past bCmdSize must be zero in what this flasher sends.
    if (c.args.subarray(c.cmdSize).some((b) => b !== 0)) return this.fail(INVALID_CMD_LENGTH);
    this.pending = c;
    switch (c.cmdId) {
      case PC_EXCLUSIVE_ACCESS:
        this.exclusive = c.args[0]!;
        break;
      case PC_EXIT_XIP:
        this.xipExited = true;
        break;
      case PC_FLASH_ERASE:
        if (c.addr % SECTOR !== 0 || c.size % SECTOR !== 0) return this.fail(BAD_ALIGNMENT);
        if (!this.inFlash(c.addr, c.size)) return this.fail(PICOBOOT_INVALID_ADDRESS);
        if (!this.xipExited) return this.fail(9);
        this.flash.fill(0xff, c.addr - XIP_BASE, c.addr - XIP_BASE + c.size);
        break;
      case PC_WRITE:
        if (c.addr % PAGE !== 0 || c.size % PAGE !== 0 || c.size !== c.transferLength) return this.fail(BAD_ALIGNMENT);
        if (!this.inFlash(c.addr, c.size)) return this.fail(PICOBOOT_INVALID_ADDRESS);
        this.phase = "data-out";
        return "ok";
      case PC_READ: {
        if (!this.inFlash(c.addr, c.size)) return this.fail(PICOBOOT_INVALID_ADDRESS);
        const data = this.flash.slice(c.addr - XIP_BASE, c.addr - XIP_BASE + c.size);
        this.corruptRead?.(c.addr, data);
        this.inData = data;
        this.phase = "data-in";
        return "ok";
      }
      case PC_REBOOT2: {
        const v = new DataView(c.args.buffer, c.args.byteOffset);
        this.rebooted = { flags: v.getUint32(0, true), delayMs: v.getUint32(4, true) };
        break;
      }
    }
    this.phase = "ack-in";
    return "ok";
  }

  async bulkIn(length: number): Promise<{ status: UsbTransferStatus; data: Uint8Array }> {
    if (this.phase === "data-in") {
      const data = this.inData!;
      if (length < data.length) return { status: this.fail(3), data: new Uint8Array(0) };
      this.phase = "ack-out";
      return { status: "ok", data };
    }
    if (this.phase === "ack-in") {
      this.phase = "cmd";
      return { status: "ok", data: new Uint8Array(0) };
    }
    return { status: this.fail(9), data: new Uint8Array(0) };
  }

  async isHalted(dir: UsbDirection): Promise<boolean> {
    this.control.push(`halt?${dir}`);
    return this.halted.has(dir);
  }

  async clearHalt(dir: UsbDirection): Promise<void> {
    this.control.push(`clear:${dir}`);
    this.halted.delete(dir);
  }

  async controlOut(request: number, value: number): Promise<UsbTransferStatus> {
    if (request !== PICOBOOT_IF_RESET || value !== 0) return "stall";
    this.control.push("reset");
    this.phase = "cmd";
    this.pending = null;
    this.exclusive = 0;
    return "ok";
  }

  async controlIn(request: number, length: number): Promise<Uint8Array> {
    if (request !== PICOBOOT_IF_CMD_STATUS || length !== 16) throw new Error("unexpected control IN");
    this.control.push("status");
    const b = new Uint8Array(16);
    const v = new DataView(b.buffer);
    v.setUint32(0, this.lastToken, true);
    v.setUint32(4, this.lastCode, true);
    v.setUint8(8, this.lastCmd);
    return b;
  }
}
