// Tests Run against fakes of the build, the deploy planner and both flashers: the Console opens only after a real write ends, also after the RP2350's click.

import { beforeEach, describe, expect, it, vi } from "vitest";
import { MemoryFs } from "../../core/vfs/memory-fs";
import { useProject } from "../../state/project";
import { useWorkbench } from "../../state/workbench";

const espFlash = vi.fn();
const rp2Flash = vi.fn();
const rp2Access = vi.fn();
const ensureBuilt = vi.fn();
const planDeploy = vi.fn();
const attachConsole = vi.fn();

vi.mock("../build", () => ({ ensureBuilt }));
vi.mock("../../core/pack", () => ({ planDeploy }));
vi.mock("../terminal", () => ({ attachConsole }));
vi.mock("../../core/device/types", async (importOriginal) => ({
  ...(await importOriginal<object>()),
  hasWebSerial: () => true,
  hasWebUsb: () => true,
}));
vi.mock("./esp", () => ({
  leaseEspPort: () => ({}),
  EspFlasher: class {
    readonly simulated = false;
    flash = espFlash;
  },
}));
vi.mock("./rp2", async (importOriginal) => ({
  ...(await importOriginal<object>()),
  Rp2Flasher: class {
    readonly simulated = false;
    flash = rp2Flash;
    requestAccess = rp2Access;
  },
}));

const { deployApp, flashFirmware, grantAndRetry, useFlash } = await import("./flash");
const { runApp } = await import("./run");
const { Rp2FlashError } = await import("./rp2");
const { commands } = await import("./index");
const { commandForEvent, registerCommands } = await import("../../core/commands");
registerCommands(commands());

const WASM = new Uint8Array([0, 0x61, 0x73, 0x6d, 1, 0, 0, 0]);
const REGIONS = [{ what: "app slot", offset: 0x200000, bytes: new Uint8Array(16) }];

function plan(ok: boolean) {
  return { ok, problems: ok ? [] : ["no such pin"], check: [], summary: ["slot"], regions: ok ? REGIONS : [], pin: null, jit: false };
}

beforeEach(() => {
  for (const f of [espFlash, rp2Flash, rp2Access, ensureBuilt, planDeploy, attachConsole]) f.mockReset();
  ensureBuilt.mockResolvedValue({ ok: true, wasm: WASM });
  planDeploy.mockResolvedValue(plan(true));
  attachConsole.mockResolvedValue(true);
  espFlash.mockResolvedValue(undefined);
  rp2Flash.mockResolvedValue(undefined);
  rp2Access.mockResolvedValue(undefined);
  useFlash.setState({ status: "idle", firmware: null, run: false, gesture: null });
  useWorkbench.setState({ board: "esp32s3", panelTab: "build" });
  useProject.setState({ fs: new MemoryFs({ "wasmicon.toml": "" }), buffers: {} });
});

describe("Run", () => {
  it("deploys, then opens the Console once the board is written", async () => {
    espFlash.mockImplementation(async () => {
      // The Console is attached after the write, never during it.
      expect(attachConsole).not.toHaveBeenCalled();
    });
    await runApp();
    expect(espFlash).toHaveBeenCalledTimes(1);
    expect(espFlash.mock.calls[0]![0]).toEqual({ board: "esp32s3", regions: REGIONS });
    expect(attachConsole).toHaveBeenCalledTimes(1);
    expect(useWorkbench.getState().panelTab).toBe("console");
    expect(useFlash.getState()).toMatchObject({ status: "done", run: true, simulated: false });
  });

  it("opens nothing when the build or the check fails", async () => {
    ensureBuilt.mockResolvedValueOnce({ ok: false, wasm: null });
    await runApp();
    planDeploy.mockResolvedValueOnce(plan(false));
    await runApp();
    expect(espFlash).not.toHaveBeenCalled();
    expect(attachConsole).not.toHaveBeenCalled();
    expect(useFlash.getState().status).toBe("failed");
    expect(useWorkbench.getState().panelTab).not.toBe("console");
  });

  it("opens nothing when the write fails", async () => {
    espFlash.mockRejectedValueOnce(new Error("USB gone"));
    await runApp();
    expect(useFlash.getState().status).toBe("failed");
    expect(attachConsole).not.toHaveBeenCalled();
  });

  it("opens the Console after the RP2350's click, when the retried write ends", async () => {
    useWorkbench.setState({ board: "rp2350" });
    rp2Flash.mockRejectedValueOnce(new Rp2FlashError("needs-gesture", "select the board in BOOTSEL", "bootsel"));
    await runApp();
    expect(useFlash.getState()).toMatchObject({ status: "failed", gesture: "bootsel" });
    expect(attachConsole).not.toHaveBeenCalled();

    await grantAndRetry();
    expect(rp2Access).toHaveBeenCalledWith("bootsel");
    expect(rp2Flash).toHaveBeenCalledTimes(2);
    expect(attachConsole).toHaveBeenCalledTimes(1);
    expect(useFlash.getState().status).toBe("done");
  });

  it("never follows a simulated deploy, a plain Deploy or a firmware flash", async () => {
    vi.useFakeTimers();
    const simulated = deployApp("simulated", { after: attachConsole });
    await vi.runAllTimersAsync();
    await simulated;
    vi.useRealTimers();
    expect(useFlash.getState()).toMatchObject({ status: "done", simulated: true, run: false });

    await deployApp("device");
    expect(espFlash).toHaveBeenCalledTimes(1);

    // A Run that stopped for a click, then a firmware flash: the firmware's end opens nothing.
    useWorkbench.setState({ board: "rp2350" });
    rp2Flash.mockRejectedValueOnce(new Rp2FlashError("needs-gesture", "select the board", "pair"));
    await runApp();
    await flashFirmware("rp2350", REGIONS, "0.2.0/rp2350/notrace");
    expect(useFlash.getState()).toMatchObject({ status: "done", firmware: "0.2.0/rp2350/notrace" });
    expect(attachConsole).not.toHaveBeenCalled();
  });

  it("keeps F5 while a write runs, so the browser does not reload the page, and does nothing with it", async () => {
    useFlash.setState({ status: "flashing" });
    const f5 = { key: "F5", code: "F5", metaKey: false, ctrlKey: false, altKey: false, shiftKey: false } as KeyboardEvent;
    const c = commandForEvent(f5);
    expect(c?.id).toBe("device.run");
    await c?.run();
    expect(espFlash).not.toHaveBeenCalled();
    expect(useFlash.getState().status).toBe("flashing");
  });
});
