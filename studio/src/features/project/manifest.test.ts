// Tests reading the default board and the firmware pin from `wasmicon.toml` text.

import { describe, expect, it } from "vitest";
import { readDefaultBoard, readFirmwarePin } from "./manifest";
import { buildScaffold } from "./scaffold";

describe("readDefaultBoard", () => {
  it("reads the board the scaffold writes", () => {
    expect(readDefaultBoard(buildScaffold("a", "rp2350")["wasmicon.toml"] ?? "")).toBe("rp2350");
    expect(readDefaultBoard(buildScaffold("a", null)["wasmicon.toml"] ?? "")).toBeNull();
  });

  it("treats unparsable text as unset", () => {
    expect(readDefaultBoard("[defaults\nboard = ")).toBeNull();
    expect(readDefaultBoard("defaults = 3")).toBeNull();
  });
});

describe("readFirmwarePin", () => {
  it("defaults the variant to notrace", () => {
    expect(readFirmwarePin('[firmware]\nversion = "0.1.0"\n')).toEqual({ version: "0.1.0", variant: "notrace" });
  });

  it("reads an explicit variant", () => {
    expect(readFirmwarePin('[firmware]\nversion = "0.1.0"\nvariant = "trace"\n')).toEqual({ version: "0.1.0", variant: "trace" });
  });

  it("is null without a pin", () => {
    expect(readFirmwarePin("version = 1\n")).toBeNull();
    expect(readFirmwarePin("[firmware]\nvariant = \"trace\"\n")).toBeNull();
    expect(readFirmwarePin("[firmware")).toBeNull();
  });
});
