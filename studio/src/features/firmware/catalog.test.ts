// Tests picking builds from a release (pin, default variant) and comparing the pin with the build Studio flashed.

import { describe, expect, it } from "vitest";
import { parseManifest } from "../../core/firmware/release";
import { buildForPin, buildsFor, comparePin, defaultVariant, refOf } from "./catalog";

const entry = (profile: string, variant: string) => `[[build]]
[build.entry]
id = "0.2.0/${profile}/${variant}"
profile = "${profile}"
variant = "${variant}"
file = "wasmicon-${profile}-${variant.replace("+", "-")}-0.2.0.elf"
sha256 = "00"
size = 1
git = "v0.2.0"
`;

const release = parseManifest(
  `format = 2\nversion = "0.2.0"\n\n${["notrace", "trace", "notrace+jit"].map((v) => entry("rp2350", v)).join("\n")}\n${entry("esp32c5", "notrace")}`,
);

describe("catalog", () => {
  it("lists a board's builds of a release", () => {
    expect(buildsFor(release, "rp2350").map((b) => b.variant)).toEqual(["notrace", "trace", "notrace+jit"]);
    expect(buildsFor(release, "esp32s3")).toEqual([]);
  });

  it("finds the build a pin names, only in the pinned version", () => {
    expect(buildForPin(release, { version: "0.2.0", variant: "trace" }, "rp2350")?.id).toBe("0.2.0/rp2350/trace");
    expect(buildForPin(release, { version: "0.1.0", variant: "trace" }, "rp2350")).toBeUndefined();
    expect(buildForPin(release, { version: "0.2.0", variant: "trace" }, "esp32c5")).toBeUndefined();
  });

  it("takes the variant fw install takes", () => {
    expect(defaultVariant(false)).toBe("notrace");
    expect(defaultVariant(true)).toBe("notrace+jit");
  });
});

describe("comparePin", () => {
  const flashed = refOf(buildsFor(release, "rp2350")[0]!);

  it("has four outcomes", () => {
    expect(comparePin(null, flashed)).toBe("none");
    expect(comparePin({ version: "0.2.0", variant: "notrace" }, null)).toBe("unknown");
    expect(comparePin({ version: "0.2.0", variant: "notrace" }, flashed)).toBe("match");
    expect(comparePin({ version: "0.2.0", variant: "trace" }, flashed)).toBe("mismatch");
    expect(comparePin({ version: "0.3.0", variant: "notrace" }, flashed)).toBe("mismatch");
  });
});
