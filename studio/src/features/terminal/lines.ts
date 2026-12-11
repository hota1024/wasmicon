// The two serial lines (USB console, UART adapter) as app-wide singletons, with a store the UI and commands read.
//
// The lines live outside React so a terminal panel, a palette command and the
// status bar all act on the same open port.

import { create } from "zustand";
import { hasWebSerial } from "../../core/device/types";
import { WebSerialLine } from "./serial";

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
  baud: number;
  error: LineError | null;
}

interface SerialState {
  lines: Record<LineId, LineState>;
  patch(id: LineId, p: Partial<LineState>): void;
}

const initial = (): LineState => ({ connected: false, busy: false, baud: DEFAULT_BAUD, error: null });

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

/** Sends one line of text, ending it with CR LF as serial consoles expect. */
export async function sendLine(id: LineId, text: string): Promise<void> {
  try {
    await lines[id].write(new TextEncoder().encode(`${text}\r\n`));
  } catch (err) {
    useSerial.getState().patch(id, { error: { key: "error.write", detail: err instanceof Error ? err.message : String(err) } });
  }
}
