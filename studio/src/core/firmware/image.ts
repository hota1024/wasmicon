// Reads a Pico-family firmware file (ELF or UF2) into the bytes it puts in flash, its build name and ID, and the sectors to write.
//
// - What lands in flash is what `picotool load` writes: an ELF's PT_LOAD
//   segments at their physical (load) addresses, or a UF2's blocks at their
//   target addresses. Both are XIP addresses; this module turns them into
//   flash offsets, the unit FlashRegion and the profiles use.
// - The build name and ID come from the image's binary info, where the
//   firmware stores them for `picotool info` and `wasmicon fw current`
//   (docs/firmware-manager.md §4): the ID names the profile, so a firmware for
//   another board is refused before anything is written.
// - Only the sectors the image touches are written, padded with 0xff, so the
//   app, config and assets slots after the firmware stay as they are
//   (docs/firmware-manager.md §10).

import type { BoardProfile } from "../boards";
import type { FlashRegion } from "../device/types";

/** Start of the XIP window the Pico family runs flash from. */
export const XIP_BASE = 0x1000_0000;
/** Size of the XIP window (16 MiB): addresses beyond it are not flash. */
const XIP_SIZE = 0x0100_0000;
const SECTOR = 4096;

/** UF2 family IDs (picotool `uf2 info`): what each family is built for. */
export const UF2_FAMILY = {
  rp2040: 0xe48bff56,
  absolute: 0xe48bff57,
  data: 0xe48bff58,
  rp2350ArmS: 0xe48bff59,
  rp2350Riscv: 0xe48bff5a,
  rp2350ArmNs: 0xe48bff5b,
} as const;

/**
 * picotool's workaround for the RP2350-E10 erratum adds one `absolute` block
 * at this address to a UF2. The boot ROM only reads it to pick the family;
 * it is not part of the image and is never written.
 */
const E10_BLOCK = 0x10ff_ff00;

export type FirmwareErrorCode =
  | "notFirmware"
  | "badElf"
  | "notLoadable"
  | "ramImage"
  | "outsideFlash"
  | "badUf2"
  | "wrongFamily"
  | "empty";

export class FirmwareError extends Error {
  constructor(
    readonly code: FirmwareErrorCode,
    message: string,
  ) {
    super(message);
    this.name = "FirmwareError";
  }
}

export interface FirmwareChunk {
  /** Flash offset. */
  offset: number;
  bytes: Uint8Array;
}

export interface FirmwareImage {
  format: "elf" | "uf2";
  /** What the image puts in flash, sorted by offset, non-overlapping. */
  chunks: FirmwareChunk[];
  /** First and one past the last flash offset the image writes. */
  start: number;
  end: number;
  /** Total bytes of image data (not counting the padding to sectors). */
  size: number;
  /** Binary info program name: the build ID, `rp2350/notrace`. Null when the image has none. */
  id: string | null;
  /** Binary info program version: the build name, `0.1.0` or `0.1.0+dev`. */
  build: string | null;
  /** The UF2 family of the image's blocks, when it is a UF2. */
  family: number | null;
}

const ELF_MAGIC = 0x464c457f; // "\x7fELF", little-endian
const EM_ARM = 40;
const EM_RISCV = 243;
const PT_LOAD = 1;

const UF2_MAGIC_START0 = 0x0a324655;
const UF2_MAGIC_START1 = 0x9e5d5157;
const UF2_MAGIC_END = 0x0ab16f30;
const UF2_FLAG_NOT_MAIN_FLASH = 0x0000_0001;
const UF2_FLAG_FAMILY_ID = 0x0000_2000;

function isFlash(addr: number): boolean {
  return addr >= XIP_BASE && addr < XIP_BASE + XIP_SIZE;
}

/** Reads `bytes` as an ELF or a UF2 firmware image. */
export function readFirmware(bytes: Uint8Array): FirmwareImage {
  const v = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  if (bytes.length >= 4 && v.getUint32(0, true) === ELF_MAGIC) return readElf(bytes, v);
  if (bytes.length >= 512 && v.getUint32(0, true) === UF2_MAGIC_START0) return readUf2(bytes, v);
  throw new FirmwareError("notFirmware", "not an ELF or UF2 file");
}

function readElf(bytes: Uint8Array, v: DataView): FirmwareImage {
  // 32-bit (class 1), little-endian (data 1): every Pico-family image.
  if (bytes.length < 52 || bytes[4] !== 1 || bytes[5] !== 1) throw new FirmwareError("badElf", "not a 32-bit little-endian ELF");
  const machine = v.getUint16(18, true);
  if (machine !== EM_ARM && machine !== EM_RISCV) throw new FirmwareError("badElf", `ELF machine ${machine} is neither Arm nor RISC-V`);
  const phoff = v.getUint32(28, true);
  const phentsize = v.getUint16(42, true);
  const phnum = v.getUint16(44, true);
  if (phnum === 0 || phentsize < 32 || phoff + phnum * phentsize > bytes.length) {
    throw new FirmwareError("badElf", "the ELF has no valid program headers");
  }
  const pieces: Array<{ addr: number; bytes: Uint8Array }> = [];
  for (let i = 0; i < phnum; i++) {
    const h = phoff + i * phentsize;
    if (v.getUint32(h, true) !== PT_LOAD) continue;
    const offset = v.getUint32(h + 4, true);
    const paddr = v.getUint32(h + 12, true);
    const filesz = v.getUint32(h + 16, true);
    // .bss and the like: nothing to write.
    if (filesz === 0) continue;
    if (offset + filesz > bytes.length) throw new FirmwareError("badElf", "a segment reaches past the end of the file");
    if (!isFlash(paddr)) {
      throw new FirmwareError(
        paddr >= 0x2000_0000 && paddr < 0x3000_0000 ? "ramImage" : "outsideFlash",
        `a segment loads at 0x${paddr.toString(16)}, outside flash`,
      );
    }
    pieces.push({ addr: paddr, bytes: bytes.subarray(offset, offset + filesz) });
  }
  if (pieces.length === 0) throw new FirmwareError("notLoadable", "the ELF has no loadable segments");
  return finish("elf", pieces, null);
}

function readUf2(bytes: Uint8Array, v: DataView): FirmwareImage {
  if (bytes.length % 512 !== 0) throw new FirmwareError("badUf2", "the UF2 is not whole 512-byte blocks");
  const pieces: Array<{ addr: number; bytes: Uint8Array }> = [];
  let family: number | null = null;
  for (let o = 0; o < bytes.length; o += 512) {
    if (v.getUint32(o, true) !== UF2_MAGIC_START0 || v.getUint32(o + 4, true) !== UF2_MAGIC_START1 || v.getUint32(o + 508, true) !== UF2_MAGIC_END) {
      throw new FirmwareError("badUf2", `block ${o / 512} has no UF2 magic`);
    }
    const flags = v.getUint32(o + 8, true);
    if (flags & UF2_FLAG_NOT_MAIN_FLASH) continue;
    const addr = v.getUint32(o + 12, true);
    const size = v.getUint32(o + 16, true);
    if (size > 476) throw new FirmwareError("badUf2", `block ${o / 512} carries ${size} bytes`);
    const fam = flags & UF2_FLAG_FAMILY_ID ? v.getUint32(o + 28, true) : null;
    if (fam === UF2_FAMILY.absolute && addr === E10_BLOCK) continue;
    if (fam === UF2_FAMILY.rp2040) throw new FirmwareError("wrongFamily", "the UF2 is for the RP2040");
    if (fam === UF2_FAMILY.data) throw new FirmwareError("wrongFamily", "the UF2 holds data, not a firmware");
    if (fam !== null && fam !== UF2_FAMILY.absolute) family ??= fam;
    if (!isFlash(addr)) throw new FirmwareError("outsideFlash", `a block targets 0x${addr.toString(16)}, outside flash`);
    pieces.push({ addr, bytes: bytes.subarray(o + 32, o + 32 + size) });
  }
  if (pieces.length === 0) throw new FirmwareError("empty", "the UF2 writes nothing to flash");
  return finish("uf2", pieces, family);
}

/** Merges the pieces into sorted, non-overlapping chunks and reads the binary info. */
function finish(format: "elf" | "uf2", pieces: Array<{ addr: number; bytes: Uint8Array }>, family: number | null): FirmwareImage {
  pieces.sort((a, b) => a.addr - b.addr);
  const chunks: FirmwareChunk[] = [];
  for (const p of pieces) {
    const offset = p.addr - XIP_BASE;
    const last = chunks.at(-1);
    if (last && offset < last.offset + last.bytes.length) {
      throw new FirmwareError(format === "elf" ? "badElf" : "badUf2", `two parts of the image overlap at 0x${p.addr.toString(16)}`);
    }
    if (last && offset === last.offset + last.bytes.length) {
      const joined = new Uint8Array(last.bytes.length + p.bytes.length);
      joined.set(last.bytes);
      joined.set(p.bytes, last.bytes.length);
      last.bytes = joined;
    } else {
      chunks.push({ offset, bytes: p.bytes.slice() });
    }
  }
  const first = chunks[0]!;
  const tail = chunks.at(-1)!;
  const info = readBinaryInfo(chunks);
  return {
    format,
    chunks,
    start: first.offset,
    end: tail.offset + tail.bytes.length,
    size: chunks.reduce((n, c) => n + c.bytes.length, 0),
    id: info.name,
    build: info.version,
    family,
  };
}

// Binary info (pico-sdk `boot/binary_info/structure.h`, picotool `bintool`):
// a header of five words bracketed by two markers points at a table of entry
// pointers and at a table that maps RAM copies back to their flash source.
const BI_MARKER_START = 0x7188ebf2;
const BI_MARKER_END = 0xe71aa390;
const BI_TYPE_ID_AND_STRING = 6;
const BI_TAG_RASPBERRY_PI = 0x5052; // 'R', 'P'
const BI_ID_PROGRAM_NAME = 0x02031c86;
const BI_ID_PROGRAM_VERSION = 0x11a9bc3a;
/** picotool looks for the header within this much of the start of the image. */
const BI_SEARCH = 4096;

/** Reads the program name and version from the binary info, when the image has it. */
function readBinaryInfo(chunks: FirmwareChunk[]): { name: string | null; version: string | null } {
  const none = { name: null, version: null };
  const at = (addr: number, len: number): DataView | null => {
    const off = addr - XIP_BASE;
    for (const c of chunks) {
      if (off >= c.offset && off + len <= c.offset + c.bytes.length) {
        return new DataView(c.bytes.buffer, c.bytes.byteOffset + (off - c.offset), len);
      }
    }
    return null;
  };
  const first = chunks[0]!;
  const head = new DataView(first.bytes.buffer, first.bytes.byteOffset, Math.min(first.bytes.length, BI_SEARCH));
  let header = -1;
  for (let i = 0; i + 20 <= head.byteLength; i += 4) {
    if (head.getUint32(i, true) === BI_MARKER_START && head.getUint32(i + 16, true) === BI_MARKER_END) {
      header = i;
      break;
    }
  }
  if (header < 0) return none;
  const entriesStart = head.getUint32(header + 4, true);
  const entriesEnd = head.getUint32(header + 8, true);
  const mapping = head.getUint32(header + 12, true);

  // Entries may point at data the start-up code copies to RAM; the mapping
  // table says where in flash each RAM range comes from.
  const maps: Array<{ src: number; dst: number; end: number }> = [];
  for (let p = mapping; maps.length < 32; p += 12) {
    const m = at(p, 12);
    if (!m) break;
    const src = m.getUint32(0, true);
    if (src === 0) break;
    maps.push({ src, dst: m.getUint32(4, true), end: m.getUint32(8, true) });
  }
  const resolve = (addr: number): number => {
    for (const m of maps) if (addr >= m.dst && addr < m.end) return m.src + (addr - m.dst);
    return addr;
  };
  const cstring = (addr: number): string | null => {
    const out: number[] = [];
    for (let a = resolve(addr); out.length < 256; a++) {
      const b = at(a, 1);
      if (!b) return null;
      const c = b.getUint8(0);
      if (c === 0) return new TextDecoder().decode(new Uint8Array(out));
      out.push(c);
    }
    return null;
  };

  let name: string | null = null;
  let version: string | null = null;
  if (entriesEnd < entriesStart || entriesEnd - entriesStart > 4096) return none;
  for (let p = entriesStart; p < entriesEnd; p += 4) {
    const ptr = at(resolve(p), 4)?.getUint32(0, true);
    if (ptr === undefined) continue;
    const e = at(resolve(ptr), 12);
    if (!e) continue;
    if (e.getUint16(0, true) !== BI_TYPE_ID_AND_STRING || e.getUint16(2, true) !== BI_TAG_RASPBERRY_PI) continue;
    const id = e.getUint32(4, true);
    const value = e.getUint32(8, true);
    if (id === BI_ID_PROGRAM_NAME) name = cstring(value);
    if (id === BI_ID_PROGRAM_VERSION) version = cstring(value);
  }
  return { name, version };
}

export type FirmwareProblemCode = "noSlot" | "overlapsSlot" | "noId" | "otherBoard" | "notPico";

export interface FirmwareProblem {
  code: FirmwareProblemCode;
  params: Record<string, string | number>;
}

/**
 * What stops `image` from being flashed to `profile`: it would reach the app
 * slot, or its build ID names another profile. An image without binary info
 * cannot be checked for its board, which is a problem too: the Studio does
 * not write what it cannot name.
 */
export function checkFirmware(image: FirmwareImage, profile: BoardProfile): FirmwareProblem[] {
  const out: FirmwareProblem[] = [];
  if (profile.flasher !== "picotool") out.push({ code: "notPico", params: { board: profile.name } });
  if (profile.appSlotOffset === null) out.push({ code: "noSlot", params: { board: profile.name } });
  else if (image.end > profile.appSlotOffset) {
    out.push({ code: "overlapsSlot", params: { end: hex(image.end), slot: hex(profile.appSlotOffset) } });
  }
  if (image.id === null) out.push({ code: "noId", params: {} });
  else {
    const named = image.id.split("/")[0] ?? "";
    if (named !== profile.name) out.push({ code: "otherBoard", params: { id: image.id, board: profile.name } });
  }
  return out;
}

/** The sectors the image touches, as regions padded with 0xff; touching sectors are merged into one region. */
export function firmwareRegions(image: FirmwareImage): FlashRegion[] {
  const regions: FlashRegion[] = [];
  let cur: { start: number; end: number; parts: FirmwareChunk[] } | null = null;
  const flush = () => {
    if (!cur) return;
    const bytes = new Uint8Array(cur.end - cur.start).fill(0xff);
    for (const c of cur.parts) bytes.set(c.bytes, c.offset - cur.start);
    regions.push({ what: "firmware", offset: cur.start, bytes });
  };
  for (const c of image.chunks) {
    const start = Math.floor(c.offset / SECTOR) * SECTOR;
    const end = Math.ceil((c.offset + c.bytes.length) / SECTOR) * SECTOR;
    if (cur && start <= cur.end) {
      cur.end = Math.max(cur.end, end);
      cur.parts.push(c);
    } else {
      flush();
      cur = { start, end, parts: [c] };
    }
  }
  flush();
  return regions;
}

function hex(n: number): string {
  return `0x${n.toString(16)}`;
}
