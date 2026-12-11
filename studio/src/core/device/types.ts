// Device interfaces: a serial line (USB console or a USB-serial adapter) and a flasher.
//
// The serial line is real (Web Serial). Flashing is simulated in this version:
// a SimulatedFlasher reports progress but sends nothing (docs/TODO.md tracks
// the real paths: esptool-js for the ESP boards, PICOBOOT over WebUSB for RP2350).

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

export interface FlashRequest {
  /** Firmware profile name. */
  board: string;
  /** The app module, for the app slot. */
  wasm?: Uint8Array;
  /** The wiring table text for the config slot. */
  wiring?: string;
  /** A firmware image, for `fw flash`. */
  firmware?: { version: string; bytes: Uint8Array };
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
