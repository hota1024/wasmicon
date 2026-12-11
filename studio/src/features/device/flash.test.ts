// Tests of the flasher choice: real flashers by profile, the simulated one only when asked.

import { describe, expect, it } from "vitest";
import { profileByName, profiles } from "../../core/boards";
import { flasherKind } from "./flash";

const both = { webSerial: true, webUsb: true };

describe("flasherKind", () => {
  it("picks esptool-js for every espflash board and PICOBOOT for every picotool board", () => {
    for (const p of profiles) {
      const got = flasherKind(p, "device", both);
      if (p.flasher === "espflash") expect(got).toEqual({ kind: "esp" });
      else if (p.flasher === "picotool") expect(got).toEqual({ kind: "rp2" });
      else expect(got).toEqual({ error: "noFlasher" });
    }
  });

  it("never falls back to the simulated flasher", () => {
    const esp = profileByName("esp32s3");
    const rp = profileByName("rp2350");
    expect(flasherKind(esp, "device", { webSerial: false, webUsb: true })).toEqual({ error: "noWebSerial" });
    expect(flasherKind(rp, "device", { webSerial: true, webUsb: false })).toEqual({ error: "noWebUsb" });
  });

  it("simulates only when asked, without needing a browser API", () => {
    const none = { webSerial: false, webUsb: false };
    expect(flasherKind(profileByName("esp32s3"), "simulated", none)).toEqual({ kind: "simulated" });
    expect(flasherKind(undefined, "simulated", none)).toEqual({ error: "unknownBoard" });
  });
});
