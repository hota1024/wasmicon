// The wasmicon.toml edits the visual editor offers, built on the comment-preserving patcher.

import { BUSES, type BusName } from "./model";
import {
  boardPlacement,
  defaultsPlacement,
  editStringArray,
  renderValue,
  requirementsPlacement,
  runtimePlacement,
  setKey,
  setTable,
} from "./toml-patch";

/** Sets a role in `[board.<wiring>.roles]` to a GPIO, to "none", or removes it (null). */
export function setRole(text: string, wiring: string, role: string, value: number | "none" | null): string {
  return setKey(text, ["board", wiring, "roles"], role, value === null ? null : renderValue(value), boardPlacement(wiring));
}

export function addRequiredRole(text: string, role: string): string {
  return editStringArray(text, ["requirements"], "pin-roles", { add: role }, requirementsPlacement);
}

export function removeRequiredRole(text: string, role: string): string {
  return editStringArray(text, ["requirements"], "pin-roles", { remove: role });
}

/** Sets or clears `[defaults] board`. */
export function setDefaultBoard(text: string, board: string | null): string {
  return setKey(text, ["defaults"], "board", board === null ? null : renderValue(board), defaultsPlacement);
}

/**
 * Writes all pins of a moved bus at once, or removes the table (null) so the
 * firmware's defaults apply again. The CLI refuses a table with only some of
 * a bus's pins, so a single pin is never written alone.
 */
export function setBus(text: string, wiring: string, bus: BusName, pins: Record<string, number> | null): string {
  const path = ["board", wiring, bus, BUSES[bus].index];
  const body = pins === null ? null : BUSES[bus].signals.map((s): [string, string] => [s, renderValue(pins[s] ?? 0)]);
  return setTable(text, path, body, boardPlacement(wiring));
}

/** Turns `[runtime] jit` on, or removes it (false is the default). */
export function setJit(text: string, on: boolean): string {
  return setKey(text, ["runtime"], "jit", on ? "true" : null, runtimePlacement);
}

/**
 * Puts `role` on `gpio`, declaring it in pin-roles when `declared` lacks it,
 * and takes `replace` (the role that was on the pin) out of the table.
 */
export function assignRole(text: string, wiring: string, declared: readonly string[], role: string, gpio: number, replace?: string): string {
  // Set the new role before removing the old one: removing the last key of a
  // table removes the table, and the new key would then open a new table
  // somewhere else.
  let out = declared.includes(role) ? text : addRequiredRole(text, role);
  out = setRole(out, wiring, role, gpio);
  return replace && replace !== role ? setRole(out, wiring, replace, null) : out;
}
