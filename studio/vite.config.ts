// Vite and Vitest configuration for Wasmicon Studio.
import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import { fileURLToPath } from "node:url";

const repoRoot = fileURLToPath(new URL("..", import.meta.url));

export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: [
      // monaco-vim imports Monaco internals with the "esm/vs/" prefix, which the
      // exports map of monaco-editor 0.58 does not serve.
      { find: /^monaco-editor\/esm\/vs\/(.*)$/, replacement: "monaco-editor/$1" },
      // The "browser" condition picks monaco-vim's UMD build, which bundles a copy
      // of old Monaco internals; use its ES module build instead.
      {
        find: /^monaco-vim$/,
        replacement: fileURLToPath(new URL("./node_modules/monaco-vim/dist/index.mjs", import.meta.url)),
      },
    ],
  },
  // Studio reads the AssemblyScript bindings straight from bindings/ (`?raw`),
  // so the dev server must serve files above studio/.
  server: { fs: { allow: [repoRoot] } },
  worker: { format: "es" },
  test: {
    environment: "node",
    include: ["src/**/*.test.ts", "src/**/*.test.tsx"],
  },
});
