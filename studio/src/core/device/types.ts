// Device interfaces: a serial line (USB console or a USB-serial adapter) and a flasher.
//
// The serial line is Web Serial. App flashing writes the regions that
// `deploy` writes: esptool-js over Web Serial for the ESP boards
// (features/device/esp) and PICOBOOT over WebUSB for the RP2350
// (features/device/rp2). SimulatedFlasher sends nothing and stays for
// firmware images and for trying the UI without a board.

export interface SerialLine {
  /** Display name ("USB console", "UART adapter"). */
  readonly label: string;
  readonly connected: boolean;
  /** Asks the browser for a port (a user gesture is required) and opens it. */
  connect(baud: number): Promise<void>;
  disconnect(): Promise<void>;
  write(data: Uint8Array): Promise<void>;
  /** Subscribes to received bytes. Returns an unsubscribe function. */
  onData(cb: (data: Uint8Array) => void): () => void;
  onStateChange(cb: (connected: boolean) => void): () => void;
}

export interface FlashProgress {
  stage: "pack" | "connect" | "erase" | "write" | "verify" | "reset" | "done";
  /** 0..1 within the stage. */
  fraction: number;
  message: string;
}

/**
 * One stretch of flash to write, as `deploy` writes it (`pack::Region` in the
 * CLI): whole 4 KiB sectors, padded with 0xff, at a flash offset (not an XIP
 * address).
 */
export interface FlashRegion {
  /** "app slot" or "config slot", for progress messages. */
  what: string;
  offset: number;
  bytes: Uint8Array;
}

export interface FlashRequest {
  /** Firmware profile name. */
  board: string;
  /** What to write, in order. For an app: the app slot, then the config slot. */
  regions: FlashRegion[];
  /**
   * Set for a firmware image (`fw flash`). Its regions must end at or below
   * the app slot. `esp` carries what an ESP flasher checks against the chip
   * before writing: the flash size the bootloader declares and the chip
   * revisions the app image accepts (major * 100 + minor).
   */
  firmware?: {
    version: string;
    bytes: Uint8Array;
    esp?: { flashSize: number | null; revision: { min: number; max: number } };
  };
}

export interface Flasher {
  /** True when nothing is really sent (shown in the UI). */
  readonly simulated: boolean;
  flash(req: FlashRequest, onProgress: (p: FlashProgress) => void, signal?: AbortSignal): Promise<void>;
}

/** Whether this browser has Web Serial (Chromium-based browsers only). */
export function hasWebSerial(): boolean {
  return typeof navigator !== "undefined" && "serial" in navigator;
}

/** Whether this browser has WebUSB (Chromium-based browsers only). */
export function hasWebUsb(): boolean {
  return typeof navigator !== "undefined" && "usb" in navigator;
}
