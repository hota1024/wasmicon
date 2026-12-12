// Which serial port is the selected board's USB console, as far as the browser can tell.
//
// Web Serial shows only a port's USB vendor and product ID, never its USB
// interface, so the chooser can be narrowed to the board's USB device but no
// further. That is enough on the ESP boards, whose USB-Serial-JTAG has one
// CDC port. The RP2350 firmware is one USB device with two CDC ports that
// look the same (docs/decisions.md A-11): the console, and the control
// channel, which sends nothing yet (ports/rp2350/src/usb.rs). The CLI tells
// them apart by interface number (`PortInfo::own` in monitor.rs); Studio
// can only watch: a port that sends a byte is the console, and one that stays
// silent may be either, since a console sends only what the app and the
// firmware write. Ports seen sending are remembered for this page, so
// Connect and the reconnect after a flash take one of them again.

import type { BoardProfile } from "../../core/boards";
import { ESPRESSIF_VID, PID_USB_SERIAL_JTAG } from "../../core/device/usb";
import { PID_FIRMWARE, VID_RASPBERRY_PI } from "../device/rp2/usb";

export interface ConsoleUsb {
  usbVendorId: number;
  usbProductId: number;
  /** The USB device has another serial port that looks the same (the RP2350's control port). */
  twin: boolean;
}

/** The USB identity of `profile`'s console, or null when Studio knows none. */
export function consoleUsb(profile: BoardProfile | undefined): ConsoleUsb | null {
  if (!profile) return null;
  if (profile.name === "rp2350") return { usbVendorId: VID_RASPBERRY_PI, usbProductId: PID_FIRMWARE, twin: true };
  if (profile.flasher === "espflash") return { usbVendorId: ESPRESSIF_VID, usbProductId: PID_USB_SERIAL_JTAG, twin: false };
  return null;
}

export function matches(info: { usbVendorId?: number; usbProductId?: number }, usb: ConsoleUsb): boolean {
  return info.usbVendorId === usb.usbVendorId && info.usbProductId === usb.usbProductId;
}

/** How long a port of a twin device may stay silent before Studio says it may be the wrong one. */
export const SILENT_MS = 3000;

/** Ports that sent something on the Console, in this page. */
const seen: object[] = [];

export function markConsole(port: object): void {
  if (!seen.includes(port)) seen.push(port);
}

export function isKnownConsole(port: object): boolean {
  return seen.includes(port);
}

/** The ports known to be consoles, most recent last. */
export function knownConsoles<P extends object>(): P[] {
  return seen as P[];
}

export function forgetConsole(port: object): void {
  const i = seen.indexOf(port);
  if (i >= 0) seen.splice(i, 1);
}
