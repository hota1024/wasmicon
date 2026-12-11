// Errors of the RP2350 flasher, each with a code the UI can translate and an English message for logs.

/**
 * What went wrong. The UI maps each code to a translated message
 * (`device:rp2.<code>`); `message` is the English fallback.
 *
 * - `no-webusb`: the browser has no WebUSB (only Chromium-based browsers do).
 * - `needs-gesture`: the browser needs a click before it shows the device
 *   chooser; see `Rp2FlashError.gesture` and `Rp2Flasher.requestAccess`.
 * - `no-device`: the user closed the device chooser without picking a board.
 * - `busy`: the interface could not be claimed (picotool, another tab, or an
 *   OS driver holds it; on Windows, no WinUSB driver is bound to it).
 * - `no-interface`: the device has no PICOBOOT or reset interface.
 * - `bootsel-timeout`: the board did not come back in BOOTSEL mode.
 * - `bad-request`: the request cannot be flashed here (other board, a
 *   firmware image, a region not in whole sectors or outside flash).
 * - `command-failed`: the boot ROM refused or stalled a PICOBOOT command.
 * - `timeout`: a USB transfer did not finish in time.
 * - `verify-mismatch`: the read-back differs from what was written.
 */
export type Rp2ErrorCode =
  | "no-webusb"
  | "needs-gesture"
  | "no-device"
  | "busy"
  | "no-interface"
  | "bootsel-timeout"
  | "bad-request"
  | "command-failed"
  | "timeout"
  | "verify-mismatch";

/**
 * Which device the click is for: `pair` is the first pick (the running
 * firmware or a board already in BOOTSEL), `bootsel` the boot ROM's device
 * after the firmware rebooted into BOOTSEL, which the browser treats as a
 * different device that needs its own permission.
 */
export type GestureKind = "pair" | "bootsel";

export class Rp2FlashError extends Error {
  constructor(
    readonly code: Rp2ErrorCode,
    message: string,
    /** Set when `code` is `needs-gesture`. */
    readonly gesture?: GestureKind,
  ) {
    super(message);
    this.name = "Rp2FlashError";
  }
}

/** The error `features/device/flash.ts` recognizes as a cancel. */
export function abortError(): DOMException {
  return new DOMException("aborted", "AbortError");
}

export function throwIfAborted(signal: AbortSignal | undefined): void {
  if (signal?.aborted) throw abortError();
}
