// Loads and configures Monaco once: workers, languages, the AssemblyScript type environment and themes.
//
// Only the lazily loaded editor chunk imports this module, so the welcome
// screen never downloads Monaco.

import * as monaco from "monaco-editor";
import EditorWorker from "monaco-editor/editor/editor.worker?worker";
import JsonWorker from "monaco-editor/language/json/json.worker?worker";
import TsWorker from "monaco-editor/language/typescript/ts.worker?worker";
import asStd from "assemblyscript/std/assembly/index.d.ts?raw";
import halGenerated from "../../../../bindings/assemblyscript/assembly/generated.ts?raw";
import halIndex from "../../../../bindings/assemblyscript/assembly/index.ts?raw";
import { defineThemes } from "./themes";
import { tomlConfiguration, tomlLanguage } from "./toml";

self.MonacoEnvironment = {
  getWorker(_id: string, label: string): Worker {
    if (label === "typescript" || label === "javascript") return new TsWorker();
    if (label === "json") return new JsonWorker();
    return new EditorWorker();
  },
};

/**
 * TypeScript diagnostics that are wrong for AssemblyScript sources.
 * 1206 "Decorators are not valid here": AssemblyScript allows decorators such
 * as @inline and @external on top-level functions and globals.
 */
const AS_IGNORED_DIAGNOSTICS = [1206];

function configureTypeScript(): void {
  const ts = monaco.typescript;
  const defaults = ts.typescriptDefaults;
  // AssemblyScript replaces the JavaScript standard library: its own
  // declarations define i32, u8, load<T>(), String and so on, and would
  // clash with lib.es*.d.ts, so the default library is off.
  defaults.setCompilerOptions({
    noLib: true,
    target: ts.ScriptTarget.ESNext,
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.NodeJs,
    experimentalDecorators: true,
    allowNonTsExtensions: true,
    noEmit: true,
    strict: false,
  });
  // Semantic validation stays on: with the AssemblyScript declarations and the
  // bindings loaded, the sample apps type-check cleanly except for decorator
  // placement, which is ignored above. The build's markers remain the
  // authority; these are early hints while typing.
  defaults.setDiagnosticsOptions({
    noSemanticValidation: false,
    noSyntaxValidation: false,
    diagnosticCodesToIgnore: AS_IGNORED_DIAGNOSTICS,
  });
  defaults.setEagerModelSync(true);
  defaults.addExtraLib(asStd, "file:///node_modules/assemblyscript/std/assembly/index.d.ts");
  // Served where node module resolution finds `import ... from "@wasmicon/hal"`
  // from any project file (file:///<path>).
  defaults.addExtraLib(halIndex, "file:///node_modules/@wasmicon/hal/index.ts");
  defaults.addExtraLib(halGenerated, "file:///node_modules/@wasmicon/hal/generated.ts");
}

function registerToml(): void {
  monaco.languages.register({ id: "toml", extensions: [".toml"], aliases: ["TOML", "toml"] });
  monaco.languages.setMonarchTokensProvider("toml", tomlLanguage);
  monaco.languages.setLanguageConfiguration("toml", tomlConfiguration);
}

configureTypeScript();
registerToml();
defineThemes(monaco);

export { monaco };
