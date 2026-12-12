// Builds tools/studio-pack for wasm32 and copies it where src/core/pack imports it from (git ignores the copy).
//
// Requires: cargo with the wasm32-unknown-unknown target
// (`rustup target add wasm32-unknown-unknown`).
// Usage: npm run pack-wasm (dev, build and test run it first).

import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync } from "node:fs";
import { dirname, isAbsolute, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const studio = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const root = resolve(studio, "..");

execFileSync(
  "cargo",
  ["build", "-p", "studio-pack", "--release", "--target", "wasm32-unknown-unknown"],
  { cwd: root, stdio: "inherit" },
);

const envTarget = process.env.CARGO_TARGET_DIR;
const target = envTarget ? (isAbsolute(envTarget) ? envTarget : join(root, envTarget)) : join(root, "target");
const out = join(studio, "src", "core", "pack", "build");
mkdirSync(out, { recursive: true });
copyFileSync(join(target, "wasm32-unknown-unknown", "release", "studio_pack.wasm"), join(out, "studio_pack.wasm"));
