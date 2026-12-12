// Lays out firmware releases where Studio reads them (src/core/firmware/release.ts): <out>/<version>/ and <out>/index.json.
//
// Each argument is a release directory as the release workflow leaves it
// (manifest.toml with every file it lists, e.g. from `gh release download
// v<version> -D <dir>` or `wasmicon fw release-build` + `fw manifest`).
// Every listed file is checked against the manifest's size and SHA-256
// before it is copied; a release with a missing or changed file stops the
// script. index.json lists every version under <out>, newest first.
//
// Usage: node scripts/firmware-site.mjs --out public/firmware <release dir>...
//        (public/firmware is what `npm run dev` and `vite build` serve; git ignores it)

import { createHash } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { parse } from "smol-toml";

const args = process.argv.slice(2);
const at = args.indexOf("--out");
if (at < 0 || !args[at + 1] || args.length < 3) {
  console.error("usage: node scripts/firmware-site.mjs --out <dir> <release dir>...");
  process.exit(2);
}
const out = args[at + 1];
const dirs = args.filter((_, i) => i !== at && i !== at + 1);

const sha256 = (path) => createHash("sha256").update(readFileSync(path)).digest("hex");
const NAME = /^[A-Za-z0-9._+-]+$/;

for (const dir of dirs) {
  const text = readFileSync(join(dir, "manifest.toml"), "utf8");
  const doc = parse(text);
  const version = doc.version;
  if (typeof version !== "string" || !NAME.test(version)) throw new Error(`${dir}: bad version ${version}`);
  const files = doc.build.flatMap((b) => [b.entry, ...(b.entry.flash ?? [])]);
  for (const f of files) {
    if (!NAME.test(f.file) || f.file.startsWith(".")) throw new Error(`${dir}: bad file name ${f.file}`);
    const path = join(dir, f.file);
    if (!existsSync(path)) throw new Error(`${dir}: ${f.file} is missing`);
    if (readFileSync(path).length !== f.size || sha256(path) !== f.sha256) throw new Error(`${dir}: ${f.file} is not the file manifest.toml lists`);
  }
  const dest = join(out, version);
  mkdirSync(dest, { recursive: true });
  for (const f of files) copyFileSync(join(dir, f.file), join(dest, f.file));
  writeFileSync(join(dest, "manifest.toml"), text);
  console.log(`${version}: ${files.length} files`);
}

// Newest first, by major.minor.patch; a version with a suffix after its release.
const key = (v) => v.split(/[+-]/)[0].split(".").map((n) => Number(n) || 0);
const versions = readdirSync(out, { withFileTypes: true })
  .filter((d) => d.isDirectory() && existsSync(join(out, d.name, "manifest.toml")))
  .map((d) => d.name)
  .sort((a, b) => {
    const [x, y] = [key(a), key(b)];
    for (let i = 0; i < Math.max(x.length, y.length); i++) if ((y[i] ?? 0) !== (x[i] ?? 0)) return (y[i] ?? 0) - (x[i] ?? 0);
    return a.length - b.length;
  });
writeFileSync(join(out, "index.json"), `${JSON.stringify({ versions }, null, 2)}\n`);
console.log(`index.json: ${versions.join(", ")}`);
