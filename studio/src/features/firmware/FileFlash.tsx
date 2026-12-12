// Flashing a firmware file the user picks (ELF or UF2) to an RP2350, after reading its build ID and checking it against the board.
//
// This is real, unlike the catalog below it: the bytes go to the board over
// PICOBOOT (features/device/rp2). The file is read and checked before the
// Flash button turns on, so nothing is written for an image that names
// another board or would reach the app slot.

import { FileUp } from "lucide-react";
import { type ChangeEvent, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { profileByName } from "../../core/boards";
import { type FirmwareImage, type FirmwareProblem, FirmwareError, checkFirmware, firmwareRegions, readFirmware } from "../../core/firmware/image";
import { Button } from "../../ui/primitives";
import { flashFirmware, useFlash } from "../device";
import s from "./firmware.module.css";

interface Picked {
  name: string;
  image: FirmwareImage | null;
  error: string | null;
  problems: FirmwareProblem[];
}

const hex = (n: number) => `0x${n.toString(16)}`;

export function FileFlash({ profile }: { profile: string }) {
  const { t } = useTranslation();
  const input = useRef<HTMLInputElement>(null);
  const [picked, setPicked] = useState<Picked | null>(null);
  const [started, setStarted] = useState(false);
  const flash = useFlash();
  const board = profileByName(profile);
  const pico = board?.flasher === "picotool";

  const onFile = async (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file || !board) return;
    setStarted(false);
    try {
      const image = readFirmware(new Uint8Array(await file.arrayBuffer()));
      setPicked({ name: file.name, image, error: null, problems: checkFirmware(image, board) });
    } catch (err) {
      const msg = err instanceof FirmwareError ? t(`firmware:file.error.${err.code}`, { detail: err.message }) : String(err);
      setPicked({ name: file.name, image: null, error: msg, problems: [] });
    }
  };

  const image = picked?.image ?? null;
  const ready = !!image && picked!.problems.length === 0 && pico;
  const busy = flash.status === "flashing" || flash.status === "building";

  return (
    <section className={s.section}>
      <div className={s.sectionHead}>
        <span className={s.sectionTitle}>{t("firmware:file.title")}</span>
      </div>
      {!pico ? (
        <p className={s.muted}>{t("firmware:file.notPico", { board: profile })}</p>
      ) : (
        <>
          <p className={s.muted}>{t("firmware:file.hint")}</p>
          <input ref={input} type="file" hidden onChange={(e) => void onFile(e)} />
          <div className={s.actions}>
            <Button onClick={() => input.current?.click()} disabled={busy}>
              <FileUp size={13} />
              {t("firmware:file.choose")}
            </Button>
          </div>
        </>
      )}
      {picked && (
        <div className={s.card}>
          <div className={s.line}>
            <span className={s.title}>{picked.name}</span>
          </div>
          {picked.error && <p className={s.error}>{picked.error}</p>}
          {image && (
            <>
              <div className={s.facts}>
                {t("firmware:file.facts", {
                  format: image.format.toUpperCase(),
                  size: image.size,
                  start: hex(image.start),
                  end: hex(image.end),
                })}
              </div>
              <div className={s.facts}>
                {image.id ? t("firmware:file.build", { id: image.id, build: image.build ?? "?" }) : t("firmware:file.noBuild")}
              </div>
              {picked.problems.map((p) => (
                <p key={p.code} className={s.error}>
                  {t(`firmware:file.problem.${p.code}`, p.params)}
                </p>
              ))}
              <div className={s.actions}>
                <Button
                  variant="primary"
                  disabled={!ready || busy}
                  onClick={() => {
                    setStarted(true);
                    void flashFirmware(profile, firmwareRegions(image), `${image.build ?? "?"} (${image.id ?? "?"})`);
                  }}
                >
                  {t("firmware:file.flash")}
                </Button>
              </div>
              {started && flash.status === "flashing" && flash.progress && (
                <p className={s.muted}>{t(`firmware:file.stage.${flash.progress.stage}`, { percent: Math.round(flash.progress.fraction * 100) })}</p>
              )}
              {started && flash.status === "done" && <p className={s.muted}>{t("firmware:file.done", { id: image.id ?? "" })}</p>}
              {started && flash.status === "failed" && <p className={s.error}>{flash.error}</p>}
            </>
          )}
        </div>
      )}
    </section>
  );
}
