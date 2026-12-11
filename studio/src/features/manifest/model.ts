// Reads parsed wasmicon.toml into a tolerant model and checks the wiring against the board data.
//
// The checks here are advisory: they mirror the rules of
// tools/wasmicon-cli/src/manifest.rs that can be decided from
// src/generated/boards.json alone, so the editor can color pins and point at
// mistakes while typing. `wasmicon check` stays authoritative; anything this
// file cannot see (driver lists against display entries, the role limit,
// asset files) is left to it.

import type { BoardProfile, BusSignal, UartSignal } from "../../core/boards";
import { profileByName, profiles } from "../../core/boards";

/** A role's value as written: a GPIO number, "none", or something the CLI refuses. */
export type RoleValue = { kind: "pin"; pin: number } | { kind: "none" } | { kind: "invalid"; text: string };

export interface BoardTables {
  roles: Record<string, RoleValue>;
  display: Record<string, unknown> | null;
  touch: Record<string, unknown> | null;
  /** Index -> key -> value, as written. */
  spi: Record<string, Record<string, unknown>>;
  i2c: Record<string, Record<string, unknown>>;
  uart: Record<string, Record<string, unknown>>;
}

export interface ManifestModel {
  version: unknown;
  /** The string entries of `[requirements] pin-roles`. */
  pinRoles: string[];
  /** `pin-roles` is present but not an array of strings. */
  pinRolesMalformed: boolean;
  defaultBoard: string | null;
  i2cReplay: string | null;
  uartReplay: string | null;
  boards: Record<string, BoardTables>;
  assets: Array<[string, string]>;
  jit: boolean;
  firmware: { version: string | null; variant: string | null } | null;
}

type Obj = Record<string, unknown>;

function isObj(v: unknown): v is Obj {
  return v !== null && typeof v === "object" && !Array.isArray(v) && !(v instanceof Date);
}

function str(v: unknown): string | null {
  return typeof v === "string" ? v : null;
}

function subTables(v: unknown): Record<string, Obj> {
  const out: Record<string, Obj> = {};
  if (isObj(v)) for (const [k, t] of Object.entries(v)) if (isObj(t)) out[k] = t;
  return out;
}

export function roleValue(v: unknown): RoleValue {
  if (typeof v === "number" && Number.isInteger(v) && v >= 0) return { kind: "pin", pin: v };
  if (typeof v === "bigint" && v >= 0n && v < 1n << 32n) return { kind: "pin", pin: Number(v) };
  if (v === "none") return { kind: "none" };
  return { kind: "invalid", text: typeof v === "string" ? JSON.stringify(v) : String(v) };
}

/** Narrows parsed TOML of any shape into the model; wrong shapes become empty or invalid, never a throw. */
export function readManifest(parsed: unknown): ManifestModel {
  const root = isObj(parsed) ? parsed : {};
  const req = isObj(root.requirements) ? root.requirements : {};
  const rawRoles = req["pin-roles"];
  const defaults = isObj(root.defaults) ? root.defaults : {};
  const boards: Record<string, BoardTables> = {};
  for (const [name, b] of Object.entries(isObj(root.board) ? root.board : {})) {
    const t = isObj(b) ? b : {};
    const roles: Record<string, RoleValue> = {};
    if (isObj(t.roles)) for (const [r, v] of Object.entries(t.roles)) roles[r] = roleValue(v);
    boards[name] = {
      roles,
      display: isObj(t.display) ? t.display : null,
      touch: isObj(t.touch) ? t.touch : null,
      spi: subTables(t.spi),
      i2c: subTables(t.i2c),
      uart: subTables(t.uart),
    };
  }
  const runtime = isObj(root.runtime) ? root.runtime : {};
  const fw = isObj(root.firmware) ? root.firmware : null;
  return {
    version: root.version,
    pinRoles: Array.isArray(rawRoles) ? rawRoles.filter((x): x is string => typeof x === "string") : [],
    pinRolesMalformed: rawRoles !== undefined && (!Array.isArray(rawRoles) || rawRoles.some((x) => typeof x !== "string")),
    defaultBoard: str(defaults.board),
    i2cReplay: str(defaults["i2c-replay"]),
    uartReplay: str(defaults["uart-replay"]),
    boards,
    assets: Object.entries(isObj(root.assets) ? root.assets : {}).map(([k, v]) => [k, String(v)]),
    jit: runtime.jit === true,
    firmware: fw ? { version: str(fw.version), variant: str(fw.variant) } : null,
  };
}

/** The role name rule of `wasmicon_port::roles::valid_name`. */
export function validRoleName(name: string): boolean {
  return /^[a-z][a-z0-9-]{0,15}$/.test(name);
}

export const SPI_SIGNALS = ["sck", "mosi", "miso"] as const;
export const I2C_SIGNALS = ["sda", "scl"] as const;
export const UART_SIGNALS = ["tx", "rx"] as const;

export type BusName = "spi" | "i2c" | "uart";

/** Each movable bus: its table index and signals. */
export const BUSES: Record<BusName, { index: string; signals: readonly (BusSignal | UartSignal)[] }> = {
  spi: { index: "0", signals: SPI_SIGNALS },
  i2c: { index: "0", signals: I2C_SIGNALS },
  uart: { index: "1", signals: UART_SIGNALS },
};

export type Severity = "error" | "warning" | "info";

export type IssueCode =
  | "badRoleName"
  | "badRoleValue"
  | "outOfRange"
  | "reserved"
  | "busPin"
  | "uartPin"
  | "displayPin"
  | "duplicatePin"
  | "busFixed"
  | "noBus"
  | "busIndex"
  | "busIncomplete"
  | "busPinFixed"
  | "notRoutable"
  | "busShared"
  | "uartFixed"
  | "uartBusPin"
  | "uartShared"
  | "missingRole"
  | "noneRole"
  | "undeclaredRole"
  | "unknownBoard"
  | "variantTable"
  | "unknownDefaultBoard"
  | "pinRolesMalformed";

export interface Issue {
  severity: Severity;
  code: IssueCode;
  /** Interpolation values of the message (`manifest:issue.<code>`). */
  params: Record<string, string | number>;
  /** The GPIO the issue is about, for the pin diagram. */
  gpio?: number;
  role?: string;
}

export interface PinUse {
  kind: "role" | "bus" | "fixedBus" | "uart" | "display" | "touch";
  /** Role name, or `spi.0 sck`-like label of a bus, display or touch pin; empty for a fixed bus pin. */
  label: string;
  /** The bus pin is the firmware's default, not moved by this file. */
  isDefault?: boolean;
}

export type PinState = "free" | "reserved" | "bus" | "assigned" | "conflict";

export interface PinCell {
  gpio: number;
  reserved: boolean;
  uses: PinUse[];
  state: PinState;
}

export interface BusesInEffect {
  spi0: Record<"sck" | "mosi" | "miso", number> | null;
  i2c0: Record<"sda" | "scl", number> | null;
  uart1: Record<"tx" | "rx", number> | null;
  moved: { spi: boolean; i2c: boolean };
}

export interface Analysis {
  profile: BoardProfile;
  /** The `[board.<wiring>]` key this profile reads. */
  wiring: string;
  tables: BoardTables;
  buses: BusesInEffect;
  pins: PinCell[];
  issues: Issue[];
  /** Declared roles followed by roles only in the wiring table. */
  roles: string[];
}

const EMPTY_TABLES: BoardTables = { roles: {}, display: null, touch: null, spi: {}, i2c: {}, uart: {} };

/** Reads a bus table into pins when every signal is a GPIO number; null otherwise. */
function busPins<S extends string>(t: Obj | undefined, signals: readonly S[]): Record<S, number> | null {
  if (!t) return null;
  const out = {} as Record<S, number>;
  for (const s of signals) {
    const v = roleValue(t[s]);
    if (v.kind !== "pin") return null;
    out[s] = v.pin;
  }
  return Object.keys(t).every((k) => (signals as readonly string[]).includes(k)) ? out : null;
}

function displayPins(tables: BoardTables): Array<{ kind: "display" | "touch"; key: string; pin: number }> {
  const out: Array<{ kind: "display" | "touch"; key: string; pin: number }> = [];
  for (const [kind, keys] of [
    ["display", ["cs", "dc", "rst", "bl"]],
    ["touch", ["cs", "irq"]],
  ] as const) {
    const t = tables[kind];
    if (!t || t.driver === "tab5") continue;
    for (const key of keys) {
      const v = roleValue(t[key]);
      if (v.kind === "pin") out.push({ kind, key, pin: v.pin });
    }
  }
  return out;
}

/** Validates the manifest for one firmware profile and lays out its GPIO grid. */
export function analyze(m: ManifestModel, profile: BoardProfile): Analysis {
  const wiring = profile.wiring;
  const tables = m.boards[wiring] ?? EMPTY_TABLES;
  const issues: Issue[] = [];
  const add = (severity: Severity, code: IssueCode, params: Issue["params"] = {}, extra: Partial<Issue> = {}) =>
    issues.push({ severity, code, params, ...extra });

  // Whole-file checks.
  if (m.pinRolesMalformed) add("error", "pinRolesMalformed");
  for (const r of m.pinRoles) if (!validRoleName(r)) add("error", "badRoleName", { role: r, table: "requirements" }, { role: r });
  for (const name of Object.keys(m.boards)) {
    const p = profileByName(name);
    if (!p) add("error", "unknownBoard", { board: name });
    else if (p.wiring !== p.name) add("error", "variantTable", { board: name, wiring: p.wiring });
  }
  if (m.defaultBoard !== null && !profileByName(m.defaultBoard)) add("error", "unknownDefaultBoard", { board: m.defaultBoard });

  // Bus pins in effect: moved ones, else the firmware's defaults.
  const fixedMux = profile.pinMux === "fixed";
  const buses: BusesInEffect = {
    spi0: profile.buses.spi0,
    i2c0: profile.buses.i2c0,
    uart1: null,
    moved: { spi: false, i2c: false },
  };
  for (const bus of ["spi", "i2c"] as const) {
    const signals = BUSES[bus].signals as readonly ("sck" | "mosi" | "miso" | "sda" | "scl")[];
    for (const [index, t] of Object.entries(tables[bus])) {
      const at = `${bus}.${index}`;
      if (index !== "0") {
        add("error", "busIndex", { at, index: BUSES[bus].index });
        continue;
      }
      if (fixedMux) {
        add("error", "busFixed", { board: profile.name });
        continue;
      }
      if ((bus === "spi" ? profile.buses.spi0 : profile.buses.i2c0) === null) {
        add("error", "noBus", { board: profile.name, at });
        continue;
      }
      const pins = busPins(t, signals);
      if (!pins) {
        add("error", "busIncomplete", { at, keys: signals.join(", ") });
        continue;
      }
      if (bus === "spi") buses.spi0 = pins as BusesInEffect["spi0"];
      else buses.i2c0 = pins as BusesInEffect["i2c0"];
      buses.moved[bus] = true;
    }
  }
  const busUses = (): Array<{ signal: BusSignal; bus: "spi" | "i2c"; pin: number }> => [
    ...(buses.spi0 ? SPI_SIGNALS.map((s) => ({ signal: s as BusSignal, bus: "spi" as const, pin: buses.spi0![s] })) : []),
    ...(buses.i2c0 ? I2C_SIGNALS.map((s) => ({ signal: s as BusSignal, bus: "i2c" as const, pin: buses.i2c0![s] })) : []),
  ];
  for (const bus of ["spi", "i2c"] as const) {
    if (!buses.moved[bus]) continue;
    for (const u of busUses().filter((x) => x.bus === bus)) {
      const p = { at: `${bus}.0`, signal: u.signal, gpio: u.pin, board: profile.name };
      if (u.pin >= profile.gpioCount) add("error", "outOfRange", { ...p, max: profile.gpioCount - 1 }, { gpio: u.pin });
      else if (profile.reserved.includes(u.pin)) add("error", "reserved", p, { gpio: u.pin });
      else if (profile.fixedBusPins.includes(u.pin)) add("error", "busPinFixed", p, { gpio: u.pin });
      else if (!profile.routes[u.signal].includes(u.pin)) add("error", "notRoutable", p, { gpio: u.pin });
      else {
        const other = busUses().find((x) => x !== u && x.pin === u.pin && !(x.bus === bus && x.signal === u.signal));
        if (other) add("error", "busShared", { ...p, other: `${other.bus}.0 ${other.signal}` }, { gpio: u.pin });
      }
    }
  }
  const isBusPin = (pin: number) => profile.fixedBusPins.includes(pin) || busUses().some((u) => u.pin === pin);

  for (const [index, t] of Object.entries(tables.uart)) {
    if (index !== "1") {
      add("error", "busIndex", { at: `uart.${index}`, index: "1" });
      continue;
    }
    if (fixedMux) {
      add("error", "uartFixed", { board: profile.name });
      continue;
    }
    const pins = busPins(t, UART_SIGNALS);
    if (!pins) {
      add("error", "busIncomplete", { at: "uart.1", keys: UART_SIGNALS.join(", ") });
      continue;
    }
    buses.uart1 = pins;
    for (const s of UART_SIGNALS) {
      const pin = pins[s];
      const p = { at: "uart.1", signal: s, gpio: pin, board: profile.name };
      if (pin >= profile.gpioCount) add("error", "outOfRange", { ...p, max: profile.gpioCount - 1 }, { gpio: pin });
      else if (profile.reserved.includes(pin)) add("error", "reserved", p, { gpio: pin });
      else if (!profile.routes[s].includes(pin)) add("error", "notRoutable", p, { gpio: pin });
      else if (isBusPin(pin)) add("error", "uartBusPin", p, { gpio: pin });
    }
    if (pins.tx === pins.rx) add("error", "uartShared", { gpio: pins.tx }, { gpio: pins.tx });
  }

  // Roles.
  const declared = new Set(m.pinRoles);
  const dpins = displayPins(tables);
  const byPin = new Map<number, string[]>();
  for (const [role, v] of Object.entries(tables.roles)) {
    if (!validRoleName(role)) add("error", "badRoleName", { role, table: `board.${wiring}.roles` }, { role });
    if (!declared.has(role)) add("warning", "undeclaredRole", { role, wiring }, { role });
    if (v.kind === "invalid") {
      add("error", "badRoleValue", { role, value: v.text }, { role });
      continue;
    }
    if (v.kind === "none") continue;
    const pin = v.pin;
    const p = { role, gpio: pin, board: profile.name };
    if (pin >= profile.gpioCount) add("error", "outOfRange", { ...p, at: `[board.${wiring}.roles]`, signal: role, max: profile.gpioCount - 1 }, { gpio: pin, role });
    else if (profile.reserved.includes(pin)) add("error", "reserved", { ...p, at: `[board.${wiring}.roles]`, signal: role }, { gpio: pin, role });
    else if (isBusPin(pin)) add("error", "busPin", p, { gpio: pin, role });
    else if (buses.uart1 && (buses.uart1.tx === pin || buses.uart1.rx === pin)) add("error", "uartPin", p, { gpio: pin, role });
    else {
      const d = dpins.find((x) => x.pin === pin);
      if (d) add("error", "displayPin", { ...p, entry: `${d.kind}.${d.key}` }, { gpio: pin, role });
    }
    byPin.set(pin, [...(byPin.get(pin) ?? []), role]);
  }
  for (const [pin, roles] of byPin) {
    if (roles.length > 1) add("error", "duplicatePin", { gpio: pin, roles: roles.join(", ") }, { gpio: pin });
  }
  for (const r of m.pinRoles) {
    const v = tables.roles[r];
    if (!v) add("warning", "missingRole", { role: r, wiring, board: profile.name }, { role: r });
    else if (v.kind === "none") add("info", "noneRole", { role: r, wiring }, { role: r });
  }

  // The GPIO grid.
  const pins: PinCell[] = [];
  for (let gpio = 0; gpio < profile.gpioCount; gpio++) {
    const uses: PinUse[] = [];
    for (const [role, v] of Object.entries(tables.roles)) if (v.kind === "pin" && v.pin === gpio) uses.push({ kind: "role", label: role });
    for (const u of busUses()) {
      if (u.pin === gpio) uses.push({ kind: "bus", label: `${u.bus}.0 ${u.signal}`, isDefault: !buses.moved[u.bus] });
    }
    if (profile.fixedBusPins.includes(gpio)) uses.push({ kind: "fixedBus", label: "" });
    if (buses.uart1) for (const s of UART_SIGNALS) if (buses.uart1[s] === gpio) uses.push({ kind: "uart", label: `uart.1 ${s}` });
    for (const d of dpins) if (d.pin === gpio) uses.push({ kind: d.kind, label: `${d.kind}.${d.key}` });
    const reserved = profile.reserved.includes(gpio);
    const flagged = issues.some((i) => i.gpio === gpio && i.severity === "error");
    let state: PinState;
    if (flagged || (reserved && uses.length > 0) || uses.length > 1) state = "conflict";
    else if (reserved) state = "reserved";
    else if (uses.length === 0) state = "free";
    else if (uses[0]!.kind === "bus" || uses[0]!.kind === "fixedBus" || uses[0]!.kind === "uart") state = "bus";
    else state = "assigned";
    pins.push({ gpio, reserved, uses, state });
  }

  const roles = [...m.pinRoles.filter((r, i, a) => a.indexOf(r) === i)];
  for (const r of Object.keys(tables.roles)) if (!roles.includes(r)) roles.push(r);
  return { profile, wiring, tables, buses, pins, issues, roles };
}

/** Pins a bus signal may move to on this board: routable and not reserved. */
export function routablePins(profile: BoardProfile, signal: BusSignal | UartSignal): number[] {
  return profile.routes[signal].filter((p) => !profile.reserved.includes(p));
}

/** The circuit boards a `[defaults] board` may name: every profile. */
export function defaultBoardChoices(): string[] {
  return profiles.map((p) => p.name);
}
