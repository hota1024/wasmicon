// Typed access to the board data generated from the Rust profiles (tools/studio-data).
//
// Never hand-edit src/generated/boards.json or keep a second copy of these
// facts in TypeScript: `cargo run -p studio-data` regenerates the file, and a
// test fails when it is out of date.

import data from "../generated/boards.json";

export type BusSignal = "sck" | "mosi" | "miso" | "sda" | "scl";
export type UartSignal = "tx" | "rx";

export interface BoardProfile {
  /** Firmware profile name, as `--board` takes it (`esp32s3-psram`). */
  name: string;
  /** Board whose wiring table this profile reads (`[board.<wiring>.roles]`). */
  wiring: string;
  flasher: "picotool" | "espflash" | "none";
  chip: string | null;
  gpioCount: number;
  /** GPIOs the guest may not open (flash, radio chip, trace UART). */
  reserved: number[];
  fixedBusPins: number[];
  buses: {
    spi0: { sck: number; mosi: number; miso: number } | null;
    i2c0: { sda: number; scl: number } | null;
  };
  /** How freely bus pins may move: not at all, anywhere, or the RP2 function table. */
  pinMux: "fixed" | "matrix" | "rp2";
  /** Pins each moveable signal may be routed to (reserved pins not removed). */
  routes: Record<BusSignal | UartSignal, number[]>;
  interfaces: Record<
    "gpio" | "i2c" | "spi" | "time" | "console" | "board" | "assets" | "display" | "touch" | "uart",
    boolean
  >;
  displayDrivers: string[];
  touchDrivers: string[];
  maxMemoryPages: number;
  appSlotBytes: number | null;
  /** Flash offset of the app slot. A firmware image must end below it. */
  appSlotOffset: number | null;
  /** The circuit board's headers as printed on it, for a picture of the board; null when no checked source exists. */
  layout: BoardLayout | null;
}

/** The headers of a circuit board (tools/studio-data/layouts), drawn along the long edges of an outline of the board. */
export interface BoardLayout {
  /** The board the layout describes ("Raspberry Pi Pico 2 W"). */
  title: string;
  /** Which side the picture shows ("top view", "back view"). */
  view: string;
  /** Where the pin order comes from. */
  sources: string[];
  /** What sits at the top and bottom edge of the picture (antenna, USB), for orientation; may be empty. */
  top: string;
  bottom: string;
  headers: LayoutHeader[];
}

export interface LayoutHeader {
  name: string;
  edge: "left" | "right";
  /** Pins from the top of the picture to the bottom. */
  pins: LayoutPin[];
}

export interface LayoutPin {
  /** The pin's number on its header, as the source numbers it. */
  number: number;
  /** The pin's name in the maker's pinout. */
  label: string;
  /** The GPIO, or null for power, ground and control pins. */
  gpio: number | null;
  kind: "gpio" | "power" | "ground" | "other";
}

/** Every firmware profile with flash (the host mock is left out). */
export const profiles: readonly BoardProfile[] = data.boards as BoardProfile[];

/** Circuit boards: the profiles whose wiring table is their own (`[board.<name>]` keys). */
export const wiringBoards: readonly BoardProfile[] = profiles.filter((p) => p.wiring === p.name);

/** Human-readable names for the board picker. Only presentation; no facts. */
export const boardLabels: Record<string, string> = {
  rp2040: "Raspberry Pi Pico (RP2040)",
  rp2350: "Raspberry Pi Pico 2 W (RP2350)",
  esp32s3: "ESP32-S3",
  "esp32s3-psram": "ESP32-S3 (PSRAM)",
  "esp32s3-lcd2": "ESP32-S3-Touch-LCD-2",
  esp32c5: "ESP32-C5",
  esp32p4: "ESP32-P4",
  "esp32p4-psram": "ESP32-P4 (PSRAM)",
};

export function profileByName(name: string): BoardProfile | undefined {
  return profiles.find((p) => p.name === name);
}

export function boardLabel(name: string): string {
  return boardLabels[name] ?? name;
}
