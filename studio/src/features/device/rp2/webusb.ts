// The part of the WebUSB API the RP2350 flasher uses, declared here because the DOM lib of this tsconfig has none.
//
// Local interfaces rather than `declare global`, so another declaration of
// the same globals elsewhere in the Studio cannot clash with these. The shapes
// follow the WebUSB specification (https://wicg.github.io/webusb/).

/** What WebUSB accepts as transfer data (any view over any buffer). */
export type UsbBytes = ArrayBufferView | ArrayBufferLike;

export type UsbDirection = "in" | "out";
export type UsbTransferStatus = "ok" | "stall" | "babble";
export type UsbRequestType = "standard" | "class" | "vendor";
export type UsbRecipient = "device" | "interface" | "endpoint" | "other";

export interface UsbControlTransferParameters {
  requestType: UsbRequestType;
  recipient: UsbRecipient;
  request: number;
  value: number;
  index: number;
}

export interface UsbInTransferResult {
  readonly data?: DataView;
  readonly status: UsbTransferStatus;
}

export interface UsbOutTransferResult {
  readonly bytesWritten: number;
  readonly status: UsbTransferStatus;
}

export interface UsbEndpoint {
  readonly endpointNumber: number;
  readonly direction: UsbDirection;
  readonly type: "bulk" | "interrupt" | "isochronous";
  readonly packetSize: number;
}

export interface UsbAlternateInterface {
  readonly alternateSetting: number;
  readonly interfaceClass: number;
  readonly interfaceSubclass: number;
  readonly interfaceProtocol: number;
  readonly endpoints: readonly UsbEndpoint[];
}

export interface UsbInterface {
  readonly interfaceNumber: number;
  readonly alternates: readonly UsbAlternateInterface[];
  readonly claimed: boolean;
}

export interface UsbConfiguration {
  readonly configurationValue: number;
  readonly interfaces: readonly UsbInterface[];
}

export interface UsbDevice {
  readonly vendorId: number;
  readonly productId: number;
  readonly serialNumber?: string;
  readonly productName?: string;
  readonly opened: boolean;
  readonly configuration: UsbConfiguration | null;
  open(): Promise<void>;
  close(): Promise<void>;
  selectConfiguration(value: number): Promise<void>;
  claimInterface(interfaceNumber: number): Promise<void>;
  releaseInterface(interfaceNumber: number): Promise<void>;
  controlTransferIn(setup: UsbControlTransferParameters, length: number): Promise<UsbInTransferResult>;
  controlTransferOut(setup: UsbControlTransferParameters, data?: UsbBytes): Promise<UsbOutTransferResult>;
  transferIn(endpointNumber: number, length: number): Promise<UsbInTransferResult>;
  transferOut(endpointNumber: number, data: UsbBytes): Promise<UsbOutTransferResult>;
  clearHalt(direction: UsbDirection, endpointNumber: number): Promise<void>;
}

export interface UsbDeviceFilter {
  vendorId?: number;
  productId?: number;
  serialNumber?: string;
}

export interface UsbConnectionEvent extends Event {
  readonly device: UsbDevice;
}

export interface Usb {
  getDevices(): Promise<UsbDevice[]>;
  requestDevice(options: { filters: UsbDeviceFilter[] }): Promise<UsbDevice>;
  addEventListener(type: "connect" | "disconnect", listener: (ev: UsbConnectionEvent) => void): void;
  removeEventListener(type: "connect" | "disconnect", listener: (ev: UsbConnectionEvent) => void): void;
}

/** The browser's `navigator.usb`, or null outside Chromium-based browsers. */
export function webUsb(): Usb | null {
  if (typeof navigator === "undefined") return null;
  const usb = (navigator as unknown as { usb?: Usb }).usb;
  return usb ?? null;
}
