// WebUSB side of the RP2350 flasher: device identities, the firmware's reset interface, and a PICOBOOT transport over a USBDevice.

import { Rp2FlashError } from "./errors";
import type { PicobootTransport } from "./picoboot";
import type {
  UsbConfiguration,
  UsbControlTransferParameters,
  UsbDevice,
  UsbDirection,
  UsbEndpoint,
  UsbTransferStatus,
} from "./webusb";

/** Raspberry Pi's vendor ID. */
export const VID_RASPBERRY_PI = 0x2e8a;
/** The running firmware: pico-sdk's stdio USB PID on the RP2350 (ports/rp2350/src/usb.rs, docs/decisions.md A-11). */
export const PID_FIRMWARE = 0x0009;
/** The RP2350 boot ROM in BOOTSEL (`PRODUCT_ID_RP2350_USBBOOT` in picotool). */
export const PID_BOOTSEL = 0x000f;

const VENDOR_CLASS = 0xff;
// The picotool reset interface, as ports/rp2350/src/usb.rs declares it
// (values from pico-sdk `pico/usb_reset_interface.h`).
const RESET_INTERFACE_SUBCLASS = 0x00;
const RESET_INTERFACE_PROTOCOL = 0x01;
const RESET_REQUEST_BOOTSEL = 0x01;
/**
 * wValue of the BOOTSEL request: bit 0 disables the boot ROM's mass storage
 * interface, as `picotool load -f` asks (`disable_mask = 1` before
 * `reboot_device` in picotool `main.cpp`), so no drive pops up on the desktop.
 * The PICOBOOT interface stays enabled (bit 1 clear).
 */
const BOOTSEL_DISABLE_MSD = 0x01;

/** How long one transfer may take. picotool waits 3 s for a command and 10 s for data and acks. */
export const TRANSFER_TIMEOUT_MS = 10_000;

export function isBootsel(d: UsbDevice): boolean {
  return d.vendorId === VID_RASPBERRY_PI && d.productId === PID_BOOTSEL;
}

export function isFirmware(d: UsbDevice): boolean {
  return d.vendorId === VID_RASPBERRY_PI && d.productId === PID_FIRMWARE;
}

export interface PicobootInterface {
  interfaceNumber: number;
  inEp: UsbEndpoint;
  outEp: UsbEndpoint;
}

/**
 * Finds PICOBOOT by its descriptor (vendor class, one bulk IN and one bulk OUT
 * endpoint), not by index: it is interface 1 next to mass storage and
 * interface 0 when mass storage is disabled (`picoboot_open_device` picks by
 * the interface count; matching the descriptor covers both).
 */
export function findPicobootInterface(config: UsbConfiguration | null): PicobootInterface | null {
  for (const intf of config?.interfaces ?? []) {
    const alt = intf.alternates[0];
    if (!alt || alt.interfaceClass !== VENDOR_CLASS || alt.endpoints.length !== 2) continue;
    const inEp = alt.endpoints.find((e) => e.direction === "in" && e.type === "bulk");
    const outEp = alt.endpoints.find((e) => e.direction === "out" && e.type === "bulk");
    if (inEp && outEp) return { interfaceNumber: intf.interfaceNumber, inEp, outEp };
  }
  return null;
}

/** The firmware's picotool reset interface (vendor class, subclass 0, protocol 1, no endpoints). */
export function findResetInterface(config: UsbConfiguration | null): number | null {
  for (const intf of config?.interfaces ?? []) {
    const alt = intf.alternates[0];
    if (
      alt &&
      alt.interfaceClass === VENDOR_CLASS &&
      alt.interfaceSubclass === RESET_INTERFACE_SUBCLASS &&
      alt.interfaceProtocol === RESET_INTERFACE_PROTOCOL
    ) {
      return intf.interfaceNumber;
    }
  }
  return null;
}

function withTimeout<T>(p: Promise<T>, what: string, ms = TRANSFER_TIMEOUT_MS): Promise<T> {
  // WebUSB transfers have no timeout of their own; closing the device (done
  // by the flasher on every exit) cancels the transfer left pending here.
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new Rp2FlashError("timeout", `${what} did not finish within ${ms} ms`)), ms);
  });
  return Promise.race([p, timeout]).finally(() => clearTimeout(timer));
}

/** Maps a DOMException from open/claim to a clear error. */
export function claimError(err: unknown, what: string): Rp2FlashError {
  const detail = err instanceof Error ? err.message : String(err);
  return new Rp2FlashError(
    "busy",
    `cannot open the ${what} (${detail}). Close picotool and any other tab using the board. ` +
      "On Windows the interface needs the WinUSB driver (install it with Zadig); on Linux, a udev rule " +
      "must give your user access to USB devices with vendor ID 2e8a.",
  );
}

/** Opens the device and selects configuration 1 when none is set (WebUSB does not do it for us). */
export async function openDevice(device: UsbDevice, what: string): Promise<void> {
  try {
    if (!device.opened) await device.open();
    if (device.configuration === null) await device.selectConfiguration(1);
  } catch (err) {
    throw claimError(err, what);
  }
}

/**
 * Asks the running firmware to reboot into BOOTSEL through its reset
 * interface, as `picotool load -f` does (`reboot_device` in picotool
 * `main.cpp`: claim the interface, class request RESET_REQUEST_BOOTSEL to it).
 * The firmware answers and then reboots (ports/rp2350/src/usb.rs,
 * `PicotoolReset::control_out`), so the result of the request is ignored,
 * as picotool ignores it: the device may vanish before the status stage.
 */
export async function rebootToBootsel(device: UsbDevice): Promise<void> {
  await openDevice(device, "running firmware");
  const intf = findResetInterface(device.configuration);
  if (intf === null) {
    await device.close().catch(() => undefined);
    throw new Rp2FlashError(
      "no-interface",
      "the board runs a firmware without the picotool reset interface. Hold BOOTSEL while plugging it in, then flash again.",
    );
  }
  try {
    await device.claimInterface(intf);
  } catch (err) {
    await device.close().catch(() => undefined);
    throw claimError(err, "reset interface of the firmware");
  }
  const setup: UsbControlTransferParameters = {
    requestType: "class",
    recipient: "interface",
    request: RESET_REQUEST_BOOTSEL,
    value: BOOTSEL_DISABLE_MSD,
    index: intf,
  };
  await withTimeout(device.controlTransferOut(setup), "the reset request", 2000).catch(() => undefined);
  await device.close().catch(() => undefined);
}

/** PICOBOOT over WebUSB on a claimed interface. */
export class WebUsbTransport implements PicobootTransport {
  constructor(
    private readonly device: UsbDevice,
    private readonly intf: PicobootInterface,
  ) {}

  get inPacketSize(): number {
    return this.intf.inEp.packetSize;
  }

  private ep(dir: UsbDirection): UsbEndpoint {
    return dir === "in" ? this.intf.inEp : this.intf.outEp;
  }

  async bulkOut(data: Uint8Array): Promise<UsbTransferStatus> {
    // WebUSB takes the endpoint number, not the address with the 0x80 bit.
    const r = await withTimeout(this.device.transferOut(this.intf.outEp.endpointNumber, data), "a bulk OUT transfer");
    return r.status === "ok" && r.bytesWritten !== data.length ? "babble" : r.status;
  }

  async bulkIn(length: number): Promise<{ status: UsbTransferStatus; data: Uint8Array }> {
    const r = await withTimeout(this.device.transferIn(this.intf.inEp.endpointNumber, length), "a bulk IN transfer");
    const data = r.data ? new Uint8Array(r.data.buffer, r.data.byteOffset, r.data.byteLength) : new Uint8Array(0);
    return { status: r.status, data };
  }

  async isHalted(dir: UsbDirection): Promise<boolean> {
    const ep = this.ep(dir);
    // GET_STATUS to the endpoint, as `is_halted` in picoboot_connection.c;
    // wIndex is the endpoint address.
    const address = ep.endpointNumber | (dir === "in" ? 0x80 : 0);
    // A failed GET_STATUS counts as not halted, as in `is_halted`.
    const r = await withTimeout(
      this.device.controlTransferIn(
        { requestType: "standard", recipient: "endpoint", request: 0x00, value: 0, index: address },
        2,
      ),
      "GET_STATUS",
    ).catch(() => null);
    return r !== null && r.status === "ok" && r.data !== undefined && r.data.byteLength >= 1 && (r.data.getUint8(0) & 1) !== 0;
  }

  async clearHalt(dir: UsbDirection): Promise<void> {
    await withTimeout(this.device.clearHalt(dir, this.ep(dir).endpointNumber), "clearing a halted endpoint");
  }

  async controlOut(request: number, value: number): Promise<UsbTransferStatus> {
    const r = await withTimeout(
      this.device.controlTransferOut({
        requestType: "vendor",
        recipient: "interface",
        request,
        value,
        index: this.intf.interfaceNumber,
      }),
      "a PICOBOOT control request",
    );
    return r.status;
  }

  async controlIn(request: number, length: number): Promise<Uint8Array> {
    const r = await withTimeout(
      this.device.controlTransferIn(
        { requestType: "vendor", recipient: "interface", request, value: 0, index: this.intf.interfaceNumber },
        length,
      ),
      "a PICOBOOT control request",
    );
    if (r.status !== "ok" || !r.data) throw new Rp2FlashError("command-failed", `CMD_STATUS failed (${r.status})`);
    return new Uint8Array(r.data.buffer, r.data.byteOffset, r.data.byteLength);
  }
}
