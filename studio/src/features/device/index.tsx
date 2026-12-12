// Device feature: the Build and Flash actions in the top bar, flash progress, and the device part of the status bar.
//
// Flashing is simulated in this version (core/device/simulated.ts): every
// place that reports a flash says so and never claims a device was written.

import { Popover } from "@base-ui/react/popover";
import { Progress } from "@base-ui/react/progress";
import { CircleCheck, CircleX, Cpu, Hammer, LoaderCircle, Plug, Unplug, Zap } from "lucide-react";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { boardLabel } from "../../core/boards";
import type { FlashProgress } from "../../core/device/types";
import { type Command, getCommand, runCommand } from "../../core/commands";
import { useProject } from "../../state/project";
import { useWorkbench } from "../../state/workbench";
import { Button, SimulatedBadge, Tooltip } from "../../ui/primitives";
import { formatBytes, useBuild } from "../build";
import { useSerial } from "../terminal";
import { cancelFlash, flashApp, isFlashing, useFlash } from "./flash";
import s from "./device.module.css";

export { useFlash } from "./flash";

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
        <Popover.Title className={s.detailsTitle}>{t("device:flash.title", { board })}</Popover.Title>
        {f.simulated && <SimulatedBadge />}
      </div>
      {f.simulated && <Popover.Description className={s.notice}>{t("device:flash.simulatedNotice")}</Popover.Description>}
      {f.status === "building" && (
        <div className={s.line}>
          <LoaderCircle size={13} className={s.spin} />
          {t("device:flash.building")}
        </div>
      )}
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
            ? t("device:flash.doneSimulated", { size: formatBytes(f.size ?? 0), board })
            : t("device:flash.done", { size: formatBytes(f.size ?? 0), board })}
        </div>
      )}
      {f.status === "cancelled" && <div className={s.line}>{t("device:flash.cancelled")}</div>}
      {f.status === "failed" && (
        <div className={s.line} data-tone="danger">
          <CircleX size={13} />
          <span>{f.error}</span>
        </div>
      )}
      {f.status === "flashing" && (
        <div className={s.detailsFooter}>
          <Button onClick={cancelFlash}>{t("device:flash.cancel")}</Button>
        </div>
      )}
    </div>
  );
}

export function DeviceToolbar() {
  const { t } = useTranslation();
  const hasProject = useProject((st) => st.fs !== null);
  const buildStatus = useBuild((st) => st.status);
  const flash = useFlash((st) => st.status);
  const value = useFlash((st) => percent(st.progress));
  const [open, setOpen] = useState(false);
  const busy = flash === "building" || flash === "flashing";

  // Open the progress popover when a flash starts, from the button or the keyboard.
  useEffect(() => {
    if (busy) setOpen(true);
  }, [busy]);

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
        <Tooltip label={t("device:toolbar.flashHint")} shortcut={getCommand("device.flash")?.keybinding}>
          <Button variant="primary" disabled={!hasProject || busy} onClick={() => void runCommand("device.flash")}>
            {busy ? <LoaderCircle size={14} className={s.spin} /> : <Zap size={14} />}
            {flash === "flashing" ? t("device:toolbar.flashing", { percent: value }) : t("device:toolbar.flash")}
          </Button>
        </Tooltip>
        <SimulatedBadge />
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
            ? t("device:status.flashing")
            : flash.status === "done"
              ? flash.simulated
                ? t("device:status.doneSimulated", { size: formatBytes(flash.size ?? 0) })
                : t("device:status.done", { size: formatBytes(flash.size ?? 0) })
              : flash.status === "cancelled"
                ? t("device:status.cancelled")
                : t("device:status.failed")}
        </span>
      )}
    </>
  );
}

export function commands(): Command[] {
  return [
    {
      id: "device.flash",
      title: "device:command.flash",
      category: "device",
      keybinding: "Mod+Shift+U",
      when: () => useProject.getState().fs !== null && !isFlashing(),
      run: flashApp,
    },
    {
      id: "device.cancelFlash",
      title: "device:command.cancelFlash",
      category: "device",
      when: () => useFlash.getState().status === "flashing",
      run: cancelFlash,
    },
  ];
}
