// RP2350 flasher: reboots a running firmware into BOOTSEL and writes the app slot and config slot over PICOBOOT (WebUSB).
//
// What `deploy` does with `picotool load -F` and `picotool reboot`
// (tools/wasmicon-cli/src/deploy.rs), done from the browser.
//
// Permission and user gestures. The browser shows its device chooser
// (`navigator.usb.requestDevice`) only during a click, and it grants access
// per device identity (vendor ID, product ID, serial number). The running
// firmware (2E8A:0009) and the boot ROM in BOOTSEL (2E8A:000F) are two
// identities, so the first flash of a board needs two picks:
//
// 1. `flash()` first looks for a device the page may already use
//    (`getDevices`): a board in BOOTSEL goes straight to PICOBOOT, a running
//    firmware is rebooted into BOOTSEL. With neither, it calls
//    `requestDevice`, which only works while the click that started the
//    flash is recent. The build runs before `flash()`, so it may not be:
//    then `flash()` throws `Rp2FlashError` with code `needs-gesture` and
//    `gesture: "pair"`.
// 2. After the reboot, `flash()` waits for the BOOTSEL device to show up in
//    `getDevices`. It does only once the page was granted it, so the first
//    time `flash()` throws `needs-gesture` with `gesture: "bootsel"` (the
//    board now waits in BOOTSEL).
//
// For either, the UI shows a button ("Select the board", "Select the board
// in BOOTSEL mode"); its click handler calls `requestAccess(gesture)` and,
// when that resolves, `flash()` again with the same request. The second
// `flash()` finds the device through `getDevices`. Later flashes of the same
// board need no extra click: both identities stay granted.

import { profileByName } from "../../../core/boards";
import type { FlashProgress, FlashRequest, Flasher } from "../../../core/device/types";
import { abortError, type GestureKind, Rp2FlashError, throwIfAborted } from "./errors";
import { Picoboot, releaseSession, runFlashSequence } from "./picoboot";
import {
  claimError,
  findPicobootInterface,
  isBootsel,
  isFirmware,
  openDevice,
  PID_BOOTSEL,
  PID_FIRMWARE,
  rebootToBootsel,
  VID_RASPBERRY_PI,
  WebUsbTransport,
} from "./usb";
import { type Usb, type UsbDevice, type UsbDeviceFilter, webUsb } from "./webusb";

export { Rp2FlashError } from "./errors";
export type { GestureKind, Rp2ErrorCode } from "./errors";

export interface Rp2FlasherOptions {
  /** The WebUSB entry point; tests pass a fake. */
  usb?: () => Usb | null;
  /** How long to wait for the BOOTSEL device after the reboot request. picotool waits 1.2 s per try. */
  bootselWaitMs?: number;
  pollMs?: number;
}

const FIRMWARE_FILTER: UsbDeviceFilter = { vendorId: VID_RASPBERRY_PI, productId: PID_FIRMWARE };
const BOOTSEL_FILTER: UsbDeviceFilter = { vendorId: VID_RASPBERRY_PI, productId: PID_BOOTSEL };

function sleep(ms: number, signal?: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    const t = setTimeout(() => {
      signal?.removeEventListener("abort", onAbort);
      resolve();
    }, ms);
    const onAbort = () => {
      clearTimeout(t);
      reject(abortError());
    };
    signal?.addEventListener("abort", onAbort, { once: true });
  });
}

function errorName(err: unknown): string {
  return typeof err === "object" && err !== null && "name" in err ? String((err as { name: unknown }).name) : "";
}

const GESTURE_MESSAGE: Record<GestureKind, string> = {
  pair: "the browser needs a click to show the device chooser: select the board, then flash again",
  bootsel:
    "the board rebooted into BOOTSEL mode, which the browser treats as a new device: " +
    "click to select it (RP2 Boot), then flash again",
};

export class Rp2Flasher implements Flasher {
  readonly simulated = false;

  /**
   * Serial number of the last board seen, to pick the same board in BOOTSEL:
   * the firmware reports the chip id the boot ROM reports (docs/decisions.md A-12).
   */
  private serial: string | undefined;

  constructor(private readonly options: Rp2FlasherOptions = {}) {}

  private usb(): Usb {
    const usb = (this.options.usb ?? webUsb)();
    if (!usb) {
      throw new Rp2FlashError("no-webusb", "this browser has no WebUSB; flash from Chrome or Edge");
    }
    return usb;
  }

  /**
   * Shows the browser's device chooser. Call it directly in a click handler
   * (after a `needs-gesture` error), then call `flash()` again.
   */
  async requestAccess(kind: GestureKind): Promise<void> {
    const usb = this.usb();
    const filters =
      kind === "bootsel"
        ? [this.serial ? { ...BOOTSEL_FILTER, serialNumber: this.serial } : BOOTSEL_FILTER]
        : [FIRMWARE_FILTER, BOOTSEL_FILTER];
    const device = await this.request(usb, filters, kind);
    this.serial = device.serialNumber ?? this.serial;
  }

  async flash(req: FlashRequest, onProgress: (p: FlashProgress) => void, signal?: AbortSignal): Promise<void> {
    if (req.firmware) {
      // A firmware must end below the app slot, or writing it erases the
      // slot (docs/firmware-manager.md §10). core/firmware checks the image
      // first; this guards the transfer itself.
      const slot = profileByName(req.board)?.appSlotOffset ?? 0;
      const end = Math.max(0, ...req.regions.map((r) => r.offset + r.bytes.length));
      if (req.regions.length === 0 || end > slot) {
        throw new Rp2FlashError("bad-request", `the firmware reaches 0x${end.toString(16)}, past the app slot at 0x${slot.toString(16)}`);
      }
    }
    // The RP2040 boot ROM speaks PICOBOOT too, but has no REBOOT2 and a
    // different BOOTSEL PID, and the RP2040 is not an evaluation board.
    if (req.board !== "rp2350") {
      throw new Rp2FlashError("bad-request", `\`${req.board}\` is not flashed over PICOBOOT here; only rp2350 is`);
    }
    const usb = this.usb();
    throwIfAborted(signal);
    onProgress({ stage: "connect", fraction: 0, message: "find the board" });

    const device = await this.bootselDevice(usb, onProgress, signal);
    await this.flashBootsel(device, req, onProgress, signal);
  }

  /** The board in BOOTSEL, rebooting a running firmware into it first. */
  private async bootselDevice(
    usb: Usb,
    onProgress: (p: FlashProgress) => void,
    signal?: AbortSignal,
  ): Promise<UsbDevice> {
    const known = await usb.getDevices();
    const ready = this.pick(known.filter(isBootsel));
    if (ready) return ready;

    let firmware = this.pick(known.filter(isFirmware));
    if (!firmware) {
      const chosen = await this.request(usb, [FIRMWARE_FILTER, BOOTSEL_FILTER], "pair");
      if (isBootsel(chosen)) return chosen;
      firmware = chosen;
    }
    this.serial = firmware.serialNumber ?? this.serial;

    throwIfAborted(signal);
    onProgress({ stage: "connect", fraction: 0.2, message: "reboot the board into BOOTSEL" });
    await rebootToBootsel(firmware);

    const wait = this.options.bootselWaitMs ?? 8000;
    const poll = this.options.pollMs ?? 250;
    for (let waited = 0; waited <= wait; waited += poll) {
      await sleep(poll, signal);
      // Only the board just rebooted, when its serial is known: another board
      // already in BOOTSEL is not the one the user picked.
      const bootsel = (await usb.getDevices()).filter(isBootsel);
      const found = firmware.serialNumber
        ? bootsel.find((d) => d.serialNumber === firmware.serialNumber)
        : this.pick(bootsel);
      if (found) return found;
    }
    // Not granted yet (first time), or the board did not reboot. The click
    // that follows tells which: the chooser lists the board or not.
    throw new Rp2FlashError("needs-gesture", GESTURE_MESSAGE.bootsel, "bootsel");
  }

  /** Prefers the board seen last (by serial), so a second board on the bus is left alone. */
  private pick(devices: UsbDevice[]): UsbDevice | undefined {
    if (this.serial) {
      const same = devices.find((d) => d.serialNumber === this.serial);
      if (same) return same;
    }
    return devices.length === 1 ? devices[0] : devices.find((d) => d.serialNumber === undefined) ?? devices[0];
  }

  private async request(usb: Usb, filters: UsbDeviceFilter[], kind: GestureKind): Promise<UsbDevice> {
    try {
      return await usb.requestDevice({ filters });
    } catch (err) {
      const name = errorName(err);
      // SecurityError: no recent click (the build took too long, or this is
      // the BOOTSEL step). NotFoundError: the chooser was closed.
      if (name === "SecurityError") throw new Rp2FlashError("needs-gesture", GESTURE_MESSAGE[kind], kind);
      if (name === "NotFoundError") throw new Rp2FlashError("no-device", "no board was selected");
      throw err;
    }
  }

  private async flashBootsel(
    device: UsbDevice,
    req: FlashRequest,
    onProgress: (p: FlashProgress) => void,
    signal?: AbortSignal,
  ): Promise<void> {
    this.serial = device.serialNumber ?? this.serial;
    await openDevice(device, "board in BOOTSEL mode");
    const intf = findPicobootInterface(device.configuration);
    if (!intf) {
      await device.close().catch(() => undefined);
      throw new Rp2FlashError("no-interface", "the board in BOOTSEL mode has no PICOBOOT interface");
    }
    try {
      await device.claimInterface(intf.interfaceNumber);
    } catch (err) {
      await device.close().catch(() => undefined);
      throw claimError(err, "PICOBOOT interface");
    }
    const pb = new Picoboot(new WebUsbTransport(device, intf));
    let ok = false;
    try {
      await runFlashSequence(pb, req.regions, { onProgress, signal });
      ok = true;
    } finally {
      if (!ok) await releaseSession(pb);
      // After REBOOT2 the device is gone (it reboots after 500 ms), so
      // release and close may fail; there is nothing left to undo then.
      await device.releaseInterface(intf.interfaceNumber).catch(() => undefined);
      await device.close().catch(() => undefined);
    }
  }
}
