// Tests that a release build becomes the board's build only when its own flash ends written, through a BOOTSEL retry too.

import { beforeEach, describe, expect, it, vi } from "vitest";
import { type StoreApi, create } from "zustand";

interface FakeFlash {
  status: string;
  board: string | null;
  firmware: string | null;
}

vi.mock("../device", () => {
  const useFlash = create<FakeFlash>()(() => ({ status: "idle", board: null, firmware: null }));
  const flashFirmware = vi.fn((board: string, _regions: unknown, name: string) => {
    useFlash.setState({ status: "flashing", board, firmware: name });
    return Promise.resolve();
  });
  return { useFlash, flashFirmware };
});

const { useFlash, flashFirmware } = (await import("../device")) as unknown as {
  useFlash: StoreApi<FakeFlash>;
  flashFirmware: ReturnType<typeof vi.fn>;
};
const { useFirmware } = await import("./store");

const ref = { id: "0.2.0/rp2350/notrace", version: "0.2.0", profile: "rp2350", variant: "notrace" };

function ready(problems: unknown[] = []) {
  useFirmware.setState({ prepared: { [ref.id]: { status: "ready", value: { id: ref.id, regions: [], bytes: 0, problems } } } as never, onBoard: {} });
}

beforeEach(() => {
  useFlash.setState({ status: "idle", board: null, firmware: null });
  flashFirmware.mockClear();
});

describe("flash", () => {
  it("records the build once its flash is done", () => {
    ready();
    useFirmware.getState().flash(ref);
    expect(flashFirmware).toHaveBeenCalledWith("rp2350", [], ref.id, undefined);
    expect(useFirmware.getState().onBoard.rp2350).toBeUndefined();
    useFlash.setState({ status: "done" });
    expect(useFirmware.getState().onBoard.rp2350).toEqual(ref);
  });

  it("does not record a failed flash, and does record it after a retry that ends written", () => {
    ready();
    useFirmware.getState().flash(ref);
    useFlash.setState({ status: "failed" });
    expect(useFirmware.getState().onBoard.rp2350).toBeUndefined();
    // grantAndRetry keeps `firmware`.
    useFlash.setState({ status: "flashing" });
    useFlash.setState({ status: "done" });
    expect(useFirmware.getState().onBoard.rp2350).toEqual(ref);
  });

  it("ignores an app flash after a firmware flash", () => {
    ready();
    useFirmware.getState().flash(ref);
    useFlash.setState({ status: "failed" });
    // deployApp resets the state: no firmware.
    useFlash.setState({ status: "flashing", board: "rp2350", firmware: null });
    useFlash.setState({ status: "done" });
    expect(useFirmware.getState().onBoard.rp2350).toBeUndefined();
  });

  it("flashes nothing for a build with problems or while another flash runs", () => {
    ready([{ kind: "idMismatch", embedded: "x", id: ref.id }]);
    useFirmware.getState().flash(ref);
    ready();
    useFlash.setState({ status: "flashing" });
    useFirmware.getState().flash(ref);
    expect(flashFirmware).not.toHaveBeenCalled();
  });
});
