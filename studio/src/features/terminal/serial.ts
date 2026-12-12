// A SerialLine over Web Serial: opens a port the user picks, pumps received bytes to listeners, and closes cleanly.
//
// The DOM library shipped with TypeScript has no Web Serial types, so the
// small subset used here is declared locally.

import type { SerialLine } from "../../core/device/types";

export interface WebSerialPort extends EventTarget {
  readonly readable: ReadableStream<Uint8Array> | null;
  readonly writable: WritableStream<Uint8Array> | null;
  open(options: { baudRate: number }): Promise<void>;
  close(): Promise<void>;
  getInfo(): { usbVendorId?: number; usbProductId?: number };
}

export interface WebSerial extends EventTarget {
  requestPort(options?: { filters?: unknown[] }): Promise<WebSerialPort>;
  getPorts(): Promise<WebSerialPort[]>;
}

export function webSerial(): WebSerial {
  const serial = (navigator as unknown as { serial?: WebSerial }).serial;
  if (!serial) throw new Error("Web Serial is not available in this browser");
  return serial;
}

/** Why a line closed without the user asking: the device went away or the stream failed for good. */
export type LossListener = (reason: string) => void;

export class WebSerialLine implements SerialLine {
  private port: WebSerialPort | null = null;
  private reader: ReadableStreamDefaultReader<Uint8Array> | null = null;
  private pump: Promise<void> | null = null;
  /** Set while we close the port ourselves, so the read loop does not report a loss. */
  private stopping = false;
  private readonly dataListeners = new Set<(data: Uint8Array) => void>();
  private readonly stateListeners = new Set<(connected: boolean) => void>();
  private readonly lossListeners = new Set<LossListener>();

  constructor(readonly label: string) {}

  get connected(): boolean {
    return this.port !== null;
  }

  /** Asks the user for a port (only among `filters` when given) and opens it. */
  async connect(baud: number, filters?: Array<{ usbVendorId: number; usbProductId?: number }>): Promise<void> {
    if (this.port) return;
    // requestPort must be the first await: the browser only shows its chooser
    // while the click (or key press) that started this call is still active.
    const port = await webSerial().requestPort(filters ? { filters } : undefined);
    await port.open({ baudRate: baud });
    this.attach(port);
  }

  /** Reopens the same port at another baud rate; the browser needs a close and an open for that. */
  async setBaud(baud: number): Promise<void> {
    const port = this.port;
    if (!port) return;
    await this.stop(port);
    try {
      await port.open({ baudRate: baud });
    } catch (err) {
      this.detach();
      throw err;
    }
    this.attach(port);
  }

  async disconnect(): Promise<void> {
    const port = this.port;
    if (!port) return;
    await this.stop(port);
    this.detach();
  }

  /** The open port, if any; the flasher compares it with the ports it may use. */
  get currentPort(): WebSerialPort | null {
    return this.port;
  }

  /**
   * Closes the port and hands it out, still granted, so a flasher can open it
   * itself: an ESP board flashes over the same USB port its console uses.
   */
  async release(): Promise<WebSerialPort | null> {
    const port = this.port;
    if (!port) return null;
    await this.stop(port);
    this.detach();
    return port;
  }

  /** Opens a port that is already granted (no chooser) and reads from it, as `connect` does. */
  async adopt(port: WebSerialPort, baud: number): Promise<void> {
    if (this.port) return;
    await port.open({ baudRate: baud });
    this.attach(port);
  }

  async write(data: Uint8Array): Promise<void> {
    const writable = this.port?.writable;
    if (!writable) throw new Error(`${this.label} is not connected`);
    const writer = writable.getWriter();
    try {
      await writer.write(data);
    } finally {
      writer.releaseLock();
    }
  }

  onData(cb: (data: Uint8Array) => void): () => void {
    this.dataListeners.add(cb);
    return () => this.dataListeners.delete(cb);
  }

  onStateChange(cb: (connected: boolean) => void): () => void {
    this.stateListeners.add(cb);
    return () => this.stateListeners.delete(cb);
  }

  /** Subscribes to unrequested disconnects (unplugged device, fatal read error). */
  onLoss(cb: LossListener): () => void {
    this.lossListeners.add(cb);
    return () => this.lossListeners.delete(cb);
  }

  private attach(port: WebSerialPort): void {
    this.port = port;
    this.stopping = false;
    port.addEventListener("disconnect", this.onUnplug);
    this.pump = this.readLoop(port);
    for (const l of this.stateListeners) l(true);
  }

  private detach(): void {
    this.port?.removeEventListener("disconnect", this.onUnplug);
    this.port = null;
    this.pump = null;
    for (const l of this.stateListeners) l(false);
  }

  /** Ends the read loop, waits for it to release its lock, then closes the port. */
  private async stop(port: WebSerialPort): Promise<void> {
    this.stopping = true;
    try {
      await this.reader?.cancel();
    } catch {
      // The stream may already be errored (device gone); the loop ends either way.
    }
    await this.pump;
    try {
      await port.close();
    } catch {
      // Closing a port whose device vanished rejects; the port is unusable anyway.
    }
  }

  private readonly onUnplug = () => {
    const port = this.port;
    if (!port || this.stopping) return;
    void this.stop(port).then(() => {
      this.detach();
      for (const l of this.lossListeners) l("unplugged");
    });
  };

  private async readLoop(port: WebSerialPort): Promise<void> {
    let failure: unknown = null;
    // `readable` is replaced after a recoverable error (framing, parity, break)
    // and becomes null after a fatal one, so the loop resumes only while it exists.
    while (port.readable && !this.stopping) {
      const reader = port.readable.getReader();
      this.reader = reader;
      try {
        for (;;) {
          const { value, done } = await reader.read();
          if (done) break;
          if (value && value.length > 0) for (const l of this.dataListeners) l(value);
        }
      } catch (err) {
        failure = err;
      } finally {
        reader.releaseLock();
        this.reader = null;
      }
    }
    if (this.stopping || this.port !== port) return;
    // The stream ended without us asking: the device was unplugged or failed.
    this.stopping = true;
    try {
      await port.close();
    } catch {
      // Already unusable.
    }
    this.detach();
    const reason = failure instanceof Error ? failure.message : "closed";
    for (const l of this.lossListeners) l(reason);
  }
}
