// Tests the simulated catalog's build IDs and the pin comparison.

import { describe, expect, it } from "vitest";
import { buildForPin, catalogFor, comparePin, fakeBuildId, makeBuild } from "./catalog";

describe("catalog", () => {
  it("gives every build a stable 12-hex ID", () => {
    const a = catalogFor("esp32s3");
    const b = catalogFor("esp32s3");
    expect(a.map((x) => x.id)).toEqual(b.map((x) => x.id));
    for (const x of a) expect(x.id).toMatch(/^[0-9a-f]{12}$/);
  });

  it("names builds as version/profile/variant", () => {
    expect(makeBuild("0.1.0", "rp2350", "trace").name).toBe("0.1.0/rp2350/trace");
  });

  it("gives different builds different IDs", () => {
    const ids = new Set([...catalogFor("esp32s3"), ...catalogFor("rp2350")].map((x) => x.id));
    expect(ids.size).toBe(catalogFor("esp32s3").length * 2);
    expect(fakeBuildId("a")).not.toBe(fakeBuildId("b"));
  });
});

describe("comparePin", () => {
  const board = makeBuild("0.1.0", "esp32s3", "notrace");

  it("has four outcomes", () => {
    expect(comparePin(null, board)).toBe("none");
    expect(comparePin({ version: "0.1.0", variant: "notrace" }, null)).toBe("unknown");
    expect(comparePin({ version: "0.1.0", variant: "notrace" }, board)).toBe("match");
    expect(comparePin({ version: "0.1.0", variant: "trace" }, board)).toBe("mismatch");
    expect(comparePin({ version: "0.2.0", variant: "notrace" }, board)).toBe("mismatch");
  });

  it("finds the catalog build of a pin", () => {
    expect(buildForPin({ version: "0.1.0", variant: "trace" }, "rp2350")?.name).toBe("0.1.0/rp2350/trace");
    expect(buildForPin({ version: "9.9.9", variant: "trace" }, "rp2350")).toBeUndefined();
  });
});
