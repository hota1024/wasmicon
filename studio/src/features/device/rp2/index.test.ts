// Tests the RP2350 flasher's device flow (permission, reboot into BOOTSEL, user gestures) against a fake WebUSB.

import { describe, expect, it } from "vitest";
import type { FlashRequest } from "../../../core/device/types";
import { Rp2FlashError } from "./errors";
import { FakeBootrom } from "./fake-bootrom";
import { Rp2Flasher } from "./index";
import { PC_REBOOT2, PC_WRITE, SECTOR } from "./picoboot";
import type {
  Usb,
  UsbBytes,
  UsbConfiguration,
  UsbControlTransferParameters,
  UsbDevice,
  UsbDeviceFilter,
  UsbInTransferResult,
  UsbOutTransferResult,
} from "./webusb";

const SERIAL = "0123456789ABCDEF";
const OUT_EP = 3;
const IN_EP = 4;
const RESET_IFACE = 4;

function bytesOf(data: UsbBytes | undefined): Uint8Array {
  if (!data) return new Uint8Array(0);
  if (data instanceof Uint8Array) return data;
  if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  return new Uint8Array(data);
}

function view(u: Uint8Array): DataView {
  return new DataView(u.buffer, u.byteOffset, u.byteLength);
}

function intf(n: number, cls: number, sub: number, proto: number, eps = false) {
  return {
    interfaceNumber: n,
    claimed: false,
    alternates: [
      {
        alternateSetting: 0,
        interfaceClass: cls,
        interfaceSubclass: sub,
        interfaceProtocol: proto,
        endpoints: eps
          ? [
              { endpointNumber: OUT_EP, direction: "out" as const, type: "bulk" as const, packetSize: 64 },
              { endpointNumber: IN_EP, direction: "in" as const, type: "bulk" as const, packetSize: 64 },
            ]
          : [],
      },
    ],
  };
}

/** A USBDevice that forwards the PICOBOOT interface to a FakeBootrom, or answers the firmware's reset request. */
class FakeDevice implements UsbDevice {
  readonly vendorId = 0x2e8a;
  opened = false;
  configuration: UsbConfiguration | null = null;
  readonly claimed = new Set<number>();
  readonly controlOuts: UsbControlTransferParameters[] = [];
  claimFails = false;

  constructor(
    readonly productId: number,
    private readonly config: UsbConfiguration,
    private readonly host: FakeUsb,
    readonly rom: FakeBootrom | null,
    readonly serialNumber: string | undefined = SERIAL,
  ) {}

  async open() {
    this.opened = true;
  }
  async close() {
    this.opened = false;
    this.claimed.clear();
  }
  async selectConfiguration(v: number) {
    expect(v).toBe(1);
    this.configuration = this.config;
  }
  async claimInterface(n: number) {
    if (!this.opened || !this.configuration) throw new DOMException("not open", "InvalidStateError");
    if (this.claimFails) throw new DOMException("Unable to claim interface.", "NetworkError");
    this.claimed.add(n);
  }
  async releaseInterface(n: number) {
    this.claimed.delete(n);
  }
  private picoboot(): FakeBootrom {
    expect(this.claimed.size).toBe(1);
    return this.rom!;
  }
  async controlTransferIn(setup: UsbControlTransferParameters, length: number): Promise<UsbInTransferResult> {
    const rom = this.picoboot();
    if (setup.requestType === "standard") {
      expect(setup).toMatchObject({ recipient: "endpoint", request: 0 });
      const halted = await rom.isHalted(setup.index & 0x80 ? "in" : "out");
      return { status: "ok", data: view(Uint8Array.of(halted ? 1 : 0, 0)) };
    }
    expect(setup).toMatchObject({ requestType: "vendor", recipient: "interface" });
    return { status: "ok", data: view(await rom.controlIn(setup.request, length)) };
  }
  async controlTransferOut(setup: UsbControlTransferParameters): Promise<UsbOutTransferResult> {
    this.controlOuts.push(setup);
    if (setup.requestType === "class") {
      // The firmware's reset interface: it reboots into BOOTSEL.
      expect(this.claimed.has(setup.index)).toBe(true);
      this.host.rebootIntoBootsel(this);
      return { status: "ok", bytesWritten: 0 };
    }
    return { status: await this.picoboot().controlOut(setup.request, setup.value), bytesWritten: 0 };
  }
  async transferIn(ep: number, length: number): Promise<UsbInTransferResult> {
    expect(ep).toBe(IN_EP);
    const r = await this.picoboot().bulkIn(length);
    return { status: r.status, data: view(r.data) };
  }
  async transferOut(ep: number, data: UsbBytes): Promise<UsbOutTransferResult> {
    expect(ep).toBe(OUT_EP);
    const b = bytesOf(data);
    return { status: await this.picoboot().bulkOut(b), bytesWritten: b.length };
  }
  async clearHalt(dir: "in" | "out", ep: number) {
    expect(ep).toBe(dir === "in" ? IN_EP : OUT_EP);
    await this.picoboot().clearHalt(dir);
  }
}

/** navigator.usb with per-identity permission and a click flag standing in for user activation. */
class FakeUsb implements Usb {
  present: FakeDevice[] = [];
  readonly granted = new Set<string>();
  activation = false;
  /** Pick nothing in the chooser. */
  cancelChooser = false;
  readonly requests: UsbDeviceFilter[][] = [];
  readonly rom = new FakeBootrom();
  /** Whether the BOOTSEL device leaves mass storage out (interface 0 only). */
  msdDisabled = true;

  private key(d: UsbDevice) {
    return `${d.productId}:${d.serialNumber}`;
  }

  grant(d: UsbDevice) {
    this.granted.add(this.key(d));
  }

  firmware(): FakeDevice {
    const config: UsbConfiguration = {
      configurationValue: 1,
      interfaces: [intf(0, 2, 2, 0), intf(1, 10, 0, 0), intf(2, 2, 2, 0), intf(3, 10, 0, 0), intf(RESET_IFACE, 0xff, 0, 1)],
    };
    return new FakeDevice(0x0009, config, this, null);
  }

  bootsel(): FakeDevice {
    const config: UsbConfiguration = {
      configurationValue: 1,
      interfaces: this.msdDisabled ? [intf(0, 0xff, 0, 0, true)] : [intf(0, 8, 6, 0x50), intf(1, 0xff, 0, 0, true)],
    };
    return new FakeDevice(0x000f, config, this, this.rom);
  }

  rebootIntoBootsel(fw: FakeDevice) {
    this.present = this.present.filter((d) => d !== fw);
    this.present.push(this.bootsel());
  }

  async getDevices(): Promise<UsbDevice[]> {
    return this.present.filter((d) => this.granted.has(this.key(d)));
  }

  async requestDevice({ filters }: { filters: UsbDeviceFilter[] }): Promise<UsbDevice> {
    this.requests.push(filters);
    if (!this.activation) throw new DOMException("Must be handling a user gesture to show a permission request.", "SecurityError");
    const match = this.present.find((d) =>
      filters.some(
        (f) =>
          (f.vendorId === undefined || f.vendorId === d.vendorId) &&
          (f.productId === undefined || f.productId === d.productId) &&
          (f.serialNumber === undefined || f.serialNumber === d.serialNumber),
      ),
    );
    if (!match || this.cancelChooser) throw new DOMException("No device selected.", "NotFoundError");
    this.grant(match);
    return match;
  }

  addEventListener() {}
  removeEventListener() {}
}

function request(board = "rp2350"): FlashRequest {
  const app = new Uint8Array(SECTOR).fill(0xff);
  app.set([1, 2, 3, 4, 5], 0);
  const config = new Uint8Array(SECTOR).fill(0xff);
  config.set([9, 8, 7], 0);
  return {
    board,
    regions: [
      { what: "app slot", offset: 0x10_0000, bytes: app },
      { what: "config slot", offset: 0x18_0000, bytes: config },
    ],
  };
}

function flasher(usb: FakeUsb | null) {
  return new Rp2Flasher({ usb: () => usb, bootselWaitMs: 20, pollMs: 5 });
}

async function failure(p: Promise<unknown>): Promise<Rp2FlashError> {
  const err = await p.then(
    () => null,
    (e: unknown) => e,
  );
  expect(err).toBeInstanceOf(Rp2FlashError);
  return err as Rp2FlashError;
}

function written(usb: FakeUsb) {
  return Array.from(usb.rom.flash.subarray(0x10_0000, 0x10_0005));
}

describe("Rp2Flasher", () => {
  it("flashes a board already in BOOTSEL without asking", async () => {
    const usb = new FakeUsb();
    const dev = usb.bootsel();
    usb.present = [dev];
    usb.grant(dev);
    await flasher(usb).flash(request(), () => {});
    expect(usb.requests).toEqual([]);
    expect(written(usb)).toEqual([1, 2, 3, 4, 5]);
    expect(usb.rom.of(PC_REBOOT2).length).toBe(1);
    expect(dev.opened).toBe(false);
  });

  it("finds PICOBOOT next to mass storage too", async () => {
    const usb = new FakeUsb();
    usb.msdDisabled = false;
    const dev = usb.bootsel();
    usb.present = [dev];
    usb.grant(dev);
    await flasher(usb).flash(request(), () => {});
    expect(written(usb)).toEqual([1, 2, 3, 4, 5]);
  });

  it("reboots a running firmware into BOOTSEL through its reset interface", async () => {
    const usb = new FakeUsb();
    const fw = usb.firmware();
    usb.present = [fw];
    usb.grant(fw);
    usb.grant(usb.bootsel());
    await flasher(usb).flash(request(), () => {});
    expect(fw.controlOuts).toEqual([
      { requestType: "class", recipient: "interface", request: 1, value: 1, index: RESET_IFACE },
    ]);
    expect(written(usb)).toEqual([1, 2, 3, 4, 5]);
  });

  it("asks for a click when the BOOTSEL device is not granted yet, then flashes on the retry", async () => {
    const usb = new FakeUsb();
    const fw = usb.firmware();
    usb.present = [fw];
    usb.grant(fw);
    const f = flasher(usb);
    const err = await failure(f.flash(request(), () => {}));
    expect(err.code).toBe("needs-gesture");
    expect(err.gesture).toBe("bootsel");

    usb.activation = true;
    await f.requestAccess("bootsel");
    expect(usb.requests.at(-1)).toEqual([{ vendorId: 0x2e8a, productId: 0x000f, serialNumber: SERIAL }]);
    usb.activation = false;
    await f.flash(request(), () => {});
    expect(written(usb)).toEqual([1, 2, 3, 4, 5]);
  });

  it("asks for a click when nothing is granted and the click has expired", async () => {
    const usb = new FakeUsb();
    usb.present = [usb.firmware()];
    const err = await failure(flasher(usb).flash(request(), () => {}));
    expect(err.code).toBe("needs-gesture");
    expect(err.gesture).toBe("pair");
    expect(usb.requests[0]).toEqual([
      { vendorId: 0x2e8a, productId: 0x0009 },
      { vendorId: 0x2e8a, productId: 0x000f },
    ]);
  });

  it("pairs during the click that started the flash", async () => {
    const usb = new FakeUsb();
    usb.present = [usb.bootsel()];
    usb.activation = true;
    await flasher(usb).flash(request(), () => {});
    expect(written(usb)).toEqual([1, 2, 3, 4, 5]);
  });

  it("reports a closed chooser", async () => {
    const usb = new FakeUsb();
    usb.present = [usb.firmware()];
    usb.activation = true;
    usb.cancelChooser = true;
    expect((await failure(flasher(usb).flash(request(), () => {}))).code).toBe("no-device");
  });

  it("reports a missing WebUSB", async () => {
    expect((await failure(flasher(null).flash(request(), () => {}))).code).toBe("no-webusb");
  });

  it("reports an interface held by someone else, with the driver hints", async () => {
    const usb = new FakeUsb();
    const dev = usb.bootsel();
    dev.claimFails = true;
    usb.present = [dev];
    usb.grant(dev);
    const err = await failure(flasher(usb).flash(request(), () => {}));
    expect(err.code).toBe("busy");
    expect(err.message).toContain("picotool");
    expect(err.message).toContain("Zadig");
    expect(dev.opened).toBe(false);
  });

  it("refuses other boards, and a firmware that reaches the app slot, before touching USB", async () => {
    const usb = new FakeUsb();
    expect((await failure(flasher(usb).flash(request("esp32s3"), () => {}))).code).toBe("bad-request");
    const fw = { ...request(), firmware: { version: "0.1.0", bytes: new Uint8Array(4) } };
    expect((await failure(flasher(usb).flash(fw, () => {}))).code).toBe("bad-request");
    expect(usb.requests).toEqual([]);
  });

  it("flashes a firmware below the app slot and leaves the slot as it was", async () => {
    const usb = new FakeUsb();
    const dev = usb.bootsel();
    usb.present = [dev];
    usb.grant(dev);
    usb.rom.flash.set([1, 2, 3, 4, 5], 0x10_0000);
    const image = new Uint8Array(2 * SECTOR).fill(0xff);
    image.set([0xaa, 0xbb], 0);
    await flasher(usb).flash(
      { board: "rp2350", regions: [{ what: "firmware", offset: 0, bytes: image }], firmware: { version: "0.1.0", bytes: image } },
      () => {},
    );
    expect(Array.from(usb.rom.flash.subarray(0, 2))).toEqual([0xaa, 0xbb]);
    expect(written(usb)).toEqual([1, 2, 3, 4, 5]);
    expect(usb.rom.of(PC_REBOOT2).length).toBe(1);
  });

  it("gives exclusive access back and closes the device when aborted", async () => {
    const usb = new FakeUsb();
    const dev = usb.bootsel();
    usb.present = [dev];
    usb.grant(dev);
    const ctl = new AbortController();
    const p = flasher(usb).flash(
      request(),
      (pr) => {
        if (pr.stage === "write") ctl.abort();
      },
      ctl.signal,
    );
    await expect(p).rejects.toMatchObject({ name: "AbortError" });
    expect(usb.rom.exclusive).toBe(0);
    expect(usb.rom.rebooted).toBeNull();
    expect(dev.opened).toBe(false);
    // The erase ran; nothing was written.
    expect(usb.rom.flash[0x10_0000]).toBe(0xff);
    expect(usb.rom.of(PC_WRITE).length).toBe(0);
  });
});
