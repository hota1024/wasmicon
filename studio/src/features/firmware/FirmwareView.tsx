// The firmware side bar and status item: flashing a firmware file, the board's firmware, the project's pin, and the published releases.

import { Download, HardDriveDownload, RefreshCw, Trash2, Zap } from "lucide-react";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { boardLabel } from "../../core/boards";
import { FIRMWARE_BASE, type PreparedProblem, type ReleaseBuild } from "../../core/firmware/release";
import { useProject } from "../../state/project";
import { useWorkbench } from "../../state/workbench";
import { Badge, Button, Select } from "../../ui/primitives";
import { useFlash } from "../device";
import { type BuildRef, buildForPin, buildsFor, comparePin, refOf } from "./catalog";
import { FileFlash } from "./FileFlash";
import { useFirmwarePin } from "./pin";
import { type Failure, useFirmware } from "./store";
import s from "./firmware.module.css";

function Bar({ fraction }: { fraction: number }) {
  return (
    <div className={s.bar} role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(fraction * 100)}>
      <div className={s.barFill} style={{ width: `${Math.round(fraction * 100)}%` }} />
    </div>
  );
}

function useFailure() {
  const { t } = useTranslation();
  return (f: Failure) => t(`firmware:release.error.${f.code}`, f.params);
}

function useProblem() {
  const { t } = useTranslation();
  return (p: PreparedProblem) =>
    p.kind === "idMismatch"
      ? t("firmware:release.idMismatch", { embedded: p.embedded, id: p.id })
      : p.kind === "pico"
        ? t(`firmware:file.problem.${p.problem.code}`, p.problem.params)
        : t(`firmware:file.espProblem.${p.problem.code}`, p.problem.params ?? {});
}

function BuildTitle({ build }: { build: BuildRef }) {
  const { t } = useTranslation();
  return (
    <>
      <div className={s.line}>
        <span className={s.title}>{t("firmware:buildTitle", { version: build.version, variant: build.variant })}</span>
      </div>
      <div className={s.mono} title={build.id}>
        {t("firmware:buildId", { id: build.id })}
      </div>
    </>
  );
}

/** What the flasher is doing for a build this view started. */
function FlashLine({ id }: { id: string }) {
  const { t } = useTranslation();
  const flash = useFlash();
  if (flash.firmware !== id) return null;
  if (flash.status === "flashing" && flash.progress) {
    return (
      <>
        <span className={s.muted}>{t(`firmware:file.stage.${flash.progress.stage}`, { percent: Math.round(flash.progress.fraction * 100) })}</span>
        <Bar fraction={flash.progress.fraction} />
      </>
    );
  }
  if (flash.status === "done") return <span className={s.muted}>{t("firmware:file.done", { id })}</span>;
  if (flash.status === "failed") return <span className={s.error}>{flash.error}</span>;
  return null;
}

/** One build of a release: install, then flash or remove. */
function BuildCard({ build }: { build: ReleaseBuild }) {
  const { t } = useTranslation();
  const ref = refOf(build);
  const installed = useFirmware((st) => st.installed.some((b) => b.id === build.id));
  const progress = useFirmware((st) => st.installing[build.id]);
  const installError = useFirmware((st) => st.installError[build.id]);
  const prepared = useFirmware((st) => st.prepared[build.id]);
  const flashBusy = useFlash((st) => st.status === "flashing" || st.status === "building");
  const { install, remove, flash } = useFirmware.getState();
  const describe = useFailure();
  const problem = useProblem();
  const size = (build.flash.length > 0 ? build.flash : [build]).reduce((n, f) => n + f.size, 0);

  return (
    <li className={s.card}>
      <BuildTitle build={ref} />
      <div className={s.facts}>
        {t(build.flash.length > 0 ? "firmware:release.espSize" : "firmware:release.size", { size: Math.round(size / 1024), files: build.flash.length })}
        {build.displayDrivers.length > 0 && ` · ${t("firmware:release.drivers", { drivers: build.displayDrivers.join(", ") })}`}
      </div>
      {progress !== undefined ? (
        <>
          <span className={s.muted}>{t("firmware:catalog.downloading", { percent: Math.round(progress * 100) })}</span>
          <Bar fraction={progress} />
        </>
      ) : !installed ? (
        <>
          {installError && <span className={s.error}>{describe(installError)}</span>}
          <div className={s.actions}>
            <Button onClick={() => void install(ref)}>
              <Download size={13} />
              {t("firmware:action.install")}
            </Button>
          </div>
        </>
      ) : (
        <>
          {prepared?.status === "loading" && <span className={s.muted}>{t("firmware:release.checking")}</span>}
          {prepared?.status === "failed" && <span className={s.error}>{describe(prepared.error)}</span>}
          {prepared?.status === "ready" &&
            prepared.value.problems.map((p) => (
              <span key={JSON.stringify(p)} className={s.error}>
                {problem(p)}
              </span>
            ))}
          <div className={s.actions}>
            <Button
              variant="primary"
              disabled={prepared?.status !== "ready" || prepared.value.problems.length > 0 || flashBusy}
              onClick={() => flash(ref)}
            >
              <Zap size={13} />
              {t("firmware:action.flash")}
            </Button>
            <Button variant="ghost" disabled={flashBusy} onClick={() => void remove(ref)}>
              <Trash2 size={13} />
              {t("firmware:action.remove")}
            </Button>
          </div>
          <FlashLine id={build.id} />
        </>
      )}
    </li>
  );
}

export function FirmwareView() {
  const { t } = useTranslation();
  const profile = useWorkbench((st) => st.board);
  const hasProject = useProject((st) => st.fs !== null);
  const index = useFirmware((st) => st.index);
  const releases = useFirmware((st) => st.releases);
  const installed = useFirmware((st) => st.installed);
  const onBoard = useFirmware((st) => st.onBoard[profile] ?? null);
  const { loadIndex, loadRelease, prepare, forget } = useFirmware.getState();
  const pin = useFirmwarePin();
  const describe = useFailure();
  const [picked, setPicked] = useState<string | null>(null);

  const versions = index?.status === "ready" ? index.value : [];
  const version = picked && versions.includes(picked) ? picked : (versions[0] ?? null);
  const release = version ? releases[version] : undefined;
  const pinRelease = pin ? releases[pin.version] : undefined;

  useEffect(() => {
    void loadIndex();
  }, [loadIndex]);
  useEffect(() => {
    if (version) void loadRelease(version);
  }, [version, loadRelease]);
  const pinVersion = pin?.version ?? null;
  useEffect(() => {
    if (pinVersion && versions.includes(pinVersion)) void loadRelease(pinVersion);
  }, [pinVersion, versions, loadRelease]);
  // Installed builds of this board are read back from the browser's cache and checked, so Flash is ready to click.
  useEffect(() => {
    for (const b of installed) if (b.profile === profile) void prepare(b);
  }, [installed, profile, prepare]);

  const pinState = comparePin(pin, onBoard);
  const pinBuild = pin && pinRelease?.status === "ready" ? buildForPin(pinRelease.value, pin, profile) : undefined;

  return (
    <div className={s.view}>
      <div className={s.header}>
        <HardDriveDownload size={14} />
        <span className={s.board} title={profile}>
          {boardLabel(profile)}
        </span>
      </div>
      <FileFlash profile={profile} />

      <section className={s.section}>
        <div className={s.sectionHead}>
          <span className={s.sectionTitle}>{t("firmware:onBoard.title")}</span>
        </div>
        <div className={s.card}>
          {onBoard ? (
            <>
              <BuildTitle build={onBoard} />
              <span className={s.muted}>{t("firmware:onBoard.flashed")}</span>
              <div className={s.actions}>
                <Button variant="ghost" onClick={() => forget(profile)}>
                  {t("firmware:onBoard.forget")}
                </Button>
              </div>
            </>
          ) : (
            <span className={s.muted}>{t("firmware:onBoard.unknown")}</span>
          )}
        </div>
      </section>

      <section className={s.section}>
        <div className={s.sectionHead}>
          <span className={s.sectionTitle}>{t("firmware:pin.title")}</span>
          {pinState === "match" && <Badge tone="success">{t("firmware:pin.match")}</Badge>}
          {pinState === "mismatch" && <Badge tone="danger">{t("firmware:pin.mismatch")}</Badge>}
          {pinState === "unknown" && <Badge>{t("firmware:pin.unknown")}</Badge>}
        </div>
        {!hasProject ? (
          <div className={s.card}>
            <span className={s.muted}>{t("firmware:pin.noProject")}</span>
          </div>
        ) : !pin ? (
          <div className={s.card}>
            <span className={s.muted}>{t("firmware:pin.none")}</span>
          </div>
        ) : pinBuild ? (
          <>
            {pinState === "mismatch" && <span className={s.muted}>{t("firmware:pin.mismatchHint")}</span>}
            <ul className={s.list}>
              <BuildCard build={pinBuild} />
            </ul>
          </>
        ) : (
          <div className={s.card}>
            <span className={s.title}>{t("firmware:buildTitle", { version: pin.version, variant: pin.variant })}</span>
            <span className={s.muted}>
              {pinRelease?.status === "loading" ? t("firmware:release.loading") : t("firmware:pin.notPublished", { board: profile })}
            </span>
          </div>
        )}
      </section>

      <section className={s.section}>
        <div className={s.sectionHead}>
          <span className={s.sectionTitle}>{t("firmware:catalog.title")}</span>
          {versions.length > 1 && version && (
            <Select
              value={version}
              onChange={setPicked}
              ariaLabel={t("firmware:catalog.version")}
              options={versions.map((v, i) => ({ value: v, label: v, ...(i === 0 ? { hint: t("firmware:catalog.newest") } : {}) }))}
            />
          )}
        </div>
        {!index || index.status === "loading" ? (
          <span className={s.muted}>{t("firmware:release.loading")}</span>
        ) : index.status === "failed" ? (
          <>
            <span className={s.error}>{describe(index.error)}</span>
            <div className={s.actions}>
              <Button onClick={() => void loadIndex(true)}>
                <RefreshCw size={13} />
                {t("firmware:action.retry")}
              </Button>
            </div>
          </>
        ) : versions.length === 0 ? (
          <span className={s.muted}>{t("firmware:catalog.none", { base: FIRMWARE_BASE })}</span>
        ) : !release || release.status === "loading" ? (
          <span className={s.muted}>{t("firmware:release.loading")}</span>
        ) : release.status === "failed" ? (
          <span className={s.error}>{describe(release.error)}</span>
        ) : buildsFor(release.value, profile).length === 0 ? (
          <span className={s.muted}>{t("firmware:catalog.noBuilds", { version, board: profile })}</span>
        ) : (
          <ul className={s.list}>
            {buildsFor(release.value, profile).map((b) => (
              <BuildCard key={b.id} build={b} />
            ))}
          </ul>
        )}
      </section>
    </div>
  );
}

/** The status bar item: the build Studio last flashed to the selected board, or unknown. */
export function FirmwareStatus() {
  const { t } = useTranslation();
  const profile = useWorkbench((st) => st.board);
  const onBoard = useFirmware((st) => st.onBoard[profile] ?? null);
  const flash = useFlash();
  // Any firmware flash to this board: a release build or a picked file.
  const ours = flash.firmware !== null && flash.board === profile;
  const label =
    ours && flash.status === "flashing"
      ? t("firmware:status.flashing", { stage: t(`firmware:stage.${flash.progress?.stage ?? "pack"}`) })
      : ours && flash.status === "failed"
        ? t("firmware:status.failed")
        : onBoard
          ? t("firmware:status.onBoard", { version: onBoard.version, variant: onBoard.variant })
          : t("firmware:status.unknown");
  return (
    <button
      type="button"
      className={s.status}
      title={onBoard ? t("firmware:status.flashedTooltip", { id: onBoard.id }) : t("firmware:status.tooltip")}
      onClick={() => useWorkbench.setState({ sidebarView: "firmware", sidebarVisible: true })}
    >
      <HardDriveDownload size={12} />
      {label}
    </button>
  );
}
