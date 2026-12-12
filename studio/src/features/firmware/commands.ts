// The `firmware.*` commands: download and flash the project's pinned build (or the default one) from the published releases, forget the board's firmware.

import type { Command } from "../../core/commands";
import { useProject } from "../../state/project";
import { useWorkbench } from "../../state/workbench";
import { readFirmwarePin, readRuntimeJit } from "../project/manifest";
import { type BuildRef, buildForPin, buildsFor, defaultVariant, refOf } from "./catalog";
import { useFirmware } from "./store";

const board = () => useWorkbench.getState().board;
const fw = () => useFirmware.getState();

async function manifestText(): Promise<string | null> {
  const p = useProject.getState();
  if (!p.fs) return null;
  return p.buffers["wasmicon.toml"]?.text ?? (await p.fs.readText("wasmicon.toml").catch(() => null));
}

/**
 * The project's pinned build, else the newest release's build in the variant
 * `wasmicon fw install` would take. Undefined when no release has it.
 */
async function targetBuild(): Promise<BuildRef | undefined> {
  const text = await manifestText();
  const pin = text === null ? null : readFirmwarePin(text);
  const version = pin?.version ?? (await fw().loadIndex())[0];
  if (!version) return undefined;
  const release = await fw().loadRelease(version);
  if (!release) return undefined;
  const build = pin
    ? buildForPin(release, pin, board())
    : buildsFor(release, board()).find((b) => b.variant === defaultVariant(text !== null && readRuntimeJit(text)));
  return build ? refOf(build) : undefined;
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
        if (b && !fw().isInstalled(b.id)) await fw().install(b);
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
        const ready = fw().prepared[b.id];
        // Flashing needs the click (or key press) that ran the command, so a
        // build that still has to be downloaded is only installed here; the
        // view's Flash button then starts it.
        if (ready?.status === "ready") fw().flash(b);
        else if (!fw().isInstalled(b.id)) await fw().install(b);
        else await fw().prepare(b);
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
