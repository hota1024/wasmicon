// The Run action: Deploy, then open the board's USB console, as `wasmicon deploy` followed by `wasmicon monitor --console`.
//
// Deploy already builds when needed, checks, writes the app and config slots
// and resets the board, so Run adds only the Console. It never simulates:
// a simulated write reaches no board, so there would be no output to show.
// The Console shows only bytes the board sends.

import { useWorkbench } from "../../state/workbench";
import { attachConsole } from "../terminal";
import { deployApp } from "./flash";

/** Opens the Console tab and attaches it to the board without the browser's chooser. */
async function openConsole(): Promise<void> {
  useWorkbench.getState().showPanel("console");
  await attachConsole();
}

/** Deploys to the selected board and opens its Console. Call it straight from the click (or key press) handler. */
export function runApp(): Promise<void> {
  return deployApp("device", { after: openConsole });
}
