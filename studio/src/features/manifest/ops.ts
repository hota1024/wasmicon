// The wasmicon.toml edits the visual editor offers, built on the comment-preserving patcher.

import { type BackendKind, BUSES, type BusName, driverKeys } from "./model";
import {
  assetsPlacement,
  boardPlacement,
  defaultsPlacement,
  editStringArray,
  getIn,
  parseOrThrow,
  removeTables,
  renameKey,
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
 * Adds a board: an empty `[board.<wiring>.roles]` next to the other boards'
 * tables. The empty table is valid for the CLI (no role is wired yet) and
 * makes the board show up in the editor's board list.
 */
export function addBoard(text: string, wiring: string): string {
  if (getIn(parseOrThrow(text), ["board", wiring]) !== undefined) return text;
  return setTable(text, ["board", wiring, "roles"], [], boardPlacement(wiring));
}

/** Removes every `[board.<wiring>.*]` table: roles, display, touch and moved buses. */
export function removeBoard(text: string, wiring: string): string {
  return removeTables(text, ["board", wiring]);
}

/**
 * Writes a display or touch entry with `driver` and `values`, creating the
 * table next to the board's other tables. Keys the driver does not take are
 * removed, so switching drivers never leaves a key the CLI refuses; keys it
 * takes and `values` does not name stay as written (rotation, scale).
 */
export function writeBackend(
  text: string,
  wiring: string,
  kind: BackendKind,
  driver: string,
  values: Record<string, number>,
): string {
  const path = ["board", wiring, kind];
  const place = boardPlacement(wiring);
  const cur = getIn(parseOrThrow(text), path);
  let out = text;
  if (cur === undefined) {
    const body: Array<[string, string]> = [["driver", renderValue(driver)]];
    for (const k of driverKeys(kind, driver)) if (values[k] !== undefined) body.push([k, renderValue(values[k])]);
    return setTable(out, path, body, place);
  }
  out = setKey(out, path, "driver", renderValue(driver), place);
  for (const k of driverKeys(kind, driver)) if (values[k] !== undefined) out = setKey(out, path, k, renderValue(values[k]));
  const allowed = new Set(["driver", ...driverKeys(kind, driver)]);
  const now = getIn(parseOrThrow(out), path);
  if (now && typeof now === "object") for (const k of Object.keys(now)) if (!allowed.has(k)) out = setKey(out, path, k, null);
  return out;
}

/** Sets one key of a display or touch entry that exists, or removes it (null). */
export function setBackendKey(text: string, wiring: string, kind: BackendKind, key: string, value: number | null): string {
  return setKey(text, ["board", wiring, kind], key, value === null ? null : renderValue(value));
}

/**
 * Removes a display or touch entry. Removing the display removes the touch
 * entry too: a touch panel without its display is refused by the CLI.
 */
export function removeBackend(text: string, wiring: string, kind: BackendKind): string {
  let out = text;
  if (kind === "display" && getIn(parseOrThrow(out), ["board", wiring, "touch"]) !== undefined) out = setTable(out, ["board", wiring, "touch"], null);
  return setTable(out, ["board", wiring, kind], null);
}

/** Adds, changes or removes (null) one `[assets]` entry. */
export function setAsset(text: string, name: string, file: string | null): string {
  return setKey(text, ["assets"], name, file === null ? null : renderValue(file), assetsPlacement);
}

/** Renames an asset in place, keeping its file. */
export function renameAsset(text: string, from: string, to: string): string {
  return renameKey(text, ["assets"], from, to);
}

/** Sets or clears `[defaults] i2c-replay` / `uart-replay`. */
export function setReplay(text: string, key: "i2c-replay" | "uart-replay", file: string | null): string {
  return setKey(text, ["defaults"], key, file === null || file === "" ? null : renderValue(file), defaultsPlacement);
}

/**
 * Pins the project to a firmware release, or unpins it (null). `variant`
 * null leaves the key out (notrace is the default). The table goes away
 * whole: `version` is required, so it is never removed alone.
 */
export function setFirmware(text: string, pin: { version: string; variant: string | null } | null): string {
  if (pin === null) return setTable(text, ["firmware"], null);
  let out = setKey(text, ["firmware"], "version", renderValue(pin.version));
  out = setKey(out, ["firmware"], "variant", pin.variant === null ? null : renderValue(pin.variant));
  return out;
}

/** Renames a role in pin-roles and in every wiring table, each in place. */
export function renameRole(text: string, from: string, to: string): string {
  let out = editStringArray(text, ["requirements"], "pin-roles", { rename: from, to });
  const boards = getIn(parseOrThrow(out), ["board"]);
  if (boards && typeof boards === "object") {
    for (const wiring of Object.keys(boards)) {
      if (getIn(parseOrThrow(out), ["board", wiring, "roles", from]) !== undefined) out = renameKey(out, ["board", wiring, "roles"], from, to);
    }
  }
  return out;
}

/** Removes a role from pin-roles and from every wiring table. */
export function removeRoleEverywhere(text: string, role: string): string {
  let out = removeRequiredRole(text, role);
  const boards = getIn(parseOrThrow(out), ["board"]);
  if (boards && typeof boards === "object") {
    for (const wiring of Object.keys(boards)) out = setRole(out, wiring, role, null);
  }
  return out;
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
