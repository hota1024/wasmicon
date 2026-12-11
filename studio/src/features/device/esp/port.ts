// Which serial port an ESP board is flashed through, decided at the click that starts the flash.
//
// The ESP boards flash and run their USB console over one USB-Serial-JTAG
// port, so the Console's port comes first: it is closed for the flash and
// reopened afterwards. Otherwise a granted Espressif port is used, and only
// when there is none (or several) does the browser ask. `requestPort` needs
// the click's user activation, and the build that runs before flashing can
// outlast it, so the choice and any `requestPort` call happen synchronously
// in the click handler; the granted ports are cached for that reason.

import { hasWebSerial } from "../../../core/device/types";
import { borrowConsolePort, lines, returnConsolePort, useSerial } from "../../terminal/lines";
import { type WebSerialPort, webSerial } from "../../terminal/serial";
import { DeviceError } from "../errors";

/** Espressif's USB vendor ID (USB-Serial-JTAG and USB-OTG). */
export const ESPRESSIF_VID = 0x303a;

interface HasInfo {
  getInfo(): { usbVendorId?: number };
}

export type PortChoice<P> = { kind: "console" } | { kind: "granted"; port: P } | { kind: "request" };

/**
 * Picks the port: the Console's when it holds one, else the only granted
 * Espressif port that no other line holds, else ask. A USB-serial bridge is
 * never picked unasked: a granted bridge may well be the UART adapter.
 */
export function choosePort<P extends HasInfo>(
  consoleHeld: boolean,
  granted: readonly P[],
  inUse: readonly (P | null)[],
): PortChoice<P> {
  if (consoleHeld) return { kind: "console" };
  const free = granted.filter((p) => !inUse.includes(p) && p.getInfo().usbVendorId === ESPRESSIF_VID);
  const only = free.length === 1 ? free[0] : undefined;
  return only ? { kind: "granted", port: only } : { kind: "request" };
}

/** A port held for one flash: taken before connecting, given back after. */
export interface PortLease {
  /** Resolves to a closed, granted port the flasher may open. */
  take(): Promise<WebSerialPort>;
  /** Called once the flasher has closed the port again. */
  give(port: WebSerialPort): Promise<void>;
}

let granted: WebSerialPort[] = [];

function refreshGranted(): void {
  webSerial()
    .getPorts()
    .then((ports) => {
      granted = ports;
    })
    .catch(() => {
      // Keep the last list; the next choice asks if it is stale.
    });
}

if (hasWebSerial()) {
  refreshGranted();
  webSerial().addEventListener("connect", refreshGranted);
  webSerial().addEventListener("disconnect", refreshGranted);
}

/** Maps a rejected `requestPort` to a flash error. */
export function requestError(err: unknown): DeviceError {
  const name = err instanceof DOMException ? err.name : "";
  if (name === "NotFoundError") return new DeviceError("noPortSelected");
  if (name === "SecurityError") return new DeviceError("needGesture");
  return new DeviceError("openPort", { detail: err instanceof Error ? err.message : String(err) });
}

/**
 * Chooses the port for an ESP flash. Must run synchronously inside the click
 * (or key press) handler: it may call `requestPort`, which shows the
 * browser's chooser only while that user activation lasts.
 */
export function leaseEspPort(): PortLease {
  const choice = choosePort(useSerial.getState().lines.console.connected, granted, [lines.uart.currentPort]);
  let requested: Promise<WebSerialPort> | null = null;
  if (choice.kind === "request") {
    requested = webSerial().requestPort();
    requested.then(refreshGranted, () => {
      // Reported by take(); this only keeps an unused rejection from going unhandled.
    });
  }
  let fromConsole = false;
  return {
    async take() {
      if (choice.kind === "granted") return choice.port;
      if (choice.kind === "console") {
        const port = await borrowConsolePort();
        if (!port) throw new DeviceError("consoleGone");
        fromConsole = true;
        return port;
      }
      try {
        return await (requested as Promise<WebSerialPort>);
      } catch (err) {
        throw requestError(err);
      }
    },
    async give(port) {
      if (fromConsole) await returnConsolePort(port);
    },
  };
}
