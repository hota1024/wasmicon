// The `firmware.*` commands, all simulated: install and flash the project's pin or the default build, forget the board's firmware.

import type { Command } from "../../core/commands";
import { useProject } from "../../state/project";
import { useWorkbench } from "../../state/workbench";
import { type FirmwarePin, readFirmwarePin } from "../project/manifest";
import { type FirmwareBuild, SIMULATED_VERSIONS, buildForPin, makeBuild } from "./catalog";
import { useFirmware } from "./store";

const board = () => useWorkbench.getState().board;
const fw = () => useFirmware.getState();

async function currentPin(): Promise<FirmwarePin | null> {
  const p = useProject.getState();
  if (!p.fs) return null;
  const text = p.buffers["wasmicon.toml"]?.text ?? (await p.fs.readText("wasmicon.toml").catch(() => null));
  return text === null ? null : readFirmwarePin(text);
}

/** The pin's build when the project pins one, else the newest release in the default variant (docs/decisions.md A-20). */
async function targetBuild(): Promise<FirmwareBuild | undefined> {
  const pin = await currentPin();
  if (pin) return buildForPin(pin, board());
  const newest = SIMULATED_VERSIONS[0];
  return makeBuild(newest, board(), "notrace");
}

function showView(): void {
  useWorkbench.setState({ sidebarView: "firmware", sidebarVisible: true });
}

export function commands(): Command[] {
  return [
    {
      id: "firmware.install",
      title: "firmware:command.install",
      category: "firmware",
      run: async () => {
        showView();
        const b = await targetBuild();
        if (b) await fw().install(b);
      },
    },
    {
      id: "firmware.flash",
      title: "firmware:command.flash",
      category: "firmware",
      run: async () => {
        showView();
        const b = await targetBuild();
        if (!b) return;
        if (!fw().isInstalled(b.id)) await fw().install(b);
        await fw().flash(b);
      },
    },
    {
      id: "firmware.forget",
      title: "firmware:command.forget",
      category: "firmware",
      when: () => board() in fw().onBoard,
      run: () => fw().forget(board()),
    },
  ];
}
