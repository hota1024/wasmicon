// Device feature: the Build, Run and Deploy actions in the top bar, the progress of a write, and the device part of the status bar.
//
// Deploy is `wasmicon deploy`: it writes the app and config slots for real
// (./flash.ts) and resets the board. Run is Deploy followed by the Console
// (./run.ts), as `wasmicon monitor --console` after a deploy. Firmware is written by `flashFirmware`
// (`wasmicon fw flash`), started from the firmware view, and shares the
// progress shown here. The simulated deploy is a separate command; only it
// shows the simulated badge, and every place that reports it says nothing
// was written.

import { Popover } from "@base-ui/react/popover";
import { Progress } from "@base-ui/react/progress";
import { CircleCheck, CircleX, Cpu, FlaskConical, Hammer, LoaderCircle, Play, Plug, Unplug, Usb, Zap } from "lucide-react";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { boardLabel } from "../../core/boards";
import type { FlashProgress } from "../../core/device/types";
import { type Command, getCommand, runCommand } from "../../core/commands";
import { useProject } from "../../state/project";
import { useWorkbench } from "../../state/workbench";
import { Button, IconButton, SimulatedBadge, Tooltip } from "../../ui/primitives";
import { formatBytes, useBuild } from "../build";
import { useSerial } from "../terminal";
import { cancelFlash, deployApp, grantAndRetry, isFlashing, useFlash } from "./flash";
import { runApp } from "./run";
import s from "./device.module.css";

export { flashFirmware, useFlash } from "./flash";

const STAGES: FlashProgress["stage"][] = ["pack", "connect", "erase", "write", "verify", "reset"];

/** Overall progress, 0..100, giving each stage an equal share. */
function percent(p: FlashProgress | null): number {
  if (!p) return 0;
  if (p.stage === "done") return 100;
  const i = STAGES.indexOf(p.stage);
  return Math.round(((Math.max(i, 0) + p.fraction) / STAGES.length) * 100);
}

function FlashDetails() {
  const { t } = useTranslation();
  const f = useFlash();
  const board = boardLabel(f.board ?? useWorkbench.getState().board);
  const value = percent(f.progress);
  return (
    <div className={s.details}>
      <div className={s.detailsHeader}>
        <Popover.Title className={s.detailsTitle}>
          {f.firmware !== null ? t("device:deploy.titleFirmware", { board }) : t("device:deploy.title", { board })}
        </Popover.Title>
        {f.simulated && <SimulatedBadge />}
      </div>
      {f.simulated && <Popover.Description className={s.notice}>{t("device:deploy.simulatedNotice")}</Popover.Description>}
      {f.status === "building" && (
        <div className={s.line}>
          <LoaderCircle size={13} className={s.spin} />
          {t("device:deploy.building")}
        </div>
      )}
      {f.summary.length > 0 && (
        <div className={s.section}>
          <span className={s.sectionTitle}>{t("device:deploy.summary")}</span>
          <pre className={s.summary}>{f.summary.join("\n")}</pre>
        </div>
      )}
      {!f.simulated && f.unchecked.pin && (
        <div className={s.notice}>{t("device:deploy.pinUnchecked", { pin: f.unchecked.pin })}</div>
      )}
      {!f.simulated && f.unchecked.jit && <div className={s.notice}>{t("device:deploy.jitUnchecked")}</div>}
      {f.status === "flashing" && (
        <Progress.Root value={value} className={s.progress}>
          <Progress.Label className={s.progressLabel}>
            {f.progress ? t(`device:stage.${f.progress.stage}`) : t("device:stage.pack")}
          </Progress.Label>
          <Progress.Value className={s.progressValue} />
          <Progress.Track className={s.track}>
            <Progress.Indicator className={s.indicator} />
          </Progress.Track>
        </Progress.Root>
      )}
      {f.status === "done" && (
        <div className={s.line} data-tone="success">
          <CircleCheck size={13} />
          {f.simulated
            ? t("device:deploy.doneSimulated", { size: formatBytes(f.size ?? 0), board })
            : f.firmware !== null
              ? t("device:deploy.doneFirmware", { size: formatBytes(f.size ?? 0), board })
              : f.run
                ? t("device:deploy.doneRun", { size: formatBytes(f.size ?? 0), board })
                : t("device:deploy.done", { size: formatBytes(f.size ?? 0), board })}
        </div>
      )}
      {f.status === "cancelled" && <div className={s.line}>{t("device:deploy.cancelled")}</div>}
      {f.status === "failed" && (
        <div className={s.line} data-tone="danger">
          <CircleX size={13} />
          <span>{f.error}</span>
        </div>
      )}
      {f.status === "failed" && f.problems.length > 0 && (
        <ul className={s.problems}>
          {f.problems.map((p, i) => (
            <li key={i}>{p}</li>
          ))}
        </ul>
      )}
      {f.status === "failed" && f.check.length > 0 && <pre className={s.summary}>{f.check.join("\n")}</pre>}
      {f.status === "failed" && f.gesture && (
        <div className={s.detailsFooter}>
          <Button variant="primary" onClick={() => void grantAndRetry()}>
            <Usb size={13} />
            {f.gesture === "bootsel" ? t("device:deploy.selectBootsel") : t("device:deploy.selectBoard")}
          </Button>
        </div>
      )}
      {f.status === "flashing" &&
        (f.cancellable ? (
          <div className={s.detailsFooter}>
            <Button onClick={cancelFlash}>{t("device:deploy.cancel")}</Button>
          </div>
        ) : (
          <div className={s.notice}>{t("device:deploy.noCancel")}</div>
        ))}
    </div>
  );
}

export function DeviceToolbar() {
  const { t } = useTranslation();
  const hasProject = useProject((st) => st.fs !== null);
  const buildStatus = useBuild((st) => st.status);
  const flash = useFlash((st) => st.status);
  const simulated = useFlash((st) => st.simulated);
  const firmware = useFlash((st) => st.firmware !== null);
  const run = useFlash((st) => st.run);
  const value = useFlash((st) => percent(st.progress));
  const [open, setOpen] = useState(false);
  const busy = flash === "building" || flash === "flashing";

  // Open the progress popover when a write starts, from the button or the keyboard,
  // and when one fails before it could start (no Web Serial, unknown board).
  useEffect(() => {
    if (busy || flash === "failed") setOpen(true);
  }, [busy, flash]);

  const building = buildStatus === "building";
  return (
    <div className={s.toolbar}>
      <Tooltip label={t("device:toolbar.buildHint")} shortcut={getCommand("build.run")?.keybinding}>
        <Button variant="ghost" disabled={!hasProject || building} onClick={() => void runCommand("build.run")}>
          {building ? <LoaderCircle size={14} className={s.spin} /> : <Hammer size={14} />}
          {t("device:toolbar.build")}
        </Button>
      </Tooltip>
      <Popover.Root open={open} onOpenChange={setOpen}>
        <Tooltip label={t("device:toolbar.runHint")} shortcut={getCommand("device.run")?.keybinding}>
          <Button variant="primary" disabled={!hasProject || busy} onClick={() => void runCommand("device.run")}>
            {busy && run ? <LoaderCircle size={14} className={s.spin} /> : <Play size={14} />}
            {t("device:toolbar.run")}
          </Button>
        </Tooltip>
        <Tooltip label={t("device:toolbar.deployHint")} shortcut={getCommand("device.deploy")?.keybinding}>
          <Button disabled={!hasProject || busy} onClick={() => void runCommand("device.deploy")}>
            {busy && !run ? <LoaderCircle size={14} className={s.spin} /> : <Zap size={14} />}
            {flash !== "flashing"
              ? t("device:toolbar.deploy")
              : firmware
                ? t("device:toolbar.flashingFirmware", { percent: value })
                : t("device:toolbar.deploying", { percent: value })}
          </Button>
        </Tooltip>
        <IconButton
          label={t("device:toolbar.deploySimulated")}
          disabled={!hasProject || busy}
          onClick={() => void runCommand("device.deploySimulated")}
        >
          <FlaskConical size={14} />
        </IconButton>
        {flash !== "idle" && simulated && <SimulatedBadge />}
        {flash !== "idle" && (
          <Popover.Trigger
            className={s.result}
            data-tone={flash === "done" ? "success" : flash === "failed" ? "danger" : undefined}
            aria-label={t("device:toolbar.details")}
          >
            {busy ? (
              <LoaderCircle size={13} className={s.spin} />
            ) : flash === "done" ? (
              <CircleCheck size={13} />
            ) : flash === "failed" ? (
              <CircleX size={13} />
            ) : (
              <Zap size={13} />
            )}
          </Popover.Trigger>
        )}
        <Popover.Portal>
          <Popover.Positioner side="bottom" align="end" sideOffset={6}>
            <Popover.Popup className={s.popup}>
              <FlashDetails />
            </Popover.Popup>
          </Popover.Positioner>
        </Popover.Portal>
      </Popover.Root>
    </div>
  );
}

export function DeviceStatus() {
  const { t } = useTranslation();
  const board = useWorkbench((st) => st.board);
  const showPanel = useWorkbench((st) => st.showPanel);
  const consoleOn = useSerial((st) => st.lines.console.connected);
  const flash = useFlash();
  const fw = flash.firmware !== null;
  return (
    <>
      <span className={s.statusItem} title={board}>
        <Cpu size={12} />
        {boardLabel(board)}
      </span>
      <button type="button" className={s.statusItem} onClick={() => showPanel("console")}>
        {consoleOn ? <Plug size={12} /> : <Unplug size={12} />}
        {consoleOn ? t("device:status.consoleConnected") : t("device:status.consoleDisconnected")}
      </button>
      {flash.status !== "idle" && (
        <span className={s.statusItem} data-tone={flash.status === "failed" ? "danger" : undefined} title={flash.error ?? undefined}>
          <Zap size={12} />
          {flash.status === "building" || flash.status === "flashing"
            ? fw
              ? t("device:status.flashingFirmware")
              : t("device:status.deploying")
            : flash.status === "done"
              ? flash.simulated
                ? t("device:status.doneSimulated", { size: formatBytes(flash.size ?? 0) })
                : fw
                  ? t("device:status.doneFirmware", { size: formatBytes(flash.size ?? 0) })
                  : t("device:status.done", { size: formatBytes(flash.size ?? 0) })
              : flash.status === "cancelled"
                ? t("device:status.cancelled")
                : fw
                  ? t("device:status.failedFirmware")
                  : t("device:status.failed")}
        </span>
      )}
    </>
  );
}

export function commands(): Command[] {
  return [
    {
      id: "device.run",
      title: "device:command.run",
      category: "device",
      keybinding: "F5",
      // Not `!isFlashing()`: a command whose `when` is false leaves its key to
      // the browser, and F5 there reloads the page in the middle of a write.
      // runApp does nothing while a write runs.
      when: () => useProject.getState().fs !== null,
      run: runApp,
    },
    {
      id: "device.deploy",
      title: "device:command.deploy",
      category: "device",
      keybinding: "Mod+Shift+U",
      when: () => useProject.getState().fs !== null && !isFlashing(),
      run: () => deployApp("device"),
    },
    {
      id: "device.deploySimulated",
      title: "device:command.deploySimulated",
      category: "device",
      when: () => useProject.getState().fs !== null && !isFlashing(),
      run: () => deployApp("simulated"),
    },
    {
      id: "device.cancelFlash",
      title: "device:command.cancelFlash",
      category: "device",
      when: () => useFlash.getState().status === "flashing" && useFlash.getState().cancellable,
      run: cancelFlash,
    },
  ];
}
