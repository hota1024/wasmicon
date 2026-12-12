// Builds the files of a new AssemblyScript project from the scaffold that `wasmicon new --lang as` writes.
//
// The contents come only from src/generated/scaffold-as.json, which
// tools/studio-data produces by running the CLI's own `new::create`, so a
// Studio project and a CLI project are the same files. This module only
// substitutes the app name. It stays free of React and the stores so it runs
// under Vitest in node.

import scaffold from "../../generated/scaffold-as.json";

/** Why an app name is rejected; the UI maps each code to a message. */
export type NameError = "empty" | "startLetter" | "badChar";

/** The app-name rule of tools/wasmicon-cli/src/new.rs (`app_name`). */
export function validateAppName(name: string): NameError | null {
  if (name === "") return "empty";
  if (!/^[A-Za-z]/.test(name)) return "startLetter";
  if (!/^[A-Za-z0-9_-]+$/.test(name)) return "badChar";
  return null;
}

/** The boards the scaffold has a manifest for ("" is no default board). */
export function scaffoldBoards(): string[] {
  return Object.keys(scaffold.manifests).filter((k) => k !== "");
}

function escapeRegExp(s: string): string {
  return s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/**
 * Returns every file of the project, path to text, `wasmicon.toml` included.
 *
 * Both placeholders are replaced in one pass: replacing one first would let
 * the second match inside the name just written (a name such as
 * `<fileNameToken>-x`).
 */
export function buildScaffold(name: string, board: string | null): Record<string, string> {
  const err = validateAppName(name);
  if (err) throw new Error(`invalid app name \`${name}\` (${err})`);
  const manifests = scaffold.manifests as Record<string, string>;
  const manifest = manifests[board ?? ""];
  if (manifest === undefined) throw new Error(`the scaffold has no manifest for board \`${board}\``);

  const fileName = name.replaceAll("-", "_");
  const pattern = new RegExp(`${escapeRegExp(scaffold.fileNameToken)}|${escapeRegExp(scaffold.nameToken)}`, "g");
  const subst = (text: string) => text.replace(pattern, (m) => (m === scaffold.fileNameToken ? fileName : name));

  const out: Record<string, string> = {};
  for (const [path, text] of Object.entries(scaffold.files as Record<string, string>)) out[path] = subst(text);
  out["wasmicon.toml"] = subst(manifest);
  return out;
}

/** The placeholders, exported for the tests. */
export const scaffoldTokens = { name: scaffold.nameToken, fileName: scaffold.fileNameToken };
