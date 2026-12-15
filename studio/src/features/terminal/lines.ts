// The two serial lines (USB console, UART adapter) as app-wide singletons, with a store the UI and commands read.
//
// The lines live outside React so a terminal panel, a palette command and the
// status bar all act on the same open port.

import { create } from "zustand";
import { profileByName } from "../../core/boards";
import { hasWebSerial } from "../../core/device/types";
import { useWorkbench } from "../../state/workbench";
import {
  type ConsoleUsb,
  SILENT_MS,
  consoleUsb,
  forgetConsole,
  isKnownConsole,
  knownConsoles,
  markConsole,
  matches,
} from "./console-port";
import { type WebSerialPort, WebSerialLine, webSerial } from "./serial";

export type LineId = "console" | "uart";

export const BAUD_RATES = [9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600] as const;
export const DEFAULT_BAUD = 115200;

export interface LineError {
  /** i18n key in the terminal namespace. */
  key: string;
  detail?: string;
}

/**
 * What Studio knows about the Console's port, on a board whose USB device
 * has two ports that look the same (console-port.ts): "waiting" until the
 * first byte or SILENT_MS, then "console" or "silent". "none" elsewhere.
 */
export type PortIdentity = "none" | "waiting" | "console" | "silent";

export interface LineState {
  connected: boolean;
  busy: boolean;
  /** The port is lent to the flasher; the line reopens it afterwards. */
  lent: boolean;
  baud: number;
  error: LineError | null;
  identity: PortIdentity;
}

interface SerialState {
  lines: Record<LineId, LineState>;
  patch(id: LineId, p: Partial<LineState>): void;
}

const initial = (): LineState => ({ connected: false, busy: false, lent: false, baud: DEFAULT_BAUD, error: null, identity: "none" });

export const useSerial = create<SerialState>()((set) => ({
  lines: { console: initial(), uart: initial() },
  patch: (id, p) => set((s) => ({ lines: { ...s.lines, [id]: { ...s.lines[id], ...p } } })),
}));

export const lines: Record<LineId, WebSerialLine> = {
  console: new WebSerialLine("USB console"),
  uart: new WebSerialLine("UART adapter"),
};

for (const id of ["console", "uart"] as const) {
  lines[id].onStateChange((connected) => useSerial.getState().patch(id, { connected }));
  lines[id].onLoss((reason) =>
    useSerial.getState().patch(id, { error: { key: reason === "unplugged" ? "error.unplugged" : "error.lost", detail: reason } }),
  );
}

/** The selected board's console identity, if Studio knows it. */
function boardConsole(): ConsoleUsb | null {
  return consoleUsb(profileByName(useWorkbench.getState().board));
}

let silentTimer: ReturnType<typeof setTimeout> | null = null;

/** Starts watching a freshly opened Console port: the first byte marks it as the console. */
function watchConsole(): void {
  if (silentTimer) clearTimeout(silentTimer);
  silentTimer = null;
  const port = lines.console.currentPort;
  const usb = boardConsole();
  if (!port || !usb?.twin || !matches(port.getInfo(), usb)) {
    useSerial.getState().patch("console", { identity: "none" });
    return;
  }
  if (isKnownConsole(port)) {
    useSerial.getState().patch("console", { identity: "console" });
    return;
  }
  useSerial.getState().patch("console", { identity: "waiting" });
  silentTimer = setTimeout(() => {
    silentTimer = null;
    if (useSerial.getState().lines.console.identity === "waiting") useSerial.getState().patch("console", { identity: "silent" });
  }, SILENT_MS);
}

lines.console.onData(() => {
  const st = useSerial.getState().lines.console;
  if (st.identity !== "waiting" && st.identity !== "silent") return;
  const port = lines.console.currentPort;
  if (port) markConsole(port);
  if (silentTimer) clearTimeout(silentTimer);
  silentTimer = null;
  useSerial.getState().patch("console", { identity: "console" });
});

lines.console.onStateChange((connected) => {
  if (!connected) {
    if (silentTimer) clearTimeout(silentTimer);
    silentTimer = null;
    useSerial.getState().patch("console", { identity: "none" });
  }
});

/** Terminals register a clear function here so the `terminal.clear` command can reach them. */
export const clearers = new Map<LineId, () => void>();

export async function connectLine(id: LineId): Promise<void> {
  if (!hasWebSerial()) return;
  const st = useSerial.getState();
  if (st.lines[id].connected || st.lines[id].busy) return;
  st.patch(id, { busy: true, error: null });
  // The Console offers only the selected board's USB device, and opens a
  // port already seen sending (console-port.ts) without asking. Both are
  // decided before the first await, which the chooser needs.
  const usb = id === "console" ? boardConsole() : null;
  const known = usb ? knownConsoles<WebSerialPort>().filter((p) => matches(p.getInfo(), usb)).at(-1) : undefined;
  try {
    if (known) {
      try {
        await lines.console.adopt(known, st.lines.console.baud);
      } catch (err) {
        // Gone (unplugged, or opened elsewhere): forget it; the next Connect asks.
        forgetConsole(known);
        throw err;
      }
    } else {
      await lines[id].connect(st.lines[id].baud, usb ? [{ usbVendorId: usb.usbVendorId, usbProductId: usb.usbProductId }] : undefined);
    }
    if (id === "console") watchConsole();
  } catch (err) {
    // Closing the browser's port chooser without picking a port is not an
    // error, but with a narrowed list it may mean the board was not there.
    if (err instanceof DOMException && err.name === "NotFoundError") {
      if (usb) useSerial.getState().patch(id, { error: { key: "error.noneChosen", detail: useWorkbench.getState().board } });
    } else {
      useSerial.getState().patch(id, { error: { key: "error.open", detail: err instanceof Error ? err.message : String(err) } });
    }
  } finally {
    useSerial.getState().patch(id, { busy: false });
  }
}

export async function disconnectLine(id: LineId): Promise<void> {
  const st = useSerial.getState();
  if (!st.lines[id].connected || st.lines[id].busy) return;
  st.patch(id, { busy: true });
  try {
    await lines[id].disconnect();
  } finally {
    useSerial.getState().patch(id, { busy: false, error: null });
  }
}

export async function setLineBaud(id: LineId, baud: number): Promise<void> {
  const st = useSerial.getState();
  st.patch(id, { baud });
  if (!st.lines[id].connected) return;
  st.patch(id, { busy: true });
  try {
    await lines[id].setBaud(baud);
  } catch (err) {
    useSerial.getState().patch(id, { error: { key: "error.open", detail: err instanceof Error ? err.message : String(err) } });
  } finally {
    useSerial.getState().patch(id, { busy: false });
  }
}

/**
 * Closes the Console's port and hands it to a flasher, keeping the line busy
 * so Connect cannot pick another port meanwhile. Null when the Console holds
 * no port (or is in the middle of something else).
 */
export async function borrowConsolePort(): Promise<WebSerialPort | null> {
  const st = useSerial.getState();
  if (!st.lines.console.connected || st.lines.console.busy) return null;
  st.patch("console", { busy: true, lent: true, error: null });
  try {
    const port = await lines.console.release();
    if (!port) useSerial.getState().patch("console", { busy: false, lent: false });
    return port;
  } catch (err) {
    useSerial.getState().patch("console", { busy: false, lent: false });
    throw err;
  }
}

const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

/**
 * Reopens the Console on a port a flasher borrowed, so the app's start shows.
 * The board resets after flashing; if its USB device came back as a new port,
 * the granted port with the same USB IDs is opened instead.
 */
export async function returnConsolePort(port: WebSerialPort): Promise<void> {
  const baud = useSerial.getState().lines.console.baud;
  let last: unknown = null;
  try {
    for (let attempt = 0; attempt < 4; attempt++) {
      if (attempt > 0) await sleep(400);
      try {
        await lines.console.adopt(port, baud);
        watchConsole();
        return;
      } catch (err) {
        last = err;
      }
      try {
        const { usbVendorId, usbProductId } = port.getInfo();
        // A port seen sending first: the RP2350's control port has the same IDs.
        const candidates = (await webSerial().getPorts()).filter((p) => {
          const info = p.getInfo();
          return p !== port && info.usbVendorId === usbVendorId && info.usbProductId === usbProductId;
        });
        const again = candidates.find(isKnownConsole) ?? candidates[0];
        if (again) {
          await lines.console.adopt(again, baud);
          watchConsole();
          return;
        }
      } catch (err) {
        last = err;
      }
    }
    useSerial.getState().patch("console", {
      error: { key: "error.reopen", detail: last instanceof Error ? last.message : String(last) },
    });
  } finally {
    useSerial.getState().patch("console", { busy: false, lent: false });
  }
}

/** How long Run waits for the board's console to come back after the reset. */
export const ATTACH_MS = 6000;

/**
 * Opens the Console after Run wrote the board, without the browser's chooser:
 * by then the click is long over, and `requestPort` needs it. Only a port
 * already granted with the selected board's USB IDs is opened, one seen
 * sending first (console-port.ts). The board has just reset, so its USB
 * device may be gone for a moment; the granted ports are looked at again
 * until `waitMs` has passed. True when the Console is connected; otherwise
 * the Console says to press Connect.
 */
export async function attachConsole(waitMs = ATTACH_MS): Promise<boolean> {
  const st = useSerial.getState();
  if (st.lines.console.connected) return true;
  if (!hasWebSerial() || st.lines.console.busy) return false;
  const usb = boardConsole();
  if (!usb) {
    st.patch("console", { error: { key: "error.attachUnknown", detail: useWorkbench.getState().board } });
    return false;
  }
  st.patch("console", { busy: true, error: null });
  const deadline = Date.now() + waitMs;
  let last: unknown = null;
  try {
    for (let attempt = 0; ; attempt++) {
      if (attempt > 0) await sleep(400);
      try {
        const candidates = (await webSerial().getPorts()).filter(
          (p) => p !== lines.uart.currentPort && matches(p.getInfo(), usb),
        );
        const port = candidates.find(isKnownConsole) ?? candidates[0];
        if (port) {
          await lines.console.adopt(port, useSerial.getState().lines.console.baud);
          watchConsole();
          return true;
        }
      } catch (err) {
        last = err;
      }
      if (Date.now() >= deadline) break;
    }
    useSerial.getState().patch("console", {
      error:
        last === null
          ? { key: "error.attachNone" }
          : { key: "error.open", detail: last instanceof Error ? last.message : String(last) },
    });
    return false;
  } finally {
    useSerial.getState().patch("console", { busy: false });
  }
}

/** Sends one line of text, ending it with CR LF as serial consoles expect. */
export async function sendLine(id: LineId, text: string): Promise<void> {
  try {
    await lines[id].write(new TextEncoder().encode(`${text}\r\n`));
  } catch (err) {
    useSerial.getState().patch(id, { error: { key: "error.write", detail: err instanceof Error ? err.message : String(err) } });
  }
}
