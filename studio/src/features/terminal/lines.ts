// The two serial lines (USB console, UART adapter) as app-wide singletons, with a store the UI and commands read.
//
// The lines live outside React so a terminal panel, a palette command and the
// status bar all act on the same open port.

import { create } from "zustand";
import { hasWebSerial } from "../../core/device/types";
import { type WebSerialPort, WebSerialLine, webSerial } from "./serial";

export type LineId = "console" | "uart";

export const BAUD_RATES = [9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600] as const;
export const DEFAULT_BAUD = 115200;

export interface LineError {
  /** i18n key in the terminal namespace. */
  key: string;
  detail?: string;
}

export interface LineState {
  connected: boolean;
  busy: boolean;
  /** The port is lent to the flasher; the line reopens it afterwards. */
  lent: boolean;
  baud: number;
  error: LineError | null;
}

interface SerialState {
  lines: Record<LineId, LineState>;
  patch(id: LineId, p: Partial<LineState>): void;
}

const initial = (): LineState => ({ connected: false, busy: false, lent: false, baud: DEFAULT_BAUD, error: null });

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

/** Terminals register a clear function here so the `terminal.clear` command can reach them. */
export const clearers = new Map<LineId, () => void>();

export async function connectLine(id: LineId): Promise<void> {
  if (!hasWebSerial()) return;
  const st = useSerial.getState();
  if (st.lines[id].connected || st.lines[id].busy) return;
  st.patch(id, { busy: true, error: null });
  try {
    await lines[id].connect(st.lines[id].baud);
  } catch (err) {
    // Closing the browser's port chooser without picking a port is not an error.
    if (!(err instanceof DOMException && err.name === "NotFoundError")) {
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
        return;
      } catch (err) {
        last = err;
      }
      try {
        const { usbVendorId, usbProductId } = port.getInfo();
        const again = (await webSerial().getPorts()).find((p) => {
          const info = p.getInfo();
          return p !== port && info.usbVendorId === usbVendorId && info.usbProductId === usbProductId;
        });
        if (again) {
          await lines.console.adopt(again, baud);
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

/** Sends one line of text, ending it with CR LF as serial consoles expect. */
export async function sendLine(id: LineId, text: string): Promise<void> {
  try {
    await lines[id].write(new TextEncoder().encode(`${text}\r\n`));
  } catch (err) {
    useSerial.getState().patch(id, { error: { key: "error.write", detail: err instanceof Error ? err.message : String(err) } });
  }
}
