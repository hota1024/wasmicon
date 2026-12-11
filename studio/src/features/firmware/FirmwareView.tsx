// The firmware side bar and status item: flashing a firmware file (real, RP2350), then the simulated catalog, install, flash, the board's firmware and the project's pin.

import { Check, Download, HardDriveDownload, Trash2, Zap } from "lucide-react";
import { useTranslation } from "react-i18next";
import { boardLabel } from "../../core/boards";
import type { FlashProgress } from "../../core/device/types";
import { useProject } from "../../state/project";
import { useWorkbench } from "../../state/workbench";
import { Badge, Button, SimulatedBadge } from "../../ui/primitives";
import { type FirmwareBuild, buildForPin, catalogFor, comparePin } from "./catalog";
import { FileFlash } from "./FileFlash";
import { useFirmwarePin } from "./pin";
import { type FlashState, useFirmware } from "./store";
import s from "./firmware.module.css";

const STAGES: Array<Exclude<FlashProgress["stage"], "done">> = ["pack", "connect", "erase", "write", "verify", "reset"];

function Bar({ fraction }: { fraction: number }) {
  return (
    <div className={s.bar} role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(fraction * 100)}>
      <div className={s.barFill} style={{ width: `${Math.round(fraction * 100)}%` }} />
    </div>
  );
}

function BuildLine({ build }: { build: FirmwareBuild }) {
  const { t } = useTranslation();
  return (
    <>
      <div className={s.line}>
        <span className={s.title}>{t("firmware:buildTitle", { version: build.version, variant: build.variant })}</span>
      </div>
      <div className={s.mono} title={build.name}>
        {t("firmware:buildId", { id: build.id })}
      </div>
    </>
  );
}

function FlashProgressView({ state }: { state: FlashState }) {
  const { t } = useTranslation();
  const stage = state.progress?.stage ?? "pack";
  const index = stage === "done" ? STAGES.length : STAGES.indexOf(stage);
  const overall = (index + (state.progress?.fraction ?? 0)) / STAGES.length;
  return (
    <div className={s.card}>
      <div className={s.line}>
        <span className={s.title}>{t("firmware:flash.flashing", { name: state.build.name })}</span>
        <SimulatedBadge />
      </div>
      <Bar fraction={Math.min(1, overall)} />
      <ol className={s.stages}>
        {STAGES.map((st, i) => (
          <li key={st} data-state={i < index ? "done" : i === index ? "current" : "todo"}>
            {t(`firmware:stage.${st}`)}
          </li>
        ))}
      </ol>
      {state.error && <span className={s.error}>{t("firmware:flash.failed", { message: state.error })}</span>}
    </div>
  );
}

export function FirmwareView() {
  const { t } = useTranslation();
  const profile = useWorkbench((st) => st.board);
  const hasProject = useProject((st) => st.fs !== null);
  const installed = useFirmware((st) => st.installed);
  const installing = useFirmware((st) => st.installing);
  const flashing = useFirmware((st) => st.flashing[profile]);
  const onBoard = useFirmware((st) => st.onBoard[profile] ?? null);
  const { install, remove, flash, forget, dismissFlash } = useFirmware.getState();
  const pin = useFirmwarePin();

  const catalog = catalogFor(profile);
  const mine = installed.filter((b) => b.profile === profile);
  const isInstalled = (id: string) => installed.some((b) => b.id === id);
  const busy = !!flashing && !flashing.error;
  const pinState = comparePin(pin, onBoard);
  const pinBuild = pin ? buildForPin(pin, profile) : undefined;

  return (
    <div className={s.view}>
      <div className={s.header}>
        <HardDriveDownload size={14} />
        <span className={s.board} title={profile}>
          {boardLabel(profile)}
        </span>
      </div>
      <FileFlash profile={profile} />
      <p className={s.note}>{t("firmware:simulatedNote")}</p>

      <section className={s.section}>
        <div className={s.sectionHead}>
          <span className={s.sectionTitle}>{t("firmware:onBoard.title")}</span>
        </div>
        {flashing ? (
          <>
            <FlashProgressView state={flashing} />
            {flashing.error && (
              <div className={s.actions}>
                <Button variant="ghost" onClick={() => dismissFlash(profile)}>
                  {t("firmware:action.dismiss")}
                </Button>
              </div>
            )}
          </>
        ) : onBoard ? (
          <div className={s.card}>
            <BuildLine build={onBoard} />
            <div className={s.actions}>
              <Button variant="ghost" onClick={() => forget(profile)}>
                {t("firmware:onBoard.forget")}
              </Button>
              <SimulatedBadge />
            </div>
          </div>
        ) : (
          <div className={s.card}>
            <span className={s.muted}>{t("firmware:onBoard.unknown")}</span>
          </div>
        )}
      </section>

      <section className={s.section}>
        <div className={s.sectionHead}>
          <span className={s.sectionTitle}>{t("firmware:pin.title")}</span>
          {pinState === "match" && <Badge tone="success">{t("firmware:pin.match")}</Badge>}
          {pinState === "mismatch" && <Badge tone="danger">{t("firmware:pin.mismatch")}</Badge>}
          {pinState === "unknown" && <Badge>{t("firmware:pin.unknown")}</Badge>}
        </div>
        <div className={s.card}>
          {!hasProject ? (
            <span className={s.muted}>{t("firmware:pin.noProject")}</span>
          ) : !pin ? (
            <span className={s.muted}>{t("firmware:pin.none")}</span>
          ) : (
            <>
              <div className={s.line}>
                <span className={s.title}>{t("firmware:buildTitle", { version: pin.version, variant: pin.variant })}</span>
              </div>
              {!pinBuild && <span className={s.muted}>{t("firmware:pin.notInCatalog")}</span>}
              {pinState === "mismatch" && <span className={s.muted}>{t("firmware:pin.mismatchHint")}</span>}
              {pinBuild && pinState !== "match" && (
                <div className={s.actions}>
                  {isInstalled(pinBuild.id) ? (
                    <Button onClick={() => void flash(pinBuild)} disabled={busy}>
                      <Zap size={13} />
                      {t("firmware:action.flashPin")}
                    </Button>
                  ) : (
                    <Button onClick={() => void install(pinBuild)} disabled={pinBuild.id in installing}>
                      <Download size={13} />
                      {t("firmware:action.installPin")}
                    </Button>
                  )}
                  <SimulatedBadge />
                </div>
              )}
            </>
          )}
        </div>
      </section>

      <section className={s.section}>
        <div className={s.sectionHead}>
          <span className={s.sectionTitle}>{t("firmware:installed.title")}</span>
          <SimulatedBadge />
        </div>
        {mine.length === 0 ? (
          <span className={s.muted}>{t("firmware:installed.none")}</span>
        ) : (
          <ul className={s.list}>
            {mine.map((b) => (
              <li key={b.id} className={s.card}>
                <BuildLine build={b} />
                <div className={s.actions}>
                  <Button onClick={() => void flash(b)} disabled={busy}>
                    <Zap size={13} />
                    {t("firmware:action.flash")}
                  </Button>
                  <Button variant="ghost" onClick={() => remove(b.id)}>
                    <Trash2 size={13} />
                    {t("firmware:action.remove")}
                  </Button>
                </div>
              </li>
            ))}
          </ul>
        )}
      </section>

      <section className={s.section}>
        <div className={s.sectionHead}>
          <span className={s.sectionTitle}>{t("firmware:catalog.title")}</span>
          <SimulatedBadge />
        </div>
        <p className={s.note}>{t("firmware:catalog.note")}</p>
        <ul className={s.list}>
          {catalog.map((b) => {
            const progress = installing[b.id];
            return (
              <li key={b.id} className={s.card}>
                <BuildLine build={b} />
                {progress !== undefined ? (
                  <>
                    <span className={s.muted}>{t("firmware:catalog.downloading", { percent: Math.round(progress * 100) })}</span>
                    <Bar fraction={progress} />
                  </>
                ) : isInstalled(b.id) ? (
                  <span className={s.muted}>
                    <Check size={12} /> {t("firmware:catalog.installed")}
                  </span>
                ) : (
                  <div className={s.actions}>
                    <Button onClick={() => void install(b)}>
                      <Download size={13} />
                      {t("firmware:action.install")}
                    </Button>
                  </div>
                )}
              </li>
            );
          })}
        </ul>
      </section>
    </div>
  );
}

/** The status bar item: the firmware on the selected board, or unknown, marked simulated. */
export function FirmwareStatus() {
  const { t } = useTranslation();
  const profile = useWorkbench((st) => st.board);
  const onBoard = useFirmware((st) => st.onBoard[profile] ?? null);
  const flashing = useFirmware((st) => st.flashing[profile]);
  const label = flashing
    ? flashing.error
      ? t("firmware:status.failed")
      : t("firmware:status.flashing", { stage: t(`firmware:stage.${flashing.progress?.stage ?? "pack"}`) })
    : onBoard
      ? t("firmware:status.onBoard", { version: onBoard.version, variant: onBoard.variant })
      : t("firmware:status.unknown");
  return (
    <button
      type="button"
      className={s.status}
      title={onBoard ? t("firmware:buildId", { id: onBoard.id }) : t("firmware:status.tooltip")}
      onClick={() => useWorkbench.setState({ sidebarView: "firmware", sidebarVisible: true })}
    >
      <HardDriveDownload size={12} />
      {label}
      <SimulatedBadge />
    </button>
  );
}
