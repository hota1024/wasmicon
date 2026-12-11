// The AssemblyScript HAL bindings, read from the repository at build time, placed where asc resolves "@wasmicon/hal".
//
// They are imported straight from bindings/ (Vite `?raw`) instead of being
// copied into studio/, so the Studio always compiles against the bindings
// the generator wrote.

import generatedTs from "../../../../bindings/assemblyscript/assembly/generated.ts?raw";
import indexTs from "../../../../bindings/assemblyscript/assembly/index.ts?raw";
import { HAL_DIR } from "./compile";

export const halFiles: Readonly<Record<string, string>> = {
  [`${HAL_DIR}/index.ts`]: indexTs,
  [`${HAL_DIR}/generated.ts`]: generatedTs,
};
