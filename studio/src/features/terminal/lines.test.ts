// Tests the Console's port choice against a fake Web Serial: the board's USB filter, telling the RP2350's console by its output, and reopening a known console.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useWorkbench } from "../../state/workbench";
import { SILENT_MS, forgetConsole, knownConsoles } from "./console-port";
import { connectLine, disconnectLine, lines, useSerial } from "./lines";

class FakePort extends EventTarget {
  readable: ReadableStream<Uint8Array> | null = null;
  writable: WritableStream<Uint8Array> | null = null;
  private ctl: ReadableStreamDefaultController<Uint8Array> | null = null;
  opens = 0;
  constructor(private readonly info: { usbVendorId?: number; usbProductId?: number }) {
    super();
  }
  getInfo() {
    return this.info;
  }
  async open() {
    this.opens++;
    this.readable = new ReadableStream<Uint8Array>({ start: (c) => void (this.ctl = c) });
    this.writable = new WritableStream<Uint8Array>();
  }
  async close() {
    this.readable = null;
    this.writable = null;
  }
  send(text: string) {
    this.ctl?.enqueue(new TextEncoder().encode(text));
  }
}

const RP = { usbVendorId: 0x2e8a, usbProductId: 0x0009 };
const ESP = { usbVendorId: 0x303a, usbProductId: 0x1001 };

let chosen: FakePort | null;
const requestPort = vi.fn(async (_options?: { filters?: unknown[] }) => {
  if (!chosen) throw new DOMException("No port selected by the user.", "NotFoundError");
  return chosen;
});

const tick = () => new Promise((r) => setTimeout(r, 0));

beforeEach(() => {
  vi.stubGlobal("navigator", { serial: Object.assign(new EventTarget(), { requestPort, getPorts: async () => [] }) });
  requestPort.mockClear();
  chosen = null;
  for (const p of [...knownConsoles()]) forgetConsole(p);
});

afterEach(async () => {
  await disconnectLine("console");
  await disconnectLine("uart");
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("Console port", () => {
  it("offers only the RP2350's USB device and marks the port that sends output as the console", async () => {
    useWorkbench.setState({ board: "rp2350" });
    chosen = new FakePort(RP);
    await connectLine("console");
    expect(requestPort.mock.calls[0]![0]).toEqual({ filters: [RP] });
    expect(useSerial.getState().lines.console.identity).toBe("waiting");
    chosen.send("[info] blink start\r\n");
    await tick();
    expect(useSerial.getState().lines.console.identity).toBe("console");

    // Connect again opens the known console without the chooser.
    await disconnectLine("console");
    expect(useSerial.getState().lines.console.identity).toBe("none");
    await connectLine("console");
    expect(requestPort).toHaveBeenCalledTimes(1);
    expect(lines.console.currentPort).toBe(chosen);
    expect(useSerial.getState().lines.console.identity).toBe("console");
  });

  it("says a silent RP2350 port may be the control port", async () => {
    vi.useFakeTimers();
    useWorkbench.setState({ board: "rp2350" });
    chosen = new FakePort({ ...RP });
    await connectLine("console");
    expect(useSerial.getState().lines.console.identity).toBe("waiting");
    vi.advanceTimersByTime(SILENT_MS + 1);
    expect(useSerial.getState().lines.console.identity).toBe("silent");
    // Output later still settles it.
    chosen.send("x");
    vi.useRealTimers();
    await tick();
    expect(useSerial.getState().lines.console.identity).toBe("console");
  });

  it("narrows an ESP board to its USB-Serial-JTAG with no identity check, and leaves the UART unfiltered", async () => {
    useWorkbench.setState({ board: "esp32s3" });
    chosen = new FakePort(ESP);
    await connectLine("console");
    expect(requestPort.mock.calls[0]![0]).toEqual({ filters: [ESP] });
    expect(useSerial.getState().lines.console.identity).toBe("none");
    chosen = new FakePort({});
    await connectLine("uart");
    expect(requestPort.mock.calls[1]![0]).toBeUndefined();
  });

  it("says what the narrowed list held when no port was chosen", async () => {
    useWorkbench.setState({ board: "esp32c5" });
    await connectLine("console");
    expect(useSerial.getState().lines.console.error).toEqual({ key: "error.noneChosen", detail: "esp32c5" });
    expect(useSerial.getState().lines.console.connected).toBe(false);
  });
});
